// [INPUT]: 依赖桌面语义色、尺寸与文字令牌。
// [OUTPUT]: 提供色阶、字阶、控件和几何样本表。
// [POS]: 基础分区读取此表绘制真实令牌值。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::tokens::{avatar_size, home, icon, radius, role, space};
use crate::foundation::{Tone, palette as c};
use crate::primitives::dsl::{TypeStyle, style};

pub(super) type Swatch = (&'static str, &'static str, &'static str, Tone, Tone);
pub(super) type Ruler = (&'static str, &'static str, f32);

pub(super) const SURFACE_SWATCHES: [Swatch; 15] = [
    (
        "画布底",
        "palette::BACKGROUND",
        "页面底",
        c::BACKGROUND,
        c::FOREGROUND,
    ),
    (
        "窗口底",
        "palette::WINDOW",
        "外壳槽",
        c::WINDOW,
        c::FOREGROUND,
    ),
    (
        "面板底",
        "palette::PANEL",
        "主栏壳",
        c::PANEL,
        c::FOREGROUND,
    ),
    ("次栏底", "palette::PANE", "侧栏层", c::PANE, c::FOREGROUND),
    ("卡片底", "palette::CARD", "纯净面", c::CARD, c::FOREGROUND),
    (
        "浮层底",
        "palette::POPOVER",
        "菜单层",
        c::POPOVER,
        c::FOREGROUND,
    ),
    (
        "柔和底",
        "palette::MUTED",
        "组卡洗",
        c::MUTED,
        c::FOREGROUND,
    ),
    (
        "悬停底",
        "palette::ACCENT",
        "交互态",
        c::ACCENT,
        c::FOREGROUND,
    ),
    (
        "纯墨主色",
        "palette::PRIMARY",
        "主按钮",
        c::PRIMARY,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "主前景墨",
        "palette::FOREGROUND",
        "标题正文",
        c::FOREGROUND,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "次墨色",
        "palette::MUTED_FOREGROUND",
        "说明导航",
        c::MUTED_FOREGROUND,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "轻声墨",
        "palette::FAINT_FOREGROUND",
        "时间戳",
        c::FAINT_FOREGROUND,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "极弱墨",
        "palette::WHISPER_FOREGROUND",
        "占位脚注",
        c::WHISPER_FOREGROUND,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "图标墨",
        "palette::GLYPH",
        "工具字形",
        c::GLYPH,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "恒白反色",
        "palette::INVERSE",
        "高光暗底",
        c::INVERSE,
        c::SCRIM,
    ),
];

pub(super) const BORDER_SPECS: [(&'static str, &'static str, &'static str, Tone, f32); 6] = [
    (
        "palette::HAIRLINE_SUBTLE",
        "极淡发丝线",
        "组卡行间内缩分隔 · hrule_subtle",
        c::HAIRLINE_SUBTLE,
        role::line::HAIRLINE,
    ),
    (
        "palette::HAIRLINE",
        "标准发丝线",
        "卡片外缘与栏间竖线 · skin::hairline",
        c::HAIRLINE,
        role::line::HAIRLINE,
    ),
    (
        "palette::HAIRLINE_STRONG",
        "强发丝线",
        "输入面与次钮外环 · skin::hairline_strong",
        c::HAIRLINE_STRONG,
        role::line::HAIRLINE,
    ),
    (
        "palette::BORDER",
        "标准结构边",
        "Outline 徽章与表格线 · 1px",
        c::BORDER,
        role::line::FRAME,
    ),
    (
        "palette::BORDER_STRONG",
        "强调边",
        "高对比边界 · 1.5px",
        c::BORDER_STRONG,
        1.5,
    ),
    (
        "palette::FIELD_BORDER",
        "输入边框",
        "独立表单域基线 · 1px",
        c::FIELD_BORDER,
        role::line::FRAME,
    ),
];

pub(super) const POLARITY_TOKENS: [(&'static str, Tone); 8] = [
    ("WINDOW", c::WINDOW),
    ("CARD", c::CARD),
    ("MUTED", c::MUTED),
    ("PRIMARY", c::PRIMARY),
    ("FOREGROUND", c::FOREGROUND),
    ("HAIRLINE", c::HAIRLINE),
    ("NEON_TYPE", c::NEON_TYPE),
    ("DESTRUCTIVE_TEXT", c::DESTRUCTIVE_TEXT),
];

pub(super) const BRAND_SWATCHES: [Swatch; 10] = [
    (
        "品牌主题粉",
        "palette::NEON",
        "Lucy / 开关",
        c::NEON,
        c::NEON_INK,
    ),
    (
        "品牌浅粉",
        "palette::NEON_LIGHT",
        "渐变高光",
        c::NEON_LIGHT,
        c::NEON_INK,
    ),
    (
        "品牌粉雾边",
        "palette::NEON_PALE",
        "光钮内光",
        c::NEON_PALE,
        c::NEON_INK,
    ),
    (
        "柔和粉洗",
        "palette::NEON_WASH",
        "浅色洗底",
        c::NEON_WASH,
        c::NEON_TYPE,
    ),
    (
        "品牌粉字",
        "palette::NEON_TYPE",
        "对比正文",
        c::NEON_TYPE,
        c::INVERSE,
    ),
    (
        "星海蓝",
        "palette::AZURE",
        "Plus / Pro",
        c::AZURE,
        c::AZURE_INK,
    ),
    (
        "蓝雾洗底",
        "palette::AZURE_WASH",
        "柔蓝点缀",
        c::AZURE_WASH,
        c::FOREGROUND,
    ),
    ("琥珀金", "palette::SOL", "Super 档", c::SOL, c::SOL_INK),
    (
        "兴奋粉",
        "palette::EXCITE",
        "升级高光",
        c::EXCITE,
        c::NEON_INK,
    ),
    ("青碧强调", "palette::AQUA", "辅助色相", c::AQUA, c::SCRIM),
];

pub(super) const SEMANTIC_SWATCHES: [Swatch; 8] = [
    (
        "成功态",
        "palette::SUCCESS",
        "完成 / 正常",
        c::SUCCESS,
        c::INVERSE,
    ),
    (
        "警告态",
        "palette::WARNING",
        "限额 / 注意",
        c::WARNING,
        c::SCRIM,
    ),
    (
        "危险态",
        "palette::DESTRUCTIVE",
        "删除 / 错误",
        c::DESTRUCTIVE,
        c::DESTRUCTIVE_FOREGROUND,
    ),
    (
        "危险正文",
        "palette::DESTRUCTIVE_TEXT",
        "暗场提亮",
        c::DESTRUCTIVE_TEXT,
        c::PRIMARY_FOREGROUND,
    ),
    ("信息态", "palette::INFO", "系统通知", c::INFO, c::INVERSE),
    (
        "文本选区",
        "palette::SELECTION",
        "编辑器选中",
        c::SELECTION,
        c::FOREGROUND,
    ),
    (
        "情绪洗底",
        "palette::EXCITE_WASH",
        "柔和提示",
        c::EXCITE_WASH,
        c::EXCITE_INK,
    ),
    (
        "提及洗底",
        "palette::MENTION_WASH",
        "提及微光",
        c::MENTION_WASH,
        c::FOREGROUND,
    ),
];

pub(super) const TYPE_SPECIMENS: [(&'static str, &'static str, &'static str, TypeStyle, bool); 17] = [
    (
        "style::HERO",
        "Regular 400",
        "极简克制，如纸面般安静",
        style::HERO,
        false,
    ),
    (
        "style::PAGE",
        "Regular 400",
        "人与细胞同为一等公民",
        style::PAGE,
        false,
    ),
    (
        "style::HEAD",
        "Regular 400",
        "色阶分层与无边框跑道胶囊",
        style::HEAD,
        false,
    ),
    (
        "style::TITLE",
        "Medium 500",
        "以纯粹黑白灰与留白承载内容本身",
        style::TITLE,
        false,
    ),
    (
        "style::PROSE",
        "Regular 400",
        "长文阅读维持 16/26 疏朗行高，长时间浏览保持轻盈节奏。",
        style::PROSE,
        false,
    ),
    (
        "style::BODY",
        "Regular 400",
        "多行说明与设置正文使用 14/22 常规字重，行间呼吸自然。",
        style::BODY,
        false,
    ),
    (
        "style::BASE",
        "Regular 400",
        "默认列表行、表单项与奶油按钮标签",
        style::BASE,
        false,
    ),
    (
        "style::BASE_MEDIUM",
        "Medium 500",
        "当前会话标题 · 分组行强调态",
        style::BASE_MEDIUM,
        false,
    ),
    (
        "style::CHAT",
        "Regular 400",
        "消息气泡正文与对话输入栏排印（大端 13/20）",
        style::CHAT,
        false,
    ),
    (
        "style::CHAT_MEDIUM",
        "Medium 500",
        "气泡高亮落点 · 置顶与 @提及 强调",
        style::CHAT_MEDIUM,
        false,
    ),
    (
        "style::NOTE",
        "Regular 400",
        "辅助说明、摘要预览与分组脚注",
        style::NOTE,
        false,
    ),
    (
        "style::LABEL",
        "Regular 400",
        "导航项、菜单动作与静音小签",
        style::LABEL,
        false,
    ),
    (
        "style::LABEL_MEDIUM",
        "Medium 500",
        "分组外标题 · 状态徽章 · 强调标签",
        style::LABEL_MEDIUM,
        false,
    ),
    (
        "style::CAPTION",
        "Regular 400",
        "时间戳、元信息与只读辅助提示",
        style::CAPTION,
        false,
    ),
    (
        "style::CAPTION_MEDIUM",
        "Medium 500",
        "NEW · BETA · ULTRA · 角标强调",
        style::CAPTION_MEDIUM,
        false,
    ),
    (
        "style::CAPTION.tabular()",
        "Regular 400 · tnum",
        "09:41:08 · 1,280 × 820 · ¥1,024.00 · 99.98%",
        style::CAPTION.tabular(),
        false,
    ),
    (
        "style::NOTE + .mono()",
        "Google Sans Code",
        "label(\"Cell\", style::CHAT, cx).type_style(style::BASE_MEDIUM)",
        style::NOTE,
        true,
    ),
];

pub(super) const SPACE_SPECS: [Ruler; 15] = [
    ("space::_2", "极紧微距", space::_2),
    ("space::_4", "紧凑内距", space::_4),
    ("space::_6", "件距 / 壳缝", space::_6),
    ("space::_8", "标准小距", space::_8),
    ("space::_10", "组距", space::_10),
    ("space::_12", "默认卡距", space::_12),
    ("space::_14", "栏间距", space::_14),
    ("space::_16", "区块内距", space::_16),
    ("space::_20", "卡片内距", space::_20),
    ("space::_24", "分节间距", space::_24),
    ("space::_28", "大钮边距", space::_28),
    ("space::_32", "页底留白", space::_32),
    ("space::_40", "中控高度", space::_40),
    ("space::_48", "大控 / 页头", space::_48),
    ("space::_64", "页面底距", space::_64),
];

pub(super) const HEIGHT_SPECS: [Ruler; 12] = [
    ("icon::MD", "行内标准图标", icon::MD),
    ("home::BADGE_HEIGHT", "计数角标高", home::BADGE_HEIGHT),
    ("avatar_size::SMALL", "群聊头像", avatar_size::SMALL),
    (
        "role::control::SMALL",
        "小胶囊 / 圆钮",
        role::control::SMALL,
    ),
    (
        "role::row::item::HEIGHT",
        "菜单与紧凑行",
        role::row::item::HEIGHT,
    ),
    ("role::control::MEDIUM", "标准中按钮", role::control::MEDIUM),
    ("avatar_size::MEDIUM", "会话列表头像", avatar_size::MEDIUM),
    ("role::control::LARGE", "大号主按钮", role::control::LARGE),
    ("role::header::PANEL", "面板悬浮页头", role::header::PANEL),
    (
        "role::row::group::HEIGHT",
        "设置分组行",
        role::row::group::HEIGHT,
    ),
    ("avatar_size::PANEL", "面板主头像", avatar_size::PANEL),
    (
        "role::row::chat::HEIGHT",
        "会话列表行高",
        role::row::chat::HEIGHT,
    ),
];

pub(super) const RADII: [(&'static str, &'static str, &'static str, Option<f32>); 9] = [
    ("XS", "radius::XS", "微角标尺", Some(radius::XS)),
    ("SM", "radius::SM", "静音小签", Some(radius::SM)),
    ("MD", "radius::MD", "菜单行 / 代码井", Some(radius::MD)),
    ("LG", "radius::LG", "控件 / PEER", Some(radius::LG)),
    ("XL · CARD", "radius::CARD", "标准卡片", Some(radius::CARD)),
    ("_2XL", "radius::_2XL", "媒体气泡", Some(radius::_2XL)),
    (
        "_3XL · SURFACE",
        "radius::SURFACE",
        "面板大圆角",
        Some(radius::SURFACE),
    ),
    ("_4XL", "radius::_4XL", "查看器舞台", Some(radius::_4XL)),
    ("FULL", "Rounding::capsule()", "胶囊按钮 / 徽章", None),
];
