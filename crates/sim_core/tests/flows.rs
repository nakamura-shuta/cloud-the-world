//! 流れ（入口・辺・地域・同時実行）の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! `TrafficSource` が tick に効く / 盤面に在る辺だけ / リージョン / 同時実行の枠。
//!
//! ここは束ねるだけで、テストは各ファイルに在る。1ファイル1バイナリにしないのは、
//! 費用が中身ではなく target の数で決まるため（1本25秒・docs/23 §4.2.3）。
//! 絞り込みはモジュール名で効く: `cargo test -p sim_core --test flows <ファイル名>::`。

#[path = "traffic.rs"]
mod traffic;

#[path = "edge_flows.rs"]
mod edge_flows;

#[path = "regions.rs"]
mod regions;

#[path = "concurrency.rs"]
mod concurrency;
