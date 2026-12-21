# Project-aware tool groups

Groups:
- core
- git
- unity
- blender
- browser
- visual
- audio
- assets
- android

Unity, Blender, browser, and Android default to `auto`; visual/audio/assets/core/git remain available by default.

Override with `.chatgpt-use/config.json`:

```json
{
  "visualQA": { "enabled": true, "maxIterations": 3 },
  "toolGroups": {
    "core": true,
    "git": true,
    "unity": "auto",
    "blender": "auto",
    "browser": "auto",
    "visual": true,
    "audio": true,
    "assets": true,
    "android": "auto"
  }
}
```

Commands:
- `chatgpt-use doctor [--cwd PATH]`
- `chatgpt-use capabilities [--cwd PATH]`
- `chatgpt-use tool-groups [--cwd PATH]`

Missing optional dependencies are reported, not treated as fatal.
