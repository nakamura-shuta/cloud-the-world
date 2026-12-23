//! 費用と回帰ゴールデンの結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! 課金明細の契約 / 挙動の回帰ゴールデン（安全網であって合格条件ではない）。
//!
//! ここは束ねるだけで、テストは各ファイルに在る。1ファイル1バイナリにしないのは、
//! 費用が中身ではなく target の数で決まるため（1本25秒・docs/23 §4.2.3）。
//! 絞り込みはモジュール名で効く: `cargo test -p sim_core --test billing <ファイル名>::`。

// 共有の道具（テスト関数を持たない）。複数のルートが取り込む。
// ここに試験の属性を書かない——`test_topology` の番人が「ルートに試験を直接書いた」と見る。
#[path = "common/mod.rs"]
mod common;

#[path = "pricing.rs"]
mod pricing;

#[path = "golden.rs"]
mod golden;

#[path = "tick_fingerprint.rs"]
mod tick_fingerprint;
