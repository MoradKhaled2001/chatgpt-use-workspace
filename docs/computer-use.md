# Windows Computer Use

Route web tasks (including Figma Web) to `chrome-use`, Windows applications to
`computer_*`, Figma Desktop to `figma_*` plus `computer_*`, and Android to the
existing ADB/UIAutomator tools. No application is launched automatically.

Use `computer_status` for a read-only WinApp window probe. Dependency doctor and
capabilities distinguish executable discovery from runtime verification. Finding
PowerShell, chrome-use or ADB on PATH does not prove input/browser/device readiness.
All WinApp calls opt out of telemetry in their child environment.

## Observe, act, verify

1. Locate the target with `computer_list_windows`; prefer its exact `hwnd`.
2. Inspect/search accessible controls. `computer_observe` adds a local,
   target-scoped PNG. Use a fresh destination path for every capture.
3. Use semantic actions for controls, menus, dialogs and property panels. Input
   requires the expected foreground window. `computer_focus` resolves one exact
   window and verifies foreground after focusing; failed focus stops later input.
4. Actions return a fresh observation. Supply `verify_selector` and optionally
   `verify_value` for an explicit postcondition (`outcome_verified:true`). Without
   that assertion, an observation is evidence, not proof of the intended outcome.
   A verification error after input does not roll the action back: observe again
   before retrying, particularly for Send, Purchase or Delete.

For Figma Desktop, `figma_computer_status` reports missing windows truthfully;
`figma_observe` captures its accessible tree and window image. Prefer a specific
handle when multiple Figma windows are open. Use coordinates only for inaccessible
canvas content, not simply because the first selector failed.

`computer_pointer` requires `expected_hwnd`, `fallback_reason` and explicit
`confirm:true`. Optional `expected_process` and `expected_title` tighten matching.
Physical monitor and window bounds, foreground identity, title and window geometry
are checked. The native pointer path also checks obscuring windows and checks each
drag segment, releasing pressed buttons in `finally`. These are cooperative
desktop controls, not an OS security boundary; other software or a human can still
change focus/content between checks. Screen pixels are not compared automatically.

## Approval, keyboard and ownership

The existing Rust permission/approval gate runs before backend startup. All
Computer/Figma tools require the Full profile and trusted/dangerous mode; Safe
mode cannot start their backends. High-risk semantic labels, explicitly marked
`high_risk:true`, and opaque input require per-action `confirm:true` in addition
to normal approval. Confirmation represents an explicit user decision for that
specific action; a general request to fix a project is insufficient. Label
classification covers several languages but cannot infer every business effect;
callers must mark other sensitive actions `high_risk:true`.

Use `computer_send_keys` with `verbatim:true` for literal text. Non-verbatim input
and literal control characters (including newlines) require confirmation; system/global shortcut syntax additionally requires
`allow_system_keys:true`. This opt-in itself always requires confirmation.

Every Computer/Figma call uses the existing OS-backed `desktop:computer` resource
lease. The desktop lease has one per-user location independent of workspace and
agent-state overrides. Different owners/processes fail closed while it is held.
Standalone calls hold it through observation, action and verification and release
it on return/error. In an active multi-agent session, the authenticated owner
retains it until `release_agent_resource` or session/worker cleanup; declare the
resource before assignment. Do not retry around another owner's lease. Browser
and Android retain their existing resource mappings.

## Captures and limits

Captures stay inside the workspace or explicit allowed roots. They stage locally
and publish atomically without replacing existing files, with hash/provenance
metadata; nothing uploads or exports automatically. Full-screen capture and
implicit focus during capture are rejected. Recordings are limited to 15 seconds
to fit the existing bounded worker calls; files are limited to 256 MiB.

Offline tests use mocked WinApp/native input and temporary resource leases. They
never inject real mouse/keyboard input or open ChatGPT. Read-only WinApp discovery
does not validate real input, Figma canvas behavior or Android/browser sessions.
