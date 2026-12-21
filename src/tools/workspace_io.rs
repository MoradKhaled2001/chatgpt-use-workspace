//! Shared bounded I/O and preflight/commit support for workspace mutations.
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;
pub const FILE_LIMIT: usize = 16 * 1024 * 1024;

pub fn id() -> String {
    let mut bytes = [0; 16];
    if getrandom::fill(&mut bytes).is_ok() {
        return bytes.iter().map(|b| format!("{b:02x}")).collect();
    }
    // Do not panic on an unavailable random source. These are identifiers, not secrets.
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:032x}",
        time ^ ((std::process::id() as u128) << 64) ^ n as u128
    )
}

pub fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Apply the existing sandbox, additionally rejecting ambiguous Windows names and
/// all symlink/reparse components for transactional tools. No .git mutations.
pub fn path(root: &Path, name: &str) -> Result<PathBuf> {
    let normalized = name.replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') || normalized.contains(':') {
        return Err(format!("unsafe workspace-relative path: {name:?}"));
    }
    for part in normalized.split('/') {
        let base = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if part == ".."
            || part.eq_ignore_ascii_case(".git")
            || part.contains('\0')
            || (part != "." && (part.ends_with('.') || part.ends_with(' ')))
            || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str())
            || ((base.starts_with("COM") || base.starts_with("LPT"))
                && base.len() == 4
                && base.as_bytes()[3].is_ascii_digit())
        {
            return Err(format!("unsafe path component: {part:?}"));
        }
    }
    let normalized = Path::new(&normalized)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect::<PathBuf>();
    let normalized = normalized.to_string_lossy();
    let resolved = super::resolve_path(root, &normalized)?;
    let canonical_root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut current = root.to_path_buf();
    for part in Path::new(normalized.as_ref()).components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(m) => {
                #[cfg(windows)]
                let link = {
                    use std::os::windows::fs::MetadataExt;
                    m.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let link = m.file_type().is_symlink();
                if link {
                    return Err(format!("symlinks/reparse points are not supported: {name}"));
                }
                // Check canonical names as well: Windows short-name aliases must
                // not turn an innocent-looking component into .git internals.
                let actual = current.canonicalize().map_err(|e| e.to_string())?;
                let relative = actual
                    .strip_prefix(&canonical_root)
                    .map_err(|_| "path escapes workspace")?;
                if relative
                    .components()
                    .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git"))
                {
                    return Err("Git internals are not workspace tool targets".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("inspect {name}: {e}")),
        }
    }
    Ok(resolved)
}

pub fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| format!("read {}: {e}", path.display()))?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(format!("{} exceeds {limit} byte limit", path.display()));
    }
    Ok(bytes)
}

#[derive(Debug)]
pub struct Change {
    pub name: String,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
    pub permissions: Option<fs::Permissions>,
}

fn replace(
    target: &Path,
    data: &Option<Vec<u8>>,
    permissions: Option<&fs::Permissions>,
) -> Result<()> {
    if let Some(data) = data {
        let parent = target.parent().ok_or("missing parent")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let tmp = parent.join(format!(".chatgpt-use-{}.tmp", id()));
        let result = (|| {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(|e| e.to_string())?;
            f.write_all(data).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            if let Some(p) = permissions {
                fs::set_permissions(&tmp, p.clone()).map_err(|e| e.to_string())?;
            }
            fs::rename(&tmp, target).map_err(|e| format!("replace {}: {e}", target.display()))
        })();
        let _ = fs::remove_file(tmp);
        result
    } else {
        fs::remove_file(target).map_err(|e| format!("remove {}: {e}", target.display()))
    }
}

/// Validation is atomic; commit is journaled in memory with best-effort recovery.
/// This is not a transaction against concurrent external editors or power loss.
pub fn commit(root: &Path, changes: &[Change]) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for c in changes {
        let p = path(root, &c.name)?;
        let key = if cfg!(windows) {
            p.to_string_lossy().to_lowercase()
        } else {
            p.to_string_lossy().into_owned()
        };
        if !seen.insert(key) {
            return Err(format!("duplicate target: {}", c.name));
        }
        let actual = if p.exists() {
            Some(read(&p, FILE_LIMIT)?)
        } else {
            None
        };
        if actual != c.before {
            return Err(format!("file changed during preparation: {}", c.name));
        }
        let mut parent = p.parent();
        while let Some(d) = parent {
            if d.exists() {
                break;
            }
            dirs.insert(d.to_path_buf());
            parent = d.parent();
        }
    }
    for (n, c) in changes.iter().enumerate() {
        let result =
            path(root, &c.name).and_then(|p| replace(&p, &c.after, c.permissions.as_ref()));
        if let Err(error) = result {
            let mut failures = Vec::new();
            // replace() mutates a target only on successful rename/remove. The
            // failing operation needs no restoration (and may still be locked).
            for original in changes[..n].iter().rev() {
                let restore = path(root, &original.name).and_then(|p| {
                    if original.before.is_none() && !p.exists() {
                        Ok(())
                    } else {
                        replace(&p, &original.before, original.permissions.as_ref())
                    }
                });
                if let Err(e) = restore {
                    failures.push(e);
                }
            }
            for d in dirs.iter().rev() {
                let _ = fs::remove_dir(d);
            }
            return Err(format!(
                "commit failed: {error}; recovery failures: {failures:?}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
pub struct Temp(pub PathBuf);
#[cfg(test)]
impl Temp {
    pub fn new() -> Self {
        let p = std::env::temp_dir().join(format!("chatgpt-workspace-{}", id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
#[cfg(test)]
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_change_and_aliases_abort_before_mutation() {
        let t = Temp::new();
        fs::write(t.0.join("a"), "human edit").unwrap();
        let changes = vec![
            Change {
                name: "new".into(),
                before: None,
                after: Some(b"new".to_vec()),
                permissions: None,
            },
            Change {
                name: "a".into(),
                before: Some(b"old".to_vec()),
                after: Some(b"agent".to_vec()),
                permissions: None,
            },
        ];
        assert!(commit(&t.0, &changes).is_err());
        assert!(!t.0.join("new").exists());
        let changes = vec![
            Change {
                name: "new".into(),
                before: None,
                after: Some(b"one".to_vec()),
                permissions: None,
            },
            Change {
                name: "./new".into(),
                before: None,
                after: Some(b"two".to_vec()),
                permissions: None,
            },
        ];
        assert!(commit(&t.0, &changes).is_err());
        assert!(!t.0.join("new").exists());
    }
    #[test]
    #[cfg(windows)]
    fn io_failure_restores_already_committed_file() {
        let t = Temp::new();
        fs::write(t.0.join("a"), "original").unwrap();
        fs::write(t.0.join("locked"), "locked").unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let _lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(t.0.join("locked"))
            .unwrap();
        let changes = vec![
            Change {
                name: "a".into(),
                before: Some(b"original".to_vec()),
                after: Some(b"modified".to_vec()),
                permissions: None,
            },
            Change {
                name: "locked".into(),
                before: Some(b"locked".to_vec()),
                after: None,
                permissions: None,
            },
        ];
        assert!(commit(&t.0, &changes)
            .unwrap_err()
            .contains("commit failed"));
        assert_eq!(fs::read(t.0.join("a")).unwrap(), b"original");
    }
}
