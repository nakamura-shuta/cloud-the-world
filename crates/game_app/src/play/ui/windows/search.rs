//! 盤面内の検索の窓（docs/65）。
//!
//! # ここは「訊く」だけ
//!
//! 盤面も正本も触らない——選択とカメラをどう動かすかは [`Answer`] で返し、当てるのは呼び手
//! （`hud::ui`）。探すのは `board_search::find`。
//!
//! # 「選ぶ」は2系統（docs/65 §4）
//!
//! | 盤面に在る | [`Answer::Go`]——切替 → 選択 → カメラ |
//! |---|---|
//! | 盤面に無い | 押せない行として出す |
//!
//! 盤面に無いものは、いま「開く」先が無い——docs/65 §4 は「診断・詳細を開く」と書いたが、
//! 正本のリソース単体を表示する画面が存在しない（`EditTarget` はプロパティ編集用）。押しても
//! 何も起きないボタンにはせず、在ることとどこから引けたかだけを出す（docs/65 §4 の宿題）。

use bevy::prelude::*;
use bevy_egui::egui;

use crate::dialogs::{FrontDialog, FrontWindow};
use crate::play::ui::board_search::{Hit, Place, Source};

/// 窓に打った字。結果は持たない——持つと索引になる（docs/65 §2）。毎フレーム引き直す。
#[derive(Resource, Default)]
pub struct SearchInput {
    pub query: String,
}

/// 窓の答え。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// まだ何も選んでいない
    Waiting,
    /// 盤面に在るものへ行く（切替 → 選択 → カメラ）
    Go(sim_core::NodeId),
    /// 閉じた
    Close,
}

pub fn open(dialog: &mut FrontDialog, input: &mut SearchInput) {
    input.query.clear();
    dialog.open(FrontWindow::Search);
}

/// 左パネルのボタン（docs/65 §6）。探す入口はキーボードだけでは見つからないので、左パネルにも
/// 常設する（2026-09-02 利用者判断）。
pub fn search_button(ui: &mut egui::Ui, dialog: &mut FrontDialog) -> bool {
    // 字はフォントに在るものだけ（番人 `the_ui_only_uses_glyphs_some_loaded_font_has`。
    // 同梱フォントに無くても、絵文字のフォールバックに在れば出る）
    ui.button("🔍 検索")
        .on_hover_text(
            "さがす: サービス名・論理ID・説明・診断から、置いた建物を探します（⌘F / Ctrl+F）",
        )
        .clicked()
        && !dialog.any_open()
}

/// 窓を描く。結果は呼び手が渡す（ここでは探さない）。
pub fn window(
    ctx: &egui::Context,
    dialog: &mut FrontDialog,
    input: &mut SearchInput,
    hits: &[Hit],
    here: Option<&str>,
) -> Answer {
    if !dialog.is_open(FrontWindow::Search) {
        return Answer::Waiting;
    }
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("search_modal")).show(ctx, |ui| {
        ui.set_min_width(460.0);
        ui.heading("さがす");
        ui.weak("サービス名・サービスID・論理ID・説明・診断の文言から探します");
        let field = ui.text_edit_singleline(&mut input.query);
        // 開いた直後から打てる
        field.request_focus();
        ui.separator();

        if input.query.trim().is_empty() {
            ui.weak("字を入れてください");
        } else if hits.is_empty() {
            // 見つからないときは何も変えない（docs/65 §6）
            ui.weak("見つかりません");
        } else {
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for hit in hits {
                        if let Some(a) = row(ui, hit, here) {
                            answer = a;
                        }
                    }
                });
        }
        ui.separator();
        if ui.button("閉じる").clicked() {
            answer = Answer::Close;
        }
    });
    if matches!(answer, Answer::Close | Answer::Go(_)) {
        dialog.close();
    }
    answer
}

/// 1行。「なぜこれが出たのか」を必ず添える（docs/65 §3）。
fn row(ui: &mut egui::Ui, hit: &Hit, here: Option<&str>) -> Option<Answer> {
    let mut out = None;
    ui.horizontal(|ui| {
        match &hit.place {
            Place::OnBoard {
                node,
                region,
                global,
            } => {
                // いま見ている地面に無いものは、どこに在るかを添える（docs/65 §5）
                let label = match region.as_deref().filter(|r| Some(*r) != here) {
                    Some(r) => format!("{}  〔{r}〕", hit.title),
                    None if *global => format!("{}  〔GLOBAL 帯〕", hit.title),
                    None => hit.title.clone(),
                };
                if ui.button(label).clicked() {
                    out = Some(Answer::Go(*node));
                }
                // 同名を区別する字（docs/65 §7-3）
                if let Some(id) = &hit.logical_id {
                    ui.weak(id.as_str());
                }
            }
            // ボタンにしない——行ける先が無いのに押せると、画面が嘘をつく。
            // 何なのかと、なぜ行けないのかをその場で言う（docs/65 §4）
            Place::NotOnBoard { kind: Some(kind) } => {
                ui.label(format!("{}（{kind}）", hit.title));
                ui.weak("設計図にあります。建物としては選べません");
            }
            Place::NotOnBoard { kind: None } => {
                ui.label(&hit.title);
                ui.weak("特定の建物ではなく、盤面全体についての注意です");
            }
        }
        ui.weak(sources_label(&hit.sources));
    });
    out
}

/// どこから引けたかを1つの字にする。出どころごとに行を分けない（docs/65 §7-6）。
fn sources_label(sources: &[Source]) -> String {
    let mut names: Vec<&str> = sources
        .iter()
        .map(|s| match s {
            Source::Board => "盤面",
            Source::Document => "設計図",
            Source::Diagnostic => "診断",
        })
        .collect();
    names.dedup();
    format!("［{}］", names.join("・"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sources_are_listed_in_one_label() {
        assert_eq!(
            sources_label(&[Source::Board, Source::Document, Source::Diagnostic]),
            "［盤面・設計図・診断］"
        );
        assert_eq!(sources_label(&[Source::Document]), "［設計図］");
    }

    /// egui を1フレーム回す（`placement/mod.rs` の `passes` と同じ形）。
    /// `request_discard` を出したパスは捨てられるので、収束するまで回す。
    fn one_frame(ctx: &egui::Context, mut draw: impl FnMut()) {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        // 上限を切る——収束しない書き方をしたときに固まらせない
        for _ in 0..4 {
            ctx.begin_pass(input.take());
            draw();
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            if !out.platform_output.requested_discard() {
                break;
            }
        }
    }

    /// 閉じているときは何も返さない——窓が出ていないのに答えが出ると、押していない操作が走る。
    #[test]
    fn a_closed_window_answers_nothing() {
        let ctx = egui::Context::default();
        let mut dialog = FrontDialog::default();
        let mut input = SearchInput::default();
        let mut seen = Answer::Close;
        one_frame(&ctx, || {
            seen = window(&ctx, &mut dialog, &mut input, &[], None);
        });
        assert_eq!(seen, Answer::Waiting, "⚠️ **閉じているのに答えが出た**");
    }

    /// 開いたら、空欄の案内が出る（docs/65 §3）——全件を出さない。
    #[test]
    fn an_open_window_asks_for_letters_before_showing_anything() {
        let ctx = egui::Context::default();
        let mut dialog = FrontDialog::default();
        let mut input = SearchInput::default();
        open(&mut dialog, &mut input);
        let mut seen = Answer::Close;
        one_frame(&ctx, || {
            seen = window(&ctx, &mut dialog, &mut input, &[], None);
        });
        assert_eq!(seen, Answer::Waiting);
        assert!(
            dialog.is_open(FrontWindow::Search),
            "⚠️ **開いた直後に閉じている**"
        );
    }
}
