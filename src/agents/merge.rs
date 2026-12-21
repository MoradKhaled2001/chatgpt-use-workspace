//! Manager-only review and optimistic, all-files-preflight integration.
use super::{
    state::{Status, Task},
    worktrees::*,
};
use crate::tools::workspace_io::{self as io, Result};
use serde_json::{json, Value};
use std::path::Path;

pub fn review(store: &Path, task: &mut Task, decision: &str) -> Result<Value> {
    if !matches!(task.status, Status::Review | Status::Failed) {
        return Err("review requires a stopped worker result".into());
    }
    let path = verify(store, task)?;
    let base = baseline(store, task)?;
    let current = capture(&path, base.keys().cloned())?;
    let changes = delta(&base, &current)?;
    let fingerprint = digest(&current);
    task.files_changed = changes.iter().map(|c| c.name.clone()).collect();
    // Return bounded text previews; binary files get sizes only. Full files are available via read_worker_file.
    let mut budget = 48 * 1024;
    let files: Vec<_> = changes.iter().map(|c| {
        let mut preview = |data: &Option<Vec<u8>>| -> Option<String> { let text = std::str::from_utf8(data.as_deref()?).ok()?; let out: String = text.chars().take(budget.min(2048)).collect(); budget = budget.saturating_sub(out.len()); Some(out) };
        json!({"path":c.name,"before_bytes":c.before.as_ref().map(Vec::len),"after_bytes":c.after.as_ref().map(Vec::len),"before_preview":preview(&c.before),"after_preview":preview(&c.after)})
    }).collect();
    match decision {
        "inspect" => {}
        "accept" => {
            if task.result.is_none() {
                return Err("no submitted result; review failure before accepting".into());
            }
            task.review = Some("accepted".into());
            task.reviewed_digest = Some(fingerprint.clone());
        }
        "request_changes" => {
            task.review = Some("changes_requested".into());
            task.reviewed_digest = None;
        }
        "reject" => {
            task.review = Some("rejected".into());
            task.reviewed_digest = None;
        }
        _ => return Err("decision must be inspect, accept, request_changes or reject".into()),
    }
    Ok(
        json!({"task_id":task.task_id,"branch":task.branch,"worktree":path,"digest":fingerprint,"decision":decision,"files":files,"result":task.result,"review_checklist":["requirements","tests and build evidence","architecture impact","debug code","conflicts"],"note":"Previews are truncated; inspect full changed files before acceptance. No commits are created."}),
    )
}
pub fn integrate(root: &Path, store: &Path, task: &mut Task) -> Result<Value> {
    if task.status != Status::Review || task.review.as_deref() != Some("accepted") {
        return Err("manager acceptance required before integration".into());
    }
    let path = verify(store, task)?;
    let base = baseline(store, task)?;
    let current = capture(&path, base.keys().cloned())?;
    let fingerprint = digest(&current);
    if task.reviewed_digest.as_deref() != Some(&fingerprint) {
        return Err("worker changed since review; review again".into());
    }
    let changes = delta(&base, &current)?;
    let main = capture(root, base.keys().chain(current.keys()).cloned())?;
    let conflicts: Vec<_> = changes
        .iter()
        .filter(|c| {
            main.get(&c.name) != base.get(&c.name) && main.get(&c.name) != current.get(&c.name)
        })
        .map(|c| c.name.clone())
        .collect();
    if !conflicts.is_empty() {
        task.note = format!("integration conflicts: {}", conflicts.join(", "));
        return Ok(
            json!({"merged":false,"conflicts":conflicts,"resolution":"Preserved all files. Resolve intentionally in the manager workspace, making each conflicting path match the reviewed worker file, then retry; or request_changes and review again."}),
        );
    }
    let changes: Vec<_> = changes
        .into_iter()
        .filter(|c| main.get(&c.name) != current.get(&c.name))
        .collect();
    let changed: Vec<_> = changes.iter().map(|c| c.name.clone()).collect();
    io::commit(root, &changes)?;
    task.integrated_digest = Some(fingerprint);
    task.status = Status::Done;
    task.completed_at = Some(io::timestamp());
    Ok(
        json!({"merged":true,"task_id":task.task_id,"files":changed,"final_validation_required":true,"committed":false}),
    )
}
