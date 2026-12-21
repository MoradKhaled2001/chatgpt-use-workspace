# Multi-agent implementation report

Date: 2026-09-28. Existing staged and unstaged work was preserved. No project
commit was created. Fixture commits exist only inside disposable test repositories.
No ChatGPT/browser/model/device live verification was performed.

## Delivery

| Requested area | Implementation |
| --- | --- |
| Architecture | Modular Rust subsystem under `src/agents/`, integrated with the existing executor and generated catalog. |
| Manager | CLI `run --agents N` and full-profile MCP manager; decomposition remains AI-driven. One final user-facing answer, explicit review/integration/final validation. |
| Worker runtime | Owned subprocesses with bounded JSON-line IPC, unique agent/task identity, separate cwd/worktree, bounded lifetime and parent-side tool execution. |
| Real AI sessions | Internal `agent-worker` invokes the existing authenticated `Channel` with a distinct session and pinned conversation. No fake production workers or alternate credentials. Live browser behavior is unverified. |
| Counts | Default 1; legal 1–5 total including manager; worker capacity N−1. CLI cannot raise its selected capacity through unadvertised tool calls. |
| Scheduler | Lazy assignment, dependency readiness after integration, requested capacity and four-worker global lease limit. Local tools can overlap; account/browser model turns remain serialized. |
| Messaging | Controller-owned sender, task association, read/unread inboxes, manager broadcasts, questions/answers, bounded worker waits. |
| Worktrees | Dedicated branches/trees outside project. Copy current raw workspace bytes, including human staged/unstaged edits, into an immutable baseline without changing manager index or executing checkout filters. |
| Resource locking | Cross-process OS-held advisory leases; group acquisition for declared task resources, ownership checks and release on worker cleanup. |
| Ports | Real ephemeral loopback socket reservation, explicit handoff and retained logical lease. Bind races with unrelated programs remain possible after handoff. |
| Android/device | Conservative automatic `android-device:shared` lease across device tools; isolated browser tools use `browser:automation`. No real-device test. |
| Review/merge | Manager inspection and acceptance fingerprint; optimistic all-files preflight, safe raw-byte integration, conflict paths with no partial write, explicit conflict resolution. No automatic commits. |
| Persistence | Versioned bounded metadata, flush/replace, workspace ownership lock, retained worktrees and history. Recovered interrupted tasks become failed/disconnected. |
| Cancellation | Stop only owned transports/processes, preserve files/branches, delay cleanup while the controller unwinds. Remote provider generation may still finish. |
| Tests | 19 orchestration tests, one cooperative-channel lock test and one CLI capacity regression test, plus the existing repository suite. |
| Smoke | Two-worker temporary Git fixture: independent directories and concurrent real coding-tool calls, review, integration, final assertions and unchanged staged index. Scripted transport fixture exercises real worker tool routing. |
| Formatting | `cargo fmt --check`: exit 0. |
| Rust tests | `cargo test --offline`: exit 0; 181 passed, 0 failed, 1 ignored subprocess helper. |
| Clippy | `cargo clippy --offline --all-targets -- -D warnings`: exit 0. |
| Release | Built to a separate target directory because the existing default Release executable is running and Windows denied replacement. Final verification recorded below. |
| MCP tools | 36 new Rust-owned tools, generated with the existing catalog; 164 full-profile tools total, 32 read-only tools. Orchestration is full-profile only. |
| Important files | Listed below. |
| Limitations | Listed below and in the usage guide. |
| Commands/binary | Exact examples and executable path below. |

## Important files and concise change summary

- New `src/agents/{mod,manager,worker,scheduler,state,tasks,messages,resources,worktrees,merge,tests}.rs`:
  orchestration, real model transport, recovery, leases, integration and offline tests.
- `src/cli.rs`, `src/main.rs`, `src/cmd/run.rs`, `src/cmd/mcp.rs`:
  opt-in count, internal transport command, worker configuration and tool routing.
- `src/channel.rs`, `src/channel/lock_tests.rs`:
  opt-in yielding between completed pinned model turns; normal channel locking is retained.
- `src/tools.rs`, `src/tools/{process,extended,workspace}.rs`:
  authenticated worker execution, reused managed processes, workspace-scoped cleanup,
  and existing bounded Git helper reuse.
- `scripts/build-tool-catalog.cjs`, generated `src/tools/extended/catalog.json`
  and `docs/extended-tool-reference.md`: 36 orchestration schemas/descriptions.
- `tests/mcp-smoke.ps1`: additional loopback metadata/tool-discovery coverage,
  deliberately without assigning/starting model workers.
- `README.md`, `AGENTS.md`, `docs/multi-agent-workspace.md`: usage, semantics,
  integration/recovery workflow, permissions, resource behavior and limits.

The Git snapshot at the end includes substantial pre-existing staged/unstaged
customization. Its whole-worktree diff statistics must not be attributed entirely
to this task. Nothing was staged, unstaged, reset or committed in the real repository.

## New MCP tools

```text
multi_agent_start             multi_agent_status          multi_agent_cancel
multi_agent_finish            register_agent              list_agents
agent_status                 read_agent_log              list_agent_worktrees
send_agent_message           broadcast_agent_message     read_agent_messages
agent_inbox                  wait_agent_message           update_agent_status
create_task                  assign_task                 accept_task
complete_task                submit_task_result          fail_task
cancel_task                  task_status                 list_tasks
restart_worker               reassign_task               review_worker_result
merge_worker_result          reject_worker_result        read_worker_file
cleanup_agent_worktree       acquire_agent_resource      release_agent_resource
allocate_agent_port          handoff_agent_port          approve_worker_action
```

## Exact usage and executable

New executable:

```text
C:\workspace\chatgpt-use\target\multi-agent\release\chatgpt-use.exe
```

Run from this repository, substituting your project path and actual task:

```powershell
.\target\multi-agent\release\chatgpt-use.exe run "Fix the login button" --cwd D:\Project --agents 1
.\target\multi-agent\release\chatgpt-use.exe run "Build authentication and tests" --cwd D:\Project --agents 3
.\target\multi-agent\release\chatgpt-use.exe run "Build the camera feature" --cwd D:\Project --agents 5
```

These usage examples were not executed. They would access the real authorized AI
service. `--agents 3` is one manager plus two workers; `--agents 5` is one manager
plus four workers. Omitting the option is identical to `--agents 1`.

The original `target\release\chatgpt-use.exe` was in use by an existing process and
was left running. Use the new executable to access this feature; an old running
MCP server does not acquire new tools just because source files were changed.

## Known limitations and verification boundaries

- Live isolated AI conversations and provider behavior remain unverified, as
  explicitly required by repository instructions. Offline tests are not a claim
  that browser selectors, account availability or model behavior were checked.
- Model generations serialize on the existing account-wide lock. Local tool
  execution can overlap; more agents do not guarantee faster completion.
- Locks coordinate participating agents, not arbitrary programs. Shell/build/LSP
  execution remains a trusted developer capability, not an OS security boundary.
- Local cancellation cannot prove cancellation of already submitted remote model
  generation. Restart starts a new conversation with retained work and summary.
- Initial Git HEAD is required. Symlinks/reparse entries, submodules, unmerged
  indexes and oversized snapshots are rejected. Existing normal-repository
  checkpoints are unsupported inside linked worker worktrees.
- No automatic textual conflict resolver chooses between versions. The manager
  resolves/reviews intentionally. Integration is journaled optimistic I/O, not an
  atomic transaction against simultaneous external writers or power loss.
- Resuming an operation currently uses a full-profile MCP manager, not the existing
  receipt-based `resume` CLI. Worker retries are explicit and bounded to three attempts.
- Windows GNU was built/tested locally. The configured build box timed out on SSH;
  no Linux/macOS build or real Android/ADB/Playwright integration is claimed.

## Final validation observations

| Check | Observed result |
| --- | --- |
| `cargo fmt --check` | Exit 0. |
| `cargo test --offline` | Exit 0: 181 passed, 0 failed, 1 ignored subprocess helper. |
| `cargo clippy --offline --all-targets -- -D warnings` | Exit 0; no warnings. |
| `cargo build --offline --release` | Exit 1: Windows denied replacement of the running default executable. Its process was not stopped. |
| `cargo build --offline --release --target-dir target/multi-agent` | Exit 0; final optimized executable built successfully. |
| `node --test tests/extended-tools.test.cjs tests/file-transfer.test.cjs` with `CHATGPT_USE_TEST_BINARY` pointing to the new executable | Exit 0: all 23 passed, including the real loopback MCP 270 MiB transfer. |
| `powershell -NoProfile -ExecutionPolicy Bypass -File tests/mcp-smoke.ps1 -Binary C:\workspace\chatgpt-use\target\multi-agent\release\chatgpt-use.exe` | Exit 0: 164 tools, all 139 catalog entries, 32 read-only tools; orchestration metadata, profiles, permissions, patches/checkpoints, workflows, process lifetime and transfer checks passed. |
| `git diff --check` | Exit 0. |

MCP smoke artifacts:
`target/mcp-smoke/9a1cf72f863b438889cf648d5c5c511a/results.txt`
(and fixture server logs in that directory).

The initial transfer test against the old default executable failed because that
running binary lacked `list_exports`. Re-running against the newly built binary
passed. The executable-specific environment variable was scoped to the test
command, not installed as a system setting.

## Git snapshot

The following is the final `git status --short` and whole-worktree diff summary.
It includes the pre-existing customizations noted above; new untracked agent
modules do not appear in `git diff --stat` until they are staged.

```text
git status --short
A  .github/workflows/release-binaries.yml
A  .gitignore
AM AGENTS.md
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
AM src/cli.rs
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
?? docs/extended-implementation-report.md
?? docs/extended-tool-reference.md
?? docs/extended-workspace.md
?? docs/file-transfer.md
?? docs/multi-agent-implementation-report.md
?? docs/multi-agent-workspace.md
?? scripts/
?? src/agents/
?? src/tools/extended.rs
?? src/tools/extended/
?? src/tools/transfer.rs
?? tests/extended-tools.test.cjs
?? tests/file-transfer.test.cjs
```

```text
git diff --stat
 AGENTS.md                     |  44 +++
 Cargo.lock                    |  68 ++++
 Cargo.toml                    |   5 +
 README.md                     |  71 ++++
 docs/implementation-report.md | 277 +++++++++++++++
 docs/workspace-tools.md       | 239 +++++++++++++
 src/channel.rs                | 473 +++++++++++++++++++------
 src/channel/lock_tests.rs     |  33 +-
 src/cli.rs                    |  16 +
 src/cmd/ask.rs                |  53 +--
 src/cmd/cancel.rs             |  17 +-
 src/cmd/handoff.rs            |  52 ++-
 src/cmd/init.rs               |   7 +-
 src/cmd/mcp.rs                | 230 +++++++++---
 src/cmd/refresh.rs            |  33 +-
 src/cmd/resume.rs             |  36 +-
 src/cmd/run.rs                | 103 +++++-
 src/cmd/serve.rs              |  80 ++---
 src/cmd/status.rs             |   6 +-
 src/cmd/work.rs               |  34 +-
 src/delegation.rs             |  52 ++-
 src/main.rs                   |   4 +-
 src/oauth.rs                  |  43 ++-
 src/platform.rs               |  23 +-
 src/protocol.rs               |  21 +-
 src/receipt.rs                |  41 ++-
 src/structured.rs             |  39 +-
 src/tools.rs                  | 427 +++++++++++++++++-----
 src/tools/checkpoint.rs       | 751 +++++++++++++++++++++++++++++++++++++++
 src/tools/patch.rs            | 365 +++++++++++++++++++
 src/tools/process.rs          | 802 ++++++++++++++++++++++++++++++++++++++++++
 src/tools/workspace.rs        | 502 ++++++++++++++++++++++++++
 src/tools/workspace_io.rs     | 298 ++++++++++++++++
 src/tools/workspace_tools.rs  |  57 +++
 tests/mcp-smoke.ps1           | 237 +++++++++++++
 35 files changed, 5127 insertions(+), 412 deletions(-)
```
