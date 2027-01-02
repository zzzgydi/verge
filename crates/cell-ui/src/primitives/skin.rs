// [INPUT]: 依赖 gpui-kit（gpui 的 Hsla、Background、linear_gradient、div），primitives::surface 的 Look、Shadow、Rounding、SurfaceExt，primitives::backdrop 的 Backdrop，foundation::access 的 Access（减少透明度、增强对比度），foundation::tokens 的 role::focus（焦点环宽与柔光宽），foundation::theme 的 ink、ink_alpha、is_dark，foundation::palette 的 card、inverse、media-stage（纯黑）、foreground、secondary 三档、primary 三档、destructive 与 destructive-pressed、hairline、hairline-strong、hover、sidebar-selected、sidebar-card*、row-selected-warm、segment-thumb、field-border、muted、media-*，foundation::tokens 的 depth（厚度配方：Depth、Layer、Tint，含 Cell 按钮三副）、role::bevel（Cell 按钮受光渐变与环的混色）、chat（readEyesShadow*）、media_viewer 与 glass（增强对比度的 outlineWidth、outlineOpacity）。
// [OUTPUT]: 提供 shadow 与 inset_ring（一道内描边）；对话的 read_eyes（已读眼珠的落影）；CellCode 一族：hairline、hairline_strong 两道边色，over 合成，raised、primary、float、modal、popover、selected、card、toast、focus 诸副影，part 只取内影或远影，rim 把内影压在子元素之上，shadows_at 按进度淡，item 与 item_text 是行的皮与字色，card_item 是会话行的皮（没选中不铺底不描边，悬停淡铺，选中只铺极淡浅灰 row-selected-warm），field 是输入面（card 底、hairline-strong 边）；Cell 按钮三副皮 primary_button、danger_button、secondary（受光渐变底、1 点环、Cell 按钮四层影，按下平底）；光学发光钮皮 photon_button（neon 实底、neon-pale 环、内柔光与 neon 外晕）；3D 拟物开关皮 switch_track / switch_thumb 与细胞内倒角/外光晕影 cell_bevel / cell_shadows；具名面 floating、well、stat；键盘焦点环 focus_ring；group_card、media_button、media_glass。
// [POS]: primitives 层的「皮」只在这里。手写影只在 skin、surface 与 effects，token-depth-rust 守着。CellCode 一族的十一副影不在这里写数：数在令牌源 depth 段（照 CellCode tokens.toml 的 shadow 段，blur 写 CSS 的 2σ），经 tokens::depth 读，内部的 depth 按明暗取一侧、把色词落成色；web 的 --shadow-<名> 与小端的 CCDepth 同表。亮色的影取前景墨（paper.15），CellCode 写 black 的层取纯黑 media-stage（亮暗同 #000），高光取 inverse。面不自铺异色底，只靠发丝线、顶边高光与影立起来；角由组件给。每副皮是一份 Look，组件以 surface 原语按平滑圆角路径穿上。media_glass 是唯一不是 Look 的皮：它叠 Backdrop 模糊与 MEDIA_* 色层，两层同一个 Rounding。它认系统无障碍：减少透明度时 Backdrop 不画、media-bar 不透明度提到 1；增强对比度时发丝边换成前景色 × glass.outlineOpacity、宽 glass.outlineWidth 的实线。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 皮：web theme.css 共用皮的同形，每副是一份 Look。

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::foundation::{
    access::Access,
    palette as c,
    theme::{ink, ink_alpha, is_dark, mix},
    tokens::{self, chat as CH, depth as D, glass as G, media_viewer as V},
};
use crate::primitives::{
    backdrop::Backdrop,
    surface::{Look, Rounding, Shadow, SurfaceExt},
};

/// 一道阴影：x · y · 模糊 · 扩展 · 色 · 内阴影（CSS box-shadow 的写法）
pub fn shadow(
    x: f32,
    y: f32,
    blur: f32,
    spread: f32,
    color: impl Into<Hsla>,
    inset: bool,
) -> Shadow {
    if inset {
        Shadow::inset(x, y, blur, spread, color)
    } else {
        Shadow::drop(x, y, blur, spread, color)
    }
}

/// 纯黑的一档不透明度：CellCode 一族的 black，色取 media-stage（日夜恒为不透明纯黑）。
fn black(a: f32, cx: &App) -> Hsla {
    ink_alpha(c::MEDIA_STAGE, a, cx)
}

/// 恒白 inverse 的一档不透明度：内高光与受光叠层的色
fn white(a: f32, cx: &App) -> Hsla {
    ink_alpha(c::INVERSE, a, cx)
}

/// 内描边：一道 width 宽、color 色的内影（web 的 inset 0 0 0 <宽> var(--<色>)）。开关的轨环与对话卡的发丝内边取它
pub fn inset_ring(width: f32, color: impl Into<Hsla>) -> Shadow {
    shadow(0., 0., 0., width, color, true)
}

// ━━━ 对话的影：数在 chat 段，不进 depth ━━━

/// 已读眼珠的落影（web chat/read-eyes 的 drop-shadow）：y 与模糊是眼珠直径 readEyes 的 readEyesShadowY、readEyesShadowBlur 倍，纯黑亮 readEyesShadowLight、暗 readEyesShadowDark
pub fn read_eyes(cx: &App) -> Shadow {
    let a = if is_dark(cx) {
        CH::READ_EYES_SHADOW_DARK
    } else {
        CH::READ_EYES_SHADOW_LIGHT
    };
    shadow(
        0.,
        CH::READ_EYES * CH::READ_EYES_SHADOW_Y,
        CH::READ_EYES * CH::READ_EYES_SHADOW_BLUR,
        0.,
        black(a, cx),
        false,
    )
}

// ━━━ CellCode 一族：影读令牌 tokens::depth（照 CellCode tokens.toml 的 shadow 段） ━━━
// 厚度照按钮的配方：外一圈发丝线（面的边，色 hairline）、内一道顶边高光、内一道底边压暗、一道贴身短影；
// 浮卡、模态只在远影的轻重上分档。CellCode 的 blur 是 GPUI 的 σ，这里写 CSS 的 2σ（Shadow::blur 的单位），交 GPU 时折半，长相逐层相同。
// 亮色的影取前景墨（CellCode 的 paper.15），CellCode 写 black 的层取纯黑（亮暗同为 #000），高光取 inverse 的白

/// 前景墨的一档不透明度：亮色投影的色（CellCode 的 paper.15）
fn ink_shade(a: f32, cx: &App) -> Hsla {
    ink_alpha(c::FOREGROUND, a, cx)
}

/// 一副厚度配方（tokens::depth）按明暗取一侧，逐层画成 Shadow；四个色词各落一处：ink、black、white、card。
fn depth(d: D::Depth, cx: &App) -> Vec<Shadow> {
    let layers = if is_dark(cx) { d.dark } else { d.light };
    layers
        .iter()
        .map(|l| {
            let color = match l.tint {
                D::Tint::Ink => ink_shade(l.alpha, cx),
                D::Tint::Black => black(l.alpha, cx),
                D::Tint::White => white(l.alpha, cx),
                D::Tint::Card => ink_alpha(c::CARD, l.alpha, cx),
            };
            shadow(l.x, l.y, l.blur, l.spread, color, l.inset)
        })
        .collect()
}

/// 极淡发丝线：会话列表与分组内分隔用，前景墨极淡层（hairline-subtle 令牌，亮 4%、暗 3.5%）
pub fn hairline_subtle(cx: &App) -> Hsla {
    ink(c::HAIRLINE_SUBTLE, cx)
}

/// 发丝线：一切面的边，前景色的一成上下（hairline 令牌，亮 8%、暗 7%）
pub fn hairline(cx: &App) -> Hsla {
    ink(c::HAIRLINE, cx)
}

/// 强发丝线：浮起的面（浮卡、模态、弹出层）与输入框的边（hairline-strong，亮 14%、暗 12%）
pub fn hairline_strong(cx: &App) -> Hsla {
    ink(c::HAIRLINE_STRONG, cx)
}

/// top 按自身透明度盖在 under 上（source-over）。悬停底与选中底同时在场时合成一色（CellCode surface::over）
pub fn over(under: Hsla, top: Hsla) -> Hsla {
    let (u, t) = (Rgba::from(under), Rgba::from(top));
    let a = t.a + u.a * (1. - t.a);
    if a <= 0. {
        return top;
    }
    let mix = |x: f32, y: f32| (y * t.a + x * u.a * (1. - t.a)) / a;
    Hsla::from(Rgba {
        r: mix(u.r, t.r),
        g: mix(u.g, t.g),
        b: mix(u.b, t.b),
        a,
    })
}

/// 凸起（CellCode shadow.raised）：次钮、分段的选中格、读数签。亮色两道贴身短影加底边一线压暗，暗色一道短影加顶边高光
pub fn raised(cx: &App) -> Vec<Shadow> {
    depth(D::RAISED, cx)
}

/// 墨色主钮（CellCode shadow.primary）：一道短影，亮色另有顶边白高光与底边压暗
pub fn primary(cx: &App) -> Vec<Shadow> {
    depth(D::PRIMARY, cx)
}

/// 浮卡（CellCode shadow.float）：顶边高光、底边压暗、贴身短影与两道远影；暗色只留贴身的两道，近黑地板上不投大影。供菜单层、朋友圈悬浮发帖框与 floating 共用
pub fn float(cx: &App) -> Vec<Shadow> {
    depth(D::FLOAT, cx)
}

/// 模态（CellCode shadow.modal）：同 float 的骨架，远影更深更远。模态压在遮罩上，暗色也投大影
pub fn modal(cx: &App) -> Vec<Shadow> {
    depth(D::MODAL, cx)
}

/// 弹出层（CellCode surface::popover）：一道贴身细影加一道远影，比 float 轻；菜单、下拉与提示卡取它
pub fn popover(cx: &App) -> Vec<Shadow> {
    depth(D::POPOVER, cx)
}

/// 选中的行（CellCode shadow.selected）：亮色只靠底色，暗色加一道顶边高光
pub fn selected(cx: &App) -> Vec<Shadow> {
    depth(D::SELECTED, cx)
}

/// 静止的卡（CellCode shadow.card）：亮色两道墨色贴身短影；暗色一道短影、一圈 1 点黑晕与顶边高光
pub fn card(cx: &App) -> Vec<Shadow> {
    depth(D::CARD, cx)
}

/// 消息卡（CellCode shadow.toast）：先一圈 2 点卡底色光环把卡从任何底上剥出来，再一道纯黑远影；暗色远影加重
pub fn toast(cx: &App) -> Vec<Shadow> {
    depth(D::TOAST, cx)
}

/// 只取一副影的一半（CellCode surface::shadow_part）：inset 为真取内影（厚度的高光与压暗），为假取远影
pub fn part(shadows: Vec<Shadow>, inset: bool) -> Vec<Shadow> {
    shadows.into_iter().filter(|s| s.inset == inset).collect()
}

/// 面的厚度（CellCode surface::rim）：只画内影，铺满发丝线以内、取同心内角；作宿主的最后一个子元素，不收点按。
pub fn rim(shadows: Vec<Shadow>, radius: f32) -> impl IntoElement {
    div().absolute().inset_0().surface(
        Rounding::squircle((radius - 1.).max(0.)),
        Look::new().shadows(part(shadows, true)),
    )
}

/// 聚焦的输入框（CellCode shadow.focus）：一圈 3 点实环加一层柔光，用墨不用兴奋色
pub fn focus(cx: &App) -> Vec<Shadow> {
    depth(D::FOCUS, cx)
}

/// 投影按进度淡：选中的影随选中进度浮起
pub fn shadows_at(shadows: Vec<Shadow>, t: f32) -> Vec<Shadow> {
    shadows
        .into_iter()
        .map(|mut s| {
            s.color.a *= t;
            s
        })
        .collect()
}

/// 一行（CellCode surface::sidebar_item）：静止透明，悬停叠 hover（CellCode sidebar-accent），选中叠 sidebar-selected 并浮起 selected 影；不自铺异色底。
pub fn item(hover: f32, on: f32, cx: &App) -> Look {
    let fill = over(
        ink_alpha(c::HOVER, hover, cx),
        ink_alpha(c::SIDEBAR_SELECTED, on, cx),
    );
    let look = Look::new().fill(fill);
    if on > 0. {
        look.shadows(shadows_at(selected(cx), on))
    } else {
        look
    }
}

/// 会话行的皮：没选中不铺底不描边，悬停淡铺 sidebar-card-hover，选中只铺一层 row-selected-warm，不描边不浮起。
pub fn card_item(hover: f32, on: f32, cx: &App) -> Look {
    Look::new().fill(over(
        ink_alpha(c::SIDEBAR_CARD_HOVER, hover, cx),
        ink_alpha(c::ROW_SELECTED_WARM, on, cx),
    ))
}

/// 一行的字色：静止 sidebar-foreground，随选中进度转墨（CellCode sidebar_item 的字色混法）
pub fn item_text(on: f32, cx: &App) -> Hsla {
    over(
        ink(c::SIDEBAR_FOREGROUND, cx),
        ink_alpha(c::FOREGROUND, on, cx),
    )
}

// ━━━ 焦点：web FOCUS_RING 的桌面同形，宽与色只读 role::focus 与 ring ━━━

/// 键盘焦点环：盒外一圈 role::focus::WIDTH 的 ring 色实环（Button、SidebarButton 在键盘聚焦时叠上，见 control::key_focus）
pub fn focus_ring(cx: &App) -> Shadow {
    shadow(
        0.,
        0.,
        0.,
        tokens::role::focus::WIDTH,
        ink(c::RING, cx),
        false,
    )
}

/// .cell-group-card：资料页分组卡。四面律下不铺底，只有一圈 hairline 内边
pub fn group_card(cx: &App) -> Look {
    // 四面律：分组卡不铺底、不投影，落在所在层的底上，只留一圈内发丝
    Look::new().shadows([shadow(0., 0., 0., 1., hairline(cx), true)])
}

/// 输入面（对齐 Figma 3034:958 / 3034:2006）：card 底、1 点 hairline-strong 边；角与聚焦边归调用方。
pub fn field(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::CARD, cx))
        .border(1., hairline_strong(cx))
}

// ━━━ 3D 拟物硬件开关（web switch.css 同构）：CNC 铣槽凹轨 + 凸面陶瓷拨钮 + --neon 霓虹光晕 ━━━

/// 3D 开关轨道皮：关闭态 CNC 铣槽凹轨，开启态切换为品牌主色（Verge Violet / 自定义主色）垂直受光渐变 + 柔和光晕
pub fn switch_track(checked: bool, cx: &App) -> Look {
    let dark = is_dark(cx);
    let scrim = ink(c::SCRIM, cx);
    let inverse = ink(c::INVERSE, cx);
    if checked {
        let brand = cx.theme().primary;
        let top = mix(brand, scrim, if dark { 0.18 } else { 0.16 });
        let bottom = mix(brand, inverse, if dark { 0.10 } else { 0.14 });
        let border = mix(brand, scrim, 0.24);
        let mut glow = brand;
        glow.a *= if dark { 0.28 } else { 0.24 };
        Look::new()
            .fill(linear_gradient(
                180.,
                linear_color_stop(top, 0.),
                linear_color_stop(bottom, 1.),
            ))
            .border(1., border)
            .shadows([
                shadow(0., 1.5, 3.5, 0., ink_alpha(c::SCRIM, 0.30, cx), true),
                shadow(0., -1., 2., 0., ink_alpha(c::INVERSE, 0.28, cx), true),
                shadow(0., 0., 8., 0., glow, false),
                shadow(0., 1., 0., 0., ink_alpha(c::INVERSE, 0.12, cx), false),
            ])
    } else {
        let muted = ink(c::MUTED, cx);
        let (top, bottom, border, shadows) = if dark {
            (
                mix(muted, scrim, 0.72),
                mix(muted, scrim, 0.42),
                mix(scrim, inverse, 0.10),
                vec![
                    shadow(0., 2., 4.5, 0., ink_alpha(c::SCRIM, 0.78, cx), true),
                    shadow(0., 0.5, 1., 0., ink_alpha(c::SCRIM, 0.58, cx), true),
                    shadow(0., 1., 0., 0., ink_alpha(c::INVERSE, 0.09, cx), false),
                ],
            )
        } else {
            (
                mix(muted, scrim, 0.14),
                muted,
                mix(ink(c::BORDER, cx), scrim, 0.16),
                vec![
                    shadow(0., 1.5, 3.5, 0., ink_alpha(c::SCRIM, 0.24, cx), true),
                    shadow(0., 0.5, 1., 0., ink_alpha(c::SCRIM, 0.18, cx), true),
                    shadow(0., 1., 0., 0., ink_alpha(c::INVERSE, 0.65, cx), false),
                ],
            )
        };
        Look::new()
            .fill(linear_gradient(
                180.,
                linear_color_stop(top, 0.),
                linear_color_stop(bottom, 1.),
            ))
            .border(1., border)
            .shadows(shadows)
    }
}

/// 3D 开关陶瓷拨钮皮：顶部纯白受光渐变 + 底部轻压暗 + 立体投影
pub fn switch_thumb(cx: &App) -> Look {
    let inverse = ink(c::INVERSE, cx);
    let scrim = ink(c::SCRIM, cx);
    Look::new()
        .fill(linear_gradient(
            180.,
            linear_color_stop(inverse, 0.),
            linear_color_stop(mix(inverse, scrim, 0.14), 1.),
        ))
        .shadows([
            shadow(0., 1., 1., 0., ink_alpha(c::INVERSE, 0.96, cx), true),
            shadow(0., -1., 1.5, 0., ink_alpha(c::SCRIM, 0.16, cx), true),
            shadow(0., 2., 4., 0., ink_alpha(c::SCRIM, 0.36, cx), false),
            shadow(0., 0.5, 1., 0., ink_alpha(c::SCRIM, 0.26, cx), false),
        ])
}

/// 细胞 1:1 厚度发光图标内倒角与贴边内发光（纯 GPU Shadow::inset，零 CPU 路径细分）
pub fn cell_bevel(glow: Hsla, pressed: bool, cx: &App) -> Vec<Shadow> {
    let mut layers = vec![shadow(0., 0., 3.0, 1.0, glow, true)];
    if pressed {
        layers.push(shadow(0., 1.0, 1.5, 0., ink_alpha(c::SCRIM, 0.38, cx), true));
    } else {
        layers.push(shadow(0., 1.2, 0.8, 0., ink_alpha(c::INVERSE, 0.66, cx), true));
        layers.push(shadow(0., -1.5, 1.0, 0., ink_alpha(c::SCRIM, 0.30, cx), true));
    }
    layers
}

/// 细胞 1:1 厚度发光图标外影（web cell-unit.css 同构）：贴身接地影 + 同色柔和氤氲外晕，悬停提亮、按下收束
pub fn cell_shadows(halo: Hsla, hover: bool, pressed: bool, cx: &App) -> Vec<Shadow> {
    if pressed {
        return vec![shadow(
            0.,
            1.,
            2.,
            0.,
            ink_alpha(c::SCRIM, 0.20, cx),
            false,
        )];
    }
    let dark = is_dark(cx);
    let (aura_a, halo_blur, halo_y, ground_a) = if hover {
        (if dark { 0.62 } else { 0.54 }, 18., 4., 0.22)
    } else {
        (if dark { 0.48 } else { 0.40 }, 14., 3., 0.20)
    };
    let mut glow = halo;
    glow.a *= aura_a;
    vec![
        shadow(0., 1., 3., 0., ink_alpha(c::SCRIM, ground_a, cx), false),
        shadow(0., halo_y, halo_blur, 0., glow, false),
    ]
}

// ━━━ Cell 按钮的微厚度（CellCode surface::button）：受光渐变底、1 点环、四层影（顶高光、底唇、两道贴身短影） ━━━
// 渐变与环的混色读 tokens::role::bevel，四层影读 tokens::depth 的 CELL_*。按下换平底，不留渐变。

/// Cell 按钮受光渐变：顶边 base 上盖 lift 的白，底边盖 shade 的黑
fn cell_fill(base: Hsla, lift: f32, shade: f32, cx: &App) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(over(base, white(lift, cx)), 0.),
        linear_color_stop(over(base, black(shade, cx)), 1.),
    )
}

/// Cell 按钮的环：底色先盖 lift 的白、再盖 shade 的黑（主钮与危险钮的深一线环）
fn cell_ring(base: Hsla, lift: f32, shade: f32, cx: &App) -> Hsla {
    over(over(base, white(lift, cx)), black(shade, cx))
}

/// 亮暗两值按此刻明暗取一侧
fn pick(cx: &App, light: f32, dark: f32) -> f32 {
    if is_dark(cx) { dark } else { light }
}

/// 主钮的皮（CellCode Kind::Primary）：跟随品牌主色（Verge Violet / 自定义主色）受光渐变底、深一线环、Cell 四层影；悬停换提亮的渐变，按下平底 primary_active。
pub fn primary_button(cx: &App) -> Look {
    use tokens::role::bevel::primary as C;
    let fill = cx.theme().primary;
    let hover = cx.theme().primary_hover;
    let active = cx.theme().primary_active;
    Look::new()
        .fill(cell_fill(fill, pick(cx, C::LIFT_LIGHT, C::LIFT_DARK), pick(cx, C::SHADE_LIGHT, C::SHADE_DARK), cx))
        .border(1., cell_ring(fill, pick(cx, C::RING_LIFT_LIGHT, C::RING_LIFT_DARK), pick(cx, C::RING_SHADE_LIGHT, C::RING_SHADE_DARK), cx))
        .shadows(depth(D::CELL_PRIMARY, cx))
        .hover(cell_fill(hover, pick(cx, C::HOVER_LIFT_LIGHT, C::HOVER_LIFT_DARK), pick(cx, C::HOVER_SHADE_LIGHT, C::HOVER_SHADE_DARK), cx))
        .press(active)
}

/// 危险钮的皮（CellCode Kind::Destructive）：destructive 受光渐变底、压黑一线的环、Cell 四层影；悬停渐变提亮，按下平底 destructive-pressed（82%）。角归调用方。
pub fn danger_button(cx: &App) -> Look {
    use tokens::role::bevel::destructive as C;
    let fill = ink(c::DESTRUCTIVE, cx);
    Look::new()
        .fill(cell_fill(fill, C::LIFT, 0., cx))
        .border(1., cell_ring(fill, 0., C::RING_SHADE, cx))
        .shadows(depth(D::CELL_DESTRUCTIVE, cx))
        .hover(cell_fill(fill, C::HOVER_LIFT, 0., cx))
        .press(ink(c::DESTRUCTIVE_PRESSED, cx))
}

/// 次钮的皮（CellCode Kind::Secondary）：secondary 受光渐变底（顶混白、底压暗）、强发丝线、Cell 四层影；悬停换 secondary-hover 的渐变，按下平底 secondary-pressed。角归调用方。
pub fn secondary(cx: &App) -> Look {
    use tokens::role::bevel::secondary as C;
    let (fill, hover) = (ink(c::SECONDARY, cx), ink(c::SECONDARY_HOVER, cx));
    Look::new()
        .fill(cell_fill(fill, pick(cx, C::LIFT_LIGHT, C::LIFT_DARK), pick(cx, C::SHADE_LIGHT, C::SHADE_DARK), cx))
        .border(1., hairline_strong(cx))
        .shadows(depth(D::CELL_SECONDARY, cx))
        .hover(cell_fill(hover, pick(cx, C::HOVER_LIFT_LIGHT, C::HOVER_LIFT_DARK), pick(cx, C::HOVER_SHADE_LIGHT, C::HOVER_SHADE_DARK), cx))
        .press(ink(c::SECONDARY_PRESSED, cx))
}

/// 光学发光钮的皮（web buttons.css 的 .ds-btn-photon + .ds-photon-brand 同形）：neon 实底、neon-pale 环、inverse 内柔光与 neon 外晕；悬停混入 neon-pale 并加深光晕，按下平底 neon 并坍缩外晕。暗色环更淡、内光更亮。角归调用方。
pub fn photon_button(cx: &App) -> Look {
    let dark = is_dark(cx);
    let (neon, pale) = (ink(c::NEON, cx), ink(c::NEON_PALE, cx));
    Look::new()
        .fill(neon)
        .border(1., ink_alpha(c::NEON_PALE, pick(cx, 0.75, 0.65), cx))
        .shadows(if dark {
            vec![
                shadow(0., 0., 5., 2., white(0.50, cx), true),
                shadow(0., 2., 12., 0., ink_alpha(c::NEON, 0.28, cx), false),
            ]
        } else {
            vec![
                shadow(0., 0., 5., 1.5, white(0.34, cx), true),
                shadow(0., 2., 10., 0., ink_alpha(c::NEON, 0.26, cx), false),
            ]
        })
        .hover(mix(neon, pale, pick(cx, 0.18, 0.15)))
        .press(neon)
}

// ━━━ 具名面（CellCode surface 的 floating · well · stat）：底、边、影一次给齐，角按注里的档由调用方给。trough、lifted 与 sunken 在 Cell 没有宿主（无凹槽轨道、无拖拽排序），不留 ━━━

/// 浮在内容上的卡（CellCode floating）：card 底、强发丝线、float 全副影。角由调用方给。宿主：地图图钉的封面框、减少透明度时退回实心的玻璃卡。
pub fn floating(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::CARD, cx))
        .border(1., hairline_strong(cx))
        .shadows(float(cx))
}

/// 卡里凹下去的一块（CellCode well：任务书原文、代码片段）：muted 洗色底、发丝线。角取 radius::MD。宿主：资料表单里可复制的值。
pub fn well(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::MUTED, cx))
        .border(1., hairline(cx))
}

/// 凸起的读数签（CellCode stat）：segment-thumb（CellCode tab-thumb）底、发丝线、raised 影，子元素裁进签角。角取 radius::MD。宿主：应用后台指标带里选中的那格。
pub fn stat(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::SEGMENT_THUMB, cx))
        .border(1., hairline(cx))
        .shadows(raised(cx))
        .clip()
}

/// 媒体白钮的皮：静止透明，悬停 media-control、按下 media-control-hover，菜单开着常亮；字色另取 INVERSE。
pub fn media_button(disabled: bool, pressed: bool, cx: &App) -> Look {
    let look = if pressed {
        Look::new().fill(ink(c::MEDIA_CONTROL, cx))
    } else {
        Look::new()
    };
    if disabled {
        look
    } else {
        look.hover(ink(c::MEDIA_CONTROL, cx))
            .press(ink(c::MEDIA_CONTROL_HOVER, cx))
    }
}

/// 黑玻璃：Backdrop 模糊 + media-bar 底 + 发丝边，控制卡、圆钮、缩放胶囊与菜单同一张皮；减少透明度时退回实底。
pub fn media_glass(rounding: Rounding, cx: &App) -> Div {
    let access = Access::of(cx);
    let bar = ink(c::MEDIA_BAR, cx);
    let fill = if access.reduce_transparency {
        Hsla { a: 1., ..bar }
    } else {
        bar
    };
    let (edge, edge_color) = if access.increase_contrast {
        (
            G::OUTLINE_WIDTH,
            ink_alpha(c::INVERSE, G::OUTLINE_OPACITY, cx),
        )
    } else {
        (0.5, ink(c::MEDIA_BAR_EDGE, cx))
    };
    let tint = Look::new().fill(fill).border(edge, edge_color);
    div()
        .relative()
        .text_color(ink(c::INVERSE, cx))
        .child(Backdrop::new(V::BAR_BLUR).rounding(rounding))
        .child(div().absolute().inset_0().surface(rounding, tint))
}

/// 实体纸面压印凹陷槽（Letterpress Debossed Well，与 web chat/file-art.tsx 底部超椭圆凹槽光学同构）：
/// 槽底上深下略亮纵向渐变 + 上内压暗影 + 内壁细边 + 下唇亮反光边，零凸起。
pub fn debossed_well(base: Hsla, solid: bool, cx: &App) -> Look {
    let scrim = ink(c::MEDIA_STAGE, cx);
    let top_fill = if solid {
        mix(base, scrim, 0.18)
    } else {
        base
    };
    Look::new()
        .fill(linear_gradient(
            180.,
            linear_color_stop(top_fill, 0.),
            linear_color_stop(base, 1.),
        ))
        .shadows([
            shadow(
                0.,
                1.4,
                2.2,
                0.,
                ink_alpha(c::MEDIA_STAGE, if solid { 0.34 } else { 0.18 }, cx),
                true,
            ),
            shadow(
                0.,
                0.,
                0.,
                0.75,
                ink_alpha(c::MEDIA_STAGE, if solid { 0.16 } else { 0.10 }, cx),
                true,
            ),
            shadow(
                0.,
                0.9,
                0.,
                0.,
                ink_alpha(c::INVERSE, if solid { 0.45 } else { 0.65 }, cx),
                false,
            ),
        ])
}
