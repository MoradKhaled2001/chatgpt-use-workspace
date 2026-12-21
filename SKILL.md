---
name: chatgpt-use
description: Experimental local MCP development workspace. Inspect project capabilities, use explicit permission profiles, and verify work with isolated fixtures.
---

# Local workspace

Read the README and the generated tool reference before using the workspace. Build from the repository source. Run the doctor and capabilities commands to find installed backends.

Start with the authenticated read-only profile on loopback. Ask for authorization before enabling write, build, device, or external network operations. Use a narrowly scoped project directory.

Never test against a signed-in ChatGPT session, route work to evade limits, or expose private credentials. Use supported provider interfaces for production integration. Report absent backends and unverified outcomes honestly.
