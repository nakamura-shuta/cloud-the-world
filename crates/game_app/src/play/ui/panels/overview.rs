//! 概要の層（リージョンを島として並べる・docs/28 §1.3・docs/42 §2.15）。
//!
//! ここで押せるのは「入る」だけ——配置・撤去・配線・選択は `run_if(not(is_overview))` で
//! システムごと止めてあるので、ここに何も書かないことが「できない」を意味する。

use bevy_egui::egui;
use bevy_egui::egui::Ui;
use sim_core::Catalog;

use crate::play::design::city::CityGraph;

/// 概要——リージョンを並べ、押されたリージョンを返す（docs/28 §1.3）。
///
/// できるのは見ることと入ることだけ（建物の当たり判定が数ピクセルになり、「押したつもりが隣」になる）。
/// リージョン間の線をここで見せる（docs/28 §1.5）——これが概要の存在理由である。
pub(crate) fn overview(
    root: &mut Ui,
    regions: &std::collections::BTreeSet<String>,
    city: &CityGraph,
    catalog: &Catalog,
) -> Option<String> {
    let area = root.available_rect_before_wrap();
    let mut entered = None;
    egui::Area::new("board_overview".into())
        .order(egui::Order::Middle)
        .fixed_pos(area.min)
        .show(&root.ctx().clone(), |ui| {
            ui.set_min_size(area.size());
            // 地面を覆う——半透明にすると裏の建物が透けて「触れそう」に見える
            ui.painter()
                .rect_filled(area, 0.0, egui::Color32::from_rgb(18, 20, 26));
            // --- 島を並べる（docs/28 §1.0）---
            //
            // 一覧ではなく島——名前の縦並びでは「地面が複数ある」ことも、繋がりも見えない
            let board = area.shrink(28.0);
            let islands = island_rects(board, regions.len());
            let ordered: Vec<&String> = regions.iter().collect();
            let center_of = |r: &str| {
                ordered
                    .iter()
                    .position(|x| x.as_str() == r)
                    .and_then(|i| islands.get(i))
                    .map(|x: &egui::Rect| x.center())
            };
            // 島どうしの線を先に描く（後から描くと建物の数の字の上に線が乗る）
            for (a, b) in city.graph.edges() {
                let (Some(ra), Some(rb)) = (
                    city.effective_region(catalog, *a),
                    city.effective_region(catalog, *b),
                ) else {
                    continue; // 片方が Global（島の外）なので島どうしの線ではない
                };
                if ra == rb {
                    continue; // 同じ島の中の線は概要では出さない（中は詳細で見る）
                }
                if let (Some(pa), Some(pb)) = (center_of(ra), center_of(rb)) {
                    ui.painter().line_segment(
                        [pa, pb],
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(140, 128, 80)),
                    );
                }
            }
            for (i, r) in ordered.iter().enumerate() {
                let Some(rect) = islands.get(i) else { break };
                let name = catalog
                    .region(r)
                    .map_or_else(|| (*r).clone(), |x| format!("{} {}", x.name, r));
                let here = city
                    .graph
                    .nodes()
                    .iter()
                    .filter(|n| city.effective_region(catalog, n.id) == Some(r.as_str()))
                    .count();
                let hit = ui.interact(*rect, ui.id().with(("island", i)), egui::Sense::click());
                // 押せることを見た目で言う——地面らしい面にして、触れたら明るくする
                let fill = if hit.hovered() {
                    egui::Color32::from_rgb(52, 62, 48)
                } else {
                    egui::Color32::from_rgb(38, 46, 36)
                };
                ui.painter().rect_filled(*rect, 6.0, fill);
                ui.painter().rect_stroke(
                    *rect,
                    6.0,
                    egui::Stroke::new(1.0, egui::Color32::from_gray(110)),
                    egui::StrokeKind::Inside,
                );
                ui.painter().text(
                    rect.center_top() + egui::vec2(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    &name,
                    egui::FontId::proportional(13.0),
                    egui::Color32::from_gray(220),
                );
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("建物 {here}"),
                    egui::FontId::proportional(12.0),
                    egui::Color32::from_gray(160),
                );
                if hit.clicked() {
                    entered = Some((*r).clone());
                }
            }
            // Global は島にしない（docs/28 §1.8）——島の外に一度だけ描く（島にするとリージョンの一種に見える）
            let globals = city
                .graph
                .nodes()
                .iter()
                .filter(|n| city.is_global(catalog, n.id))
                .count();
            let strip =
                egui::Rect::from_min_max(egui::pos2(board.min.x, board.max.y - 34.0), board.max);
            ui.painter()
                .rect_filled(strip, 4.0, egui::Color32::from_rgb(30, 30, 42));
            ui.painter().text(
                strip.left_center() + egui::vec2(10.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("GLOBAL（どの地域にも属さない）: {globals}"),
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(170),
            );
            ui.painter().text(
                board.center_top() + egui::vec2(0.0, -12.0),
                egui::Align2::CENTER_CENTER,
                "地域を押すと、その中を見ます（ここでは建てられません）",
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(150),
            );
        });
    entered
}

/// 島を並べる矩形（純関数・docs/28 §1.0）。
///
/// 縦横の数は平方根で決める（2件なら横2つ、4件なら2×2）。地理順にしない（未決・docs/28 §8）
/// ——緯度経度を持ち込むと「近い2つが重なる」「太平洋が空く」が出る。
/// 下端は `GLOBAL` の帯に空けておく（docs/28 §1.8。被ると Global もリージョンに見える）。
fn island_rects(board: egui::Rect, count: usize) -> Vec<egui::Rect> {
    if count == 0 {
        return Vec::new();
    }
    let area = egui::Rect::from_min_max(board.min, board.max - egui::vec2(0.0, 42.0));
    let cols = (count as f32).sqrt().ceil().max(1.0) as usize;
    let rows = count.div_ceil(cols);
    let cell = egui::vec2(area.width() / cols as f32, area.height() / rows as f32);
    (0..count)
        .map(|i| {
            let (c, r) = (i % cols, i / cols);
            egui::Rect::from_min_size(
                area.min + egui::vec2(cell.x * c as f32, cell.y * r as f32),
                cell,
            )
            .shrink(10.0)
        })
        .collect()
}
