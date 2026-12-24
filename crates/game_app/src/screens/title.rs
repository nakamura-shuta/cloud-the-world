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
    match menu(&mut root) {
        Some(Pick::Missions) => {
            *source = PlaySource::Mission;
            crate::content::enter_missions(&mut next);
        }
        Some(Pick::Sandbox) => {
            *source = PlaySource::Sandbox;
            next.set(GameState::InGame);
        }
        Some(Pick::Settings) => dialog.open(FrontWindow::Settings),
        Some(Pick::Quit) => {
            exit.write(AppExit::Success);
        }
        None => {}
    }
    Ok(())
}

/// タイトルで選べる行き先。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Missions,
    Sandbox,
    Settings,
    Quit,
}

/// タイトルの中身を描き、押されたものを返す（当てるのは [`ui`]）。
fn menu(root: &mut egui::Ui) -> Option<Pick> {
    let mut pick = None;
    root.vertical_centered(|ui| {
        ui.add_space(120.0);
        // タイトルは第一候補・作業名（正式決定は商標確認後 → docs/01 §8）
        // 綴りは `crate::TITLE` の1本（ここで書かない）
        ui.heading(egui::RichText::new(crate::TITLE).size(44.0).strong());
        ui.label("街に見立てたクラウドを組み、アクセス集中や障害を解決しよう");

        ui.add_space(48.0);

        let button = |ui: &mut egui::Ui, text: &str| {
            ui.add_sized([260.0, 34.0], egui::Button::new(text))
                .clicked()
        };

        // 消さずに無効化して、押せない理由を出す——ボタンごと消すと準備中だと伝わらない
        if crate::content::missions_available() {
            if button(ui, "ミッションに挑戦") {
                pick = Some(Pick::Missions);
            }
        } else {
            ui.add_enabled_ui(false, |ui| {
                button(ui, "ミッション（準備中）");
            });
        }
        // 自由建設（docs/02 §1.3）
        if button(ui, "自由に作る（サンドボックス）") {
            pick = Some(Pick::Sandbox);
        }
        if button(ui, "設定") {
            pick = Some(Pick::Settings);
        }
        if button(ui, "終了") {
            pick = Some(Pick::Quit);
        }

        ui.add_space(12.0);
        ui.weak("ゲーム内の実行で AWS の料金は発生しません");

        ui.add_space(24.0);
        // AWS商標の非公式表記（商標の扱いの緩和策）
        ui.weak(
            "Not affiliated with or endorsed by Amazon.com, Inc.\n\
             Amazon Web Services, AWS and related marks are trademarks of \
             Amazon.com, Inc. or its affiliates.",
        );
    });
    pick
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本物の `menu` を描き、`label` を押したときに選ばれたものと、出ていた字を返す
    fn press(label: Option<&str>) -> (Option<Pick>, Vec<String>) {
        let ctx = egui::Context::default();
        let mut picked = None;
        let mut at = None;
        let mut texts = Vec::new();
        for step in 0..4 {
            let mut events = Vec::new();
            if let Some(pos) = at {
                events.push(egui::Event::PointerMoved(pos));
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 2,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                events,
                ..Default::default()
            };
            let mut now = None;
            let mut out = ctx.run_ui(input, |ctx| {
                let mut root = full_screen_ui(ctx);
                now = menu(&mut root);
            });
            out.textures_delta.clear();
            picked = picked.or(now);
            texts.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    texts.push(t.galley.text().to_owned());
                    if step == 1 && label == Some(t.galley.text()) {
                        at = Some(t.visual_bounding_rect().center());
                    }
                }
            }
        }
        (picked, texts)
    }

    /// 何をするゲームか・ゲーム内の料金は本物ではないことを、始める前に言う（UI チェック 06）
    #[test]
    fn the_title_says_what_the_game_is_about() {
        let (_, texts) = press(None);
        for text in [
            "街に見立てたクラウドを組み、アクセス集中や障害を解決しよう",
            "ゲーム内の実行で AWS の料金は発生しません",
        ] {
            assert!(
                texts.iter().any(|t| t == text),
                "「{text}」が無い: {texts:?}"
            );
        }
    }

    #[test]
    fn every_title_button_leads_somewhere() {
        for (label, want) in [
            ("ミッションに挑戦", Pick::Missions),
            ("自由に作る（サンドボックス）", Pick::Sandbox),
            ("設定", Pick::Settings),
            ("終了", Pick::Quit),
        ] {
            assert_eq!(press(Some(label)).0, Some(want), "「{label}」");
        }
    }
}
