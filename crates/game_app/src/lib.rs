//! Cloud The World（仮題）— 正式版のライブラリ本体。
//!
//! 構成と層の向きは docs/03-architecture.md §5 に従う。`dialogs`（設定・FILE の窓）は
//! screens と play の両方が使うので、どちらにも属さない場所に置く。
//!
//! 実行可能ファイルは `main.rs`。ここをライブラリにしているのは、統合テストから
//! 読込・発見などのロジックを直接検査するため。

pub mod board;
pub mod content;
pub mod dialogs;
pub mod iac;
pub mod persistence;
pub mod play;
pub mod screens;
pub mod sim_overrides;

use bevy::prelude::States;

/// 作品名（2026-09-03 に `Cloud the Universe` から改称）。
///
/// 画面に出す綴りの正本はここ1つ——窓の題とタイトル画面で別々に綴らない。
/// セーブの置き場（`persistence::progress::save_dir`）は別の綴り（`cloud-the-world`）で、
/// パスなので表示名を変えても動かさない。
pub const TITLE: &str = "Cloud The World";

/// アプリ全体の画面状態（docs/02 §1・05 §1）。
/// 設定は状態にしない——どの画面からも開けるモーダルダイアログのため（05 §6.3）。
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GameState {
    /// タイトル画面
    #[default]
    Title,
    /// ミッション選択（章仕立ての一覧）
    MissionSelect,
    /// プレイ中（設計⇄実行は play::Phase が担当する下位の状態）
    InGame,
}
