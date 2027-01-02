use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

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
        if let Some((_, bytes)) = SITE_ICON_ASSETS
            .iter()
            .find(|(asset_path, _)| *asset_path == path)
        {
            return Ok(Some(Cow::Borrowed(*bytes)));
        }
        if let Some(bytes) = crate::cell_bridge::resolve_hugeicon_svg(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        cell_ui::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut assets = cell_ui::Assets.list(path)?;
        for &(site_path, _) in SITE_ICON_ASSETS {
            if site_path.starts_with(path) {
                let shared: SharedString = site_path.into();
                if !assets.contains(&shared) {
                    assets.push(shared);
                }
            }
        }
        if "branding/logo.svg".starts_with(path) {
            let shared: SharedString = "branding/logo.svg".into();
            if !assets.contains(&shared) {
                assets.push(shared);
            }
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

    fn assert_svg_rasterizes(renderer: &SvgRenderer, path: &str, bytes: &[u8]) {
        assert!(
            bytes.windows(4).any(|window| window == b"<svg"),
            "icon asset is not svg: {path}"
        );
        assert!(
            bytes.windows(12).any(|window| window == b"currentColor"),
            "icon asset must use currentColor: {path}"
        );
        let parsed = renderer
            .parse_svg(bytes)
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
        assert!(non_empty, "icon rasterized to empty pixels: {path}");
    }

    #[test]
    fn mapped_verge_and_cell_icons_load_hugeicons_svg_and_rasterize() {
        let renderer = SvgRenderer::new(Arc::new(Assets));

        // Legacy gpui-kit / Verge icon paths that map directly through `resolve_hugeicon_svg`.
        let mapped_paths = [
            AssetIcon::ArrowRight.path(),
            AssetIcon::ArrowUpDown.path(),
            AssetIcon::ChevronsDownUp.path(),
            AssetIcon::ChevronsUpDown.path(),
            AssetIcon::CircleAlert.path(),
            AssetIcon::CircleStop.path(),
            AssetIcon::Clock.path(),
            AssetIcon::EyeOff.path(),
            AssetIcon::Gauge.path(),
            AssetIcon::Layers.path(),
            AssetIcon::LayoutList.path(),
            AssetIcon::LocateFixed.path(),
            AssetIcon::Play.path(),
            AssetIcon::RefreshCw.path(),
            AssetIcon::Table2.path(),
            AssetIcon::Trash.path(),
            AssetIcon::Zap.path(),
            IconName::BookOpen.path(),
            IconName::Bot.path(),
            IconName::Check.path(),
            IconName::ChevronDown.path(),
            IconName::ChevronLeft.path(),
            IconName::ChevronRight.path(),
            IconName::ChevronUp.path(),
            IconName::CircleCheck.path(),
            IconName::CircleX.path(),
            IconName::Close.path(),
            IconName::Copy.path(),
            IconName::ExternalLink.path(),
            IconName::Eye.path(),
            IconName::File.path(),
            IconName::FileText.path(),
            IconName::Github.path(),
            IconName::Globe.path(),
            IconName::Inbox.path(),
            IconName::Info.path(),
            IconName::Inspector.path(),
            IconName::LayoutDashboard.path(),
            IconName::Loader.path(),
            IconName::Maximize.path(),
            IconName::Minimize.path(),
            IconName::Minus.path(),
            IconName::Moon.path(),
            IconName::Network.path(),
            IconName::Palette.path(),
            IconName::PanelLeft.path(),
            IconName::PanelLeftClose.path(),
            IconName::PanelLeftOpen.path(),
            IconName::Pause.path(),
            IconName::Plus.path(),
            IconName::RotateCw.path(),
            IconName::Search.path(),
            IconName::Settings.path(),
            IconName::Settings2.path(),
            IconName::SquareTerminal.path(),
            IconName::Star.path(),
            IconName::Sun.path(),
            IconName::TriangleAlert.path(),
            IconName::User.path(),
        ];
        for path in mapped_paths {
            let expected = crate::cell_bridge::resolve_hugeicon_svg(path.as_ref())
                .unwrap_or_else(|| panic!("expected Hugeicon mapping for {path}"));
            let loaded = Assets
                .load(path.as_ref())
                .expect("asset load should not error")
                .unwrap_or_else(|| panic!("missing icon asset: {path}"));
            assert_eq!(loaded.as_ref(), expected);
            assert_svg_rasterizes(&renderer, path.as_ref(), loaded.as_ref());
        }

        // Canonical Cell Hugeicons load directly via `cell_ui::Assets`.
        let cell_icons = [
            cell_ui::Icon::Dashboard,
            cell_ui::Icon::Globe,
            cell_ui::Icon::FileText,
            cell_ui::Icon::BookOpen,
            cell_ui::Icon::Network,
            cell_ui::Icon::Bolt,
            cell_ui::Icon::Inspect,
            cell_ui::Icon::SquareTerminal,
            cell_ui::Icon::Settings,
            cell_ui::Icon::Palette,
            cell_ui::Icon::SidebarOpen,
            cell_ui::Icon::SidebarClose,
            cell_ui::Icon::Spinner,
        ];
        for icon in cell_icons {
            let path = icon.path();
            let loaded = Assets
                .load(path)
                .expect("cell icon load should not error")
                .unwrap_or_else(|| panic!("missing cell icon: {path}"));
            assert_eq!(loaded.as_ref(), icon.bytes());
            assert_svg_rasterizes(&renderer, path, loaded.as_ref());
        }

        // Cell brand mark and flags are served through `cell_ui::Assets`.
        let cell_mark = Assets
            .load("brand/cell-mark.png")
            .expect("cell mark load should not error")
            .expect("brand/cell-mark.png must exist");
        assert!(!cell_mark.is_empty());
        let flags = Assets.list("flags/").expect("list Cell flags");
        assert!(!flags.is_empty(), "Cell flags must be exposed via Assets");

        // Verge branding logo remains untouched.
        let logo = Assets
            .load("branding/logo.svg")
            .expect("logo load should not error")
            .expect("branding/logo.svg must exist");
        assert!(logo.windows(4).any(|window| window == b"<svg"));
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
            assert_svg_rasterizes(&renderer, path, bytes.as_ref());
        }
    }
}
