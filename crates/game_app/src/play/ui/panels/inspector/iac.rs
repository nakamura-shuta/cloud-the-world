//! IaC DETAILS 節（台帳のプロパティ一覧と、その見出し。docs/42 §2.14）。
//!
//! 「何を出すか」がここ。「どう打たせて、どう受け取るか」は
//! [`panels::property_edit`](crate::play::ui::panels::property_edit)（docs/42 §2.11）。
//! 正本は書かない——打たれたことは `EditAction` の箱へ積むだけ。

use bevy_egui::egui;

use sim_core::Catalog;

use crate::play::ui::inspector::{self, DetailSection};
use crate::play::ui::panels::property_edit::iac_property_row;

/// IaC DETAILS: 台帳のプロパティ（docs/18 §4）。
///
/// 既定では全件を出さない（docs/18 §5.7。Lambda 48行・RDS 99行は多すぎる）——出すのは
/// このノードで値を見られる／いま設定できる項目だけで、切替で全件へ。
/// 判断は `inspector` の純関数（絞り込み・件数の文言・必須の警告）で、ここは並べるだけ。
#[allow(clippy::too_many_arguments)] // 画面の状態と、欄を決めるのに要るものの列挙
pub(crate) fn detail_iac(
    ui: &mut egui::Ui,
    service: &str,
    view: crate::play::design::document::NodeIaCView<'_>,
    in_design: bool,
    editing: &mut crate::play::project::edit::EditTarget,
    action: &mut Vec<crate::play::project::edit::EditAction>,
    show_all: &mut bool,
    // 候補を引くために要る（`InstanceType` の候補はカタログのバリアントID）。
    // 判断は `edit::edit_widget` の1か所で、ここは渡すだけ
    catalog: &Catalog,
    tune: crate::play::project::TuneRule<'_>,
) {
    let props = view.props;
    // 組むのは常に全件。必須の警告（下）は絞り込みの前の姿を見る
    let all = inspector::iac_details(service, props, view.bound);
    let missing = inspector::missing_required(&all, view.source);
    // 畳むかはリソースの集合で決まる（docs/18 §5.9）——`groups` の行数では決めない。
    // 絞り込みで行が0になった型も、リソースとしては在る
    let layout = inspector::detail_layout(props, view.bound);
    let scope = if *show_all {
        inspector::DetailScope::All
    } else {
        inspector::DetailScope::Relevant
    };
    let groups = inspector::visible(all, scope);
    let total: usize = groups
        .iter()
        .flat_map(|g| g.instances.iter())
        .map(|i| i.rows.len())
        .sum();
    egui::CollapsingHeader::new(iac_heading(ui, total, &layout))
        .id_salt("sec_iac")
        .show(ui, |ui| {
            // 絞り込みに関わらず出す（docs/18 §5.7）——欠けている必須は隠れている行にも在る
            if !missing.is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 180, 90),
                    inspector::MISSING_REQUIRED_HEADING,
                );
                for m in &missing {
                    ui.colored_label(egui::Color32::from_rgb(230, 180, 90), m.text());
                }
            }
            // 切替は先に出す——絞り込みの結果が空でも、全件への入口は消さない
            if inspector::definition_count(service) > 0 {
                ui.checkbox(show_all, inspector::show_all_label(service));
            }
            // 下の早期 return より前に置く（docs/50 §4.4 B-8）——正本を持たない建物では
            // `groups` も空になる
            if view.bound.is_empty() {
                ui.weak("取り込んだリソースなし");
            }
            if groups.is_empty() {
                ui.weak(if inspector::definition_count(service) == 0 {
                    "このサービスは台帳にありません"
                } else {
                    // 絞り込んだ結果であると言う（「無い」だと定義そのものが消えたように読める）
                    "値のある項目も、いま設定できる項目もありません。\
                     「すべての定義を表示」で全件を見られます"
                });
                return;
            }
            // 1種1件のときだけ畳む（docs/18 §5.9。判断は `detail_layout` / `flattens`）。
            // 畳む側を先に置く——見出しに併記した論理IDの直後に、その行が来る
            let (flat, nested): (
                Vec<&inspector::ResourceGroup>,
                Vec<&inspector::ResourceGroup>,
            ) = groups.iter().partition(|g| layout.flattens(g));
            for g in flat {
                // 折りたたみは出さないが CFn 型は消さない——見出しの論理IDと併せて、
                // 書き出したテンプレートの1行がそのまま指せる
                ui.weak(&g.cfn_type);
                for inst in &g.instances {
                    for row in &inst.rows {
                        iac_property_row(
                            ui,
                            row,
                            inst.logical_id.as_ref(),
                            props,
                            in_design,
                            editing,
                            action,
                            catalog,
                            tune,
                        );
                    }
                }
            }
            for g in nested {
                let count: usize = g.instances.iter().map(|i| i.rows.len()).sum();
                egui::CollapsingHeader::new(format!("{} ({count})", g.short_name))
                    .id_salt(&g.cfn_type)
                    .show(ui, |ui| {
                        ui.weak(&g.cfn_type);
                        for inst in &g.instances {
                            // 実体ごとに1つ——型で畳むと、同じ型の2つ目が消える（docs/18 §3.4）
                            match &inst.logical_id {
                                Some(id) => {
                                    egui::CollapsingHeader::new(id.as_str())
                                        .id_salt(id.as_str())
                                        .show(ui, |ui| {
                                            for row in &inst.rows {
                                                iac_property_row(
                                                    ui,
                                                    row,
                                                    Some(id),
                                                    props,
                                                    in_design,
                                                    editing,
                                                    action,
                                                    catalog,
                                                    tune,
                                                );
                                            }
                                        });
                                }
                                None => {
                                    // 実体が無い＝定義だけなので編集できないと言う（docs/18 §5.7）
                                    // ——黙って触れない欄を並べると壊れて見える
                                    if let Some(note) = inst.unbound_note() {
                                        ui.weak(note);
                                    }
                                    for row in &inst.rows {
                                        iac_property_row(
                                            ui, row, None, props, in_design, editing, action,
                                            catalog, tune,
                                        );
                                    }
                                }
                            }
                        }
                    });
            }
        });
}

/// `Properties (7)` の見出し。畳んだときは論理IDを小さく併記する（docs/18 §5.9）
/// ——落とすと、書き出したテンプレートとの対応が読めなくなる。
fn iac_heading(ui: &egui::Ui, total: usize, layout: &inspector::DetailLayout) -> egui::WidgetText {
    let head = format!("{} ({total})", DetailSection::IacDetails.label());
    let Some(id) = layout.flattened() else {
        return head.into();
    };
    // 2つの字体を1つの見出しに混ぜるので `LayoutJob`（`WidgetText` としてそのまま渡せる）
    let mut job = egui::text::LayoutJob::default();
    for part in [
        egui::RichText::new(head),
        egui::RichText::new(format!("  {id}")).weak().small(),
    ] {
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    job.into()
}
