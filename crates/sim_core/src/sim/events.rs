//! 5b) 発火した Serverless の実行と、今 tick の投入を積むところ（docs/71 R5-9）。

use super::{Simulation, TickAcc, TickInputs, admission, cost, nodes};
use crate::catalog::{Role, UsageBasis};
use crate::graph::NodeId;

impl Simulation {
    /// 5b) 発火した Serverless の実行（docs/41 §5-1・docs/71 R5-7）。
    ///
    /// ドレインと同じ形——④配り戻しの結果を読むだけで、規則は作り替えない。
    /// `served` にも `blocked` にも足さない（書いた人は待っていない）。
    /// キューを挟まないので、DB で落ちたぶんは backlog へ戻らず消える。これは近似で、
    /// 失敗を残したい構成では S3 → SQS → Lambda と挟むのが答えになる。
    pub(super) fn run_fired(
        &mut self,
        inp: &TickInputs,
        acc: &mut TickAcc,
        admitted: &admission::Admissions,
        event_arrivals: Vec<((NodeId, NodeId), f64)>,
        delivered_arrivals: Vec<((NodeId, NodeId), f64)>,
    ) {
        for ((from, to), fired) in event_arrivals.iter().chain(delivered_arrivals.iter()) {
            // 外から届いた出来事（始点が宛先自身）は線を描かない（docs/68 段4a の契約6）
            let draws_edge = from != to;
            let Some(c) = inp.info_of(*to) else { continue };
            // ④の結果が無い＝受付を通っていない（門が閉じている等）
            let admitted_rps =
                admission::admitted_on(&admitted.per_edge, [*from], *to).unwrap_or(*fired);
            if admitted_rps <= 0.0 {
                continue;
            }
            let cap = inp.eff_cap(c);
            // 同期入力と足す——別々に積むと表示が半分になる
            nodes::add_util(&mut acc.utils, *to, admitted_rps / cap);
            let mut out = admitted_rps.min(cap);
            // 課金は実行した量に対して——Lambda はタイムアウトした呼び出しにも課金する
            // （docs/22 §4.1）。だからタイムアウトを引く前の `out` で、通常経路と同じ順序
            acc.req_cost += cost::charge(
                c,
                UsageBasis::Served,
                out * 60.0,
                &mut acc.meters,
                &mut acc.node_costs,
            );
            acc.req_cost += cost::charge_axes(c, out * 60.0, &mut acc.meters, &mut acc.node_costs);
            // 一時ストレージも通常経路と同じく積む
            acc.req_cost +=
                cost::charge_ephemeral_storage(c, out, &mut acc.meters, &mut acc.node_costs);
            if draws_edge {
                acc.edge_flows.push((*from, *to, out));
            }
            // タイムアウトを超えたら失敗（docs/22 §4.1）。入口の可用性には足さないが、
            // 関数の実行結果は通常経路と揃える
            let failed = admission::timed_out_of(c, admitted, out);
            if failed > 0.0 {
                nodes::set_state_add(&mut acc.timed_out, *to, failed);
                out -= failed;
            }
            // 後続のキューへも投入する（`S3 → Lambda → SQS`）。規則は通常経路と同じ
            // （開いた先頭のキュー1つ）だが、閉じていても `blocked` には足さない
            // ——書いた人は待っていないので、可用性を巻き添えにしない
            let queue_targets: Vec<NodeId> = self
                .graph
                .targets_of(*to)
                .filter(|tid| inp.info_of(*tid).is_some_and(|i| i.role == Role::Queue))
                .collect();
            if !queue_targets.is_empty() {
                match queue_targets
                    .iter()
                    .find(|tid| inp.info_of(**tid).is_some_and(|i| i.gate_open))
                {
                    Some(qid) => {
                        nodes::set_state_add(&mut acc.enqueued, *qid, out);
                        acc.edge_flows.push((*to, *qid, out));
                        if let Some(q) = inp.info_of(*qid) {
                            acc.req_cost += cost::charge(
                                q,
                                UsageBasis::Enqueued,
                                out * 60.0,
                                &mut acc.meters,
                                &mut acc.node_costs,
                            );
                            acc.req_cost += cost::charge_axes(
                                q,
                                out * 60.0,
                                &mut acc.meters,
                                &mut acc.node_costs,
                            );
                        }
                    }
                    None => {
                        acc.blocked_flows.push((*to, queue_targets[0], out));
                        out = 0.0;
                    }
                }
            }
            // DB 書き込みは同期処理の残容量まで（ドレインと同じ近似）。ドレインとは残容量を
            // 取り合わない——どちらも `db_sync_load` を見るだけで、互いの消費を引かない（docs/19 §10）
            let db_targets: Vec<NodeId> = self
                .graph
                .targets_of(*to)
                .filter(|t| inp.info_of(*t).is_some_and(|i| i.role == Role::Database))
                .collect();
            let pass = if db_targets.is_empty() || out <= 0.0 {
                1.0
            } else {
                let rem_db: f64 = inp
                    .infos
                    .iter()
                    .filter(|i| i.role == Role::Database && i.gate_open)
                    .map(|i| {
                        let used = nodes::state_of(&acc.db_sync_load, i.id).unwrap_or(0.0);
                        (inp.eff_cap(i) - used).max(0.0)
                    })
                    .sum();
                (rem_db / out).min(1.0)
            };
            for db_id in db_targets {
                let calls = self.graph.edge_spec(*to, db_id).calls_per_request;
                acc.edge_flows.push((*to, db_id, out * pass * calls));
            }
            if c.elastic.is_some() {
                nodes::set_state_add(&mut acc.elastic_demand, *to, admitted_rps);
            }
        }

        // 今 tick の投入を積む。ドレインの後なので、投入ぶんがコンシューマへ流れるのは
        // 早くても次 tick（docs/19 §10）。全 Queue に同じ規則——消費側の種別で分けると、
        // 同じ判断が2か所に分かれて片方が古くなる
        self.fresh_enqueued = 0.0;
        for (qid, add) in &acc.enqueued {
            let current = nodes::state_of(&self.backlogs, *qid).unwrap_or(0.0);
            nodes::set_state(&mut self.backlogs, *qid, current + add * 60.0);
            self.fresh_enqueued += add * 60.0;
        }
    }
}
