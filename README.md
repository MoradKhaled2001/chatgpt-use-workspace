# chatgpt-use Workspace

**An experimental, extensible coding workspace for local development and MCP integrations.**

![Language: Rust](https://img.shields.io/badge/core-Rust-953D19)
![Runtime: Node.js](https://img.shields.io/badge/extensions-Node.js-339933)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)
![Status: Experimental](https://img.shields.io/badge/status-experimental-orange)

This independently maintained modification of [chatgpt-use](https://github.com/leeguooooo/chatgpt-use) brings local development tools, project-aware capabilities, and optional multi-agent orchestration together in a Rust executable. Its extension catalog describes **189 tools**, alongside the original workspace tools. Features are gated by profiles, permissions, available backends, and platform support.

> **Experimental and unofficial.** This project is not affiliated with or endorsed by OpenAI. It contains an inherited experimental browser transport; use it only where permitted by the applicable service terms. Do not use it to circumvent usage limits, billing, access controls, or safeguards. For production integrations, prefer supported interfaces such as the OpenAI API, official Codex tooling, and documented MCP connections.

## What you can do

| Area | Capabilities |
| --- | --- |
| Development | Project discovery, file operations, Git, worktrees, managed builds and tests |
| Code intelligence | Real language-server queries for supported installations |
| Collaboration | Explicit manager/worker coordination, Git worktree isolation, review and integration |
| MCP | Tool discovery, read-only/full profiles, schema checks, configurable permissions |
| Mobile | Optional ADB and UIAutomator integration for authorized Android devices |
| Browser & desktop QA | Isolated browser fixtures, optional Windows computer tools and visual checks |
| Artifacts | Bounded file transfer, archive utilities, image tools, read-only SQLite |
| Creative projects | Project-aware Unity, Blender, audio and visual-tool groups |

The generated reference is the authoritative inventory. Not every backend is installed or independently validated on every platform.

## Architecture

```mermaid
flowchart TD
    C[Authorized MCP client] --> R[Rust workspace runtime]
    R --> G[Profile and permission checks]
    G --> T[Local file / Git / process tools]
    G --> E[Embedded Node extension worker]
    G --> M[Optional multi-agent manager]
    E --> A[Optional development backends]
    M --> W[Isolated Git worktrees]
    M --> H[Review and integrate]
    W --> H
```

The inherited browser transport is separate from the local MCP workspace and requires its own permitted configuration. The runtime is a trusted developer tool, not an OS-level sandbox.

## Get started

### Requirements

- Stable Rust and Cargo
- Node.js 24 recommended for extensions and their tests
- Git for version-control and worktree features
- Optional backends: Playwright, native language servers, ADB, ImageMagick, platform-specific creative tools

Build from source in the repository directory:

```bash
cargo build --locked --release
cargo run --locked -- doctor --cwd .
cargo run --locked -- capabilities --cwd .
```

Start a **local, authenticated, read-only** MCP workspace:

```bash
cargo run --locked -- init
cargo run --locked -- mcp --host 127.0.0.1 --port 8788 --cwd . --profile read-only --permission-mode safe
```

Keep the generated authentication token private. Grant access only to a dedicated project directory, and verify the selected client's permissions before connecting. Read-only access can still expose source code and other files. Do not expose the full profile or a terminal to the public internet.

## Documentation

- [Workspace setup and prerequisites](docs/extended-workspace.md)
- [Generated extension tool reference](docs/extended-tool-reference.md)
- [Core workspace tools](docs/workspace-tools.md)
- [Multi-agent workspace design and limitations](docs/multi-agent-workspace.md)
- [Computer use](docs/computer-use.md)
- [File transfer](docs/file-transfer.md)
- [Project-aware tools](docs/TOOLS.md)
- [Unity](docs/UNITY.md), [Blender](docs/BLENDER.md), [audio](docs/AUDIO.md) and [visual QA](docs/VISUAL_QA.md)

## Validation

Use offline or isolated fixtures; never test this project against a signed-in live ChatGPT session.

```bash
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
node --test tests/extended-tools.test.cjs
cargo build --locked --release
node --test tests/file-transfer.test.cjs
```

The Rust tests require dependencies to be available. Optional integrations need their own local prerequisites, authorized test devices and separate verification. Historical implementation reports are not evidence of a fresh release test.

## Contributing

Issues, reproducible bug reports, documentation improvements and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems privately using the guidance in [SECURITY.md](SECURITY.md).

## Credits and license

- Original project and MIT copyright: [leeguooooo/chatgpt-use](https://github.com/leeguooooo/chatgpt-use)
- Extended workspace, project-aware tools and orchestration maintained in this derivative by [MoradKhaled2001](https://github.com/MoradKhaled2001)
- Inherited integration: [chrome-use](https://github.com/leeguooooo/chrome-use)

Distributed under the [MIT License](LICENSE). The original copyright and license notice is preserved. Third-party dependencies retain their respective licenses.
