//! 処理能力の総覧を出す窓（docs/66 §6）。
//!
//! 非モーダル——総覧は走らせながら見るもの（docs/14 §2.10「観察を妨げない」）で、モーダルだと
//! 開いている間は盤面が見えない（docs/50 §3.1-4）。`FrontDialog`（答えるまで先へ進めない窓の器）
//! には入れない。
//!
//! 自前でポインタの判定を書かない——盤面の入力は `not(egui_wants_any_pointer_input)` で絞ってあり
//! （`play/mod.rs`）、本物の `egui::Window` なら egui がそれを立てる。
//!
//! ここで探さない・数えない——中身は [`crate::play::simulation::capacity::overview`] が組み、窓は並べるだけ。

use bevy::prelude::Resource;
use bevy_egui::egui;
use sim_core::NodeId;

use crate::dialogs::FrontDialog;
use crate::play::simulation::capacity::{
    CapacityRow, EntryRow, Overview, Place, ProblemRow, Trouble,
};
use crate::play::simulation::observed::quantity;
use crate::play::ui::inspector::load_text;

/// 窓が開いているか。
///
/// [`crate::play::TransientUiReset`] へ足してある（入り直しで前の盤面の窓を持ち越さない）。
/// 試験世界への登録は番人 `the_reset_test_world_registers_every_transient` が見る。
#[derive(Resource, Default)]
pub struct CapacityWindow {
    pub open: bool,
}

/// 左パネルのボタン。キーボードだけでは誰も気付かないので常設する（🔍 と同じ理由）。
/// 🔍 の隣に置く——どちらも「見るための道具」である。
pub fn capacity_button(ui: &mut egui::Ui, dialog: &FrontDialog) -> bool {
    // 字はフォントに在るものだけ（番人 `the_ui_only_uses_glyphs_some_loaded_font_has` が見る）
    ui.button("📊 処理能力")
        .on_hover_text(
            "どれだけ処理できるか: 入口の量・建物ごとの処理上限・詰まっているところを一覧します（⌘L / Ctrl+L）",
        )
        .clicked()
        && !dialog.any_open()
}

/// 窓を描く。戻りは「この建物へ行きたい」という要求だけ。
///
/// カメラも選択もここでは触らない——当てるのは `hud::ui` で、経路は検索の窓（docs/65）と同じ1本。
pub fn window(
    ctx: &egui::Context,
    win: &mut CapacityWindow,
    ov: &Overview,
    here: Option<&str>,
) -> Option<NodeId> {
    if !win.open {
        return None;
    }
    let mut go = None;
    let mut open = win.open;
    egui::Window::new("処理能力")
        .open(&mut open)
        .resizable(true)
        .default_width(420.0)
        // 既定の位置は左パネルの右隣・警報の下——警報は上中央に錨で留まっている
        // （`panels::alert`・`CENTER_TOP` +40）ので、そこへ出すと開いた瞬間に重なる
        .default_pos([336.0, 300.0])
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(460.0)
                .show(ui, |ui| {
                    if !ov.running {
                        // 「いまの実績」と混ぜない（docs/66 §5 の決めること7）
                        ui.weak("走らせていません——いまの流量と詰まりは、走らせると出ます");
                        ui.separator();
                    }
                    entries_section(ui, ov);
                    capacities_section(ui, ov, here, &mut go);
                    jobs_section(ui, ov, here, &mut go);
                    problems_section(ui, ov, here, &mut go);
                });
        });
    win.open = open;
    go
}

/// 入口——単位ごとに節を分ける（docs/66 §5 の決めること1。同じ表に並べると足し算したくなる）。
fn entries_section(ui: &mut egui::Ui, ov: &Overview) {
    if let Some(rps) = ov.user_demand_rps {
        ui.label(format!("利用者の需要（カーブ）  {}件/秒", quantity(rps)));
    }
    if ov.entries.is_empty() {
        if ov.user_demand_rps.is_none() {
            ui.weak(
                "入力を上乗せした建物はありません（シナリオの需要は、盤面の「入口」の印の所に入ります）",
            );
        }
        ui.separator();
        return;
    }
    // 単位の並び順は入口の並び順に従う（別の順位表を作らない）
    let mut seen: Vec<&str> = Vec::new();
    for e in &ov.entries {
        if !seen.contains(&e.unit) {
            seen.push(e.unit);
        }
    }
    for unit in seen {
        ui.heading(format!("入口 — {unit}"));
        for e in ov.entries.iter().filter(|e| e.unit == unit) {
            entry_row(ui, e, ov.running);
        }
    }
    ui.separator();
}

/// 設定値と計算した値を別の行・別の言葉で出す（2026-12-24 UI チェック 24）。
fn entry_row(ui: &mut egui::Ui, e: &EntryRow, running: bool) {
    let per_sec = |v: f64| format!("{}{}", quantity(v), e.unit);
    ui.horizontal(|ui| {
        ui.label(e.place.name.clone());
        ui.weak(e.kind);
    });
    ui.indent(e.place.node, |ui| {
        let Some(m) = &e.measured else {
            ui.label(format!(
                "基本の入力 {} ／ 処理上限 {}{}",
                per_sec(e.base),
                per_sec(e.max),
                if running {
                    "（まだ計算していません）"
                } else {
                    ""
                }
            ));
            return;
        };
        ui.label(if m.outdated || m.factor == 1.0 {
            format!("入力 {}", per_sec(m.input))
        } else {
            format!(
                "基本の入力 {} × {}倍 → 入力 {}",
                per_sec(e.base),
                m.factor,
                per_sec(m.input)
            )
        });
        ui.label(format!(
            "処理上限 {} ・ 建物の負荷 {}",
            per_sec(m.limit),
            load_text(m.load)
        ));
        if let Some(over) = m.excess() {
            ui.colored_label(
                egui::Color32::from_rgb(255, 120, 90),
                format!("⚠ 入力が処理上限を毎秒{}超えています", {
                    let unit = e.unit.trim_end_matches("/秒");
                    format!("{}{unit}", quantity(over))
                }),
            );
        }
        if m.outdated {
            ui.weak(format!(
                "基本の入力を {} に変えました。次の計算から反映します",
                per_sec(e.base)
            ));
        }
    });
}

/// 建物ごとの処理上限——設計中でも出る。
fn capacities_section(
    ui: &mut egui::Ui,
    ov: &Overview,
    here: Option<&str>,
    go: &mut Option<NodeId>,
) {
    if ov.capacities.is_empty() {
        return;
    }
    ui.heading("建物ごとの処理上限");
    // 依存を書いておく（「負荷に依存しない」は誤り）
    ui.weak("カタログの容量と、設定した1件あたりの重さから出しています");
    for c in &ov.capacities {
        capacity_row(ui, c, here, go);
    }
    ui.separator();
}

fn capacity_row(ui: &mut egui::Ui, c: &CapacityRow, here: Option<&str>, go: &mut Option<NodeId>) {
    ui.horizontal(|ui| {
        ui.label(c.place.name.clone());
        // 台数が増えるなら、いまと最大の両方を出す（2026-09-04 利用者判断）——最大だけだと
        // 「上限は高いのに走り始めで詰まった」になり、いまだけだと見出しが嘘になる
        let line = match &c.grows {
            None => format!("{}件/秒", quantity(c.max)),
            Some(g) => format!(
                "開始時 {}台で {}件/秒 ・ 最大 {}台で {}件/秒",
                g.units_now,
                quantity(c.max),
                g.units_max,
                quantity(g.max)
            ),
        };
        ui.weak(line);
        // 4軸とも同じなら言うことが無い
        if let Some(a) = c.axis {
            ui.weak(format!(
                "処理能力を制限している要因: {}",
                crate::play::simulation::billing::axis_label(a)
            ));
        }
        elsewhere(ui, &c.place, here);
        go_button(ui, &c.place, go);
    });
}

/// 時刻駆動の負荷——入口に混ぜない（利用者向けの要求ではない）。
fn jobs_section(ui: &mut egui::Ui, ov: &Overview, here: Option<&str>, go: &mut Option<NodeId>) {
    if ov.jobs.is_empty() {
        return;
    }
    ui.heading("時刻駆動の負荷");
    ui.weak("可用性には数えません（利用者向けの要求ではないため）");
    for j in &ov.jobs {
        ui.horizontal(|ui| {
            ui.label(j.place.name.clone());
            // 作者が書いた量と、いま流れている量を分けて出す（走らせていないときの「0 件/秒」は止まって見える）
            let now = match j.now_per_sec {
                Some(r) => format!("  いま {}件/秒", quantity(r)),
                None => String::new(),
            };
            ui.weak(format!("{}件/分  {}{now}", quantity(j.per_min), j.when));
            elsewhere(ui, &j.place, here);
            go_button(ui, &j.place, go);
        });
    }
    ui.separator();
}

/// 詰まっているところ——色だけに頼らず、必ず語を添える（docs/28 §4.7）。
fn problems_section(ui: &mut egui::Ui, ov: &Overview, here: Option<&str>, go: &mut Option<NodeId>) {
    if !ov.running {
        return;
    }
    ui.heading("詰まっているところ");
    if ov.problems.is_empty() {
        ui.weak("ありません");
        return;
    }
    for p in &ov.problems {
        problem_row(ui, p, here, go);
    }
}

fn problem_row(ui: &mut egui::Ui, p: &ProblemRow, here: Option<&str>, go: &mut Option<NodeId>) {
    ui.horizontal(|ui| {
        let (mark, text) = match &p.trouble {
            Trouble::Overflow { axis, over } => (
                "⛔ 溢れ",
                format!(
                    "{} が {:.0} pt 超過（ジョブの負荷。可用性は下がりません）",
                    crate::play::simulation::billing::axis_label(*axis),
                    over
                ),
            ),
            Trouble::HighLoad { ratio, axis } => (
                if *ratio > 1.0 {
                    "⚠ 処理能力が不足しています"
                } else {
                    "⚠ 高負荷"
                },
                match axis {
                    Some(a) => format!(
                        "{} 制限している要因: {}",
                        load_text(*ratio),
                        crate::play::simulation::billing::axis_label(*a)
                    ),
                    None => load_text(*ratio),
                },
            ),
            Trouble::NoFlow => (
                "⚠ 通信がありません",
                "線はありますが、現在は通信がありません".to_owned(),
            ),
        };
        ui.label(mark);
        ui.label(p.place.name.clone());
        ui.weak(text);
        elsewhere(ui, &p.place, here);
        go_button(ui, &p.place, go);
    });
}

/// 別の地域なら、そう書く（docs/66 受入13）。行を隠さない——出さないと「消えた」と読まれる（docs/65 §5）。
fn elsewhere(ui: &mut egui::Ui, p: &Place, here: Option<&str>) {
    if let Some(r) = &p.region
        && here != Some(r.as_str())
    {
        ui.weak(format!("／ {r}"));
    }
}

/// 戻すのは要求だけ——当てるのは `hud::ui`（検索の窓と同じ経路）。
fn go_button(ui: &mut egui::Ui, p: &Place, go: &mut Option<NodeId>) {
    if ui.small_button("この建物へ行く").clicked() {
        *go = Some(p.node);
    }
}
