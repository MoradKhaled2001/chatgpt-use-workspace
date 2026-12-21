//! Strict, deliberately small Codex patch dialect. No fuzzy hunk matching.
use super::workspace_io::{self as io, Change, Result, FILE_LIMIT};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path};

const PATCH_LIMIT: usize = 4 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    patch: String,
}

fn original(root: &Path, name: &str) -> Result<(Vec<u8>, fs::Permissions)> {
    let p = io::path(root, name)?;
    let m = fs::metadata(&p).map_err(|e| format!("{name}: {e}"))?;
    if !m.is_file() {
        return Err(format!("not a regular file: {name}"));
    }
    let data = io::read(&p, FILE_LIMIT)?;
    if data.contains(&0) || std::str::from_utf8(&data).is_err() {
        return Err(format!("not UTF-8 text: {name}"));
    }
    Ok((data, m.permissions()))
}

pub fn apply(root: &Path, input: &Value) -> Result<Value> {
    let request: Request = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
    if request.patch.contains('\0') {
        return Err("patch must be text without NUL bytes".into());
    }
    if request.patch.len() > PATCH_LIMIT {
        return Err("patch exceeds 4 MiB".into());
    }
    let text = request.patch.replace("\r\n", "\n");
    let lines: Vec<_> = text.lines().collect();
    if lines.first() != Some(&"*** Begin Patch") || lines.last() != Some(&"*** End Patch") {
        return Err("expected *** Begin Patch and *** End Patch".into());
    }
    let mut i = 1;
    let mut changes = Vec::new();
    let mut summary =
        json!({"modified":[],"created":[],"deleted":[],"renamed":[],"hunks":0,"warnings":[]});
    let mut targets = BTreeSet::new();
    let mut total = 0;
    let mut hunks = 0;
    while i < lines.len() - 1 {
        let header = lines[i];
        i += 1;
        let (kind, name) = if let Some(n) = header.strip_prefix("*** Add File: ") {
            ("created", n)
        } else if let Some(n) = header.strip_prefix("*** Delete File: ") {
            ("deleted", n)
        } else if let Some(n) = header.strip_prefix("*** Update File: ") {
            ("modified", n)
        } else {
            return Err(format!("invalid patch header on line {i}: {header}"));
        };
        let p = io::path(root, name)?;
        let key = name.replace('\\', "/");
        let key = if cfg!(windows) {
            key.to_lowercase()
        } else {
            key
        };
        if !targets.insert(key) {
            return Err(format!("duplicate patch path: {name}"));
        }
        if targets.len() > 256 {
            return Err("patch exceeds 256 targets".into());
        }
        match kind {
            "created" => {
                if p.exists() {
                    return Err(format!("add target already exists: {name}"));
                }
                let mut data = String::new();
                while i < lines.len() - 1 && !lines[i].starts_with("*** ") {
                    if lines[i] == "\\ No newline at end of file" {
                        if !data.ends_with('\n') {
                            return Err("misplaced no-newline marker".into());
                        }
                        data.pop();
                        i += 1;
                        break;
                    }
                    let line = lines[i]
                        .strip_prefix('+')
                        .ok_or_else(|| format!("add line {} must begin with +", i + 1))?;
                    data.push_str(line);
                    data.push('\n');
                    i += 1;
                }
                changes.push(Change {
                    name: name.into(),
                    before: None,
                    after: Some(data.into_bytes()),
                    permissions: None,
                });
            }
            "deleted" => {
                let (before, permissions) = original(root, name)?;
                changes.push(Change {
                    name: name.into(),
                    before: Some(before),
                    after: None,
                    permissions: Some(permissions),
                });
            }
            _ => {
                let (before, permissions) = original(root, name)?;
                let source = std::str::from_utf8(&before).map_err(|e| e.to_string())?;
                let crlf = source.contains("\r\n");
                if crlf && source.replace("\r\n", "").contains('\n') {
                    return Err(format!("mixed line endings in {name}; use edit_file for an exact byte-preserving edit"));
                }
                let normalized = source.replace("\r\n", "\n");
                let old: Vec<&str> = normalized.split_terminator('\n').collect();
                let mut final_newline = source.ends_with('\n');
                let mut move_to = None;
                if let Some(dest) = lines[i].strip_prefix("*** Move to: ") {
                    let target = io::path(root, dest)?;
                    if target.exists() {
                        return Err(format!("move destination exists: {dest}"));
                    }
                    move_to = Some(dest.to_string());
                    i += 1;
                }
                let mut result: Vec<String> = Vec::new();
                let mut offset = 0;
                let mut file_hunks = 0;
                while i < lines.len() - 1 && lines[i].starts_with("@@") {
                    if lines[i] != "@@" && !lines[i].starts_with("@@ ") {
                        return Err(format!("invalid hunk header: {}", lines[i]));
                    }
                    i += 1;
                    let mut expected = Vec::new();
                    let mut replacement = Vec::new();
                    let mut eof = false;
                    while i < lines.len() - 1
                        && !lines[i].starts_with("@@")
                        && !lines[i].starts_with("*** ")
                    {
                        let line = lines[i];
                        if line == "\\ No newline at end of file" {
                            final_newline = false;
                            i += 1;
                            continue;
                        }
                        match line.as_bytes().first() {
                            Some(b' ') => {
                                expected.push(&line[1..]);
                                replacement.push(line[1..].to_string());
                            }
                            Some(b'-') => expected.push(&line[1..]),
                            Some(b'+') => replacement.push(line[1..].to_string()),
                            _ => {
                                return Err(format!(
                                    "invalid hunk line {}: prefix with space, + or -",
                                    i + 1
                                ))
                            }
                        }
                        i += 1;
                    }
                    if lines.get(i) == Some(&"*** End of File") {
                        eof = true;
                        i += 1;
                    }
                    let positions: Vec<_> = if expected.is_empty() {
                        if old.is_empty() && file_hunks == 0 {
                            vec![0]
                        } else {
                            return Err(format!("hunk in {name} needs context"));
                        }
                    } else {
                        (offset..=old.len().saturating_sub(expected.len()))
                            .filter(|&p| {
                                old.get(p..p + expected.len()) == Some(expected.as_slice())
                                    && (!eof || p + expected.len() == old.len())
                            })
                            .take(2)
                            .collect()
                    };
                    if positions.len() != 1 {
                        return Err(format!(
                            "{name}: hunk {} context {} (expected one exact match)",
                            file_hunks + 1,
                            if positions.is_empty() {
                                "mismatch"
                            } else {
                                "ambiguous"
                            }
                        ));
                    }
                    let pos = positions[0];
                    result.extend(old[offset..pos].iter().map(|s| s.to_string()));
                    result.extend(replacement);
                    offset = pos + expected.len();
                    file_hunks += 1;
                    hunks += 1;
                }
                if file_hunks == 0 && move_to.is_none() {
                    return Err(format!("update has no hunks: {name}"));
                }
                result.extend(old[offset..].iter().map(|s| s.to_string()));
                let newline = if crlf { "\r\n" } else { "\n" };
                let mut after = result.join(newline);
                if final_newline && !result.is_empty() {
                    after.push_str(newline);
                }
                if after.len() > FILE_LIMIT {
                    return Err(format!("result exceeds file limit: {name}"));
                }
                if let Some(dest) = move_to {
                    summary["renamed"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"from":name,"to":dest}));
                    changes.push(Change {
                        name: dest,
                        before: None,
                        after: Some(after.into_bytes()),
                        permissions: Some(permissions.clone()),
                    });
                    changes.push(Change {
                        name: name.into(),
                        before: Some(before),
                        after: None,
                        permissions: Some(permissions),
                    });
                } else {
                    changes.push(Change {
                        name: name.into(),
                        before: Some(before),
                        after: Some(after.into_bytes()),
                        permissions: Some(permissions),
                    });
                }
            }
        }
        total += changes
            .last()
            .and_then(|c| c.before.as_ref())
            .map_or(0, Vec::len);
        if total > 64 * 1024 * 1024 {
            return Err("patch originals exceed 64 MiB".into());
        }
        summary[kind].as_array_mut().unwrap().push(json!(name));
    }
    if changes.is_empty() {
        return Err("empty patch".into());
    }
    io::commit(root, &changes)?;
    summary["hunks"] = json!(hunks);
    eprintln!(
        "[tools] patch applied: {} file operations, {hunks} hunks",
        changes.len()
    );
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_create_no_newline_and_end_anchor() {
        let t = io::Temp::new();
        run(
            &t.0,
            "*** Add File: empty\n*** Add File: text\n+x\n\\ No newline at end of file\n",
        )
        .unwrap();
        assert_eq!(fs::read(t.0.join("empty")).unwrap(), b"");
        assert_eq!(fs::read(t.0.join("text")).unwrap(), b"x");
        fs::write(t.0.join("text"), "x\nx\n").unwrap();
        run(&t.0, "*** Update File: text\n@@\n-x\n+y\n*** End of File\n").unwrap();
        assert_eq!(fs::read(t.0.join("text")).unwrap(), b"x\ny\n");
    }
    #[test]
    fn rejects_binary_mixed_endings_duplicate_destinations_and_limits() {
        let t = io::Temp::new();
        fs::write(t.0.join("binary"), [0, 255]).unwrap();
        assert!(run(&t.0, "*** Delete File: binary\n").is_err());
        fs::write(t.0.join("mixed"), "x\r\ny\n").unwrap();
        assert!(run(&t.0, "*** Update File: mixed\n@@\n-x\n+z\n").is_err());
        assert!(run(&t.0, "*** Add File: a\n+x\n*** Add File: ./a\n+y\n").is_err());
        assert!(!t.0.join("a").exists());
        assert!(apply(&t.0, &json!({"patch":"x".repeat(PATCH_LIMIT+1)})).is_err());
        assert!(run(&t.0, "*** Add File: nul\n+\0\n").is_err());
    }
    fn run(root: &Path, patch: &str) -> Result<Value> {
        apply(
            root,
            &json!({"patch":format!("*** Begin Patch\n{patch}*** End Patch\n")}),
        )
    }
    #[test]
    fn multifile_multihunk_rename_and_crlf() {
        let t = io::Temp::new();
        fs::write(t.0.join("a"), "one\r\nmiddle\r\nثلاثة\r\n").unwrap();
        fs::write(t.0.join("delete"), "old").unwrap();
        let s = run(&t.0,"*** Update File: a\n*** Move to: sub\\b\n@@\n-one\n+first\n@@\n-ثلاثة\n+three\n*** Add File: new\n+new text\n*** Delete File: delete\n").unwrap();
        assert_eq!(s["hunks"], 2);
        assert_eq!(
            fs::read_to_string(t.0.join("sub/b")).unwrap(),
            "first\r\nmiddle\r\nthree\r\n"
        );
        assert!(!t.0.join("a").exists());
        assert!(!t.0.join("delete").exists());
    }
    #[test]
    fn mismatch_is_atomic_and_no_final_newline_preserved() {
        let t = io::Temp::new();
        fs::write(t.0.join("a"), "hello").unwrap();
        assert!(run(
            &t.0,
            "*** Add File: new\n+x\n*** Update File: a\n@@\n-wrong\n+right\n"
        )
        .is_err());
        assert!(!t.0.join("new").exists());
        run(&t.0, "*** Update File: a\n@@\n-hello\n+world\n").unwrap();
        assert_eq!(fs::read(t.0.join("a")).unwrap(), b"world");
    }
    #[test]
    fn unsafe_paths_and_ambiguous_hunks() {
        let t = io::Temp::new();
        for name in [
            "../escape",
            "..\\escape",
            "C:\\outside",
            "/tmp/outside",
            "\\\\host\\share",
            ".git/config",
            ".GIT/config",
            "file:stream",
            "CON",
            "foo.",
        ] {
            assert!(
                run(&t.0, &format!("*** Add File: {name}\n+x\n")).is_err(),
                "{name}"
            );
        }
        fs::write(t.0.join("a"), "x\nx\n").unwrap();
        assert!(run(&t.0, "*** Update File: a\n@@\n-x\n+y\n").is_err());
    }
    #[test]
    fn symlink_rejected() {
        let t = io::Temp::new();
        let outside = io::Temp::new();
        fs::write(outside.0.join("secret"), "unchanged").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside.0, t.0.join("link")).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside.0, t.0.join("link")).is_err() {
            return;
        }
        assert!(run(&t.0, "*** Update File: link/secret\n@@\n-unchanged\n+bad\n").is_err());
        assert_eq!(
            fs::read_to_string(outside.0.join("secret")).unwrap(),
            "unchanged"
        );
    }
}
