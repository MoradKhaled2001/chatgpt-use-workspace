# Coding workspace tools

These tools extend the existing catalog and dispatcher used by MCP and Mode 2
`run`. There is one process manager per executable lifetime, scoped by canonical
workspace root. MCP serves calls serially; no second MCP framework or agent loop
is involved. Existing file, Git, shell, Skills, OAuth and token APIs remain.

## Profiles and permissions

`workspace_context` and `project_instructions` are read-only and available in both
profiles. All ten patch/process/checkpoint tools below require `--profile full`.
Read-only servers both omit those tools from `tools/list` and reject direct calls.
Mode 2 applies its existing human-approval setting to new mutations. Process and
checkpoint introspection does not prompt in Mode 2.

Process commands and stdin use the same `safe`/`trusted`/`dangerous` command checks
as `bash`. Environment overrides that look secret are rejected outside dangerous
mode; inherited secret-looking variables are removed using the existing filter.
These existing checks are heuristic command guards, **not OS sandboxing**.
Shell programs can access anything the OS account can access, including changing
directories or invoking interpreters. Use full profile only for trusted clients.
File tools, patch targets, process initial cwd and rollback targets still enforce
workspace path checks even in dangerous mode.

New filesystem tools reject absolute/UNC/drive-relative paths, `..`, alternate data
streams, reserved Windows device names, ambiguous trailing dots/spaces, `.git`
components and symlink/reparse components (including links within the workspace).
Both `/` and `\` are accepted as separators. A canonical UNC workspace root can be
used; tool arguments remain relative. These checks do not provide isolation from
a hostile local process racing filesystem operations. Stop other writers before
patches or rollback.

Server logs record tool names, process IDs/exits and patch/checkpoint summaries.
They do not record request arguments, environment values or OAuth passwords.
Tool results and process command summaries can contain user-provided sensitive
text, so clients should handle their own transcripts accordingly.

## Workspace discovery and instructions

| Tool | Key arguments and example | Result / safety |
|---|---|---|
| `workspace_context` | `{}` | Structured root, OS/architecture, Git branch/HEAD/status, staged/modified/untracked paths, top-level overview, source directories, manifests, project/toolchain hints, package scripts, Cargo excerpt, instruction excerpts and warnings. Both profiles. |
| `project_instructions` | `{"path":"src/editor/view.ts"}`; path defaults to `.` | Root-to-target `AGENTS.md` files in precedence order. Missing target files are supported by checking their parent. Both profiles. |

Discovery scans at most 1,000 entries to depth three and skips common generated
directories. It does not run manifest scripts or package managers. Root npm/pnpm/
yarn scripts expose `dev`, `start`, `build`, `test`, `lint`, `typecheck`; Cargo
defaults expose build/test/clippy/fmt. Detected commands are suggestions, not test
results. Cargo package/workspace declarations are returned as a bounded raw
excerpt, so malformed TOML cannot crash discovery. Malformed JSON is a warning.
Nested manifests are listed; only root package scripts are parsed.

Git failures degrade to unknown/empty fields. A normal `.git` directory must be
inside the workspace root to report Git context; parent repositories and linked
worktree metadata outside the workspace are not read by discovery. Use the
existing Git tools if you deliberately need their established behavior.

Put project-specific directions in root `AGENTS.md`, with narrower rules in nested
directories. Include startup and test commands, architecture constraints, files
not to edit, formatting conventions, UI testing expectations and review steps.
Read full instruction files if an excerpt is truncated. `list_skills`, `read_skill`
and `--skills-dir` continue to work independently. This upgrade does not create
instructions in any downstream project (including BandLab).

## Multi-file patching

`apply_patch {"patch":"..."}` is full-profile only. Existing `edit_file` remains
available for exact single-string edits. This is a strict Codex-style dialect:

```diff
*** Begin Patch
*** Update File: src/config.ts
@@
-export const retries = 1;
+export const retries = 3;
*** Add File: tests/config.test.ts
+// New UTF-8 file, LF line endings by default.
*** Update File: docs/old-name.md
*** Move to: docs/new-name.md
@@
-Old title
+New title
*** Delete File: obsolete.txt
*** End Patch
```

Use `@@` before each hunk. A suffix on `@@` is an informational label, not a line
number or fuzzy-match hint. Each hunk's context/removals must match exactly once
in the original file after the previous hunk. Prefix context lines with a space,
removals with `-`, additions with `+`; even blank lines need a prefix. Use context
for insertions except into an empty file. `*** End of File` anchors the preceding
hunk to EOF and can disambiguate repeated text. An update may move without hunks.
The destination must not exist; swaps and case-only renames are intentionally
rejected. Duplicate and aliased targets are rejected.

New files end with LF unless a final `\ No newline at end of file` marker is
supplied. Updates retain uniform CRLF/LF and the original final-newline state;
the marker can explicitly remove the final newline. Mixed LF/CRLF files are
rejected; use `edit_file` for an exact edit instead. NUL/non-UTF-8 input and binary
targets are rejected. Existing permissions are preserved when supported.

All paths, original contents and hunks are prepared and checked before mutation.
Immediately before commit, original bytes are checked again. Each write uses a
sibling temporary file, flush and rename; the in-memory originals support
best-effort restoration if a later I/O operation fails. The error reports any
recovery failures. Validation failure changes no targets. This is **not** a
crash-atomic multi-file transaction, and another editor can observe the commit
partway through. Checkpoint before risky changes. Success returns path lists,
rename pairs and hunk counts, not file bodies.

## Background processes

All process tools require full profile. IDs identify managed processes only and
cannot be used to inspect or terminate arbitrary OS processes.

| Tool | Example arguments | Behavior |
|---|---|---|
| `start_process` | `{"command":"npm.cmd run dev","cwd":"web","env":{"PORT":"3000"},"label":"web dev"}` | Returns `process_id`, command summary, label, Unix start timestamp and running status immediately. |
| `read_process` | `{"process_id":"<id>","cursor":0,"max_bytes":65536}` | Returns stdout/stderr, `next_cursor`, `running`, `exit_code`, `truncated`, `output_complete`. Reuse `next_cursor`; omitted cursor intentionally starts from oldest retained output. |
| `write_process` | `{"process_id":"<id>","data":"yes","newline":true,"close":false}` | Queues UTF-8 stdin. `close:true` closes after queued bytes. Exited/closed streams and full queues return errors. |
| `kill_process` | `{"process_id":"<id>"}` | Closes stdin, offers 500 ms grace, then terminates the owned process tree. Idempotent for retained exited processes. |
| `list_processes` | `{}` | This workspace's managed commands, labels, IDs, timestamps and exit status. |

Each command starts in its own PowerShell (`-NoProfile -NonInteractive`) on Windows
or `sh` process group on Unix. It does not inherit the persistent `bash` tool's
saved cwd/export state: use `cwd` and `env` explicitly. `.cmd` executables such as
`npm.cmd`, `pnpm.cmd` and `yarn.cmd` work through PowerShell; explicit `.cmd` avoids
PowerShell execution-policy conflicts with package-manager `.ps1` shims. Normal
PowerShell quoting applies to commands and paths. Standard streams use pipes, not
a PTY; full-screen terminal apps and interactive password prompts may not work.

Windows forces UTF-8 console encoding and preserves native command exit codes;
PowerShell exceptions return nonzero. Two reader threads drain stdout/stderr into
one bounded sequence buffer. Valid UTF-8 is preserved across chunks and reads;
invalid byte sequences use replacement characters. Cursors count the normalized
UTF-8 bytes, not raw child bytes. Each read returns separate streams, without
claiming a total stdout/stderr chronological order. Use returned cursors rather
than inventing offsets. A stale cursor reports truncation. Wait for both process
exit and `output_complete` to finish draining output.

Windows assigns the waiting shell to a kill-on-close Job Object before allowing
the command to run, so npm/node descendants are owned too. Assignment failure
aborts startup. Ctrl-C cannot safely be delivered to arbitrary hidden Windows
console trees; graceful shutdown is stdin EOF followed by a short wait, then Job
termination. Unix uses a new process group, TERM then KILL. Deliberately detached
Unix processes may escape the group, and SIGKILL of the server bypasses Unix
cleanup; Windows Job handles are closed by the OS even after server termination.

MCP Ctrl-C/SIGTERM uses the existing server loop with a shutdown flag and cleanup
guard. Mode 2 cleans up on normal/error return. A command's descendants are also
terminated when its shell exits: use a foreground dev/watch command. Finished
metadata remains until evicted oldest-first to make room within the 32-entry
limit; running processes are never silently evicted. IDs do not survive restart.

## Checkpoints

All checkpoint tools require full profile and a normal Git repository whose root
is `--cwd`. Checkpoint IDs survive restart, and storage is separated by canonical
workspace root under `~/.chatgpt-use/checkpoints/<workspace-hash>/<id>` (Windows:
`%USERPROFILE%\.chatgpt-use\checkpoints`). Storage inside the workspace is refused.

| Tool | Example arguments | Behavior |
|---|---|---|
| `create_checkpoint` | `{"label":"before editor refactor"}` | Returns ID, Unix timestamp, HEAD/branch, captured file count/bytes and dirty-state summary. |
| `list_checkpoints` | `{}` | Checkpoints for this exact workspace only. |
| `rollback_checkpoint` | `{"checkpoint_id":"<id>"}` | Restores bytes, prior deletions and raw staged index; removes post-checkpoint files in scope. Returns restored/removed paths and warnings. |
| `delete_checkpoint` | `{"checkpoint_id":"<id>"}` | Removes checkpoint data, never project files. |

Git enumerates tracked plus nonignored untracked files. Raw bytes are stored under
SHA-256 blob names, deduplicated within each snapshot; the exact Git index is also
saved. A bounded Git pack of staged blobs is stored too, so later Git garbage
collection cannot invalidate the saved index. Rollback verifies its SHA-256 and
imports those immutable objects before changing files; it creates no refs.
This avoids Git clean/smudge filters and preserves differences between
staged content and working-tree content. No stash, commit, reset or custom refs
are created. Pre-existing staged/unstaged changes and untracked files are restored
to their checkpoint state. HEAD and branch must still match; rollback never moves
them. Git index locking prevents ordinary concurrent staging while preparing a
checkpoint/rollback. Changed files during capture cause failure.

Rollback preloads/checks all blobs and paths and uses the patch transaction helper
before replacing the index. If index replacement fails it attempts to restore the
pre-rollback working tree and reports the result. Best-effort permission recovery
is reported separately. Stop dev servers/watchers and other writers first.

Scope limitations are intentional:

- This is workspace rollback, **not agent-only undo**. Manual edits after the
  checkpoint are also discarded within scope.
- Nonignored files created later are removed. Ignored artifacts, including files
  newly ignored by later ignore rules, are left alone unless explicitly captured.
  Empty directories are not snapshotted or removed on successful rollback.
- Symlinks/reparse points, submodules, nested repositories, unresolved index
  conflicts, split/sparse indexes and linked worktrees are refused rather than
  partially restored.
- No Git history/ref/config/hook restoration; no timestamps, ACLs, extended
  attributes or hard-link topology preservation. Content and basic permissions
  are captured. Read-only/locked Windows files may cause a safe failure.
- Storage is not encrypted. Checkpoints may contain secrets already in project
  files; keep the user state directory private.
- No crash-consistent transaction across files and index. For disaster recovery,
  keep normal backups. Retention is explicit: at 20 checkpoints creation fails
  with instructions to delete an old checkpoint, instead of removing recovery data
  silently. Server shutdown does not delete checkpoints.

## Resource limits

| Resource | Limit |
|---|---|
| HTTP request body | 8 MiB (JSON escaping counts toward this) |
| Patch text / targets / original bytes | 4 MiB / 256 source targets / 64 MiB |
| Patch/checkpoint file | 16 MiB |
| Workspace discovery | 1,000 entries, depth 3, 100 top-level entries, 100 manifests, 64 source dirs |
| Discovery instruction excerpts | 24 files × 2 KiB |
| Applicable instruction chain | 32 ancestors × 4 KiB; truncation reported |
| Git status / Git operation time | 32 KiB / 15 seconds per operation |
| package.json parse / script excerpts | 256 KiB / 1,024 characters per suggested script |
| Managed processes | 32 retained entries, oldest exited entries evicted on demand |
| Process output / read | 1 MiB per process / 64 KiB per read (minimum requested read 4 bytes) |
| Command / stdin write / queued stdin | 64 KiB / 64 KiB / 16 writes |
| Environment overrides | 128 variables totaling 64 KiB |
| Checkpoint | 10,000 files, 256 MiB working file bytes plus at most 256 MiB staged blobs/pack, 20 snapshots per workspace |
| Rollback preparation | 512 MiB of before/after bytes |

## Agent flow and verification

MCP initialization instructions, tool descriptions, the Mode 2 system prompt and
`work` prompt all recommend discovery → instructions → inspect → checkpoint for
substantial changes → patch → diff → actual validation → iterate → final diff and
status. Tiny edits need no checkpoint. Final reports must give exact commands and
observed results; running processes or plausible prose are not validation.
`STATUS: DONE` / `STATUS: CONTINUE`, retries and turn limits remain unchanged.
The browser-side `work` controller still relies on the model's report; prompts
cannot cryptographically prove its claims. Consult server logs and actual tool
results. Live ChatGPT integration is deliberately not part of automated tests.

After installing/restarting this MCP server, use `chatgpt-use refresh` if ChatGPT's
connector still advertises the old catalog. That command reaches the live browser;
run it deliberately, not as an automated verification step.
