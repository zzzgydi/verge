---
title: 从源码构建
description: 在 macOS、Linux 或 Windows 上安装所需工具，从源码构建并打包 Verge。
---

## 获取源码

以下命令使用 [Verge v0.2.0](https://github.com/zzzgydi/verge/releases/tag/v0.2.0) 的源码。要构建当前开发版本，请把标签换成 `main`。

```bash
git clone --branch v0.2.0 https://github.com/zzzgydi/verge.git
cd verge
```

所有平台都需要 **Rust `1.100+`**（`stable` 工具链，包含 `rustfmt` 和 `clippy`）和 **Python 3**。构建脚本会自动下载对应平台的 `verge-mihomo` 和 `verge-tapd`，并校验 SHA-256。

## macOS（Apple Silicon 或 Intel，macOS 15+）

构建使用本机架构，文件名中的 `<arch>` 在 Apple 芯片上为 `arm64`，在 Intel 芯片上为 `x86_64`。需要 macOS 15 或更高版本、Xcode Command Line Tools、Rust `1.100+`、Python 3.11+（含 pip）和 `jq`。首次制作 DMG 会下载并校验固定版本的打包工具。

```bash
xcode-select --install
brew install jq python
rustup update stable
rustup component add --toolchain stable rustfmt clippy
```

在仓库根目录运行打包命令。

```bash
make release
```

产物默认写入 `dist/`，也可以用 `VERGE_DIST_DIR` 指定其他绝对路径。

- `Verge.app` 内置 Mihomo、Helper 和 Verge Tap，默认使用 ad hoc 签名。
- `Verge-macos-<arch>.dmg` 用于拖拽安装。打开后将应用拖入「应用程序」。
- `Verge-macos-<arch>.zip` 供应用内更新使用。DMG 和 ZIP 都有对应的 `.sha256` 文件。

只想调试界面时，可以用 `make dev` 启动数据独立的开发版。它不能更改系统代理、启用 TUN 或更新应用。结束调试时运行 `make dev-stop`。

## Linux（x86_64 和 ARM64）

在目标架构上使用原生 GNU/Linux Rust 工具链。官方包基于 Ubuntu 24.04，glibc 基线为 2.39。在更新的系统上自行构建，可能需要更高版本的 glibc。

在 Ubuntu 上运行以下命令。第一个脚本使用 `sudo` 安装编译工具、图形和音频开发库。

```bash
./scripts/install-linux-build-deps.sh
./scripts/build-linux-release.sh
```

`dist/` 中会生成 `Verge-linux-x86_64.tar.gz` 或 `Verge-linux-arm64.tar.gz` 和对应的 `.sha256` 文件。完整解压后运行 `./verge-gpui`。要安装到当前用户，运行 `./verge-gpui --install-for-user`，安装后可用 `~/.local/bin/verge cli status` 查询状态。

发布页还可能提供 deb、rpm、Arch 和 AppImage。各格式独立打包，实际可用格式以该版本的发布页为准。

## Windows（x86_64 和 ARM64）

安装 Rust MSVC 工具链、Visual Studio C++ 构建工具、Windows SDK、PowerShell 5.1+ 和 Python 3。构建 ARM64 版本时，请在 Visual Studio 构建工具中安装 **C++ Clang Compiler for Windows** 组件，并将包含 `clang.exe` 和 `clang-cl.exe` 的目录加入 `PATH`。安装 Inno Setup 6.3 或更高版本，将 `ISCC.exe` 的目录加入 `PATH`。

```powershell
.\scripts\build-windows-release.ps1
```

脚本默认按 Rust 主机架构构建。在 `dist/` 中找到对应的安装包和校验文件。文件名中的 `<arch>` 为 `x86_64` 或 `arm64`。

- `Verge-windows-<arch>-setup.exe` 安装到当前用户。
- `Verge-windows-<arch>.zip` 用于便携运行。保留随附目录，运行 `verge-gpui.exe`。

## 验证与更新

可用 `./scripts/check-rust-workspaces.sh` 运行工作区测试和 Clippy。发布包使用 `assets/mihomo/manifest.json` 和 `assets/tap/manifest.json` 中的固定内核版本。调试[抓包](/docs/capture/)时，可以在运行应用前设置 `VERGE_TAPD_PATH` 指向本地程序。

Verge 先验证更新清单的 ML-DSA-65 签名，再核对更新包的版本、大小和 SHA-256。自行构建时，如需启用应用内更新校验，请在编译前设置 `VERGE_UPDATE_MLDSA65_PUBLIC_KEY`。将发布方的 1952 字节原始公钥用标准 Base64 编码后填入该变量。构建应用无需签名私钥。

未嵌入有效公钥的应用无法在应用内验证或安装更新。可以从新标签重新构建，或从[下载区](/#get)安装正式版。
