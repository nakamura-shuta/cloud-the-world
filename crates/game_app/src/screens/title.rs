//! タイトル画面（docs/02 §1.1・05 §6.1）。
//!
//! いまはテキストのみ（ロゴ・背景アートはまだ載せていない）。

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use crate::GameState;
use crate::content::PlaySource;
use crate::dialogs::{FrontDialog, FrontWindow};
use crate::screens::full_screen_ui;

pub fn ui(
    mut contexts: EguiContexts,
    mut next: ResMut<NextState<GameState>>,
    mut exit: MessageWriter<AppExit>,
    mut dialog: ResMut<FrontDialog>,
    mut source: ResMut<PlaySource>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = full_screen_ui(ctx);

    // 画面全体のUiへ直接描く（egui 0.35 の Panel には center が無く、root自体がビューポート全域）
    root.vertical_centered(|ui| {
        {
            ui.add_space(120.0);
            // タイトルは第一候補・作業名（正式決定は商標確認後 → docs/01 §8）
            // 綴りは `crate::TITLE` の1本（ここで書かない）
            ui.heading(egui::RichText::new(crate::TITLE).size(44.0).strong());
            ui.label("build your system as a city");

            ui.add_space(48.0);

            let button = |ui: &mut egui::Ui, text: &str| {
                ui.add_sized([260.0, 34.0], egui::Button::new(text))
                    .clicked()
            };

            // 消さずに無効化して、押せない理由を出す——ボタンごと消すと準備中だと伝わらない
            if crate::content::missions_available() {
                if button(ui, "MISSIONS") {
                    *source = PlaySource::Mission;
                    crate::content::enter_missions(&mut next);
                }
            } else {
                ui.add_enabled_ui(false, |ui| {
                    button(ui, "ミッション（準備中）");
                });
            }
            // 自由建設（docs/02 §1.3）
            if button(ui, "SANDBOX (free build)") {
                *source = PlaySource::Sandbox;
                next.set(GameState::InGame);
            }
            if button(ui, "SETTINGS") {
                dialog.open(FrontWindow::Settings);
            }
            if button(ui, "QUIT") {
                exit.write(AppExit::Success);
            }

            ui.add_space(36.0);
            // AWS商標の非公式表記（商標の扱いの緩和策）
            ui.weak(
                "Not affiliated with or endorsed by Amazon.com, Inc.\n\
                 Amazon Web Services, AWS and related marks are trademarks of \
                 Amazon.com, Inc. or its affiliates.",
            );
        }
    });
    Ok(())
}
