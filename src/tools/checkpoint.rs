//! Durable, raw-byte checkpoints. Git enumerates scope; no reset/stash/checkout,
//! no clean/smudge filters, and no changes to HEAD or the user's refs.
use super::{
    workspace::{git, git_input},
    workspace_io::{self as io, Change, Result, FILE_LIMIT},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const SNAPSHOT_LIMIT: usize = 256 * 1024 * 1024;
const MAX_FILES: usize = 10_000;
const RETENTION: usize = 20;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Request {
    checkpoint_id: Option<String>,
    label: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    blob: String,
    readonly: bool,
    mode: Option<u32>,
}
#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    id: String,
    workspace: PathBuf,
    timestamp: u64,
    label: Option<String>,
    head: Option<String>,
    branch: Option<String>,
    index: Option<String>,
    staged_pack: Option<String>,
    files: BTreeMap<String, Entry>,
    bytes: usize,
    status: String,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

struct IndexLock(PathBuf);
impl IndexLock {
    fn acquire(root: &Path) -> Result<Self> {
        let p = root.join(".git/index.lock");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .map_err(|e| {
                format!("cannot lock Git index (another Git operation may be active): {e}")
            })?;
        Ok(Self(p))
    }
}
impl Drop for IndexLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn repo(root: &Path) -> Result<PathBuf> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let meta = fs::symlink_metadata(root.join(".git")).map_err(|_| "checkpoints require a normal Git repository at workspace root; linked worktrees are unsupported")?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("external .git directories/worktrees are unsupported".into());
    }
    if root
        .join(".git")
        .canonicalize()
        .map_err(|e| e.to_string())?
        != root.join(".git")
    {
        return Err(".git must not be a symlink/reparse point".into());
    }
    let top = String::from_utf8(git(
        &root,
        &["rev-parse", "--show-toplevel"],
        32 * 1024,
        true,
    )?)
    .map_err(|e| e.to_string())?;
    if Path::new(top.trim())
        .canonicalize()
        .map_err(|e| e.to_string())?
        != root
    {
        return Err("checkpoint cwd must be the repository root".into());
    }
    for name in ["index", "HEAD"] {
        if let Ok(m) = fs::symlink_metadata(root.join(".git").join(name)) {
            if !m.is_file() || m.file_type().is_symlink() {
                return Err(format!("unsupported .git/{name}"));
            }
        }
    }
    let shared = git(
        &root,
        &["rev-parse", "--shared-index-path"],
        32 * 1024,
        true,
    )?;
    if !String::from_utf8_lossy(&shared).trim().is_empty() {
        return Err(
            "split Git indexes are unsupported; disable split-index before checkpointing".into(),
        );
    }
    Ok(root)
}

fn identity(root: &Path) -> (Option<String>, Option<String>) {
    let text = |args: &[&str]| {
        git(root, args, 1024, true)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).trim().to_string())
    };
    (
        text(&["rev-parse", "--verify", "HEAD"]),
        text(&["symbolic-ref", "-q", "HEAD"]),
    )
}

fn scope(root: &Path) -> Result<BTreeSet<String>> {
    let stages = git(root, &["ls-files", "--stage", "-z"], 4 * 1024 * 1024, true)?;
    for entry in stages.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        if entry.starts_with(b"160000 ")
            || entry.starts_with(b"120000 ")
            || entry.starts_with(b"040000 ")
        {
            return Err(
                "checkpoints refuse submodules, sparse indexes and tracked symlinks".into(),
            );
        }
        let header = entry
            .split(|b| *b == b'\t')
            .next()
            .ok_or("invalid Git index entry")?;
        if !header.ends_with(b" 0") {
            return Err("resolve unmerged index entries before checkpoint operations".into());
        }
    }
    let bytes = git(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
        4 * 1024 * 1024,
        true,
    )?;
    let mut names = BTreeSet::new();
    for b in bytes.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        let name = std::str::from_utf8(b).map_err(|_| "non-UTF-8 filenames are unsupported")?;
        io::path(root, name)?;
        names.insert(name.to_string());
        if names.len() > MAX_FILES {
            return Err(format!("checkpoint exceeds {MAX_FILES} files"));
        }
    }
    Ok(names)
}

fn summary(s: &Snapshot) -> Value {
    json!({"checkpoint_id":s.id,"timestamp":s.timestamp,"head":s.head,"branch":s.branch,"label":s.label,"files":s.files.len(),"bytes":s.bytes,"dirty_state":s.status})
}

fn load(dir: &Path, root: &Path, id: &str) -> Result<Snapshot> {
    if !valid_id(id) {
        return Err("invalid checkpoint ID".into());
    }
    let s: Snapshot = serde_json::from_slice(&io::read(
        &dir.join(id).join("metadata.json"),
        8 * 1024 * 1024,
    )?)
    .map_err(|e| e.to_string())?;
    if s.version != 1 || s.id != id || s.workspace != root {
        return Err("checkpoint belongs to another workspace or has an unsupported format".into());
    }
    if s.files.len() > MAX_FILES || s.bytes > SNAPSHOT_LIMIT {
        return Err("checkpoint metadata exceeds limits".into());
    }
    Ok(s)
}

fn blob(dir: &Path, key: &str) -> Result<Vec<u8>> {
    checked_blob(dir, key, FILE_LIMIT)
}

fn checked_blob(dir: &Path, key: &str, limit: usize) -> Result<Vec<u8>> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid checkpoint blob".into());
    }
    let bytes = io::read(&dir.join(key), limit)?;
    if hash(&bytes) != key {
        return Err("checkpoint blob checksum mismatch".into());
    }
    Ok(bytes)
}

pub fn execute(name: &str, root: &Path, input: &Value) -> Result<Value> {
    execute_at(
        name,
        root,
        input,
        &crate::cmd::init::config_dir().join("checkpoints"),
    )
}

fn execute_at(name: &str, root: &Path, input: &Value, storage: &Path) -> Result<Value> {
    let req: Request = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
    let root = repo(root)?;
    let dir = storage.join(hash(root.to_string_lossy().as_bytes()));
    // A home directory used as workspace must never contain checkpoint storage.
    let mut ancestor = dir.as_path();
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or("invalid checkpoint storage")?;
    }
    if ancestor
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(&root)
    {
        return Err("checkpoint storage must be outside the workspace".into());
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let list = || -> Result<Vec<Snapshot>> {
        let mut snapshots = Vec::new();
        for e in fs::read_dir(&dir).map_err(|e| e.to_string())?.take(1000) {
            let e = e.map_err(|e| e.to_string())?;
            let id = e.file_name().to_string_lossy().into_owned();
            if valid_id(&id) {
                snapshots.push(load(&dir, &root, &id)?);
            }
        }
        snapshots.sort_by_key(|s| s.timestamp);
        Ok(snapshots)
    };
    match name {
        "list_checkpoints" => Ok(
            json!({"checkpoints":list()?.iter().map(summary).collect::<Vec<_>>(),"retention_limit":RETENTION}),
        ),
        "delete_checkpoint" => {
            let id = req
                .checkpoint_id
                .as_deref()
                .ok_or("checkpoint_id required")?;
            load(&dir, &root, id)?;
            let target = dir.join(id);
            let resolved = target.canonicalize().map_err(|e| e.to_string())?;
            if resolved.parent() != Some(dir.canonicalize().map_err(|e| e.to_string())?.as_path()) {
                return Err("unsafe checkpoint storage path".into());
            }
            fs::remove_dir_all(target).map_err(|e| e.to_string())?;
            Ok(json!({"deleted":id}))
        }
        "create_checkpoint" => {
            if list()?.len() >= RETENTION {
                return Err(format!("retention limit of {RETENTION} checkpoints reached; delete an old checkpoint explicitly"));
            }
            if req.label.as_ref().is_some_and(|s| s.len() > 256) {
                return Err("label exceeds 256 bytes".into());
            }
            let _lock = IndexLock::acquire(&root)?;
            let (head, branch) = identity(&root);
            let names = scope(&root)?;
            let id = io::id();
            let dest = dir.join(&id);
            fs::create_dir(&dest).map_err(|e| e.to_string())?;
            let capture = (|| {
                let mut s = Snapshot {
                    version: 1,
                    id: id.clone(),
                    workspace: root.clone(),
                    timestamp: io::timestamp(),
                    label: req.label,
                    head,
                    branch,
                    index: None,
                    staged_pack: None,
                    files: BTreeMap::new(),
                    bytes: 0,
                    status: String::from_utf8_lossy(&git(
                        &root,
                        &["status", "--short"],
                        32 * 1024,
                        true,
                    )?)
                    .into_owned(),
                };
                for name in names.iter() {
                    let p = io::path(&root, name)?;
                    if !p.exists() {
                        continue;
                    } // tracked deletion at checkpoint time
                    if !p.is_file() {
                        return Err(format!(
                            "unsupported checkpoint entry (nested repository?): {name}"
                        ));
                    }
                    let bytes = io::read(&p, FILE_LIMIT)?;
                    s.bytes += bytes.len();
                    if s.bytes > SNAPSHOT_LIMIT {
                        return Err("checkpoint exceeds 256 MiB".into());
                    }
                    let key = hash(&bytes);
                    fs::write(dest.join(&key), &bytes).map_err(|e| e.to_string())?;
                    let meta = fs::metadata(&p).map_err(|e| e.to_string())?;
                    #[cfg(unix)]
                    let mode = {
                        use std::os::unix::fs::PermissionsExt;
                        Some(meta.permissions().mode())
                    };
                    #[cfg(not(unix))]
                    let mode = None;
                    s.files.insert(
                        name.clone(),
                        Entry {
                            blob: key,
                            readonly: meta.permissions().readonly(),
                            mode,
                        },
                    );
                }
                let index = root.join(".git/index");
                if index.exists() {
                    let bytes = io::read(&index, FILE_LIMIT)?;
                    let key = hash(&bytes);
                    fs::write(dest.join(&key), bytes).map_err(|e| e.to_string())?;
                    s.index = Some(key);
                }
                // Raw index bytes can refer to staged blobs later pruned by Git GC.
                let stages = git(&root, &["ls-files", "--stage", "-z"], 4 * 1024 * 1024, true)?;
                let objects: BTreeSet<_> = stages
                    .split(|b| *b == 0)
                    .filter(|s| !s.is_empty())
                    .filter_map(|entry| entry.split(|b| *b == b' ').nth(1))
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .collect();
                if !objects.is_empty() {
                    let input =
                        (objects.into_iter().collect::<Vec<_>>().join("\n") + "\n").into_bytes();
                    let sizes = git_input(
                        &root,
                        &["cat-file", "--batch-check=%(objectsize)"],
                        1024 * 1024,
                        true,
                        Some(input.clone()),
                    )?;
                    let mut staged_bytes = 0usize;
                    for line in String::from_utf8_lossy(&sizes).lines() {
                        let size = line
                            .parse::<usize>()
                            .map_err(|_| "missing or invalid staged Git object")?;
                        if size > FILE_LIMIT {
                            return Err("staged file exceeds 16 MiB".into());
                        }
                        staged_bytes = staged_bytes
                            .checked_add(size)
                            .ok_or("staged data too large")?;
                        if staged_bytes > SNAPSHOT_LIMIT {
                            return Err("staged objects exceed 256 MiB".into());
                        }
                    }
                    let pack = git_input(
                        &root,
                        &["pack-objects", "--stdout"],
                        SNAPSHOT_LIMIT,
                        true,
                        Some(input),
                    )?;
                    let key = hash(&pack);
                    fs::write(dest.join(&key), pack).map_err(|e| e.to_string())?;
                    s.staged_pack = Some(key);
                }
                // Refuse a moving snapshot rather than advertise a coherent checkpoint.
                if identity(&root) != (s.head.clone(), s.branch.clone()) || scope(&root)? != names {
                    return Err(
                        "workspace/Git state changed while checkpointing; stop writers and retry"
                            .into(),
                    );
                }
                for (name, entry) in &s.files {
                    if hash(&io::read(&io::path(&root, name)?, FILE_LIMIT)?) != entry.blob {
                        return Err(format!("{name} changed during checkpoint"));
                    }
                }
                fs::write(
                    dest.join("metadata.json"),
                    serde_json::to_vec_pretty(&s).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                eprintln!("[tools] checkpoint created: {id}, {} files", s.files.len());
                Ok(summary(&s))
            })();
            if capture.is_err() {
                let _ = fs::remove_dir_all(&dest);
            }
            capture
        }
        "rollback_checkpoint" => {
            let id = req
                .checkpoint_id
                .as_deref()
                .ok_or("checkpoint_id required")?;
            let s = load(&dir, &root, id)?;
            let lock = IndexLock::acquire(&root)?;
            if identity(&root) != (s.head.clone(), s.branch.clone()) {
                return Err("HEAD/branch changed since checkpoint; refusing rollback".into());
            }
            let mut names = scope(&root)?;
            names.extend(s.files.keys().cloned());
            let dest = dir.join(id);
            let index = s.index.as_ref().map(|key| blob(&dest, key)).transpose()?;
            let pack = s
                .staged_pack
                .as_ref()
                .map(|key| checked_blob(&dest, key, SNAPSHOT_LIMIT))
                .transpose()?;
            let mut changes = Vec::new();
            let mut removed = Vec::new();
            let mut restored = Vec::new();
            let mut total = 0;
            for name in names {
                let p = io::path(&root, &name)?;
                let before = if p.exists() {
                    Some(io::read(&p, FILE_LIMIT)?)
                } else {
                    None
                };
                let entry = s.files.get(&name);
                let after = entry.map(|e| blob(&dest, &e.blob)).transpose()?;
                total += before.as_ref().map_or(0, Vec::len) + after.as_ref().map_or(0, Vec::len);
                if total > SNAPSHOT_LIMIT * 2 {
                    return Err("rollback exceeds 512 MiB preparation limit".into());
                }
                let permissions = fs::metadata(&p).ok().map(|m| m.permissions());
                if before != after {
                    if after.is_some() {
                        restored.push(name.clone());
                    } else {
                        removed.push(name.clone());
                    }
                    changes.push(Change {
                        name,
                        before,
                        after,
                        permissions,
                    });
                }
            }
            if let Some(bytes) = &index {
                fs::write(&lock.0, bytes).map_err(|e| e.to_string())?;
            }
            // Import verified immutable objects before touching working files/index.
            if let Some(pack) = pack {
                git_input(&root, &["index-pack", "--stdin"], 4096, true, Some(pack))?;
            }
            io::commit(&root, &changes)?;
            let index_result = if index.is_some() {
                fs::rename(&lock.0, root.join(".git/index"))
            } else if root.join(".git/index").exists() {
                fs::remove_file(root.join(".git/index"))
            } else {
                Ok(())
            };
            if let Err(e) = index_result {
                let inverse: Vec<_> = changes
                    .into_iter()
                    .map(|c| Change {
                        name: c.name,
                        before: c.after,
                        after: c.before,
                        permissions: c.permissions,
                    })
                    .collect();
                let recovery = io::commit(&root, &inverse);
                return Err(format!(
                    "index restore failed: {e}; working-tree recovery: {recovery:?}"
                ));
            }
            let mut warnings = Vec::new();
            for (name, entry) in &s.files {
                let p = io::path(&root, name)?;
                let mut permissions = fs::metadata(&p).map_err(|e| e.to_string())?.permissions();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Some(mode) = entry.mode {
                        permissions.set_mode(mode);
                    }
                }
                #[cfg(windows)]
                permissions.set_readonly(entry.readonly);
                if let Err(e) = fs::set_permissions(&p, permissions) {
                    warnings.push(format!("{name}: permissions: {e}"));
                }
            }
            eprintln!(
                "[tools] rollback {id}: {} restored, {} removed",
                restored.len(),
                removed.len()
            );
            Ok(
                json!({"checkpoint_id":id,"restored":restored,"removed":removed,"index_restored":true,"warnings":warnings}),
            )
        }
        _ => Err(format!("unknown checkpoint operation: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_objects_survive_pruning_and_oversize_is_rejected() {
        let t = setup();
        let store = io::Temp::new();
        fs::write(t.0.join("tracked"), "unique staged data\n").unwrap();
        git(&t.0, &["add", "tracked"], 4096, true).unwrap();
        let oid = String::from_utf8(git(&t.0, &["rev-parse", ":tracked"], 1024, true).unwrap())
            .unwrap()
            .trim()
            .to_string();
        let c = execute_at("create_checkpoint", &t.0, &json!({}), &store.0).unwrap();
        fs::write(t.0.join("tracked"), "later data\n").unwrap();
        git(&t.0, &["add", "tracked"], 4096, true).unwrap();
        // Simulate GC of the former staged object in this isolated test repo.
        fs::remove_file(t.0.join(".git/objects").join(&oid[..2]).join(&oid[2..])).unwrap();
        execute_at(
            "rollback_checkpoint",
            &t.0,
            &json!({"checkpoint_id":c["checkpoint_id"]}),
            &store.0,
        )
        .unwrap();
        assert_eq!(
            git(&t.0, &["show", ":tracked"], 4096, true).unwrap(),
            b"unique staged data\n"
        );
        fs::File::create(t.0.join("huge"))
            .unwrap()
            .set_len(FILE_LIMIT as u64 + 1)
            .unwrap();
        assert!(execute_at("create_checkpoint", &t.0, &json!({}), &store.0)
            .unwrap_err()
            .contains("limit"));
    }
    #[test]
    fn locked_index_and_corrupted_checkpoint_fail_without_writes() {
        let t = setup();
        let store = io::Temp::new();
        fs::write(t.0.join(".git/index.lock"), "busy").unwrap();
        assert!(execute_at("create_checkpoint", &t.0, &json!({}), &store.0).is_err());
        fs::remove_file(t.0.join(".git/index.lock")).unwrap();
        let c = execute_at("create_checkpoint", &t.0, &json!({}), &store.0).unwrap();
        let root = t.0.canonicalize().unwrap();
        let dir = store.0.join(hash(root.to_string_lossy().as_bytes()));
        let id = c["checkpoint_id"].as_str().unwrap();
        let s = load(&dir, &root, id).unwrap();
        let entry = s.files.get("tracked").unwrap();
        fs::write(dir.join(id).join(&entry.blob), "corrupt").unwrap();
        fs::write(t.0.join("tracked"), "keep current").unwrap();
        assert!(execute_at(
            "rollback_checkpoint",
            &t.0,
            &json!({"checkpoint_id":id}),
            &store.0
        )
        .is_err());
        assert_eq!(
            fs::read_to_string(t.0.join("tracked")).unwrap(),
            "keep current"
        );
    }
    #[test]
    fn unborn_repository_and_storage_isolation() {
        let t = io::Temp::new();
        let store = io::Temp::new();
        git(&t.0, &["init"], 4096, true).unwrap();
        fs::write(t.0.join("user"), "before").unwrap();
        assert!(execute_at("create_checkpoint", &t.0, &json!({}), &t.0.join("storage")).is_err());
        let c = execute_at("create_checkpoint", &t.0, &json!({}), &store.0).unwrap();
        fs::write(t.0.join("user"), "after").unwrap();
        git(&t.0, &["add", "user"], 4096, true).unwrap();
        execute_at(
            "rollback_checkpoint",
            &t.0,
            &json!({"checkpoint_id":c["checkpoint_id"]}),
            &store.0,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(t.0.join("user")).unwrap(), "before");
        assert!(!t.0.join(".git/index").exists());
    }
    #[test]
    fn traversal_in_checkpoint_metadata_is_rejected_atomically() {
        let t = setup();
        let store = io::Temp::new();
        let c = execute_at("create_checkpoint", &t.0, &json!({}), &store.0).unwrap();
        let root = t.0.canonicalize().unwrap();
        let dir = store.0.join(hash(root.to_string_lossy().as_bytes()));
        let id = c["checkpoint_id"].as_str().unwrap();
        let mut s = load(&dir, &root, id).unwrap();
        let entry = s.files.remove("tracked").unwrap();
        s.files.insert("../outside".into(), entry);
        fs::write(
            dir.join(id).join("metadata.json"),
            serde_json::to_vec(&s).unwrap(),
        )
        .unwrap();
        fs::write(t.0.join("tracked"), "keep").unwrap();
        assert!(execute_at(
            "rollback_checkpoint",
            &t.0,
            &json!({"checkpoint_id":id}),
            &store.0
        )
        .is_err());
        assert_eq!(fs::read_to_string(t.0.join("tracked")).unwrap(), "keep");
    }
    fn setup() -> io::Temp {
        let t = io::Temp::new();
        git(&t.0, &["init"], 4096, true).unwrap();
        fs::write(t.0.join("tracked"), "base\n").unwrap();
        fs::write(t.0.join(".gitignore"), "ignored/\n").unwrap();
        git(&t.0, &["add", "."], 4096, true).unwrap();
        git(
            &t.0,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=",
                "commit",
                "-m",
                "initial",
            ],
            4096,
            true,
        )
        .unwrap();
        t
    }
    #[test]
    fn rollback_preserves_staged_unstaged_untracked_and_deletions() {
        let t = setup();
        let store = io::Temp::new();
        fs::write(t.0.join("tracked"), "staged\n").unwrap();
        git(&t.0, &["add", "tracked"], 4096, true).unwrap();
        fs::write(t.0.join("tracked"), "user unstaged\n").unwrap();
        fs::write(t.0.join("untracked"), "user file").unwrap();
        let index_before = fs::read(t.0.join(".git/index")).unwrap();
        let c = execute_at(
            "create_checkpoint",
            &t.0,
            &json!({"label":"before"}),
            &store.0,
        )
        .unwrap();
        let arg = json!({"checkpoint_id":c["checkpoint_id"]});
        fs::remove_file(t.0.join("tracked")).unwrap();
        fs::write(t.0.join("untracked"), "changed").unwrap();
        fs::write(t.0.join("new"), "later").unwrap();
        git(&t.0, &["add", "."], 4096, true).unwrap();
        execute_at("rollback_checkpoint", &t.0, &arg, &store.0).unwrap();
        assert_eq!(
            fs::read_to_string(t.0.join("tracked")).unwrap(),
            "user unstaged\n"
        );
        assert_eq!(
            fs::read_to_string(t.0.join("untracked")).unwrap(),
            "user file"
        );
        assert_eq!(fs::read(t.0.join(".git/index")).unwrap(), index_before);
        assert!(!t.0.join("new").exists());
        assert_eq!(
            execute_at("list_checkpoints", &t.0, &json!({}), &store.0).unwrap()["checkpoints"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        execute_at("delete_checkpoint", &t.0, &arg, &store.0).unwrap();
        assert!(execute_at("rollback_checkpoint", &t.0, &arg, &store.0).is_err());
    }
    #[test]
    fn clean_isolation_and_head_safety() {
        let t = setup();
        let other = setup();
        let store = io::Temp::new();
        let c = execute_at("create_checkpoint", &t.0, &json!({}), &store.0).unwrap();
        let arg = json!({"checkpoint_id":c["checkpoint_id"]});
        assert!(execute_at("rollback_checkpoint", &other.0, &arg, &store.0).is_err());
        assert!(execute_at(
            "delete_checkpoint",
            &t.0,
            &json!({"checkpoint_id":"../../x"}),
            &store.0
        )
        .is_err());
        fs::write(t.0.join("tracked"), "later").unwrap();
        execute_at("rollback_checkpoint", &t.0, &arg, &store.0).unwrap();
        assert_eq!(fs::read_to_string(t.0.join("tracked")).unwrap(), "base\n");
        git(
            &t.0,
            &["symbolic-ref", "HEAD", "refs/heads/another"],
            4096,
            true,
        )
        .unwrap();
        assert!(execute_at("rollback_checkpoint", &t.0, &arg, &store.0).is_err());
    }
    #[test]
    fn preexisting_deletion_and_ignored_artifacts() {
        let t = setup();
        let store = io::Temp::new();
        fs::remove_file(t.0.join("tracked")).unwrap();
        let c = execute_at("create_checkpoint", &t.0, &json!({}), &store.0).unwrap();
        fs::write(t.0.join("tracked"), "recreated").unwrap();
        fs::create_dir(t.0.join("ignored")).unwrap();
        fs::write(t.0.join("ignored/build"), "artifact").unwrap();
        execute_at(
            "rollback_checkpoint",
            &t.0,
            &json!({"checkpoint_id":c["checkpoint_id"]}),
            &store.0,
        )
        .unwrap();
        assert!(!t.0.join("tracked").exists());
        assert!(t.0.join("ignored/build").exists());
    }
}
