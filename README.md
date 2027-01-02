<div align="center">

<a href="https://useverge.app/en/">
  <img src="site/public/app-icon.png" width="112" height="112" alt="Verge website">
</a>

# Verge

**Manage proxies, test routes, and inspect HTTP traffic in one native desktop app.**

Built with Rust, GPUI, and Mihomo — with Light & Dark themes and English & Simplified Chinese support.

[Website](https://useverge.app/en/) · [Documentation](https://useverge.app/en/docs/) · [Releases](https://github.com/zzzgydi/verge/releases) · [Security](SECURITY.md) · [简体中文](README.zh-CN.md)

[![Platform](https://img.shields.io/badge/macOS-15%2B%20Apple%20Silicon-black?logo=apple)](https://github.com/zzzgydi/verge/releases)
[![Cross-Platform](https://img.shields.io/badge/Linux%20%7C%20Windows-x64%20%7C%20ARM64-4b5563)](https://github.com/zzzgydi/verge/releases)
[![Core](https://img.shields.io/badge/Mihomo-1.19.36-6366f1)](assets/mihomo/manifest.json)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/overview-dark.webp">
  <img src="site/public/overview-light.webp" width="960" alt="Verge dashboard showing sample network traffic, node latency, active connections, and proxy groups">
</picture>

</div>

---

## Features

- **Native Rust & GPUI** — The window and daemon run separately. On macOS, you can close the window and manage the proxy from the menu bar.
- **Profiles & Node Pool** — Import a local YAML file or a remote subscription, or use nodes from the pool to compose proxy groups, chains and routing rules.
- **Pipelines & Scripts** — Apply YAML overrides, rules and sandboxed JavaScript in order. Global and per-profile pipelines have independent switches and survive subscription refreshes.
- **System Proxy & TUN** — Manage system proxies, PAC and bypass rules. TUN mode uses a privileged helper that requires separate installation approval.
- **Live Visibility & Network Test** — Track live traffic, proxy latencies, rules, connections, and logs, plus a dedicated Test page for Direct vs. Proxy IPv4/IPv6 checks, site probes, and Route Probe.
- **MitM Capture & Rewrite** — Use the bundled [`verge-tapd`](https://github.com/zzzgydi/verge-tap) capture engine to inspect live HTTP/HTTPS, SSE, and WebSocket traffic, write Whistle-style rewrite/breakpoint rules, and install CA certificates on LAN devices via QR code.
- **Tailscale & Automation** — Connect to your Tailscale network directly through Mihomo (MagicDNS, subnet routing, exit node, and TailRemote), alongside local Network Diagnostics, Smart Failover, and Wi-Fi scenes.
- **Local MCP Server** — Let authorized AI clients inspect proxies, profiles and captured traffic. The server is off by default. When enabled, it listens on loopback, supports OAuth 2.1 and bearer tokens, and requires separate approval for write access.

---

## Installation

Windows builds currently ship without Authenticode signatures. Before installing, read the [Code signing policy](docs/code-signing.md) and [Desktop privacy policy](docs/desktop-privacy.md).

### macOS (Primary — Apple Silicon, macOS 15+)

Download `Verge-macos-arm64.dmg` from [GitHub Releases](https://github.com/zzzgydi/verge/releases), drag **Verge.app** into `/Applications`, and launch it.

> To build Verge yourself, see [Build from Source](https://useverge.app/en/docs/build/) (`make release`).

<details>
<summary><strong>macOS Gatekeeper notice (for unnotarized / local builds)</strong></summary>

If macOS cannot verify the developer, confirm that the DMG came from this repository and verify its SHA-256 checksum. For a trusted copy, follow [Apple’s instructions for opening a specific app](https://support.apple.com/en-us/102445). If macOS reports damage or malware, do not open the app.

</details>

### Windows & Linux

On [GitHub Releases](https://github.com/zzzgydi/verge/releases), choose `x86_64` for Intel or AMD PCs and `arm64` for ARM64 devices.

- **Windows** — Run the matching `-setup.exe` for a per-user installation, or extract the ZIP and launch `verge-gpui.exe`.
- **Linux** — Extract the `.tar.gz` and run `./verge-gpui`. Official 0.2.x archives target Ubuntu 24.04 (glibc 2.39). Distribution packages and AppImage may also be available on the release page.
- **NixOS and Home Manager** — Run `nix run github:zzzgydi/verge`, or use the flake modules. See [Verge on NixOS](docs/nixos.md).

Keep the full directory together when using a portable archive. See [desktop packaging](packaging/README.md) for details.

---

## Documentation

| Guide | What's inside |
| --- | --- |
| [User Guide](https://useverge.app/en/docs/) | Import a profile, choose a proxy, check routing rules, and troubleshoot connections |
| [Architecture & Runtime](docs/architecture.md) | Dual-process model, 6-stage config pipeline, TUN helper, optional MitM engine, Tailscale details, shortcuts & data paths |
| [Development & Building](docs/development.md) | Prerequisites, `make dev`, environment overrides, release packaging, signing & self-update verification, tests |
| [Local CLI & MCP Server](docs/cli-and-mcp.md) | CLI commands, MCP tools and permissions, OAuth 2.1 and bearer token setup |
| [Profile Scripts](docs/profile-scripts.md) | Sandboxed Boa JavaScript transforms, examples, and runtime limits |
| [Intelligent Optimization](docs/intelligent-optimization.md) | Network Diagnostics (Doctor), confirmed failover, and Wi-Fi scenes |
| [Design & UI](DESIGN.md) | Visual specification ([GPUI Kit](docs/gpui-kit.md) · [UI Guidelines](docs/ui-guidelines.md)) |
| [Agent Skill](skills/verge-mcp/SKILL.md) | Ready-to-use operational skill for MCP-compatible coding assistants |

---

## Security, Acknowledgments & License

- **Security Policy**: [SECURITY.md](SECURITY.md)
- **Third-Party Notices**: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
- **License**: [GPL-3.0-or-later](LICENSE)
