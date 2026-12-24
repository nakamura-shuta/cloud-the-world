//! 請求の内訳を描く（メーター別と建物別。docs/42 段2）。
//!
//! 左パネルの要約と結果の窓が同じ関数を通る——別々に書くと、同じ請求が2通りの見え方になる。

use bevy_egui::egui;
use sim_core::Catalog;

use crate::play::design::city::CityGraph;
use crate::play::simulation::billing;

/// 建物別のコスト内訳（高い順・シェアのバー付き）。
///
/// メーター別（`billing_breakdown`）と軸が違う: あちらは「何で課金されたか」、
/// こちらは「どの建物にいくら」。同じ `uptime` に複数サービスが合算されるので、
/// メーター別だけでは「RDSを1つ減らせば効く」といった判断ができない。
pub(crate) fn node_cost_breakdown(
    ui: &mut egui::Ui,
    node_costs: &[(sim_core::NodeId, f64)],
    total: f64,
    city: &CityGraph,
    // 同じ種類の建物が並んでも区別できるように、論理IDを添える（警報と同じ呼び名）
    bindings: &iac_core::NodeBindings,
    catalog: &Catalog,
) {
    let mut rows: Vec<(String, f64)> = node_costs
        .iter()
        .map(|(id, usd)| {
            let label = match city.graph.node(*id) {
                Some(_) => {
                    // リージョンを併記する（同じサービスが別リージョンに在るとき区別できないため）
                    let region = city
                        .effective_region(catalog, *id)
                        .map(|r| format!(" @{r}"))
                        .unwrap_or_else(|| " @edge".into());
                    let name = crate::play::placement::naming::building(&city.graph, bindings, *id);
                    format!("{name}{region}")
                }
                None => format!("#{}", id.0),
            };
            (label, *usd)
        })
        .collect();
    // 高い順（同額はラベル順）
    rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (label, usd) in rows {
        let share = if total > 0.0 { usd / total } else { 0.0 };
        ui.horizontal(|ui| {
            ui.label(format!("${usd:.4}"));
            ui.weak(format!("{:.0}%", share * 100.0));
            ui.label(&label);
        });
        // シェアの細いバー（数字だけだと比が読み取りにくい）
        let (rect, _) = ui.allocate_exact_size(egui::vec2(292.0, 4.0), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 1.0, egui::Color32::from_rgb(30, 34, 30));
        let w = rect.width() * share.clamp(0.0, 1.0) as f32;
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(w, rect.height())),
            1.0,
            egui::Color32::from_rgb(210, 180, 80),
        );
    }
}

/// 課金内訳（docs/05 §4・06 課金明細）。明細別に金額・割合・単位を出し、近似には `~` を
/// 付けて理由をツールチップで読ませる——実額と近似が混在しているので、区別しないと実額と誤解される。
pub(crate) fn billing_breakdown(ui: &mut egui::Ui, lines: &[billing::BillLine]) {
    if lines.is_empty() {
        ui.weak("料金なし");
        return;
    }
    for line in lines {
        let mark = if line.approximate { " ~" } else { "" };
        let label = format!(
            "{}{}  ${:.4}  ({:.0}%)",
            line.component_id,
            mark,
            line.amount_usd,
            line.share * 100.0
        );
        let resp = ui.label(label);
        // 単位と近似の理由はツールチップへ（常時出すと情報過多になる）
        if !line.unit_label.is_empty() || !line.notes.is_empty() {
            resp.on_hover_ui(|ui| {
                ui.set_max_width(360.0);
                if !line.unit_label.is_empty() {
                    ui.label(format!("単位: {}", line.unit_label));
                }
                for n in &line.notes {
                    ui.colored_label(egui::Color32::from_rgb(230, 180, 90), format!("~ {n}"));
                }
            });
        }
    }
    if lines.iter().any(|l| l.approximate) {
        ui.weak("~ は概算");
    }
}
