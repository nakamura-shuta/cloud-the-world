//! 規則・方針・配信の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! スケジュール式 / ポリシー本文の要約 / 配るトピック。
//!
//! ここは束ねるだけ（理由は `graph.rs` の先頭・docs/23 §4.2.3）。
//! 絞り込み: `cargo test -p iac_core --test rules <ファイル名>::`。

#[path = "rule.rs"]
mod rule;

// アラームの状態変化を受ける規則（docs/68 §2 ① 論点3）
#[path = "alarm_delivery.rs"]
mod alarm_delivery;

#[path = "policy.rs"]
mod policy;

#[path = "topic.rs"]
mod topic;
