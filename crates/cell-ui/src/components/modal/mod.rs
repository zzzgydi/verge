// [INPUT]: 依赖子模块 shell（ModalShell · ModalFooter · modal_close · set_modal_close_label · modal_card）与 stack（ModalSlot · Shown · Trap · is_caret_occluded · on_escape · modal · modal_scrim）。
// [OUTPUT]: 提供 ModalSlot、Shown、ModalShell、ModalFooter、modal_close、set_modal_close_label、on_escape、modal_card、modal、modal_scrim；对 crate 提供 Trap 与 is_caret_occluded。
// [POS]: components/modal 的模块入口，统一聚合模态开合栈（stack.rs）与卡面壳体（shell.rs），对外保持原 components::modal 完整导出面。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod shell;
mod stack;

pub use shell::{AlertShell, ModalFooter, ModalShell, modal_card, modal_close, set_modal_close_label};
pub use stack::{ModalSlot, Shown, modal, modal_scrim, on_escape};
pub(crate) use stack::{Trap, is_caret_occluded};
