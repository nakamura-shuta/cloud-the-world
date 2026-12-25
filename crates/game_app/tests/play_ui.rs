//! 右パネル・窓・一覧の表示の結合テスト（用途別ルート・docs/42 段1）。
//!
//! インスペクタ・編集・絞り込み・窓の排他・診断・シムの入力欄。
//!
//! ここは束ねるだけで、試験は各ファイルに在る。1ファイル1バイナリだとリンクが重いので
//! 用途ごとに1つへ畳んだ（docs/42 §0.7）。絞り込みはモジュール名で効く——
//! `cargo test -p game_app --test play_ui <ファイル名>::`。

#[path = "arrange.rs"]
mod arrange;
#[path = "capacity_sim.rs"]
mod capacity_sim;
#[path = "detail_filter.rs"]
mod detail_filter;
#[path = "detail_layout.rs"]
mod detail_layout;
#[path = "diagnostics.rs"]
mod diagnostics;
#[path = "dialogs.rs"]
mod dialogs;
#[path = "drag_feel.rs"]
mod drag_feel;
#[path = "drop_forecast.rs"]
mod drop_forecast;
#[path = "edit.rs"]
mod edit;
#[path = "empty_frames.rs"]
mod empty_frames;
#[path = "entrance_marks.rs"]
mod entrance_marks;
#[path = "frame_census.rs"]
mod frame_census;
#[path = "frame_move.rs"]
mod frame_move;
#[path = "held_only.rs"]
mod held_only;
#[path = "hud_alarm.rs"]
mod hud_alarm;
#[path = "hud_apply.rs"]
mod hud_apply;
#[path = "hud_capacity.rs"]
mod hud_capacity;
#[path = "hud_file.rs"]
mod hud_file;
#[path = "hud_frame.rs"]
pub mod hud_frame;
#[path = "hud_inputs.rs"]
mod hud_inputs;
#[path = "hud_inspector.rs"]
mod hud_inspector;
#[path = "hud_layout.rs"]
mod hud_layout;
#[path = "hud_load.rs"]
mod hud_load;
#[path = "hud_mission.rs"]
mod hud_mission;
#[path = "hud_navigation.rs"]
mod hud_navigation;
#[path = "hud_result.rs"]
mod hud_result;
#[path = "hud_top_bar.rs"]
mod hud_top_bar;
#[path = "hud_wording.rs"]
mod hud_wording;
#[path = "iac_inspector.rs"]
mod iac_inspector;
#[path = "inline_edit.rs"]
mod inline_edit;
#[path = "inspector.rs"]
mod inspector;
#[path = "network_panel.rs"]
mod network_panel;
#[path = "panel_clicks.rs"]
mod panel_clicks;
#[path = "sim_inputs.rs"]
mod sim_inputs;
#[path = "sprite_swap.rs"]
mod sprite_swap;
#[path = "theme.rs"]
mod theme;
