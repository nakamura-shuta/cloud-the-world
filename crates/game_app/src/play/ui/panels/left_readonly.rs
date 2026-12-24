//! 左パネルの「読むだけ」の節（地域の一覧・配線の案内。docs/42 §2.5）。
//!
//! 正本も盤面も選択も設定も触らない——`&` だけを受け取ることがその契約で、引数の形で読める
//! （番人 `the_read_only_sections_take_nothing_mutable` が見る）。

use bevy_egui::egui;
use sim_core::{Catalog, Mission};

use crate::play::design::city::CityGraph;
use crate::play::ui::panels::region_view::region_flag;

/// REGION——需要元の地域と、建物が置かれている地域の距離・料金係数。
pub(crate) fn region_summary(ui: &mut egui::Ui, m: &Mission, city: &CityGraph, catalog: &Catalog) {
    // --- リージョン（docs/07 §10・05 §6.6） ---
    // 「国旗＋都市名」で識別する（同じ国に複数リージョンがある）。料金係数を併記する——
    // 「安いが遠い」というトレードオフが数字で見える。
    // 盤面のバッジ（`region_badge`）と重複するが、こちらは配置リージョンの一覧と Global の内訳まで出す
    if let Some(dr) = m.effective_demand_region() {
        ui.label("地域");
        let flag = |code: &str| region_flag(code);
        if let Some(r) = catalog.region(dr) {
            ui.label(format!(
                "{} 需要元 {}（料金係数 ×{:.3}）",
                flag(&r.country_code),
                r.name,
                r.price_factor
            ));
        }
        // 配置されているリージョン（需要の発生元と違えば距離が乗っている）。
        // 必ず `effective_region` を通す——生の `node.region` だと初期ノードの None（既定リージョン）が
        // 抜け落ちる。Global スコープは None を返すので、ここで除かれる（下で別行に出す）
        let mut placed: Vec<&str> = city
            .graph
            .nodes()
            .iter()
            .filter_map(|n| city.effective_region(catalog, n.id))
            .collect();
        placed.sort_unstable();
        placed.dedup();
        // 需要元と同じ地域1つだけなら、配置の一覧は何も足さない（docs/50 §4.4 A-4）
        if placed == [dr] {
            placed.clear();
        }
        for id in placed {
            let Some(r) = catalog.region(id) else {
                continue;
            };
            let dist = catalog.inter_latency(Some(dr), Some(id));
            let note = if dist > 0.0 {
                format!("片道 +{dist:.0}ms")
            } else {
                "距離なし".into()
            };
            ui.label(format!(
                "{} {}（×{:.3}）  {note}",
                flag(&r.country_code),
                r.name,
                r.price_factor
            ));
        }
        // Global スコープは別行で「エッジに居る」と明示する
        let globals: Vec<&str> = {
            let mut v: Vec<&str> = city
                .graph
                .nodes()
                .iter()
                .filter(|n| city.is_global(catalog, n.id))
                .map(|n| n.service.service.as_str())
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        // 0件のときは何も言わない（docs/50 §4.4 A-5。言うと「いま何かがエッジに居る」と読める）
        if !globals.is_empty() {
            ui.label(format!("エッジ（世界共通）: {}", globals.join(", ")));
            ui.weak("地域なし・距離なし・料金係数なし");
        }
        ui.separator();
    }
}

/// LINKS——配線の手引きと、孤立した建物。配線は手動だけ（docs/47）なので、モードの行は出さない。
pub(crate) fn wiring_summary(ui: &mut egui::Ui, city: &CityGraph, can_wire: bool) {
    // 線が1本も無いうちは出さない（docs/62 §2.2。何を切るのか分からない）。
    // 綴りは右パネルの `線を切る（Delete）` に合わせる（同じ操作を2通りに書かない）
    if can_wire {
        if !city.graph.edges().is_empty() {
            ui.weak("線を切る: 線を選んで Delete");
        }
    } else {
        ui.weak("実行中は線を変えられません。変えるときは一時停止してください（SPACE）");
    }
    // 線の無い建物は、何もしないまま料金だけかかっていることがある。ただし「動かない」とは言わない
    // ——S3 や SQS は、入口を直に置けば線が無くても処理する
    let stranded = city
        .graph
        .nodes()
        .iter()
        .filter(|n| {
            !city
                .graph
                .edges()
                .iter()
                .any(|(a, b)| *a == n.id || *b == n.id)
        })
        .count();
    if stranded > 0 {
        ui.colored_label(
            egui::Color32::from_rgb(230, 180, 90),
            format!("線につながっていない建物が{stranded}件あります"),
        );
    }
    ui.separator();
}
