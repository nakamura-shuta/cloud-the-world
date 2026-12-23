//! 形（軸・スキーマ・資源・層）の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! 多軸リソース / スキーマ適合 / リソースモデル / 層の一方向性 / `SimulationPlan` の名前。
//!
//! ここは束ねるだけで、テストは各ファイルに在る。1ファイル1バイナリにしないのは、
//! 費用が中身ではなく target の数で決まるため（1本25秒・docs/23 §4.2.3）。
//! 絞り込みはモジュール名で効く: `cargo test -p sim_core --test shape <ファイル名>::`。

// 共有の道具（テスト関数を持たない）。複数のルートが取り込む。
// ここに試験の属性を書かない——`test_topology` の番人が「ルートに試験を直接書いた」と見る。
#[path = "common/mod.rs"]
mod common;

#[path = "axes.rs"]
mod axes;

#[path = "schema.rs"]
mod schema;

#[path = "resource.rs"]
mod resource;

#[path = "sim_layers.rs"]
mod sim_layers;

#[path = "plan.rs"]
mod plan;
