//! 取り込み・生成・統合の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! 正本 → `ImportPlan` / 2つの正本の統合 / CDK 書き出し / 台帳TSVの生成。
//!
//! ここは束ねるだけ（理由は `graph.rs` の先頭・docs/23 §4.2.3）。
//! 絞り込み: `cargo test -p iac_core --test template <ファイル名>::`。

#[path = "plan.rs"]
mod plan;

#[path = "merge.rs"]
mod merge;

#[path = "cdk.rs"]
mod cdk;

#[path = "ledger.rs"]
mod ledger;
