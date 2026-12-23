//! 保存・復元・サンドボックス・上書きの結合テスト（用途別ルート・docs/42 段1）。
//!
//! 作業状態の往復と、入り直したときに前回が居座らないこと。
//!
//! ここは束ねるだけで、テストは各ファイルに在る。1ファイル1バイナリだとリンクが重いので、
//! 用途ごとに1つへ畳んだ（docs/42 §0.7）。絞り込みはモジュール名で効く
//! ——`cargo test -p game_app --test persistence <ファイル名>::`。

#[path = "play_state_reset.rs"]
mod play_state_reset;
#[path = "sandbox.rs"]
mod sandbox;
#[path = "sandbox_save.rs"]
mod sandbox_save;
#[path = "sim_overrides.rs"]
mod sim_overrides;
