# Computer operator upgrade design

Status: proposed for review; no implementation is claimed.

## Outcome and constraints

Implement the supplied 59-section request as an additive, single-agent upgrade.
Simple requests must retain a direct path without screenshots, vision, broad
inspection, or additional model calls. Complex workflows gain bounded escalation,
application bridges, proportionate verification, and recovery.

Preserve existing uncommitted work and tool contracts. Use existing dependencies;
do not install packages, browse, exercise signed-in browsers, or perform image
analysis during development. Image capabilities are implemented and tested with
synthetic data; real visual review remains with the user. No commits are requested.

## Existing integration points inspected

- `src/tools.rs` registers tools and dispatches calls.
- `src/tools/extended.rs` embeds Node modules and owns schema validation,
  permission checks, worker lifetime, and desktop lease acquisition.
- `scripts/build-tool-catalog.cjs` generates schemas, catalog, and reference.
- `src/tools/extended/desktop.js` implements WinApp semantic operations,
  foreground checks, bounded waits, scoped capture, and guarded pointer fallback.
- `src/agents/resources.rs` already provides a cross-process `desktop:computer`
  lease. Preserve this combined pointer/keyboard lock instead of introducing
  incompatible separate locks.
- `android.js` already provides ADB and UIAutomator operations; `browser.js`
  provides isolated, loopback-restricted browser operations. Preserve that network
  policy; existing chrome-use transport remains distinct.
- `visual.js` supplies DOM layout checks. `project.js` supplies dependency and
  capability reports. Reuse those and existing managed build/process tools.
- `tests/extended-tools.test.cjs` already has mocked desktop backends.

These findings are a targeted integration review, not a full architecture audit.
Relevant runtime entry points and integration contracts will be read before edits.

## 1. Task policy and execution integration

Add small Rust modules under `src/task_intelligence/` for classification, policy,
cost/routing, and task progress. Classification is deterministic and local; it
accepts request text plus explicit context and speed preference. It produces the
domain, intent, complexity, mode, risk, required capabilities, verification level,
preferred routes, unnecessary tools, attempt/refinement limits, and call budget.
Explicit structured context takes priority over keyword inference. Ambiguity
produces a conservative normal route rather than fabricated application state.

Classify once at supported task entry points before tools execute, then carry a
task-scoped policy through dispatch. A plan-only tool exposes identical decisions
to MCP clients; callers without task context retain legacy behavior. Do not claim
that arbitrary external MCP clients are automatically governed by request text
the server never received. Add explicit task context for those clients.

Fast: trivial/simple operations, target 1–2/2–5 calls, at most one lightweight
verification, no automatic image work or large trees. Normal: targeted observe,
act, verify; one verification pass. Precision: explicit visual/exact work or
expensive mistakes; at most three refinement passes by default. Precision does
not automatically require vision when structural evidence is sufficient.

Use native API, dedicated tool, DOM, UIA/accessibility, vision, then anchored
coordinates. Availability and actual failure determine escalation. Success stops
the ladder. Tool budgets are guidance; repeated failures, missing progress, or
elapsed-time overruns request a strategy change rather than unlimited retries.
Optional debug output reports actual calls, verification, and escalation reasons.

## 2. Desktop execution and recovery

Extend the existing desktop backend with focused helper modules for cached state,
input ownership/takeover, coordinate anchors, and failure/recovery policy. Cache
observations per task with provenance and invalidation; never use cached focus
as authorization for keyboard or pointer input. Recheck foreground identity and
geometry immediately before input and during long gestures.

Detect physical mouse/keyboard activity separately from injected input. Default
to pausing input on takeover; resume only explicitly or after a configurable idle
interval when the workflow permits it. If reliable detection is unavailable,
report degraded capability and refuse workflows requiring that guarantee.

Retain the existing OS-backed desktop lease throughout observe/act/verify. Use
condition-based waits with deadlines. Coordinates reference a validated window,
viewport, or element and are invalidated by geometry, DPI, scroll, or zoom changes.
Low-confidence actions require fresh observation; destructive low-confidence
actions are rejected. Existing permissions remain authoritative.

Failures use the requested typed categories, with recovery distinguishing refresh,
wait, refocus, alternative route, permission request, human interruption, and stop.
Never replay a potentially completed mutation because verification timed out.
Recovery snapshots and supported undo are explicit and bounded. Native dialog and
scroll helpers use existing semantic operations and verify the intended result.

## 3. Local Figma bridge and text handling

Add a dependency-free local Figma plugin and a managed loopback bridge. Rust owns
the bridge process lifetime and permissions; Node implements bounded transport.
Use a per-session secret, exact origin policy, bounded payloads/queues, request IDs,
timeouts, explicit file/session binding, and validated operation schemas. No
arbitrary JavaScript execution endpoint. Do not launch Figma automatically.

Implement the requested document/selection/node queries, creation operations,
property/layout/text edits, grouping/components/instances, cloning/deletion,
bounds/styles, and export through one typed operation dispatcher with generated
public tool schemas. Bridge tools use app-specific ownership rather than physical
input where possible, without weakening existing desktop locking.

Load fonts before changing text. Detect Arabic and mixed-direction text; preserve
logical character order, choose available Arabic-capable fonts, apply appropriate
alignment, and report bounds/wrapping/overflow. Structural success is separate
from visual shaping verification. Vector/raster fallback applies only to the
affected text asset, requires an available local backend, and never silently
flattens a screen. Meaningful names and reusable layouts/components are built
into recipes rather than forced on unrelated existing documents.

## 4. Shared QA, assets, and application recipes

Extend existing visual utilities with normalized element geometry/style reports,
machine-readable reference differences, and optional precision-only pixel metrics.
Use bounded regions and existing installed local image tooling; missing backends
are reported without installation. No automated image analysis in this task.

Structural checks cover overflow, clipping, overlap, alignment, typography, and
missing assets where the backend supplies sufficient evidence. Subjective visual
quality and shaping remain unverified without actual visual evidence. Screenshot
recreation starts from a structured reference plan; multi-screen tokens derive
from measured reference data rather than invented values.

Reuse ADB, browser DOM, filesystem, Unity integration, and managed process tools
in semantic recipes for Android smoke tests, React/Flutter QA, Unity compile/play/
stop cycles, and Figma recreation. Unity actions wait for compile readiness.
VS Code source edits use file tools. Recipes never replay unvalidated coordinates.

Temporary captures/scripts/diffs have task ownership, cleanup on all exit paths,
and retention only when intentionally promoted to project assets. Cleanup checks
ownership and content identity and never deletes user-modified or unrelated files.

## 5. Doctor, verification, and compatibility

Add `computer_doctor` by extending existing capability checks. Distinguish
AVAILABLE, DEGRADED, and MISSING with actionable fixes and explicit evidence.
Executable discovery alone never proves a device, bridge, browser, permission,
or UIA runtime is ready. Default checks do not launch applications or capture.

Completion requires an observed postcondition, not a successful command exit.
Tool results separate action status, verification status, and incomplete evidence.
Process completion requires observed exit status and requested output artifacts.
Retain existing names/schemas; new fields are optional and catalogs regenerate
from their source. Do not broaden read-only permission for backend-launching tools.

## Delivery order and acceptance

Implement sequentially: task policy and dispatch; desktop state/takeover/recovery;
Figma bridge and RTL; shared QA/assets/recipes; integration and validation. This
order is staging within the full requested scope, not a reduction to the router.

Offline tests cover classification, English/Arabic speed overrides, mode/risk,
cost routing, unavailable tools, budgets, escalation, failure recovery, focus,
takeover, leases, coordinates, RTL, bridge schemas/auth/timeouts, cleanup, stuck
detection, and verification. Include the five supplied scenarios verbatim.

A small fixture benchmark records calls, retries, failures, captures, elapsed
time, and false-positive verification. Compare fast-path policy overhead and
workflow counts with a baseline; mock timings cannot prove live application speed.

Run relevant Node/Rust tests and final required formatting, offline clippy, build,
catalog checks, and safe doctor checks once the integrated code is ready. Check
build-box availability/load before heavy compilation. Never exercise chatgpt.com,
real AI workers, real input, or image review. Any unavailable integration or
required live-only behavior is explicitly unverified in the final report.

Success requires both reliable complex workflows and no added expensive work on
simple requests. Final reporting maps implemented features and limitations to
the request and includes exact validation commands and observed exit codes.
