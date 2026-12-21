# Agent rules for chatgpt-use

## Never test against the live ChatGPT

Do **not** run anything that reaches the real chatgpt.com to verify a change. That means:
- live `chatgpt-use ask / run / serve / work / resume / cancel` runs;
- probe scripts;
- `chrome-use site chatgpt/*` calls;
- opening chatgpt.com under throwaway `--session` names.

It drives the user's own signed-in account, and chatgpt.com throttles that account by **request count**. A full page load is about 45 backend requests. One afternoon of scripted live checks (roughly 23 full loads, mostly through fresh session names) tripped "Too many requests" on the account the user works in.

Verify offline instead:
- `cargo test`, which is fully offline and never calls chrome-use;
- pure functions for anything the browser decides (see `judge_record`, `classify`, `receipt::live_state`, `structured::evaluate`), tested with fixtures.

If something truly can only be confirmed live, say so and leave it marked unverified. Never run it yourself.

## Build

Use a provisioned build environment for heavy compiles. Keep all live browser activity out of automated validation.

## Extended workspace tools

- Preserve existing staged/user edits. Do not create commits unless requested.
- Rust owns MCP profiles, schema checks, approval, worker lifetime and managed
  processes. Embedded Node modules are under `src/tools/extended/`.
- Edit `scripts/build-tool-catalog.cjs`, then run it to regenerate the catalog and
  reference. Do not silently grant read-only access to tools that launch project
  code, language servers, browsers, devices, builds or arbitrary HTTP requests.
- Give visible progress updates at meaningful phases. Report observed exit codes;
  a process ID or running process is never a successful build/test result.
- Offline validation: `cargo fmt --check`, `cargo test --offline`,
  `cargo clippy --offline --all-targets -- -D warnings`,
  `cargo build --offline --release`, `node --test tests/extended-tools.test.cjs`.
- `tests/mcp-smoke.ps1` starts only temporary loopback MCP servers/workspaces. It
  does not open ChatGPT. Node tests use fixtures/mocks and a loopback HTTP server.
- Browser backend tests must use isolated fixtures, never the signed-in browser.
  The real backend is optional; report unavailable/unverified integrations honestly.
- No implicit external filesystem roots. Retain traversal/Git/reparse protection,
  no-overwrite file publication, byte/output limits and owned-process termination.
- This is a trusted developer tool, not an OS security boundary. Shell, language
  servers and project builds can execute code; do not describe path validation as
  sandboxing arbitrary project execution.

## Multi-agent workspace

- Default capacity is one total agent, including the manager; maximum five.
  Only an explicit user request permits worker allocation. Never invent work to
  fill slots. Workers cannot allocate children or integrate their own results.
- Rust orchestration lives in `src/agents/`. Worker subprocesses are model
  transports; their tool calls return to the parent and use the existing executor
  in an assigned Git worktree, with inherited permissions and approval policy.
- Preserve account-wide browser locking. Multi-agent channels may yield only
  between complete pinned turns; never bypass usage/rate limits for parallelism.
- No automatic task commits. Review worker bytes against their recorded baseline,
  accept the fingerprint, integrate with conflict preflight, then run final
  manager-workspace validation. Do not clean unreviewed/changed worktrees.
- Declare shared resources before assigning tasks. Device tools use the
  conservative `android-device:shared` lease; arbitrary shell commands and
  external files require explicit resource claims. Locks are cooperative.
- Keep tests offline. Scripted transport fixtures exercise real coding tools in
  temporary Git repositories. The test binary refuses real AI worker launches.
  Never run the production `agent-worker` command to verify this feature.
- See `docs/multi-agent-workspace.md` for limits, recovery and API examples.
