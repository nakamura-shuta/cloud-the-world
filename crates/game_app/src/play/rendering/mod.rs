//! 盤面を描く系統（建物・地面・配線と流れ・囲い・盤面がいま何を映すか）。
//! 盤面の状態（`play::design`）を読んで描くだけで、盤面は書かない（docs/71 R7-7）。

pub mod board_view;
pub mod buildings;
pub mod drop_label;
pub mod enclosure_labels;
pub mod enclosures;
pub mod entrance_marks;
pub mod ground;
pub mod traffic;
