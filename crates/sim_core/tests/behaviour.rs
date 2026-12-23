//! 挙動（発火・ジョブ・待ち・常駐・アクセス）の結合テスト（用途別ルート・docs/42 段1 と同じ形）。
//!
//! S3 の発火源 / 時刻駆動ジョブ / `Timeout` は失敗 / Provisioned Concurrency / オブジェクト間アクセス。
//!
//! ここは束ねるだけで、テストは各ファイルに在る。1ファイル1バイナリにしないのは、
//! 費用が中身ではなく target の数で決まるため（1本25秒・docs/23 §4.2.3）。
//! 絞り込みはモジュール名で効く: `cargo test -p sim_core --test behaviour <ファイル名>::`。

// 共有の道具（テスト関数を持たない）。複数のルートが取り込む。
// ここに試験の属性を書かない——`test_topology` の番人が「ルートに試験を直接書いた」と見る。
#[path = "common/mod.rs"]
mod common;

#[path = "event_fire.rs"]
mod event_fire;

#[path = "jobs.rs"]
mod jobs;

#[path = "timeout.rs"]
mod timeout;

#[path = "provisioned.rs"]
mod provisioned;

#[path = "access.rs"]
mod access;

// 見張るものはシムを1ビットも動かさない（docs/68 §2 ②）
#[path = "watcher.rs"]
mod watcher;

// 走行中に外から届いた出来事（docs/68 段4a）
#[path = "delivered.rs"]
mod delivered;

#[path = "access_sim.rs"]
mod access_sim;
