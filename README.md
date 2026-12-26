<div align="center">

# Verge

**Manage proxies, test routes, and inspect HTTP traffic in one native desktop app.**

Built with Rust, GPUI, and Mihomo — with Light & Dark themes and English & Simplified Chinese support.

[简体中文](README.zh-CN.md) · [Documentation](#documentation) · [Releases](https://github.com/zzzgydi/verge/releases) · [Security](SECURITY.md)

[![Platform](https://img.shields.io/badge/macOS-15%2B%20Apple%20Silicon-black?logo=apple)](https://github.com/zzzgydi/verge/releases)
[![Cross-Platform](https://img.shields.io/badge/Linux%20%7C%20Windows-Portable%20Builds-4b5563)](https://github.com/zzzgydi/verge/releases)
[![Core](https://img.shields.io/badge/Mihomo-1.19.36-6366f1)](assets/mihomo/manifest.json)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)

</div>

---

## Features

- **Native Rust & GPUI** — Built without Electron or WebView. On macOS, a background menu bar daemon keeps your proxy running even after you close the window.
- **Profiles & Layered Overrides** — Manage local YAML files and remote subscriptions with independently toggleable Global Merge, Profile Merge (native Clash/Mihomo YAML or structured rules), and sandboxed JS scripts, validated before applying with automatic rollback.
- **System Proxy & TUN Mode** — Manage macOS HTTP/HTTPS/SOCKS/PAC/bypass rules with crash recovery and a proxy guard, or enable full-device TUN mode via a least-privilege helper (`verge-helper`).
- **Live Visibility & Network Test** — Track live traffic, proxy latencies, rules, connections, and logs, plus a dedicated Test page for Direct vs. Proxy IPv4/IPv6 checks, site probes, and Route Probe.
- **MitM Capture & Rewrite** — Integrate the optional `verge-tapd` capture engine to inspect live HTTP/HTTPS, SSE, and WebSocket traffic, write Whistle-style rewrite/breakpoint rules, and install CA certificates on LAN devices via QR code.
- **Tailscale & Automation** — Connect to your Tailscale network directly through Mihomo (MagicDNS, subnet routing, exit node, and TailRemote), alongside local Network Diagnostics, Smart Failover, and Wi-Fi scenes.
- **Built-in Local MCP Server** — Loopback-only OAuth 2.1 server (55 tools across proxy management and MitM debugging) with setup presets for 10 AI clients. Disabled by default, Read-only until opted in, with automatic redaction of profile credentials and inspected HTTP flows plus undo for up to 5 recent reversible changes.

---

## Installation

### macOS (Primary — Apple Silicon, macOS 15+)

Download `Verge-macos-arm64.dmg` from [GitHub Releases](https://github.com/zzzgydi/verge/releases), drag **Verge.app** into `/Applications`, and launch it.

> If no prebuilt release is published yet—or if you want to build from source—see [Development & Building](docs/development.md) (`make release`).

<details>
<summary><strong>macOS Gatekeeper notice (for unnotarized / local builds)</strong></summary>

For ad-hoc signed or draft builds not notarized by Apple, clear the quarantine attribute after moving **Verge.app** into `/Applications`:

```bash
xattr -cr /Applications/Verge.app
```

</details>

### Linux & Windows (Portable Builds)

Portable `x86_64` archives (`Verge-linux-x86_64.tar.gz` and `Verge-windows-x86_64.zip`) bundling `verge-gpui` and pinned `verge-mihomo` are built by the release workflow (or locally via [Development & Building](docs/development.md)). macOS 15+ (Apple Silicon) is the primary supported platform with full native tray, Keychain, System Proxy, and TUN helper integration.

---

## Documentation

| Guide | What's inside |
| --- | --- |
| [Architecture & Runtime](docs/architecture.md) | Dual-process model, 6-stage config pipeline, TUN helper, optional MitM engine, Tailscale details, shortcuts & data paths |
| [Development & Building](docs/development.md) | Prerequisites, `make dev`, environment overrides, release packaging, signing & self-update verification, tests |
| [Local CLI & MCP Server](docs/cli-and-mcp.md) | All 55 MCP tools, OAuth 2.1 / Bearer token setup for 10 AI clients, local CLI reference |
| [Profile Scripts](docs/profile-scripts.md) | Sandboxed Boa JavaScript transforms, examples, and runtime limits |
| [Intelligent Optimization](docs/intelligent-optimization.md) | Network Diagnostics (Doctor), confirmed failover, and Wi-Fi scenes |
| [Design & UI](DESIGN.md) | Visual specification ([GPUI Kit](docs/gpui-kit.md) · [UI Guidelines](docs/ui-guidelines.md)) |
| [Agent Skill](skills/verge-mcp/SKILL.md) | Ready-to-use operational skill for MCP-compatible coding assistants |

---

## Security, Acknowledgments & License

- **Security Policy**: [SECURITY.md](SECURITY.md)
- **Third-Party Notices**: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
- **License**: [GPL-3.0-or-later](LICENSE)
