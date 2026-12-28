# Third-Party Notices

Verge is licensed under the [GNU General Public License v3.0 or later](LICENSE). It incorporates or distributes the following third-party open-source projects, whose respective licenses and copyright notices are acknowledged below.

---

## Kubai Icons

- **Project**: [kubai087/kubai-icons](https://github.com/kubai087/kubai-icons)
- **License**: MIT License
- **Usage in Verge**: Line icon definitions (`apps/verge/src/kubai_icons/data.rs`) and line motion equations (`apps/verge/src/kubai_icons/motion.rs`, `render.rs`) are ported from Kubai Icons (`icons-line/`, `packages/core`, `packages/swift`).

```text
MIT License

Copyright (c) 2026 Kubai087 and the Kubai Icons contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## Mihomo (Clash.Meta)

- **Project**: [MetaCubeX/mihomo](https://github.com/MetaCubeX/mihomo)
- **License**: GNU General Public License v3.0 (`GPL-3.0`)
- **Usage in Verge**: Bundled proxy core sidecar verified via `assets/mihomo/manifest.json`.

---

## Verge Tap

[Verge Tap](https://github.com/zzzgydi/verge-tap) supplies the bundled `verge-tapd` capture engine. The build pins the release in `assets/tap/manifest.json`.

```text
MIT License

Copyright (c) 2026 Verge Tap contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## GPUI & GPUI Kit

- **Projects**: [GPUI](https://www.gpui.rs/) (`gpui 0.3.0`) and [GPUI Kit](https://gpui-kit.com/) (`gpui-kit 1.1.0`)
- **License**: Apache-2.0 / MIT
- **Usage in Verge**: Native GPU-accelerated Rust UI framework, component library, and Metal rendering layer.

---

## rmcp (Model Context Protocol Rust SDK)

- **Project**: [modelcontextprotocol/rust-sdk](https://github.com/modelcontextprotocol/rust-sdk)
- **License**: MIT License
- **Usage in Verge**: Local Streamable HTTP MCP server transport and protocol types (`apps/verge/src/mcp/`).

---

## Boa (`boa_engine`)

- **Project**: [boa-dev/boa](https://github.com/boa-dev/boa)
- **License**: MIT OR Unlicense
- **Usage in Verge**: Embedded JavaScript engine running sandboxed profile and global configuration transform scripts.

---

## sysproxy-rs

- **Project**: [zzzgydi/sysproxy-rs](https://github.com/zzzgydi/sysproxy-rs)
- **License**: MIT License
- **Usage in Verge**: macOS system proxy configuration helper library.

---

## dmgbuild (Build-Time Packaging Tool)

- **Project**: [dmgbuild/dmgbuild](https://github.com/dmgbuild/dmgbuild)
- **License**: MIT License
- **Usage in Verge**: Writes the macOS installer background and Finder layout without launching Finder. The build pins the tool and its dependencies in `scripts/dmg-requirements.txt`. They are excluded from `Verge.app`.

---

## Simple Icons

- **Project**: [simple-icons/simple-icons](https://github.com/simple-icons/simple-icons)
- **License**: Creative Commons Zero v1.0 Universal (`CC0-1.0`)
- **Usage in Verge**: Official vector brand marks for built-in connectivity test sites (`assets/icons/sites/`: `apple.svg`, `claude.svg`, `cloudflare.svg`, `github.svg`, `google.svg`, `meta.svg`, `openai.svg`, `youtube.svg`).
