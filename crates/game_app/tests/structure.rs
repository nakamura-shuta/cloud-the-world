//! 構造・生成物・データの適合の結合テスト（用途別ルート・docs/42 段1）。
//!
//! 依存方向・システム引数・カタログ・台帳・要素スキーマ・出典。
//!
//! ここは束ねるだけで、試験は各ファイルに在る。1ファイル1バイナリだとリンクが重いので
//! 用途ごとに1つへ畳んだ（docs/42 §0.7）。絞り込みはモジュール名で効く——
//! `cargo test -p game_app --test structure <ファイル名>::`。

#[path = "architecture/mod.rs"]
mod architecture;
#[path = "check_entry.rs"]
mod check_entry;
#[path = "content.rs"]
mod content;
#[path = "docs_refs.rs"]
mod docs_refs;
#[path = "element_schema.rs"]
mod element_schema;
#[path = "ledger.rs"]
mod ledger;
#[path = "provenance.rs"]
mod provenance;
#[path = "system_params.rs"]
mod system_params;
#[path = "test_topology.rs"]
mod test_topology;
#[path = "tool_entries.rs"]
mod tool_entries;
