//! 関係・経路・囲い・網の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! 関係の導出 / 参照を辿った経路 / 正本から導く囲い / ネットワーク部品の操作と Subnet 移動。
//!
//! ここは束ねるだけで、テストは各ファイルに在る。1ファイル1バイナリだと target の数だけ
//! 費用がかかる（1本あたり約25秒・docs/23 §4.2.3）。絞り込みはモジュール名で:
//! `cargo test -p iac_core --test graph <ファイル名>::`。

#[path = "relation.rs"]
mod relation;

#[path = "flow.rs"]
mod flow;

#[path = "enclosure.rs"]
mod enclosure;

#[path = "network_ops.rs"]
mod network_ops;

#[path = "subnet_move.rs"]
mod subnet_move;
