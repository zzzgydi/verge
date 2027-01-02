// [INPUT]: 依赖 cell-ui/icons/brand/social 的 16 枚社媒品牌矢量，cell-ui/desktop/cells/*.png（scripts/cell-logos.ts 写出的细胞位图）。
// [OUTPUT]: 提供 all（全部「资源路径 → 字节」条目）。
// [POS]: foundation 层的品牌矢量与细胞位图数据面：icons 的 Assets 经它注册资源，组件按路径取图。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

/// 16 枚外部社媒原生官方品牌矢量（源：ui/icons/brand/social/*.svg，Simple Icons / RemixIcon）
const SOCIAL_BRAND_ASSETS: &[(&str, &[u8])] = &[
    (
        "brand/social/xiaohongshu.svg",
        include_bytes!("../../icons/social/xiaohongshu.svg"),
    ),
    (
        "brand/social/douyin.svg",
        include_bytes!("../../icons/social/douyin.svg"),
    ),
    (
        "brand/social/x.svg",
        include_bytes!("../../icons/social/x.svg"),
    ),
    (
        "brand/social/youtube.svg",
        include_bytes!("../../icons/social/youtube.svg"),
    ),
    (
        "brand/social/instagram.svg",
        include_bytes!("../../icons/social/instagram.svg"),
    ),
    (
        "brand/social/tiktok.svg",
        include_bytes!("../../icons/social/tiktok.svg"),
    ),
    (
        "brand/social/wechat-mp.svg",
        include_bytes!("../../icons/social/wechat-mp.svg"),
    ),
    (
        "brand/social/bilibili.svg",
        include_bytes!("../../icons/social/bilibili.svg"),
    ),
    (
        "brand/social/wechat-channels.svg",
        include_bytes!("../../icons/social/wechat-channels.svg"),
    ),
    (
        "brand/social/weibo.svg",
        include_bytes!("../../icons/social/weibo.svg"),
    ),
    (
        "brand/social/kuaishou.svg",
        include_bytes!("../../icons/social/kuaishou.svg"),
    ),
    (
        "brand/social/zhihu.svg",
        include_bytes!("../../icons/social/zhihu.svg"),
    ),
    (
        "brand/social/threads.svg",
        include_bytes!("../../icons/social/threads.svg"),
    ),
    (
        "brand/social/linkedin.svg",
        include_bytes!("../../icons/social/linkedin.svg"),
    ),
    (
        "brand/social/facebook.svg",
        include_bytes!("../../icons/social/facebook.svg"),
    ),
    (
        "brand/social/reddit.svg",
        include_bytes!("../../icons/social/reddit.svg"),
    ),
];

/// 6 枚官方与即将推出细胞的 PNG 图标位图（源：cell-ui/desktop/cells/*.png，由 scripts/cell-logos.ts 写出）
const CELL_LOGO_ASSETS: &[(&str, &[u8])] = &[
    ("cells/dating.png", include_bytes!("../../cells/dating.png")),
    ("cells/channels.png", include_bytes!("../../cells/channels.png")),
    ("cells/activities.png", include_bytes!("../../cells/activities.png")),
    ("cells/travel.png", include_bytes!("../../cells/travel.png")),
    ("cells/jobs.png", include_bytes!("../../cells/jobs.png")),
    ("cells/rentals.png", include_bytes!("../../cells/rentals.png")),
];

/// 两张表的全部条目
pub(crate) fn all() -> impl Iterator<Item = &'static (&'static str, &'static [u8])> {
    SOCIAL_BRAND_ASSETS.iter().chain(CELL_LOGO_ASSETS)
}
