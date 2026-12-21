//! Lazy manager-owned orchestration. Only this module routes authenticated worker identities.
mod manager;
mod merge;
mod messages;
mod resources;
mod scheduler;
mod state;
mod tasks;
#[cfg(test)]
mod tests;
pub mod worker;
mod worktrees;

use crate::{
    cli::PermissionMode,
    protocol::{ToolCall, ToolResult},
    tools::workspace_io::Result,
};
use serde_json::Value;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

pub const NAMES: &[&str] = &[
    "multi_agent_start",
    "multi_agent_status",
    "multi_agent_cancel",
    "multi_agent_finish",
    "register_agent",
    "list_agents",
    "agent_status",
    "read_agent_log",
    "list_agent_worktrees",
    "send_agent_message",
    "broadcast_agent_message",
    "read_agent_messages",
    "agent_inbox",
    "wait_agent_message",
    "update_agent_status",
    "create_task",
    "assign_task",
    "accept_task",
    "complete_task",
    "submit_task_result",
    "fail_task",
    "cancel_task",
    "task_status",
    "list_tasks",
    "restart_worker",
    "reassign_task",
    "review_worker_result",
    "merge_worker_result",
    "reject_worker_result",
    "read_worker_file",
    "cleanup_agent_worktree",
    "acquire_agent_resource",
    "release_agent_resource",
    "allocate_agent_port",
    "handoff_agent_port",
    "approve_worker_action",
];
pub fn contains(name: &str) -> bool {
    NAMES.contains(&name)
}
pub fn count(n: u8) -> Result<u8> {
    if n == 0 || n > 5 {
        Err(
            "Total agent count must be 1..=5. Maximum total agent count is 5 (including manager)."
                .into(),
        )
    } else {
        Ok(n)
    }
}
pub fn parse_count(s: &str) -> Result<u8> {
    count(
        s.parse()
            .map_err(|_| "Total agent count must be an integer from 1 to 5".to_string())?,
    )
}

#[derive(Clone)]
pub(super) struct Identity {
    root: PathBuf,
    operation: String,
    agent: String,
    task: String,
}
thread_local! { static IDENTITY: RefCell<Option<Identity>> = const { RefCell::new(None) }; }
pub(super) fn identity() -> Option<Identity> {
    IDENTITY.with(|i| i.borrow().clone())
}
pub fn is_worker() -> bool {
    IDENTITY.with(|i| i.borrow().is_some())
}

pub fn desktop_lease(cwd: &Path) -> Result<impl Drop> {
    manager::desktop_lease(cwd)
}

pub fn worker_allowed(name: &str) -> bool {
    if contains(name) {
        return matches!(
            name,
            "send_agent_message"
                | "read_agent_messages"
                | "agent_inbox"
                | "wait_agent_message"
                | "update_agent_status"
                | "task_status"
                | "list_tasks"
                | "list_agents"
                | "agent_status"
                | "read_agent_log"
                | "accept_task"
                | "complete_task"
                | "submit_task_result"
                | "fail_task"
                | "acquire_agent_resource"
                | "release_agent_resource"
                | "allocate_agent_port"
                | "handoff_agent_port"
        );
    }
    // Worktree/branch management is manager-owned. Shell remains a trusted developer capability.
    !matches!(
        name,
        "git_commit"
            | "git_checkout"
            | "git_create_branch"
            | "git_merge"
            | "git_cherry_pick"
            | "git_reset"
            | "git_stash"
            | "git_push"
            | "create_worktree"
            | "remove_worktree"
            | "rollback_checkpoint"
    )
}

/// Called before every coding tool. The identity is private Rust state, never an MCP argument.
pub fn guard(name: &str, cwd: &Path) -> Result<()> {
    if let Some(id) = identity() {
        if !worker_allowed(name) {
            return Err(
                "only the manager can allocate, review, integrate or manage worktrees".into(),
            );
        }
        manager::check_worker(&id, cwd)?;
    }
    if let Some(resource) = resources::tool_resource(name) {
        manager::claim_tool_resource(cwd, resource)?;
    }
    Ok(())
}
pub fn execute(
    name: &str,
    input: &Value,
    cwd: &Path,
    approved: bool,
    perm: PermissionMode,
) -> Result<String> {
    if name == "multi_agent_start" && input["total_agents"].as_u64().is_some_and(|n| n > 5) {
        return Err("Maximum total agent count is 5 (including the manager).".into());
    }
    let spec = crate::tools::extended::specs()
        .into_iter()
        .find(|s| s.name == name)
        .ok_or("unknown agent tool")?;
    if !jsonschema::validator_for(&spec.input_schema)
        .map_err(|e| e.to_string())?
        .is_valid(input)
    {
        return Err(format!(
            "invalid arguments for {name}; follow tools/list schema"
        ));
    }
    if !approved
        && !matches!(
            name,
            "multi_agent_status"
                | "list_agents"
                | "agent_status"
                | "read_agent_log"
                | "list_agent_worktrees"
                | "task_status"
                | "list_tasks"
                | "agent_inbox"
                | "read_worker_file"
        )
        && !crate::tools::prompt_approval(&format!("{name}: multi-agent action"))
    {
        return Err("denied by user".into());
    }
    let value = manager::execute(name, input, cwd, approved, perm)?;
    let output = serde_json::to_string(&value).map_err(|e| e.to_string())?;
    if output.len() > 512 * 1024 {
        return Err("agent response exceeds 512 KiB; use task_status/agent_status/read_agent_messages for focused views".into());
    }
    Ok(output)
}
pub(super) fn execute_worker(
    id: Identity,
    cwd: &Path,
    call: &ToolCall,
    perm: PermissionMode,
) -> ToolResult {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            IDENTITY.with(|i| *i.borrow_mut() = None);
        }
    }
    IDENTITY.with(|i| *i.borrow_mut() = Some(id));
    let _reset = Reset;
    crate::tools::execute(call, cwd, true, perm)
}
pub fn configure(
    root: &Path,
    model: worker::ModelConfig,
    auto_approve: bool,
    perm: PermissionMode,
) -> Result<()> {
    manager::configure(root, model, auto_approve, perm)
}
pub fn shutdown() {
    manager::shutdown();
}
pub fn record_validation(cwd: &Path, content: &str) {
    manager::record_validation(cwd, content);
}
pub struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        shutdown();
    }
}
pub fn progress(root: &Path) -> Option<String> {
    manager::progress(root)
}
pub fn finished(root: &Path) -> bool {
    manager::is_finished(root)
}

pub const MANAGER_PROMPT: &str = "You are the sole user-facing Manager. Selected agents are a maximum TOTAL including you, not a demand to manufacture work. Register workers and create meaningful tasks only when useful. Assign independent workstreams with dependencies and shared resource claims (android-device:shared, browser:automation, ports, external paths). Workers ask you first; poll multi_agent_status and read_agent_messages and respond promptly. Review each result's diff, tests, architecture and limitations before acceptance. Only you merge via merge_worker_result; resolve conflicts intentionally. Run final tests/build in your workspace after integration, then call multi_agent_finish with successful managed-process IDs. Report concise progress, observed exits and known limitations. Never expose hidden reasoning. Never invoke the live browser to test this repository when its AGENTS.md forbids it. Workers cannot create children. Never use shell commands to bypass agent ownership, permissions, locks, worktree restrictions or the total count.";
