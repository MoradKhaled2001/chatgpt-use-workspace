use super::{
    manager::{owner, Registry},
    resources,
    state::Status,
    worker, worktrees, Identity,
};
use crate::tools::workspace_io::{self as io, Result};

pub(super) fn capacity(total_agents: u8, operation_active: usize, global_active: usize) -> usize {
    (total_agents.saturating_sub(1) as usize)
        .saturating_sub(operation_active)
        .min(4usize.saturating_sub(global_active))
}

/// Calls never wait for a model turn. Ready tasks launch independent transports;
/// provider/browser turns retain the existing global surface lock.
pub(super) fn pump(reg: &mut Registry) -> Result<()> {
    let mut active = reg
        .sessions
        .values()
        .map(|s| s.running.len())
        .sum::<usize>();
    for (root, s) in &mut reg.sessions {
        if s.op.status != Status::Working {
            continue;
        }
        let ready: Vec<_> =
            s.op.tasks
                .values()
                .filter(|t| s.op.ready(t))
                .map(|t| t.task_id.clone())
                .collect();
        for id in ready {
            if capacity(s.op.total_agents, s.running.len(), active) == 0 {
                break;
            }
            let agent = s.op.tasks[&id]
                .assigned_agent
                .clone()
                .ok_or("ready task has no worker")?;
            let lease_owner = owner(s, &agent);
            let names = s.op.tasks[&id].resources.clone();
            {
                let mut locks = resources::locks()
                    .lock()
                    .map_err(|_| "resource lock poisoned")?;
                if !locks.acquire_all(&lease_owner, &names)? {
                    s.op.tasks.get_mut(&id).unwrap().note = "waiting for resource lease".into();
                    continue;
                }
                let mut slot = false;
                for n in 0..4 {
                    if locks.acquire(&lease_owner, &format!("internal:ai-worker-slot:{n}"))? {
                        slot = true;
                        break;
                    }
                }
                if !slot {
                    locks.release_owner(&lease_owner);
                    continue;
                }
            }
            let t = s.op.tasks.get_mut(&id).unwrap();
            let prepare = worktrees::create(root, &s.store.dir, &s.op.operation_id, t);
            if let Err(e) = prepare {
                t.status = Status::Failed;
                t.note = e;
                let a = s.op.agents.get_mut(&agent).unwrap();
                a.status = Status::Failed;
                a.worktree = t.worktree.clone();
                a.branch = t.branch.clone();
                a.event(format!("Worktree setup failed: {}", t.note));
                resources::locks()
                    .lock()
                    .map_err(|_| "resource lock poisoned")?
                    .release_owner(&lease_owner);
                s.store.save(&s.op)?;
                continue;
            }
            t.attempts += 1;
            t.status = Status::Working;
            t.started_at = Some(io::timestamp());
            let identity = Identity {
                root: root.clone(),
                operation: s.op.operation_id.clone(),
                agent: agent.clone(),
                task: id.clone(),
            };
            let a = s.op.agents.get_mut(&agent).unwrap();
            a.status = Status::Working;
            a.started_at = t.started_at;
            a.worktree = t.worktree.clone();
            a.branch = t.branch.clone();
            a.event(format!(
                "Starting isolated AI session for {} (attempt {})",
                t.title, t.attempts
            ));
            let launch = worker::Launch {
                identity,
                cwd: t.worktree.clone().unwrap(),
                task: format!(
                    "Overall user request and constraints: {}\nRole: {}\nTask: {}\n{}\nManager feedback: {}\nExisting result: {}",
                    s.op.task,
                    a.role,
                    t.title,
                    t.description,
                    t.note,
                    t.result.as_ref().map_or("", |r| r.summary.as_str())
                ),
                model: s.model.clone(),
                auto_approve: s.auto_approve,
                perm: s.perm,
                attempt: t.attempts,
            };
            // Crash between save and spawn becomes a recoverable disconnected task.
            s.store.save(&s.op)?;
            match worker::spawn(launch) {
                Ok(running) => {
                    s.running.insert(id, running);
                    active += 1;
                    eprintln!("[agents] {agent}: working in isolated worktree");
                }
                Err(e) => {
                    let t = s.op.tasks.get_mut(&id).unwrap();
                    t.status = Status::Failed;
                    t.note = e;
                    let a = s.op.agents.get_mut(&agent).unwrap();
                    a.status = Status::Failed;
                    a.event(format!("Launch failed: {}", t.note));
                    resources::locks()
                        .lock()
                        .map_err(|_| "resource lock poisoned")?
                        .release_owner(&lease_owner);
                    s.store.save(&s.op)?;
                }
            }
        }
    }
    Ok(())
}
