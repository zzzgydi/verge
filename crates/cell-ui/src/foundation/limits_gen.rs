//! 生成物：cell-architecture/truth/limits/gen.ts 由 cell-architecture/truth/limits/limits.yaml 推出，不手改；改上限改 limits.yaml 后跑 bun cell-architecture/truth/limits/gen.ts
//! 全产品限额与配额的值：值只在 cell-architecture/truth/limits/limits.yaml，环境变量只作运维覆写。
#![allow(dead_code)]

/// 一条用户举报的可选补充说明字数上限（chars · per-request）
pub const EDGE_USER_REPORT_NOTE_MAX: u64 = 500;

/// 运营者写的一条缘由的字数上限。封禁的缘由会投影给核心，再随断线告诉本人；核心拒收更长的，那一行投影就成了死信（chars · per-request）
pub const EDGE_MODERATION_REASON_MAX: u64 = 256;

/// 系统通知标题的字数上限，契约 AdminNoticeBody.title 同值，管理台的输入框到此为止（chars · per-request）
pub const EDGE_NOTICE_TITLE_MAX: u64 = 120;

/// 系统通知正文的字数上限，契约 AdminNoticeBody.text 同值，管理台的输入框到此为止（chars · per-request）
pub const EDGE_NOTICE_TEXT_MAX: u64 = 2000;

/// 一条朋友圈正文的字数上限，按 Unicode 码点数：发帖路径按它判限；撰写页超出即标红、不许发（chars · per-request）
pub const EDGE_MOMENT_TEXT_MAX: u64 = 2000;

/// 单条分组动态去重后的可见联系人上限（entries · per-request）
pub const EDGE_MOMENT_AUDIENCE_MAX: u64 = 10_000;

/// 单条朋友圈图片与视频合计上限，按选择顺序混排（entries · per-request）
pub const EDGE_MOMENT_MEDIA_MAX: u64 = 12;

/// 一个活动标题的字数上限：官方细胞与四端表单按它判限（chars · per-request）
pub const EDGE_ACTIVITY_TITLE_MAX: u64 = 100;

/// 一个活动简介的字数上限：官方细胞与四端表单按它判限（chars · per-request）
pub const EDGE_ACTIVITY_DESCRIPTION_MAX: u64 = 4000;

/// 一个活动人数限制的上限：官方细胞与四端表单同判；人数限制只数已参加的人（含主办人），待审批与已拒绝不计（members · per-object）
pub const EDGE_ACTIVITY_CAPACITY_MAX: u64 = 10_000;

/// 个人简介的字数上限，去首尾空白后按 Unicode 码点计：Go 的 rune、PG 的 char_length、Swift 的 unicodeScalars、Kotlin 的 codePointCount、JS 与 ArkTS 的 Array.from。im_edge.profiles.bio 的 CHECK 与 agent.proto 的 CEL 同值（chars · per-request）
pub const EDGE_PROFILE_BIO_MAX: u64 = 240;

/// 单条活动群发公告标题的最大字符数（按 rune 计）（chars · per-request）
pub const EDGE_ACTIVITY_BLAST_TITLE_MAX: u64 = 120;

/// 单条活动群发公告正文的最大字符数（按 rune 计）（chars · per-request）
pub const EDGE_ACTIVITY_BLAST_BODY_MAX: u64 = 2000;

/// 官方细胞一段短视频的字节上限（30 MiB）：朋友圈的影片与活动地点的指路视频；上传超过即拒，端上传之前先比（bytes · per-object）
pub const MEDIA_FILM_MAX_BYTES: u64 = 31_457_280;

/// 图片内存缓存（按解码后字节计成本）占进程可用内存的份额：iOS 取 os_proc_available_memory，Android 取 memoryClass（factor · per-process）
pub const DEVICE_IMAGE_CACHE_FRACTION: f64 = 0.125;

/// 图片内存缓存的封顶；iOS 读不到可用内存（模拟器）即按它（mib · per-process）
pub const DEVICE_IMAGE_CACHE_MAX_MIB: u64 = 64;

/// 进后台时图片缓存留下的份额，其余按最久未用先清（factor · per-process）
pub const DEVICE_IMAGE_CACHE_BACKGROUND_KEEP: f64 = 0.5;

/// 设备总内存低于它，内核本地库不开 mmap（0 = 关）（gib · per-process）
pub const DEVICE_MMAP_LOW_GIB: u64 = 3;

/// 设备总内存低于它给 device.mmap_mid_mib，其余给 device.mmap_high_mib（gib · per-process）
pub const DEVICE_MMAP_HIGH_GIB: u64 = 6;

/// 中档内存设备上内核本地库的 mmap 预算；桌面不分档，恒取这一档（mib · per-process）
pub const DEVICE_MMAP_MID_MIB: u64 = 64;

/// 大内存设备上内核本地库的 mmap 预算（mib · per-process）
pub const DEVICE_MMAP_HIGH_MIB: u64 = 256;

/// 对话预热的总占用（两端同一式的粗估）：超出即最久未用的暖屏先走（mib · per-process）
pub const DEVICE_PREWARM_MIB: u64 = 6;

/// 收进二楼的活页至多保活这么多个 WebView，超出时最早收进的降为冷项（instances · per-process）
pub const DEVICE_LIVE_WEBVIEWS: u64 = 5;

/// 一个场景本机记下的最近搜索词条数：最新在前、去重，超出即丢最旧的。五端同读；桌面 home/search.rs 读 cell_ui::limits（entries · per-object）
pub const DEVICE_SEARCH_RECENT_WORDS: u64 = 12;

/// 裁剪器与看大头像的源图解码长边上限：再大即先降采样，超大原片不撑爆内存（px · per-request）
pub const DEVICE_CROP_SOURCE_PX: u64 = 4096;

/// 从对话页问 Lucy 时，随常用功能带给 Lucy 的聊天摘录条数（取最近的文字消息）：摘录进 Lucy 的上下文，条数即花费的上限（messages · per-request）
pub const AGENT_ASK_EXCERPT_MESSAGES: u64 = 50;

/// 问 Lucy 卡片的「+」一次附带的图片张数上限（entries · per-request）
pub const AGENT_ASK_IMAGES_MAX: u64 = 9;

/// 一台桌面每 UTC 日发往 Mapbox 的地图请求（瓦片、样式与 TileJSON 合计；磁盘缓存命中不计）。一屏新视野连同一圈预取约 30 块，够一天看一百来处新地方；到上限即只用缓存与父级回退。一台设备一月至多九万次，失控的循环也有顶（requests · per-device-day）
pub const MAP_TILE_REQUESTS_PER_DAY: u64 = 3000;
