# Contributing

Thank you for helping improve the workspace.

## Propose a change

1. Search existing issues and explain the actual problem, expected behavior and platform.
2. Create a focused branch for your change. Keep unrelated refactors separate.
3. Add or update tests for changed behavior; document optional dependencies and known limitations.
4. Describe how you verified the result in your pull request, including any skipped tests.

## Development and checks

Build with Rust/Cargo and use Node 24 for the extension tests. From the repository root:

```bash
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
node --test tests/extended-tools.test.cjs
cargo build --locked --release
node --test tests/file-transfer.test.cjs
```

For changes to extension descriptors, edit `scripts/build-tool-catalog.cjs` and regenerate the reference with `node scripts/build-tool-catalog.cjs`.

Use offline, mock and isolated local fixtures. Do not run live ChatGPT browser verification or use personal signed-in profiles. The [agent rules](AGENTS.md) describe workspace boundaries. Preserve permission checks, explicit confirmation gates and path/resource protections. Tests should not log source files, credentials or authentication data.

## Review criteria

- Clear user benefit and a small, understandable change
- Backward compatibility or explicit migration notes
- Correct permission and authentication boundaries
- Honest test evidence, not assumptions about live integrations
- Respect for third-party licenses and service terms

By contributing, you agree that your contribution can be distributed under this repository's MIT license. Do not include code or assets you do not have permission to distribute.
