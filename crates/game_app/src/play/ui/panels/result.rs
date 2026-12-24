//! 結果の窓（docs/42 段2）。何を言うかは `simulation::result` の純関数が決める。
//!
//! フェーズはここで変えず、押されたことを返り値で返す——描いている最中に状態を進めると、
//! 同じフレームの他のパネルが進んだ後の前提で描かれる。

use bevy_egui::egui;
use sim_core::Catalog;

use crate::play::design::city::CityGraph;
use crate::play::simulation::billing;
use crate::play::simulation::result;
use crate::play::simulation::run::SimRes;
use crate::play::ui::panels::bill_view::{billing_breakdown, node_cost_breakdown};

/// 結果の窓を描く。「設計へ戻る」が押されたら `true`。
pub(crate) fn window(
    ctx: &egui::Context,
    s: &SimRes,
    city: &CityGraph,
    bindings: &iac_core::NodeBindings,
    catalog: &Catalog,
    is_sandbox: bool,
) -> bool {
    const GOOD: egui::Color32 = egui::Color32::from_rgb(120, 220, 130);
    const BAD: egui::Color32 = egui::Color32::from_rgb(255, 140, 60);
    let mut back_to_design = false;
    let Some(ev) = &s.outcome else {
        return false;
    };
    let sum = s.sim.summary();
    egui::Window::new("実行結果")
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            // 建物が多いと料金の行が増える。窓ごと伸びると戻るボタンが画面の外へ出るので、
            // ボタンの上だけを送る。足りないもの・前回との差は先頭にあり、送らなくても見える
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 130.0).max(120.0))
                .show(ui, |ui| {
                    if is_sandbox {
                        // サンドボックスは合否も★も出さない（クリア条件が事実上無条件なので、
                        // 「達成 ★★★」は誤った手応えを与える）。数字だけを見せる
                        ui.heading("今回の予測結果");
                        ui.weak("サンドボックスに達成条件はありません");
                        ui.label(format!(
                            "可用性 {:.2}%   応答時間（p95） {:.0}ms   料金 ${:.2}   変更 {}回",
                            sum.availability_pct, sum.p95_ms, sum.total_cost_usd, city.change_count
                        ));
                    } else {
                        let clear = &s.sim.mission().clear;
                        let rows = result::conditions(ev, &sum, clear);
                        if ev.cleared {
                            ui.heading(format!("達成  {}", "★".repeat(ev.stars as usize)));
                        } else {
                            let left = rows.iter().filter(|r| !r.ok).count();
                            ui.heading(format!("未達（あと{left}項目）"));
                        }
                        for row in &rows {
                            ui.horizontal(|ui| {
                                let (color, mark) = if row.ok {
                                    (GOOD, "達成")
                                } else {
                                    (BAD, "未達")
                                };
                                ui.colored_label(color, mark);
                                ui.label(&row.text).on_hover_text(row.help);
                            });
                        }
                        // 達成した後も残す——★を増やす目安が無いと、次に減らすものが分からない
                        ui.label(format!(
                            "変更 {}回（★3つは {}回まで）",
                            city.change_count,
                            s.sim.mission().par_changes
                        ));
                    }
                    // 前回との差。測った差だけを言い、何のおかげかは言わない
                    if let Some(before) = &s.previous
                        && let Some(now) = result::FinishedRun::of(s, city.change_count)
                        && now.comparable(before)
                    {
                        ui.separator();
                        ui.label("前回との比較（同じ量のリクエスト）");
                        for change in result::compare(&before.numbers, &now.numbers) {
                            match change.better {
                                Some(true) => ui.colored_label(GOOD, change.text),
                                Some(false) => ui.colored_label(BAD, change.text),
                                None => ui.weak(change.text),
                            };
                        }
                    }
                    if !is_sandbox && let Some(step) = result::next_step(ev) {
                        ui.separator();
                        ui.strong(step);
                    }
                    ui.separator();
                    // 何にいくら使ったのかを結果でも読める（docs/05 §4）
                    ui.label("料金（メーター別）");
                    billing_breakdown(ui, &billing::bill_lines(&sum.cost_breakdown, catalog));
                    // 建物別の内訳（docs/05 §4）。メーター別だけだと uptime が1行に合算され、
                    // どの建物が高いのか分からない
                    if !sum.node_costs.is_empty() {
                        ui.separator();
                        ui.label("料金（建物別）");
                        node_cost_breakdown(
                            ui,
                            &sum.node_costs,
                            sum.total_cost_usd,
                            city,
                            bindings,
                            catalog,
                        );
                    }
                    if sum.blocked_requests > 0.5 {
                        ui.label(format!("門で止まった: {:.0} 件", sum.blocked_requests));
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                // 「初期構成からやり直す」は置かない——確認も取り消しも無く、サンドボックスの
                // 初期盤面は空なので建てたものが全部消える。戻りたい先は設計フェーズである
                if ui.button("設計へ戻る（SPACE）").clicked() {
                    back_to_design = true;
                }
            });
        });
    back_to_design
}
