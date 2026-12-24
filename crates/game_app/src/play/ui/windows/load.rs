//! 盤面へ与える負荷を一箇所で決める窓（docs/66 の決めること8・9・14c 段1-B）。
//!
//! # なぜモーダルか
//!
//! この窓は答え（まとめて適用するか、取り消すか）を求めるので、[`FrontDialog`] の器に入れる。
//! 処理能力の総覧（`windows/capacity.rs`）は答えを求めないので非モーダル——逆にすると、
//! 「答えたのに閉じない窓」と「勝手に閉じる一覧」ができる。
//!
//! # ここでは盤面を書かない
//!
//! 窓は「これを当てたい」を返すだけ。`hud::ui` が `HudRequests` へ積み、`apply_hud_requests` が
//! [`crate::play::project::apply_traffic`] の1本で当てる（診断・総覧・検索と同じ形）。

use bevy_egui::egui;
use sim_core::{Catalog, NodeId};

use crate::dialogs::{FrontDialog, FrontWindow};
use crate::play::design::city::CityGraph;
use crate::play::design::load::{Field, FieldError, LoadDraft, Settled, parse_entry, settle};
use crate::play::simulation::observed::quantity;

/// 窓の答え。
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// まだ何も決めていない
    Waiting,
    /// まとめて当てる——検証を通ったものだけがここへ来る
    Apply(Settled),
    /// 取り消した——盤面は触らない
    Cancel,
}

/// 左パネルのボタン。📊 の隣——「見る」と「入れる」を並べる。
pub fn load_button(ui: &mut egui::Ui, dialog: &FrontDialog) -> bool {
    // 字はフォントに在るものだけ（番人 `the_ui_only_uses_glyphs_some_loaded_font_has`）
    ui.button("⚡ 負荷設定")
        .on_hover_text(
            "どれだけ送るか: 毎秒のリクエスト数と、時刻で変わる倍率をまとめて決めます（⌘K / Ctrl+K）",
        )
        .clicked()
        && !dialog.any_open()
}

/// 窓を描く。中身は呼び手が渡した打ちかけ——ここでは盤面を読み直さない。
#[allow(clippy::too_many_arguments)] // 盤面・需要・見せ方・書きかけ。どれも持ち主が別
pub fn window(
    ctx: &egui::Context,
    dialog: &mut FrontDialog,
    draft: &mut LoadDraft,
    city: &CityGraph,
    catalog: &Catalog,
    bindings: &iac_core::NodeBindings,
    // 倍率はサンドボックス限定（docs/66 の決めること4・9）——効かない場では節ごと出さない
    is_sandbox: bool,
    // 需要を触れるのはサンドボックスの設計中だけ（docs/61 §5.2a）——走行中に書いても、
    // いま走っているシムには届かない（`Mission` を clone している）
    can_edit_demand: bool,
) -> Answer {
    if !dialog.is_open(FrontWindow::Load) {
        return Answer::Waiting;
    }
    let mut answer = Answer::Waiting;
    let mut reasons = Reasons {
        errors: if draft.checked {
            settle(draft, city, can_edit_demand)
                .err()
                .unwrap_or_default()
        } else {
            Vec::new()
        },
        reveal: std::mem::take(&mut draft.reveal),
    };
    egui::Modal::new(egui::Id::new("load_modal")).show(ctx, |ui| {
        ui.set_min_width(520.0);
        ui.heading("負荷");
        // 出していない節の話を書かない（ミッションで「倍率も決まる」と読める文は嘘になる）
        ui.weak(if is_sandbox {
            "毎秒のリクエスト数と、時刻で変わる倍率を決めます"
        } else {
            "毎秒のリクエスト数を決めます（倍率はサンドボックスだけです）"
        });
        ui.separator();

        egui::ScrollArea::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                entries_section(ui, draft, city, catalog, bindings, &mut reasons);
                // ミッションでは倍率を出さない（決めること4）——負荷を下げて評価条件を回避できるため
                if is_sandbox {
                    ui.separator();
                    demand_section(ui, draft, can_edit_demand, &mut reasons);
                    ui.separator();
                    points_section(ui, draft, &mut reasons);
                }
            });

        if !reasons.errors.is_empty() {
            ui.separator();
            // 理由は欄のそばに出ている。ここでは当たっていないことと件数だけ
            crate::play::diagnostics::style::DiagnosticStyle::of(
                crate::play::diagnostics::Severity::Blocking,
            )
            .label(
                ui,
                &format!(
                    "入力エラーが{}件あります。直すまで、どの設定も反映しません",
                    reasons.errors.len()
                ),
            );
        }

        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("まとめて適用").clicked() {
                match settle(draft, city, can_edit_demand) {
                    Ok(settled) => answer = Answer::Apply(settled),
                    // 1つでも通らなければ、1つも当てない。窓は開いたまま
                    Err(_) => {
                        draft.checked = true;
                        draft.reveal = true;
                    }
                }
            }
            if ui.button("取消").clicked() {
                answer = Answer::Cancel;
            }
        });
    });
    answer
}

/// 理由を、直す欄のすぐ下に出す（2026-12-24 UI チェック 29）。
struct Reasons {
    errors: Vec<FieldError>,
    /// 最初に描いた理由まで送る（1度だけ）
    reveal: bool,
}

impl Reasons {
    fn show(&mut self, ui: &mut egui::Ui, field: Field, prefix: &str) {
        for e in self.errors.iter().filter(|e| e.field == field) {
            // 色は診断と同じ1本から（docs/50）
            let shown = ui.scope(|ui| {
                crate::play::diagnostics::style::DiagnosticStyle::of(
                    crate::play::diagnostics::Severity::Blocking,
                )
                .label(ui, &format!("{prefix}{}", e.text));
            });
            if std::mem::take(&mut self.reveal) {
                shown.response.scroll_to_me(Some(egui::Align::Center));
            }
        }
    }
}

/// 入口——単位ごとに節を分け、節の中だけで合計する（決めること1・8）。
fn entries_section(
    ui: &mut egui::Ui,
    draft: &mut LoadDraft,
    city: &CityGraph,
    catalog: &Catalog,
    bindings: &iac_core::NodeBindings,
    reasons: &mut Reasons,
) {
    if draft.entries.is_empty() {
        ui.weak("入口を持てる建物がありません");
        return;
    }
    // 単位は `sim_section::inflow_unit` の1本から（ここで綴らない）
    let unit_of = |id: NodeId| -> Option<&'static str> {
        let (def, _) = catalog.resolve(&city.graph.node(id)?.service)?;
        Some(crate::play::ui::sim_section::inflow_unit(def.role))
    };
    let mut units: Vec<&'static str> = Vec::new();
    for unit in draft.entries.iter().filter_map(|(id, _)| unit_of(*id)) {
        if !units.contains(&unit) {
            units.push(unit);
        }
    }
    for unit in units {
        // 単位を跨いで足さない（決めること1）
        let read: Vec<_> = draft
            .entries
            .iter()
            .filter(|(id, _)| unit_of(*id) == Some(unit))
            .map(|(_, text)| parse_entry(text))
            .collect();
        let unreadable = read.iter().filter(|r| r.is_err()).count();
        ui.horizontal(|ui| {
            ui.heading(format!("入口 — {unit}"));
            ui.weak(if unreadable > 0 {
                // 読めた欄だけの合計を出さない——全部の合計に見える
                format!("合計を計算できません（入力エラー{unreadable}件）")
            } else {
                let total: f64 = read.iter().flatten().flatten().map(|t| t.rps).sum();
                format!("合計 {}{unit}", quantity(total))
            });
        });
        for (i, (id, text)) in draft.entries.iter_mut().enumerate() {
            if unit_of(*id) != Some(unit) {
                continue;
            }
            // 呼び名は `naming::building` の1本（docs/50 §3.1）
            let name = crate::play::placement::naming::building(&city.graph, bindings, *id);
            ui.horizontal(|ui| {
                ui.label(&name);
                ui.add(egui::TextEdit::singleline(text).desired_width(90.0));
                ui.weak(unit);
            });
            let short = match bindings.resources_of(*id).first() {
                Some(logical) => logical.to_string(),
                None => name,
            };
            reasons.show(ui, Field::Entry(i), &format!("{short} の入力は、"));
        }
    }
    // 盤面から消えた建物は、単位が分からず上の行に出ない
    for (i, (id, _)) in draft.entries.iter().enumerate() {
        if unit_of(*id).is_none() {
            reasons.show(ui, Field::Entry(i), "");
        }
    }
    ui.weak("空欄にすると、その入口を外します（0 は「0 件」という意味ではありません）");
}

/// 時刻と量の組を並べる（需要と倍率で同じ形）。
fn point_rows(
    ui: &mut egui::Ui,
    rows: &mut Vec<(String, String)>,
    (after_time, after_value): (&str, &str),
    field: impl Fn(usize) -> Field,
    reasons: &mut Reasons,
) {
    let mut remove = None;
    for (i, (at, value)) in rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(at).desired_width(60.0));
            ui.weak(after_time);
            ui.add(egui::TextEdit::singleline(value).desired_width(60.0));
            ui.weak(after_value);
            if ui.small_button("消す").clicked() {
                remove = Some(i);
            }
        });
        reasons.show(ui, field(i), "");
    }
    if let Some(i) = remove {
        rows.remove(i);
    }
}

/// シナリオの需要（docs/61 §5.2a）。`sandbox.ron` が宣言している需要を、触れる形で見せる。
///
/// 倍率と同じ表に見えるが規則が違う（需要は折れ線・倍率は階段）ので、節を分け、字でも言う。
fn demand_section(ui: &mut egui::Ui, draft: &mut LoadDraft, can_edit: bool, reasons: &mut Reasons) {
    ui.heading("シナリオの需要（時刻で変わる毎秒のリクエスト数）");
    if !can_edit {
        // 消さずに理由を出す（docs/14 §2.10）
        ui.weak("実行中は変えられません（走っている予測には届かないため）");
        for (at, rps) in &draft.demand {
            ui.weak(format!("{at}分に {rps}件/秒"));
        }
        return;
    }
    ui.weak("盤面へ来る量そのものです。設定した時刻の間は、直線でつないだ値になります");
    point_rows(
        ui,
        &mut draft.demand,
        ("分に", "件/秒"),
        Field::Demand,
        reasons,
    );
    if ui.button("需要を設定する時刻を追加").clicked() {
        draft.demand.push((String::new(), String::new()));
    }
    // 全部消すと 0 になることを言う——「消したら元に戻る」と誤解させない
    ui.weak("全部消すと、需要は 0 になります");
}

/// 倍率——入力の形が違っても、器は段階カーブ1種類。
fn points_section(ui: &mut egui::Ui, draft: &mut LoadDraft, reasons: &mut Reasons) {
    ui.heading("倍率（時刻で変わる）");
    ui.weak("設定した時刻から、次の時刻まで効きます。何も設定しなければ、ずっと 1倍 です");
    point_rows(
        ui,
        &mut draft.points,
        ("分から", "倍"),
        Field::Point,
        reasons,
    );
    ui.horizontal(|ui| {
        if ui.button("倍率を変更する時刻を追加").clicked() {
            draft.points.push((String::new(), String::new()));
        }
        // 急増は2点の近道——器を増やさない（docs/66 の決めること9）
        if ui
            .button("負荷の急増を追加（40分に5倍、80分に1倍）")
            .on_hover_text("いまの設定は残したまま、2つの時刻を足します")
            .clicked()
        {
            draft.points.push(("40".to_owned(), "5".to_owned()));
            draft.points.push(("80".to_owned(), "1".to_owned()));
            // 打ちかけではなく完成した2行を足したので、重なりはすぐに言う
            draft.checked = true;
            draft.reveal = true;
        }
    });
}
