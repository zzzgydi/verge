// [INPUT]: 依赖 gpui-kit 与 maker 各子模块（welcome · bubble · launch · think_stream · dream_bubble · work_motion · work_detail · work_ticket · glyph_mound · particles · reveal · nav_rail · meter · composer · ticket_hand · turn_files · jump_latest），以及 foundation::tokens::role::maker::COLUMN。
// [OUTPUT]: 统一转出 Maker / Agent GUI 套件的全部公开类型与辅助函数（WelcomeHero · CraftingPlaceholder · MakerBubble · BubbleAction · fold_user_text · LaunchJet · paint_lightning_ribbon · ThinkStream · preview_thinking · DreamBubble · ThinkingHeader · crt_warp_point · LiveSpotlights · FoldMotions · smooth_height_shell · animated_tail_item · animated_drawer_shell · parse_ansi · render_output_well · DiffKind · DiffLine · render_diff · ToolKind · tool_icon · WorkStepStatus · WorkStep · StubSpec · stub_header · WorkTicket · RECENT_TAIL_LIMIT · FxVisibility · MoundMetrics · MoundBody · MoundFrame · MoundDrive · target_energy · working_row · TargetSpan · ThinkingSpan · solve_ballistic · ParticleDrive · fx_overlay · Arrival · RevealClock · SeedGlyph · Anchor · Frontier · FrontierSink · reveal_live · TurnNavItem · TurnNavRail · OnSelectTurn · Meter · ratio_tone · ComposerAttachment · OnRemoveAttachment · OnHistoryStep · MakerComposer · HandOption · HandCard · TicketHand · REST_PEEK_H · TurnFileChange · TurnFilesCard · OnOpenFile · JumpToLatest · COLUMN_W · maker_column）。
// [POS]: cell-ui 桌面端的领域组合件层（与 chat、viewer 并列），1:1 承接 CellCode Agent GUI 全部视觉与动效原语。所有组件只认数据与回调，不依赖业务状态与 i18n。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! Maker / Agent GUI 套件：CellCode Agent 界面的 1:1 GPUI 视觉与动效原语集。

pub mod bubble;
pub mod composer;
pub mod dream_bubble;
pub mod glyph_mound;
pub mod jump_latest;
pub mod launch;
pub mod meter;
pub mod nav_rail;
pub mod particles;
pub mod reveal;
pub mod think_stream;
pub mod ticket_hand;
pub mod turn_files;
pub mod welcome;
pub mod work_detail;
pub mod work_motion;
pub mod work_ticket;

use gpui_kit::*;

use crate::foundation::tokens::role::maker as MK;

/// Maker 主对话列最大宽度（720pt，tokens::role::maker::COLUMN）
pub const COLUMN_W: f32 = MK::COLUMN;

/// 居中限宽 720pt 的对话列容器
pub fn maker_column(child: impl IntoElement) -> Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COLUMN_W)).child(child))
}

pub use bubble::{BubbleAction, MakerBubble, fold_user_text};
pub use composer::{ComposerAttachment, MakerComposer, OnHistoryStep, OnRemoveAttachment};
pub use dream_bubble::{DreamBubble, ThinkingHeader, crt_warp_point};
pub use glyph_mound::{
    FxVisibility, MoundBody, MoundDrive, MoundFrame, MoundMetrics, target_energy, working_row,
};
pub use jump_latest::JumpToLatest;
pub use launch::{LaunchJet, paint_lightning_ribbon};
pub use meter::{Meter, ratio_tone};
pub use nav_rail::{OnSelectTurn, TurnNavItem, TurnNavRail};
pub use particles::{ParticleDrive, TargetSpan, ThinkingSpan, fx_overlay, solve_ballistic};
pub use reveal::{
    Anchor, Arrival, FLIGHT, Frontier, FrontierSink, LIVE_SPAN, RevealClock, SeedGlyph, reveal_live,
};
pub use think_stream::{ThinkStream, preview_thinking};
pub use ticket_hand::{DWELL_SECS, HandCard, HandOption, REST_PEEK_H, TicketHand};
pub use turn_files::{OnOpenFile, TurnFileChange, TurnFilesCard};
pub use welcome::{CraftingPlaceholder, WelcomeHero};
pub use work_detail::{DiffKind, DiffLine, parse_ansi, render_diff, render_output_well};
pub use work_motion::{
    FoldMotions, LiveSpotlights, animated_drawer_shell, animated_tail_item, smooth_height_shell,
};
pub use work_ticket::{
    RECENT_TAIL_LIMIT, StubSpec, ToolKind, WorkStep, WorkStepStatus, WorkTicket, stub_header,
    tool_icon,
};
