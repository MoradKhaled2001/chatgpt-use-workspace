//! Mode 2 · brain. ChatGPT drives local tools in an agent loop:
//!   1. seed the conversation with protocol::system_prompt(tools, task)
//!   2. channel.send → protocol::parse_reply
//!   3. if Tools: tools::execute each, protocol::render_results, send back; loop
//!   4. if Text: that's the final answer — print and stop
//!
//! Respect --max-steps and --approve. Context accumulates inside ChatGPT, so
//! each turn only sends the new tool results, not the whole history.
//!
//! Owned by the MODES-1-2 agent.

use crate::channel::{Channel, ChannelOptions};
use crate::cli::RunArgs;
use crate::protocol::{self, Reply};
use crate::tools;
use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};

pub fn run(args: &RunArgs) -> Result<()> {
    let _agent_cleanup = crate::agents::Cleanup;
    let _process_cleanup = tools::process::Cleanup;
    let cwd: PathBuf = match &args.cwd {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir()?,
    };

    if args.agents > 1 {
        crate::agents::configure(
            &cwd,
            crate::agents::worker::ModelConfig {
                profile: args.channel.profile.clone(),
                model: args.channel.model.clone(),
                project: args.channel.project.clone(),
                timeout: args.channel.timeout,
                max_steps: args.max_steps,
            },
            !args.approve,
            args.permission_mode,
        )
        .map_err(anyhow::Error::msg)?;
        crate::agents::execute(
            "multi_agent_start",
            &serde_json::json!({"task":args.task,"total_agents":args.agents}),
            &cwd,
            true,
            args.permission_mode,
        )
        .map_err(anyhow::Error::msg)?;
        eprintln!(
            "[agents] Using {} total agents: 1 manager, capacity for {} workers",
            args.agents,
            args.agents - 1
        );
    }
    let tool_specs: Vec<_> = tools::builtin_specs()
        .into_iter()
        .filter(|s| args.agents > 1 || !crate::agents::contains(&s.name))
        .collect();

    let opts = channel_opts_from_args(args);
    let mut channel = Channel::connect(&opts)?;

    // Run the agent loop; the inner fn owns `channel` and always closes it.
    let result = agent_loop(&mut channel, &tool_specs, args, &cwd);

    channel.close();
    result
}

/// Core agent loop. Seeded with the system prompt, then drives tool calls until
/// ChatGPT returns a plain-text final answer or max_steps is exhausted.
fn agent_loop(
    channel: &mut Channel,
    tool_specs: &[crate::protocol::ToolSpec],
    args: &RunArgs,
    cwd: &Path,
) -> Result<()> {
    // Seed the conversation: the system prompt teaches ChatGPT the tool protocol.
    let task = if args.agents > 1 {
        format!("Using {} total agents: you plus at most {} workers. The operation is already initialized.\n{}\n{}", args.agents,args.agents-1,crate::agents::MANAGER_PROMPT, args.task)
    } else {
        args.task.clone()
    };
    let seed = protocol::system_prompt(tool_specs, &task);
    let mut reply_text = channel.send(&seed)?;

    // Fallback priming. This used to fire on essentially every run, and the
    // diagnosis was "grounded web models refuse to *invent* a tool call on turn
    // 1". That was a misread. The real cause was upstream: a typed newline is a
    // SUBMIT in the composer, so this multi-line system prompt was shredded into
    // one chat message per line and the model never saw the protocol intact —
    // and separately, the reply parser only matched a literal ```json fence,
    // which rendered innerText can never contain, so any tool call it *did*
    // emit was misread as a final answer. Both are fixed (see channel.rs's
    // js_insert_text and protocol::parse_reply), and turn 1 now normally calls a
    // tool on its own. Keep the nudge as a genuine fallback for the occasional
    // model that still opens with prose. One shot.
    if matches!(protocol::parse_reply(&reply_text), Reply::Text(_)) {
        eprintln!("[prime] no tool call on turn 1 — sending a connection-check nudge");
        // Single-line, NO code fence: a fenced ```json block gets mangled by the
        // composer's markdown handling (the model reported "the block was not
        // included"). The parser scans for a bare balanced {...} anywhere in the
        // reply, so a one-liner is the robust shape to ask for.
        let nudge = "You did not emit a tool call. This is NOT a chat — a controller \
            program on the user's machine executes your tool calls for real and returns the \
            results. As a one-time connection check, reply with EXACTLY this single line and \
            nothing else (no code fence, no commentary): \
            {\"tool_calls\":[{\"id\":\"call_0\",\"name\":\"list_dir\",\"input\":{\"path\":\".\"}}]}  \
            After you receive its result, keep going on the original task by replying with the \
            same single-line JSON shape for each tool call.";
        reply_text = channel.send(nudge)?;
    }

    let mut step: u32 = 0;

    loop {
        match protocol::parse_reply(&reply_text) {
            Reply::Text(answer) => {
                if args.agents > 1 && !crate::agents::finished(cwd) {
                    step += 1;
                    if step > args.max_steps {
                        return Err(anyhow!("manager ended before multi_agent_finish; work is preserved but incomplete"));
                    }
                    channel.yield_surface()?;
                    reply_text = channel.send("The operation is not complete. Inspect multi_agent_status, handle worker messages/approvals, review and integrate or explicitly cancel tasks, run final validation, and call multi_agent_finish before returning the final answer.")?;
                    continue;
                }
                // ChatGPT declared the task done — print the final answer to stdout.
                println!("{answer}");
                return Ok(());
            }
            Reply::Tools(calls) => {
                if args.agents > 1 {
                    channel.yield_surface()?;
                }
                step += 1;

                if step > args.max_steps {
                    eprintln!(
                        "[step {step}] max-steps limit ({}) reached without a final answer; stopping.",
                        args.max_steps
                    );
                    return Err(anyhow!(
                        "max-steps limit ({}) reached without a final answer",
                        args.max_steps
                    ));
                }

                // Print concise progress to stderr; keep stdout for the final answer only.
                for call in &calls {
                    eprintln!("[step {step}] tool: {}", call.name);
                }

                // auto_approve = !args.approve  (approve flag requests interactive confirmation)
                let auto_approve = !args.approve;
                let results: Vec<_> = calls
                    .iter()
                    .map(|call| {
                        if !within_agent_capacity(args.agents,call) {
                            return crate::protocol::ToolResult { id:call.id.clone(), ok:false, content:format!("This run permits {} total agents; worker orchestration is disabled at 1 and cannot raise the selected capacity.",args.agents) };
                        }
                        tools::execute(call, cwd, auto_approve, args.permission_mode)
                    })
                    .collect();

                // Feed observations back to ChatGPT and get the next reply.
                let observation = protocol::render_results(&results);
                if let Some(progress) = crate::agents::progress(cwd) {
                    eprintln!("[agents] {progress}");
                }
                reply_text = channel
                    .send(&observation)
                    .map_err(|e| anyhow!("channel send error at step {step}: {e:#}"))?;
            }
        }
    }
}

/// Map the flattened ChannelArgs onto the engine's ChannelOptions.
fn channel_opts_from_args(args: &RunArgs) -> ChannelOptions {
    ChannelOptions {
        profile: args.channel.profile.clone(),
        session: args.channel.session.clone(),
        project: args.channel.project.clone(),
        timeout_secs: args.channel.timeout,
        model: args.channel.model.clone(),
        busy_fail: args.channel.busy == crate::cli::BusyPolicy::Fail,
        receipt: None,
    }
}

fn within_agent_capacity(capacity: u8, call: &crate::protocol::ToolCall) -> bool {
    if capacity == 1 && crate::agents::contains(&call.name) {
        return false;
    }
    call.name != "multi_agent_start"
        || call.input["total_agents"].as_u64().unwrap_or(1) <= capacity as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unadvertised_calls_cannot_enable_or_raise_worker_capacity() {
        let start = crate::protocol::ToolCall {
            id: "fixture".into(),
            name: "multi_agent_start".into(),
            input: serde_json::json!({"task":"x","total_agents":5}),
        };
        assert!(!within_agent_capacity(1, &start));
        assert!(!within_agent_capacity(3, &start));
        assert!(within_agent_capacity(5, &start));
        let allocate = crate::protocol::ToolCall {
            name: "register_agent".into(),
            ..start.clone()
        };
        assert!(!within_agent_capacity(1, &allocate));
        let read = crate::protocol::ToolCall {
            name: "read_file".into(),
            ..start
        };
        assert!(within_agent_capacity(1, &read));
    }
}
