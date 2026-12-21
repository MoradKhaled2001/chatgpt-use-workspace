//! Session-scoped managed processes with bounded stream buffers and tree ownership.
use super::workspace_io::{self as io, Result};
use crate::cli::PermissionMode;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        mpsc::{self, SyncSender},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const BUFFER_LIMIT: usize = 1024 * 1024;
const READ_LIMIT: usize = 64 * 1024;
const PROCESS_LIMIT: usize = 32;

#[derive(Default)]
struct Buffer {
    chunks: VecDeque<(u64, bool, Vec<u8>)>,
    end: u64,
    bytes: usize,
    closed: usize,
}
impl Buffer {
    fn push(&mut self, stderr: bool, bytes: &[u8]) {
        let offset = self.end;
        self.end += bytes.len() as u64;
        self.chunks.push_back((offset, stderr, bytes.to_vec()));
        self.bytes += bytes.len();
        while self.bytes > BUFFER_LIMIT {
            if let Some((_, _, b)) = self.chunks.pop_front() {
                self.bytes -= b.len();
            }
        }
    }
    fn read(&self, cursor: u64, max: usize) -> Result<Value> {
        if cursor > self.end {
            return Err("cursor exceeds available output".into());
        }
        let first = self.chunks.front().map_or(self.end, |c| c.0);
        let mut next = cursor.max(first);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut left = max;
        for (start, stderr, bytes) in &self.chunks {
            let end = *start + bytes.len() as u64;
            if end <= next {
                continue;
            }
            let from = next.saturating_sub(*start) as usize;
            if from < bytes.len() && bytes[from] & 0xc0 == 0x80 {
                return Err("cursor is not on a UTF-8 boundary; use next_cursor".into());
            }
            let mut count = (bytes.len() - from).min(left);
            // Every stored chunk is valid UTF-8; avoid splitting a scalar across reads.
            while count > 0 && from + count < bytes.len() && bytes[from + count] & 0xc0 == 0x80 {
                count -= 1;
            }
            if count == 0 {
                break;
            }
            if *stderr {
                err.extend_from_slice(&bytes[from..from + count]);
            } else {
                out.extend_from_slice(&bytes[from..from + count]);
            }
            next = *start + (from + count) as u64;
            left -= count;
            if left == 0 || from + count < bytes.len() {
                break;
            }
        }
        Ok(
            json!({"stdout":String::from_utf8_lossy(&out),"stderr":String::from_utf8_lossy(&err),"next_cursor":next,"truncated":cursor<first,"output_complete":self.closed==2 && next==self.end}),
        )
    }
}

fn pump(mut stream: impl Read + Send + 'static, stderr: bool, buffer: Arc<Mutex<Buffer>>) {
    std::thread::spawn(move || {
        let mut data = [0; 4096];
        let mut pending = Vec::new();
        loop {
            match stream.read(&mut data) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&data[..n]);
                    let complete = match std::str::from_utf8(&pending) {
                        Ok(_) => pending.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(),
                        Err(_) => pending.len(),
                    };
                    if complete > 0 {
                        let text = String::from_utf8_lossy(&pending[..complete]);
                        if let Ok(mut b) = buffer.lock() {
                            b.push(stderr, text.as_bytes());
                        } else {
                            break;
                        }
                        pending.drain(..complete);
                    }
                }
            }
        }
        if let Ok(mut b) = buffer.lock() {
            if !pending.is_empty() {
                b.push(stderr, String::from_utf8_lossy(&pending).as_bytes());
            }
            b.closed += 1;
        }
    });
}

#[cfg(windows)]
pub(crate) struct Tree(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
unsafe impl Send for Tree {}
// A job handle is an immutable kernel reference; TerminateJobObject is thread-safe.
// Drop runs only after the last owning Arc releases it.
#[cfg(windows)]
unsafe impl Sync for Tree {}
#[cfg(windows)]
impl Tree {
    pub(crate) fn attach(child: &Child) -> Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{Foundation::CloseHandle, System::JobObjects::*};
        // The shell blocks on its startup stdin handshake until assignment succeeds.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(handle, child.as_raw_handle() as _) == 0
            {
                let error = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(format!("cannot own process tree: {error}"));
            }
            Ok(Self(handle))
        }
    }
    pub(crate) fn terminate(&self) {
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
        }
    }
}
#[cfg(windows)]
impl Drop for Tree {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(unix)]
pub(crate) struct Tree(u32);
#[cfg(unix)]
impl Tree {
    pub(crate) fn attach(child: &Child) -> Result<Self> {
        Ok(Self(child.id()))
    }
    fn signal(&self, signal: i32) {
        // A negative PID targets only the process group created for this command.
        unsafe {
            libc::kill(-(self.0 as libc::pid_t), signal);
        }
    }
    pub(crate) fn terminate(&self) {
        self.signal(libc::SIGKILL);
    }
}

struct Managed {
    id: String,
    root: PathBuf,
    label: Option<String>,
    command: String,
    started: u64,
    finished: Option<u64>,
    child: Child,
    tree: Option<Tree>,
    input: Option<SyncSender<Option<Vec<u8>>>>,
    buffer: Arc<Mutex<Buffer>>,
    exit: Option<i32>,
}
impl Managed {
    fn poll(&mut self) -> Result<()> {
        if self.exit.is_none() {
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())? {
                self.exit = Some(status.code().unwrap_or(-1));
                self.finished = Some(io::timestamp());
                self.input.take();
                // A shell exit ends this managed command's ownership lifetime.
                if let Some(tree) = self.tree.take() {
                    tree.terminate();
                }
                eprintln!("[tools] process {} exited: {:?}", self.id, self.exit);
            }
        }
        Ok(())
    }
    fn info(&self) -> Value {
        json!({"process_id":self.id,"label":self.label,"command":self.command,"started_at":self.started,"finished_observed_at":self.finished,"observed_duration_seconds":self.finished.unwrap_or_else(io::timestamp).saturating_sub(self.started),"running":self.exit.is_none(),"exit_code":self.exit})
    }
    fn kill(&mut self) -> Result<()> {
        self.poll()?;
        if self.exit.is_some() {
            return Ok(());
        }
        if let Some(input) = self.input.take() {
            let _ = input.try_send(None);
        }
        #[cfg(unix)]
        if let Some(tree) = &self.tree {
            tree.signal(libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            self.poll()?;
            if self.exit.is_some() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(tree) = self.tree.take() {
            tree.terminate();
        }
        let _ = self.child.kill();
        self.exit = Some(
            self.child
                .wait()
                .map_err(|e| e.to_string())?
                .code()
                .unwrap_or(-1),
        );
        self.finished = Some(io::timestamp());
        Ok(())
    }
}
impl Drop for Managed {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

#[derive(Default)]
struct Manager {
    entries: BTreeMap<String, Managed>,
}
static MANAGER: OnceLock<Mutex<Manager>> = OnceLock::new();
fn manager() -> &'static Mutex<Manager> {
    MANAGER.get_or_init(|| Mutex::new(Manager::default()))
}

/// Ensures Mode 2 and normal/error MCP shutdown release all owned children.
pub struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        shutdown();
    }
}
pub fn shutdown() {
    if let Some(m) = MANAGER.get() {
        if let Ok(mut m) = m.lock() {
            m.entries.clear();
        }
    }
}

/// Stop only processes owned by one assigned workspace, never a persisted PID.
pub fn stop_workspace(root: &Path) {
    if let Some(m) = MANAGER.get() {
        if let Ok(mut m) = m.lock() {
            m.entries.retain(|_, p| p.root != root);
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    command: String,
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    label: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadRequest {
    process_id: String,
    #[serde(default)]
    cursor: u64,
    max_bytes: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteRequest {
    process_id: String,
    #[serde(default)]
    data: String,
    #[serde(default)]
    newline: bool,
    #[serde(default)]
    close: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdRequest {
    process_id: String,
}
fn decode<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|e| e.to_string())
}

impl Manager {
    fn start(&mut self, root: &Path, input: &Value, perm: PermissionMode) -> Result<Value> {
        let req: Start = decode(input)?;
        if req.command.is_empty()
            || req.command.len() > 64 * 1024
            || req.label.as_ref().is_some_and(|s| s.len() > 256)
        {
            return Err("command must be 1..65536 bytes; label at most 256".into());
        }
        if let Some(reason) = super::gate_command(&req.command, perm) {
            return Err(format!(
                "start_process: blocked by permission policy: {reason}"
            ));
        }
        let cwd = io::path(root, req.cwd.as_deref().unwrap_or("."))?;
        if !cwd.is_dir() {
            return Err("process cwd must be an existing workspace directory".into());
        }
        if req.env.len() > 128
            || req
                .env
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>()
                > 64 * 1024
        {
            return Err("environment overrides exceed limits".into());
        }
        for (key, value) in &req.env {
            if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
                return Err("invalid environment override".into());
            }
            if !matches!(perm, PermissionMode::Dangerous) && super::is_secret_env(key) {
                return Err(format!("secret environment override rejected: {key}"));
            }
        }
        for p in self.entries.values_mut() {
            p.poll()?;
        }
        if self.entries.len() >= PROCESS_LIMIT {
            let oldest = self
                .entries
                .values()
                .filter(|p| p.exit.is_some())
                .min_by_key(|p| p.started)
                .map(|p| p.id.clone());
            if let Some(id) = oldest {
                self.entries.remove(&id);
            } else {
                return Err(format!(
                    "{PROCESS_LIMIT} managed processes already running; kill one first"
                ));
            }
        }
        #[cfg(windows)]
        let mut cmd = {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new("powershell.exe");
            let script = format!("$ErrorActionPreference='Stop'; [Console]::InputEncoding=New-Object System.Text.UTF8Encoding; [Console]::OutputEncoding=New-Object System.Text.UTF8Encoding; $OutputEncoding=[Console]::OutputEncoding; if ([Console]::ReadLine() -ne 'chatgpt-use-start') {{ exit 1 }}; try {{ & {{\n{}\n}}; if ($null -ne $LASTEXITCODE) {{ exit $LASTEXITCODE }}; if (-not $?) {{ exit 1 }} }} catch {{ [Console]::Error.WriteLine($_.ToString()); exit 1 }}",req.command);
            c.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ])
            .creation_flags(0x08000000);
            c
        };
        #[cfg(unix)]
        let mut cmd = {
            use std::os::unix::process::CommandExt;
            let mut c = Command::new("sh");
            c.args(["-c", &req.command]).process_group(0);
            c
        };
        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        super::apply_env_filter(&mut cmd, perm);
        cmd.envs(req.env);
        let mut child = cmd.spawn().map_err(|e| format!("start process: {e}"))?;
        let tree = match Tree::attach(&child) {
            Ok(t) => t,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let mut stdin = child.stdin.take().ok_or("child stdin missing")?;
        #[cfg(windows)]
        if let Err(e) = stdin.write_all(b"chatgpt-use-start\n") {
            tree.terminate();
            let _ = child.wait();
            return Err(e.to_string());
        }
        let buffer = Arc::new(Mutex::new(Buffer::default()));
        pump(
            child.stdout.take().ok_or("child stdout missing")?,
            false,
            buffer.clone(),
        );
        pump(
            child.stderr.take().ok_or("child stderr missing")?,
            true,
            buffer.clone(),
        );
        let (tx, rx) = mpsc::sync_channel::<Option<Vec<u8>>>(16);
        std::thread::spawn(move || {
            while let Ok(Some(data)) = rx.recv() {
                if stdin.write_all(&data).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let id = io::id();
        let p = Managed {
            id: id.clone(),
            root: root.into(),
            label: req.label,
            command: req.command.chars().take(512).collect(),
            started: io::timestamp(),
            finished: None,
            child,
            tree: Some(tree),
            input: Some(tx),
            buffer,
            exit: None,
        };
        let result = p.info();
        self.entries.insert(id.clone(), p);
        eprintln!("[tools] process started: {id}");
        Ok(result)
    }
    fn get(&mut self, root: &Path, id: &str) -> Result<&mut Managed> {
        let p = self
            .entries
            .get_mut(id)
            .filter(|p| p.root == root)
            .ok_or("unknown process ID for this workspace")?;
        p.poll()?;
        Ok(p)
    }
    fn execute(
        &mut self,
        name: &str,
        root: &Path,
        input: &Value,
        perm: PermissionMode,
    ) -> Result<Value> {
        match name {
            "start_process" => self.start(root, input, perm),
            "read_process" => {
                let r: ReadRequest = decode(input)?;
                let p = self.get(root, &r.process_id)?;
                let max = r.max_bytes.unwrap_or(READ_LIMIT);
                if !(4..=READ_LIMIT).contains(&max) {
                    return Err("max_bytes must be 4..65536".into());
                }
                let mut result = p
                    .buffer
                    .lock()
                    .map_err(|_| "output buffer unavailable")?
                    .read(r.cursor, max)?;
                result["process_id"] = json!(p.id);
                result["running"] = json!(p.exit.is_none());
                result["exit_code"] = json!(p.exit);
                result["command"] = json!(p.command);
                result["label"] = json!(p.label);
                result["started_at"] = json!(p.started);
                result["observed_duration_seconds"] = p.info()["observed_duration_seconds"].clone();
                Ok(result)
            }
            "write_process" => {
                let mut r: WriteRequest = decode(input)?;
                if let Some(reason) = super::gate_command(&r.data, perm) {
                    return Err(format!(
                        "write_process: blocked by permission policy: {reason}"
                    ));
                }
                if r.data.len() > READ_LIMIT {
                    return Err("stdin write exceeds 64 KiB".into());
                }
                let p = self.get(root, &r.process_id)?;
                if p.exit.is_some() {
                    return Err("process has exited".into());
                }
                let tx = p.input.as_ref().ok_or("stdin is closed")?;
                if r.newline {
                    r.data.push('\n');
                }
                let count = r.data.len();
                if count > 0 {
                    tx.try_send(Some(r.data.into_bytes()))
                        .map_err(|e| format!("stdin closed or queue full: {e}"))?;
                }
                if r.close {
                    // Dropping sender delivers EOF after the queued writes.
                    p.input.take();
                }
                Ok(json!({"queued_bytes":count,"stdin_closed":r.close}))
            }
            "kill_process" => {
                let r: IdRequest = decode(input)?;
                let p = self.get(root, &r.process_id)?;
                p.kill()?;
                Ok(p.info())
            }
            "list_processes" => {
                for p in self.entries.values_mut() {
                    p.poll()?;
                }
                Ok(
                    json!({"processes":self.entries.values().filter(|p|p.root==root).map(Managed::info).collect::<Vec<_>>(),"limit":PROCESS_LIMIT}),
                )
            }
            _ => Err("unknown process operation".into()),
        }
    }
}

pub fn execute(name: &str, root: &Path, input: &Value, perm: PermissionMode) -> Result<Value> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    manager()
        .lock()
        .map_err(|_| "process manager unavailable")?
        .execute(name, &root, input, perm)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_output_survives_stream_and_read_boundaries() {
        let text = "مرحبا 🌍\n".repeat(800);
        let b = Arc::new(Mutex::new(Buffer::default()));
        pump(
            std::io::Cursor::new(text.clone().into_bytes()),
            false,
            b.clone(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.lock().unwrap().closed == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let b = b.lock().unwrap();
        let mut cursor = 0;
        let mut result = String::new();
        while cursor < b.end {
            let r = b.read(cursor, 7).unwrap();
            result.push_str(r["stdout"].as_str().unwrap());
            let next = r["next_cursor"].as_u64().unwrap();
            assert!(next > cursor);
            cursor = next;
        }
        assert_eq!(result, text);
        assert!(b.read(1, 7).is_err());
    }
    #[test]
    #[cfg(windows)]
    fn job_kills_descendants_on_manager_drop() {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };
        let t = io::Temp::new();
        let mut m = Manager::default();
        let p=m.start(&t.0,&json!({"command":"$p=Start-Process powershell.exe -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 60'; [Console]::WriteLine($p.Id); Start-Sleep -Seconds 60"}),PermissionMode::Trusted).unwrap();
        let id = p["process_id"].as_str().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let pid = loop {
            let r = m
                .execute(
                    "read_process",
                    &t.0,
                    &json!({"process_id":id}),
                    PermissionMode::Trusted,
                )
                .unwrap();
            if let Ok(pid) = r["stdout"].as_str().unwrap().trim().parse::<u32>() {
                break pid;
            }
            assert!(Instant::now() < deadline, "child PID not received: {r}");
            std::thread::sleep(Duration::from_millis(20));
        };
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            assert!(!handle.is_null());
            drop(m);
            assert_eq!(WaitForSingleObject(handle, 5000), WAIT_OBJECT_0);
            CloseHandle(handle);
        }
    }
    #[test]
    fn process_ids_are_workspace_scoped_and_stdin_is_gated() {
        let t = io::Temp::new();
        let other = io::Temp::new();
        let mut m = Manager::default();
        let cmd = if cfg!(windows) {
            "[Console]::ReadLine()"
        } else {
            "read x"
        };
        let p = m
            .start(&t.0, &json!({"command":cmd}), PermissionMode::Safe)
            .unwrap();
        let id = p["process_id"].as_str().unwrap();
        assert!(m.get(&other.0, id).is_err());
        assert!(m
            .execute(
                "write_process",
                &t.0,
                &json!({"process_id":id,"data":"curl example.invalid"}),
                PermissionMode::Safe
            )
            .is_err());
        m.execute(
            "write_process",
            &t.0,
            &json!({"process_id":id,"close":true}),
            PermissionMode::Safe,
        )
        .unwrap();
        assert!(m
            .execute(
                "write_process",
                &t.0,
                &json!({"process_id":id,"data":"again"}),
                PermissionMode::Safe
            )
            .is_err());
    }
    fn wait(m: &mut Manager, root: &Path, id: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let r = m
                .execute(
                    "read_process",
                    root,
                    &json!({"process_id":id}),
                    PermissionMode::Trusted,
                )
                .unwrap();
            if r["running"] == false && r["output_complete"] == true {
                return r;
            }
            assert!(Instant::now() < deadline, "process timeout: {r}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    #[test]
    fn process_streams_exit_and_cursor() {
        let t = io::Temp::new();
        let mut m = Manager::default();
        let cmd = if cfg!(windows) {
            "[Console]::WriteLine('hello'); [Console]::Error.WriteLine('error'); exit 7"
        } else {
            "printf 'hello\n'; printf 'error\n' >&2; exit 7"
        };
        let p = m
            .start(&t.0, &json!({"command":cmd}), PermissionMode::Trusted)
            .unwrap();
        let id = p["process_id"].as_str().unwrap();
        let r = wait(&mut m, &t.0, id);
        assert_eq!(r["exit_code"], 7);
        assert!(r["stdout"].as_str().unwrap().contains("hello"));
        assert!(r["stderr"].as_str().unwrap().contains("error"));
        let next = m
            .execute(
                "read_process",
                &t.0,
                &json!({"process_id":id,"cursor":r["next_cursor"]}),
                PermissionMode::Trusted,
            )
            .unwrap();
        assert_eq!(next["stdout"], "");
        assert_eq!(next["stderr"], "");
        assert!(m
            .execute(
                "write_process",
                &t.0,
                &json!({"process_id":id,"data":"late"}),
                PermissionMode::Trusted
            )
            .is_err());
    }
    #[test]
    fn stdin_cwd_kill_list_cleanup_and_gates() {
        let t = io::Temp::new();
        let mut m = Manager::default();
        std::fs::create_dir(t.0.join("sub")).unwrap();
        let cmd = if cfg!(windows) {
            "[Console]::WriteLine([Console]::ReadLine()); (Get-Location).Path"
        } else {
            "read line; echo \"$line\"; pwd"
        };
        let p = m
            .start(
                &t.0,
                &json!({"command":cmd,"cwd":"sub"}),
                PermissionMode::Trusted,
            )
            .unwrap();
        let id = p["process_id"].as_str().unwrap();
        m.execute(
            "write_process",
            &t.0,
            &json!({"process_id":id,"data":"input-data","newline":true,"close":true}),
            PermissionMode::Trusted,
        )
        .unwrap();
        let r = wait(&mut m, &t.0, id);
        assert!(r["stdout"].as_str().unwrap().contains("input-data"));
        assert!(r["stdout"].as_str().unwrap().contains("sub"));
        for input in [
            json!({"command":"echo ok","cwd":".."}),
            json!({"command":"curl https://example.invalid"}),
            json!({"command":"echo ok","env":{"API_TOKEN":"secret"}}),
        ] {
            assert!(m.start(&t.0, &input, PermissionMode::Safe).is_err());
        }
        assert!(m.get(&t.0, "bad").is_err());
        let cmd = if cfg!(windows) {
            "Start-Sleep -Seconds 60"
        } else {
            "sleep 60"
        };
        let p = m
            .start(&t.0, &json!({"command":cmd}), PermissionMode::Trusted)
            .unwrap();
        let id = p["process_id"].as_str().unwrap();
        assert_eq!(
            m.execute("list_processes", &t.0, &json!({}), PermissionMode::Trusted)
                .unwrap()["processes"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            m.execute(
                "kill_process",
                &t.0,
                &json!({"process_id":id}),
                PermissionMode::Trusted
            )
            .unwrap()["running"],
            false
        );
        let p = m
            .start(&t.0, &json!({"command":cmd}), PermissionMode::Trusted)
            .unwrap();
        let mut child = m.entries.remove(p["process_id"].as_str().unwrap()).unwrap();
        child.kill().unwrap();
        assert!(child.exit.is_some());
    }
    #[test]
    fn ring_buffer_truncates_and_bounds_reads() {
        let mut b = Buffer::default();
        for _ in 0..400 {
            b.push(false, &[b'x'; 4096]);
        }
        assert!(b.bytes <= BUFFER_LIMIT);
        let r = b.read(0, 1024).unwrap();
        assert_eq!(r["truncated"], true);
        assert_eq!(r["stdout"].as_str().unwrap().len(), 1024);
        assert!(b.read(b.end + 1, 1024).is_err());
    }
}
