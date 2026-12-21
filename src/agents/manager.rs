use super::{merge, resources, scheduler, state::*, worker, worktrees, Identity};
use crate::{
    cli::PermissionMode,
    tools::{
        self,
        workspace_io::{self as io, Result},
    },
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

pub(super) struct Session {
    pub store: Store,
    pub op: Operation,
    pub model: worker::ModelConfig,
    pub auto_approve: bool,
    pub perm: PermissionMode,
    pub running: BTreeMap<String, worker::Running>,
    pub validation_runs: BTreeMap<String, String>,
    pub owned_processes: BTreeSet<String>,
}
#[derive(Default)]
pub(super) struct Registry {
    pub sessions: BTreeMap<PathBuf, Session>,
    configs: BTreeMap<PathBuf, (worker::ModelConfig, bool, PermissionMode)>,
}
static REG: OnceLock<Mutex<Registry>> = OnceLock::new();
pub(super) fn registry() -> &'static Mutex<Registry> {
    REG.get_or_init(|| Mutex::new(Registry::default()))
}
fn canonical(root: &Path) -> Result<PathBuf> {
    root.canonicalize().map_err(|e| e.to_string())
}
pub fn configure(
    root: &Path,
    model: worker::ModelConfig,
    auto: bool,
    perm: PermissionMode,
) -> Result<()> {
    registry()
        .lock()
        .map_err(|_| "agent registry poisoned")?
        .configs
        .insert(canonical(root)?, (model, auto, perm));
    Ok(())
}
pub(super) fn owner(s: &Session, agent: &str) -> String {
    format!(
        "{}/{}/{agent}",
        super::state::key(&s.op.workspace),
        s.op.operation_id
    )
}
fn string(v: &Value, key: &str) -> Result<String> {
    if v[key].as_str().is_some_and(|s| s.len() > 8192) {
        return Err(format!("{key} exceeds 8192 bytes"));
    }
    v[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing {key}"))
}
fn strings(v: &Value, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
fn task_id(v: &Value, id: Option<&Identity>) -> Result<String> {
    let t = v["task_id"]
        .as_str()
        .or_else(|| id.map(|i| i.task.as_str()))
        .ok_or("task_id required")?;
    if id.is_some_and(|i| i.task != t) {
        return Err("worker can act only on its assigned task".into());
    }
    Ok(t.into())
}

impl Registry {
    fn load(&mut self, root: &Path, approved: bool, perm: PermissionMode) -> Result<&mut Session> {
        if !self.sessions.contains_key(root) {
            if self.sessions.len() >= 8 {
                return Err(
                    "eight agent workspaces loaded; restart service to release inactive workspaces"
                        .into(),
                );
            }
            let store = Store::open(&super::state::home()?, root)?;
            let op = store
                .load()?
                .ok_or("no multi-agent operation; call multi_agent_start first")?;
            if op.workspace != root {
                return Err("persisted workspace identity mismatch".into());
            }
            let (model, auto, mode) = self.configs.get(root).cloned().unwrap_or((
                worker::ModelConfig::default(),
                approved,
                perm,
            ));
            store.save(&op)?;
            self.sessions.insert(
                root.into(),
                Session {
                    store,
                    op,
                    model,
                    auto_approve: auto,
                    perm: mode,
                    running: BTreeMap::new(),
                    validation_runs: BTreeMap::new(),
                    owned_processes: BTreeSet::new(),
                },
            );
        }
        Ok(self.sessions.get_mut(root).unwrap())
    }
}

pub fn execute(
    name: &str,
    v: &Value,
    cwd: &Path,
    approved: bool,
    perm: PermissionMode,
) -> Result<Value> {
    let identity = super::identity();
    if identity.is_some() && !super::worker_allowed(name) {
        return Err("manager-only operation".into());
    }
    let root = identity
        .as_ref()
        .map(|i| i.root.clone())
        .unwrap_or(canonical(cwd)?);
    let actor = identity.as_ref().map_or("manager", |i| i.agent.as_str());
    if name == "approve_worker_action" {
        return worker::approve(
            &root,
            &string(v, "approval_id")?,
            v["allow"].as_bool().unwrap_or(false),
        );
    }
    if name == "wait_agent_message" {
        let id = identity
            .as_ref()
            .ok_or("wait_agent_message is worker-only; manager should poll status/inbox")?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            check_worker(id, cwd)?;
            {
                let mut reg = registry().lock().map_err(|_| "agent registry poisoned")?;
                let s = reg.sessions.get_mut(&root).ok_or("operation unavailable")?;
                let messages = s.op.inbox(actor, true);
                if !messages.is_empty() {
                    s.op.agents.get_mut(actor).unwrap().status = Status::Working;
                    s.store.save(&s.op)?;
                    return Ok(json!(messages));
                }
                s.op.agents.get_mut(actor).unwrap().status = Status::Waiting;
            }
            if std::time::Instant::now() >= deadline {
                return Ok(json!([]));
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    let mut reg = registry().lock().map_err(|_| "agent registry poisoned")?;
    if name == "multi_agent_start" {
        let n = v["total_agents"].as_u64().unwrap_or(1) as u8;
        super::count(n)?;
        if n == 1 {
            if reg
                .sessions
                .get(&root)
                .is_some_and(|s| s.op.status == Status::Working)
            {
                return Err("an active multi-agent operation exists; finish/cancel it before starting manager-only mode".into());
            }
            return Ok(
                json!({"total_agents":1,"workers":[],"mode":"manager_only","message":"Continue normal coding; no worker infrastructure initialized."}),
            );
        }
        if reg
            .sessions
            .get(&root)
            .is_some_and(|s| !matches!(s.op.status, Status::Done | Status::Cancelled))
        {
            return Err("an operation already exists; inspect multi_agent_status or cancel it before starting another".into());
        }
        worktrees::repository(&root)?;
        if !reg.sessions.contains_key(&root) {
            if reg.sessions.len() >= 8 {
                return Err(
                    "eight agent workspaces loaded; restart service before loading another".into(),
                );
            }
            let store = Store::open(&super::state::home()?, &root)?;
            if let Some(old) = store.load()? {
                if !matches!(old.status, Status::Done | Status::Cancelled) {
                    return Err(
                        "persisted operation exists; inspect multi_agent_status to recover it"
                            .into(),
                    );
                }
                store.archive(&old)?;
            }
            let (model, auto, mode) = reg.configs.get(&root).cloned().unwrap_or((
                worker::ModelConfig::default(),
                approved,
                perm,
            ));
            reg.sessions.insert(
                root.clone(),
                Session {
                    store,
                    op: Operation::new(&root, string(v, "task")?, n)?,
                    model,
                    auto_approve: auto,
                    perm: mode,
                    running: BTreeMap::new(),
                    validation_runs: BTreeMap::new(),
                    owned_processes: BTreeSet::new(),
                },
            );
        } else {
            let s = reg.sessions.get_mut(&root).unwrap();
            s.store.archive(&s.op)?;
            s.op = Operation::new(&root, string(v, "task")?, n)?;
            s.validation_runs.clear();
            s.owned_processes.clear();
        }
        let s = reg.sessions.get_mut(&root).unwrap();
        s.store.save(&s.op)?;
        return Ok(
            json!({"operation":s.op,"instructions":super::MANAGER_PROMPT,"max_workers":n-1}),
        );
    }
    let s = reg.load(&root, approved, perm)?;
    if let Some(id) = &identity {
        if id.operation != s.op.operation_id
            || s.op
                .tasks
                .get(&id.task)
                .and_then(|t| t.assigned_agent.as_deref())
                != Some(actor)
        {
            return Err("stale worker identity".into());
        }
    }
    if matches!(s.op.status, Status::Done | Status::Cancelled)
        && !matches!(
            name,
            "multi_agent_status"
                | "list_agents"
                | "agent_status"
                | "read_agent_log"
                | "list_tasks"
                | "task_status"
                | "list_agent_worktrees"
                | "read_agent_messages"
                | "agent_inbox"
                | "cleanup_agent_worktree"
                | "read_worker_file"
        )
    {
        return Err("operation is closed".into());
    }
    let result = match name {
        "multi_agent_status" => json!({"operation":s.op,"resources":resources::locks().lock().map_err(|_| "resource lock poisoned")?.status(),"pending_approvals":worker::approvals(&root),"model_turns":"serialized by the existing account/browser surface lock; tools can run concurrently"}),
        "list_agents" => json!(s.op.agents),
        "update_agent_status" => {
            if identity.is_none() { return Err("update_agent_status is worker-only".into()); }
            let a = s.op.agents.get_mut(actor).ok_or("unknown agent")?;
            a.status = match v["status"].as_str() { Some("blocked") => Status::Blocked, Some("waiting") => Status::Waiting, _ => Status::Working };
            a.event(string(v,"progress")?); json!({"updated":true})
        },
        "agent_status" | "read_agent_log" => {
            let who = v["agent_id"].as_str().unwrap_or(actor);
            let a = s.op.agents.get(who).ok_or("unknown agent")?;
            if name == "read_agent_log" { json!(a.log) } else { json!(a) }
        },
        "register_agent" => { let id = s.op.register(string(v,"name")?,string(v,"role")?)?; json!({"agent_id":id}) },
        "create_task" => { let id = s.op.create_task(string(v,"title")?,string(v,"description")?,strings(v,"depends_on"),strings(v,"resources"))?; json!({"task_id":id}) },
        "list_tasks" => json!(s.op.tasks),
        "task_status" => json!(s.op.tasks.get(&task_id(v,identity.as_ref())?).ok_or("unknown task")?),
        "assign_task" => { s.op.assign(&task_id(v,None)?,&string(v,"agent_id")?)?; json!({"assigned":true,"status":"waiting"}) },
        "restart_worker" => {
            let t = task_id(v,None)?;
            if s.running.contains_key(&t) { return Err("worker still running".into()); }
            s.op.restart(&t)?; json!({"restarted":true})
        },
        "reassign_task" => {
            let id = task_id(v,None)?; let agent = string(v,"agent_id")?;
            if s.running.contains_key(&id) { return Err("stop worker before reassigning".into()); }
            let a = s.op.agents.get(&agent).ok_or("unknown agent")?;
            if agent == "manager" || a.assigned_task.as_ref().is_some_and(|t| t != &id && s.op.tasks.get(t).is_some_and(|t| !matches!(t.status, Status::Done | Status::Cancelled))) { return Err("target worker is not available".into()); }
            let t = s.op.tasks.get_mut(&id).ok_or("unknown task")?;
            if !matches!(t.status,Status::Failed|Status::Review|Status::Blocked) { return Err("reassignment requires stopped recoverable task".into()); }
            if t.attempts >= 3 { return Err("retry limit reached (three attempts per task)".into()); }
            let old = t.assigned_agent.replace(agent.clone());
            if let Some(old) = old { let a = s.op.agents.get_mut(&old).unwrap(); a.assigned_task = None; a.status = Status::Idle; a.worktree = None; a.branch = None; a.result = None; }
            s.op.agents.get_mut(&agent).unwrap().assigned_task = Some(id.clone());
            s.op.restart(&id)?; json!({"reassigned":true})
        },
        "send_agent_message" => { let task = if identity.is_some() { Some(task_id(v,identity.as_ref())?) } else { v["task_id"].as_str().map(str::to_string) }; let id = s.op.message(actor,&string(v,"to")?,task,v["type"].as_str().unwrap_or("info"),&string(v,"content")?)?; json!({"message_id":id}) },
        "broadcast_agent_message" => {
            let recipients: Vec<_> = s.op.agents.keys().filter(|a| a.as_str() != actor).cloned().collect();
            for to in recipients { s.op.message(actor,&to,None,v["type"].as_str().unwrap_or("info"),&string(v,"content")?)?; } json!({"sent":true})
        },
        "read_agent_messages" | "agent_inbox" => {
            let who = v["agent_id"].as_str().unwrap_or(actor);
            if identity.is_some() && who != actor { return Err("workers may read only their own inbox".into()); }
            json!(s.op.inbox(who,name == "read_agent_messages"))
        },
        "accept_task" => { let t = s.op.tasks.get(&task_id(v,identity.as_ref())?).ok_or("unknown task")?; json!({"accepted":t.status == Status::Working,"task":t}) },
        "submit_task_result" | "complete_task" | "fail_task" => {
            let id = task_id(v,identity.as_ref())?;
            if serde_json::to_vec(&v["result"]).map_err(|e| e.to_string())?.len() > 65536 { return Err("task result exceeds 64 KiB".into()); }
            let result: TaskResult = serde_json::from_value(v["result"].clone()).map_err(|e| e.to_string())?;
            let t = s.op.tasks.get_mut(&id).ok_or("unknown task")?;
            if !matches!(t.status, Status::Working | Status::Blocked | Status::Failed) { return Err("task cannot accept a result in its current state".into()); }
            t.result = Some(result.clone());
            // Submission is provisional until the process actually exits successfully.
            if name == "fail_task" { t.status = Status::Failed; t.note = result.summary.clone(); }
            json!({"submitted":true,"review_required":true,"note":"End this worker turn; the controller verifies exit before marking review-ready."})
        },
        "cancel_task" => { stop_task(s,&task_id(v,None)?,Status::Cancelled)?; json!({"cancelled":true,"worktree_preserved":true}) },
        "multi_agent_cancel" => {
            let ids: Vec<_> = s.op.tasks.keys().cloned().collect();
            for id in ids { if s.op.tasks[&id].status != Status::Done { stop_task(s,&id,Status::Cancelled)?; } }
            for id in &s.owned_processes { let _ = tools::process::execute("kill_process",&root,&json!({"process_id":id}),s.perm); }
            resources::locks().lock().map_err(|_| "resource lock poisoned")?.release_owner(&owner(s,"manager"));
            s.op.status = Status::Cancelled; s.op.agents.get_mut("manager").unwrap().status = Status::Cancelled;
            json!({"cancelled":true,"worktrees_preserved":true,"provider_generation":"Owned local workers stopped; a submitted provider generation may finish remotely."})
        },
        "review_worker_result" | "reject_worker_result" | "merge_worker_result" => {
            let id = task_id(v,None)?;
            if s.running.contains_key(&id) { return Err("worker still running; wait for exit before reviewing".into()); }
            let t = s.op.tasks.get_mut(&id).ok_or("unknown task")?;
            if name == "merge_worker_result" {
                let out = merge::integrate(&root,&s.store.dir,t)?;
                if out["merged"] == true { s.validation_runs.clear(); s.op.validation = None; if let Some(a) = t.assigned_agent.as_ref().and_then(|id| s.op.agents.get_mut(id)) { a.status = Status::Done; a.event("Manager integrated accepted result; final validation required"); } }
                out
            } else {
                let decision = if name == "reject_worker_result" { "reject" } else { v["decision"].as_str().unwrap_or("inspect") };
                let out = merge::review(&s.store.dir,t,decision)?;
                if decision == "request_changes" { t.note = v["feedback"].as_str().unwrap_or("Manager requests changes; read inbox").into(); }
                out
            }
        },
        "read_worker_file" => {
            let t = s.op.tasks.get(&task_id(v,None)?).ok_or("unknown task")?;
            let tree = worktrees::verify(&s.store.dir,t)?;
            let p = io::path(&tree,&string(v,"path")?)?;
            let data = io::read(&p,256*1024)?;
            json!({"path":v["path"],"content":String::from_utf8(data).map_err(|_| "binary file; use review sizes and artifact metadata")?})
        },
        "cleanup_agent_worktree" => {
            let id = task_id(v,None)?;
            if s.running.contains_key(&id) { return Err("cannot clean an active worker".into()); }
            let t = s.op.tasks.get_mut(&id).ok_or("unknown task")?;
            let discard = v["discard"].as_bool().unwrap_or(false);
            worktrees::cleanup(&root,&s.store.dir,t,discard)?;
            if discard && t.status != Status::Done { t.status = Status::Cancelled; }
            json!({"cleaned":true,"branch_retained":t.branch})
        },
        "list_agent_worktrees" => json!(s.op.tasks.values().map(|t| json!({"task_id":t.task_id,"agent_id":t.assigned_agent,"worktree":t.worktree,"branch":t.branch,"status":t.status})).collect::<Vec<_>>()),
        "acquire_agent_resource" | "release_agent_resource" | "allocate_agent_port" | "handoff_agent_port" => {
            let owner = owner(s,actor); let mut locks = resources::locks().lock().map_err(|_| "resource lock poisoned")?;
            match name {
                "acquire_agent_resource" => { let acquired = locks.acquire(&owner,&resources::public_name(&string(v,"resource")?)?)?; json!({"acquired":acquired,"status":if acquired {"owned"} else {"waiting"}}) },
                "release_agent_resource" => {
                    let processes = tools::process::execute("list_processes",cwd,&json!({}),s.perm)?;
                    if processes["processes"].as_array().is_some_and(|p| p.iter().any(|p| p["running"] == true)) { return Err("stop this agent's managed processes before releasing shared resources".into()); }
                    locks.release(&owner,&resources::public_name(&string(v,"resource")?)?)?; json!({"released":true})
                },
                "allocate_agent_port" => json!({"port":locks.port(&owner)?,"reserved":true,"next":"Call handoff_agent_port immediately before starting the server. Logical lease stays owned until release/worker cleanup; unrelated programs may still race after socket handoff."}),
                _ => { locks.handoff(&owner,v["port"].as_u64().ok_or("port required")? as u16)?; json!({"socket_released":true,"logical_lease_retained":true}) }
            }
        },
        "multi_agent_finish" => {
            if !s.running.is_empty() || s.op.tasks.values().any(|t| !matches!(t.status,Status::Done|Status::Cancelled)) { return Err("integrate or explicitly cancel all tasks before final validation".into()); }
            let snapshot = worktrees::digest(&worktrees::capture(&root,std::iter::empty())?);
            let ids = strings(v,"process_ids"); if ids.is_empty() { return Err("provide successful final validation process_ids from start_process/run_tests/build_project in manager workspace".into()); }
            for id in &ids {
                if s.validation_runs.get(id) != Some(&snapshot) { return Err("validation not recorded for current combined state; rerun in manager workspace after last merge/edit".into()); }
                let p = tools::process::execute("read_process",&root,&json!({"process_id":id}),s.perm)?;
                if p["running"] != false || p["exit_code"] != 0 { return Err(format!("validation {id} did not exit successfully")); }
            }
            s.op.validation = Some(json!({"process_ids":ids,"workspace_digest":snapshot,"timestamp":io::timestamp(),"summary":v["summary"]})); s.op.status = Status::Done;
            for id in &s.owned_processes { let _ = tools::process::execute("kill_process",&root,&json!({"process_id":id}),s.perm); }
            let a = s.op.agents.get_mut("manager").unwrap(); a.status = Status::Done; a.completed_at = Some(io::timestamp());
            resources::locks().lock().map_err(|_| "resource lock poisoned")?.release_owner(&owner(s,"manager"));
            json!({"done":true,"validation":s.op.validation})
        },
        _ => return Err("unknown multi-agent operation".into()),
    };
    s.store.save(&s.op)?;
    // Persist before launching. Starting/finishing a worker also persists its transitions.
    scheduler::pump(&mut reg)?;
    Ok(result)
}

pub(super) fn stop_task(s: &mut Session, id: &str, status: Status) -> Result<()> {
    let t = s.op.tasks.get_mut(id).ok_or("unknown task")?;
    t.status = status;
    t.completed_at = Some(io::timestamp());
    if let Some(r) = s.running.get(id) {
        r.stop();
    }
    if let Some(tree) = &t.worktree {
        tools::process::stop_workspace(tree);
        tools::extended::stop_workspace(tree);
    }
    if let Some(a) = t.assigned_agent.clone() {
        let worker = s.op.agents.get_mut(&a).unwrap();
        worker.status = status;
        worker.completed_at = Some(io::timestamp());
        worker.event("Stopped; worktree and branch preserved");
        if !s.running.contains_key(id) {
            resources::locks()
                .lock()
                .map_err(|_| "resource lock poisoned")?
                .release_owner(&owner(s, &a));
        }
    }
    Ok(())
}
pub fn check_worker(id: &Identity, cwd: &Path) -> Result<()> {
    let reg = registry().lock().map_err(|_| "agent registry poisoned")?;
    let s = reg
        .sessions
        .get(&id.root)
        .ok_or("worker service unavailable")?;
    let t = s.op.tasks.get(&id.task).ok_or("worker task unavailable")?;
    if s.op.operation_id != id.operation
        || s.op.status != Status::Working
        || t.status != Status::Working
        || t.assigned_agent.as_deref() != Some(&id.agent)
        || t.worktree.as_deref() != Some(cwd)
    {
        return Err("worker identity/task is not active in this worktree".into());
    }
    Ok(())
}
pub fn claim_tool_resource(cwd: &Path, resource: &str) -> Result<()> {
    let Some(registry) = REG.get() else {
        return Ok(());
    };
    let reg = registry.lock().map_err(|_| "agent registry poisoned")?;
    if reg.sessions.is_empty() {
        return Ok(());
    }
    let identity = super::identity();
    let canonical_cwd = canonical(cwd)?;
    let root = identity
        .as_ref()
        .map(|id| id.root.as_path())
        .unwrap_or(&canonical_cwd);
    if let Some(s) = reg
        .sessions
        .get(root)
        .filter(|s| s.op.status == Status::Working)
    {
        let actor = identity.as_ref().map_or("manager", |id| id.agent.as_str());
        if !resources::locks()
            .lock()
            .map_err(|_| "resource lock poisoned")?
            .acquire(&owner(s, actor), resource)?
        {
            return Err(format!(
                "waiting for shared resource {resource}; retry after the current owner releases it"
            ));
        }
    }
    Ok(())
}
pub(super) fn desktop_lease(cwd: &Path) -> Result<resources::DesktopLease> {
    if let Some(registry) = REG.get() {
        let reg = registry.lock().map_err(|_| "agent registry poisoned")?;
        let identity = super::identity();
        let canonical_cwd = canonical(cwd)?;
        let root = identity
            .as_ref()
            .map(|id| id.root.as_path())
            .unwrap_or(&canonical_cwd);
        if let Some(s) = reg
            .sessions
            .get(root)
            .filter(|s| s.op.status == Status::Working)
        {
            let actor = identity.as_ref().map_or("manager", |id| id.agent.as_str());
            return resources::DesktopLease::acquire(owner(s, actor), true);
        }
    }
    resources::DesktopLease::acquire(
        format!(
            "desktop-call:{}:{}",
            std::process::id(),
            crate::tools::workspace_io::id()
        ),
        false,
    )
}
pub(super) fn finished(id: &Identity, outcome: Result<TaskResult>) {
    let Ok(mut reg) = registry().lock() else {
        return;
    };
    if let Some(s) = reg
        .sessions
        .get_mut(&id.root)
        .filter(|s| s.op.operation_id == id.operation)
    {
        s.running.remove(&id.task);
        let Some(t) = s.op.tasks.get_mut(&id.task) else {
            return;
        };
        if let Some(tree) = &t.worktree {
            tools::process::stop_workspace(tree);
            tools::extended::stop_workspace(tree);
        }
        if t.status == Status::Working {
            match outcome {
                Ok(result) => {
                    if t.result.is_none() {
                        t.result = Some(result);
                    }
                    t.status = Status::Review;
                }
                Err(error) => {
                    t.status = Status::Failed;
                    t.note = error;
                }
            }
        }
        t.completed_at = Some(io::timestamp());
        let a = s.op.agents.get_mut(&id.agent).unwrap();
        a.status = t.status;
        a.completed_at = t.completed_at;
        a.result = t.result.clone();
        a.event(format!("Worker stopped: {:?}; {}", t.status, t.note));
        eprintln!("[agents] {}: {:?}", id.agent, t.status);
        let _ = resources::locks()
            .lock()
            .map(|mut l| l.release_owner(&owner(s, &id.agent)));
        if let Err(e) = s.store.save(&s.op) {
            eprintln!("[agents] cannot persist completion: {e}");
        }
    }
    if let Err(e) = scheduler::pump(&mut reg) {
        eprintln!("[agents] scheduler: {e}");
    }
}
pub(super) fn event(
    id: &Identity,
    call: &crate::protocol::ToolCall,
    result: &crate::protocol::ToolResult,
) {
    if let Ok(mut reg) = registry().lock() {
        if let Some(s) = reg
            .sessions
            .get_mut(&id.root)
            .filter(|s| s.op.operation_id == id.operation)
        {
            if let Some(a) = s.op.agents.get_mut(&id.agent) {
                let path = call.input["path"]
                    .as_str()
                    .map(|s| s.chars().take(256).collect::<String>())
                    .unwrap_or_default();
                let exit = serde_json::from_str::<Value>(&result.content)
                    .ok()
                    .and_then(|v| {
                        v["exit_code"]
                            .as_i64()
                            .or_else(|| v["process"]["exit_code"].as_i64())
                    });
                a.event(format!(
                    "{} {}: {}{}",
                    call.name,
                    path,
                    if result.ok { "completed" } else { "error" },
                    exit.map(|code| format!("; exit_code={code}"))
                        .unwrap_or_default()
                ));
            }
            let _ = s.store.save(&s.op);
        }
    }
}
pub fn record_validation(cwd: &Path, content: &str) {
    let Some(registry) = REG.get() else {
        return;
    };
    if super::identity().is_some() {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(content) else {
        return;
    };
    let Some(id) = v["process_id"]
        .as_str()
        .or_else(|| v["process"]["process_id"].as_str())
    else {
        return;
    };
    let Ok(cwd) = canonical(cwd) else {
        return;
    };
    if let Ok(mut reg) = registry.lock() {
        if let Some(s) = reg
            .sessions
            .get_mut(&cwd)
            .filter(|s| s.op.status == Status::Working)
        {
            if let Ok(processes) =
                tools::process::execute("list_processes", &cwd, &json!({}), s.perm)
            {
                let ids: BTreeSet<_> = processes["processes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["process_id"].as_str().map(str::to_string))
                    .collect();
                s.owned_processes.retain(|id| ids.contains(id));
                s.validation_runs.retain(|id, _| ids.contains(id));
            }
            s.owned_processes.insert(id.into());
            if let Ok(snapshot) = worktrees::capture(&cwd, std::iter::empty()) {
                s.validation_runs
                    .insert(id.into(), worktrees::digest(&snapshot));
            }
        }
    }
}
pub fn progress(root: &Path) -> Option<String> {
    let reg = REG.get()?.lock().ok()?;
    let s = reg.sessions.get(&root.canonicalize().ok()?)?;
    Some(format!(
        "Using {} total agents; {}",
        s.op.total_agents,
        s.op.agents
            .values()
            .map(|a| format!("{}: {:?}", a.name, a.status))
            .collect::<Vec<_>>()
            .join("; ")
    ))
}
pub fn shutdown() {
    let Some(registry) = REG.get() else {
        return;
    };
    if let Ok(mut reg) = registry.lock() {
        for s in reg.sessions.values_mut() {
            let ids: Vec<_> = s.running.keys().cloned().collect();
            for id in ids {
                let _ = stop_task(s, &id, Status::Failed);
            }
            let _ = s.store.save(&s.op);
        }
    }
}
pub fn is_finished(root: &Path) -> bool {
    let Ok(root) = canonical(root) else {
        return false;
    };
    registry().lock().ok().is_some_and(|r| {
        r.sessions
            .get(&root)
            .is_some_and(|s| matches!(s.op.status, Status::Done | Status::Cancelled))
    })
}
