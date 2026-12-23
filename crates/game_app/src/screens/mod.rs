//! 画面（プレイ以外）: タイトル・ミッション選択。
//!
//! 設定ダイアログは「どの画面からも開けるモーダル」なので画面ではなく
//! [`settings`] のオーバーレイとして実装する（docs/05 §6.3）。

pub mod mission_select;
pub mod settings;
pub mod title;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;

use crate::GameState;
use crate::content::refresh_mission_index;

pub struct ScreensPlugin;

impl Plugin for ScreensPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<settings::Settings>()
            // 前面に出ている窓は1つ（`crate::dialogs`）。設定も FILE もこれを見るので、
            // 登録もここ1箇所にする——プレイ層で別に登録すると、器が2つに割れる
            .init_resource::<crate::dialogs::FrontDialog>()
            .add_systems(
                EguiPrimaryContextPass,
                (install_ui_font, install_ui_theme).run_if(run_once),
            )
            .add_systems(
                EguiPrimaryContextPass,
                (
                    title::ui.run_if(in_state(GameState::Title)),
                    mission_select::ui.run_if(in_state(GameState::MissionSelect)),
                    // 設定ダイアログは画面に依らず常に描く（どこからでも開ける）
                    settings::ui,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    // ポーズ同期は1本（`crate::dialogs`）——窓ごとに持たせると、
                    // 切り替えて閉じたとき古いポーズ状態へ戻す
                    crate::dialogs::sync_pause_with_dialog,
                    settings::apply_window_mode,
                ),
            )
            // 選択画面に入るたびに再走査する（RONを足して戻れば一覧に増えている）
            .add_systems(OnEnter(GameState::MissionSelect), refresh_mission_index);
    }
}

/// UIフォントの差し替え（起動時に1回）。
///
/// 無いと日本語が豆腐（□）になる——egui 標準フォントに日本語グリフが無いため。
/// ファイルが無ければ警告だけ出す（英字は既定フォントで表示できる）。
/// 採用フォントはライセンス確認と台帳記録が要る（docs/08 §4）。
fn install_ui_font(mut contexts: bevy_egui::EguiContexts) -> Result {
    match ui_font_definitions(&crate::content::asset_fs_path("fonts")) {
        Ok((fonts, path)) => {
            contexts.ctx_mut()?.set_fonts(fonts);
            info!("UIフォントを適用: {}", path.display());
        }
        Err(why) => warn!("{why}"),
    }
    Ok(())
}

/// UI フォントの定義を組む（`install_ui_font` の中身。試験の土台も同じものを当てる）。
///
/// `dir`（本番は `assets/fonts/`）の最初のフォントファイルを既定フォントの前に挿し込んだ
/// 定義と、その場所を返す。見つからない・読めないときは理由を返す。
/// 場所を引数で受けるのは、試験が `BEVY_ASSET_ROOT` をプロセス全体に立てずに済むため
/// （立てるとサンドボックスの読み込み先まで変わる）。
pub fn ui_font_definitions(
    dir: &std::path::Path,
) -> std::result::Result<(bevy_egui::egui::FontDefinitions, std::path::PathBuf), String> {
    use bevy_egui::egui::{FontData, FontDefinitions, FontFamily};
    use std::sync::Arc;

    let Some(path) = std::fs::read_dir(dir).ok().and_then(|entries| {
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                matches!(
                    p.extension().and_then(|e| e.to_str()),
                    Some("ttf") | Some("otf")
                )
            })
            .collect();
        paths.sort();
        paths.into_iter().next()
    }) else {
        return Err(format!(
            "{} にUIフォントが無いため既定フォントを使う（日本語は表示できない）",
            dir.display()
        ));
    };

    let Ok(bytes) = std::fs::read(&path) else {
        return Err(format!("{} を読めなかった", path.display()));
    };
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("ui".into(), Arc::new(FontData::from_owned(bytes)));
    // 先頭に入れる＝このフォントを最優先で使い、欠けたグリフだけ既定フォントへ落ちる
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "ui".into());
    }
    Ok((fonts, path))
}

/// 文字の色を当てる（egui の既定のままだと、弱い字が背景に対して約 2:1 で読みにくい）。
///
/// 色の判断は [`crate::play::ui::theme::visuals`] の純関数にあり、ここは当てるだけ
/// （試験が比を数で見張れるように）。フォントと同じ `run_once` に載せる——毎フレーム当てると、
/// 画面側で一時的に色を変える余地が消える。
fn install_ui_theme(mut contexts: bevy_egui::EguiContexts) -> Result {
    contexts
        .ctx_mut()?
        .set_visuals(crate::play::ui::theme::visuals());
    Ok(())
}

// 保存の結果は、押したその場（`play/ui/windows/save.rs` のパネル）に出す。画面をまたいで
// 報せを運ぶ仕組みは置かない（2026-08-06 決定）。

/// 画面いっぱいを覆う土台のUi（egui 0.35のPanel/CentralはUi起点で描く）。
fn full_screen_ui(ctx: &bevy_egui::egui::Context) -> bevy_egui::egui::Ui {
    use bevy_egui::egui::{LayerId, Ui, UiBuilder};
    Ui::new(
        ctx.clone(),
        "viewport".into(),
        UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.viewport_rect()),
    )
}
