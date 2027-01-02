module: crates/cell-ui/
level: L2
parent: ../../GEMINI.md
members:
  Cargo.toml: cell-ui crate 清单，声明 cell-ui-fx、gpui-kit 0.7.0、resvg、image 与平台无障碍依赖
  build.rs: 构建脚本，用 miniz_oxide 将 flags/*.svg 压缩打包为 OUT_DIR/flags.deflate
  AGENTS.md: 原生 Cell 桌面组件库说明文档
  THIRD_PARTY.md: vendored gpui-pre* 补丁、图标与随包字体许可说明
  assets/: 静态品牌位图（cell-mark.png）
  cells/: 官方细胞图标位图集
  flags/: 250+ 地区国旗 SVG 源文件
  fonts/: 内嵌字体目录（ttf/ 含 Cell Sans、Cell Sans Latin、Google Sans Code）
  fx/: 零依赖逐像素特效数学核叶 crate（cell-ui-fx）
  icons/: 内嵌 SVG 图标集（cell-icons/ Hugeicons Stroke Rounded、brand/、media/、social/）
  src/: 单向六层组件源码（foundation → geometry → primitives → effects → components[含 lamp 5×5 LED 红绿灯矩阵] → chat/maker/viewer/showcase）
  vendor/: 本地 vendored GPUI 补丁源码树（gpui-pre*）
[PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md
