//! One-level task graph. Dependencies must already exist, making cycles impossible.
use super::state::*;
use crate::tools::workspace_io::{self as io, Result};

impl Operation {
    pub fn create_task(
        &mut self,
        title: String,
        description: String,
        dependencies: Vec<String>,
        resources: Vec<String>,
    ) -> Result<String> {
        let resources = resources
            .iter()
            .map(|s| super::resources::public_name(s))
            .collect::<Result<Vec<_>>>()?;
        if self.tasks.len() >= 64 {
            return Err("operation task limit is 64".into());
        }
        if dependencies.iter().any(|d| !self.tasks.contains_key(d)) {
            return Err("dependency must be an existing task in this operation".into());
        }
        let id = io::id();
        self.tasks.insert(
            id.clone(),
            Task {
                task_id: id.clone(),
                parent_task_id: self.operation_id.clone(),
                title,
                description,
                assigned_agent: None,
                status: Status::Idle,
                dependencies,
                resources,
                created_at: io::timestamp(),
                started_at: None,
                completed_at: None,
                attempts: 0,
                result: None,
                base_head: None,
                worktree: None,
                branch: None,
                review: None,
                reviewed_digest: None,
                integrated_digest: None,
                files_changed: vec![],
                note: String::new(),
            },
        );
        Ok(id)
    }
    pub fn register(&mut self, name: String, role: String) -> Result<String> {
        if self.agents.len() >= self.total_agents as usize {
            return Err(format!(
                "capacity is {} total agents including manager",
                self.total_agents
            ));
        }
        let id = format!("worker-{}", self.agents.len());
        self.agents.insert(
            id.clone(),
            Agent {
                agent_id: id.clone(),
                name,
                role,
                assigned_task: None,
                status: Status::Idle,
                worktree: None,
                branch: None,
                started_at: None,
                completed_at: None,
                result: None,
                log: vec![],
            },
        );
        Ok(id)
    }
    pub fn assign(&mut self, task: &str, agent: &str) -> Result<()> {
        if agent == "manager" {
            return Err("manager works directly; assign_task is for worker workstreams".into());
        }
        let a = self.agents.get(agent).ok_or("unknown agent")?;
        if a.assigned_task.as_ref().is_some_and(|id| {
            self.tasks
                .get(id)
                .is_some_and(|t| !matches!(t.status, Status::Done | Status::Cancelled))
        }) {
            return Err(
                "worker has unresolved work; integrate or cancel it before assigning another task"
                    .into(),
            );
        }
        let t = self.tasks.get_mut(task).ok_or("unknown task")?;
        if t.status != Status::Idle {
            return Err("only an idle task can be assigned".into());
        }
        t.assigned_agent = Some(agent.into());
        t.status = Status::Waiting;
        let a = self.agents.get_mut(agent).unwrap();
        a.assigned_task = Some(task.into());
        a.status = Status::Waiting;
        a.event(format!(
            "Assigned task {task}; waiting for dependencies/resources"
        ));
        Ok(())
    }
    pub fn ready(&self, task: &Task) -> bool {
        task.status == Status::Waiting
            && task
                .dependencies
                .iter()
                .all(|id| self.tasks.get(id).is_some_and(|t| t.status == Status::Done))
    }
    pub fn restart(&mut self, task: &str) -> Result<()> {
        let t = self.tasks.get_mut(task).ok_or("unknown task")?;
        if !matches!(t.status, Status::Failed | Status::Review | Status::Blocked) {
            return Err("restart requires a stopped failed/review/blocked task".into());
        }
        if t.attempts >= 3 {
            return Err("retry limit reached (three attempts per task)".into());
        }
        t.status = Status::Waiting;
        if let Some(previous) = t.result.take() {
            t.note = format!(
                "{}\nPrior attempt summary (revalidate all tests): {}",
                t.note.chars().take(8192).collect::<String>(),
                previous.summary.chars().take(8192).collect::<String>()
            );
        }
        t.files_changed.clear();
        t.review = None;
        t.reviewed_digest = None;
        t.completed_at = None;
        let a = self
            .agents
            .get_mut(t.assigned_agent.as_deref().ok_or("task unassigned")?)
            .ok_or("unknown agent")?;
        a.status = Status::Waiting;
        a.completed_at = None;
        a.result = None;
        a.event("Restart requested; retaining task worktree and prior edits");
        Ok(())
    }
}
