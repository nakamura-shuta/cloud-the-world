//! 盤面の規則（docs/42 段4a）。Bevy も egui も知らない——「どの役割どうしが繋がるか」
//! 「囲いをどこに置くか」という盤面の決まりだけを置く。
//!
//! `play/` の外に置くのは、`iac`（`iac/build.rs`）がここを読むから——`play/` に置くと
//! 正本の導出が表示・操作の側へ依存する（docs/42 §2 の依存方向に反する）。
//!
//! 置かないもの: 入力（`play::input::wiring`。セッションの出来事）と
//! 見え方（`play::rendering::enclosures`）。「汎用の domain モジュール」にもしない（docs/42 §段4）。

pub mod enclosure_layout;
pub mod model;
pub mod ops;

pub use model::Board;
pub mod wiring;
