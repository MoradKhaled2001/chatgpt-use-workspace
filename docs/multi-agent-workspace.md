# Multi-agent coding workspace

One conversation remains the manager. It can allocate independent AI workers,
assign tasks, answer their questions, review their results and integrate changes.
Only the manager gives the user the final answer.

## Agent count and entry points

`--agents` is a **maximum total including the manager**, not a worker count or a
requirement to manufacture parallel work. Workers are registered/started lazily.

| Setting | Manager | Maximum workers |
| --- | ---: | ---: |
| omitted or `--agents 1` | 1 | 0 |
| `--agents 2` | 1 | 1 |
| `--agents 3` | 1 | 2 |
| `--agents 4` | 1 | 3 |
| `--agents 5` | 1 | 4 |

Values outside 1–5 are rejected. Ordinary single-agent `run` omits orchestration
tools from its model prompt and initializes no operation, worktree or worker.

```powershell
# Normal single-agent behavior; --agents 1 is optional.
chatgpt-use run "Fix the login button" --cwd D:\Project --agents 1

# One manager plus up to two workers.
chatgpt-use run "Build authentication and tests" --cwd D:\Project --agents 3

# One manager plus up to four workers; unused slots cost no AI turns.
chatgpt-use run "Build the camera feature" --cwd D:\Project --agents 5
```

These commands run real AI sessions; they are **usage examples, not validation
commands for this repository**. Follow the live-ChatGPT prohibition in AGENTS.md.
`--agents` belongs to `run`; `ask`, `work`, `serve` and other existing command
semantics remain unchanged. Natural-language requests can be handled by the MCP
manager using the explicit `total_agents` parameter below; there is no heuristic
regex parser that silently allocates workers from arbitrary task text.

For an existing native MCP manager, start a full-profile server as usual:

```powershell
chatgpt-use mcp --cwd D:\Project --profile full --permission-mode trusted
# Optional normal browser settings for workers:
chatgpt-use mcp --cwd D:\Project --profile full --worker-model thinking --worker-browser-profile auto
```

The model calls `multi_agent_start({"task":"Build authentication","total_agents":4})`.
Omitting `total_agents` returns manager-only mode without starting infrastructure.
All 36 orchestration tools are full-profile tools. Read-only MCP neither advertises
nor executes them. No new provider credentials or alternate authentication are used.

## Architecture and real AI execution

`src/agents/` separates manager routing, task graph, messages, scheduler, state,
resource leases, Git worktrees, review/integration and worker transport. The tool
catalog is generated from `scripts/build-tool-catalog.cjs`; `backend: rust-agents`
entries are dispatched by Rust before the existing embedded Node backend.

Each running worker is an owned subprocess of this same executable using the
internal `agent-worker` command. It waits for a bounded stdin configuration
handshake before connecting to the existing `Channel`. It gets a distinct session
and pinned conversation, with the normal browser authentication/model selection.
`run` workers inherit its profile, model, project, timeout and step limit. MCP
workers use the startup settings above (default account model, auto browser
profile, 600-second turns, 40 steps).

The child sends structured tool calls over bounded JSON-line IPC. The parent binds
the caller identity and assigned worktree, validates orchestration arguments, and
executes the **existing** coding tools. Caller-supplied `from`/identity fields
cannot impersonate the manager. Allocation, branch/worktree control, review and
integration are unavailable to workers. Existing file/process/build/LSP/device/
browser/artifact capabilities remain available subject to the same permissions,
allowed roots and backend prerequisites. Existing checkpoints require a normal
Git repository and therefore remain unavailable inside linked worker worktrees.

Model turns retain the existing **account-wide, concurrency-one browser lock**.
After a complete pinned turn, multi-agent channels yield it while local tools or
message waits run. The next turn locks again and verifies the pinned conversation.
Normal single-agent channels retain their original channel-lifetime lock.
Independent local work can overlap; model generations are deliberately serialized.
There is no rate-limit/account-limit bypass, automatic service retry or guarantee
of a speedup for small tasks. Actual browser interoperability remains unverified
offline; provider/authentication/usage errors become visible worker failures.

## Task and communication flow

1. `multi_agent_start` selects capacity; `register_agent` reserves useful roles.
2. `create_task` sets title, description, `depends_on` and shared `resources`.
3. `assign_task` schedules the work. Dependencies must already exist, preventing
   cycles, and become ready only after manager integration marks them done.
4. Workers use `send_agent_message` for progress, questions and results. The
   sender is controller-owned. `agent_inbox` peeks; `read_agent_messages` marks up
   to 50 messages read. `wait_agent_message` yields for up to 60 seconds without
   holding the browser. It may be called again when no answer has arrived.
5. `submit_task_result`/`complete_task` records summary, tests, build, artifacts and
   limitations. Submission is provisional until the transport actually exits
   successfully. `fail_task` reports failure without failing unrelated work.
6. The manager polls `multi_agent_status`, answers questions and reviews output.
   `update_agent_status` and `read_agent_log` expose concise work events, never
   private reasoning. Dashboard data includes agents, tasks, branches, results,
   resource owners, timestamps and pending approvals.

The manager chooses decomposition using AI reasoning; there is no hard-coded
task splitter. Idle registered workers have no subprocess or worktree.

## Worktrees, user changes and integration

The manager must use a Git repository root with an existing HEAD. Worker branches
are `agent/<operation-id>/<task-id>`. Worktrees and raw baselines live outside the
project under `~/.chatgpt-use/agents/<workspace-hash>/tasks/<task-id>/tree`.
Set `CHATGPT_USE_AGENT_STATE_DIR` to an explicit absolute directory to relocate
state and worktrees, for example to a drive with enough space. Keep services
coordinating shared resources on the same configured state root.

Creation records HEAD and copies the manager's current tracked/nonignored files,
including staged and unstaged human edits, as a raw-byte baseline. It does not
commit or change the manager's Git index. Git checkout/smudge hooks and filters
are not used to materialize worker files. Dependent workers therefore see already
integrated changes even though integration creates no commits.

The manager calls `review_worker_result` with `decision: inspect` and reads full
files with `read_worker_file` when previews are insufficient. Review covers the
requirements, changed files, tests/build evidence, architecture, debugging code
and interactions with other tasks. `accept` records an exact content/mode digest.
`request_changes` records feedback; `restart_worker` continues from retained files
in a fresh isolated AI conversation. `reject_worker_result` preserves the code.

`merge_worker_result` applies only changes relative to the worker baseline. It
checks **all changed files before writing**, leaves unrelated human changes and
the Git index intact, and refuses changed worker HEAD/branch or changed review
bytes. A conflict returns `merged: false` plus paths, with no partial integration.
The manager can intentionally resolve the conflicting paths to match the reviewed
result and retry, or request revised worker changes and review again. It never
silently chooses one version. File publication uses the existing journaled
workspace I/O; concurrent external writers/power loss are not a filesystem
transaction. An interrupted merge can be retried: already matching files are
recognized and remaining files still need to match their baseline.

No commits, stashes, resets or automatic branch merges are created. Branches
remain for inspection. `cleanup_agent_worktree` requires a stopped worktree that
still matches its integrated result; unreviewed changes and ignored artifacts
require explicit `discard: true`. Cleanup removes its raw baseline and retains
branch/result metadata. It never runs a recursive deletion on an arbitrary path.

After integration, start the relevant tests/build/typecheck in the manager
workspace with `start_process`, `run_tests`, `build_project` or
`project_diagnostics`. Poll actual exits. `multi_agent_finish` requires successful
process IDs recorded against the current combined workspace digest; stale,
missing, running or failed tests do not count. Choosing adequate validation is
still the manager's responsibility. Operation-owned manager processes are stopped
on finish/cancel; processes from before the operation are not claimed.

## Permissions, resources and ports

Worker tools inherit the parent's permission mode and configured allowed roots.
With `run --approve`, side-effecting worker calls queue in `pending_approvals`.
The manager resolves them using `approve_worker_action`; this action passes
through the same interactive approval policy before the pending call executes.
No worker silently changes Safe to Trusted or disables approval. Worker `bash`
uses the existing managed process engine with a 300-second limit and bounded
output, rather than sharing the manager's persistent shell cwd/environment.

Task `resources` are acquired as a group before launch. Manual
`acquire_agent_resource` returns `acquired: false` when busy; agents must wait.
`release_agent_resource` checks ownership and requires that agent's managed
processes to be stopped first. A worker's leases are released after controller
cleanup, not while an in-flight tool is still winding down.

Android tools automatically use the conservative `android-device:shared` lease,
so implicit/default ADB targets cannot conflict. Browser tools use
`browser:automation`. Explicit claims can also name Gradle resources, external
paths and ports. Locks are OS-backed advisory leases shared across services using
the same state root. Arbitrary shell commands/project code must declare shared
resources; path checks and leases are **not an OS security boundary**.

`allocate_agent_port` binds a real ephemeral loopback socket and holds a logical
`port:<number>` lease. `handoff_agent_port` releases the socket immediately before
the server starts, keeping the logical lease. Unrelated programs can still race
after handoff; handle bind failures and allocate another port. Cancellation and
worker cleanup release reservations/leases. ADB/Playwright/device integrations
were not exercised against real devices or the signed-in browser.

## Cancellation, recovery and limits

`cancel_task` stops one worker; `multi_agent_cancel` stops the operation. Only
owned process trees are terminated, never stale stored PIDs. Worktrees/branches
remain. An in-flight local tool may finish unwinding after cancellation; cleanup
is blocked while its controller remains active. A submitted remote generation
may finish at the provider after its local transport is stopped.

Operation state uses versioned JSON, flushed temporary-file replacement and an
OS-held single-writer lock. Restarting the service marks interrupted tasks
failed/disconnected and retains their work. `multi_agent_status` restores it;
`restart_worker` or `reassign_task` is explicit and starts a fresh conversation
with the task, prior result, feedback and retained worktree. Model prompt history
is not persisted. Resuming a `run` operation currently uses a full-profile MCP
manager; there is no separate CLI resume flag for multi-agent operations.

Limits: five total agents per operation, four simultaneous worker transports
across services sharing the state root, one operation per workspace, eight loaded
workspaces per service, 64 one-level tasks per operation, three attempts per task,
200 log events per agent, 500 messages (8 KiB each), 64 KiB submitted results,
16 MiB metadata, 512 KiB tool responses, 2 MiB IPC frames, 32 calls per batch and
two hours per worker. Snapshots allow 4,096 files, 16 MiB per file and 32 MiB total;
retained raw baselines are capped at 256 MiB. Symlinks/reparse targets, submodules,
unmerged indexes and unsupported filenames fail closed. Ignore generated outputs.
There are at most 20 archived operations before explicit history maintenance is
required. Worktrees must be reviewed/cleaned or explicitly discarded before a new
operation replaces their metadata. No automatic history deletion discards code.

## Offline verification

The test binary refuses real worker transport launches. Tests use temporary Git
repositories, scripted model frames, existing file/process tools, OS locks,
ephemeral ports and fixtures. They cover counts, dependency/capacity scheduling,
messages, identity/permission checks, approval waits, worker failure/retry,
recovery, review fingerprints, conflicts, cleanup and combined-state validation.
The two-worker smoke uses separate worktrees and concurrent fixture coding calls;
it verifies both integrated outputs and unchanged staged user data. It is not a
live AI quality test.

```powershell
cargo fmt --check
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
cargo build --offline --release
node --test tests/extended-tools.test.cjs
node --test tests/file-transfer.test.cjs
powershell -NoProfile -File tests/mcp-smoke.ps1
```

The MCP smoke checks real loopback tools/list, schemas, counts, messages and
cancellation without assigning a task or launching a model/browser worker.
