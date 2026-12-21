# Extended workspace implementation and validation report

Completed in `C:\workspace\chatgpt-use` on 2026-09-28. No Git commit was created.
The pre-existing staged/unstaged first-wave upgrade was preserved. This repository
has an imported, staged source baseline rather than a normal clean upstream HEAD;
aggregate Git diff statistics therefore include earlier work.

## Outcome

**123 full-profile tools; 31 read-only tools.** The 25 existing tools remain and
98 extension tools are registered, dispatched, schema-validated and profile-gated.
The release executable is built and exercised through real loopback MCP requests.
This is a broad working extension with explicitly limited backends, not a claim
that every requested optional feature or every external integration is complete.

### Existing capabilities preserved and extended

The original file/search/edit/Git/skills tools and first-wave workspace discovery,
instruction discovery, multi-file patch, background processes and persistent Git
checkpoints remain. Their implementations were reused, not replaced. Process
ownership is shared with the extension worker, and process reads now include the
command, label, start time and observed elapsed seconds. Legacy file-path handling
now also rejects Git internals, ADS and ambiguous Windows endings.

The workflow prompt now requests meaningful progress reports, real semantic
capability detection, observed build/test exits, artifact transfer, final review
and resumable task context.

### Architecture and changed modules

| File | Change |
|---|---|
| `src/tools/extended.rs` | Embedded Node worker, bounded IPC, schema/permission/approval gates, host runtime resolution, workspace-scoped runtime ownership, command-plan integration |
| `src/tools/extended/catalog.json` | Generated descriptors for all 98 extensions |
| `src/tools/extended/core.js` | Canonical/multi-root paths, bounded I/O, backend execution, runtime limits, expiry and cleanup |
| `src/tools/extended/files.js` | Binary upload/export snapshots, SHA-256, safe file transfer and loopback HTTP |
| `src/tools/extended/dev.js` | Build/test plans, diagnostics parsing, env/health, tasks, Git, watchers and port/resource tools |
| `src/tools/extended/android.js` | Validated ADB commands and UIAutomator hierarchy tools |
| `src/tools/extended/browser.js` | Isolated optional Playwright backend and bounded local HTTP routing |
| `src/tools/extended/lsp.js` | Framed real LSP client for native Rust/C++/Python servers |
| `src/tools/extended/utilities.js` | ZIP/CRC, read-only SQLite, migrations and optional ImageMagick |
| `src/tools.rs` | Preserve and extend registration/dispatch; strengthen legacy file paths |
| `src/tools/process.rs` | Share owned process-tree primitive; report observed timing |
| `src/tools/workspace_tools.rs` | Extended workflow and progress instructions |
| `src/cli.rs`, `src/cmd/mcp.rs` | Repeatable `--allow-root`, runtime configuration and cleanup |
| `scripts/build-tool-catalog.cjs` | Deterministic catalog and complete reference generation |
| `tests/extended-tools.test.cjs`, `tests/mcp-smoke.ps1` | Fixture/contract/integration tests; asynchronous smoke log draining |
| `README.md`, `AGENTS.md`, `docs/extended-*.md` | Setup, contracts, examples, offline validation and limitations |

No Rust dependencies were added. Node standard modules provide the extension
runtime; Node 24.13.0 was used. Optional Playwright/Chromium, ImageMagick and native
language servers/ADB are operator-supplied backends. No automatic package, SDK or
browser download was performed. Existing Cargo changes predate this upgrade.

## Exact tool inventory by family

Every extension's description, arguments, required fields, minimal JSON example,
profile and permission requirements appear in the
[generated reference](extended-tool-reference.md).

| Family | Tools added |
|---|---|
| Artifacts and files | `file_info`, `share_file`, `read_shared_file`, `revoke_shared_file`, `begin_upload`, `upload_chunk`, `finish_upload`, `cancel_upload`, `copy_file`, `move_file`, `artifact_registry` |
| HTTP/import | `http_request`, `save_http_response`, `import_file_from_url` |
| Code intelligence | `code_intelligence_status`, `go_to_definition`, `find_references`, `hover_info`, `find_implementations`, `document_symbols`, `workspace_symbols`, `diagnostics` |
| Android | `adb_devices`, `install_apk`, `uninstall_app`, `launch_app`, `stop_app`, `clear_app_data`, `get_package_info`, `list_installed_packages`, `logcat`, `start_logcat_session`, `read_logcat_session`, `stop_logcat_session`, `screenshot_device`, `pull_file_from_device`, `push_file_to_device` |
| Android UI | `tap`, `swipe`, `type_text`, `press_key`, `press_back`, `press_home`, `list_ui_elements`, `find_element`, `wait_for_element`, `screenshot_ui` |
| Browser | `open_page`, `navigate`, `click_element`, `type_into`, `wait_for_selector`, `take_page_screenshot`, `read_console_logs`, `read_network_requests`, `list_pages`, `close_page` |
| Build/test/dependencies | `detect_build_targets`, `build_project`, `run_tests`, `project_diagnostics`, `rerun_failed_tests`, `read_workflow`, `dependency_info`, `check_outdated_dependencies`, `explain_dependency_conflicts` |
| Environment/health | `env_audit`, `check_required_env`, `react_native_health_check`, `android_build_health_check` |
| SQLite/migrations | `db_schema`, `db_query_readonly`, `list_migrations`, `migration_status` |
| Archive/image | `zip_paths`, `unzip_archive`, `image_resize`, `image_convert`, `image_compress`, `strip_image_metadata` |
| Git/review | `create_branch`, `switch_branch`, `create_worktree`, `list_worktrees`, `remove_worktree`, `structured_diff_review` |
| Tasks/watchers/resources | `save_task_state`, `load_task_state`, `list_saved_tasks`, `watch_files`, `read_watch`, `stop_watch`, `watch_logs`, `resource_monitor`, `port_info`, `list_open_project_ports`, `list_servers`, `kill_server` |

### Strategies and safety decisions

- **Artifacts:** expiring immutable snapshots and sequential 192 KiB base64
  chunks, size/SHA verification, atomic no-overwrite publication. No public
  download listener, arbitrary disk exposure or misleading native attachment claim.
- **Multiple roots:** explicit repeatable startup allowlist; canonical paths,
  workspace/allowed-root classification, no traversal, Git internals, symlinks,
  junctions, reserved names or disk-root grants. Legacy tools remain workspace-only.
- **Code intelligence:** real LSP messages, bounded sessions and truthful absence/
  timeout errors. No grep-derived results represented as semantics.
- **Android/UI:** native ADB, validated selectors/paths/coordinates, bounded
  output, owned logcat processes, UIAutomator exact-match element queries.
- **Browser:** separate headless Playwright contexts, literal-loopback-only HTTP
  fetch bridge and WebSocket routing; no signed-in browser or external browsing.
- **Tasks/registry:** atomic persistent task JSON keyed by workspace; bounded,
  session-only generated artifact registry. Cargo JSON artifact paths are captured
  by `read_workflow`; other build formats require explicit discovery/share.
- **Permissions:** read-only profile checks before execution; all extension schemas
  reject extra fields; executing/network/device backends require trusted/dangerous.
  Full-profile utilities still validate paths in dangerous mode. Destructive
  uninstall/data-clear/worktree-remove actions require explicit `confirm:true`.
- **Observability:** tool event names and process lifecycle are logged without
  request payloads, credentials or source text. Agent prompts request progress;
  this does not implement a separate MCP progress streaming channel.
- **Cleanup:** owned Windows Job Objects / Unix process groups, graceful worker
  EOF cleanup, periodic expiry, bounded session maps, conservative stale temp
  cleanup after 24 hours. Persistent task/checkpoint data is retained intentionally.

### Windows handling

Node receives canonical paths from Rust, which can contain the `\\?\` prefix.
Native realpath plus normalization avoids the observed Node `lstat 'F:'` failure.
All worker/backend windows are hidden. Native subprocesses receive argument arrays;
managed shell plans quote each argument for PowerShell. Node package managers use
explicit `.cmd` wrappers to avoid blocked `.ps1` command resolution; Gradle uses
`.bat`. The worker is launched from a temp script to avoid Windows' command-length
limit. User runtime lookup excludes the canonical workspace, preventing a project
`node.exe` from shadowing the host runtime in read-only operations.

## Validation and evidence

The build box `a private build host` did not respond to the bounded SSH check. Validation
used this checkout's existing local `.build-tools` Rust environment on Windows.
No live `ask/run/serve/work/resume/cancel`, browser probe, ChatGPT page, connector
refresh or signed-in account was used. MCP tests used only temporary workspaces
and a loopback endpoint.

| Command | Final result |
|---|---|
| `cargo fmt --check` | Passed |
| `cargo test --offline` | **157 passed, 0 failed, 1 ignored subprocess helper** |
| `cargo clippy --offline --all-targets -- -D warnings` | Passed, no warnings |
| `cargo build --offline --release` | Passed; Windows executable built |
| `cargo clippy --offline --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` | Passed; cross-platform compile/lint check, not Linux runtime testing |
| `node --test tests/extended-tools.test.cjs` | **20 passed, 0 failed** |
| `powershell.exe -NoProfile -ExecutionPolicy Bypass -File tests\mcp-smoke.ps1` | Passed against release executable |
| `git diff --check` | Passed under repository configuration |
| `chatgpt-use.exe mcp --help` | Confirmed `--allow-root` exposed |

New Rust tests cover catalog uniqueness/schema validity, actual safe-mode rejection
before worker launch, shell quoting and legacy Git/Windows path protections.
Node tests cover binary/chunk roundtrips, checksums and cancellation, snapshots
and expiry, multiple roots and junction escapes, archive roundtrip/CRC/traversal/
preflight, env redaction, watcher/log cursors, command plans/diagnostics, Windows
package wrappers, ADB argument validation and mocked hierarchy, real framed LSP
exchange with a fixture server, mocked browser lifecycle, bounded local HTTP and
redirect rejection, SQLite read-only access, durable task state in a second worker,
and an actual ImageMagick PNG-to-WEBP fixture conversion when available.

MCP smoke verifies all 98 extension names, all 98 profile classifications, 123/31
catalog counts, binary upload/export, explicit external roots, task persistence,
safe permission gates, unknown-field rejection, Node managed test execution,
branch switch and worktree create/list/remove, plus original checkpoint/patch/
process behavior, Windows junction rejection and worker/process cleanup on server
termination. Output and logs are at:

`target/mcp-smoke/ff773f44c020455d9af6990cf6dc47e0/`

Other evidence: `target/extended-rust-tests.txt`, `target/extended-node-tests.txt`.
Intermediate failures were corrected: Rust result error typing, Windows canonical
path handling, an added test sharing an old fixture directory, and smoke-test
stderr backpressure (its 4 KiB pipe is now continuously drained). Final validations
above were rerun after the relevant fixes.

### Final executable

```text
C:\workspace\chatgpt-use\target\release\chatgpt-use.exe
Size: 7,108,096 bytes
SHA-256: 2DFE9E1336B0ED2E52D477BF25B02D135015543F30FDC8669D3C5608ABC24B53
```

## Remaining limitations and unverified backends

Node and ImageMagick are available on the inspected host PATH. ADB, rust-analyzer,
clangd and pylsp were not found there; Playwright was not in the default Node module
search path. Those tools are implemented but require installation/configuration.
No real Android device, real production LSP backend or real Chromium session was
tested. No live ChatGPT connector refresh or attachment delivery was tested.

The detailed [guide](extended-workspace.md) explains limits. Principal deferred
items are native ChatGPT attachments/public artifact URLs, external-domain HTTP
downloads, persistent multi-language indexing/TypeScript/rename preview, screen
recording/iOS/Appium/Unicode IME, arbitrary runner file/changed-file selection,
failed-only reruns, automatic artifact discovery for every build system, framework
migration ledger integration, recursive ZIP/tar/ZIP64, request replay/form helpers,
automatic env example creation and arbitrary port-owner termination. Safe
maintainable subsets are supplied; none are represented as finished implementations.

LSP push diagnostics are bounded observations, polling watches can miss same-size/
mtime changes, task storage is unencrypted, and diff review is heuristic. Path and
permission checks do not OS-sandbox shell/project/backend execution or defeat
hostile concurrent filesystem races. Use trusted project code and operators.

## Exact startup and refresh

```powershell
$env:CHATGPT_MCP_TOKEN = [guid]::NewGuid().ToString('N')
& 'C:\workspace\chatgpt-use\target\release\chatgpt-use.exe' mcp `
  --host 127.0.0.1 --port 8788 --cwd 'C:\workspace\chatgpt-use' `
  --profile full --permission-mode trusted --auth-mode token `
  --token $env:CHATGPT_MCP_TOKEN
```

Use the same token when configuring the client. Change `--cwd` to the intended
project and append only approved `--allow-root` directories. This command starts
the MCP server; it does not itself open ChatGPT. No persistent server was left
running by validation. Restart your configured server with the new executable.
Run `chatgpt-use refresh` manually only if the connector catalog remains stale;
it is appropriate after restarting but was deliberately not run here.

## Final diff and Git status

This upgrade changes registration/configuration, shared process metadata/ownership,
legacy path validation, workflow instructions, docs and smoke tests; it adds a
modular worker, generated catalog/reference and Node tests. Existing unrelated
staged/unstaged changes are retained. New files are left untracked for review.
No index reset, user-file rollback or commit occurred.

The following status/diff snapshot is appended from Git after writing this report.

```text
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
?? scripts/
?? src/tools/extended.rs
?? src/tools/extended/
?? tests/extended-tools.test.cjs
```

Aggregate tracked/intent-to-add diff (includes earlier upgrade; new untracked files are listed above):

```text
 AGENTS.md                     |  23 ++
 Cargo.lock                    |  68 ++++
 Cargo.toml                    |   5 +
 README.md                     |  51 +++
 docs/implementation-report.md | 277 +++++++++++++++
 docs/workspace-tools.md       | 239 +++++++++++++
 src/channel.rs                | 432 +++++++++++++++++------
 src/channel/lock_tests.rs     |   5 +-
 src/cli.rs                    |   4 +
 src/cmd/ask.rs                |  53 +--
 src/cmd/cancel.rs             |  17 +-
 src/cmd/handoff.rs            |  52 ++-
 src/cmd/init.rs               |   7 +-
 src/cmd/mcp.rs                | 205 ++++++++---
 src/cmd/refresh.rs            |  33 +-
 src/cmd/resume.rs             |  36 +-
 src/cmd/run.rs                |   6 +-
 src/cmd/serve.rs              |  80 ++---
 src/cmd/status.rs             |   6 +-
 src/cmd/work.rs               |  34 +-
 src/delegation.rs             |  52 ++-
 src/main.rs                   |   2 +-
 src/oauth.rs                  |  43 ++-
 src/platform.rs               |  23 +-
 src/protocol.rs               |  21 +-
 src/receipt.rs                |  41 ++-
 src/structured.rs             |  39 ++-
 src/tools.rs                  | 400 ++++++++++++++++-----
 src/tools/checkpoint.rs       | 751 ++++++++++++++++++++++++++++++++++++++++
 src/tools/patch.rs            | 365 +++++++++++++++++++
 src/tools/process.rs          | 789 ++++++++++++++++++++++++++++++++++++++++++
 src/tools/workspace.rs        | 502 +++++++++++++++++++++++++++
 src/tools/workspace_io.rs     | 298 ++++++++++++++++
 src/tools/workspace_tools.rs  |  57 +++
 tests/mcp-smoke.ps1           | 216 ++++++++++++
 35 files changed, 4828 insertions(+), 404 deletions(-)
```
