# CellUI Desktop 第三方代码

`cell-ui/desktop` 包含少量 vendored 上游补丁源码与开源矢量图标素材，许可证均允许闭源商业分发并保留原始版权声明。

## Vendored GPUI 补丁目录（`vendor/`）

| 本地位置 | 上游 | 许可证 | 用途 |
| --- | --- | --- | --- |
| `vendor/gpui-pre` | [zed-industries/zed](https://github.com/zed-industries/zed)（GPUI） | Apache-2.0 | 桌面窗口渲染内核、布局与合成管线本地补丁 |
| `vendor/gpui-pre-apple` | [zed-industries/zed](https://github.com/zed-industries/zed) | Apache-2.0 | Apple 平台 CoreText / Metal 桥接补丁 |
| `vendor/gpui-pre-macos` | [zed-industries/zed](https://github.com/zed-industries/zed) | Apache-2.0 | macOS 窗口拖区、毛玻璃与输入法适配补丁 |
| `vendor/gpui-pre-windows` | [zed-industries/zed](https://github.com/zed-industries/zed) | Apache-2.0 | Windows DirectWrite / 窗口框架适配补丁 |
| `vendor/gpui-pre-wgpu` | [zed-industries/zed](https://github.com/zed-industries/zed) | Apache-2.0 | Linux 图集取样收在本图块内 |

## 图标与品牌矢量

[Hugeicons Stroke Rounded](https://github.com/hugeicons/hugeicons) · Copyright (c) 2025 Hugeicons。
对照 iOS 署名预置：MIT 许可原文位于 `../../cell-clients/desktop/assets/licenses/Hugeicons-LICENSE.txt`，由 `cell-clients/desktop/xtask` 随 macOS `Contents/Resources/licenses/Hugeicons-LICENSE.txt` 与 Windows `licenses/Hugeicons-LICENSE.txt` 分发（Linux 打包尚未实现）。
iOS 已通过 `@iconify-json/hugeicons` 与 `cell-ui/icons/hugeicons.json` 生成界面字形；桌面端当前图标编译器仍读 `cell-ui/icons/cell-icons/` 与 `cell-ui/icons/media/`，切换时复用同一版权声明与原文。品牌标与平台标独立存放于 `cell-ui/icons/brand/` 与 `cell-ui/icons/cell-icons/`。

| 素材 | 上游 | 许可证 | 用途 |
| --- | --- | --- | --- |
| `icons/`（部分工具字形：`Bee`、`Fork`） | [Lucide / Lucide Lab](https://lucide.dev) | ISC | 16px 网格归一化的工作台与 Maker 语义图标 |
| `flags/` | [country-flag-icons](https://gitlab.com/catamphetamine/country-flag-icons) | MIT | 3:2 国家/地区旗帜 SVG（由 `../scripts/gen-flags.ts --desktop` 同步） |
| 社媒品牌矢量（经 `../icons/brand/social/` 内嵌） | Simple Icons / RemixIcon | CC0-1.0 / Apache-2.0 | 16 枚官方社媒平台单色 SVG |

## 字体

Google Sans Flex、Google Sans Code、Noto Sans SC、Noto Sans KR 均采用 SIL Open Font License 1.1（OFL-1.1），源资产与授权全文位于 `cell-ui/fonts/`，经 `foundation/typeface.rs` 以 `include_bytes!` 内嵌编译。

## 仅参考算法与公开参数的实现

- `effects/dust.rs`：删除粉尘粒子物理与运动参数参照开源公开论文与 `cell-ui/tokens/common.yaml` `dust` 段重写，全部为本仓独立 Rust/resvg 实现，不含 GPL 上游代码。
