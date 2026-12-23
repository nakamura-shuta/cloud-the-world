//! 盤面の操作と描画の結合テスト（用途別ルート・docs/42 段1）。
//! 配置・配線・ジェスチャ・カメラ・警報・辺の見え方。
//!
//! ここは束ねるだけで、試験は各ファイルに在る（1ファイル1バイナリだとリンクが重いので
//! 用途ごとに畳んだ・docs/42 §0.7）。
//! 絞り込みはモジュール名で効く——`cargo test -p game_app --test play_interaction <ファイル名>::`。

#[path = "alarm.rs"]
mod alarm;
#[path = "camera_pan.rs"]
mod camera_pan;
#[path = "confirm.rs"]
mod confirm;
#[path = "controls.rs"]
mod controls;
#[path = "drop_target.rs"]
mod drop_target;
#[path = "event_edge_view.rs"]
mod event_edge_view;
#[path = "gesture.rs"]
mod gesture;
#[path = "link_feedback.rs"]
mod link_feedback;
#[path = "palette.rs"]
mod palette;
