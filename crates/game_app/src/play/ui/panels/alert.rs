//! 一時停止と警報の窓（`ALERT`。docs/42 段2）。
//!
//! 原因の建物を押したときの行き先は返り値で返す——描画の途中でカメラを動かすと、
//! 同じフレームの他のパネルが動いた後の座標を読む。

use bevy_egui::egui;
use sim_core::NodeId;

use crate::play::design::city::CityGraph;
use crate::play::simulation::alarm::{self, CauseKind};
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
) -> Option<NodeId> {
    // 警報の行を押したときの行き先
    let mut focus_on: Option<NodeId> = None;
    if s.outcome.is_none() && s.paused {
        // 窓の名前で、直すものがあるか・再開するだけかを分ける
        let title = if !s.config_problems.is_empty() {
            "実行できません"
        } else if s.alarm_kind.is_some() {
            "警報"
        } else {
            "一時停止中"
        };
        egui::Window::new(title)
            .id(egui::Id::new("alert"))
            .anchor(egui::Align2::CENTER_TOP, [0.0, 40.0])
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                // 1回も計算していないので、原因の一覧も無い
                if !s.config_problems.is_empty() {
                    for problem in &s.config_problems {
                        ui.colored_label(egui::Color32::from_rgb(255, 80, 60), problem);
                    }
                    ui.label("実際の AWS では作れない設定です。設計に戻り、「プロパティ」で直してください。");
                    return;
                }
                let causes = s.last.as_ref().map_or_else(Vec::new, |r| {
                    alarm::causes(&r.node_stats, &city.graph, bindings, &r.regions)
                });
                let remedy_of = |cause: &alarm::Cause| {
                    let service = city
                        .graph
                        .node(cause.node)
                        .map_or("", |n| n.service.service.as_str());
                    alarm::remedy(cause.kind, service, s.sim.mission(), s.sim.catalog())
                };

                // 止めた理由と、いまの状態を分ける。止めた後に盤面を直せるので、混ぜると
                // 「閉じています」と「開いています」が同時に出る
                if let Some(kind) = s.alarm_kind {
                    ui.weak("停止した理由");
                    ui.colored_label(egui::Color32::from_rgb(255, 140, 60), kind.stopped_by());
                    ui.separator();
                    ui.weak("いますること");
                    let closed = city.graph.nodes().iter().filter(|n| !n.gate_open).count();
                    if kind == CauseKind::GateClosed && closed == 0 {
                        // 直ったと断定しない——計算し直すまで、ほかの問題は見えない
                        ui.colored_label(
                            egui::Color32::from_rgb(120, 220, 130),
                            "通信を止めていた門は、すべて開きました。",
                        );
                        ui.label("「▶ 再開」（SPACE）を押して、結果を確認してください。");
                    } else {
                        // 自動で止めるのは最初の1回だけなので、残りの数を出す。出さないと、
                        // 1つ開けて安心して再開する
                        if kind == CauseKind::GateClosed {
                            ui.label(format!("閉じている門: {closed}か所"));
                        }
                        // 同じ種類の建物が並んでも、同じ文を繰り返さない
                        let mut said: Vec<String> = Vec::new();
                        for cause in causes.iter().filter(|c| c.kind == kind && c.on_board) {
                            let text = remedy_of(cause);
                            if !said.contains(&text) {
                                ui.label(&text);
                                said.push(text);
                            }
                        }
                        // 原因の建物を取り外した後でも、することを空にしない
                        if said.is_empty() {
                            ui.label(kind.advice());
                        }
                        ui.weak("直したら「▶ 再開」（SPACE）を押してください。効果は再開後の計算で分かります。");
                    }
                } else {
                    ui.label("「▶ 再開」（SPACE）で続きから動きます。");
                }

                // 原因の建物をここから開く。警報の種別で絞らない——同時に複数起きているのが
                // 普通で、片方だけ直して再開するとすぐまた止まる
                if !causes.is_empty() {
                    ui.separator();
                    ui.weak(if s.alarm_kind.is_some() {
                        "止まったときの原因（押すとその建物を選びます）"
                    } else {
                        "いま起きている問題（押すとその建物を選びます）"
                    });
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
                        if ui.button(text).on_hover_text(remedy_of(&cause)).clicked() {
                            *selected = Some(cause.node);
                            // カメラも寄せる（盤面が広いと選ぶだけでは場所が分からない）
                            focus_on = Some(cause.node);
                        }
                }
            });
    }
    focus_on
}
