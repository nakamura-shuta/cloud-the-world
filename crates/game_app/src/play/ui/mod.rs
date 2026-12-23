//! 画面の部品（HUD・テーマ・パレット・インスペクタ・左右のパネル・前面の窓）。
//! 描いて「頼みごと」を積むだけで、設計を書くのは `play::project`。docs/71 R7-10 でまとめた。

pub mod board_search;
pub mod hud;
pub mod inspector;
pub mod network_panel;
pub mod palette;
mod panels;
pub mod sim_section;
pub mod theme;
// 見張るものの右パネル（docs/68 §2 ⑥）
pub mod watcher;
pub mod windows;
