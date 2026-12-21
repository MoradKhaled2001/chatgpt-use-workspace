# Visual QA

Visual QA uses the existing isolated Playwright backend and localhost-only browser policy.

Tools:
- `capture_visual_state`
- `inspect_visual_state`
- `compare_visual_states`
- `run_visual_qa`
- `review_ui_ux`

Modes:
- quick: current viewport
- normal: 1440x900 + 390x844
- full: 1920x1080, 1440x900, 1366x768, 390x844, 720x1600

Checks include overflow, off-screen elements, interactive overlap, small tap targets, horizontal scrolling, canvas aspect mismatch, and console errors.

Generated screenshots should live under `.chatgpt-use/visual-qa/`. Automatic correction loops should default to at most 3 passes.
