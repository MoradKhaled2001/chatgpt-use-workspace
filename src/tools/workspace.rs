use super::workspace_io::{self as io, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use walkdir::WalkDir;

/// Bounded Git capture, with optional strict overflow failure for checkpoints.
/// Disable optional locks, pagers, fsmonitor and environment repository redirects.
pub(crate) fn git(root: &Path, args: &[&str], limit: usize, strict: bool) -> Result<Vec<u8>> {
    git_input(root, args, limit, strict, None)
}

pub(super) fn git_input(
    root: &Path,
    args: &[&str],
    limit: usize,
    strict: bool,
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut cmd = Command::new("git");
    cmd.args([
        "--no-pager",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
    ])
    .args(args)
    .current_dir(root)
    .stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(parent) = root.parent() {
        cmd.env("GIT_CEILING_DIRECTORIES", parent);
    }
    #[cfg(test)]
    cmd.env("GIT_CONFIG_NOSYSTEM", "1").env(
        "GIT_CONFIG_GLOBAL",
        if cfg!(windows) { "NUL" } else { "/dev/null" },
    );
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Git unavailable: {e}"))?;
    let writer = input.map(|bytes| {
        let stdin = child.stdin.take();
        std::thread::spawn(move || {
            stdin
                .ok_or_else(|| std::io::Error::other("missing Git stdin"))?
                .write_all(&bytes)
        })
    });
    let stdout = child.stdout.take().ok_or("Git stdout unavailable")?;
    let stderr = child.stderr.take().ok_or("Git stderr unavailable")?;
    let errors = std::thread::spawn(move || {
        let mut stream = stderr;
        let mut captured = Vec::new();
        let mut buf = [0; 4096];
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            let keep = n.min(4096usize.saturating_sub(captured.len()));
            captured.extend_from_slice(&buf[..keep]);
        }
        captured
    });
    let reader = std::thread::spawn(move || {
        let mut result = Vec::new();
        let mut stream = stdout;
        let mut buf = [0; 8192];
        let mut overflow = false;
        loop {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let keep = n.min(limit.saturating_sub(result.len()));
                    result.extend_from_slice(&buf[..keep]);
                    overflow |= keep < n;
                }
            }
        }
        (result, overflow)
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Git command timed out (15 seconds)".into());
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let (out, overflow) = reader.join().map_err(|_| "Git output reader failed")?;
    let errors = errors.join().map_err(|_| "Git error reader failed")?;
    if let Some(writer) = writer {
        writer
            .join()
            .map_err(|_| "Git stdin writer failed")?
            .map_err(|e| format!("Git stdin: {e}"))?;
    }
    if !status.success() {
        return Err(format!(
            "Git {:?} failed ({status}): {}",
            args.first(),
            String::from_utf8_lossy(&errors).trim()
        ));
    }
    if strict && overflow {
        return Err(format!("Git output exceeds {limit} byte limit"));
    }
    Ok(out)
}

fn git_text(root: &Path, args: &[&str], limit: usize) -> Option<String> {
    git(root, args, limit, true)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
}

fn excerpt(root: &Path, name: &str, limit: usize) -> Option<Value> {
    let p = io::path(root, name).ok()?;
    let file = std::fs::File::open(p).ok()?;
    let mut b = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut b).ok()?;
    let truncated = b.len() > limit;
    b.truncate(limit);
    Some(json!({"path":name,"text":String::from_utf8_lossy(&b),"truncated":truncated}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstructionRequest {
    #[serde(default = "default_path")]
    path: String,
}
fn default_path() -> String {
    ".".into()
}

pub fn instructions(root: &Path, input: &Value) -> Result<Value> {
    let req: InstructionRequest =
        serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let target = io::path(&root, &req.path)?;
    let directory = if target.is_dir() {
        target.as_path()
    } else {
        target.parent().ok_or("invalid target")?
    };
    let mut dirs: Vec<_> = directory
        .ancestors()
        .take_while(|p| p.starts_with(&root))
        .collect();
    dirs.reverse();
    let mut entries = Vec::new();
    let truncated = dirs.len() > 32;
    for dir in dirs.into_iter().take(32) {
        let name = dir
            .join("AGENTS.md")
            .strip_prefix(&root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if let Some(e) = excerpt(&root, &name, 4096) {
            entries.push(e);
        }
    }
    Ok(
        json!({"target":req.path,"instructions":entries,"truncated":truncated,"precedence":"root to target; nested instructions apply within their directory; read truncated files in full before editing"}),
    )
}

pub fn context(root: &Path) -> Result<Value> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut overview = Vec::new();
    let mut manifests = Vec::new();
    let mut instruction_files = Vec::new();
    let mut source_dirs = Vec::new();
    let mut types = Vec::new();
    let mut hints = Vec::new();
    let mut commands = serde_json::Map::new();
    let mut warnings = Vec::new();
    let mut visited = 0;
    let mut truncated = false;
    let names = [
        "package.json",
        "pnpm-workspace.yaml",
        "yarn.lock",
        "package-lock.json",
        "pnpm-lock.yaml",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "pyproject.toml",
        "requirements.txt",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "Makefile",
        "CMakeLists.txt",
        "global.json",
    ];
    for item in WalkDir::new(&root)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            ![
                ".git",
                "node_modules",
                "target",
                "dist",
                "build",
                ".venv",
                "vendor",
                ".build-tools",
            ]
            .contains(&e.file_name().to_string_lossy().as_ref())
                && (e.depth() == 0
                    || e.path()
                        .strip_prefix(&root)
                        .ok()
                        .is_some_and(|p| io::path(&root, &p.to_string_lossy()).is_ok()))
        })
    {
        let e = match item {
            Ok(e) => e,
            Err(_) => continue,
        };
        visited += 1;
        if visited > 1000 {
            truncated = true;
            break;
        }
        if e.depth() == 0 || e.file_type().is_symlink() {
            continue;
        }
        let name = e.file_name().to_string_lossy();
        let rel = e
            .path()
            .strip_prefix(&root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if io::path(&root, &rel).is_err() {
            continue;
        }
        if e.depth() == 1 && overview.len() < 100 {
            overview.push(json!({"path":rel,"directory":e.file_type().is_dir()}));
        }
        if e.file_type().is_dir()
            && ["src", "app", "lib", "tests", "packages", "apps", "include"]
                .contains(&name.as_ref())
            && source_dirs.len() < 64
        {
            source_dirs.push(rel.clone());
        }
        if (names.contains(&name.as_ref()) || name.ends_with(".sln") || name.ends_with(".csproj"))
            && manifests.len() < 100
        {
            manifests.push(rel.clone());
        }
        if ["AGENTS.md", "CLAUDE.md", "CONTRIBUTING.md"].contains(&name.as_ref())
            && instruction_files.len() < 24
        {
            if let Some(v) = excerpt(&root, &rel, 2048) {
                instruction_files.push(v);
            }
        }
    }
    let has = |s: &str| manifests.iter().any(|p| p == s);
    let manager = if has("pnpm-lock.yaml") || has("pnpm-workspace.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else {
        "npm"
    };
    let mut package = Value::Null;
    if has("package.json") {
        types.push("JavaScript/TypeScript");
        hints.push(manager.to_string());
        match io::path(&root, "package.json")
            .and_then(|p| io::read(&p, 256 * 1024))
            .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string()))
        {
            Ok(v) => {
                package = json!({"name":v["name"].as_str().map(|s| s.chars().take(256).collect::<String>()), "package_manager":v["packageManager"].as_str().map(|s| s.chars().take(256).collect::<String>())});
                for key in ["dev", "start", "build", "test", "lint", "typecheck"] {
                    if let Some(script) = v["scripts"][key].as_str() {
                        commands.insert(key.into(), json!({"command":format!("{manager} run {key}"),"script":script.chars().take(1024).collect::<String>()}));
                    }
                }
            }
            Err(e) => warnings.push(format!("package.json: {e}")),
        }
    }
    let cargo = if has("Cargo.toml") {
        types.push("Rust");
        hints.push("cargo".into());
        for (key, cmd) in [
            ("rust_build", "cargo build"),
            ("rust_test", "cargo test"),
            ("rust_lint", "cargo clippy"),
            ("rust_format", "cargo fmt --check"),
        ] {
            commands.insert(key.into(), json!({"command":cmd}));
        }
        // Excerpt preserves package/workspace declarations without running cargo or loading dependencies.
        excerpt(&root, "Cargo.toml", 4096)
    } else {
        None
    };
    for (manifest, kind, hint) in [
        ("pyproject.toml", "Python", "python"),
        ("requirements.txt", "Python", "pip"),
        ("go.mod", "Go", "go"),
        ("pom.xml", "Java", "maven"),
        ("build.gradle", "JVM", "gradle"),
        ("build.gradle.kts", "JVM", "gradle"),
        ("CMakeLists.txt", "C/C++", "cmake"),
        ("Makefile", "Make", "make"),
    ] {
        if has(manifest) {
            types.push(kind);
            hints.push(hint.into());
        }
    }
    if manifests
        .iter()
        .any(|s| s.ends_with(".sln") || s.ends_with(".csproj"))
    {
        types.push(".NET");
        hints.push("dotnet".into());
    }
    types.sort();
    types.dedup();
    let local_git = root.join(".git").is_dir()
        && root
            .join(".git")
            .canonicalize()
            .is_ok_and(|p| p.starts_with(&root));
    let is_git = local_git
        && git_text(&root, &["rev-parse", "--is-inside-work-tree"], 128).as_deref() == Some("true");
    let status = if is_git {
        git(
            &root,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--",
                ".",
            ],
            32 * 1024,
            true,
        )
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
    } else {
        None
    };
    let mut staged = Vec::new();
    let mut modified = Vec::new();
    let mut untracked = Vec::new();
    if let Some(s) = &status {
        let mut records = s.split('\0');
        // Do not trim porcelain leading spaces (handled below via raw status).
        while let Some(line) = records.next() {
            if line.len() < 3 {
                continue;
            }
            let xy = &line.as_bytes()[..2];
            let name = String::from_utf8_lossy(&line.as_bytes()[3..]).into_owned();
            if xy == b"??" {
                untracked.push(name);
            } else {
                if xy[0] != b' ' {
                    staged.push(name.clone());
                }
                if xy[1] != b' ' {
                    modified.push(name);
                }
            }
            if xy.contains(&b'R') || xy.contains(&b'C') {
                records.next();
            }
        }
    }
    if is_git && status.is_none() {
        warnings.push("Git status unavailable or exceeds 32 KiB; dirty state unknown".into());
    }
    Ok(
        json!({"workspace_root":root,"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,
        "git":{"is_repository":is_git,"branch":if is_git { git_text(&root,&["symbolic-ref","--short","HEAD"],256) } else { None },"head":if is_git { git_text(&root,&["rev-parse","--short","HEAD"],128) } else { None },"dirty":status.as_ref().map(|s| !s.is_empty()),"staged":staged,"modified":modified,"untracked":untracked},
        "top_level":overview,"source_directories":source_dirs,"project_types":types,"manifests":manifests,"commands":commands,"package":package,"cargo_manifest":cargo,"toolchain_hints":hints,
        "instruction_files":instruction_files,"agents_present":io::path(&root,"AGENTS.md").is_ok_and(|p| p.is_file()),"readme_present":(["README.md","README","README.rst"].iter().any(|s| io::path(&root,s).is_ok_and(|p| p.is_file()))),
        "scan":{"entries_visited":visited.min(1000),"max_depth":3,"truncated":truncated},"warnings":warnings}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn git_status_preserves_porcelain_spaces_and_scope() {
        let t = io::Temp::new();
        git(&t.0, &["init"], 4096, true).unwrap();
        fs::write(t.0.join("file with spaces"), "staged").unwrap();
        git(&t.0, &["add", "."], 4096, true).unwrap();
        fs::write(t.0.join("file with spaces"), "modified").unwrap();
        fs::write(t.0.join("new"), "untracked").unwrap();
        let c = context(&t.0).unwrap();
        assert_eq!(c["git"]["dirty"], true);
        assert_eq!(c["git"]["staged"][0], "file with spaces");
        assert_eq!(c["git"]["modified"][0], "file with spaces");
        assert_eq!(c["git"]["untracked"][0], "new");
    }
    #[test]
    fn instructions_refuse_symlink_escape() {
        let t = io::Temp::new();
        let outside = io::Temp::new();
        fs::write(outside.0.join("AGENTS.md"), "outside secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside.0, t.0.join("link")).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside.0, t.0.join("link")).is_err() {
            return;
        }
        assert!(instructions(&t.0, &json!({"path":"link/file"})).is_err());
        assert!(!context(&t.0)
            .unwrap()
            .to_string()
            .contains("outside secret"));
    }
    #[test]
    fn context_manifests_and_instructions() {
        let t = io::Temp::new();
        fs::write(
            t.0.join("package.json"),
            r#"{"scripts":{"test":"vitest","dev":"vite"}}"#,
        )
        .unwrap();
        fs::write(t.0.join("AGENTS.md"), "root rules").unwrap();
        fs::create_dir(t.0.join("src")).unwrap();
        fs::write(t.0.join("src/AGENTS.md"), "nested rules").unwrap();
        let c = context(&t.0).unwrap();
        assert_eq!(c["commands"]["test"]["command"], "npm run test");
        assert_eq!(c["git"]["is_repository"], false);
        assert_eq!(
            instructions(&t.0, &json!({"path":"src/new.rs"})).unwrap()["instructions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(instructions(&t.0, &json!({"path":"../escape"})).is_err());
        fs::write(t.0.join("package.json"), "bad json").unwrap();
        assert!(!context(&t.0).unwrap()["warnings"]
            .as_array()
            .unwrap()
            .is_empty());
    }
    #[test]
    fn context_is_bounded() {
        let t = io::Temp::new();
        fs::write(t.0.join("AGENTS.md"), "x".repeat(100_000)).unwrap();
        for i in 0..1100 {
            fs::write(t.0.join(format!("f{i}")), "").unwrap();
        }
        let c = context(&t.0).unwrap();
        assert_eq!(c["scan"]["truncated"], true);
        assert!(c.to_string().len() < 64 * 1024);
    }
}
