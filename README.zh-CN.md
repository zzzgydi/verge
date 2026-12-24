# Verge

[English](README.md)

**Verge** 是一款使用 Rust、**GPUI Kit 1.1.0**（官方 `gpui 0.3.0`）与 **Mihomo** 构建的 macOS 原生代理客户端。它将 7 页全站满铺发丝线原生界面、常驻菜单栏守护进程、权限受限的特权 TUN Helper、沙箱 JavaScript 配置脚本，以及内置本地 **Streamable HTTP + OAuth 2.1 MCP Server** 融为一体，兼顾日常网络控制与 AI 协同自动化。

> **支持平台**：macOS 15+（Apple Silicon `arm64`），使用 Rust `1.100+` 构建。

---

## 核心特性

- **7 页原生 macOS 满铺发丝线 UI**：基于 **GPUI Kit 1.1.0** 与官方 **`gpui 0.3.0`**，统一 `1px` 发丝线布局覆盖 **概览、代理、配置、规则、连接、日志、设置**（快捷键 `Command-1`–`Command-7`、`Command-,`）；支持浅色 / 深色主题、Kubai Line 单色微动效图标、中英双语与菜单栏常驻守护进程（关闭窗口不中断代理）。
- **内置本地 Streamable HTTP + OAuth 2.1 MCP Server**：仅监听本机回环地址（`http://127.0.0.1:31415/mcp`），暴露 **43 个工具**（21 读 + 22 写）、**4 个资源**与 **6 个 Prompt**；支持 **Cursor、Claude Code、Codex、Orca** 免配 OAuth 2.1（PKCE `S256` + DCR + CIMD + Verge 桌面原生审批弹窗）与可选静态 Bearer Token。详见 [本地 CLI 与 MCP Server](docs/cli-and-mcp.md) 及内置 [Agent Skill](skills/verge-mcp/SKILL.md)。
- **沙箱 JS Profile / Global 处理脚本**：通过 `function main(config, profileName, context)` 对单个配置或全局配置做无侵入式编程改写，运行于隔离的 Boa 0.22 工作进程，支持实时 diff 预览与 `mihomo -t` 校验。详见 [Profile 脚本指南](docs/profile-scripts.md)。
- **Tailscale（`tsnet`）路由集成**：内置 Mihomo Tailscale 出站支持，提供浏览器授权登录、MagicDNS（`+.ts.net`）、获批子网 CIDR 分流、可选出口节点及 **TailRemote** 远程桌面快捷入口。
- **悬浮网络诊断、智能故障转移与 Wi-Fi 场景自动化**：概览页统一 **网络诊断** 浮层提供确定性本地检查、双目标主动探测与确认后节点恢复；**设置 → 自动化** 支持自动故障转移（带一键回滚）与基于 Wi-Fi / 网络环境的场景规则自动切换。详见 [智能优化与网络诊断](docs/intelligent-optimization.md)。
- **一键复制代理环境变量**：快速复制终端可直接执行的代理导出命令（`http_proxy` / `https_proxy` / `all_proxy`）。
- **配置管理、Merge 与独立网络覆写**：支持本地 YAML 与远程订阅（自定义 User-Agent、定时更新）、全局 Merge 规则、合并结果预览、原子写入、健康检查与失败回滚，以及独立于订阅 YAML 之外的持久化网络覆写（局域网共享、IPv6、统一延迟、日志级别、混合端口、DNS、外部控制器）。
- **系统代理、TUN 与应用更新**：管理 macOS HTTP / HTTPS / SOCKS / PAC / bypass（含恢复记录与代理守卫），通过版本化特权 helper（`verge-helper`）管理 TUN 生命周期，支持 SHA-256 校验的 Mihomo 更新与同源签名校验的应用内自更新。

---

## MCP 快速接入

在 **Verge → 设置 → MCP** 中开启本地服务（默认绑定 `127.0.0.1:31415`），然后在任意支持 OAuth 的 MCP 客户端中加入 **3 行配置，免填 Token**：

```toml
# Codex (~/.codex/config.toml)
[mcp_servers.verge]
url = "http://127.0.0.1:31415/mcp"
```

客户端首次连接时，Verge 桌面端会弹出原生授权确认框（默认仅开放只读模式；读写模式需在设置中主动开启，且所有读取自动脱敏、高风险写操作支持对话内二次确认，并内置最近 5 次变更的内存回滚环）。

- **Codex、Claude Code、Cursor、Orca、Browser MCP Inspector** 与本地 CLI（`verge-gpui cli`）完整说明：[docs/cli-and-mcp.md](docs/cli-and-mcp.md)
- 开箱即用的 AI 助手操作规范 Skill：[skills/verge-mcp/SKILL.md](skills/verge-mcp/SKILL.md)

---

## 安装与 macOS Gatekeeper / 签名说明

### 从 Release 安装

1. 前往 [GitHub Releases](https://github.com/zzzgydi/verge/releases) 下载 `Verge-macos-arm64.dmg`（或本地运行 `make release` 构建）。
2. 打开 DMG 并将 **Verge.app** 拖入 `/Applications`。
3. 从“应用程序”中启动 **Verge**。

### macOS Gatekeeper 与代码签名

- **未公证 / Ad-hoc 签名构建**（本地构建或未配置 Apple 签名密钥的 Draft Release）：macOS Gatekeeper 会拦截从网络下载的未公证应用。将 **Verge.app** 拖入 `/Applications` 后，执行以下命令清除隔离属性即可打开：

  ```bash
  xattr -cr /Applications/Verge.app
  ```

- **Developer ID 签名与 Apple 公证**：本地构建（传入 `VERGE_CODESIGN_IDENTITY="Developer ID Application: ..."`）与 `.github/workflows/release.yml` 均支持完整的 Apple Developer ID 签名，并在配置 Apple Secrets 后自动完成 `xcrun notarytool` 公证与 `xcrun stapler` 装订。
- **应用内自更新**：更新器会校验 `Verge-macos-arm64.zip` 与 `Verge-macos-arm64.zip.sha256`，执行 `codesign --verify --deep --strict` 深度验签，并严格校验签名身份一致（Ad-hoc 构建仅能升级 Ad-hoc 构建，Developer ID 构建仅能升级同一签名身份的发布包）。

---

## 架构

Verge 用同一个可执行文件承载两种运行模式：

```text
Verge.app
  |
  +-- GUI 模式：GPUI Kit 窗口（7 页）与会话期界面状态
  |
  +-- --daemon：菜单栏、typed 命令分发、持久化、MCP Server、Mihomo 与系统集成
          |
          +-- Unix socket IPC <data_dir>/daemon.sock
          +-- 本地 Streamable HTTP MCP Server（127.0.0.1:31415/mcp，按需开启）
          +-- Mihomo sidecar（SHA-256 校验）
          +-- 管理 TUN 的特权 helper（verge-helper）
```

GUI 仅通过 `<data_dir>/daemon.sock` 发送类型明确的 IPC 请求，不直接调用 Mihomo 或 macOS 系统 API。守护进程持有长期状态、校验并执行命令、管理内核，并向界面推送批量实时遥测事件。

### Workspace 结构

| 路径 | 职责 |
| --- | --- |
| `apps/verge` | 主应用 crate：GPUI 界面、守护进程、IPC、本地 CLI 与 MCP Server、配置管线、Mihomo 控制器与 macOS 集成 |
| `apps/verge-helper` | 权限范围受限的 TUN 特权 helper |
| `crates/verge-helper-protocol` | `verge` 与 `verge-helper` 共用的版本化窄协议 |
| `assets/icons` | 应用图标和菜单栏图标 |
| `assets/branding` | 品牌视觉素材 |
| `assets/mihomo/manifest.json` | 固定的 Mihomo 版本与 SHA-256 摘要 |
| `skills/verge-mcp/SKILL.md` | 面向 MCP 兼容 AI 助手的 Agent Skill |

相关架构与界面规范：
- [DESIGN.md](DESIGN.md) — 视觉规范与 7 页布局模式
- [docs/gpui-kit.md](docs/gpui-kit.md) — GPUI Kit 1.1.0 与 `gpui 0.3.0` 接入细节
- [docs/ui-guidelines.md](docs/ui-guidelines.md) — 状态保留与几何布局约束

---

## 运行时配置与 TUN

**设置 → 网络** 将持久化网络覆写独立保存在 `<data_dir>/profiles/network-settings.yaml`，与订阅 YAML 解耦。启用、重载或切换配置时，守护进程按固定管线编译运行配置：

`原始 YAML → 全局 Merge → 全局 JS 脚本 → 单配置 JS 脚本 → 网络覆写 → 运行时控制器 / TUN`

编译结果会原子写入 `<data_dir>/profiles/runtime-config.yaml`，经 Mihomo 校验与健康检查通过后生效；校验或启动失败时自动回滚至上一个可用配置。

- **密钥与内部控制器**：在 macOS 上，可选的外部控制器密钥存放在 Keychain 中，包含敏感字段的运行时 YAML 仅限当前用户读写。Verge 通过私有目录中的内部 Unix socket（`<data_dir>/control/mihomo.sock`）与 Mihomo 通信，因此关闭外部 TCP 控制器不会导致 Verge 断连。
- **系统代理**：写入基于 [sysproxy-rs](https://github.com/zzzgydi/sysproxy-rs)，快照读取优先使用 SystemConfiguration（不可用时回退至 `networksetup`），内置恢复记录、失败回滚、写后校验与可选代理守卫。修改混合端口时仅同步更新由 Verge 管理的已开启系统代理端点。
- **TUN 模式**：由 `verge-helper` 创建并向非特权 Mihomo 进程租借 `utun` 文件描述符，待内核监听就绪后再配置路由与临时 DNS；租约关闭时清理网络状态，守护进程退出时由监护进程停止内核。TUN 要求开启 Mihomo DNS 并使用默认 `fake-ip-range: 198.18.0.1/16`；修改 IPv6 路由前请先关闭 TUN；应用重启后 TUN 默认关闭。

---

## 使用指南

1. 打开 **配置**（`Command-3`），导入本地 YAML 或填写远程订阅地址。
2. 启用配置，Verge 会校验并编译私有运行配置后再启动或重载 Mihomo。
3. 在 **概览**（`Command-1`）或菜单栏开启 **系统代理**，并切换 **Rule**、**Global** 或 **Direct** 模式。
4. 在 **代理**（`Command-2`）、**规则**（`Command-4`）、**连接**（`Command-5`）与 **日志**（`Command-6`）中查看与控制实时状态。
5. 点击 **概览** 顶栏或右侧健康轨的 **网络诊断**，运行本地健康检查、节点探测与确认后故障恢复。
6. 在 **设置**（`Command-7` / `Command-,`）中配置 **网络**、**Tailscale**、**自动化**（智能故障转移与 Wi-Fi 场景）、**MCP**、**更新** 与 **系统** 选项。

应用数据默认保存在 `~/Library/Application Support/Verge`，轮转日志位于 `logs/verge.log`（最多保留 3 份归档，单文件上限 2 MiB）。诊断导出会自动脱敏控制器密钥、订阅 URL、认证头与用户主目录路径。

### 接入 Tailscale

1. 启用配置并在 **概览** 选择 **规则（Rule）** 模式；打开 **设置 → Tailscale**，确认本机设备名后点击 **连接 Tailscale**。
2. 首次连接按提示在浏览器完成授权，返回 Verge 后自动复查并在内核上报后显示本机虚拟 IP。
3. 开启系统代理或 TUN 模式后，即可通过 Tailscale IP 或 `.ts.net` 域名访问获准设备（不走系统代理的应用或 UDP 流量建议开启 TUN）。

**高级设置** 可分别控制 IP 分流（`100.64.0.0/10`、`fd7a:115c:a1e0::/48`）、MagicDNS（开启 Mihomo DNS 时自动加入 `+.ts.net`）、获批子网 CIDR 与仅作用于 `Verge-Tailscale` 的可选出口节点 IPv4。页面下方另提供 **TailRemote（可选）** 远程桌面快捷入口（默认端口 `7443`）。该能力基于 [Mihomo 的 Tailscale 出站](https://wiki.metacubex.one/config/proxies/tailscale/)，请配合 [Tailscale Grants](https://tailscale.com/docs/features/access-control/grants/grants-explained) 与 [设备管理](https://login.tailscale.com/admin/machines) 控制访问权限。

---

## 开发与构建

### 环境要求

- **macOS 15+**（`.app` / `.dmg` 打包需 Apple Silicon）
- **Xcode Command Line Tools**
- **Rust `1.100+`**（根目录 `rust-toolchain.toml` 默认选择 `stable`，需安装 `rustfmt` 与 `clippy`）

```bash
xcode-select --install
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

### 启动开发版

```bash
git clone https://github.com/zzzgydi/verge.git
cd verge
make dev
```

`make dev` 会构建并启动 `dist/Verge Dev.app`（标识 `com.zzzgydi.verge.dev`），数据隔离保存在 `~/Library/Application Support/Verge Dev`，可与 `/Applications/Verge.app` 安全并行运行。开发版默认禁止修改宿主机系统代理、PAC、TUN、特权 helper、全局快捷键、开机启动与应用替换。

- `make dev-build` — 重新构建 `Verge Dev.app` 并停止旧 Dev 守护进程，不自动打开窗口。
- `make dev-stop` — 停止 Dev 守护进程、内核与窗口。
- `VERGE_DEV_PROFILE=release make dev` — 以 release 优化编译运行 Dev，仍保持 Dev 隔离身份。
- `make mihomo` / `make mihomo-check` / `make mihomo-upgrade` — 准备、检查或显式升级固定的 Mihomo manifest（`assets/mihomo/manifest.json`）。

### 环境变量

| 变量 | 用途 |
| --- | --- |
| `VERGE_DATA_DIR` | 自定义绝对路径数据目录（Dev 默认 `~/Library/Application Support/Verge Dev`，正式版默认 `~/Library/Application Support/Verge`） |
| `VERGE_DEV_PROFILE` | `make dev` 的编译档位：`dev`（默认）或 `release` |
| `VERGE_DIST_DIR` | `make release` 的绝对路径输出目录（默认 `<repo>/dist`） |
| `VERGE_MIHOMO_BIN` | 指定本地 Mihomo 可执行文件路径 |
| `VERGE_MIHOMO_CACHE_DIR` | 覆盖本地 Mihomo 缓存目录 |
| `VERGE_MIHOMO_MANIFEST` | 指定自定义的 sidecar manifest 路径 |
| `VERGE_CONTROLLER` | 指定回环 controller 地址 |
| `VERGE_SECRET` | 指定 controller secret |
| `VERGE_NETWORK_SERVICES` | 指定逗号分隔的 macOS 网络服务列表 |
| `VERGE_HELPER_SOCKET` | 指定特权 helper Unix socket 路径 |

### 构建正式发布包

```bash
make release
```

构建产物位于 `dist/`（或 `$VERGE_DIST_DIR`）：

- `Verge.app` — 内置 Mihomo 与 `verge-helper` 的独立应用包
- `Verge-macos-arm64.dmg` 与 `Verge-macos-arm64.dmg.sha256` — 拖拽安装包（本机图形会话使用 `create-dmg`，无头 CI 环境自动切换 `hdiutil`）
- `Verge-macos-arm64.zip` 与 `Verge-macos-arm64.zip.sha256` — 供应用内自动更新使用的归档包

指定 Developer ID 签名证书构建：

```bash
VERGE_CODESIGN_IDENTITY="Developer ID Application: Example (TEAMID)" make release
```

运行 `make release-size` 可查看各产物体积；运行 `make release-run` 可在终端构建并启动正式包。

### 测试

```bash
# 全量 Rust workspace 测试 + 严格 Clippy（-D warnings）
./scripts/check-rust-workspaces.sh

# Mihomo 发布脚本单元测试
python3 -m unittest scripts/test_mihomo_release.py

# 真实 Mihomo 契约测试（传入与 assets/mihomo/manifest.json 匹配的二进制）
MIHOMO_BIN=/absolute/path/to/mihomo cargo test -p verge --test mihomo_contract -- --ignored
MIHOMO_BIN=/absolute/path/to/mihomo cargo test -p verge --test mihomo_runtime_contract -- --ignored
```

---

## 安全策略、第三方致谢与许可证

- **安全策略**：安全边界与私有漏洞披露方式详见 [SECURITY.md](SECURITY.md)。
- **第三方开源致谢**：详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)（包含 Kubai Icons MIT 版权声明、Mihomo、GPUI / GPUI Kit、rmcp、Boa 与 sysproxy-rs）。
- **许可证**：[GNU General Public License v3.0 or later（`GPL-3.0-or-later`）](LICENSE)。
