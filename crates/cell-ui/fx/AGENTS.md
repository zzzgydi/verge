# cell-ui/desktop/fx/
> L2 | 父级: [desktop](../AGENTS.md)

桌面端特效纯 CPU 逐像素烘焙叶 crate `cell-ui-fx`，零外部依赖，在开发档独立按 O3 编译以保 24fps 帧率并释放 `cell-ui` O1 编译提速。

## 成员清单
Cargo.toml: `cell-ui-fx` 叶 crate 清单，零依赖，仅声明 Rust 2024 标准库。
src/lib.rs: 导出 `BakedFrame`、公共数学原语、`bake_aura`（全屏光场）、`bake_lucy_shimmer`（Lucy 输入栏流光）、`bake_heatwave` 与 `bake_particle_rays`。
src/heatwave.rs: 暗卡热浪逐像素烘焙核，对译 `cell-ui/shaders/glsl/ccheatwave/`。
src/particle_rays.rs: 暗卡光束与微尘双通道逐像素烘焙核，对译 `cell-ui/shaders/glsl/ccparticlerays/`。

法则: 成员完整·一行一文件·父级链接·技术词前置
[PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
