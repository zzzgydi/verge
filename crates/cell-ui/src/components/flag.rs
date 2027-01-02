// [INPUT]: 依赖 foundation::flags 的 path（地区码 → 资源路径），foundation 的 palette（FIELD_BORDER）、theme::ink 与 tokens（auth::FLAG_HEIGHT、auth::FIELD_BORDER、radius::XS）；依赖 gpui-kit 的 div、img、px；依赖 primitives::surface 的 Look、Rounding、SurfaceExt（平滑角的面，clip 把旗图裁进同一条角）。
// [OUTPUT]: 提供 flag（地区码 → 3:2 圆角彩色国旗元素，认不出即 None）。
// [POS]: components 层的国旗原语，web ui/flag.tsx、iOS CCFlag 与 Android ccFlagRes 的桌面同形。号码页与国家浮层共用：缺旗即不画，不退回 Unicode。系统 emoji 旗各端长相不一，所以不用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{flags, palette as c, theme::ink, tokens};
use crate::primitives::surface::{Look, Rounding, SurfaceExt};

/// 一面 3:2 的圆角国旗：边长与圆角取令牌，白底旗靠一道 fieldBorder 发丝立住
pub fn flag(region: &str, cx: &App) -> Option<AnyElement> {
    let path = flags::path(region)?;
    let height = tokens::auth::FLAG_HEIGHT;
    let width = height * 3. / 2.;
    let radius = tokens::radius::XS;
    Some(
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .child(img(path).w_full().h_full())
            // 旗图裁进面的平滑角（CellCode 角），图与发丝同一条角
            .surface(
                Rounding::squircle(radius),
                Look::new()
                    .clip()
                    .border(tokens::auth::FIELD_BORDER, ink(c::FIELD_BORDER, cx)),
            )
            .into_any_element(),
    )
}
