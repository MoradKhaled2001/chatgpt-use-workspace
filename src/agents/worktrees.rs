//! Git worktrees plus raw-byte baselines. No automatic commits, stash, reset or filters on merge.
use super::state::{self, Task};
use crate::tools::{
    workspace::git,
    workspace_io::{self as io, Change, Result},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub data: String,
    pub executable: bool,
}
impl Entry {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        STANDARD.decode(&self.data).map_err(|e| e.to_string())
    }
}
pub type Snapshot = BTreeMap<String, Entry>;

pub fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    let mut options = vec!["-c", "core.longpaths=true"];
    options.extend_from_slice(args);
    String::from_utf8(git(root, &options, 64 * 1024, true)?)
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}
fn git_path(path: &Path) -> Result<String> {
    let text = path.to_str().ok_or("non UTF-8 worktree path")?;
    if !cfg!(windows) {
        return Ok(text.to_string());
    }
    if let Some(unc) = text.strip_prefix("\\\\?\\UNC\\") {
        Ok(format!("//{}", unc.replace('\\', "/")))
    } else {
        Ok(text
            .strip_prefix("\\\\?\\")
            .unwrap_or(text)
            .replace('\\', "/"))
    }
}
pub fn repository(root: &Path) -> Result<String> {
    let top = git_text(root, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().map_err(|e| e.to_string())?
        != root.canonicalize().map_err(|e| e.to_string())?
    {
        return Err("multi-agent workspace must be the Git repository root".into());
    }
    git_text(root, &["rev-parse", "--verify", "HEAD"])
}
pub fn capture(root: &Path, extra: impl Iterator<Item = String>) -> Result<Snapshot> {
    let stages = git(root, &["ls-files", "--stage", "-z"], 1024 * 1024, true)?;
    if stages.split(|b| *b == 0).any(|s| {
        s.starts_with(b"120000 ")
            || s.starts_with(b"160000 ")
            || s.split(|b| *b == b'\t')
                .next()
                .is_some_and(|p| p.ends_with(b" 1") || p.ends_with(b" 2") || p.ends_with(b" 3"))
    }) {
        return Err(
            "symlinks, submodules and unmerged indexes are not supported in worker snapshots"
                .into(),
        );
    }
    let listing = git(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
        1024 * 1024,
        true,
    )?;
    let mut names = BTreeSet::new();
    for name in listing.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        names.insert(String::from_utf8(name.to_vec()).map_err(|_| "non UTF-8 Git filename")?);
    }
    names.extend(extra);
    if names.len() > 4096 {
        return Err("worker snapshot limit: 4096 files".into());
    }
    let mut snapshot = Snapshot::new();
    let mut size = 0;
    for name in names {
        let path = io::path(root, &name)?;
        if !path.exists() {
            continue;
        }
        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(format!("unsupported snapshot entry {name}"));
        }
        let bytes = io::read(&path, io::FILE_LIMIT)?;
        size += bytes.len();
        if size > SNAPSHOT_BYTES {
            return Err("worker snapshot exceeds 32 MiB; ignore generated artifacts".into());
        }
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o111 != 0
        };
        #[cfg(windows)]
        let executable = false;
        snapshot.insert(
            name,
            Entry {
                data: STANDARD.encode(bytes),
                executable,
            },
        );
    }
    Ok(snapshot)
}
pub fn digest(snapshot: &Snapshot) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(snapshot).expect("snapshot serialization"))
    )
}
pub fn delta(before: &Snapshot, after: &Snapshot) -> Result<Vec<Change>> {
    let names: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    names
        .into_iter()
        .filter(|n| before.get(*n) != after.get(*n))
        .map(|name| {
            #[cfg(unix)]
            let permissions = after.get(name).map(|e| {
                use std::os::unix::fs::PermissionsExt;
                fs::Permissions::from_mode(if e.executable { 0o755 } else { 0o644 })
            });
            #[cfg(windows)]
            let permissions = None;
            Ok(Change {
                name: name.clone(),
                before: before.get(name).map(Entry::bytes).transpose()?,
                after: after.get(name).map(Entry::bytes).transpose()?,
                permissions,
            })
        })
        .collect()
}
pub fn task_dir(store: &Path, task: &Task) -> Result<PathBuf> {
    if task.task_id.len() != 32 || !task.task_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid persisted task id".into());
    }
    Ok(store.join("tasks").join(&task.task_id))
}
pub fn baseline(store: &Path, task: &Task) -> Result<Snapshot> {
    let p = task_dir(store, task)?.join("baseline.json");
    state::reject_links(&p)?;
    serde_json::from_slice(&io::read(&p, 48 * 1024 * 1024)?).map_err(|e| e.to_string())
}
pub fn verify(store: &Path, task: &Task) -> Result<PathBuf> {
    let expected = task_dir(store, task)?.join("tree");
    if task.worktree.as_ref() != Some(&expected) {
        return Err("worktree ownership mismatch".into());
    }
    state::reject_links(&expected)?;
    let branch = git_text(&expected, &["symbolic-ref", "--short", "HEAD"])?;
    if task.branch.as_deref() != Some(branch.as_str())
        || task.base_head.as_deref() != Some(repository(&expected)?.as_str())
    {
        return Err("worker branch/HEAD changed; automatic review/integration refused".into());
    }
    Ok(expected)
}
pub fn create(root: &Path, store: &Path, operation: &str, task: &mut Task) -> Result<()> {
    if task.worktree.is_some() {
        verify(store, task)?;
        baseline(store, task)?;
        return Ok(());
    }
    let head = repository(root)?;
    let source = capture(root, std::iter::empty())?;
    let dir = task_dir(store, task)?;
    let tasks_dir = store.join("tasks");
    if tasks_dir.exists() {
        let mut stored = 0u64;
        for entry in fs::read_dir(&tasks_dir).map_err(|e| e.to_string())? {
            let p = entry
                .map_err(|e| e.to_string())?
                .path()
                .join("baseline.json");
            state::reject_links(&p)?;
            if let Ok(m) = fs::metadata(p) {
                stored = stored.saturating_add(m.len());
            }
        }
        if stored > 256 * 1024 * 1024 - 48 * 1024 * 1024 {
            return Err("retained worker baseline storage limit is 256 MiB; clean reviewed worktrees before starting more".into());
        }
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    state::reject_links(&dir)?;
    let path = dir.join("tree");
    if path.exists() {
        return Err("unregistered worktree exists; preserve and inspect it before recovery".into());
    }
    let branch = format!("agent/{operation}/{}", task.task_id);
    let hooks = if cfg!(windows) { "NUL" } else { "/dev/null" };
    git_text(
        root,
        &[
            "-c",
            &format!("core.hooksPath={hooks}"),
            "worktree",
            "add",
            "--no-checkout",
            "-b",
            &branch,
            &git_path(&path)?,
            &head,
        ],
    )?;
    // Register ownership immediately so errors leave recoverable, never auto-deleted work.
    task.worktree = Some(path.clone());
    task.branch = Some(branch);
    task.base_head = Some(head);
    // Populate only the owned index, then materialize raw source bytes below.
    // Checkout/smudge filters are project code and must not execute implicitly.
    git_text(&path, &["read-tree", "HEAD"])?;
    let clean = capture(&path, std::iter::empty())?;
    io::commit(&path, &delta(&clean, &source)?)?;
    state::publish(
        &dir.join("baseline.json"),
        &serde_json::to_vec(&source).map_err(|e| e.to_string())?,
    )?;
    // Check that snapshot copying did not silently omit data.
    if capture(&path, source.keys().cloned())? != source {
        return Err("worktree baseline verification failed; preserved for inspection".into());
    }
    Ok(())
}
pub fn cleanup(root: &Path, store: &Path, task: &mut Task, discard: bool) -> Result<()> {
    let path = verify(store, task)?;
    if !discard {
        if !git(
            &path,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
            1024 * 1024,
            true,
        )?
        .is_empty()
        {
            return Err("worktree contains ignored artifacts; retain them or explicitly discard during cleanup".into());
        }
        let base = baseline(store, task)?;
        let now = capture(&path, base.keys().cloned())?;
        if task.integrated_digest.as_deref() != Some(digest(&now).as_str()) {
            return Err(
                "unintegrated or changed worktree: cleanup refused (explicit discard required)"
                    .into(),
            );
        }
    }
    git_text(root, &["worktree", "remove", "--force", &git_path(&path)?])?;
    task.worktree = None;
    // Raw baseline is no longer needed after explicit safe cleanup. Branch and
    // result metadata remain; no recursive deletion of the task directory.
    let baseline = task_dir(store, task)?.join("baseline.json");
    state::reject_links(&baseline)?;
    if baseline.exists() {
        fs::remove_file(baseline).map_err(|e| e.to_string())?;
    }
    Ok(())
}
