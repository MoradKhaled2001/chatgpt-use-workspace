# Blender integration

The Blender workflow is optional and local.

Recommended free path: the open-source Blender MCP family (MIT). For `mcp-for-blender`, keep telemetry disabled:
`DISABLE_TELEMETRY=true`.

Typical setup:
1. Install Blender.
2. Install `uv`.
3. Run `uvx mcp-for-blender install-addon`.
4. Enable the Blender addon.
5. Run the MCP server locally with telemetry disabled.

`prepare_asset_for_unity` exports a copy to GLB/GLTF/FBX. It does not automatically decimate or destructively simplify meshes.
