// [INPUT]: 依赖 gpui-kit（gpui 的 div、svg、Hsla、ElementId），serde（Serialize / Deserialize 供宿主本地持久化已连接平台），components::button 的 OnClick，components::cell_unit 的 CellUnit 与 CellUnitBrandColor，foundation::palette（BRAND_*、INVERSE、SCRIM）与 foundation::theme::{ink, ink_alpha}，foundation::icons::Assets（已注册 cell-ui/icons/brand/social/*.svg 全部 16 枚原生矢量）。
// [OUTPUT]: 提供 SocialBrand（16 枚外部社媒平台枚举：id / name）与 BrandTile（44×44 1:1 发光厚度品牌瓦）。
// [POS]: components 层的外部品牌标志模块（brand），web ui/brand-tile.tsx 的逐项同构：消费 ui/icons/brand/social/ 16 枚原生 Simple Icons / RemixIcon 矢量 SVG，经 CellUnit 统一赋予立体厚度与品牌外晕。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::components::{
    button::OnClick,
    cell_unit::{CellUnitBrandColor, CellUnit},
};
use crate::foundation::{
    palette as c,
    theme::{ink, ink_alpha},
};
use crate::primitives::dsl::*;

/// 16 枚外部社媒平台标识（源 SVG 位于 ui/icons/brand/social/<id>.svg）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SocialBrand {
    Xiaohongshu,
    Douyin,
    X,
    Youtube,
    Instagram,
    Tiktok,
    WechatMp,
    Bilibili,
    WechatChannels,
    Weibo,
    Kuaishou,
    Zhihu,
    Threads,
    Linkedin,
    Facebook,
    Reddit,
}

impl SocialBrand {
    /// 平台 kebab-case 唯一标识（与 SVG 文件名同名）
    pub const fn id(self) -> &'static str {
        match self {
            Self::Xiaohongshu => "xiaohongshu",
            Self::Douyin => "douyin",
            Self::X => "x",
            Self::Youtube => "youtube",
            Self::Instagram => "instagram",
            Self::Tiktok => "tiktok",
            Self::WechatMp => "wechat-mp",
            Self::Bilibili => "bilibili",
            Self::WechatChannels => "wechat-channels",
            Self::Weibo => "weibo",
            Self::Kuaishou => "kuaishou",
            Self::Zhihu => "zhihu",
            Self::Threads => "threads",
            Self::Linkedin => "linkedin",
            Self::Facebook => "facebook",
            Self::Reddit => "reddit",
        }
    }

    /// 平台规范展示名（中性英文官方名，业务层可按需经 CCi18N 覆写）
    pub const fn name(self) -> &'static str {
        match self {
            Self::Xiaohongshu => "Xiaohongshu",
            Self::Douyin => "Douyin",
            Self::X => "X",
            Self::Youtube => "YouTube",
            Self::Instagram => "Instagram",
            Self::Tiktok => "TikTok",
            Self::WechatMp => "WeChat Official",
            Self::Bilibili => "Bilibili",
            Self::WechatChannels => "WeChat Channels",
            Self::Weibo => "Weibo",
            Self::Kuaishou => "Kuaishou",
            Self::Zhihu => "Zhihu",
            Self::Threads => "Threads",
            Self::Linkedin => "LinkedIn",
            Self::Facebook => "Facebook",
            Self::Reddit => "Reddit",
        }
    }

    /// 资源源 Assets 里的 SVG 路径（brand/social/<id>.svg）
    const fn svg_path(self) -> &'static str {
        match self {
            Self::Xiaohongshu => "brand/social/xiaohongshu.svg",
            Self::Douyin => "brand/social/douyin.svg",
            Self::X => "brand/social/x.svg",
            Self::Youtube => "brand/social/youtube.svg",
            Self::Instagram => "brand/social/instagram.svg",
            Self::Tiktok => "brand/social/tiktok.svg",
            Self::WechatMp => "brand/social/wechat-mp.svg",
            Self::Bilibili => "brand/social/bilibili.svg",
            Self::WechatChannels => "brand/social/wechat-channels.svg",
            Self::Weibo => "brand/social/weibo.svg",
            Self::Kuaishou => "brand/social/kuaishou.svg",
            Self::Zhihu => "brand/social/zhihu.svg",
            Self::Threads => "brand/social/threads.svg",
            Self::Linkedin => "brand/social/linkedin.svg",
            Self::Facebook => "brand/social/facebook.svg",
            Self::Reddit => "brand/social/reddit.svg",
        }
    }

    /// 视觉光学比例微调系数
    const fn glyph_scale(self) -> f32 {
        match self {
            Self::Xiaohongshu => 1.38,
            Self::Douyin => 0.96,
            Self::X => 0.90,
            Self::Youtube => 1.10,
            Self::Instagram => 0.96,
            Self::Tiktok => 0.96,
            Self::WechatMp => 1.08,
            Self::Bilibili => 1.06,
            Self::WechatChannels => 1.05,
            Self::Weibo => 1.06,
            Self::Kuaishou => 1.02,
            Self::Zhihu => 1.00,
            Self::Threads => 0.98,
            Self::Linkedin => 0.96,
            Self::Facebook => 1.00,
            Self::Reddit => 1.06,
        }
    }

    /// 官方商标品牌底色与前景色（全量读取 tokens/common.yaml 生成的 palette::BRAND_* 与 INVERSE/SCRIM）
    fn brand_color(self, cx: &App) -> CellUnitBrandColor {
        let (bg_tone, ink_tone) = match self {
            Self::Xiaohongshu => (c::BRAND_XIAOHONGSHU, c::INVERSE),
            Self::Douyin => (c::BRAND_DOUYIN, c::INVERSE),
            Self::X => (c::BRAND_X, c::INVERSE),
            Self::Youtube => (c::BRAND_YOUTUBE, c::INVERSE),
            Self::Instagram => (c::BRAND_INSTAGRAM, c::INVERSE),
            Self::Tiktok => (c::BRAND_TIKTOK, c::INVERSE),
            Self::WechatMp => (c::BRAND_WECHAT_MP, c::INVERSE),
            Self::Bilibili => (c::BRAND_BILIBILI, c::INVERSE),
            Self::WechatChannels => (c::BRAND_WECHAT_CHANNELS, c::SCRIM),
            Self::Weibo => (c::BRAND_WEIBO, c::INVERSE),
            Self::Kuaishou => (c::BRAND_KUAISHOU, c::INVERSE),
            Self::Zhihu => (c::BRAND_ZHIHU, c::INVERSE),
            Self::Threads => (c::BRAND_THREADS, c::INVERSE),
            Self::Linkedin => (c::BRAND_LINKEDIN, c::INVERSE),
            Self::Facebook => (c::BRAND_FACEBOOK, c::INVERSE),
            Self::Reddit => (c::BRAND_REDDIT, c::INVERSE),
        };
        CellUnitBrandColor::new(ink(bg_tone, cx), ink(ink_tone, cx))
    }
}

/// 原生官方品牌单色遮罩矢标（GPUI svg 按 alpha mask 渲染并染 color，零形变）
#[derive(IntoElement)]
struct SocialBrandGlyph {
    brand: SocialBrand,
    size: f32,
    color: Hsla,
}

impl SocialBrandGlyph {
    /// 以平台与染色前景色造一枚矢标（缺省 20px）
    fn new(brand: SocialBrand, color: Hsla) -> Self {
        Self {
            brand,
            size: 20.0,
            color,
        }
    }

    /// 基准尺寸（自动乘 brand.glyph_scale() 取整）
    fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for SocialBrandGlyph {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let scaled = (self.size * self.brand.glyph_scale()).round().max(10.);
        svg()
            .path(self.brand.svg_path())
            .size(px(scaled))
            .flex_none()
            .text_color(self.color)
    }
}

/// 外部品牌 1:1 发光厚度瓦（缺省 44×44）：原生官方品牌 Logo + CellUnit 统一厚度光效材质
#[derive(IntoElement)]
pub struct BrandTile {
    id: ElementId,
    brand: SocialBrand,
    size: f32,
    on_click: Option<OnClick>,
}

impl BrandTile {
    /// 以 id 与平台造一枚 44×44 品牌瓦。
    pub fn new(id: impl Into<ElementId>, brand: SocialBrand) -> Self {
        Self {
            id: id.into(),
            brand,
            size: CellUnit::DEFAULT_SIZE,
            on_click: None,
        }
    }

    /// 1:1 图标边长（缺省 44）
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// 可选点击回调
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for BrandTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.brand.brand_color(cx);
        let glyph_base = (self.size * 0.45).round();
        let glyph_shadow = ink_alpha(c::SCRIM, 0.18, cx);
        let layered_glyph = center()
            .relative()
            .child(
                div().absolute().top(px(1.0)).left_0().child(
                    SocialBrandGlyph::new(self.brand, glyph_shadow).size(glyph_base),
                ),
            )
            .child(
                div().relative().child(
                    SocialBrandGlyph::new(self.brand, color.ink).size(glyph_base),
                ),
            );
        let mut unit = CellUnit::new(self.id)
            .size(self.size)
            .brand_color(color)
            .custom_icon(layered_glyph);
        if let Some(f) = self.on_click {
            unit = unit.on_click(move |e, w, cx| f(e, w, cx));
        }
        unit
    }
}
