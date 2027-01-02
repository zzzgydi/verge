project: Verge - Rust 与 GPUI 构建的原生桌面代理客户端（接入 Cell Desktop GPUI 设计系统）
stack: Rust (edition 2024) + GPUI (vendored gpui-pre) + gpui-kit 0.7.0 + cell-ui + tokio 1.53 + serde + reqwest + boa_engine 0.22 + rmcp 3.17
directory:
  apps/: 可执行桌面应用与特权助手（2 个子目录：verge/、verge-helper/）
  crates/: 共享库与本地设计系统（3 个子目录：cell-ui/、verge-helper-protocol/、gpui-fast-stubs/）
  design-system/: 跨端设计令牌源、UI 方法速查与 Hugeicons 映射（1 个子目录：tokens/）
  assets/: 应用图标与打包静态资源
  docs/: 架构与技术文档
  packaging/: 各平台安装与打包配置
  scripts/: 构建、发布与机械校验脚本（含 check-design-system.sh）
  site/: 项目站点
  skills/: 仓库技能定义
config:
  Cargo.toml: 工作区根清单，声明成员、lints 与本地 crates/cell-ui/vendor/gpui-pre* 补丁
  Cargo.lock: 工作区依赖锁文件
  DESIGN.md: Cell Desktop GPUI 范式权威设计规范
  Makefile: 常用开发与打包入口
  rust-toolchain.toml: Rust 工具链版本锁定
