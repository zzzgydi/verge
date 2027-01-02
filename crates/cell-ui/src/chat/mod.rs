// [INPUT]: 依赖子模块 bubble、markdown、striped_prose、prose、text、read_eyes、row、group_row、meta、composer、composer_attachments、composer_voice、send_key、edge、file、file_paper、media、message_card、voice、task。
// [OUTPUT]: 提供 MessageBubble、BubbleQuote、BubbleTheme、BubbleThemePreset、BubbleColors、bubble_colors、bubble_colors_in、set_bubble_theme、bubble_theme、BubbleSender、sender_label、ChatRow（私聊的气泡行）、GroupChatRow、GroupSystemRow、SENDER_TONES（群聊行，1:1 对齐 iOS 气泡 + 气泡内昵称范式）、MessageText、ChatDivider、ChatNote、Markdown 形状（MarkdownBlock、MarkdownSpan、MarkdownKind、MarkdownBullet、BodySyntax）与接线座 install_markdown、ROW_BAND_HEIGHT_PX、Prose、ComposerBar、ComposerTag、Dictation、HoldVoicePhase、HoldVoiceLabels、HoldVoiceState、FLOATING_INPUT_ROWS、DICTATION_DOTS、SendKey、ComposerAttachmentStrip、ComposerMediaCapsule、ComposerFileCapsule、ATTACHMENT_CAPSULE_W、ATTACHMENT_CAPSULE_H、ATTACHMENT_FILE_W、ATTACHMENT_GAP、ATTACHMENT_ACTION_SIZE、ChatEdge、EdgeSide、FileCard、FileCardState、FilePaperSheet、MediaAlbum、MediaTile、MediaCell、video_pill、VoiceBubble、AudioBubble、InlinePlayback、InlineLabels、TaskCard、TaskState、MessageCard、CardLead、CardLine、CardPoll、CardChoice、Sticker。
// [POS]: cell-ui 的领域组合件：对话时间线。它与 web 的 src/chat 与 ui/composer-bar 一一对应。页头是 components 的 TabBar。它建在 components 之上，取 viewer 的锚点与 slider。宿主只交数据与回调。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 对话时间线的领域组合件：私聊与群聊共用气泡（iOS 气泡 + 气泡内昵称范式）、无气泡的 AI 正文、行、输入栏、软边、文件卡、媒体相册、行内播放器、任务卡、内容卡与贴纸。

mod bubble;
mod composer;
mod composer_attachments;
mod composer_voice;
mod edge;
mod file;
mod file_paper;
mod group_row;
mod markdown;
mod media;
mod message_card;
mod meta;
mod prose;
mod read_eyes;
mod row;
mod selectable;
mod send_key;
mod striped_prose;
mod task;
mod text;
mod voice;

pub use bubble::{
    BubbleColors, BubbleQuote, BubbleTheme, BubbleThemePreset, MessageBubble, bubble_colors,
    bubble_colors_in, bubble_theme, set_bubble_theme,
};
pub use composer::{ComposerBar, ComposerTag, DICTATION_DOTS, Dictation, FLOATING_INPUT_ROWS};
pub use composer_voice::{HoldVoiceLabels, HoldVoicePhase, HoldVoiceState};
pub use composer_attachments::{
    ATTACHMENT_ACTION_SIZE, ATTACHMENT_CAPSULE_H, ATTACHMENT_CAPSULE_W, ATTACHMENT_FILE_W, ATTACHMENT_GAP,
    ComposerAttachmentStrip, ComposerFileCapsule, ComposerMediaCapsule,
};
pub use edge::{ChatEdge, EdgeSide};
pub use file::{FileCard, FileCardState, FilePaperSheet};
pub use group_row::{BubbleSender, GroupChatRow, GroupSystemRow, SENDER_TONES, sender_label};
pub use markdown::{
    BodySyntax, MarkdownBlock, MarkdownBullet, MarkdownKind, MarkdownSpan, install_markdown,
};
pub use media::{MediaAlbum, MediaCell, MediaTile, video_pill};
pub use message_card::{CardChoice, CardLead, CardLine, CardPoll, MessageCard, Sticker};
pub use meta::{ChatDivider, ChatNote};
pub use prose::Prose;
pub use row::ChatRow;
pub use selectable::{clear_chat_selection, copy_chat_selection, has_chat_selection};
pub use send_key::SendKey;
pub use striped_prose::ROW_BAND_HEIGHT_PX;
pub use task::{TaskCard, TaskState};
pub use text::MessageText;
pub use voice::{AudioBubble, InlineLabels, InlinePlayback, VoiceBubble};
