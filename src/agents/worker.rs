//! Real AI transport subprocess, with all coding tools executed by its owning manager.
//! No arbitrary executable/backend option and no credentials or model history in state.
use super::{manager, state::TaskResult, Identity};
use crate::{
    channel::{Channel, ChannelOptions},
    cli::PermissionMode,
    protocol::{self, Reply, ToolCall, ToolResult},
    tools::{
        self,
        workspace_io::{self as io, Result},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

const WIRE_LIMIT: usize = 2 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelConfig {
    pub profile: String,
    pub model: Option<String>,
    pub project: String,
    pub timeout: u64,
    pub max_steps: u32,
}
impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            profile: "auto".into(),
            model: None,
            project: String::new(),
            timeout: 600,
            max_steps: 40,
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Config {
    model: ModelConfig,
    session: String,
    task: String,
}
pub(super) struct Launch {
    pub identity: Identity,
    pub cwd: PathBuf,
    pub task: String,
    pub model: ModelConfig,
    pub auto_approve: bool,
    pub perm: PermissionMode,
    pub attempt: u8,
}

struct Owned {
    child: Mutex<Child>,
    tree: tools::process::Tree,
}
impl Drop for Owned {
    fn drop(&mut self) {
        self.tree.terminate();
        if let Ok(c) = self.child.get_mut() {
            let _ = c.wait();
        }
    }
}
pub(super) struct Running {
    owned: Arc<Owned>,
}
impl Running {
    pub fn stop(&self) {
        self.owned.tree.terminate();
        if let Ok(mut c) = self.owned.child.lock() {
            let _ = c.wait();
        }
    }
}

pub(super) fn spawn(launch: Launch) -> Result<Running> {
    // The repository test binary must never reach the signed-in browser, even
    // if a scheduler test accidentally makes a task ready.
    if cfg!(test) {
        return Err("real AI transport disabled in offline tests".into());
    }
    let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    cmd.arg("agent-worker")
        .current_dir(&launch.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    tools::apply_env_filter(&mut cmd, launch.perm);
    let mut child = cmd.spawn().map_err(|e| format!("worker spawn: {e}"))?;
    let tree = match tools::process::Tree::attach(&child) {
        Ok(t) => t,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let mut stdin = child.stdin.take().ok_or("worker stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("worker stdout unavailable")?;
    let owned = Arc::new(Owned {
        child: Mutex::new(child),
        tree,
    });
    // Child performs no work until this handshake, after process tree ownership.
    send(
        &mut stdin,
        &Config {
            model: launch.model.clone(),
            session: format!(
                "agent-{}-{}-{}",
                launch.identity.operation, launch.identity.agent, launch.attempt
            ),
            task: launch.task.clone(),
        },
    )?;
    let runner = owned.clone();
    std::thread::spawn(move || {
        let result = controller(&launch, &mut BufReader::new(stdout), &mut stdin);
        // Always stop remaining child/descendants. Do not confuse a final IPC frame with exit success.
        let exit = {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let observed = runner
                    .child
                    .lock()
                    .map_err(|_| "child lock poisoned".to_string())
                    .and_then(|mut c| c.try_wait().map_err(|e| e.to_string()));
                match observed {
                    Ok(Some(status)) => {
                        break if status.success() {
                            Ok(())
                        } else {
                            Err(format!("worker exited with {status}"))
                        }
                    }
                    Err(e) => break Err(e),
                    Ok(None) if Instant::now() >= deadline => {
                        runner.tree.terminate();
                        break Err("worker did not exit after transport closed".into());
                    }
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        };
        let outcome = result.and_then(|r| exit.map(|_| r));
        manager::finished(&launch.identity, outcome);
    });
    // Bounded lifetime, independent of a stuck stdout/model transport. Weak ownership
    // means the watchdog neither retains nor kills a later unrelated PID.
    let weak = Arc::downgrade(&owned);
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(2 * 60 * 60);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(p) = weak.upgrade() else {
                return;
            };
            if p.child
                .lock()
                .ok()
                .and_then(|mut c| c.try_wait().ok())
                .flatten()
                .is_some()
            {
                return;
            }
            if Instant::now() >= end {
                p.tree.terminate();
                return;
            }
        }
    });
    Ok(Running { owned })
}

pub(super) fn controller(
    launch: &Launch,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<TaskResult> {
    loop {
        let v: Value = receive(input)?;
        if let Some(calls) = v.get("calls") {
            let calls: Vec<ToolCall> =
                serde_json::from_value(calls.clone()).map_err(|e| e.to_string())?;
            if calls.len() > 32 {
                return Err("worker tool batch exceeds 32 calls".into());
            }
            let mut results = Vec::new();
            for call in calls {
                let result = if !launch.auto_approve && !tools::is_read_only(&call.name) {
                    await_approval(launch, &call)
                } else {
                    super::execute_worker(launch.identity.clone(), &launch.cwd, &call, launch.perm)
                };
                manager::event(&launch.identity, &call, &result);
                results.push(result);
            }
            send(output, &json!({"results":results}))?;
        } else if let Some(result) = v.get("result") {
            return serde_json::from_value(result.clone()).map_err(|e| e.to_string());
        } else if let Some(error) = v["error"].as_str() {
            return Err(error.chars().take(4096).collect());
        } else {
            return Err("invalid worker transport frame".into());
        }
    }
}
pub fn bash(input: &Value, cwd: &Path, perm: PermissionMode) -> Result<String> {
    let command = input["command"].as_str().ok_or("command required")?;
    let p = tools::process::execute(
        "start_process",
        cwd,
        &json!({"command":command,"label":"agent shell"}),
        perm,
    )?;
    let id = p["process_id"].as_str().ok_or("missing process id")?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut cursor = 0;
    let mut output = String::new();
    loop {
        let p = tools::process::execute(
            "read_process",
            cwd,
            &json!({"process_id":id,"cursor":cursor}),
            perm,
        )?;
        for key in ["stdout", "stderr"] {
            if let Some(text) = p[key].as_str() {
                let available = 256 * 1024usize - output.len();
                output.extend(text.chars().take(available / 4));
            }
        }
        cursor = p["next_cursor"].as_u64().unwrap_or(cursor);
        if p["running"] == false && p["output_complete"] == true {
            return Ok(format!("exit_code: {}\n{}", p["exit_code"], output));
        }
        if Instant::now() >= deadline {
            let _ = tools::process::execute("kill_process", cwd, &json!({"process_id":id}), perm);
            return Err(format!(
                "worker shell timed out after 300 seconds\n{output}"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn send(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > WIRE_LIMIT {
        return Err("worker transport frame too large".into());
    }
    out.write_all(&bytes)
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}
fn receive<T: serde::de::DeserializeOwned>(input: &mut impl BufRead) -> Result<T> {
    let mut bytes = Vec::new();
    input
        .take(WIRE_LIMIT as u64 + 1)
        .read_until(b'\n', &mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Err("worker disconnected without a result".into());
    }
    if bytes.len() > WIRE_LIMIT || !bytes.ends_with(b"\n") {
        return Err("oversized/incomplete worker frame".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid worker frame: {e}"))
}

/// Internal command uses exactly the normal Channel authentication and model selection.
/// All filesystem/process tools stay in the parent, bound to the assigned worktree.
pub fn main() -> anyhow::Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let config: Config = receive(&mut input).map_err(anyhow::Error::msg)?;
    let outcome = run_transport(&config, &mut input, &mut output);
    if let Err(e) = outcome {
        let _ = send(&mut output, &json!({"error":e.to_string()}));
        return Err(e);
    }
    Ok(())
}
fn run_transport(
    config: &Config,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> anyhow::Result<()> {
    let opts = ChannelOptions {
        profile: config.model.profile.clone(),
        session: Some(config.session.clone()),
        project: config.model.project.clone(),
        timeout_secs: config.model.timeout,
        model: config.model.model.clone(),
        busy_fail: false,
        receipt: None,
    };
    let mut channel = Channel::connect(&opts)?;
    let specs: Vec<_> = tools::builtin_specs()
        .into_iter()
        .filter(|s| super::worker_allowed(&s.name))
        .collect();
    let task = format!("You are an independent worker, not the manager. Work only on your assigned task and in your supplied worktree. Do not commit, change branches, create workers or integrate into the manager's directory. Read project instructions first. Ask the manager using send_agent_message(to=manager,type=question), then wait_agent_message. Check your inbox between milestones. Use declared resource leases for devices, ports, browsers and external paths; never bypass locks through shell. Submit a structured submit_task_result with summary, tests, build, artifacts, limitations before ending. Your final text goes only to the manager. Do not reveal hidden reasoning. Report failures and actual exit codes honestly.\n{}",config.task);
    let outcome = (|| {
        let mut reply = channel.send(&protocol::system_prompt(&specs, &task))?;
        for _ in 0..config.model.max_steps.min(200) {
            match protocol::parse_reply(&reply) {
                Reply::Text(summary) => {
                    channel.yield_surface()?;
                    return Ok(TaskResult { summary:summary.chars().take(8192).collect(), limitations:vec!["Controller final text is not proof of validation; inspect submitted test evidence.".into()], ..TaskResult::default() });
                }
                Reply::Tools(calls) => {
                    channel.yield_surface()?;
                    send(output, &json!({"calls":calls})).map_err(anyhow::Error::msg)?;
                    let v: Value = receive(input).map_err(anyhow::Error::msg)?;
                    let results: Vec<ToolResult> = serde_json::from_value(v["results"].clone())?;
                    reply = channel.send(&protocol::render_results(&results))?;
                }
            }
        }
        anyhow::bail!("worker max-steps exhausted; worktree preserved")
    })();
    channel.close();
    let result = outcome?;
    send(output, &json!({"result":result})).map_err(anyhow::Error::msg)
}

struct Pending {
    root: PathBuf,
    identity: Identity,
    cwd: PathBuf,
    call: ToolCall,
    perm: PermissionMode,
    reply: mpsc::SyncSender<ToolResult>,
}
fn pending() -> &'static Mutex<BTreeMap<String, Pending>> {
    static P: OnceLock<Mutex<BTreeMap<String, Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(BTreeMap::new()))
}
pub(super) fn await_approval(launch: &Launch, call: &ToolCall) -> ToolResult {
    let id = io::id();
    let (tx, rx) = mpsc::sync_channel(1);
    let entry = Pending {
        root: launch.identity.root.clone(),
        identity: launch.identity.clone(),
        cwd: launch.cwd.clone(),
        call: call.clone(),
        perm: launch.perm,
        reply: tx,
    };
    if let Ok(mut p) = pending().lock() {
        p.insert(id.clone(), entry);
    }
    let deadline = Instant::now() + Duration::from_secs(600);
    let result = loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(result) => break result,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break denied(call, "approval channel closed")
            }
            Err(_) => {
                if Instant::now() >= deadline
                    || manager::check_worker(&launch.identity, &launch.cwd).is_err()
                {
                    break denied(
                        call,
                        "approval timed out or task stopped; no action executed",
                    );
                }
            }
        }
    };
    if let Ok(mut p) = pending().lock() {
        p.remove(&id);
    }
    result
}
fn denied(call: &ToolCall, message: &str) -> ToolResult {
    ToolResult {
        id: call.id.clone(),
        ok: false,
        content: message.into(),
    }
}
pub(super) fn approvals(root: &Path) -> Value {
    pending().lock().map(|p| json!(p.iter().filter(|(_,v)| v.root == root).map(|(id,v)| json!({"approval_id":id,"agent_id":v.identity.agent,"task_id":v.identity.task,"tool":v.call.name,"input":v.call.input})).collect::<Vec<_>>())).unwrap_or(json!([]))
}
pub(super) fn approve(root: &Path, id: &str, allow: bool) -> Result<Value> {
    let entry = {
        let mut p = pending().lock().map_err(|_| "approval lock poisoned")?;
        if p.get(id).is_none_or(|e| e.root != root) {
            return Err("unknown approval in this workspace".into());
        }
        p.remove(id).unwrap()
    };
    let result = if allow {
        super::execute_worker(entry.identity, &entry.cwd, &entry.call, entry.perm)
    } else {
        denied(&entry.call, "manager denied action")
    };
    let ok = result.ok;
    let _ = entry.reply.send(result);
    Ok(json!({"allowed":allow,"tool_ok":ok}))
}
