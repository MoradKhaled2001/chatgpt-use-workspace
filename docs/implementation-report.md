# Workspace upgrade implementation report

Completed in `C:\workspace\chatgpt-use` on 2026-09-27.

## Source and scope

The requested directory did not exist. The available source at
`D:\chatgpt-use-main` was a source snapshot with no `.git` metadata. It was copied
to the requested destination, and Git was initialized there. The imported source
was staged as a review baseline **without creating a commit**. Implementation
changes remain unstaged; new files use intent-to-add so `git diff` includes them.
Consequently `A` / `AM` entries below are expected for this new repository and do
not represent an existing upstream history. There is no upstream commit to cite.

No BandLab files were read or modified. No live ChatGPT commands, browser probes,
refresh, ask/run/work/serve tests, or connector setup were executed. The build box
`a private build host` timed out, so compilation was performed locally on Windows.
Rust 1.98.1 and GNU build utilities were installed only under the ignored
`.build-tools` directory; system PATH and other projects were not changed.

## Architecture and new tools

The existing `tools::builtin_specs`, dispatcher, permission gates, MCP profile
filtering and agent loops are reused. Existing 13 tools remain; full MCP now lists
25 tools. Twelve additions:

- Read-only and full: `workspace_context`, `project_instructions`.
- Full only: `apply_patch`, `start_process`, `read_process`, `write_process`,
  `kill_process`, `list_processes`, `create_checkpoint`, `list_checkpoints`,
  `rollback_checkpoint`, `delete_checkpoint`.

Implementation modules:

| File | Responsibility |
|---|---|
| `src/tools/workspace.rs` | Bounded discovery, manifests, Git capture, instruction precedence |
| `src/tools/workspace_io.rs` | Shared sandbox strengthening, bounded reads, validation/commit/recovery |
| `src/tools/patch.rs` | Strict UTF-8 Codex patch dialect, multiple files/hunks, create/delete/move |
| `src/tools/process.rs` | Synchronized process registry, stream readers, bounded buffers/stdin, tree cleanup |
| `src/tools/checkpoint.rs` | Persistent raw-byte snapshots, index/staged-object backup and conservative rollback |
| `src/tools/workspace_tools.rs` | Shared tool definitions, routing and coding workflow prompt |
| `src/tools.rs` | Existing catalog/dispatcher integration, read-only classification |
| `src/cmd/mcp.rs` | Initialization workflow, profile tests, request bound, signal cleanup, secret-safe logging |
| `src/protocol.rs`, `src/cmd/work.rs`, `src/cmd/run.rs` | Workflow guidance and Mode 2 process cleanup |
| `tests/mcp-smoke.ps1` | Release-binary loopback HTTP tests in an isolated fixture |
| `README.md`, `docs/workspace-tools.md` | Launch, tools, examples, safety and limits |

Other source diffs are rustfmt normalization required to make `cargo fmt --check`
pass, plus fixes to existing Clippy warnings (doc formatting, a `&Path` parameter,
equivalent clamp expressions and a char-pattern simplification). Authentication,
Skills configuration, existing CLI commands and DONE/CONTINUE behavior remain.

New direct dependencies: `ctrlc` for portable shutdown signals, Windows-only
`windows-sys` for Job Objects, Unix-only `libc` for POSIX process-group signals.
The latter two were already present transitively. `ctrlc` adds its platform
dependencies to the lockfile. Existing hashing, JSON and randomness crates are
reused; no patch, agent-framework or Git library was added.

## Safety and platform decisions

Patches resolve/validate every target and exact hunk before mutation, check the
original bytes again before commit, then use sibling temporary files and rename.
I/O failures trigger best-effort restoration with explicit recovery errors.
Traversal, external absolute paths, Windows ADS/device paths, symlink/junction
escapes, duplicate aliases and `.git` internals (including canonical aliases) are
rejected. Existing `edit_file` remains available. CRLF and UTF-8 are covered.

Processes reuse bash command gating and inherited-secret filtering. Their initial
cwd stays within the workspace; explicit environment overrides are bounded and
secret names are rejected outside dangerous mode. These are the existing command
guards, not a new OS-level sandbox. Shell code has the user's OS privileges.
Windows uses hidden UTF-8 PowerShell processes and a startup handshake before Job
Object assignment releases the command. Unix uses a dedicated process group.
Output has a 1 MiB ring per process, 64 KiB reads and Unicode-safe cursors; registry
and stdin queues are bounded. Cleanup owns only managed process trees.

Checkpoints live outside the workspace under the existing user state directory.
They save raw tracked/nonignored file bytes, the exact Git index, HEAD/branch and
a bounded pack of staged blobs so Git garbage collection cannot invalidate the
snapshot. SHA-256 verifies stored data. Rollback preflights all targets, holds an
index lock, refuses changed HEAD/branch and restores pre-checkpoint user work.
It creates no project commits, stashes or refs. Retention is 20 snapshots, with
explicit deletion required at the limit.

## Tests and validation

26 new Rust tests cover manifests/malformed input, discovery bounds, Git paths,
nested instructions, context matching, multi-file/multi-hunk operations, rename,
LF/CRLF/UTF-8, absent trailing newlines, atomic failures, concurrent-content
preflight, path aliases, symlinks, process I/O/cursors/stdin/exits/gates, output
truncation, workspace isolation, Windows descendant cleanup, checkpoint staged/
unstaged/untracked/deleted state, unborn repositories, changed HEAD, index locks,
corrupt/traversal metadata, storage isolation, object pruning and size limits.
The MCP profile test checks all new full-only tools are both hidden and denied.

Final commands (from `C:\workspace\chatgpt-use`):

```powershell
. .\.build-tools\env.ps1
cargo fmt --check
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
cargo build --offline --release
cargo clippy --offline --target x86_64-unknown-linux-gnu --all-targets -- -D warnings
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tests/mcp-smoke.ps1
git -c core.safecrlf=false diff --check
```

| Check | Result |
|---|---|
| Formatting | Passed |
| Windows tests | **153 passed, 0 failed, 1 ignored** |
| Ignored test | Existing subprocess lock helper; invoked by its parent tests |
| Windows Clippy | Passed with `-D warnings`, zero warnings |
| Linux cross-target Clippy | Passed with `-D warnings`; compile checking only |
| Windows release | Passed, `x86_64-pc-windows-gnu` |
| Final executable smoke test | Passed, all 12 new tools (25 total) |
| Diff whitespace check | Passed |

The smoke test used the final executable on loopback HTTP with isolated home/state
and a disposable Git workspace. It verified context/instructions, multi-file
patch, checkpoint rollback retaining staged/unstaged user work, process input and
both output streams, incremental cursors, exit code, kill/list, full/read-only
registration and enforcement, Windows junction rejection and process cleanup on
server termination. It never contacted ChatGPT.

Final smoke artifacts:
`target\mcp-smoke\35bcae1c3636470a9ddf31276a7e1a72\results.txt`
(server logs are in the same directory).

Release executable:
`C:\workspace\chatgpt-use\target\release\chatgpt-use.exe`

Size: **6,939,648 bytes**. SHA-256:
`b871c0a08dcc85d6437ec3acb529f8ba8f843623cdad759d83e3177ce15fb23c`.
Import inspection shows only Windows system DLL dependencies.

## Remaining limitations

- Multi-file commit/rollback is not crash-atomic and cannot exclude concurrent
  human writers. Stop watchers before rollback; human edits after a checkpoint
  are also rolled back within its scope.
- Checkpoints conservatively refuse linked worktrees, submodules, symlinks,
  nested repositories, unresolved conflicts and split/sparse indexes. Ignored
  artifacts and empty-directory topology are not fully restored. File timestamps,
  ACLs and hard-link relationships are not preserved.
- Processes use pipes, not a PTY. Windows graceful termination uses EOF and a
  short wait before forced Job termination. Detached Unix children/SIGKILL can
  bypass Unix cleanup. Process IDs do not persist across server restart.
- Unix code compiles cleanly but Unix runtime tests were not run on this Windows
  machine. Conditional symlink tests may skip when Windows disallows symlink
  creation; the real Windows junction smoke check passed independently.
- Live ChatGPT/work-loop behavior remains unverified by design. Prompt guidance
  encourages real evidence; it cannot prove a model's prose is truthful. All
  browser-facing verification remains subject to the repository's no-live-test
  rule.

See `docs/workspace-tools.md` for exact per-tool examples, resource limits and
rollback scope.

## BandLab launch

```powershell
C:\workspace\chatgpt-use\target\release\chatgpt-use.exe mcp `
  --port 8788 `
  --profile full `
  --permission-mode trusted `
  --auth-mode oauth `
  --cwd "F:\BandLab\BandLab"
```

After restarting MCP, run
`C:\workspace\chatgpt-use\target\release\chatgpt-use.exe refresh` if ChatGPT still
shows the cached old tool list. Refresh reaches the live browser and was not run
as part of this work. Existing OAuth/token configuration is retained.

## Final Git review

The following status and implementation diff summary were captured locally.
No commit was created in this repository. The staged import baseline explains
the `A` and `AM` prefixes; `git diff` shows this implementation against that import.

```text
A  .github/workflows/release-binaries.yml
A  .gitignore
A  AGENTS.md
A  CLAUDE.md
AM Cargo.lock
AM Cargo.toml
A  LICENSE
AM README.md
A  SKILL.md
A  WORKPROBE.txt
A  assets/hero.png
A  assets/mode1-sidekick.png
A  assets/mode2-brain.png
A  assets/mode3-dropin.png
A  assets/planner-executor.png
A  assets/two-lanes.png
A  docs/architecture.html
A  docs/failure-semantics-corpus.md
 A docs/implementation-report.md
A  docs/mcp-setup.html
 A docs/workspace-tools.md
A  examples/work-nightly.plist
A  install.ps1
A  install.sh
AM src/channel.rs
AM src/channel/lock_tests.rs
A  src/cli.rs
AM src/cmd/ask.rs
AM src/cmd/cancel.rs
AM src/cmd/handoff.rs
AM src/cmd/init.rs
AM src/cmd/mcp.rs
A  src/cmd/mod.rs
AM src/cmd/refresh.rs
AM src/cmd/resume.rs
AM src/cmd/run.rs
AM src/cmd/serve.rs
AM src/cmd/status.rs
AM src/cmd/work.rs
AM src/delegation.rs
A  src/ledger.rs
AM src/main.rs
AM src/oauth.rs
AM src/platform.rs
AM src/protocol.rs
AM src/receipt.rs
AM src/structured.rs
AM src/tools.rs
 A src/tools/checkpoint.rs
 A src/tools/patch.rs
 A src/tools/process.rs
 A src/tools/workspace.rs
 A src/tools/workspace_io.rs
 A src/tools/workspace_tools.rs
 A tests/mcp-smoke.ps1
```

Implementation diff (excluding this report):

```text
 Cargo.lock                   |  68 ++++
 Cargo.toml                   |   5 +
 README.md                    |  36 ++
 docs/workspace-tools.md      | 239 +++++++++++++
 src/channel.rs               | 432 +++++++++++++++++-------
 src/channel/lock_tests.rs    |   5 +-
 src/cmd/ask.rs               |  53 +--
 src/cmd/cancel.rs            |  17 +-
 src/cmd/handoff.rs           |  52 ++-
 src/cmd/init.rs              |   7 +-
 src/cmd/mcp.rs               | 203 ++++++++---
 src/cmd/refresh.rs           |  33 +-
 src/cmd/resume.rs            |  36 +-
 src/cmd/run.rs               |   6 +-
 src/cmd/serve.rs             |  80 ++---
 src/cmd/status.rs            |   6 +-
 src/cmd/work.rs              |  34 +-
 src/delegation.rs            |  52 ++-
 src/main.rs                  |   2 +-
 src/oauth.rs                 |  43 ++-
 src/platform.rs              |  23 +-
 src/protocol.rs              |  21 +-
 src/receipt.rs               |  41 ++-
 src/structured.rs            |  39 ++-
 src/tools.rs                 | 366 +++++++++++++++-----
 src/tools/checkpoint.rs      | 751 +++++++++++++++++++++++++++++++++++++++++
 src/tools/patch.rs           | 365 ++++++++++++++++++++
 src/tools/process.rs         | 781 +++++++++++++++++++++++++++++++++++++++++++
 src/tools/workspace.rs       | 502 +++++++++++++++++++++++++++
 src/tools/workspace_io.rs    | 298 +++++++++++++++++
 src/tools/workspace_tools.rs |  57 ++++
 tests/mcp-smoke.ps1          | 161 +++++++++
 32 files changed, 4410 insertions(+), 404 deletions(-)
```
