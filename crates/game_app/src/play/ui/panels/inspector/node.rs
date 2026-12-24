//! 建物のインスペクタの組み立て役（docs/42 §2.12〜§2.14）。
//!
//! 薄く保つ——節を順に呼び、押されたことを [`NodePanel`] で返すだけ。新しい節をここへ直接
//! 書かない（1節1ファイル）。行数で見張る番人（`the_node_inspector_stays_an_assembler`）は
//! 2026-12-18 に外した（docs/71 §5.4）が、規律としては残る。
//!
//! 撤去・門の開閉・選択の解除・上書きを開くことは、どれも返り値である——描いている最中に
//! 動かすと、同じフレームの後続のパネルが動いた後を読む。
//!
//! 引数が多いのは画面の状態を数え上げているだけ。巨大な `Context` へ束ねない（docs/42 §4
//! ——共通化は不変条件・原子性・入力の意味の3つが一致するときだけ）。

use bevy_egui::egui;
use bevy_egui::egui::Ui;
use iac_core::cfn::LogicalId;
use sim_core::{Catalog, Mission, Node, NodeId};

use crate::play::Phase;
use crate::play::design::city::CityGraph;
use crate::play::design::document::IaCState;
use crate::play::diagnostics::Diagnostic;
use crate::play::project::edit::EditAction;
use crate::play::simulation::billing;
use crate::play::simulation::run::SimRes;
use crate::play::ui::panels::inspector::billing::{detail_billing, variant_summary};
use crate::play::ui::panels::inspector::iac::detail_iac;
use crate::play::ui::panels::inspector::network::detail_network;
use crate::play::ui::panels::inspector::performance::detail_performance;
use crate::play::ui::panels::inspector::security::detail_security;
use crate::play::ui::panels::inspector::watcher::{detail_alarm_sink, detail_watcher};
use crate::play::ui::sim_section::SimEdit;

/// 建物のインスペクタが押されて決まったこと。選択は `hud::ui` が描き終えてから外し、
/// 盤面・正本への操作は頼みごととして `apply_hud_requests` が当てる。
pub(crate) struct NodePanel {
    /// 選択を外す（`close`・撤去のあと・不明なサービス）
    pub(crate) deselect: bool,
    /// この建物を撤去する（正本と盤面の両方を消すのは `apply_hud_requests`）
    pub(crate) demolish: bool,
    /// 門（SG）の開閉を反転する
    pub(crate) toggle_gate: bool,
    /// 建物が無いリソースの SIMULATION 上書きを開く（docs/25 §3）
    pub(crate) open_override: Option<LogicalId>,
    /// 覆った矩形
    pub(crate) rect: egui::Rect,
}

/// 建物のインスペクタを描く。
#[allow(clippy::too_many_arguments)] // 画面の状態を数え上げているだけ
pub(crate) fn node_inspector(
    root: &mut Ui,
    id: NodeId,
    node: &Node,
    m: &Mission,
    city: &CityGraph,
    catalog: &Catalog,
    sim: Option<&SimRes>,
    iac_state: &IaCState,
    sim_overrides: &crate::sim_overrides::SimOverrides,
    phase: Phase,
    diagnostics: &[Diagnostic],
    edit_actions: &mut Vec<EditAction>,
    sim_edits: &mut Vec<SimEdit>,
    traffic: &mut crate::play::ui::sim_section::TrafficInput,
    token_input: &mut crate::play::ui::sim_section::TokenInput,
    editing: &mut crate::play::project::edit::EditTarget,
    scope: &mut crate::play::ui::hud::DetailScopeUi,
    network_op: &mut Option<iac_core::network_ops::NetworkOp>,
    // 型を変えてよいか（docs/71 R2-4）——プロパティの欄と SIMULATION の欄へ渡す
    tune: crate::play::project::TuneRule<'_>,
) -> NodePanel {
    let mut panel = NodePanel {
        deselect: false,
        demolish: false,
        toggle_gate: false,
        open_override: None,
        rect: egui::Rect::NOTHING,
    };
    // 幅: バッジ・名前・入力欄・「消す」が1行に並び、見出しにサービス名と論理IDが並ぶので、
    // 狭いと折り返して対応が追えない。固定のまま（理由は左パネルの注記と同じ）。
    // 線のパネルと同じ数にする。`FIELD_WIDTH` は広げない——入力欄が伸びると値の右端が読みにくい
    let node_panel = egui::Panel::right(crate::play::ui::panels::RIGHT_INSPECTOR_ID)
        .exact_size(420.0)
        .show(root, |ui| {
            ui.heading("建物");
            let Some(def) = catalog.service(&node.service.service) else {
                ui.label("（知らないサービス）");
                if ui.button("閉じる").clicked() {
                    panel.deselect = true;
                }
                return;
            };
            // どの建物のことかを見出しで言う——サービス名だけでは、EC2 が3台在ると3つとも
            // 「Amazon EC2」になる。判断は `inspector::NodeTitle` の純関数
            let title =
                crate::play::ui::inspector::NodeTitle::new(&def.name, iac_state.resources_of(id));
            ui.horizontal_wrapped(|ui| {
                ui.strong(&title.service);
                if let Some(logical) = &title.logical_id {
                    // 弱い字にする——名前より目立つと、正本のIDがサービスの一部のように読める
                    ui.weak(format!("({logical})"));
                }
            });

            // バリアントは表示だけ（docs/22 §4.2）——正本は CFn プロパティからの導出値で、
            // 変える入口は下の Properties の1本だけ
            let chosen = node.service.variant.clone();
            variant_summary(ui, def, &chosen);

            // --- 診断のノード枠（このノードぶん・docs/24 §6）---
            //
            // 編集しているのは右パネルなので、報告も同じ側に出す。要約枠と同じレンダラ・
            // 同じ集合を通す（docs/24 §7 契約4）——`(code, scope)` が同じなら1件である。
            //
            // 下の `ScrollArea` にも折りたたみにも入れない——左パネルで2度、画面に何も
            // 出ない穴を開けた。
            //
            // `RowAction` の腕は畳まない——足した腕が「この面ではどうするか」を決めないまま
            // 既定へ倒れるのを止める
            match crate::play::diagnostics::frame(
                ui,
                "diag_node",
                &crate::play::diagnostics::for_node(diagnostics, id),
                // ここからは飛ばない——既にその建物を選んでいる（14b ⓑ）
                false,
            ) {
                crate::play::diagnostics::RowAction::OpenOverride(logical) => {
                    panel.open_override = Some(logical);
                }
                // 消す行はここへ来ない——`for_node` は `Scope::Node` だけを絞り、
                // 孤立した Group は `Scope::Resource`（入口は左パネル）
                crate::play::diagnostics::RowAction::Remove(_) => {}
                // `can_go: false` で渡しているので来ない（14b ⓑ）
                crate::play::diagnostics::RowAction::Go(_) => {}
                crate::play::diagnostics::RowAction::None => {}
            }

            // ============ 概要（常時見える）============
            // 全部を同じ密度では出せない（docs/14 UI/UX⑤）。ここは「いま効いている状態」だけ
            let stat = sim
                .as_ref()
                .and_then(|s| s.last.as_ref())
                .and_then(|r| r.node_stats.iter().find(|ns| ns.id == id))
                .cloned();
            match &stat {
                Some(ns) => {
                    // 桁の規則は純関数1本（docs/50 §4.2 判断3）——場所ごとに書式を書くと食い違う
                    let u = crate::play::ui::inspector::utilization(ns.utilization);
                    let text = format!(
                        "負荷: {}",
                        crate::play::ui::inspector::load_text(ns.utilization)
                    );
                    if u.over {
                        ui.colored_label(egui::Color32::from_rgb(255, 80, 60), text);
                    } else {
                        ui.label(text);
                    }
                    if let Some(units) = ns.units {
                        ui.label(format!("台数: {units}"));
                    }
                    // ボトルネック軸（docs/05 §4）。「なぜ詰まったか」は全体の利用率だけでは分からない。
                    // `None` は4軸とも同じ（軸を明示していないミッション）で、言うことが無い
                    if let Some(axis) = ns.bottleneck {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 200, 90),
                            format!("処理能力を制限している要因: {}", billing::axis_label(axis)),
                        );
                    }
                }
                None => {
                    ui.label("負荷: -（走らせていません）");
                    // ボトルネック軸は負荷に依存しない（docs/30 §2.3。`tightest` の入力はカタログと
                    // `workload` だけ）ので、設計中も出す。実行中の値と混ぜず、「見込み」と書く
                    if let Some(v) = def.variant(&chosen) {
                        let w = node.workload.unwrap_or_default().per_request();
                        if let Some(axis) = v.effective_resources().tightest(&w).1 {
                            ui.weak(format!(
                                "処理能力を制限している要因: {}（見込み）",
                                billing::axis_label(axis)
                            ));
                        }
                    }
                }
            }
            let out = city.graph.targets_of(id).count();
            let inc = city.graph.edges().iter().filter(|(_, b)| *b == id).count();
            ui.label(format!("線: 入 {inc} ／ 出 {out}"));
            if inc == 0 && out == 0 {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 180, 90),
                    "線につながっていません",
                );
            }
            if !node.gate_open {
                // 「門」は盤面の赤いバーと同じ言葉（`rendering::buildings::gate_visual`・`play::simulation::alarm`）
                ui.colored_label(
                    egui::Color32::from_rgb(255, 80, 60),
                    "門が閉じています（ここで止まります）",
                );
            }
            ui.separator();

            // ============ 詳細（折りたたみ）============
            // 行数が読めないのでスクロールさせる（IaC DETAILS は RDS で99行）
            egui::ScrollArea::vertical()
                .id_salt("inspector_detail")
                .show(ui, |ui| {
                    detail_performance(
                        ui,
                        def,
                        &chosen,
                        node,
                        stat.as_ref(),
                        sim.and_then(|s| s.last.as_ref())
                            .map(|r| r.regions.as_slice())
                            .unwrap_or(&[]),
                        // 射影が作った報告をそのまま渡す（docs/43 段3。画面で導出をやり直さない）
                        iac_state
                            .reservations
                            .derived_units
                            .iter()
                            .find(|u| u.node == node.id),
                    );
                    detail_billing(ui, def, &chosen);
                    // 属するネットワークも NETWORK 節へ（docs/34 段3）
                    detail_network(
                        ui,
                        inc,
                        out,
                        iac_state
                            .resources_of(id)
                            .first()
                            .map(|l| {
                                crate::play::ui::network_panel::network_of(iac_state.resources(), l)
                            })
                            .unwrap_or_default(),
                        network_op,
                        // 正本が在って設計フェーズのときだけ（ミッションには正本が無く、実行中は構成を触らない）
                        matches!(phase, Phase::Design) && iac_state.document.is_some(),
                    );
                    let gate_editable = sim.is_none_or(|s| s.outcome.is_none());
                    // 取り込んだ実値を渡す。組み立ては `IaCState::view_for`——ここで組むと、試験が本番を通らない
                    let view = iac_state.view_for(id);
                    let sgs = iac_state
                        .resources_of(id)
                        .first()
                        .map(|l| {
                            crate::play::ui::network_panel::network_of(iac_state.resources(), l)
                                .security_groups
                        })
                        .unwrap_or_default();
                    if detail_security(
                        ui,
                        &def.id,
                        node.gate_open,
                        gate_editable,
                        view.bucket,
                        &sgs,
                    ) {
                        // 盤面もシムも触らない——反転と `sync_sim_graph` の対は `apply_hud_requests` が当てる
                        panel.toggle_gate = true;
                    }
                    // --- SIMULATION（docs/14 §2.4・docs/25）---
                    //
                    // `Properties` と混ぜない——あちらは書き出しに含まれる CFn の設定、こちらはシムだけの層。
                    // 主リソースは1つ（docs/17 §9-1）なので、対応表の先頭がこのノードの正本
                    if let Some(logical) = view.bound.first() {
                        crate::play::ui::sim_section::sections(
                            ui,
                            &crate::play::ui::sim_section::capacity_view(
                                iac_state.document.as_ref(),
                                logical,
                                sim_overrides,
                                catalog,
                                tune,
                            ),
                            id,
                            def,
                            // 正本を読んで入口の条件を決める（docs/56 §5.1）——`accepts_traffic` だけでは、
                            // 何にも反応しない規則にも欄が出る
                            crate::play::ui::sim_section::RouterEntry::of(
                                iac_state
                                    .document
                                    .as_ref()
                                    .and_then(|d| d.resources.get(logical)),
                            ),
                            &chosen,
                            node.traffic,
                            crate::play::simulation::entrance::demand_peak_at(
                                &city.graph,
                                catalog,
                                m,
                                id,
                            ),
                            traffic,
                            node.tokens,
                            token_input,
                            sim_edits,
                        );
                    }
                    // --- 見張るもの（docs/68 §2 ⑥）---
                    //
                    // CloudWatch で唯一の新しい面。警報・📊 総覧・実測値には足さない（同じ数字を2か所で作らない）
                    if def.id == "cloudwatch"
                        && let Some(logical) = view.bound.first()
                    {
                        let v = crate::play::ui::watcher::watcher_view(
                            iac_state.resources(),
                            &iac_state.bindings,
                            logical,
                            id,
                            node.region.clone(),
                            sim,
                            &|l| {
                                crate::play::placement::naming::building(
                                    &city.graph,
                                    &iac_state.bindings,
                                    iac_state.bindings.owner_of(l).unwrap_or(id),
                                )
                            },
                        );
                        detail_watcher(ui, &v);
                    }
                    // --- 監視イベントを受けている建物（docs/68 §2 ①）---
                    //
                    // `cloudwatch` に限らない。1件も受けていなければ節ごと出ない（`detail_alarm_sink` が決める）
                    detail_alarm_sink(ui, crate::play::ui::watcher::handled_by(sim, id));
                    detail_iac(
                        ui,
                        &def.id,
                        view,
                        matches!(phase, Phase::Design),
                        editing,
                        edit_actions,
                        &mut scope.0,
                        catalog,
                        tune,
                    );
                });
            ui.separator();

            // 撤去は設計フェーズ＋placeable のみ（実行中の削除は不可）。
            // 項目のクリア（`×`）と同じ見た目にしない——建物は配線ごと消えるので、戻す手間が違う
            if matches!(phase, Phase::Design) && m.can_place(&def.id) {
                let demolish =
                    egui::Button::new("取り外す").fill(egui::Color32::from_rgb(120, 40, 30));
                if ui.add(demolish).clicked() {
                    // どのノードかを覚えるだけ。消すのは描き終えてから（`edit_actions` と同じ規律）
                    panel.demolish = true;
                    panel.deselect = true;
                }
            }
            if ui.button("閉じる").clicked() {
                panel.deselect = true;
            }
        });
    panel.rect = node_panel.response.rect;
    panel
}
