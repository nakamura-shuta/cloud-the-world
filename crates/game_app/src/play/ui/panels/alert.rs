//! 一時停止と警報の窓（`ALERT`。docs/42 段2）。
//!
//! 原因の建物を押したときの行き先は返り値で返す——描画の途中でカメラを動かすと、
//! 同じフレームの他のパネルが動いた後の座標を読む。

use bevy_egui::egui;
use sim_core::NodeId;

use crate::play::design::city::CityGraph;
use crate::play::simulation::run::SimRes;

/// `ALERT` の窓を描く。選んだ建物は `selected` へ書き、寄せ先は返り値で返す
/// （呼び側が描き終えてからカメラへ当てる）。
pub(crate) fn window(
    ctx: &egui::Context,
    s: &SimRes,
    city: &CityGraph,
    // 呼び名に論理IDを添えるため（docs/50 §3.1）。組むのは `naming::building` の1本
    bindings: &iac_core::NodeBindings,
    proj: &crate::play::rendering::board_view::BoardProjection,
    selected: &mut Option<NodeId>,
) -> Option<(i32, i32)> {
    // 警報の行を押したときの行き先
    let mut focus_on: Option<(i32, i32)> = None;
    if s.outcome.is_none() && s.paused {
        egui::Window::new("警報")
            .anchor(egui::Align2::CENTER_TOP, [0.0, 40.0])
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                // 見出しは1つだけ（順位の判断は `alarm::headline`）
                match s.alarm_kind {
                    Some(crate::play::simulation::alarm::CauseKind::TimedOut) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 140, 60),
                            "!! 時間ぎれ——Timeout をこえた呼び出しがあります !!",
                        );
                        // 短縮して成功しないことを言い切る（docs/22 §4.1）
                        ui.label(
                            "この呼び出しは失敗しています——Lambda が短くしてくれることはありません。\n\
                             Timeout を上げるか、仕事を分けるか、メモリを増やして速くします。",
                        );
                    }
                    Some(crate::play::simulation::alarm::CauseKind::GateClosed) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 80, 60),
                            "!! 止まっています——門（赤いバー）が閉じています !!",
                        );
                        // 警報は初回のみ自動停止するため、閉じた門の残数をここで見せて
                        // 「一つ開けて安心して再開」する迷いを防ぐ（開けるたびに減る）
                        let closed = city.graph.nodes().iter().filter(|n| !n.gate_open).count();
                        if closed > 0 {
                            ui.colored_label(
                                egui::Color32::from_rgb(255, 160, 80),
                                format!("閉じている門: {closed}——赤い門を全部あけます。"),
                            );
                            ui.label(
                                "閉じた Security Group ではじかれています。\n\
                                 建物を押して門をあけ、SPACE で再開します。",
                            );
                        } else {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 220, 130),
                                "門は全部あいています——SPACE で再開します。",
                            );
                        }
                    }
                    Some(crate::play::simulation::alarm::CauseKind::QueuePiling) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 160, 60),
                            "!! キューがたまっています——仕事がベルトに積まれています !!",
                        );
                        // 自動配線は無い（docs/47）ので「置けば繋がる」と言わない。
                        // 同じ警報のホバー（`advice()`）と揃える（docs/50 §4.1 D-16）
                        ui.label(
                            "キューは受け取っていますが、処理する側がいません。\n\
                             処理する側（Lambda など）を置き、キューから線を引いてから SPACE を押します。",
                        );
                    }
                    Some(crate::play::simulation::alarm::CauseKind::ConcurrencyThrottled) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 160, 60),
                            "!! 枠がいっぱいです——並行実行の上限に当たっています !!",
                        );
                        // 「タイプを上げろ」と言わない——枠で弾かれているときは効かない
                        ui.label(
                            "空いているスロットを待っています。\n\
                             予約する並行数を上げるか、実行時間を短く（メモリを増やす）するか、\
                             関数を分けてから SPACE を押します。",
                        );
                    }
                    Some(crate::play::simulation::alarm::CauseKind::Overloaded) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 80, 60),
                            "!! 容量ごえ——容量に当たった建物があります !!",
                        );
                        ui.label(
                            "時間を止めています。左クリックで容量を足して、SPACE で再開します。",
                        );
                    }
                    None => {
                        ui.label("止まっています——SPACE で再開します。");
                    }
                }

                // 原因の建物をここから開く。警報の種別で絞らない——同時に複数起きているのが
                // 普通で、片方だけ直して再開するとすぐまた止まる
                if let Some(r) = &s.last {
                    let causes = crate::play::simulation::alarm::causes(&r.node_stats, &city.graph, bindings, &r.regions);
                    if !causes.is_empty() {
                        ui.separator();
                        ui.weak("原因（押すとその建物を選びます）");
                    }
                    for cause in causes {
                        let text = format!("{}  {}", cause.name, cause.detail);
                        // 盤面に居ないものは押させない——観測は直前の tick のもので、その後に
                        // 撤去されていることがある（押せると、存在しない `NodeId` が選択に残る）
                        if !cause.on_board {
                            ui.weak(format!("{text}  — 撤去済み"));
                            continue;
                        }
                        // いま映していないもの（別リージョン）も押させない——押すと何も無い
                        // マスへカメラが寄る（docs/50 §4.1 D-10）。`causes()` は純関数のままにし、
                        // 映り方（`is_shown`）はここで見る
                        if !proj.is_shown(cause.node) {
                            ui.weak(format!("{text}  — ほかの地域にあります"));
                            continue;
                        }
                        if ui.button(text).on_hover_text(cause.kind.advice()).clicked() {
                            *selected = Some(cause.node);
                            // カメラも寄せる（盤面が広いと選ぶだけでは場所が分からない）。
                            // `pos` ではなく `display_pos`（D-10）——描画・当たり判定と同じ位置を
                            // 読まないと、`GLOBAL` 帯へ射影した建物で元のマスへ寄る
                            focus_on = proj.display_pos(city, cause.node);
                        }
                    }
                }
            });
    }
    focus_on
}
