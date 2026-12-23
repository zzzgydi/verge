# Verge

[English](README.md)

Verge 是使用 Rust、GPUI Kit 和 Mihomo 开发的 macOS 原生代理客户端，采用原生界面、常驻守护进程、类型明确的应用命令，以及权限范围受限的 helper。

> 开发状态：项目仍在重写阶段。GPUI 分支已经可以开发和测试，但发布构建目前只支持 macOS 15 及以上的 Apple Silicon 设备。

## 功能

- GPUI 原生界面，支持中文和英文。
- 菜单栏守护进程常驻；关闭窗口不会停止代理。
- 从本地 YAML 或远程订阅导入 Mihomo 配置，支持自定义 User-Agent 和定时更新。
- 支持 Merge 配置、合并结果预览、配置校验、原子写入、健康检查和失败回滚。
- 支持 Rule、Global、Direct 模式，以及代理组切换和延迟测试。
- 实时查看流量、内存、连接、规则、provider 和日志。
- [智能优化](docs/intelligent-optimization.md)：概览页一键检查、确认后切换并复测节点、可选后台巡检和 AI 分析；基础检查无需模型。
- 管理 macOS HTTP、HTTPS、SOCKS、PAC 和 bypass，并保存恢复记录。
- 通过版本化特权 helper 管理 TUN 生命周期。
- 支持开机启动、全局快捷键、系统通知、诊断导出、设置导入导出。
- 校验并更新 Mihomo，也可校验签名后更新应用本身。

## 架构

Verge 用同一个可执行文件承载两种模式：

```text
Verge.app
  |
  +-- GUI 模式：GPUI 窗口和临时界面状态
  |
  +-- --daemon：菜单栏、命令处理、持久化、Mihomo、系统集成
          |
          +-- Unix socket IPC <data_dir>/daemon.sock
          +-- Mihomo sidecar
          +-- 管理 TUN 的特权 helper
```

GUI 通过本机 Unix socket 发送 typed request，不直接调用 Mihomo 或 macOS 系统 API。守护进程持有长期状态，校验并执行命令，管理 Mihomo，再把批量实时事件发回 GUI。

workspace 包含主应用、特权 helper 及共用协议：

| 路径 | 职责 |
|---|---|
| `apps/verge` | 主应用 crate，包含 GPUI、守护进程、IPC、命令、Profile、Mihomo 和 macOS 集成 |
| `apps/verge-helper` | 管理 TUN 的特权 helper |
| `crates/verge-helper-protocol` | 主应用和特权 helper 共用的窄协议 |
| `assets/icons` | 应用图标和菜单栏图标 |
| `assets/branding` | 可复用的品牌素材 |
| `assets/mihomo/manifest.json` | 固定 Mihomo 版本和 SHA-256 |

主应用内部按 `apps/verge/src/` 下的 Rust module 划分职责。UI、守护进程、协议、应用编排、配置、Mihomo 和平台代码仍保持边界，但不再为每一层单独建立 Cargo package。

早期 React/Tauri/sing-box 实现和 Phase 0 spike 工程已经移除。

UI 依赖和 API 使用约定见 [GPUI Kit 接入说明](docs/gpui-kit.md)。

macOS 系统代理写入使用 [sysproxy-rs](https://github.com/zzzgydi/sysproxy-rs) 的 Git `main` 分支，实际提交记录在 `Cargo.lock` 中。状态通过 SystemConfiguration 读取最新快照，不可用时回退到 `networksetup`。窗口和托盘的开关事务在后台独占执行，正常关闭只恢复变化字段；恢复记录、失败回滚、写后校验和代理守卫保留，单次系统命令最多等待五秒。

点击托盘的系统代理开关后，图标和勾选立即更新，不显示“正在切换”。后台操作失败时恢复已确认的状态，并发送系统通知。TUN 开启时仍优先显示 TUN 图标。

菜单栏不在托盘图标旁添加操作进度文字，退出时也不例外；开发版保留固定的 `Dev` 标识。退出进度仅显示在菜单项和鼠标悬停提示中。

## TUN 状态

已接通 TUN 文件描述符：helper 创建设备，通过租约交给普通权限的 Mihomo；确认
内核成功启动该设备后，再添加路由和临时 DNS。连接释放时清理所属网络状态，
daemon 退出时由监护进程停止内核。真实系统的转发、DNS 和故障恢复仍待验收。

TUN 要求开启 Mihomo DNS，并使用默认 `fake-ip-range: 198.18.0.1/16`；修改
IPv6 路由前需先关闭 TUN。关闭 IPv6 时，IPv6 流量不由 TUN 接管，不能用它阻止
全部流量绕过代理。应用重启后 TUN 默认关闭。

## 环境要求

- 开发环境和应用包均要求 macOS 15 或更高版本，与当前 GPUI Kit 的要求一致。
- 当前 `.app` 打包流程要求 Apple Silicon。
- Xcode Command Line Tools。
- Rust `1.100.1`（或更新的 `stable`），并安装 `rustfmt` 和 `clippy`；仓库根目录的 `rust-toolchain.toml` 默认选择 `stable`，脚本会优先使用已安装的 `1.100.1` 或 `stable`（`>= 1.100`）。
- 真实契约测试需要与 manifest 匹配的 Mihomo arm64 二进制，可用 `make mihomo` 准备。

```bash
xcode-select --install
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

## 开发

克隆仓库并启动 GPUI 应用：

```bash
git clone git@github.com:zzzgydi/verge.git
cd verge
make dev
```

`make dev` 会构建并打开 `dist/Verge Dev.app`，应用标识为
`com.zzzgydi.verge.dev`，图标带 DEV 标记。数据保存在
`~/Library/Application Support/Verge Dev`，配置、日志、socket、锁和 Keychain
服务都与正式版分开。脚本自动准备固定版本的 Mihomo，校验 SHA-256 后放进 Dev
应用包；下载缓存位于 `.cache/mihomo/`。目前支持 Apple Silicon macOS。
Dev 和 Release 构建会检查 Mihomo 上游最新稳定版，有新版本时提示；网络检查失败不阻止打包。
构建不会悄悄改变固定版本，也不会替换正在运行或已安装的内核。

编译和签名校验成功后，脚本只退出旧 Dev daemon，再启动新版本；编译失败时保留
旧 Dev。`make dev-stop` 会停止开发版的后台、内核和窗口；`make dev-build` 替换
开发包并退出旧 Dev，但不打开新窗口。使用自定义 `VERGE_DATA_DIR` 时，停止命令
也要传入同一个值。测试性能可运行 `VERGE_DEV_PROFILE=release make dev`，优化
编译后仍是 Dev 身份。

开发版可以与 `/Applications/Verge.app` 同时运行。Dev 后台禁止修改系统代理和
PAC、开启 TUN、安装或卸载 helper、注册登录项和全局快捷键，以及替换应用；导入
Profile 或 Merge 也无法开启 TUN。日常开发可测试界面、规则、连接、配置和 AI，
系统网络接管功能需另行安排测试。端口由你手动错开，除了 mixed-port，还要检查
DNS、HTTP/SOCKS/redir/tproxy 和外部控制器等监听项。测试流量显式发往 Dev 的
代理端口；正式版的 TUN、系统 DNS 仍可能影响开发版的出站流量。

Dev 首次使用新数据目录，按需导入配置，不要整目录复制正式版数据或密钥引用。
Dev 会拒绝正式版默认数据目录及其父子路径，也会检查符号链接。

只准备 Mihomo，不启动应用：

```bash
make mihomo
```

检查上游稳定版，或显式更新固定版本与本地缓存：

```bash
make mihomo-check
make mihomo-upgrade
```

`mihomo-upgrade` 读取 GitHub 发布页上 Apple Silicon 资产的 SHA-256，校验下载的压缩包，
将压缩包与解压后的可执行文件摘要写入 `assets/mihomo/manifest.json`，并刷新
`.cache/mihomo/`。检查 manifest 差异后重新构建 Dev/Release，才会将新版本装入应用包。
此操作不替换运行中或已安装的内核；设置页的内核更新按钮也只更新到应用包固定的版本。

第一个 GUI 进程会用 `--daemon` 参数拉起同一个可执行文件，再通过本机 socket 连接守护进程。关闭窗口后，守护进程和菜单栏图标仍会运行；需要完全退出时，请从菜单栏选择“退出”。

开发时可以隔离数据目录，并指定本地 Mihomo：

```bash
VERGE_DATA_DIR=/tmp/verge-dev \
VERGE_MIHOMO_BIN=/absolute/path/to/mihomo \
make dev
```

常用开发环境变量：

| 变量 | 用途 |
|---|---|
| `VERGE_DATA_DIR` | 自定义绝对路径；Dev 默认 `~/Library/Application Support/Verge Dev`，正式版默认 `~/Library/Application Support/Verge` |
| `VERGE_DEV_PROFILE` | `dev`（默认）或 `release` 优化编译，均保留 Dev 身份 |
| `VERGE_DIST_DIR` | `make release` 的绝对路径输出目录；默认使用仓库的 `dist/` |
| `VERGE_MIHOMO_BIN` | 指定 Mihomo 可执行文件 |
| `VERGE_MIHOMO_CACHE_DIR` | 覆盖 `make dev` 使用的仓库 Mihomo 缓存目录 |
| `VERGE_MIHOMO_MANIFEST` | 指定 sidecar manifest |
| `VERGE_CONTROLLER` | 指定回环 controller 地址 |
| `VERGE_SECRET` | 指定 controller secret |
| `VERGE_NETWORK_SERVICES` | 指定逗号分隔的 macOS 网络服务 |
| `VERGE_HELPER_SOCKET` | 指定特权 helper socket |

这些变量只用于开发和测试。不要把真实密钥写进 shell 历史、提交文件或问题报告。

## 构建 macOS 应用

本机 Release 应用、拖拽安装 DMG 和自动更新 ZIP 可一键生成：

```bash
make release
```

命令会自动准备并校验固定版本的 Mihomo，使用 Rust `1.100.1+` 和
`--release --locked` 构建主程序及 helper，移除包内 Rust 二进制的局部符号，
再签名应用。Cargo 原始产物保留，方便性能分析。Mihomo 保留上游签名和固定
SHA-256；helper 的摘要在签名完成后生成。

产物：

- `dist/Verge.app`：包含 Mihomo 和 TUN helper 的独立应用。
- `dist/Verge-macos-arm64.dmg`：拖拽安装包。
- `dist/Verge-macos-arm64.dmg.sha256`：DMG 摘要。
- `dist/Verge-macos-arm64.zip`：供自动更新使用的应用压缩包。
- `dist/Verge-macos-arm64.zip.sha256`：压缩包摘要。

打开 DMG，将 Verge 拖到 Applications，然后从“应用程序”启动。
`make release` 只生成产物，不安装、启动或退出应用。日常使用安装后的版本，
不要长期从 `dist` 运行；下次构建会替换这个目录中的应用包。
如果只想构建隔离产物，可用 `VERGE_DIST_DIR=/tmp/verge-release make release`，
不会替换仓库 `dist/Verge.app`。

DMG 脚本自动下载并校验固定版本的 `create-dmg` v1.3.0，缓存在 `.cache/`。
Finder 布局需要 macOS 图形会话，并允许执行命令的终端控制 Finder。ZIP 继续
用于应用自动更新。之后可用 `make release-size` 查看各产物体积，无需重新构建。

```bash
open dist/Verge-macos-arm64.dmg
```

在终端中构建并启动包内程序：

```bash
make release-run
# 使用独立数据目录测试：
VERGE_DATA_DIR=/tmp/verge-release-test make release-run
```

`make release-run` 使用正式版身份和数据目录。测试 `dist` 中的正式包前，先从
菜单栏退出已有正式 daemon；仅关闭窗口不会结束后台。同时开发或测试性能时，
使用 `make dev` 或 `VERGE_DEV_PROFILE=release make dev`。
`make release-run` 在 GUI 退出后返回终端，daemon 仍需通过菜单栏“退出”结束。

对比运行内存时，应使用相同配置、页面、流量和观察时长。在“活动监视器”中同时
观察两个 `verge-gpui` 进程（GUI 和 daemon）及其 `mihomo` 子进程。文件体积和
运行内存是不同指标，Release 文件变小不代表内存会同比下降。

仍可指定 Mihomo 路径和签名证书：

```bash
VERGE_MIHOMO_BIN=/absolute/path/to/mihomo \
VERGE_CODESIGN_IDENTITY="Developer ID Application: Example (TEAMID)" \
make release
```

默认使用供本机测试的 ad-hoc 签名，并执行 `codesign --verify --deep --strict`
验证应用包。脚本不负责公证或发布。只给外层应用签 Developer ID 还不足以完成
公证：重新签名 Mihomo 会改变固定摘要，需要同时调整构建和运行时校验。

## 测试

运行仓库检查：

```bash
./scripts/check-rust-workspaces.sh
```

检查脚本会测试统一的 Rust workspace，并对全部 target 执行 `clippy -D warnings`。

真实 Mihomo 契约测试默认忽略：

```bash
MIHOMO_BIN=/absolute/path/to/mihomo \
  cargo test -p verge --test mihomo_contract -- --ignored

MIHOMO_BIN=/absolute/path/to/mihomo \
  cargo test -p verge --test mihomo_runtime_contract -- --ignored
```

传入的二进制必须符合 `assets/mihomo/manifest.json` 中记录的摘要。

## 使用

1. 从 DMG 安装 Verge，再从“应用程序”启动。开发时使用 `make dev`，系统网络仍由正式版管理。
2. 打开“配置”，粘贴本地 YAML 内容或填写远程订阅地址。
3. 启用配置。Verge 会先校验并生成私有运行配置，再启动或重载 Mihomo。
4. 在“概览”或菜单栏打开系统代理，并选择 Rule、Global 或 Direct 模式。
5. 在“代理”“规则”“连接”和“日志”中查看实时状态。
6. 在“设置”中管理 TUN、DNS、IPv6、SOCKS/PAC/bypass、开机启动、快捷键、更新和诊断。

Verge 会记住这台 Mac 上的系统代理开关。退出时恢复原来的系统设置，下次启动待内核健康检查通过后重新开启；手动关闭后，后续启动也保持关闭。Dev 不会恢复系统代理。

安装或卸载特权 helper、开启 TUN 和替换应用都会修改系统状态。Verge 会先请求确认，macOS 也可能要求管理员授权。

应用数据默认保存在 `~/Library/Application Support/Verge`。日志位于该目录下的 `logs/verge.log`，另保留 3 份轮转文件，每份最多 2 MiB。GUI 与 daemon 通过文件锁协调轮转。诊断导出会遮盖 controller secret、订阅 URL、认证头和用户主目录。

### 接入 Tailscale

1. 启用配置，在「概览」选择规则模式。打开「设置 → Tailscale」，确认本机名称，点击「连接 Tailscale」。无需填写目标设备。
2. 首次连接时在浏览器授权，返回 Verge 后自动复查。若网络要求管理员批准，请等待批准后再检查。登录状态来自内核，只有内核上报本机虚拟 IP 时才会显示地址。
3. 开启系统代理或 TUN 模式后，即可通过 Tailscale IP 或完整的 `.ts.net` 域名访问获准的设备。仅使用系统代理时，未使用该代理的应用和 UDP 流量可能无法接入。

「高级设置」可分别开关 IP 分流和 MagicDNS。默认 IP 范围为 `100.64.0.0/10` 和 `fd7a:115c:a1e0::/48`。与现有网络冲突时可关闭 IP 分流。Mihomo DNS 已启用时，Verge 加入 `+.ts.net` 解析策略。需要访问获批子网时，填写用逗号分隔的 CIDR。出口节点可填 Tailscale IPv4，仅作用于交给 `Verge-Tailscale` 的流量。访问公网仍沿用原规则。点击上方连接按钮保存更改。

此功能使用 [Mihomo 的 Tailscale 出站](https://wiki.metacubex.one/config/proxies/tailscale/)。只在获准设备上使用，并通过 [Tailscale Grants](https://tailscale.com/docs/features/access-control/grants/grants-explained) 限制访问。关闭分流会保留本机身份。撤权时请在 [设备列表](https://login.tailscale.com/admin/machines) 移除本机，重新授权时再连接。请勿分享登录链接或内核状态目录。

**TailRemote（可选）** 在页面下方单独提供快捷入口。粘贴完整设备域名或 HTTPS 地址即可打开远程桌面，默认端口为 `7443`。若能打开网页但无画面，请检查 [TUN 条件](#tun-状态)、IP 分流和 WebRTC 的 UDP 权限。

## AI 助手

在 **设置 → AI 助手** 填写 Base URL（包含接口前缀，例如 `/v1`）、模型和 API Key。点击“保存”只保存设置；点击“测试连接”会先保存修改，再向模型发起测试请求。模型配置和密钥统一保存在应用数据目录的 `settings.json` 的 `ai` 字段中，文件仅允许当前用户读写。更换服务地址需要重新填写密钥或清除旧密钥。本地 loopback 服务可以使用 HTTP。设置导出不包含 AI 密钥。

AI 不再限制工具轮次或整次提问的处理时间，由模型结束回答，也可以点击“停止”。建立连接仍有 10 秒超时，上下文、响应大小和工具权限限制保持不变。旧配置中的超时、轮次字段会被忽略，下次保存 AI 设置时移除，不清除密钥。升级后需要完整退出并重新打开 Verge，确保窗口和后台使用相同协议。

服务通过 `reasoning_content` 或 `reasoning` 返回的思考内容会单独流式展示，思考时展开，正文出现后自动收起，也可手动重新展开。服务没有返回这些字段时不显示思考区。思考内容保留在当前内存会话中，不随正文复制，也不作为下一次提问的历史发送。

空白对话的推荐入口可直接发起网络诊断、优化建议或配置检查，不会覆盖已有草稿。“一键优化”先检查再生成建议，修改配置仍需单独确认。设置页的“自定义提示词（System Prompt）”用于追加回答风格、诊断偏好和环境信息，对对话及网络报告分析生效，测试连接不使用。留空使用默认行为；“恢复默认”清空草稿，保存后生效。提示词保存在本机并随请求发送给模型，请勿填写密钥；工具权限和操作确认由应用继续执行。

发送问题会采集有上限的运行状态、代理组、规则类型、连接数量和错误数量，回答可以引用本轮依据。排查时可按需读取最多 20 条当前连接（应用、域名、命中规则和出站链）、查询 A/AAAA/CNAME、查看 DNS 与规则订阅概况、读取最多 20 条过滤后的近期日志，以及检查 TUN、系统服务和设备连接。完整配置和凭据不会发送；日志会过滤含凭据的行、URL 和用户目录。推理在独立后台任务中执行，可停止；关闭窗口或 IPC 断线会取消，已生成内容保留在 daemon 内存中，完整退出后清除。点击对话页顶部的信息按钮，可查看发送的数据与操作范围。

助手可每轮测速最多 6 个节点、解释静态域名规则、运行 Mihomo 配置校验，并生成节点、模式或全局 Merge 建议。Merge 复用现有编译器和脚本，在隔离副本中预览，支持添加域名规则及修改 IPv6、统一延迟和日志级别。界面展示具体修改、影响范围和恢复方式，经两次点击确认后执行。确认五分钟内有效、只可使用一次；相关状态变化后须重新预览。应用后核验实际结果，失败时尝试恢复并显示结果。本地审计最多保留 64 条确认及结果记录。系统代理、TUN 开关和 DNS 修改也通过确认卡片执行。助手还可查看和增删 bypass、恢复默认绕过列表、切换默认列表与 PAC 模式，以及调整代理守卫开关和检查间隔。这些设置与设置页共用存储：Verge 已开启系统代理时立即应用，否则只保存，不会自动开启。bypass 只影响手动系统代理，PAC 仍按已有脚本分流，TUN 规则不变；模型不能修改 PAC 脚本。系统代理开关会保存下次启动时的状态，TUN 只改变当前运行状态。DNS 建议会校验所有配置，支持开关、IPv6、解析模式、nameserver 和 fallback；其他字段保持原样，发现额外影响时拒绝应用。修改 DNS 前需关闭 TUN。模型不能代替用户确认，也不能安装 helper 或执行更新。规则集内容不会展开；已有连接能证明当时的路由结果，不能保证新连接走相同路径。

本地模拟 Provider 和固定 Mihomo 已覆盖这些流程。真实 Provider 连接测试曾通过，完整诊断会话与建议质量仍待验收。

## 平台状态

领域层和应用层已经通过 adapter 隔离平台 API，但当前可发布实现仍以 macOS 为先。Windows、Linux 和 Intel macOS 暂无安装包。AI 助手已支持兼容 OpenAI Chat Completions 的流式诊断，以及经单独确认的节点、模式、Merge、DNS、系统代理和 TUN 建议。TUN 描述符接入已实现，真实系统的转发、DNS、恢复与日用验收仍未完成。

## 许可证

[GNU General Public License v3.0](LICENSE)
