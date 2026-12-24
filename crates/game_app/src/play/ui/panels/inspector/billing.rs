//! BILLING 節と、変種の要約（単価・課金の軸。docs/42 §2.14）。読むだけ（`&mut` は描き先の `ui` だけ）。

use bevy_egui::egui;

use crate::play::ui::inspector::DetailSection;
use crate::play::ui::panels::capacity_view::{price_label, trim_rate};

/// BILLING: 単価を明細ごとに出す。
pub(crate) fn detail_billing(ui: &mut egui::Ui, def: &sim_core::ServiceDef, variant: &str) {
    egui::CollapsingHeader::new(DetailSection::Billing.label())
        .id_salt("sec_billing")
        .show(ui, |ui| {
            let Some(v) = def.variant(variant) else {
                return;
            };
            // 1つの $x/h に潰すと、実物が何で課金しているのか（ALB の時間額＋LCU など）が読めなくなる
            for c in def.effective_pricing(v) {
                let approx = if c.fidelity == sim_core::Fidelity::Approximate {
                    " ~"
                } else {
                    ""
                };
                ui.label(format!(
                    "${} / {}{}",
                    trim_rate(c.rate_usd / c.quantity_per_rate),
                    if c.unit_label.is_empty() {
                        c.component_id.clone()
                    } else {
                        c.unit_label.clone()
                    },
                    approx
                ))
                .on_hover_text(if approx.is_empty() {
                    "実額（出典あり）"
                } else {
                    "概算の料金です。実際の請求とは異なることがあります"
                });
            }
        });
}

/// インスペクタ上部のバリアント1行（表示専用・docs/22 §4.2）。
///
/// `variant` は正本（`MemorySize` × `Architectures` 等）からの導出値なので、ここからは変えられない
/// ——変える入口は Properties だけ（入口が2つだと、導出規則を足すたびに両方を直すことになる）。
/// 正本も盤面も受け取らない（押しても何も変わらないことは `tests/hud_apply.rs`、盤面の型を
/// 書ける場所は番人 `only_the_projection_writes_the_board_variant` が見る）。
///
/// rps と単価は「いま何で走っているか」の材料として出す。
pub(crate) fn variant_summary(ui: &mut egui::Ui, def: &sim_core::ServiceDef, variant: &str) {
    // 型は SIMULATION 節が言う（同じ事実を2か所に書かない）
    match def.variant(variant) {
        Some(v) => ui.weak(format!(
            "処理能力の目安 {:.0}件/秒  {}",
            v.capacity_rps,
            price_label(def, v)
        )),
        // カタログに無いバリアント（取り込みで解決できなかった等）。黙ると「単価が0」と読める
        None => ui.weak("（カタログにありません）"),
    };
}
