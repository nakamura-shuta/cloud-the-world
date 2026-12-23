//! 枠を名札で掴む（docs/72 §13.3）。
//!
//! 誰が押下を持つかを決めるのは [`gesture`](super::gesture) で、ここは名札の場所と、決まった結果を渡すだけ。

use bevy::math::{Rect, Vec2};
use bevy::prelude::{Res, Resource, Result};
use bevy_egui::egui;
use iac_core::LogicalId;

use crate::play::placement::DragState;
use crate::play::placement::carry::Held;

/// 描いた名札と、画面の上の場所（論理ピクセル）。
///
/// 書くのは `enclosures::draw_enclosure_labels`。読むのは次のフレームの `Update` なので1フレーム古い
/// （[`UiPanels`](super::gesture::UiPanels) と同じ）。
#[derive(Resource, Default)]
pub struct FrameLabels(pub Vec<(LogicalId, Rect)>);

impl FrameLabels {
    /// その点に見えている名札。重なっていたら、後に描いた（手前の）ほう
    pub fn at(&self, at: Vec2) -> Option<&LogicalId> {
        let hit = self.0.iter().rev().find(|(_, rect)| rect.contains(at));
        hit.map(|(id, _)| id)
    }
}

/// 名札を掴めるか・掴んだか。`pan_input` が毎フレーム書く
#[derive(Resource, Debug, Default, PartialEq)]
pub struct FrameGrip {
    /// いま押せば枠を掴める
    pub hover: bool,
    /// このフレームに持ち上げた枠と、押した所（画面の座標）
    pub lifted: Option<(LogicalId, Vec2)>,
}

/// 掴める所と運んでいる間だけ、カーソルを掴む形にする
pub fn show_grip(
    mut contexts: bevy_egui::EguiContexts,
    grip: Res<FrameGrip>,
    drag: Res<DragState>,
) -> Result {
    let held = drag.0.as_ref().map(|d| &d.held);
    let icon = match held {
        Some(Held::Frame(_)) => egui::CursorIcon::Grabbing,
        None if grip.hover => egui::CursorIcon::Grab,
        _ => return Ok(()),
    };
    contexts.ctx_mut()?.set_cursor_icon(icon);
    Ok(())
}
