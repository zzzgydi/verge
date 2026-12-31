<div align="center">

<a href="https://useverge.app/">
  <img src="site/public/app-icon.png" width="112" height="112" alt="Verge 官网">
</a>

# Verge

**在一个原生桌面应用里管理代理、测试路由、调试网络请求。**

基于 Rust、GPUI 与 Mihomo 构建，支持浅色 / 深色主题与中英双语。

[官网](https://useverge.app/) · [使用文档](https://useverge.app/docs/) · [下载发布版](https://github.com/zzzgydi/verge/releases) · [安全策略](SECURITY.md) · [English](README.md)

[![Platform](https://img.shields.io/badge/macOS-15%2B%20Apple%20Silicon-black?logo=apple)](https://github.com/zzzgydi/verge/releases)
[![Cross-Platform](https://img.shields.io/badge/Linux%20%7C%20Windows-Portable%20Builds-4b5563)](https://github.com/zzzgydi/verge/releases)
[![Core](https://img.shields.io/badge/Mihomo-1.19.36-6366f1)](assets/mihomo/manifest.json)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/overview-dark.webp">
  <img src="site/public/overview-light.webp" width="960" alt="Verge 概览页，展示示例流量曲线、主节点延迟、活跃连接和代理组">
</picture>

</div>

---

## 核心特性

- **原生 Rust + GPUI** — 告别 Electron 与 WebView；在 macOS 上支持窗口与后台守护进程分离，关闭主窗口后仍可常驻菜单栏运行。
- **配置管理与分层覆写** — 支持本地 YAML 与远程订阅，独立开关控制全局 Merge、单配置 Merge（原生支持 Clash / Mihomo YAML 及结构化规则）与沙箱 JS 脚本，校验通过再原子生效，失败自动回滚。
- **系统代理与 TUN 模式** — 管理 macOS HTTP / HTTPS / SOCKS / PAC / Bypass（含异常恢复与代理守卫），也可通过最小权限 Helper（`verge-helper`）开启接管全局流量的 TUN 模式。
- **实时观测与网络测试** — 内置实时流量概览、节点测速、规则检索、连接管理与分离日志，以及独立测试页，支持直连 / 代理 IPv4 & IPv6 检测、站点测速与路由探测。
- **MitM 抓包与改写** — 内置按需启动的 [`verge-tapd`](https://github.com/zzzgydi/verge-tap) 抓包内核，实时查看 HTTP / HTTPS、SSE 与 WebSocket 流量，支持 Whistle 风格改写 / 断点规则与局域网扫码安装 CA 证书。
- **Tailscale 与自动化** — 原生接入 Mihomo Tailscale 组网（MagicDNS、子网分流、出口节点、TailRemote），配套本地网络诊断、智能故障转移与 Wi-Fi 场景自动切换。
- **内置本地 MCP Server** — 仅监听回环地址的 OAuth 2.1 服务（55 个工具，覆盖代理管理与 MitM 抓包调试），内置 10 款 AI 客户端配置预设；默认关闭、启用后默认只读，自动脱敏配置凭据与抓包流量，并支持撤销最近 5 次可回滚的配置变更。

---

## 安装指南

当前 Windows 版本尚未使用 Authenticode 签名。安装前请阅读[代码签名政策（Code signing policy）](docs/code-signing.zh-CN.md)和[桌面客户端隐私政策](docs/desktop-privacy.zh-CN.md)。

### macOS（主力支持 — Apple Silicon，macOS 15+）

前往 [GitHub Releases](https://github.com/zzzgydi/verge/releases) 下载 `Verge-macos-arm64.dmg`，将 **Verge.app** 拖入 `/Applications` 后启动。

> 如需自行编译，请参见[从源码构建](https://useverge.app/docs/build/)（`make release`）。

<details>
<summary><strong>macOS Gatekeeper 提示（未公证 / 本地构建版本）</strong></summary>

若下载的是 Ad-hoc 签名或未公证的构建包，将 **Verge.app** 拖入 `/Applications` 后执行以下命令清除隔离属性即可打开：

```bash
xattr -cr /Applications/Verge.app
```

</details>

### Linux 与 Windows（便携版）

Windows ARM 设备选 `Verge-windows-arm64.zip`，Intel 或 AMD 设备选 `Verge-windows-x86_64.zip`，Linux x64 选 `Verge-linux-x86_64.tar.gz`。请完整解压，保留主程序旁的辅助程序与内核目录。当前主力支持平台为 macOS 15+（Apple Silicon），提供完整的原生托盘、Keychain、系统代理与特权 TUN Helper 集成。

---

## 文档导航

| 文档 | 内容说明 |
| --- | --- |
| [使用指南](https://useverge.app/docs/) | 导入配置、选择节点、检查分流规则和排查连接问题 |
| [架构与运行时详解](docs/architecture.md) | 双进程模型、六段配置编译管线、TUN Helper、可选 MitM 内核、Tailscale 细节、快捷键与数据目录 |
| [开发与构建指南](docs/development.md) | 开发环境要求、`make dev`、环境变量、多平台发布打包、签名与自更新校验、测试命令 |
| [本地 CLI 与 MCP Server](docs/cli-and-mcp.md) | 55 个 MCP 工具说明、10 款 AI 客户端 OAuth / Bearer 接入方式与 CLI 用法 |
| [Profile 处理脚本](docs/profile-scripts.md) | Boa 沙箱 JavaScript 配置改写语法、示例与安全限制 |
| [智能优化与网络诊断](docs/intelligent-optimization.md) | Network Doctor、确认式故障转移与 Wi-Fi 自动化场景 |
| [设计与界面规范](DESIGN.md) | 视觉规范与布局约定（[GPUI Kit](docs/gpui-kit.md) · [UI Guidelines](docs/ui-guidelines.md)） |
| [Agent Skill](skills/verge-mcp/SKILL.md) | 开箱即用的 AI 助手 MCP 操作规范 |

---

## 安全策略、开源致谢与许可证

- **安全策略**：[SECURITY.md](SECURITY.md)
- **第三方致谢**：[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
- **许可证**：[GPL-3.0-or-later](LICENSE)
