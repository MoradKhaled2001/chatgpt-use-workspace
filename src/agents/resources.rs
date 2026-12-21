//! Cooperative cross-process leases. Arbitrary project code is not sandboxed by these locks.
use super::state;
use crate::tools::workspace_io::Result;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    net::TcpListener,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

struct Lease {
    owner: String,
    file: fs::File,
    socket: Option<TcpListener>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        // Explicitly release the advisory lock before closing the handle. On Unix,
        // concurrent process creation can temporarily inherit the open file
        // description, so close alone does not always release it immediately.
        let _ = self.file.unlock();
    }
}
#[derive(Default)]
pub struct Locks {
    entries: BTreeMap<String, Lease>,
    base: Option<PathBuf>,
}
impl Locks {
    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self {
            base: Some(path),
            ..Self::default()
        }
    }
    pub fn acquire(&mut self, owner: &str, name: &str) -> Result<bool> {
        if name.is_empty() || name.len() > 512 || name.contains('\0') {
            return Err("invalid resource name".into());
        }
        if let Some(lease) = self.entries.get(name) {
            return Ok(lease.owner == owner);
        }
        if self.entries.len() >= 64 {
            return Err("resource lease limit reached".into());
        }
        let dir = match &self.base {
            Some(base) => base.clone(),
            None if name == "desktop:computer" => crate::platform::home_dir()
                .ok_or("home directory unavailable")?
                .join(".chatgpt-use/agents/resources"),
            None => state::home()?.join("resources"),
        };
        state::reject_links(&dir)?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{:x}.lock", Sha256::digest(name.as_bytes())));
        state::reject_links(&path)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        match file.try_lock() {
            Ok(()) => {
                self.entries.insert(
                    name.into(),
                    Lease {
                        owner: owner.into(),
                        file,
                        socket: None,
                    },
                );
                Ok(true)
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(false),
            Err(e) => Err(format!("cannot lock resource: {e}")),
        }
    }
    pub fn acquire_all(&mut self, owner: &str, names: &[String]) -> Result<bool> {
        let mut acquired = Vec::new();
        for name in names {
            let already = self.entries.get(name).is_some_and(|l| l.owner == owner);
            match self.acquire(owner, name) {
                Ok(true) => {
                    if !already {
                        acquired.push(name.clone());
                    }
                }
                result => {
                    for n in acquired {
                        self.entries.remove(&n);
                    }
                    return result;
                }
            }
        }
        Ok(true)
    }
    pub fn release(&mut self, owner: &str, name: &str) -> Result<()> {
        if !self.entries.get(name).is_some_and(|l| l.owner == owner) {
            return Err("resource not owned by this agent".into());
        }
        self.entries.remove(name);
        Ok(())
    }
    pub fn release_owner(&mut self, owner: &str) {
        self.entries.retain(|_, l| l.owner != owner);
    }
    pub fn port(&mut self, owner: &str) -> Result<u16> {
        for _ in 0..16 {
            let socket = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
            let port = socket.local_addr().map_err(|e| e.to_string())?.port();
            let name = format!("port:{port}");
            if self.acquire(owner, &name)? {
                self.entries.get_mut(&name).unwrap().socket = Some(socket);
                return Ok(port);
            }
        }
        Err("no reservable port available".into())
    }
    pub fn handoff(&mut self, owner: &str, port: u16) -> Result<()> {
        let lease = self
            .entries
            .get_mut(&format!("port:{port}"))
            .filter(|l| l.owner == owner)
            .ok_or("port not owned")?;
        lease.socket.take();
        Ok(())
    }
    pub fn status(&self) -> serde_json::Value {
        serde_json::json!(self.entries.iter().map(|(n,l)| serde_json::json!({"resource":n,"owner":l.owner,"socket_reserved":l.socket.is_some()})).collect::<Vec<_>>())
    }
}
pub fn locks() -> &'static Mutex<Locks> {
    static LOCKS: OnceLock<Mutex<Locks>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(Locks::default()))
}
pub fn public_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.to_ascii_lowercase().starts_with("internal:")
        || name.len() > 512
        || name.is_empty()
        || name.contains('\0')
    {
        return Err("invalid/reserved resource name".into());
    }
    // Windows external paths are case insensitive; duplicate spellings must not evade leases.
    if cfg!(windows) && name.starts_with("external-path:") {
        Ok(name.replace('\\', "/").to_lowercase())
    } else {
        Ok(name.into())
    }
}

/// Conservative aliases: all Android operations share one device lease, including tools
/// that select an implicit/default device. Raw shell commands require explicit claims.
pub fn tool_resource(name: &str) -> Option<&'static str> {
    if name.starts_with("computer_") || name.starts_with("figma_") {
        Some("desktop:computer")
    } else if name.contains("android")
        || name.contains("adb")
        || name.contains("emulator")
        || name.contains("logcat")
        || name.ends_with("_apk")
        || name.starts_with("device_")
        || name.starts_with("appium_")
        || matches!(
            name,
            "launch_app"
                | "stop_app"
                | "uninstall_app"
                | "clear_app_data"
                | "get_package_info"
                | "list_installed_packages"
                | "screenshot_device"
                | "screenshot_ui"
                | "pull_file_from_device"
                | "push_file_to_device"
                | "tap"
                | "swipe"
                | "type_text"
                | "press_key"
                | "press_back"
                | "press_home"
                | "list_ui_elements"
                | "find_element"
                | "wait_for_element"
        )
    {
        Some("android-device:shared")
    } else if name.starts_with("browser_")
        || name.starts_with("playwright_")
        || matches!(
            name,
            "open_page"
                | "navigate"
                | "click_element"
                | "type_into"
                | "wait_for_selector"
                | "take_page_screenshot"
                | "read_console_logs"
                | "read_network_requests"
                | "close_page"
                | "list_pages"
        )
    {
        Some("browser:automation")
    } else {
        None
    }
}

pub struct DesktopLease {
    owner: String,
    release: bool,
}
impl DesktopLease {
    pub fn acquire(owner: String, persistent: bool) -> Result<Self> {
        if !locks()
            .lock()
            .map_err(|_| "resource lock poisoned")?
            .acquire(&owner, "desktop:computer")?
        {
            return Err(
                "desktop computer resource is currently owned by another agent/process".into(),
            );
        }
        Ok(Self {
            owner,
            release: !persistent,
        })
    }
}
impl Drop for DesktopLease {
    fn drop(&mut self) {
        if self.release {
            if let Ok(mut locks) = locks().lock() {
                let _ = locks.release(&self.owner, "desktop:computer");
            }
        }
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::*;
    #[test]
    fn desktop_lease_excludes_other_owners_and_process_handles_until_release() {
        let temp = crate::tools::workspace_io::Temp::new();
        let mut a = Locks::at(temp.0.clone());
        let mut b = Locks::at(temp.0.clone());
        assert!(a.acquire("A", "desktop:computer").unwrap());
        assert!(!a.acquire("B", "desktop:computer").unwrap());
        assert!(!b.acquire("B", "desktop:computer").unwrap());
        a.release("A", "desktop:computer").unwrap();
        assert!(b.acquire("B", "desktop:computer").unwrap());
        assert_eq!(tool_resource("computer_pointer"), Some("desktop:computer"));
        assert_eq!(tool_resource("figma_observe"), Some("desktop:computer"));
    }
    #[test]
    fn desktop_lease_child() {
        let Some(dir) = std::env::var_os("DESKTOP_LEASE_FIXTURE") else {
            return;
        };
        let mut locks = Locks::at(dir.into());
        assert_eq!(
            locks.acquire("child", "desktop:computer").unwrap(),
            std::env::var("DESKTOP_LEASE_EXPECT").unwrap() == "free"
        );
    }
    #[test]
    fn desktop_lease_blocks_another_process() {
        let temp = crate::tools::workspace_io::Temp::new();
        let mut locks = Locks::at(temp.0.clone());
        assert!(locks.acquire("parent", "desktop:computer").unwrap());
        for expected in ["busy", "free"] {
            if expected == "free" {
                locks.release("parent", "desktop:computer").unwrap();
            }
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "agents::resources::desktop_tests::desktop_lease_child",
                ])
                .env("DESKTOP_LEASE_FIXTURE", &temp.0)
                .env("DESKTOP_LEASE_EXPECT", expected)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }
}
