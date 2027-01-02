# Cell 五端 UI 方法与原语超浓缩速查卡（Web · Desktop GPUI · iOS · Android · HarmonyOS）

> 定位：面向高强度 UI 开发的即查即用 API 卡片。所有方法皆为仓库现行零开销实现，改代码前先查表直接复用。

---

## 1. 桌面端 Tailwind-for-GPUI 零开销原语（`cell-ui/desktop/src/primitives/dsl/`）

入口：`use cell_ui::prelude::*;`（与 `use gpui_kit::*;` 同用时，显式补 `use cell_ui::{Empty, Menu, MenuItem, Surface};` 消歧）。全量 `#[inline]` 零运行时开销，受 `.ast-grep/rules/desktop-ui-dsl.yml` 强制门禁守护。

### 1.1 链式原子修饰 `TwExt`（作用于 `Div` / `Stateful<Div>` / `Surface<E>` 等全部 `Styled`）

| 维度 | 方法（直接传 `f32` 令牌如 `space::_12`，免 `px(...)` 嵌套） |
| --- | --- |
| **内边距** | `.p_n(v)` · `.px_n(x)` · `.py_n(y)` · `.pxy(x, y)` · `.pt_n(v)` · `.pb_n(v)` · `.pl_n(v)` · `.pr_n(v)` · `.ptb(t, b)` |
| **外边距** | `.m_n(v)` · `.mx_n(x)` · `.my_n(y)` · `.mt_n(v)` · `.mb_n(v)` · `.ml_n(v)` · `.mr_n(v)` |
| **间隔** | `.gap_n(v)` · `.gap_x_n(v)` · `.gap_y_n(v)` |
| **尺寸/弹性** | `.w_n(w)` · `.h_n(h)` · `.wh(w, h)` · `.sq(s)` *(flex_none+size)* · `.min_w_n` · `.max_w_n` · `.min_h_n` · `.max_h_n` · `.grow()` *(flex_1+min_w_0)* · `.shrink0()` · `.fixed_box()` · `.centered()` · `.truncate_line()` · `.round_full()` |
| **文字样式** | `.type_style(style::CHAT)`：一个名字设齐字号、行高、字重与小字字形；`style::CAPTION.tabular()` 加等宽数字，`style::CAPTION.in_line(h)` 让行框随宿主。web 同名类 `type-chat` · `type-chat-medium`。名字在 `tokens::style` |
| **样式名** | `CAPTION`(11/16) · `LABEL`(12/16) · `NOTE`(12/18) · `CHAT`(13/20) · `BASE`(14/20) · `BODY`(14/22) · `TITLE`(16/22 medium) · `PROSE`(16/26) · `HEAD`(22/28) · `PAGE`(28/36) · `HERO`(36/44)；`CAPTION` · `LABEL` · `CHAT` · `BASE` 各有 `_MEDIUM`。图形里的字用 `.drawn_type(size, line)`，等宽字族用 `.mono()` |
| **语义文字色** | `.fg(cx)` · `.muted_fg(cx)` · `.faint_fg(cx)` · `.whisper_fg(cx)` · `.primary_fg(cx)` · `.destructive_fg(cx)` · `.tone_fg(tone, cx)` |
| **语义背景底** | `.bg_canvas(cx)` · `.bg_panel(cx)` · `.bg_pane(cx)` · `.bg_card(cx)` · `.bg_muted(cx)` · `.bg_tone(tone, cx)` · `.bg_tone_alpha(tone, a, cx)` |
| **1px 发丝边** | `.hairline_border(cx)` · `.hairline_b(cx)` · `.hairline_t(cx)` · `.hairline_l(cx)` · `.hairline_r(cx)` |

### 1.2 超椭圆面快捷扩展 `TwSurfaceExt`（统一走 GPU `Surface` / `Rounding::squircle`）

- `.card_surface(r, cx)`（`CARD` 实底+裁切）· `.tonal_surface(r, cx)`（`MUTED` 实底+裁切）· `.tone_surface(r, tone, cx)`
- `.hairline_card(r, fill, cx)`（1px `HAIRLINE` 描边）· `.strong_card(r, fill, cx)`（1px `HAIRLINE_STRONG`）· `.bordered_surface(r, fill, border, w, cx)`
- `.pill_surface(tone, cx)` · `.circle_surface(tone, cx)` · `.squircle_look(r, look)` · `.capsule_look(look)`

### 1.3 布局、交互、分割线与字行构造器

- **弹性容器**：`row()` · `col()` · `hstack(g)` · `vstack(g)` · `col_full()` · `row_full(g)` · `vstack_full(g)` · `grow_col()` · `grow_col_gap(g)` · `grow_row(g)` · `row_between()` · `row_between_gap(g)` · `wrap_row(g)` · `center()` · `center_col()` · `center_sq(s)` · `spacer()`
- **可点击容器**：`click_row(id, g)` · `click_col(id, g)` · `click_center_sq(id, s)`
- **分割线与列表**：`hrule(cx)` · **`divided_col(items, inset, cx)`**（替代手写 `if idx > 0` 分割循环）
- **一行字行**：`label(t, style, cx)` · `muted_label(t, style, cx)` · `faint_label(t, style, cx)` · `tone_label(t, style, tone, cx)` · `trunc_label(t, style, tone, cx)`

```rust
let rows: Vec<_> = items.iter().enumerate().map(|(i, p)| {
    click_row(("person", i), space::_12).grow().pxy(space::_12, space::_8)
        .child(avatar).child(grow_col_gap(space::_2).child(label(&p.name, style::BASE_MEDIUM, cx)))
}).collect();
divided_col(rows, space::_12, cx).pxy(space::_8, space::_4).tonal_surface(radius::SURFACE, cx)
```

---

## 2. 小端三端声明式 Paradise DSL 原语（iOS · Android · HarmonyOS）

小端三端统一分为 **Layer 1 原子糖（色板 · 排字 · 布局 · 修饰/样式）** 与 **Layer 2 宏原语（表单 · 弹窗 · 子页 · 徽章/行）**，严守四字阶（`title` / `base` / `read` / `time`）与两档字重（`Regular` / `Medium`），受 `.ast-grep/rules/mobile-ui-dsl-{swift,kotlin,ets}.yml` 15 条防回流门禁守护。

### 2.1 iOS SwiftUI DSL（`cell-ui/ios/Sources/CellUI/DSL/`，经 `import CellUI` 自动导出）

| 维度 | 原语与关键约定 |
| --- | --- |
| **L1 语义排字** | `CCTextStyle`（`caption`·`badge`（只给 CCCountBadge）·`note`·`base`·`body`·`chat`·`name`·`prose`·`title`·`head`·`page`，一个名字给齐字号、行高、字距、字重）· `.ccStyle(_:digits:mono:)` · `UILabel.ccSet` · `CCText.{title,base,note,caption,medium,muted,faint,digits,mono,label}` |
| **L1 布局与分隔** | `CCVStack(gap, align:, fill:)` · `CCHStack(gap, align:, fill:)` · `CCRowBetween` · `CCHRule(inset:, trailingInset:, subtle:)` · `CCDividedStack` · `CCScrollStack` |
| **L1 视图修饰糖** | `.ccPad(all)` / `.ccPad(h, v)` / `.ccPad(top:leading:bottom:trailing:)` / `.ccPadH` / `.ccPadV` · `.ccFull` / `.ccFullW` / `.ccFullH` · `.ccSq` · `.ccSize` · `.ccMinH` · `.ccSurface` · `.ccCard` · `.ccTap` *(CCPressStyle，`rectHit: false` 保圆角命中区)* · `.ccRowTap` *(CCListRowPressStyle，`rectHit: true` 补全行热区)* · `.ccChip` |
| **L2 表单与弹窗** | `CCFormField` · `CCFormTextField` *(底层唯一 `CCTextInput`)* · `CCFormToggleRow` · `CCFormSheet` *(合写 `CCSheetHeader` + 表单体 + 可选末尾 `CCDestructiveRow`，保存走 `.ccSheetPrimary`)* |
| **L2 子页与展示** | `CCScrollSubpage` *(支持 `\.ccSubpageBack` 与 `CCSubpageDefaults.onBack`)* · `CCKeyValueRow` · `CCBadgePill` · `CCIconBadge` |

### 2.2 Android Jetpack Compose DSL（`com.barnburns.ui.dsl.*`）

| 维度 | 原语与关键约定 |
| --- | --- |
| **L1 响应式色板** | `CCInk.{fg,muted,faint,whisper,card,bg,secondary,mutedBg,primary,primaryFg,destructive,border,hairline,hairlineSubtle,hairlineStrong,inverse,scrim,excite,neon,neonType,azure,success,warning}` *(零组合组开销直读 `CellPalette.*.current`)* |
| **L1 语义排字** | `CCTitle` · `CCBody` · `CCRead` · `CCTime` · `CCMuted` · `CCFaint` *(全量经 `CCText` 与 `CC.{title,base,read,time}` 出字)* |
| **L1 布局与分隔** | `CCVStack` · `CCHStack` · `CCRowBetween` · `CCCenter` · `CCGap(dp)` · `CCFlex(weight)` · `CCHRule(inset, subtle, endInset)` *(1px 物理发丝线)* · `CCDividedColumn(items, key = ...)` |
| **L1 Modifier 糖** | `.ccPad(all)` / `.ccPad(h, v)` / `.ccPad(start,top,end,bottom)` / `.ccPadH` / `.ccPadV` · `.ccFull` · `.ccFill` · `.ccSq` · `.ccWh` · `.ccW` · `.ccH` · `.ccMinH` · `.ccClip` · `.ccSurface` · `.ccCardSurface` *(平滑圆角全走 `CCSmoothShape`)* · `.ccPressTap` *(弹簧轻缩+无水波纹)* · `.ccClick` *(可空安全行高亮)*；自绘按压态用规范 `com.barnburns.ui.components.ccTap` |
| **L2 表单与页面** | `CCFormField` · `CCFormTextField` *(底层唯一 `CCTextInput`)* · `CCFormSheet` *(合写 `CCSheet` + `CCSheetHeader` + `CCModalShell`，左关闭右保存，删除走内容末尾 `CCDestructiveRow`，内置防连点锁、`autoDismiss` 与 `autoDismissDelete`)* · `CCScrollPage` *(GPUI 轻阻尼滚动)* · `CCBadgePill` · `CCActionRow` |

### 2.3 HarmonyOS ArkUI DSL（`cell-ui/harmony/src/main/ets/dsl/`，经 `'cellui'` 单入口导出）

| 维度 | 原语与关键约定 |
| --- | --- |
| **L1 响应式色板** | `CCInk.*()` *(**仅限 `@ComponentV2`** `build()` 订阅 `@Trace dark` 自动换色；含 `fg`/`muted`/`faint`/`whisper`/`card`/`bg`/`canvas`/`pageEdit`/`secondary`/`mutedBg`/`accent`/`primary`/`primaryFg`/`inverse`/`destructive`/`destructiveFg`/`success`/`warning`/`info`/`hairline*`/`border*`/`excite`/`neon*`/`scrim` 及 `of(tone)` / `alpha(tone, opacity)`；V1 `@Component` 画布控件仍走 `CellPalette.*.of(dark)`)* |
| **L1 纯值样式助手** | `ccPad(h, v)` / `ccPadAll` / `ccPadH` / `ccPadV` / `ccPadTB` / `ccPadEdges` · `ccMargin` / `ccMarginH` / `ccMarginV` / `ccMarginTB` · `ccBorder` / `ccBorderStrong` · `ccRadii` · `ccSize` / `ccSq` |
| **L1 语义排字** | `CCTextTier` · `CCTextTone` · `ccToneInk` · `CCLabel` · `CCTitle` · `CCBody` · `CCRead` · `CCTime` · `CCMuted` · `CCFaint` *(全为 `@ComponentV2`，`textAlign` 避让 `CommonMethod.align`)* |
| **L1 布局与表面** | `CCHRule` · `CCVStack` · `CCHStack` · `CCRowBetween` · `CCSpacer` · `CCCardBox` · `CCBadgePill` · `CCScrollColumn` · `CCGlyph` *(`alignment`/`strokeColor`/`iconSize` 避让 `CommonMethod` 保留名)* |
| **L2 表单与动作行** | `CCFormField` · `CCFormTextField` *(底层唯一 `CCTextInput`)* · `CCFormSheet` *(合装 `CCSheet` + `CCSheetHeader` + `CCModalShell`，左关闭右保存，删除走内容末尾 `CCDestructiveRow`)* · `CCBtn` · `CCActionRow` *(按 `onTap` 自动推导 `hasClick` 与右尖角)* |

---

## 3. 双端标准高阶 UI 原语（Web `cell-ui` ↔ Desktop `cell_ui` 1:1 映射）

| 能力 | Web（`cell-ui`） | Desktop（`cell_ui::prelude::*`） | 核心约定 |
| --- | --- | --- | --- |
| **工作台壳** | `<DashboardPanel header subHeader footer />` | `DashboardPanel::new(...)` | 48px 紧贴玻璃顶栏 + `HeaderFrost`/`FooterFrost` 渐进模糊 |
| **液态玻璃分段** | `<Segmented glass items value onValueChange />` | `Segmented::new(id, items, val).glass(true)` | 单条 36px 液态玻璃轨；首页与 `SearchPanelHeader` 筛选条专用 |
| **居中玻璃轻提示** | `toast.{info,success,warning,error}(msg)` | `push_toast(ToastKind::..., msg, cx)` + `toast_layer` | 双端均为居中唯一单槽 1:1 正方形 148px 磨砂玻璃 HUD（`.cell-frosted` / `frosted::card` + 28px 语义图标上置 + 居中最多 3 行短文案，新提示立即原地替换旧提示） |
| **五档会员名字色** | `NAME_COLOR_OPTIONS` / `nameColor{Text,Aura,Swatch}Style` | `NAME_COLORS` / `render_gradient_name` / `aura_background` / `swatch_fill` | `Free→Plus→Pro→Super→Ultra`（Ultra 三色渐变）；UI 零颜色名标签 |
| **聊天气泡主题** | `bubble-theme.ts` (`BUBBLE_THEME_PRESETS` / `computeBubbleThemeVars`) | `chat::bubble::{BubbleTheme, BubbleThemePreset}` | 默认中性灰，主推蓝绿黄，WCAG AA 自动保对比度 |
| **设置页体系** | `SettingsPage` / `SettingsPageHeader` / `SettingsSection` / `SettingsCard` / `SettingsRow` / `SettingsMetricStack` / `SettingsRadioGroup` | `components/settings/` 同名 13 组件 | 页头 30px Regular 细字；弹窗按钮一律放 `ModalShell` `footer` 槽防裁切 |
| **圆形玻璃操作球** | `<GlassTile>` / `<GlassTileRow>` | `GlassTile` / `glass_tile_row` | 52px 圆形液态玻璃按钮，用于个人/他人主页操作排 |
| **状态徽章** | `<Badge variant icon />` | `Badge::new(label).variant(BadgeVariant::...)` | 单色律胶囊状态签（`Primary / Secondary / Danger / Outline / Beta`），明暗双主题走语义色令牌，禁用于可点控件 |
| **顶栏更新胶囊** | `<UpdateButton label tooltip />` | `UpdateButton::new(id, label)` | 36px 纯文字蓝色染色液态玻璃胶囊（零图标）；下载全程静默隐藏，就绪后显现 |

---

## 4. 五端聊天消息统一范式（骑跨引用胶囊 · 纯气泡高亮）

### 4.1 骑跨引用胶囊（Riding Quote）
- **位置与层级**：引用消息绝不塞入主气泡内部、绝不画左侧竖线；独立渲染为骑在主气泡**正上方**的紧凑半透明胶囊，同侧对齐（我发出的贴右，别人发来的贴左，群聊与私聊同一条），底沿微缩入主气泡顶沿之后（`-8px` 重叠，主气泡绘于上层；纯媒体/卡片回复时无底部重叠）。
- **材质与排版**：`muted` 半透明底（`0.75–0.82`）+ `1px hairline` 描边 + `radius.lg`（`16px`）圆角，`padding: 6px 12px 12px`；作者名单行截断（`11px` / `time` 档 `medium`，`muted-foreground`）+ 原话**最多 2 行**截断（`xs` / `read` 档 `regular`，`foreground` `0.75–0.80`），点击可见区跳回原消息。

### 4.2 纯气泡高亮（Bubble-Only Highlight：跳回落点 · 置顶）
- **零行级洗底**：跳回定位或置顶消息绝不铺整行彩色洗底，绝不画左侧竖向高亮条；所有强调直接作用于主气泡表面与气泡正文。
- **表面与字重**：主气泡轮廓叠加细焦点描边（跳回/置顶 `1.5–2px foreground/32–35%` + 轻浮影 `depth.float`），气泡正文升至 `medium` 字重。
- **提及不特殊化**：提及我的消息，气泡与普通消息完全相同，不描边。

### 4.3 五端实现落点

| 端 | 骑跨引用胶囊（Riding Quote） | 纯气泡高亮（Bubble-Only Highlight） |
| --- | --- | --- |
| **Web** | `cell-ui/web/src/chat/message-bubble.tsx`：`RidingQuote`（`-mb-8` 骑于 `.cell-message-bubble` 之上，`line-clamp-2`） | `Timeline.tsx`（跳回）：直接修饰 `.cell-message-bubble` 描边/浮影与 `.cell-bubble-body` `font-medium`；提及我的消息，气泡与普通消息完全相同，不描边 |
| **Desktop (GPUI)** | `cell-ui/desktop/src/chat/bubble/{layout,view}.rs`：`render_riding_quote`（`mb_n(-8.)`、`max_h(2 lines)`、无左竖线） | `MessageBubble::lit(true)`：跳回/置顶叠 `MENTION_WASH` 底色；提及我的消息，气泡与普通消息完全相同，不描边 |
| **iOS (SwiftUI / UIKit)** | SwiftUI `CCMessageBubble(..., quote: CCBubbleQuote)`；UIKit `CCChatLayoutEngine` 产出 `CCChatPiece.quote`（`CCChatDecorView` 绘于主气泡之下，`lines: 2`） | SwiftUI `CCMessageBubble(..., lit: true)`（焦点边 + `CCDepth.float` + `CCFontWeight.medium`）；UIKit `CCChatMessageSpec(lit:/mention:)` → `CCBubbleImages` / `CCChatBubbleHighlight` + `CCText.emphasize`，`litFrame` 紧贴气泡（本轮未改 iOS；规则上提及我的消息，气泡与普通消息完全相同，不描边） |
| **Android** | `cell-ui/android/.../chat/`：`CCChatLayoutEngine` / `CCChatRow` 骑跨 2 行半透明胶囊（同侧对齐、`-8dp` 贴顶沿、无左竖线） | 焦点描边 + `CCDepthPaint` 轻浮影 + `CCFontWeight.Medium` 直接作用于气泡面与正文（仅 `lit`），禁整行 wash / 左竖条；提及我的消息，气泡与普通消息完全相同，不描边 |
| **HarmonyOS** | `cell-ui/harmony/.../chat/`：`CCChatMeasureBlocks` / `CCChatRowLayout` 骑跨 2 行半透明胶囊（同侧对齐、`-8vp` 贴顶沿、无左竖线） | 焦点描边 + `CCDepthPaint` 轻浮影 + `CCFontWeight.Medium` 直接作用于气泡面与正文（仅 `lit`），禁整行 wash / 左竖条；提及我的消息，气泡与普通消息完全相同，不描边 |

---

## 5. 业务域高阶抽象组件（直接复用）

- **官方细胞上架列表与主页**：
  - Web `cell-ui/web/src/ui/`：`ListingRow`、`ListingHeader`、`CellLogo`；页面在 `cell-shell/src/modules/build/cells/`
  - iOS / Android / HarmonyOS：`CCListingRow`、`CCListingHeader`、`CCCellLogo`
- **Web 个人编辑与 Lucy 观测台**：
  - `profile/NameColorModal.tsx`、`profile/ProfileEditModals.tsx`（`ProfileModalForm`）
  - `shell/lucy-dev-shared.tsx`：`StatTile`、`StatStrip`、`CopyInfoRow`、`EmptyCard`、`JsonDisclosure`、`ReadablePayloadView`
- **Desktop 官方细胞工作台**（`app/src/agents/`）：
  - `modals.rs`：官方细胞设置单表与卸载确认，字段行用 `field_group`、`framed_area`
  - `listing.rs`、`home.rs`：上架列表与官方细胞主页，取 `cell-ui` 的 `ListingRow` 与 `CellLogo`

---

## 6. 颜色令牌、CCi18N 七语与机械门禁

- **颜色单源**：Web 用 `var(--*)` / `color-mix(in oklch, ...)` / Tailwind 语义类；Desktop 用 `palette::*` + `ink()` / `ink_alpha()` / `skin::*`；小端统一走 iOS `Color.cc.*`、Android `CCInk.*`、HarmonyOS `@ComponentV2` `CCInk.*()`。由 `.ast-grep/rules/design-token-{rust,web,css,swift,kotlin,ets}.yml` 与 `mobile-ui-dsl-{swift,kotlin,ets}.yml` 硬拦截。
- **文案七语单源**：新增 UI 文案写入 `cell-architecture/truth/i18n/locales/<domain>/{en,zh-Hans,zh-Hant,ja,ko,fr,es,hi}.yaml` → 运行 `bun cell-architecture/truth/i18n/gen.ts` → Web 经 `useL()` / `L.*`、Desktop 经 `im_i18n::*`、小端经各自强类型 `L.*` 取词。
- **单文件体积边界**：UI 文件控制在 500 行内（800 行即拆分信号），按正交子模块切分并同步 GEB L3 头部。
- **提交前一键验真**：
  ```bash
  ast-grep scan -c sgconfig.yml --error cell-ui/web/src/ cell-clients/web/packages/cell-shell/src/ cell-ui/desktop/ cell-clients/desktop/app/src/
  ast-grep scan -c sgconfig.yml --error cell-clients/ios/Cell/Features cell-clients/android/app/src/main/java/com/barnburns/cell/feature cell-clients/harmony/entry/src/main/ets/feature cell-ui/ios cell-ui/android cell-ui/harmony
  bun cell-architecture/truth/i18n/check.ts && bun build/geb/check.ts
  ```

[PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
