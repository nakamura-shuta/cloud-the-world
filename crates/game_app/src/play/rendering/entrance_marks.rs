//! 外からリクエストが入る建物の上に、量と、建物へ降りる矢印を出す（docs/61 §3.4）。
//!
//! 流れの粒は建物どうしの線に沿って動くので、線の無い「外から」は、これが無いと盤面から読めない。
//! どの建物にどれだけ入るかは [`crate::play::simulation::entrance`] が決める。

use super::enclosure_labels::{ScreenRect, clear_of};
use crate::play::simulation::entrance;
use bevy::prelude::*;
use bevy_egui::egui;

/// 矢印の先と、建物の絵の上端との間。詰まりの印（`traffic::bottleneck_marks`）が入る
const GAP: f32 = 18.0;
/// 字から矢印の先までの長さ。ほかの字をよけると、そのぶん伸びる
const ARROW: f32 = 16.0;
/// 矢印の先の大きさ
const HEAD: egui::Vec2 = egui::vec2(5.0, 7.0);
const COLOR: egui::Color32 = egui::Color32::WHITE;

#[allow(clippy::too_many_arguments)]
pub fn draw_entrance_marks(
    mut contexts: bevy_egui::EguiContexts,
    view: Res<super::board_view::BoardView>,
    city: Res<crate::play::design::city::CityGraph>,
    proj: Res<super::board_view::BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    assets: Res<super::buildings::SpriteAssets>,
    mission: Res<crate::content::MissionRes>,
    load: (
        Res<crate::play::design::load::LoadCurve>,
        Res<crate::play::PlaySource>,
    ),
    sim: Option<Res<crate::play::simulation::run::SimRes>>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    panels: Res<crate::play::input::gesture::UiPanels>,
    names: Res<crate::play::input::frame_grip::FrameLabels>,
) -> Result {
    if !matches!(*view, super::board_view::BoardView::Region(_)) {
        return Ok(());
    }
    let Ok((cam, cam_tf)) = camera.single() else {
        return Ok(());
    };
    let (curve, source) = load;
    let marks: Vec<(egui::Pos2, String)> = entrance::entrances(
        &city.graph,
        &catalog.0,
        &mission.0,
        &crate::play::design::load::effective(&curve, source.is_sandbox()),
        sim.as_ref().and_then(|s| s.last.as_ref()),
    )
    .into_iter()
    .filter(|(id, _)| proj.is_shown(*id))
    .filter_map(|(id, text)| {
        let node = city.graph.node(id)?;
        let (foot, _) = proj.drawn_at(&city, id)?;
        let size = super::buildings::appearance_size(&node.service, &catalog.0, &assets);
        let tip = foot + Vec2::Y * (size.y + GAP);
        let at = cam.world_to_viewport(cam_tf, tip.extend(0.0)).ok()?;
        Some((egui::pos2(at.x, at.y), text))
    })
    .collect();
    if marks.is_empty() {
        return Ok(());
    }

    let ctx = contexts.ctx_mut()?;
    let vp = ctx.viewport_rect();
    let board = crate::play::input::gesture::board_area(
        &panels.0,
        bevy::math::Rect::new(vp.min.x, vp.min.y, vp.max.x, vp.max.y),
    );
    // 枠の名前は掴めるので、上に載せない
    let mut taken: Vec<ScreenRect> = names
        .0
        .iter()
        .map(|(_, r)| ScreenRect {
            min: (r.min.x, r.min.y),
            max: (r.max.x, r.max.y),
        })
        .collect();
    egui::Area::new("entrance_marks".into())
        .order(egui::Order::Middle)
        .fixed_pos(egui::Pos2::ZERO)
        // 建物のすぐ上に出る。受けると、そこから盤面を押せなくなる
        .interactable(false)
        .show(ctx, |ui| {
            // パネルの前へ出さない——位置が意味を持つ字なので、動かさず切る
            ui.set_clip_rect(egui::Rect::from_min_max(
                egui::pos2(board.min.x, board.min.y),
                egui::pos2(board.max.x, board.max.y),
            ));
            for (tip, text) in marks {
                let font = egui::FontId::proportional(12.0);
                let galley = ui.painter().layout_no_wrap(text, font, COLOR);
                let half = galley.size() / 2.0 + egui::vec2(5.0, 2.0);
                let bottom = tip.y - ARROW;
                let plate = clear_of(
                    ScreenRect {
                        min: (tip.x - half.x, bottom - half.y * 2.0),
                        max: (tip.x + half.x, bottom),
                    },
                    &taken,
                    -1.0,
                );
                taken.push(plate);
                let plate = egui::Rect::from_min_max(plate.min.into(), plate.max.into());
                let neck = egui::pos2(tip.x, tip.y - HEAD.y);
                ui.painter()
                    .line_segment([plate.center_bottom(), neck], egui::Stroke::new(2.0, COLOR));
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        egui::pos2(neck.x - HEAD.x, neck.y),
                        egui::pos2(neck.x + HEAD.x, neck.y),
                        tip,
                    ],
                    COLOR,
                    egui::Stroke::NONE,
                ));
                ui.painter()
                    .rect_filled(plate, 3.0, egui::Color32::from_black_alpha(210));
                let at = plate.center() - galley.size() / 2.0;
                ui.painter().galley(at, galley, COLOR);
            }
        });
    Ok(())
}
