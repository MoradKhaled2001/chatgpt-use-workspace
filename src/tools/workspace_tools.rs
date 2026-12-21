use super::{checkpoint, patch, process, workspace};
use crate::{cli::PermissionMode, protocol::ToolSpec};
use serde_json::{json, Value};
use std::path::Path;

pub const WORKFLOW: &str = "For coding tasks: call workspace_context, then project_instructions for the files you will edit. Give concise visible progress updates at each meaningful phase: current work, findings, changes, validation results and next steps. Search/read relevant code and use existing skills as needed. Check code_intelligence_status before semantic queries; unavailable backends are not evidence of correctness. Before substantial or risky writes create_checkpoint (tiny edits need no checkpoint). Apply coherent multi-file changes with apply_patch, inspect git_diff/git_status, then run diagnostics/tests/build with managed workflow tools or start_process. Poll read_workflow/read_process using next_cursor; running or missing output is NOT success. Iterate on failures until validation passes. Use isolated browser/device checks only when authorized; observe backend prerequisites. Send artifacts via export_file/transfer_file to get a temporary HTTPS download_url. Import attachments via import_chat_file using an allowed URL or chunked upload. share_file/read_shared_file remain internal handles, not public links. Save resumable context with save_task_state. Inspect final structured_diff_review/git_diff/git_status. Report changed files, exact validation commands and observed exit codes, and anything unverified. Never fabricate tool output or claim tests passed without actual successful tool results. Rollback also removes human edits since the checkpoint; use it only when that loss is intended. Use STATUS: CONTINUE while work remains and STATUS: DONE only after required validation and final review.";

pub fn specs() -> Vec<ToolSpec> {
    let entries = [
        ("workspace_context", "Start coding tasks here: bounded workspace, Git, manifests, scripts and instruction discovery. Read-only.", json!({}), vec![]),
        ("project_instructions", "Read root-to-target AGENTS.md instructions before editing. Nested instructions apply under their directory. Read-only, bounded.", json!({"path":{"type":"string","description":"Workspace-relative file or directory; default root."}}), vec![]),
        ("apply_patch", "Apply an atomic-validation multi-file UTF-8 Codex-style patch. Format: *** Begin Patch, *** Add File: path (+lines), *** Update File: path (optional *** Move to: path; @@ hunks with space context/-removed/+added lines), *** Delete File: path, *** End Patch. Exact unique context required; no .git or symlinks. Checkpoint before risky edits. Full profile.", json!({"patch":{"type":"string"}}), vec!["patch"]),
        ("start_process", "Start a background command in the platform shell (PowerShell on Windows), using bash permission and secret policies. Independent cwd/env, not persistent bash state. Returns process_id immediately; use read_process to obtain actual exit status. Full profile.", json!({"command":{"type":"string"},"cwd":{"type":"string"},"env":{"type":"object","additionalProperties":{"type":"string"}},"label":{"type":"string"}}), vec!["command"]),
        ("read_process", "Read bounded incremental stdout/stderr; pass next_cursor as cursor next time. Check running, exit_code, output_complete and truncated. Cursors count UTF-8 output bytes. Full profile.", json!({"process_id":{"type":"string"},"cursor":{"type":"integer","minimum":0},"max_bytes":{"type":"integer","minimum":4,"maximum":65536}}), vec!["process_id"]),
        ("write_process", "Queue stdin text to a managed process; optional newline and close (EOF after queued data). Queueing does not guarantee the child consumed input. Full profile; same interactive approval as shell.", json!({"process_id":{"type":"string"},"data":{"type":"string"},"newline":{"type":"boolean"},"close":{"type":"boolean"}}), vec!["process_id"]),
        ("kill_process", "Terminate only a managed process tree. Close stdin, allow a short grace period, then force termination. Full profile.", json!({"process_id":{"type":"string"}}), vec!["process_id"]),
        ("list_processes", "List this workspace's managed processes only, including labels, times and exit codes. Full profile.", json!({}), vec![]),
        ("create_checkpoint", "Snapshot tracked and nonignored untracked files plus the exact Git index, preserving existing staged/unstaged user work. Requires a normal Git repository rooted at cwd. Persistent outside workspace; full profile.", json!({"label":{"type":"string"}}), vec![]),
        ("list_checkpoints", "List persistent checkpoints for this exact workspace. Full profile.", json!({}), vec![]),
        ("rollback_checkpoint", "Restore checkpoint files and staged state; remove later nonignored files. Also rolls back human edits since checkpoint. Refuses changed HEAD, symlinks, submodules and unsafe paths. Stop writers first. Full profile.", json!({"checkpoint_id":{"type":"string"}}), vec!["checkpoint_id"]),
        ("delete_checkpoint", "Delete checkpoint storage only, never project files. Full profile.", json!({"checkpoint_id":{"type":"string"}}), vec!["checkpoint_id"]),
    ];
    entries.into_iter().map(|(name, description, properties, required)| ToolSpec {
        name: name.into(), description: description.into(),
        input_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
    }).collect()
}

pub fn execute(
    name: &str,
    input: &Value,
    cwd: &Path,
    approved: bool,
    perm: PermissionMode,
) -> Result<String, String> {
    if !specs().iter().any(|s| s.name == name) {
        return Err(format!("unknown tool: {name}"));
    }
    if !approved
        && !super::is_read_only(name)
        && !matches!(name, "read_process" | "list_processes" | "list_checkpoints")
        && !super::prompt_approval(&format!("{name}: workspace action"))
    {
        return Err(format!("{name}: denied by user"));
    }
    let value = match name {
        "workspace_context" => workspace::context(cwd),
        "project_instructions" => workspace::instructions(cwd, input),
        "apply_patch" => patch::apply(cwd, input),
        "start_process" | "read_process" | "write_process" | "kill_process" | "list_processes" => {
            process::execute(name, cwd, input, perm)
        }
        _ => checkpoint::execute(name, cwd, input),
    }?;
    eprintln!("[tools] {name}: completed");
    serde_json::to_string(&value).map_err(|e| e.to_string())
}
