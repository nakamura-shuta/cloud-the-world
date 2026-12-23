//! 設定ダイアログ（docs/05 §6.3）。
//!
//! 画面ではなくモーダル——タイトルでもプレイ中でも、どこからでも⚙で開ける。
//! プレイ中に開いている間はシムを一時停止し、閉じたら元の状態へ戻す。
//! ショートカットキーは割り当てない（ボタンのみ。ESCは「実行中断」と競合するため）。

use bevy::prelude::*;
use bevy::window::{MonitorSelection, PrimaryWindow, WindowMode};
use bevy_egui::{EguiContexts, egui};

use crate::dialogs::{FrontDialog, FrontWindow};

/// 保存対象の設定値（`persistence::progress` が保存する）。
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Settings {
    /// BGM 音量（0..1）。音はまだ無いので、保存されるだけ
    pub bgm_volume: f32,
    /// SE音量（0..1）。同上
    pub se_volume: f32,
    /// 全画面表示にするか（これは今すぐ効く）
    pub fullscreen: bool,
    /// 実行フェーズの既定速度を高速にするか（プレイ中はTABで随時切替可）
    pub fast_by_default: bool,
    /// 表示言語。画面の字はまだ訳していないので、保存されるだけ
    pub language: Language,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Japanese,
    English,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bgm_volume: 0.7,
            se_volume: 0.8,
            fullscreen: false,
            fast_by_default: false,
            language: Language::Japanese,
        }
    }
}

/// 各画面の隅に置く⚙ボタン（押すとダイアログが開く）。
///
/// 開閉は [`FrontDialog`] が1つで持つ（`crate::dialogs`）——開いていた窓はここで差し替わる。
pub(crate) fn gear_button(ui: &mut egui::Ui, dialog: &mut FrontDialog) {
    if gear_clicked(ui) {
        dialog.open(FrontWindow::Settings);
    }
}

/// ⚙ が押されたかだけを返す（開くのは呼び側・docs/42 段2）。
///
/// 見た目とツールチップは [`gear_button`] と同じ1本——写すと、画面によって⚙の見え方が違う。
/// 切り出したのは、上部バーが「窓の切替」を自分で書かないため（当てるのは組み立て役）。
pub(crate) fn gear_clicked(ui: &mut egui::Ui) -> bool {
    ui.button("⚙").on_hover_text("設定").clicked()
}

/// ダイアログ本体。全ステートで動く。
pub fn ui(
    mut contexts: EguiContexts,
    mut dialog: ResMut<FrontDialog>,
    mut settings: ResMut<Settings>,
) -> Result {
    if !dialog.is_open(FrontWindow::Settings) {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    // egui::Modal は背後の UI への操作を遮断する（通常の Window は素通しする）。
    // ワールド側（配置クリック・キー入力）の遮断は `dialogs::dialog_blocks_input` の run_if で行う。
    let mut close_clicked = false;
    let response = egui::Modal::new(egui::Id::new("settings_modal")).show(ctx, |ui| {
        ui.set_min_width(320.0);
        {
            ui.horizontal(|ui| {
                ui.heading("設定");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close_clicked = ui.button("閉じる").clicked();
                });
            });
            ui.separator();

            ui.label("音");
            ui.add(egui::Slider::new(&mut settings.bgm_volume, 0.0..=1.0).text("BGM"));
            ui.add(egui::Slider::new(&mut settings.se_volume, 0.0..=1.0).text("SE"));
            ui.weak("（音は後で入れます——値は残します）");
            ui.separator();

            ui.label("画面");
            ui.checkbox(&mut settings.fullscreen, "全画面");
            ui.separator();

            ui.label("ゲーム");
            ui.checkbox(&mut settings.fast_by_default, "はじめから速く走らせる");
            ui.weak("（走っている間は TAB で速さを切り替えます）");
            ui.separator();

            ui.label("言語");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut settings.language, Language::Japanese, "日本語");
                ui.selectable_value(&mut settings.language, Language::English, "English");
            });
            ui.weak("（後のために置いてあります——画面の字はまだ訳していません）");
        }
    });
    // 閉じるボタンでのみ閉じる——背景クリックで閉じると、スライダー操作の
    // わずかなはみ出しで消えてしまう
    let _ = &response;
    if close_clicked {
        dialog.close();
    }
    Ok(())
}

// 入力遮断とポーズ同期は `crate::dialogs` の1本が両方の窓ぶんを見る（ここに置かない）。

/// 全画面設定をウィンドウへ反映する（変更があったときだけ）。
pub(crate) fn apply_window_mode(
    settings: Res<Settings>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if !settings.is_changed() {
        return;
    }
    let desired = if settings.fullscreen {
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    } else {
        WindowMode::Windowed
    };
    if window.mode != desired {
        window.mode = desired;
    }
}
