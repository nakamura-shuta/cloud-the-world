//! 5) Queue ドレイン（docs/71 R5-9）。

use super::{DrainPlan, Simulation, TickAcc, TickInputs, admission, cost, nodes};
use crate::catalog::{Role, UsageBasis};

impl Simulation {
    /// 段 5) Queue ドレイン（docs/71 R5-7）——① 収集が決めた候補（`DrainPlan`。backlog と
    /// コンシューマ容量だけで決まる）に、受付 → DB 残容量規則の順に当てる。
    ///
    /// 今 tick の投入（`enqueued`）はここでは積まない（積むのは 5b の後）。候補を tick 開始時点の
    /// backlog だけで決めるため（docs/19 §10「2つ目の循環」・§5）——先に積むと、Serverless の
    /// 投入量が `admit` の結果に依存し、その `admit` がこの候補を入力に取るので輪になる。
    ///
    /// ```text
    /// served  = 既存の DB 残容量規則で通せた量   ← 規則は作り替えない
    /// dropped = 受付 - served                    ← 実行はしたが後段で失敗した量
    /// backlog -= served × 60                     ← 失敗ぶんは Queue に残る（次 tick で再試行）
    /// ```
    pub(super) fn drain_queues(
        &mut self,
        inp: &TickInputs,
        acc: &mut TickAcc,
        admitted: &admission::Admissions,
        drain_plans: Vec<DrainPlan<'_>>,
    ) {
        for plan in &drain_plans {
            // ④配り戻しの結果を読むだけ。Serverless 以外は候補がそのまま受付になる
            let admitted: Vec<f64> = plan
                .consumers
                .iter()
                .map(|c| {
                    admission::admitted_on(&admitted.per_edge, [plan.queue], c.id)
                        .unwrap_or(plan.per_consumer)
                })
                .collect();
            let admitted_total: f64 = admitted.iter().sum();
            // 非同期ワーカーの DB 書き込みは同期処理の残容量まで（DB ボトルネックの移動を教える）。
            // ここは通れたかの判定であって、取り出す量の判定ではない
            let served_total = if plan.needs_db {
                let rem_db: f64 = inp
                    .infos
                    .iter()
                    .filter(|i| i.role == Role::Database && i.gate_open)
                    .map(|i| {
                        let used = nodes::state_of(&acc.db_sync_load, i.id).unwrap_or(0.0);
                        (inp.eff_cap(i) - used).max(0.0)
                    })
                    .sum();
                admitted_total.min(rem_db)
            } else {
                admitted_total
            };
            // 通った割合。DB 配分の規則は触らず、上で決まった1つの数から比例で各コンシューマへ戻す
            let pass = if admitted_total > 0.0 {
                served_total / admitted_total
            } else {
                0.0
            };
            // 失敗ぶんは Queue に残る——DB が詰まってもメッセージは失われない
            nodes::set_state(
                &mut self.backlogs,
                plan.queue,
                plan.backlog - served_total * 60.0,
            );
            for (c, admitted) in plan.consumers.iter().zip(&admitted) {
                let admitted = *admitted;
                let util = admitted / inp.eff_cap(c);
                // 複数のキューを消費するワーカーは足す
                nodes::add_util(&mut acc.utils, c.id, util);
                // 課金は受付に対して（`served` ではない）——Lambda は失敗した実行にも課金される（docs/19 §10）
                acc.req_cost += cost::charge(
                    c,
                    UsageBasis::Served,
                    admitted * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                acc.req_cost +=
                    cost::charge_axes(c, admitted * 60.0, &mut acc.meters, &mut acc.node_costs);
                acc.edge_flows.push((plan.queue, c.id, admitted));
                // 非同期ワーカーの DB 書き込みも全ターゲットへ。描画用の流量なので、
                // DB が実際に受けた量（＝通ったぶん）を出す
                for db_id in self
                    .graph
                    .targets_of(c.id)
                    .filter(|t| inp.info_of(*t).is_some_and(|i| i.role == Role::Database))
                    .collect::<Vec<_>>()
                {
                    let calls = self.graph.edge_spec(c.id, db_id).calls_per_request;
                    acc.edge_flows.push((c.id, db_id, admitted * pass * calls));
                }
                if c.elastic.is_some() {
                    nodes::set_state_add(&mut acc.elastic_demand, c.id, admitted);
                }
            }
        }
    }
}
