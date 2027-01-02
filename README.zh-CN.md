<div align="center">

<a href="https://useverge.app/">
  <img src="site/public/app-icon.png" width="112" height="112" alt="Verge 官网">
</a>

# Verge

**在一个原生桌面应用里管理代理、测试路由、调试网络请求。**

基于 Rust、GPUI 与 Mihomo 构建，支持浅色 / 深色主题与中英双语。

[官网](https://useverge.app/) · [使用文档](https://useverge.app/docs/) · [下载发布版](https://github.com/zzzgydi/verge/releases) · [安全策略](SECURITY.md) · [English](README.md)

[![Platform](https://img.shields.io/badge/macOS-15%2B%20Apple%20Silicon-black?logo=apple)](https://github.com/zzzgydi/verge/releases)
[![Cross-Platform](https://img.shields.io/badge/Linux%20%7C%20Windows-x64%20%7C%20ARM64-4b5563)](https://github.com/zzzgydi/verge/releases)
[![Core](https://img.shields.io/badge/Mihomo-1.19.36-6366f1)](assets/mihomo/manifest.json)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/overview-dark.webp">
  <img src="site/public/overview-light.webp" width="960" alt="Verge 概览页，展示示例流量曲线、主节点延迟、活跃连接和代理组">
</picture>

</div>

---

## 核心特性

- **原生 Rust + GPUI** — 窗口和守护进程分开运行。在 macOS 上关闭窗口后，代理仍可通过菜单栏管理。
- **配置与节点池** — 导入本地 YAML 或远程订阅，也可以从节点池选择节点，组装代理组、链式代理和分流规则。
- **处理链与脚本** — 独立启停全局和单配置处理链，按顺序应用 YAML 覆写、规则和沙箱 JavaScript。订阅刷新后保留自定义步骤。
- **系统代理与 TUN** — 管理系统代理、PAC 和绕过规则。使用 TUN 接管流量时，Verge 会单独请求安装特权 Helper。
- **实时观测与网络测试** — 内置实时流量概览、节点测速、规则检索、连接管理与分离日志，以及独立测试页，支持直连 / 代理 IPv4 & IPv6 检测、站点测速与路由探测。
- **MitM 抓包与改写** — 内置按需启动的 [`verge-tapd`](https://github.com/zzzgydi/verge-tap) 抓包内核，实时查看 HTTP / HTTPS、SSE 与 WebSocket 流量，支持 Whistle 风格改写 / 断点规则与局域网扫码安装 CA 证书。
- **Tailscale 与自动化** — 原生接入 Mihomo Tailscale 组网（MagicDNS、子网分流、出口节点、TailRemote），配套本地网络诊断、智能故障转移与 Wi-Fi 场景自动切换。
- **本地 MCP 服务** — 让授权的 AI 客户端检查代理、配置和抓包记录。服务默认关闭，启用后仅监听本机回环地址，默认只读。支持 OAuth 2.1 和 Bearer 令牌，写入需单独授权。

---

## 安装指南

当前 Windows 版本尚未使用 Authenticode 签名。安装前请阅读[代码签名政策（Code signing policy）](docs/code-signing.zh-CN.md)和[桌面客户端隐私政策](docs/desktop-privacy.zh-CN.md)。

### macOS（主力支持 — Apple Silicon，macOS 15+）

前往 [GitHub Releases](https://github.com/zzzgydi/verge/releases) 下载 `Verge-macos-arm64.dmg`，将 **Verge.app** 拖入 `/Applications` 后启动。

> 如需自行编译，请参见[从源码构建](https://useverge.app/docs/build/)（`make release`）。

<details>
<summary><strong>macOS Gatekeeper 提示（未公证 / 本地构建版本）</strong></summary>

若 macOS 提示无法验证开发者，请先确认 DMG 来自本仓库的发布页，并核对 SHA-256 校验值。确认可信后，可参考 [Apple 的单应用放行说明](https://support.apple.com/zh-cn/102445)。若提示应用已损坏或含恶意软件，请勿打开。

</details>

### Windows 和 Linux

从 [GitHub Releases](https://github.com/zzzgydi/verge/releases) 选择适合处理器的版本。Intel 和 AMD 电脑选 `x86_64`，ARM64 设备选 `arm64`。

- **Windows** — 运行对应的 `-setup.exe` 安装到当前用户，或完整解压 ZIP，运行 `verge-gpui.exe`。
- **Linux** — 完整解压 `.tar.gz`，运行 `./verge-gpui`。0.2.x 的官方归档包以 Ubuntu 24.04（glibc 2.39）为构建基线。也可选择发布页提供的发行版安装包或 AppImage。
- **NixOS 与 Home Manager** — 运行 `nix run github:zzzgydi/verge`，或使用 flake 模块。参见 [NixOS 使用说明](docs/nixos.zh-CN.md)。

便携版请保留解压后的完整目录。更多信息见[桌面端打包说明](packaging/README.md)。

---

## 文档导航

| 文档 | 内容说明 |
| --- | --- |
| [使用指南](https://useverge.app/docs/) | 导入配置、选择节点、检查分流规则和排查连接问题 |
| [架构与运行时详解](docs/architecture.md) | 双进程模型、六段配置编译管线、TUN Helper、可选 MitM 内核、Tailscale 细节、快捷键与数据目录 |
| [开发与构建指南](docs/development.md) | 开发环境要求、`make dev`、环境变量、多平台发布打包、签名与自更新校验、测试命令 |
| [本地 CLI 与 MCP Server](docs/cli-and-mcp.md) | CLI 命令、MCP 工具和权限、OAuth 2.1 与 Bearer 令牌接入方式 |
| [Profile 处理脚本](docs/profile-scripts.md) | Boa 沙箱 JavaScript 配置改写语法、示例与安全限制 |
| [智能优化与网络诊断](docs/intelligent-optimization.md) | Network Doctor、确认式故障转移与 Wi-Fi 自动化场景 |
| [设计与界面规范](DESIGN.md) | 视觉规范与布局约定（[GPUI Kit](docs/gpui-kit.md) · [UI Guidelines](docs/ui-guidelines.md)） |
| [Agent Skill](skills/verge-mcp/SKILL.md) | 开箱即用的 AI 助手 MCP 操作规范 |

---

## 安全策略、开源致谢与许可证

- **安全策略**：[SECURITY.md](SECURITY.md)
- **第三方致谢**：[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
- **许可证**：[GPL-3.0-or-later](LICENSE)
