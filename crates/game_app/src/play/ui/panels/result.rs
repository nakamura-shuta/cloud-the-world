//! 結果の窓（`RESULT`。docs/42 段2）。
//!
//! フェーズはここで変えず、押されたことを返り値で返す——描いている最中に状態を進めると、
//! 同じフレームの他のパネルが進んだ後の前提で描かれる。

use bevy_egui::egui;
use sim_core::Catalog;

use crate::play::design::city::CityGraph;
use crate::play::simulation::billing;
use crate::play::simulation::run::SimRes;
use crate::play::ui::panels::bill_view::{billing_breakdown, node_cost_breakdown};

/// `RESULT` の窓を描く。「設計へ戻る」が押されたら `true`。
pub(crate) fn window(
    ctx: &egui::Context,
    s: &SimRes,
    city: &CityGraph,
    catalog: &Catalog,
    is_sandbox: bool,
) -> bool {
    let mut back_to_design = false;
    let Some(ev) = &s.outcome else {
        return false;
    };
    {
        let sum = s.sim.summary();
        egui::Window::new("RESULT")
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                if is_sandbox {
                    // サンドボックスは合否も★も出さない（クリア条件が事実上無条件なので、
                    // CLEAR ★★★ は「達成した」という誤った手応えを与える）。
                    // 観測値だけを見せる——コスト・可用性・P95を読む練習にはなる
                    ui.heading("観測");
                    ui.weak("サンドボックス: 達成条件なし・★なし");
                } else if ev.cleared {
                    ui.heading(format!("達成  {}", "★".repeat(ev.stars as usize)));
                } else {
                    ui.heading("未達");
                    // 構造の条件（DB への道）も並べる（docs/49 §4）——無いと「数値は全部達成なのに
                    // 未達」になる。原因は左パネルの診断（`DbPathMissing`）が言う
                    ui.label(format!(
                        "可用性: {}   p95: {}   料金: {}   たまり: {}   DB への道: {}",
                        if ev.availability_ok {
                            "達成"
                        } else {
                            "未達"
                        },
                        if ev.p95_ok { "達成" } else { "未達" },
                        if ev.budget_ok { "達成" } else { "未達" },
                        if ev.queues_ok { "達成" } else { "未達" },
                        if ev.db_path_ok { "達成" } else { "未達" }
                    ));
                }
                ui.label(format!(
                    "可用性 {:.2}%   p95 {:.0}ms   料金 ${:.2}   変更 {}回",
                    sum.availability_pct, sum.p95_ms, sum.total_cost_usd, city.change_count
                ));
                // 何にいくら使ったのかを結果でも読める（docs/05 §4）
                ui.separator();
                ui.label("料金（メーター別）");
                billing_breakdown(ui, &billing::bill_lines(&sum.cost_breakdown, catalog));
                // 建物別の内訳（docs/05 §4）。メーター別だけだと uptime が1行に合算され、
                // どの建物が高いのか分からない
                if !sum.node_costs.is_empty() {
                    ui.separator();
                    ui.label("料金（建物別）");
                    node_cost_breakdown(ui, &sum.node_costs, sum.total_cost_usd, city, catalog);
                }
                if sum.blocked_requests > 0.5 {
                    ui.label(format!("門で止まった: {:.0} 件", sum.blocked_requests));
                }
                ui.horizontal(|ui| {
                    // 「初期構成からやり直す」は置かない——確認も取り消しも無く、サンドボックスの
                    // 初期盤面は空なので建てたものが全部消える。戻りたい先は設計フェーズである
                    if ui.button("設計へ戻る（SPACE）").clicked() {
                        back_to_design = true;
                    }
                });
            });
    }
    back_to_design
}
