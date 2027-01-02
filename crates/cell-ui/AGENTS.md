# cell-ui/desktop/
> L2 | 父级: [cell-ui](../AGENTS.md)

Cell 设计系统桌面端 Rust GPUI 组件库 `cell-ui`，供 `cell-clients/desktop/` 经路径依赖使用，大端版式基准源。方法速查见 `../UI_METHODS.md`。
内部严格单向六层分层：`foundation → geometry → primitives → effects → components → chat / viewer`，公开 API 统一在 `src/lib.rs` 导出。

## 成员清单
Cargo.toml: `cell-ui` crate 清单，声明 `cell-ui-fx`、GPUI、resvg 与 image 等路径/工作区依赖。
Cargo.lock: 桌面组件库独立构建锁文件。
build.rs: 构建脚本，用 `miniz_oxide` 第 9 档将 `flags/*.svg` 压缩打包进 `OUT_DIR/flags.deflate`。
fx/: 零依赖逐像素特效数学核叶 crate `cell-ui-fx`（`aura`、`lucy_shimmer`、`heatwave` 与 `particle_rays` 纯 CPU 像素核，开发档独立 O3）。见 `fx/AGENTS.md`。
src/: 六层组件源码树（`foundation/`、`geometry/`、`primitives/`、`effects/` 含消息和 Lucy 共用批次时钟的 `dust.rs`、`heatwave.rs`、`particle_rays.rs` 与支持冷静打字态的 `lucy_shimmer.rs`、`components/` 含 `badge.rs`、`cell_logo.rs`、`listing_row.rs`、`chat/` 含 `composer_voice.rs` 与内容卡 `message_card.rs`、`maker/`、`viewer/`、`showcase/`、`lib.rs`、`prelude.rs`）。
icons/: 由 `../scripts/gen-icons.ts` 生成并内嵌编译的大端 SVG 图标字节集。
cells/: 由 `../scripts/cell-logos.ts` 写出的官方细胞图标位图，文件名等于细胞 id。
flags/: 由 `../scripts/gen-flags.ts --desktop` 拷贝的国旗源 SVG。
assets/: 桌面端静态品牌素材（`cell-mark.png`；内嵌字体位于 `../fonts/ttf/`）。
vendor/: 第三方 vendored 桌面组件补丁源码。
THIRD_PARTY.md: 桌面端 vendored `gpui-pre*` 补丁、Hugeicons/Lucide/国旗图标与字体第三方许可说明。

法则: 成员完整·一行一文件·父级链接·技术词前置
[PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
