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
use sim_core::{Catalog, NodeId, Role};

use crate::dialogs::{FrontDialog, FrontWindow};
use crate::play::design::city::CityGraph;
use crate::play::design::load::{LoadDraft, Settled, settle};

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
    ui.button("⚡")
        .on_hover_text("負荷: 入口の量と、時刻で変わる倍率をまとめて決めます（⌘K / Ctrl+K）")
        .clicked()
        && !dialog.any_open()
}

/// 窓を描く。中身は呼び手が渡した打ちかけ——ここでは盤面を読み直さない。
pub fn window(
    ctx: &egui::Context,
    dialog: &mut FrontDialog,
    draft: &mut LoadDraft,
    city: &CityGraph,
    catalog: &Catalog,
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
    egui::Modal::new(egui::Id::new("load_modal")).show(ctx, |ui| {
        ui.set_min_width(520.0);
        ui.heading("負荷");
        // 出していない節の話を書かない（ミッションで「倍率も決まる」と読める文は嘘になる）
        ui.weak(if is_sandbox {
            "入口の量と、時刻で変わる倍率を決めます"
        } else {
            "入口の量を決めます（倍率はサンドボックスだけです）"
        });
        ui.separator();

        egui::ScrollArea::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                entries_section(ui, draft, city, catalog);
                // ミッションでは倍率を出さない（決めること4）——負荷を下げて評価条件を回避できるため
                if is_sandbox {
                    ui.separator();
                    demand_section(ui, draft, can_edit_demand);
                    ui.separator();
                    points_section(ui, draft);
                }
            });

        if !draft.errors.is_empty() {
            ui.separator();
            // 理由は全部出す（1つずつ直させない）
            for e in &draft.errors {
                // 色は診断と同じ1本から（docs/50）
                crate::play::diagnostics::style::DiagnosticStyle::of(
                    crate::play::diagnostics::Severity::Blocking,
                )
                .label(ui, e);
            }
        }

        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("まとめて適用").clicked() {
                match settle(draft, city, can_edit_demand) {
                    Ok(settled) => {
                        draft.errors.clear();
                        answer = Answer::Apply(settled);
                    }
                    // 1つでも通らなければ、1つも当てない。窓は開いたまま
                    Err(reasons) => draft.errors = reasons,
                }
            }
            if ui.button("取消").clicked() {
                answer = Answer::Cancel;
            }
        });
    });
    answer
}

/// 入口——単位ごとに節を分け、節の中だけで合計する（決めること1・8）。
fn entries_section(ui: &mut egui::Ui, draft: &mut LoadDraft, city: &CityGraph, catalog: &Catalog) {
    if draft.entries.is_empty() {
        ui.weak("入口を持てる建物がありません");
        return;
    }
    // 単位は `sim_section::inflow_unit` の1本から（ここで綴らない）
    let role_of = |id: NodeId| -> Option<Role> {
        city.graph
            .node(id)
            .and_then(|n| catalog.resolve(&n.service))
            .map(|(def, _)| def.role)
    };
    let mut units: Vec<&'static str> = Vec::new();
    for (id, _) in &draft.entries {
        if let Some(role) = role_of(*id) {
            let u = crate::play::ui::sim_section::inflow_unit(role);
            if !units.contains(&u) {
                units.push(u);
            }
        }
    }
    for unit in units {
        // 単位を跨いで足さない（決めること1）
        let total: f64 = draft
            .entries
            .iter()
            .filter(|(id, _)| {
                role_of(*id).is_some_and(|r| crate::play::ui::sim_section::inflow_unit(r) == unit)
            })
            .filter_map(|(_, text)| text.trim().parse::<f64>().ok())
            .sum();
        ui.horizontal(|ui| {
            ui.heading(format!("入口 — {unit}"));
            ui.weak(format!("合計 {total:.0}"));
        });
        for (id, text) in draft.entries.iter_mut() {
            if role_of(*id).is_none_or(|r| crate::play::ui::sim_section::inflow_unit(r) != unit) {
                continue;
            }
            ui.horizontal(|ui| {
                // 呼び名は `naming::building` の1本（docs/50 §3.1）
                ui.label(crate::play::placement::naming::building(
                    &city.graph,
                    &iac_core::NodeBindings::default(),
                    *id,
                ));
                ui.add(egui::TextEdit::singleline(text).desired_width(90.0));
                ui.weak(unit);
            });
        }
    }
    ui.weak("空欄にすると、その入口を外します（0 は「0 件」という意味ではありません）");
}

/// シナリオの需要（docs/61 §5.2a）。`sandbox.ron` が宣言している需要を、触れる形で見せる。
///
/// 倍率と同じ表に見えるが規則が違う（需要は折れ線・倍率は階段）ので、節を分け、字でも言う。
fn demand_section(ui: &mut egui::Ui, draft: &mut LoadDraft, can_edit: bool) {
    ui.heading("シナリオの需要");
    if !can_edit {
        // 消さずに理由を出す（docs/14 §2.10）
        ui.weak("実行中は変えられません（走っている予測には届かないため）");
        for (at, rps) in &draft.demand {
            ui.weak(format!("{at} 分に {rps} rps"));
        }
        return;
    }
    ui.weak("盤面へ来る量そのものです。点と点は直線でつなぎます（倍率は階段）");
    let mut remove = None;
    for (i, (at, rps)) in draft.demand.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(at).desired_width(60.0));
            ui.weak("分に");
            ui.add(egui::TextEdit::singleline(rps).desired_width(60.0));
            ui.weak("rps");
            if ui.small_button("消す").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        draft.demand.remove(i);
    }
    if ui.button("点を足す").clicked() {
        draft.demand.push((String::new(), String::new()));
    }
    // 全部消すと 0 になることを言う——「消したら元に戻る」と誤解させない
    ui.weak("点を全部消すと、需要は 0 になります");
}

/// 倍率——入力の形が違っても、器は段階カーブ1種類。
fn points_section(ui: &mut egui::Ui, draft: &mut LoadDraft) {
    ui.heading("倍率（時刻で変わる）");
    ui.weak("点を置くと、その時刻から次の点まで効きます。点が無ければ、ずっと ×1.0");
    let mut remove = None;
    for (i, (at, factor)) in draft.points.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(at).desired_width(60.0));
            ui.weak("分から");
            ui.weak("×");
            ui.add(egui::TextEdit::singleline(factor).desired_width(60.0));
            if ui.small_button("消す").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        draft.points.remove(i);
    }
    ui.horizontal(|ui| {
        if ui.button("点を足す").clicked() {
            draft.points.push((String::new(), String::new()));
        }
        // スパイクは2点の近道——器を増やさない（docs/66 の決めること9）
        if ui.button("スパイクを入れる").clicked() {
            draft.points.push(("40".to_owned(), "5".to_owned()));
            draft.points.push(("80".to_owned(), "1".to_owned()));
        }
    });
}
