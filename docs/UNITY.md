# Unity integration

chatgpt-use detects Unity from `Assets/`, `ProjectSettings/`, and `Packages/manifest.json`.

Recommended free integration: CoplayDev Unity MCP (MIT).

Setup:
1. Unity Package Manager > Add package from git URL.
2. Use `https://github.com/CoplayDev/unity-mcp.git?path=/MCPForUnity#main`.
3. Open Window > MCP for Unity and complete the local setup.
4. Keep paid Aura features out of this workflow.

Useful tools:
- `get_project_context`
- `unity_mcp_setup_status`
- `prepare_asset_for_unity`
- Visual QA and audio tools where applicable.

Runtime editor control is only considered verified when the Unity MCP server is actually running and reachable.
