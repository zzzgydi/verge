module: apps/verge/src/pages/
level: L2
parent: ../../../../GEMINI.md
members:
  mod.rs: 页面模块入口，导出各子页与 selectable_text、skeleton_rows
  components.rs: 页面共享视觉原语、窗口拖区、full_bleed_topbar_frosted 与内容区圆角遮罩
  design_system.rs: 实时设计系统展台页，组合 ShowcaseView（12 分区）、Verge × Cell 体系、渐进式模糊/fade_text 演示与 64 枚 Hugeicons 图库
  home.rs: 总览页主视图，编排 KPI 条、流量波形、健康轨与本地代理管线
  home/: 总览页子模块（number_flow 17-tap 隔离高斯模糊计数、telemetry 120Hz 波形与涟漪灯标、nodes、optimization、pipeline_beam）
  proxies.rs: 代理页主视图，编排模式切换、分组导航与虚拟化节点矩阵
  proxies/: 代理页子模块
  profiles.rs: 配置页主视图，承载订阅列表与节点池工作台
  profiles/: 配置页子模块（含 scripts 编辑器）
  rules.rs: 规则页主视图，承载分流规则与规则集 Provider
  rules/: 规则页子模块
  connections.rs: 连接页主视图，承载聚合雷达、连接流、表格与检视器
  connections/: 连接页子模块
  logs.rs: 日志页主视图，承载多源过滤、虚拟化日志流与详情抽屉
  logs/: 日志页子模块
  mitm.rs: MitM 抓包与改写页面
  mitm/: MitM 页面子模块（flows 120Hz O(1) 缓存与紫晕插入动画、routing、rules、reads、timing）
  filters.rs: 通用筛选条与筛选状态原语
  filters/: 筛选子模块
  settings.rs: 设置页主视图与分类导航
  settings/: 设置页分类子模块（general、network、tailscale、mcp 等）
  test.rs: 网络测试与诊断页面
[PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md
