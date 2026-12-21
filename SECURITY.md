# Security

This is experimental local developer software. It is not a hardened multi-tenant sandbox.

## Reporting a vulnerability

Do not post credentials, session tokens, private URLs, affected customer data, exploit details, or unredacted logs in a public issue. Use GitHub's private vulnerability reporting if enabled, or contact the maintainer privately through a contact method they publish. Include the affected version or commit, a minimal sanitized reproduction, impact, and any suggested mitigation.

## Operating safely

- Use loopback binding and authentication. Prefer the read-only profile and a dedicated, non-sensitive project directory.
- Read-only means no intended mutation, not no information disclosure.
- Full/trusted/dangerous modes have significant filesystem and command-execution risks; do not expose unrestricted tooling publicly.
- Grant additional roots only when necessary. Never include secrets, private keys, production credentials or unrelated personal files.
- Use isolated test browser contexts; do not test against a live signed-in session.
- Keep exported files and signed download links private. Use expiration, revoke unused links, and rotate exposed tokens.
- Respect applicable service terms and documented usage limits.
- If a dependency or integration is unavailable, do not silently weaken its checks.

Independent security review of the current snapshot is still needed before production deployment.
