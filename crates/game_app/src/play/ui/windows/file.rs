//! ファイルの窓（docs/26）——盤面を残す・戻すと、設計図を読む・書くを1か所へ。
//! 左パネルには開くボタン1つだけを残す。
//!
//! 4操作は対等な行として並べ、括りの見出しではなく1行ごとに「何が起きるか」を言う（docs/61 §6.0b）。
//! 扱うものは2種類で、同じものではない（docs/26 §2.1）——曖昧にすると「どっちを押せば自分の盤面が
//! 残るのか」が読めなくなる。
//!
//! | 種類 | 読み書きするもの | 盤面 | シム上書き |
//! |---|---|---|---|
//! | セーブデータ | ゲームの状態ぜんぶ | 入る | 入る |
//! | テンプレート | CFn 正本だけ | 入らない | 入らない |
//!
//! `Screen` ではなくダイアログにする（docs/26 §3.1）——Bevy の状態を跨ぐと、戻ったときに盤面を
//! 作り直す経路を踏む危険がある。開閉は設定の窓と分けず、[`crate::dialogs::FrontDialog`] が
//! 「前面に出ている窓」を1つだけ持つ（窓ごとに持つと、切り替えたとき古い一時停止の記憶で戻す）。

use bevy_egui::egui;

use crate::dialogs::{FrontDialog, FrontWindow};

/// ボタンの字。未保存のときだけ `●` を足す（docs/26 §3.3・決定2）。
///
/// 色だけに依存しない——点そのものを字として出す（色覚や画面の設定で消える印は、無いのと同じ）。
pub fn button_label(unsaved: bool) -> &'static str {
    if unsaved {
        "ファイル ●"
    } else {
        "ファイル"
    }
}

/// ホバーで出す説明。点の意味はどこかに書かないと伝わらない。
pub fn button_hover(unsaved: bool) -> &'static str {
    if unsaved {
        "未保存の変更があります"
    } else {
        "セーブデータとテンプレート"
    }
}

/// 左パネルの固定部に置くボタン（docs/26 契約5）。保存し忘れに気付けるよう、スクロールにも
/// 折りたたみにも入れない（診断の要約枠と同じ理由）。
pub fn file_button(ui: &mut egui::Ui, dialog: &mut FrontDialog, unsaved: bool) {
    if ui
        .button(button_label(unsaved))
        .on_hover_text(button_hover(unsaved))
        .clicked()
    {
        dialog.open(FrontWindow::File);
    }
}

/// 窓の幅。パスと取り込み結果の両方が読める幅（パスは省略表示にしない——取り込む前に確かめる欄なので）。
pub const FILE_DIALOG_WIDTH: f32 = 640.0;

/// ダイアログ本体。毎フレーム呼ぶこと——閉じている間にドロップの受け口を閉じる必要がある。
///
/// # ドロップの受け口
///
/// 取り込みの節は、開いている間だけ `DropAccepting` を立てる（`ui::windows::import::drop_is_accepted`
/// の理由——「開いていないのに落ちた」を受けると黙って盤面が消える）。窓を閉じたフレームでは
/// `ui::windows::import::panel` が呼ばれず、立てたままの印が残るので、ここで落とす（docs/26 §6.1）。
#[allow(clippy::too_many_arguments)]
pub fn ui(
    ctx: &egui::Context,
    dialog: &mut FrontDialog,
    save: &mut crate::play::ui::windows::save::SaveUi,
    iac_state: &crate::play::design::document::IaCState,
    import: &mut crate::play::ui::windows::import::ImportUi,
    export: &mut crate::play::ui::windows::export::ExportUi,
    // デプロイ用に補うときだけ読む盤面とシム側の上書き（docs/70 段B）
    board: Option<crate::play::ui::windows::export::DeployBoard<'_>>,
    in_sandbox: bool,
    in_design: bool,
) {
    // 前面に居るのが FILE でないときも閉じている扱い（設定へ差し替わったフレームも FILE は描かれない）
    if !dialog.is_open(FrontWindow::File) {
        import.accepting.0 = false;
        return;
    }
    let mut close_clicked = false;
    egui::Modal::new(egui::Id::new("file_modal")).show(ctx, |ui| {
        ui.set_min_width(FILE_DIALOG_WIDTH);
        ui.horizontal(|ui| {
            ui.heading("ファイル");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close_clicked = ui.button("閉じる").clicked();
            });
        });
        ui.separator();

        // 件数で高さが伸びる（取り込みの報告・書き出しの損失）ので枠内で流す。
        // 見出しと閉じるボタンはこの外——流れても窓の閉じ方が消えない
        egui::ScrollArea::vertical()
            .max_height(520.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 4操作を対等に並べる（モジュールの説明を参照）
                if in_sandbox {
                    crate::play::ui::windows::save::panel(ui, save, in_design);
                    ui.separator();
                }
                // 書き出しはミッションでも出す（確認用途・docs/20 §1.8 の選択肢C）。
                // 条件つきの節は消さず、理由を出す（docs/14 §2.10）——消すと「無くなった」と読める
                if in_design {
                    // 取り込みはミッションでは開けない（選択肢C。作者が書いた初期構成を置き換える）
                    if in_sandbox {
                        crate::play::ui::windows::import::panel(ui, import, iac_state);
                    } else {
                        ui.weak(
                            "※ 取り込みはサンドボックスだけ（依頼の初期構成を置き換えないため）",
                        );
                    }
                    // 書き出しはどちらでも（読むだけなので盤面を壊さない）
                    crate::play::ui::windows::export::panel(ui, export, iac_state, board);
                } else {
                    ui.weak("※ 設計中だけ（盤面を置き換えるため）");
                }
            });
    });
    // 閉じるボタンでのみ閉じる（`settings` と同じ。背景クリックだと、欄のはみ出しで窓が消える）。
    // `LOAD` の成功でも閉じない（docs/26 決定4）——成功・失敗の報せを読む前に消える
    if close_clicked {
        dialog.close();
    }
}

// 入力遮断とポーズ同期はここに無い——`crate::dialogs` の `dialog_blocks_input` /
// `sync_pause_with_dialog` が全部の窓ぶんを1本で見る。

#[cfg(test)]
mod tests {
    use super::*;

    /// 未保存は字で出す——色を落としても意味が残ること。
    #[test]
    fn the_unsaved_mark_is_a_character_not_a_colour() {
        assert_eq!(button_label(false), "ファイル");
        assert_eq!(button_label(true), "ファイル ●");
        // 字が違うので、色を一切見なくても区別が付く
        assert_ne!(button_label(true), button_label(false));
    }

    /// 点の意味はホバーで言う。
    #[test]
    fn the_mark_explains_itself_on_hover() {
        assert!(button_hover(true).contains("未保存"));
        assert!(!button_hover(false).contains("未保存"));
    }
}
