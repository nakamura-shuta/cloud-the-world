//! ミッション選択画面（docs/02 §1.2・05 §6.2）。
//!
//! 一覧は `assets/missions/*.ron` の走査結果そのもの——中央のリストは持たないので、
//! RON を1本置けばここに現れる（docs/06 §6）。

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use crate::GameState;
use crate::content::{MissionIndex, MissionSlot, PlaySource};
use crate::dialogs::FrontDialog;
use crate::persistence::progress::Progress;
use crate::screens::full_screen_ui;
use crate::screens::settings::gear_button;

#[allow(clippy::too_many_arguments)] // Bevyのシステム引数はDIの列挙であり分割する意味がない
pub fn ui(
    mut contexts: EguiContexts,
    index: Res<MissionIndex>,
    mut slot: ResMut<MissionSlot>,
    mut next: ResMut<NextState<GameState>>,
    mut dialog: ResMut<FrontDialog>,
    progress: Res<Progress>,
    mut source: ResMut<PlaySource>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = full_screen_ui(ctx);

    // 画面全体のUiへ直接描く（egui 0.35 の Panel には center が無い）
    {
        let ui = &mut root;
        ui.add_space(24.0);
        ui.vertical_centered(|ui| ui.heading("ミッション"));
        ui.add_space(12.0);

        if index.0.is_empty() {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                "No missions found. Check assets/missions/*.ron",
            );
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut current_chapter = None;
            for (i, entry) in index.0.iter().enumerate() {
                // 章の見出し（章はミッションファイル自身が持つ）
                if current_chapter != Some(entry.chapter) {
                    current_chapter = Some(entry.chapter);
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(format!("第{}章", entry.chapter)).strong());
                    ui.separator();
                }
                // ウィジェット ID はミッション id で固定する（インデックス由来だと、並び順や
                // 本数が変わったとき揺れる）
                let stars = result_mark(progress.stars_of(&entry.id));
                let response = ui.push_id(&entry.id, |ui| {
                    ui.add_sized(
                        [420.0, 30.0],
                        egui::Button::new(format!("{stars}  {}", entry.title)),
                    )
                });
                if response.inner.clicked() {
                    slot.0 = i;
                    // 選んだ時点でミッション側へ戻す——サンドボックスから来た場合、
                    // `PlaySource::Sandbox` が残ると、選んだミッションの代わりにサンドボックスが開く
                    *source = PlaySource::Mission;
                    next.set(GameState::InGame);
                }
            }
        });

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if ui.button("◀ タイトル").clicked() {
                next.set(GameState::Title);
            }
            gear_button(ui, &mut dialog);
        });
    }
    Ok(())
}

/// 一覧の行の頭に付ける、これまでの結果。
fn result_mark(stars: Option<u8>) -> String {
    match stars {
        Some(n) => format!("{}{}", "★".repeat(n as usize), "☆".repeat(3 - n as usize)),
        None => "未クリア".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// クリアしていない行は、空白ではなくそう言う（UI チェック 20）
    #[test]
    fn an_uncleared_mission_says_so() {
        assert_eq!(result_mark(None), "未クリア");
        assert_eq!(result_mark(Some(2)), "★★☆");
    }
}
