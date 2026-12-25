use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

use crate::kubai_icons::{
    DEFAULT_STROKE_WIDTH, KUBAI_ASSET_PATHS, build_static_svg, resolve_asset_path,
};

pub struct Assets;

const SITE_ICON_ASSETS: &[(&str, &[u8])] = &[
    (
        "icons/sites/cloudflare.svg",
        include_bytes!("../../../assets/icons/sites/cloudflare.svg"),
    ),
    (
        "icons/sites/github.svg",
        include_bytes!("../../../assets/icons/sites/github.svg"),
    ),
    (
        "icons/sites/google.svg",
        include_bytes!("../../../assets/icons/sites/google.svg"),
    ),
    (
        "icons/sites/youtube.svg",
        include_bytes!("../../../assets/icons/sites/youtube.svg"),
    ),
    (
        "icons/sites/apple.svg",
        include_bytes!("../../../assets/icons/sites/apple.svg"),
    ),
    (
        "icons/sites/openai.svg",
        include_bytes!("../../../assets/icons/sites/openai.svg"),
    ),
    (
        "icons/sites/claude.svg",
        include_bytes!("../../../assets/icons/sites/claude.svg"),
    ),
    (
        "icons/sites/meta.svg",
        include_bytes!("../../../assets/icons/sites/meta.svg"),
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "branding/logo.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../assets/branding/logo.svg"
            ))));
        }
        if path == "icons/github.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../assets/icons/github.svg"
            ))));
        }
        if let Some((_, bytes)) = SITE_ICON_ASSETS
            .iter()
            .find(|(asset_path, _)| *asset_path == path)
        {
            return Ok(Some(Cow::Borrowed(*bytes)));
        }
        if let Some((icon, variant)) = resolve_asset_path(path) {
            let svg = build_static_svg(icon.def(), variant, DEFAULT_STROKE_WIDTH);
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut assets = gpui_kit::assets::Assets.list(path)?;
        for &kubai_path in KUBAI_ASSET_PATHS {
            if kubai_path.starts_with(path) {
                let shared: SharedString = kubai_path.into();
                if !assets.contains(&shared) {
                    assets.push(shared);
                }
            }
        }
        for &(site_path, _) in SITE_ICON_ASSETS {
            if site_path.starts_with(path) {
                let shared: SharedString = site_path.into();
                if !assets.contains(&shared) {
                    assets.push(shared);
                }
            }
        }
        if "branding/logo.svg".starts_with(path) {
            assets.push("branding/logo.svg".into());
        }
        Ok(assets)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use gpui_kit::assets::{IconName as AssetIcon, IconNamed as _};
    use gpui_kit::component::IconName;
    use gpui_kit::{DevicePixels, Size, SvgRenderer, SvgSize};

    fn assert_kubai_static_icon(renderer: &SvgRenderer, path: &str) {
        assert!(
            resolve_asset_path(path).is_some(),
            "icon path must resolve to Kubai Line (no Lucide fallback): {path}"
        );
        let bytes = Assets
            .load(path)
            .expect("asset load should not error")
            .unwrap_or_else(|| panic!("missing icon asset: {path}"));
        assert!(
            bytes.windows(4).any(|window| window == b"<svg"),
            "icon asset is not svg: {path}"
        );
        assert!(
            bytes.windows(12).any(|window| window == b"currentColor"),
            "Kubai static icon must use currentColor: {path}"
        );
        let parsed = renderer
            .parse_svg(&bytes)
            .unwrap_or_else(|err| panic!("usvg failed to parse {path}: {err}"));
        let rendered = renderer
            .render_parsed(
                &parsed,
                SvgSize::ExactSize(Size::new(DevicePixels(32), DevicePixels(32))),
            )
            .unwrap_or_else(|err| panic!("resvg failed to rasterize {path}: {err}"));
        let non_empty = rendered
            .as_bytes(0)
            .expect("rendered frame bytes")
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0);
        assert!(
            non_empty,
            "Kubai static icon rasterized to empty pixels: {path}"
        );
    }

    #[test]
    fn all_referenced_icons_load_kubai_svg_and_rasterize() {
        let renderer = SvgRenderer::new(Arc::new(Assets));

        let extra_icons = [
            AssetIcon::ArrowRight,
            AssetIcon::ArrowUpDown,
            AssetIcon::ChevronsDownUp,
            AssetIcon::ChevronsUpDown,
            AssetIcon::CircleAlert,
            AssetIcon::CircleStop,
            AssetIcon::Clock,
            AssetIcon::EyeOff,
            AssetIcon::Gauge,
            AssetIcon::Layers,
            AssetIcon::LayoutList,
            AssetIcon::LocateFixed,
            AssetIcon::Play,
            AssetIcon::RefreshCw,
            AssetIcon::SignalHigh,
            AssetIcon::SignalLow,
            AssetIcon::SignalMedium,
            AssetIcon::Table2,
            AssetIcon::Trash,
            AssetIcon::Zap,
        ];
        for icon in extra_icons {
            let path = icon.path();
            assert_kubai_static_icon(&renderer, path.as_ref());
        }

        let component_icons = [
            IconName::ArrowDown,
            IconName::ArrowLeft,
            IconName::ArrowRight,
            IconName::ArrowUp,
            IconName::Asterisk,
            IconName::Ban,
            IconName::BookOpen,
            IconName::Bot,
            IconName::Calendar,
            IconName::CaseSensitive,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronLeft,
            IconName::ChevronRight,
            IconName::ChevronUp,
            IconName::ChevronsUpDown,
            IconName::CircleCheck,
            IconName::CircleX,
            IconName::Close,
            IconName::Copy,
            IconName::Ellipsis,
            IconName::ExternalLink,
            IconName::Eye,
            IconName::EyeOff,
            IconName::File,
            IconName::FileText,
            IconName::Github,
            IconName::Globe,
            IconName::Inbox,
            IconName::Info,
            IconName::Inspector,
            IconName::LayoutDashboard,
            IconName::Loader,
            IconName::LoaderCircle,
            IconName::Maximize,
            IconName::Mic,
            IconName::Minimize,
            IconName::Minus,
            IconName::Moon,
            IconName::Network,
            IconName::Palette,
            IconName::PanelBottom,
            IconName::PanelBottomOpen,
            IconName::PanelLeft,
            IconName::PanelLeftClose,
            IconName::PanelLeftOpen,
            IconName::PanelRight,
            IconName::PanelRightClose,
            IconName::PanelRightOpen,
            IconName::Pause,
            IconName::Play,
            IconName::Plus,
            IconName::Redo,
            IconName::RefreshCw,
            IconName::Replace,
            IconName::RotateCw,
            IconName::Search,
            IconName::Settings,
            IconName::Settings2,
            IconName::SortAscending,
            IconName::SortDescending,
            IconName::Square,
            IconName::SquareTerminal,
            IconName::Star,
            IconName::StarFill,
            IconName::Sun,
            IconName::TriangleAlert,
            IconName::Undo2,
            IconName::User,
            IconName::WholeWord,
            IconName::WindowClose,
            IconName::WindowMaximize,
            IconName::WindowMinimize,
            IconName::WindowRestore,
        ];
        for icon in component_icons {
            let path = icon.path();
            assert_kubai_static_icon(&renderer, path.as_ref());
        }

        // Also verify every bundled gpui-component default icon resolves to Kubai Line.
        for default_path in gpui_kit::assets::Assets
            .list("icons/")
            .expect("list default component icons")
        {
            assert_kubai_static_icon(&renderer, default_path.as_ref());
        }

        // Branding logo remains untouched.
        let logo = Assets
            .load("branding/logo.svg")
            .expect("logo load should not error")
            .expect("branding/logo.svg must exist");
        assert!(logo.windows(4).any(|window| window == b"<svg"));

        let github = Assets
            .load("icons/github.svg")
            .expect("github icon load should not error")
            .expect("icons/github.svg must exist");
        assert_eq!(
            github.as_ref(),
            include_bytes!("../../../assets/icons/github.svg").as_slice()
        );
    }

    #[test]
    fn builtin_site_brand_icons_load_and_rasterize() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        for &(path, expected) in SITE_ICON_ASSETS {
            let bytes = Assets
                .load(path)
                .expect("site brand icon load should not error")
                .unwrap_or_else(|| panic!("missing site brand icon: {path}"));
            assert_eq!(bytes.as_ref(), expected);
            assert!(
                bytes.windows(4).any(|window| window == b"<svg"),
                "site brand icon is not svg: {path}"
            );
            assert!(
                bytes.windows(12).any(|window| window == b"currentColor"),
                "site brand icon must use currentColor: {path}"
            );
            let parsed = renderer
                .parse_svg(&bytes)
                .unwrap_or_else(|err| panic!("usvg failed to parse {path}: {err}"));
            let rendered = renderer
                .render_parsed(
                    &parsed,
                    SvgSize::ExactSize(Size::new(DevicePixels(32), DevicePixels(32))),
                )
                .unwrap_or_else(|err| panic!("resvg failed to rasterize {path}: {err}"));
            let non_empty = rendered
                .as_bytes(0)
                .expect("rendered frame bytes")
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 0);
            assert!(
                non_empty,
                "site brand icon rasterized to empty pixels: {path}"
            );
        }
    }
}
