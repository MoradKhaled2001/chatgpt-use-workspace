//! Optional Node extension worker. Rust owns profiles, approval, schema validation,
//! bounded IPC, lifetime and process trees; worker modules own backend protocols.
use super::{process, workspace_io::Result};
use crate::{cli::PermissionMode, protocol::ToolSpec};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{mpsc, Mutex, OnceLock},
    time::Duration,
};

const SOURCE: &str = concat!(
    include_str!("extended/core.js"),
    "\n",
    include_str!("extended/files.js"),
    "\n",
    include_str!("extended/dev.js"),
    "\n",
    include_str!("extended/project.js"),
    "\n",
    include_str!("extended/android.js"),
    "\n",
    include_str!("extended/desktop.js"),
    "\n",
    include_str!("extended/browser.js"),
    "\n",
    include_str!("extended/visual.js"),
    "\n",
    include_str!("extended/audio.js"),
    "\n",
    include_str!("extended/integrations.js"),
    "\n",
    include_str!("extended/lsp.js"),
    "\n",
    include_str!("extended/utilities.js")
);
fn catalog() -> &'static Vec<Value> {
    static C: OnceLock<Vec<Value>> = OnceLock::new();
    C.get_or_init(|| {
        serde_json::from_str(include_str!("extended/catalog.json")).expect("embedded tool catalog")
    })
}
pub fn specs() -> Vec<ToolSpec> {
    catalog()
        .iter()
        .map(|v| ToolSpec {
            name: v["name"].as_str().unwrap().into(),
            description: v["description"].as_str().unwrap().into(),
            input_schema: v["input_schema"].clone(),
        })
        .collect()
}
pub fn contains(name: &str) -> bool {
    catalog().iter().any(|v| v["name"] == name)
}
pub fn read_only(name: &str) -> bool {
    catalog()
        .iter()
        .any(|v| v["name"] == name && v["read_only"] == true)
}
pub(super) static ROOTS: OnceLock<Vec<PathBuf>> = OnceLock::new();
pub fn configure_roots(roots: &[PathBuf]) -> Result<()> {
    let mut allowed = Vec::new();
    for root in roots {
        let p = root
            .canonicalize()
            .map_err(|e| format!("allowed root: {e}"))?;
        if !p.is_dir() || p.parent().is_none() {
            return Err("allowed roots must be directories below disk/filesystem root".into());
        }
        if p.components()
            .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git"))
        {
            return Err(".git cannot be an allowed root".into());
        }
        allowed.push(p);
    }
    ROOTS
        .set(allowed)
        .map_err(|_| "allowed roots already configured".into())
}
struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    replies: mpsc::Receiver<std::io::Result<String>>,
    tree: process::Tree,
    script: PathBuf,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stdin.take();
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.tree.terminate();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.script);
    }
}
impl Worker {
    fn start(root: &Path, perm: PermissionMode) -> Result<Self> {
        // A file avoids Windows' 32K command-line limit. Content is the embedded,
        // immutable worker, never project-authored JavaScript.
        let script = std::env::temp_dir().join(format!(
            "chatgpt-use-worker-{}.cjs",
            super::workspace_io::id()
        ));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&script)
            .map_err(|e| e.to_string())?;
        file.write_all(SOURCE.as_bytes())
            .map_err(|e| e.to_string())?;
        drop(file);
        // Resolve from absolute host PATH entries before setting project cwd;
        // never let a workspace node.exe shadow the trusted runtime in read-only mode.
        let node = std::env::var_os("PATH").and_then(|p| {
            std::env::split_paths(&p)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(if cfg!(windows) { "node.exe" } else { "node" }))
                .filter_map(|p| p.canonicalize().ok())
                .find(|p| p.is_file() && !p.starts_with(root))
        });
        let node = match node {
            Some(p) => p,
            None => {
                let _ = std::fs::remove_file(&script);
                return Err("Node runtime not found on trusted host PATH".into());
            }
        };
        let mut cmd = Command::new(node);
        cmd.arg(&script)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        super::apply_env_filter(&mut cmd, perm);
        // Avoid arbitrary JS preload injection even when the runtime inherits env.
        cmd.env_remove("NODE_OPTIONS");
        cmd.env_remove("CHATGPT_USE_IMPORT_URLS");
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
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&script);
                return Err(format!("Node >=22 required for extended tools: {e}"));
            }
        };
        let tree = match process::Tree::attach(&child) {
            Ok(t) => t,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&script);
                return Err(e);
            }
        };
        let stdin = child.stdin.take().ok_or("worker stdin unavailable")?;
        let out = child.stdout.take().ok_or("worker stdout unavailable")?;
        let (tx, replies) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(out);
            loop {
                let mut bytes = Vec::new();
                use std::io::Read;
                let r = reader
                    .by_ref()
                    .take(2 * 1024 * 1024 + 2)
                    .read_until(b'\n', &mut bytes);
                match r {
                    Ok(0) => break,
                    Ok(_) if bytes.len() > 2 * 1024 * 1024 + 1 => {
                        let _ = tx.send(Err(std::io::Error::other("worker response too large")));
                        break;
                    }
                    Ok(_) => {
                        if tx
                            .send(String::from_utf8(bytes).map_err(std::io::Error::other))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
            replies,
            tree,
            script,
        })
    }
    fn call(&mut self, q: Value) -> Result<Value> {
        let mut bytes = serde_json::to_vec(&q).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        self.stdin
            .as_mut()
            .ok_or("worker stdin closed")?
            .write_all(&bytes)
            .map_err(|e| e.to_string())?;
        let line = self
            .replies
            .recv_timeout(Duration::from_secs(30))
            .map_err(|e| {
                format!(
                    "extension worker failed or timed out: {e}; session handles will be discarded"
                )
            })?
            .map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        Ok(v)
    }
}
fn workers() -> &'static Mutex<BTreeMap<PathBuf, Worker>> {
    static W: OnceLock<Mutex<BTreeMap<PathBuf, Worker>>> = OnceLock::new();
    W.get_or_init(Default::default)
}
pub struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        shutdown();
    }
}
pub fn shutdown() {
    if let Ok(mut w) = workers().lock() {
        w.clear();
    }
}
pub fn stop_workspace(root: &Path) {
    if let Ok(mut w) = workers().lock() {
        w.remove(root);
    }
}
fn invoke(name: &str, input: &Value, root: &Path, perm: PermissionMode) -> Result<Value> {
    let canonical = root.canonicalize().map_err(|e| e.to_string())?;
    let mut workers = workers().lock().map_err(|_| "worker lock poisoned")?;
    if !workers.contains_key(&canonical) {
        if workers.len() >= 5 {
            return Err("five extension workspaces active; stop an inactive workspace before starting another".into());
        }
        workers.insert(canonical.clone(), Worker::start(&canonical, perm)?);
    }
    let mode = match perm {
        PermissionMode::Safe => "safe",
        PermissionMode::Trusted => "trusted",
        PermissionMode::Dangerous => "dangerous",
    };
    let reply=workers.get_mut(&canonical).unwrap().call(json!({"root":canonical,"roots":ROOTS.get().cloned().unwrap_or_default(),"permission":mode,"name":name,"input":input,"import_urls":std::env::var("CHATGPT_USE_IMPORT_URLS").unwrap_or_else(|_|"[]".into())}));
    let v = match reply {
        Ok(v) => v,
        Err(e) => {
            workers.remove(&canonical);
            return Err(e);
        }
    };
    if v["ok"] != true {
        return Err(v["error"].as_str().unwrap_or("backend failed").into());
    }
    Ok(v["result"].clone())
}
fn quote(s: &str) -> String {
    if cfg!(windows) {
        format!("'{}'", s.replace('\'', "''"))
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}
pub fn execute(
    name: &str,
    input: &Value,
    root: &Path,
    approved: bool,
    perm: PermissionMode,
) -> Result<String> {
    let spec = catalog()
        .iter()
        .find(|s| s["name"] == name)
        .ok_or("unknown extension")?;
    if spec["requires_trusted"] == true && matches!(perm, PermissionMode::Safe) {
        return Err(format!(
            "{name} requires trusted or dangerous permission mode"
        ));
    }
    let validator = jsonschema::validator_for(&spec["input_schema"]).map_err(|e| e.to_string())?;
    if !validator.is_valid(input) {
        return Err(format!(
            "invalid arguments for {name}; follow the tools/list input schema"
        ));
    }
    if !approved
        && !read_only(name)
        && !super::prompt_approval(&format!("{name}: workspace extension"))
    {
        return Err("denied by user".into());
    }
    // Hold the existing OS-backed resource lease through observation, action and verification.
    let _desktop_lease = if name.starts_with("computer_") || name.starts_with("figma_") {
        Some(crate::agents::desktop_lease(root)?)
    } else {
        None
    };
    let result = match name {
        "export_file" | "revoke_export" | "list_exports" => {
            super::transfer::execute(name, input, root)?
        }
        "transfer_file" if input["direction"] == "to_chat" => {
            super::transfer::execute("export_file", input, root)?
        }
        "list_servers" => process::execute("list_processes", root, input, perm)?,
        "kill_server" | "stop_logcat_session" => {
            process::execute("kill_process", root, input, perm)?
        }
        "read_logcat_session" => process::execute("read_process", root, input, perm)?,
        "read_workflow" => {
            let p = process::execute("read_process", root, input, perm)?;
            invoke(name, &json!({"process_result":p}), root, perm)?
        }
        _ => {
            let plan = invoke(name, input, root, perm)?;
            if let Some(argv) = plan.get("argv").and_then(Value::as_array) {
                let args: Vec<&str> = argv
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .ok_or_else(|| "invalid backend command plan".to_string())
                    })
                    .collect::<Result<_>>()?;
                let command = format!(
                    "{}{}",
                    if cfg!(windows) { "& " } else { "" },
                    args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
                );
                let p = process::execute(
                    "start_process",
                    root,
                    &json!({"command":command,"cwd":plan["cwd"],"label":plan["label"]}),
                    perm,
                )?;
                json!({"process_id":p["process_id"],"process":p,"plan":plan,"status":"running; poll read_workflow/read_process"})
            } else {
                plan
            }
        }
    };
    eprintln!("[tools] {name}: completed");
    serde_json::to_string(&result).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_schemas_reject_ambiguous_targets_and_unsafe_coordinates() {
        for (name, input) in [
            ("computer_click", json!({"selector":"Save"})),
            (
                "computer_click",
                json!({"selector":"Save","app":"Figma","hwnd":"42"}),
            ),
            (
                "computer_click",
                json!({"selector":"Save","hwnd":"not-a-handle"}),
            ),
            (
                "computer_pointer",
                json!({"x":1.5,"y":0,"expected_hwnd":"42","confirm":true,"fallback_reason":"canvas"}),
            ),
            (
                "computer_pointer",
                json!({"x":100001,"y":0,"expected_hwnd":"42","confirm":true,"fallback_reason":"canvas"}),
            ),
            (
                "computer_pointer",
                json!({"x":1,"y":0,"expected_hwnd":"42","confirm":true,"fallback_reason":"canvas","action":"unsafe"}),
            ),
        ] {
            let schema = &catalog().iter().find(|v| v["name"] == name).unwrap()["input_schema"];
            assert!(
                !jsonschema::validator_for(schema).unwrap().is_valid(&input),
                "{name}: {input}"
            );
        }
    }
    #[test]
    fn catalog_is_unique_and_valid() {
        let mut names = std::collections::BTreeSet::new();
        for v in catalog() {
            assert!(names.insert(v["name"].as_str().unwrap()));
            jsonschema::validator_for(&v["input_schema"]).unwrap();
            assert!(!(v["read_only"] == true && v["requires_trusted"] == true));
        }
        assert!(names.len() > 90);
    }
    #[test]
    fn safe_mode_blocks_backends_before_spawn() {
        for v in catalog().iter().filter(|v| v["requires_trusted"] == true) {
            let name = v["name"].as_str().unwrap();
            assert!(!read_only(name));
            let mut input = serde_json::Map::new();
            for key in v["input_schema"]["required"].as_array().unwrap() {
                let key = key.as_str().unwrap();
                let value = match v["input_schema"]["properties"][key]["type"].as_str() {
                    Some("integer") => json!(1),
                    Some("boolean") => json!(true),
                    Some("array") => json!([]),
                    Some("object") => json!({}),
                    _ => json!("fixture"),
                };
                input.insert(key.into(), value);
            }
            let error = execute(
                name,
                &Value::Object(input),
                Path::new("nonexistent-test-root"),
                true,
                PermissionMode::Safe,
            )
            .unwrap_err();
            assert!(error.contains("requires trusted"), "{name}: {error}");
        }
    }
    #[test]
    fn shell_quote_escapes_single_quotes() {
        let q = quote("a'b;$(secret)");
        if cfg!(windows) {
            assert_eq!(q, "'a''b;$(secret)'");
        } else {
            assert_eq!(q, "'a'\"'\"'b;$(secret)'");
        }
    }
}
