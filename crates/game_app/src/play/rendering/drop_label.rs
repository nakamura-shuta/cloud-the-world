//! 離す（押す）前に、どうなるかを建物のそばへ字で出す（docs/72 順2）。
//!
//! 色は増やさない——断られるときだけ報せと同じ赤、それ以外は白。何も言うことが無い所では出さない。

use crate::play::design::city::{TILE_H, cell_to_world};
use crate::play::placement::carry::Held;
use crate::play::placement::{DragState, DropForecast, Verdict};
use bevy::prelude::*;
use bevy_egui::egui;

/// 折り返す幅。長い理由が盤面を横切らない
const WRAP: f32 = 300.0;

pub fn draw_drop_label(
    mut contexts: bevy_egui::EguiContexts,
    drag: Res<DragState>,
    forecast: Res<DropForecast>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    panels: Res<crate::play::input::gesture::UiPanels>,
) -> Result {
    let Some(now) = &forecast.now else {
        return Ok(());
    };
    let (text, color) = match &now.verdict {
        Verdict::Refused(why) => (
            why.as_str(),
            crate::play::diagnostics::notice::color(
                crate::play::diagnostics::notice::NoticeStyle::Failure,
            ),
        ),
        Verdict::Asks(what) => (*what, egui::Color32::WHITE),
        Verdict::Allowed { note: Some(note) } => (note.as_str(), egui::Color32::WHITE),
        Verdict::Allowed { note: None } | Verdict::Home => return Ok(()),
    };
    // 運んでいるなら荷物の足元、置く前ならそのマス。枠は大きく、足元の建物がカーソルから離れているので、
    // カーソルのそばに出す
    let foot = match (&drag.0, drag.carried()) {
        (Some(d), Some(_)) if matches!(d.held, Held::Frame(_)) => Some(d.pointer),
        (Some(d), Some(c)) => Some(cell_to_world(d.home) + c.by),
        _ => now.at.map(cell_to_world),
    };
    let Some(foot) = foot else { return Ok(()) };
    let (cam, cam_tf) = camera.single()?;
    let below = foot - Vec2::Y * TILE_H;
    let Ok(at) = cam.world_to_viewport(cam_tf, below.extend(0.0)) else {
        return Ok(());
    };

    let ctx = contexts.ctx_mut()?;
    let vp = ctx.viewport_rect();
    let board = crate::play::input::gesture::board_area(
        &panels.0,
        bevy::math::Rect::new(vp.min.x, vp.min.y, vp.max.x, vp.max.y),
    );
    egui::Area::new("drop_label".into())
        .order(egui::Order::Middle)
        .fixed_pos(egui::Pos2::ZERO)
        // カーソルのすぐ下に出る。受けると、運んでいる途中で掴みの系統が止まる
        .interactable(false)
        .show(ctx, |ui| {
            let galley = ui.painter().layout(
                text.to_owned(),
                egui::FontId::proportional(12.0),
                color,
                WRAP,
            );
            // 盤面の中へ押し込む——場所ではなく理由を伝える字なので、端で切れるより動くほうがよい
            let half = galley.size() / 2.0 + egui::vec2(8.0, 6.0);
            let into = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
            let center = egui::pos2(
                into(at.x, board.min.x + half.x, board.max.x - half.x),
                into(at.y + half.y, board.min.y + half.y, board.max.y - half.y),
            );
            let text_rect = egui::Rect::from_center_size(center, galley.size());
            ui.painter().rect_filled(
                text_rect.expand2(egui::vec2(6.0, 3.0)),
                3.0,
                egui::Color32::from_black_alpha(210),
            );
            ui.painter().galley(text_rect.min, galley, color);
        });
    Ok(())
}
