//! 型・値・表示・命名の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! `CfnValue` / 正本モデル / モデル価格帯 / 表示名 / 論理ID / セーブ用の伏せ字。
//!
//! ここは束ねるだけ（理由は `graph.rs` の先頭・docs/23 §4.2.3）。
//! 絞り込み: `cargo test -p iac_core --test types <ファイル名>::`。

#[path = "cfn.rs"]
mod cfn;

#[path = "model.rs"]
mod model;

#[path = "model_tier.rs"]
mod model_tier;

#[path = "display.rs"]
mod display;

#[path = "chosen_name.rs"]
mod chosen_name;

#[path = "redact.rs"]
mod redact;
