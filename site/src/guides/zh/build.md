---
title: 从源码构建
description: 在 macOS、Linux 或 Windows 上安装所需工具，从源码构建并打包 Verge。
---

## 获取源码

先克隆公开仓库并进入项目根目录：

```bash
git clone https://github.com/zzzgydi/verge.git
cd verge
```

所有平台都需要 **Rust `1.100+`**（`stable` 工具链，包含 `rustfmt` 和 `clippy`）和 **Python 3**。构建脚本会自动下载对应平台的 `verge-mihomo` 和 `verge-tapd`，并校验 SHA-256。

## macOS（Apple Silicon，macOS 15+）

需要 Apple Silicon 芯片的 Mac、macOS 15 或更高版本、Xcode Command Line Tools、Rust `1.100+`、Python 3.11+（含 pip）和 `jq`。首次制作 DMG 会下载并校验固定版本的打包工具。

```bash
xcode-select --install
brew install jq python
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

在仓库根目录打包：

```bash
make release
```

完成后会在 `dist/`（可通过环境变量 `VERGE_DIST_DIR` 指定其他绝对路径）生成以下产物：

- `Verge.app`：完整桌面应用包，内置校验后的 `verge-mihomo`、`verge-helper` 和 `verge-tapd`。
- `Verge-macos-arm64.dmg` 与 `.sha256`：拖拽安装镜像及校验文件。本地和 CI 都使用 `assets/dmg/background.png`。
- `Verge-macos-arm64.zip` 与 `.sha256`：应用内自更新压缩包及校验文件。

将 `Verge.app` 拖到「应用程序」文件夹后启动。

只想调试界面时，可以用 `make dev` 启动数据独立的开发版。它不能更改系统代理、TUN 或自更新设置。结束调试时运行 `make dev-stop`。

## Linux（x86_64）

除 Rust `1.100+` 和 Python 3 外，还需要桌面图形与音频系统开发库（Debian / Ubuntu 示例）：

```bash
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  pkg-config cmake libasound2-dev libfreetype-dev libfontconfig1-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libvulkan-dev libssl-dev
```

```bash
./scripts/build-linux-release.sh
```

构建产物位于 `dist/`：

- `Verge-linux-x86_64.tar.gz` 与 `.sha256`：便携压缩包，内含 `verge-gpui`、`sidecar/verge-mihomo`、`bin/verge-tapd` 和 `helper/verge-helper`。

解压后保留压缩包里的目录结构，在解压目录运行 `./verge-gpui`。

## Windows（x86_64 / ARM64）

需要 Rust `1.100+`（`msvc` 工具链，需已安装 Visual Studio C++ 构建工具）、PowerShell 5.1+ 和 Python 3。

在 PowerShell 中运行：

```powershell
./scripts/build-windows-release.ps1
```

构建产物位于 `dist/`：

- `Verge-windows-x86_64.zip` 与 `.sha256`：便携压缩包，内含 `verge-gpui.exe`、`sidecar/verge-mihomo.exe`、`bin/verge-tapd.exe` 和 `helper/verge-helper.exe`（在 Windows ARM64 环境构建时产物为 `Verge-windows-arm64.zip`，两种架构分别提供校验文件）。

解压后保留同目录的组件，在 Windows 上运行 `verge-gpui.exe`。

## 抓包内核与验证

- **捆绑 `verge-tapd`**：构建时默认使用 `assets/tap/manifest.json` 固定的版本。测试本地内核时，可将 `VERGE_TAPD_PATH` 指向对应的可执行文件。用法见[流量抓包](/docs/capture/)。
- **运行本地检查**：改过源码后可以运行 `./scripts/check-rust-workspaces.sh` 执行测试和 Clippy 检查。
- **安装后开始使用**：打包完成后，回到 [快速开始](/docs/) 导入第一份配置并验证代理连通性。
