//! PERFORMANCE 節（容量・基準レイテンシ・軸別のメーター。docs/42 §2.13）。
//! 読むだけ（`&mut` は描き先の `ui` だけ）。

use bevy_egui::egui;

use crate::play::simulation::billing;
use crate::play::ui::inspector::{self, DetailSection};
use crate::play::ui::panels::capacity_view::show_capacity;
use crate::play::ui::panels::left_input::meter;

/// PERFORMANCE: 容量・レイテンシ・軸別の使われ方。
pub(crate) fn detail_performance(
    ui: &mut egui::Ui,
    def: &sim_core::ServiceDef,
    variant: &str,
    node: &sim_core::Node,
    stat: Option<&sim_core::NodeStat>,
    regions: &[sim_core::RegionConcurrency],
    // この建物の台数がどう決まったか（docs/43 段3）。`None` = 台数を持たない建物
    units: Option<&crate::iac::projection::DerivedUnits>,
) {
    egui::CollapsingHeader::new(DetailSection::Performance.label())
        .id_salt("sec_perf")
        .show(ui, |ui| {
            let Some(v) = def.variant(variant) else {
                ui.weak("（型が見つかりません）");
                return;
            };
            // 容量欄（docs/16 S2）。出荷カタログは全 variant が移行前なので legacy の1行だけ
            show_capacity(ui, &v.perf_model());
            ui.label(format!("もとの応答時間: {:.0} ms", v.base_latency_ms));

            // 台数の由来は3つの事実に分ける（docs/43 段3）——範囲が正本由来でも、`DesiredCapacity` が
            // 読めなければ開始台数は正本由来ではない。1つの札に潰すと嘘になる。
            // 文言は `iac::projection` の純関数から取る。戻した理由は診断が出す（2か所に出さない）
            if let Some(u) = units {
                ui.label(u.range_line());
                ui.label(u.start_line());
            }
            if let Some(e) = node.elastic.as_ref().or(v.elastic.as_ref()) {
                ui.weak(crate::iac::projection::policy_line(e));
            }
            // Serverless では実行時間の代理（docs/19 §9）。書かないと P95（エンドツーエンド）と
            // 食い違って見えたときに壊れて見える
            if def.role == sim_core::Role::Serverless {
                ui.weak("↑ この関数の実行時間（全体の遅延ではない）");
                ui.weak("必要な同時実行数の目安 ＝ 1秒あたりの呼び出し数 × 実行時間（秒）");
            }

            let Some(ns) = stat else {
                ui.weak("処理の制約になる要因は、実行すると出ます");
                return;
            };
            // 並行実行の観測（docs/19 §11-B）。未予約は個別上限を持たないので、
            // 共有プールまで併記しないと「なぜ弾かれたか」が読めない。
            // 文言は警報と同じ1本（`inspector::concurrency_detail`）
            if def.role == sim_core::Role::Serverless {
                ui.label(format!(
                    "同時実行数: {}",
                    inspector::concurrency_detail(
                        node.id,
                        node.reserved_concurrency,
                        ns.in_flight,
                        regions,
                    )
                ));
                // Provisioned は Reserved の枠表示と混ぜない（docs/21 受入12）——「ウォーム N / 実行中 M」
                if let Some(provisioned) = node.provisioned_concurrency {
                    ui.label(format!(
                        "常時ウォーム: {:.0} / {provisioned} 環境（実行中 {:.0}）",
                        ns.warm, ns.in_flight
                    ));
                }
                if ns.on_demand_spillover_rps > 0.5 {
                    // 実測のコールドスタート回数のように見せない（docs/21 §2.2・受入13）
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 170, 90),
                        format!(
                            "起動待ちで遅れうる呼び出し: {:.0}件/秒（+{:.0}ms）",
                            ns.on_demand_spillover_rps,
                            def.variant(variant).map(|v| v.cold_start_ms).unwrap_or(0.0)
                        ),
                    );
                    // P95 と食い違って見える理由（docs/21 受入14）
                    ui.weak("↑ P95 に加算（上の実行時間には含まない）");
                }
                if ns.throttled_rps > 0.5 {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 170, 90),
                        format!(
                            "同時実行数の上限で断られています: {:.0}件/秒",
                            ns.throttled_rps
                        ),
                    );
                }
                // 別の落ち方を混ぜない（docs/30 §2.1）——「上限で断られた」と「時間切れで失敗した」は
                // 原因が違い、同じ箱に入れると、上限を上げても直らないのに上限のせいだと読める
                if ns.timed_out_rps > 0.5 {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 170, 90),
                        format!(
                            "時間切れで失敗しています: {:.0}件/秒（Timeout を超えた）",
                            ns.timed_out_rps
                        ),
                    );
                }
            }
            // 軸別ミニバー（docs/05 §4）。全体の利用率だけでは詰まりの所在が分からない
            let units = ns.units.map(|u| u as f64).unwrap_or(1.0);
            let workload = node.workload.unwrap_or_default();
            for (axis, u) in
                billing::axis_utils(v.effective_resources(), &workload, units, ns.utilization)
            {
                let hot = ns.bottleneck == Some(axis);
                meter(
                    ui,
                    // 全体の利用率と同じ規則を通す（docs/50 §4.2 判断3）
                    format!(
                        "{}: {}",
                        billing::axis_label(axis),
                        crate::play::ui::inspector::utilization(u).text
                    ),
                    u as f32,
                    // ボトルネック軸だけ赤く、それ以外は中立の灰色
                    if hot { Some(false) } else { None },
                );
            }
            if ns.queue_len > 0.5 {
                ui.label(format!("処理待ち: {:.0}件", ns.queue_len));
            }
        });
}
