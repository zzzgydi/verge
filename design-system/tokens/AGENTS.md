# cell-ui/tokens/
> L2 | 父级: [cell-ui](../AGENTS.md)

设计系统令牌唯一真相，由 `scripts/gen-tokens.ts` 编译至五端。采用「叶即形态」分层：公共层加形态层加单端覆写，色阶 `ramp`（`paper`/`night`/`state`）与品牌色族 `neon`/`azure`/`sol` 为全部语义色唯一来源。

## 成员清单
common.yaml: 五端共享令牌（色阶 `ramp`、通用语义色、字重、大标题许用的字重 `largeTitleWeights`、小端细体标题 `largeTitleLight`、平滑角、原子阶 `scale`、厚度 `depth`、地图灰阶 `map`、曲线、弹簧与公共组件几何）。
big.yaml: 大端（Web + Desktop）共享令牌（色板、字阶、文字样式 `textStyle`、圆角/图标/头像阶、壳与侧栏几何、动效范式与组件尺寸档）。
web.yaml: Web 独读令牌（Tailwind 基数、官网首屏的文字样式 `poster`、阴影串、扫光、内容色板 `hue` 与后台图表色族 `series`）。
desktop.yaml: Desktop 独读令牌（截图浮层、Windows 窗控、增强对比度玻璃描边、本机终端与 ANSI 色族、开屏舞台与 Maker GUI 套件）。
small.yaml: 小端语义字阶、文字样式 `textStyle`、Linear 玻璃光场与 iOS 基准值。定义头像、圆角、控件、聊天卡片与媒体几何、气泡链接色、页面布局与聊天资料转场曲线。
ios.yaml: iOS 覆盖层（Duo 状态圈中轴与竖栏尺寸、对话卡内格、iOS 26 键盘弹簧与 Linear 交互时长）。
android.yaml: Android 与鸿蒙的光学字阶、会话行几何、COUI 玻璃与动效。
harmony.yaml: HarmonyOS 覆盖层（叠加于 `android.yaml` 之后，定义单选点、分形地板与问 Lucy 胶囊几何）。
law.yaml: 令牌法元配置（段分类、实测白名单 `measured`、例外 `exempt`、同值色 `colorTwins` 与读者普查例外）。

法则: 成员完整·一行一文件·父级链接·技术词前置
[PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
