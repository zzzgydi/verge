use gpui_kit::{AssetSource, SharedString};
use std::borrow::Cow;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        ArrowUpDown,
        ChevronsDownUp,
        CircleAlert,
        CircleStop,
        Clock,
        Gauge,
        Layers,
        LayoutList,
        LocateFixed,
        Play,
        RefreshCw,
        SignalHigh,
        SignalLow,
        SignalMedium,
        Table2,
        Trash,
        Zap,
    ]
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "branding/logo.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../assets/branding/logo.svg"
            ))));
        }
        if let Some(icon) = ExtraIcons.load(path)? {
            return Ok(Some(icon));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut assets = gpui_kit::assets::Assets.list(path)?;
        for extra in ExtraIcons.list(path)? {
            if !assets.contains(&extra) {
                assets.push(extra);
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
    use super::*;
    use gpui_kit::assets::{IconName as AssetIcon, IconNamed as _};
    use gpui_kit::component::IconName;

    #[test]
    fn all_referenced_icons_load_svg_bytes() {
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
            let bytes = Assets
                .load(path.as_ref())
                .expect("asset load should not error")
                .unwrap_or_else(|| panic!("missing icon asset: {path}"));
            assert!(
                bytes.windows(4).any(|window| window == b"<svg"),
                "icon asset is not svg: {path}"
            );
        }

        let component_icons = [
            IconName::ArrowDown,
            IconName::ArrowLeft,
            IconName::ArrowRight,
            IconName::ArrowUp,
            IconName::BookOpen,
            IconName::Bot,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::ChevronUp,
            IconName::Close,
            IconName::Copy,
            IconName::Ellipsis,
            IconName::File,
            IconName::FileText,
            IconName::Globe,
            IconName::Info,
            IconName::LayoutDashboard,
            IconName::LoaderCircle,
            IconName::Moon,
            IconName::Network,
            IconName::Palette,
            IconName::PanelLeftClose,
            IconName::PanelLeftOpen,
            IconName::Pause,
            IconName::Plus,
            IconName::Redo,
            IconName::RotateCw,
            IconName::Search,
            IconName::Settings,
            IconName::Settings2,
            IconName::SquareTerminal,
            IconName::Sun,
        ];
        for icon in component_icons {
            let path = icon.path();
            let bytes = Assets
                .load(path.as_ref())
                .expect("asset load should not error")
                .unwrap_or_else(|| panic!("missing component icon asset: {path}"));
            assert!(
                bytes.windows(4).any(|window| window == b"<svg"),
                "component icon asset is not svg: {path}"
            );
        }
    }
}
