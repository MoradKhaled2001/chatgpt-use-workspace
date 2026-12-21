//! Versioned, bounded operation metadata. No model history or reasoning is stored.
use crate::tools::workspace_io::{self as io, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Idle,
    Assigned,
    Working,
    Blocked,
    Waiting,
    Review,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskResult {
    pub summary: String,
    #[serde(default)]
    pub tests: Vec<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub build: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Agent {
    pub agent_id: String,
    pub name: String,
    pub role: String,
    pub assigned_task: Option<String>,
    pub status: Status,
    pub worktree: Option<PathBuf>,
    pub branch: Option<String>,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub result: Option<TaskResult>,
    pub log: Vec<Event>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub timestamp: u64,
    pub text: String,
}
impl Agent {
    pub fn event(&mut self, text: impl Into<String>) {
        self.log.push(Event {
            timestamp: io::timestamp(),
            text: text.into().chars().take(1024).collect(),
        });
        if self.log.len() > 200 {
            self.log.remove(0);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub task_id: String,
    pub parent_task_id: String,
    pub title: String,
    pub description: String,
    pub assigned_agent: Option<String>,
    pub status: Status,
    pub dependencies: Vec<String>,
    pub resources: Vec<String>,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub attempts: u8,
    pub result: Option<TaskResult>,
    pub base_head: Option<String>,
    pub worktree: Option<PathBuf>,
    pub branch: Option<String>,
    pub review: Option<String>,
    pub reviewed_digest: Option<String>,
    pub integrated_digest: Option<String>,
    #[serde(default)]
    pub files_changed: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub message_id: String,
    pub from: String,
    pub to: String,
    pub task_id: Option<String>,
    pub timestamp: u64,
    pub kind: String,
    pub content: String,
    pub read: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Operation {
    pub version: u32,
    pub operation_id: String,
    pub workspace: PathBuf,
    pub task: String,
    pub total_agents: u8,
    pub status: Status,
    pub created_at: u64,
    pub agents: BTreeMap<String, Agent>,
    pub tasks: BTreeMap<String, Task>,
    pub messages: Vec<Message>,
    pub validation: Option<serde_json::Value>,
}

impl Operation {
    pub fn new(root: &Path, task: String, total_agents: u8) -> Result<Self> {
        super::count(total_agents)?;
        let manager = Agent {
            agent_id: "manager".into(),
            name: "Manager".into(),
            role: "coordination, review, integration and final validation".into(),
            assigned_task: None,
            status: Status::Working,
            worktree: Some(root.to_path_buf()),
            branch: None,
            started_at: Some(io::timestamp()),
            completed_at: None,
            result: None,
            log: vec![],
        };
        Ok(Self {
            version: 1,
            operation_id: io::id(),
            workspace: root.to_path_buf(),
            task,
            total_agents,
            status: Status::Working,
            created_at: io::timestamp(),
            agents: BTreeMap::from([("manager".into(), manager)]),
            tasks: BTreeMap::new(),
            messages: vec![],
            validation: None,
        })
    }
    /// Owned processes die with the previous service; never signal a persisted PID.
    pub fn recover(&mut self) {
        for a in self.agents.values_mut().filter(|a| a.agent_id != "manager") {
            if matches!(
                a.status,
                Status::Working | Status::Assigned | Status::Waiting | Status::Blocked
            ) {
                a.status = Status::Failed;
                a.event("Service restarted: worker disconnected; worktree preserved. Explicit restart required.");
            }
        }
        for t in self.tasks.values_mut() {
            if matches!(
                t.status,
                Status::Working | Status::Assigned | Status::Waiting | Status::Blocked
            ) {
                t.status = Status::Failed;
                t.note =
                    "Service restarted; inspect preserved work before restart_worker/reassign_task"
                        .into();
            }
        }
    }
}

pub fn home() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("CHATGPT_USE_AGENT_STATE_DIR") {
        let path = PathBuf::from(path);
        if !path.is_absolute() || path.parent().is_none() {
            return Err(
                "CHATGPT_USE_AGENT_STATE_DIR must be an absolute directory below a filesystem root"
                    .into(),
            );
        }
        return Ok(path);
    }
    crate::platform::home_dir()
        .map(|p| p.join(".chatgpt-use/agents"))
        .ok_or("home directory unavailable".into())
}
pub fn key(root: &Path) -> String {
    format!("{:x}", Sha256::digest(root.to_string_lossy().as_bytes()))
}

/// Single writer per workspace, across processes. File lock released by the OS on crash.
pub struct Store {
    pub dir: PathBuf,
    _lease: fs::File,
}
impl Store {
    pub fn open(base: &Path, root: &Path) -> Result<Self> {
        let dir = base.join(key(root));
        if base
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
        {
            return Err("state root cannot contain parent traversal".into());
        }
        reject_links(&dir)?;
        let existing = dir
            .ancestors()
            .find(|p| p.exists())
            .ok_or("state path has no existing ancestor")?;
        if existing
            .canonicalize()
            .map_err(|e| e.to_string())?
            .starts_with(root.canonicalize().map_err(|e| e.to_string())?)
        {
            return Err("agent state/worktrees must be outside the project working tree".into());
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        reject_links(&dir)?;
        let dir = dir.canonicalize().map_err(|e| e.to_string())?;
        if dir.starts_with(root.canonicalize().map_err(|e| e.to_string())?) {
            return Err("agent state/worktrees must be outside the project working tree".into());
        }
        let lock = dir.join("owner.lock");
        if lock.exists() {
            reject_links(&lock)?;
        }
        let lease = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|e| e.to_string())?;
        lease
            .try_lock()
            .map_err(|e| format!("another multi-agent service owns this workspace: {e}"))?;
        Ok(Self { dir, _lease: lease })
    }
    pub fn load(&self) -> Result<Option<Operation>> {
        let path = self.dir.join("state.json");
        if !path.exists() {
            return Ok(None);
        }
        reject_links(&path)?;
        let mut op: Operation = serde_json::from_slice(&io::read(&path, 16 * 1024 * 1024)?)
            .map_err(|e| format!("invalid operation state: {e}"))?;
        if op.version != 1 {
            return Err("unsupported multi-agent state version".into());
        }
        super::count(op.total_agents)?;
        if op.agents.len() > op.total_agents as usize
            || !op.agents.contains_key("manager")
            || op.tasks.len() > 64
            || op.messages.len() > 500
        {
            return Err("invalid persisted registry bounds".into());
        }
        for (id, t) in &op.tasks {
            if id != &t.task_id
                || id.len() != 32
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
                || t.assigned_agent
                    .as_ref()
                    .is_some_and(|a| !op.agents.contains_key(a))
                || t.dependencies
                    .iter()
                    .any(|d| d == id || !op.tasks.contains_key(d))
            {
                return Err("invalid persisted task references".into());
            }
        }
        op.recover();
        Ok(Some(op))
    }
    pub fn save(&self, op: &Operation) -> Result<()> {
        let data = serde_json::to_vec(op).map_err(|e| e.to_string())?;
        if data.len() > 16 * 1024 * 1024 {
            return Err("operation metadata exceeds 16 MiB".into());
        }
        publish(&self.dir.join("state.json"), &data)
    }
    pub fn archive(&self, op: &Operation) -> Result<()> {
        if op.tasks.values().any(|t| t.worktree.is_some()) {
            return Err("retained worktrees exist; review/cleanup or explicitly discard them before a new operation".into());
        }
        let dir = self.dir.join("history");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        reject_links(&dir)?;
        if fs::read_dir(&dir).map_err(|e| e.to_string())?.count() >= 20 {
            return Err("20 retained operations; explicitly archive/remove old history files before starting another operation".into());
        }
        if op.operation_id.len() != 32 || !op.operation_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid operation id".into());
        }
        let path = dir.join(format!("{}.json", op.operation_id));
        if !path.exists() {
            publish(&path, &serde_json::to_vec(op).map_err(|e| e.to_string())?)?;
        }
        Ok(())
    }
}

pub fn reject_links(path: &Path) -> Result<()> {
    for p in path.ancestors() {
        if let Ok(m) = fs::symlink_metadata(p) {
            #[cfg(windows)]
            let link = {
                use std::os::windows::fs::MetadataExt;
                m.file_attributes() & 0x400 != 0
            };
            #[cfg(not(windows))]
            let link = m.file_type().is_symlink();
            if link {
                return Err(format!(
                    "symlink/reparse state path rejected: {}",
                    p.display()
                ));
            }
        }
    }
    Ok(())
}
pub fn publish(path: &Path, data: &[u8]) -> Result<()> {
    reject_links(path)?;
    let temp = path.with_extension(format!("{}.tmp", io::id()));
    let outcome = (|| {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        f.write_all(data)
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_file(temp);
    outcome
}
