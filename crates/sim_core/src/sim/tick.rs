//! 1 tick の段の順（docs/71 R5-9）——`tick()` は段を順に呼ぶだけ。7) 集計もここに置く
//! （`report.rs` は値の器で、`Simulation` を読まない）。
//!
//! 段の順と浮動小数の加算順は結果のビット列を決める（S5 の分割でも変えていない）。
//! 動かすと安全網の `tests/tick_fingerprint.rs` が変わる。

use super::nodes::injected_traffic;
use super::report::{EntryFlow, NodeStat, TickReport};
use super::{
    ArrivalStage, CacheStage, JobStage, Simulation, TickAcc, TickInputs, admission, nodes,
};
use crate::catalog::Role;
use crate::graph::NodeId;
use rand::RngExt;

impl Simulation {
    pub fn tick(&mut self) -> TickReport {
        let t = self.t_min;
        let jitter = self.rng.random_range(0.95..1.05);
        // 倍率は盤面へ入ってくる量の全体——需要カーブと入口の両方——に掛ける（docs/66 の決めること9）。
        // ×1.0 のときは乗算しない（ビット単位で維持）
        let scale = &self.inputs.scale;
        let demand = scale.apply(t, self.mission.demand_at(t) * jitter);
        // 走行中に届いた出来事は、この tick で使い切る（docs/68 段4a）——
        // 次の tick へ残すと、渡していないのに届くことになる
        let delivered = std::mem::take(&mut self.delivered);
        // 入口（docs/25 §4・§5）。作り手は `injected_traffic` の1本で、各段はここを読むだけ
        // ——段ごとに「何が入口か」を判定し直すと、二重計上の温床になる。
        //
        // ジッタは掛けない（§4）——入れた 50rps がそのまま観測できることが教材価値。
        // 倍率は合計ではなくノード別の値へ、各段へ伝播する前に掛ける（2026-09-04 利用者指摘）
        // ——合計だけ変えると、画面の数字は増えるのに実際の負荷が増えない
        let injected: Vec<(NodeId, f64)> = injected_traffic(&self.graph, &self.catalog)
            .into_iter()
            .map(|(id, rps)| (id, scale.apply(t, rps)))
            .collect();
        // 掛けた後のノード別から数え直す（合計に別に掛けない）
        let injected_total: f64 = injected.iter().map(|(_, rps)| *rps).sum();
        // 要求量はここで決まる（§5）。以降これを動かさない——
        // 盤面の遍歴（`edge_flows` / `node_stats`）を足して作り直さない
        let requested = demand + injected_total;

        let infos = self.resolve_nodes();
        // この tick 中の容量は tick 開始時点のユニット数で決まる（スケールは次 tick から効く）
        let unit_state = self.elastic_units.clone();
        // 時刻駆動ジョブの負荷（docs/07 §11.2-2）。ユーザー需要より先に載せ、残った容量を
        // ユーザーが分け合う（「重いバッチのせいでユーザーが詰まる」）。DB 段では軸別に、
        // それ以外では `eff_cap` で引く。ジョブが無ければ引き算をしないので値は変わらない
        let job_cons = self.job_consumption(t, &infos);
        let inp = TickInputs {
            t,
            demand,
            injected,
            injected_total,
            requested,
            infos,
            unit_state,
            job_cons,
        };
        let mut acc = TickAcc::default();

        // --- 0) ジョブのコスト ---
        let jobs = self.charge_jobs(&inp, &mut acc);

        // --- 1) Cache層・1b) 残る段への注入 ---
        let CacheStage {
            lb_inflow,
            lat_cache,
            region_hop_paid,
            storage_loads,
            fired_edges,
        } = self.serve_caches(&inp, &mut acc);
        // Storage が発火させた Serverless への到着（docs/41 §5-1）。Storage 段は ① 収集より前に
        // 走るので、ここへ置いて後段で合流させる——その場で受け付けると、未予約プールの
        // 取り合いに参加しない（docs/19 §10）
        let mut event_arrivals: Vec<((NodeId, NodeId), f64)> = Vec::new();
        // 走行中に外から届いた出来事（docs/68 段4a）。`event_arrivals` と混ぜない——あちらは
        // 辺を持つので線が出るが、こちらは発火元を持たない（線を描くのは呼び側・契約6）。
        // 始点に宛先自身を置くのは、受付が辺で引くための鍵にすぎない
        let mut delivered_arrivals: Vec<((NodeId, NodeId), f64)> = Vec::new();

        // --- 2) Storage直配信・2c) 配る・2d) 配り先へ渡す ---
        self.serve_storage_and_fan_out(
            &inp,
            &mut acc,
            storage_loads,
            region_hop_paid,
            fired_edges,
            &mut event_arrivals,
        );

        // --- ① 収集 ---
        let arrivals = self.collect_arrivals(
            &inp,
            lb_inflow,
            &event_arrivals,
            &delivered,
            &mut delivered_arrivals,
        );

        // --- ②合算・③受付・④配り戻し ---
        let admitted =
            admission::admit_serverless(&self.mission, &inp.infos, &arrivals.arrival_edges);

        // --- 3) LB層 → ワーカー（Compute/Serverless）→ DB/Queue ---
        self.route_through_workers(
            &inp,
            &mut acc,
            &arrivals,
            &admitted,
            region_hop_paid,
            lat_cache,
        );
        let ArrivalStage { drain_plans, .. } = arrivals;

        // --- 4) Elastic更新 ---
        self.update_elastic(&inp, &acc);

        // --- 5) Queueドレイン ---
        self.drain_queues(&inp, &mut acc, &admitted, drain_plans);

        // --- 5b) 発火した Serverless ---
        self.run_fired(
            &inp,
            &mut acc,
            &admitted,
            event_arrivals,
            delivered_arrivals,
        );

        // --- 6) コスト ---
        let node_costs = self.settle_costs(&inp, &mut acc);

        // --- 7) 集計 ---
        self.report(&inp, acc, admitted, node_costs, jobs)
    }

    /// 7) 集計（docs/71 R5-8）——積み上げた値を `TickReport` にし、通算へ足して時刻を進める。
    pub(super) fn report(
        &mut self,
        inp: &TickInputs,
        acc: TickAcc,
        admitted: admission::Admissions,
        node_costs: Vec<(NodeId, f64)>,
        jobs: JobStage,
    ) -> TickReport {
        let t = inp.t;
        let JobStage {
            flows: job_flows,
            overflow: job_overflow,
        } = jobs;
        let backlog_total: f64 = self.backlogs.iter().map(|(_, b)| *b).sum();
        // 直近の投入はこの合計の一部なので、引いて負にはならない。`max(0.0)` で丸めると、
        // ドレインの位置が動いて不変条件が壊れたとき黙って 0 に見える——クランプではなく検査にする
        debug_assert!(
            backlog_total >= self.fresh_enqueued - 1e-9,
            "直近の投入({})が滞留合計({})を超えている",
            self.fresh_enqueued,
            backlog_total
        );
        let backlog_settled = backlog_total - self.fresh_enqueued;
        let node_stats: Vec<NodeStat> = self
            .graph
            .nodes()
            .iter()
            .map(|n| {
                let u = acc
                    .utils
                    .iter()
                    .filter(|(id, _)| *id == n.id)
                    .map(|(_, u)| *u)
                    .fold(0.0, f64::max);
                let info = inp.info_of(n.id);
                // 受付段の観測をそのまま載せる（docs/19 §11-B）。Serverless 以外は 0——
                // `dropped` の残差から逆算しない（原因が混ざる）
                let admission = admitted.per_node.get(&n.id);
                NodeStat {
                    id: n.id,
                    utilization: u,
                    overloaded: u > 1.0,
                    gate_open: n.gate_open,
                    throttled_rps: admission.map(|a| a.throttled_rps).unwrap_or(0.0),
                    in_flight: admission.map(|a| a.in_flight).unwrap_or(0.0),
                    warm: admission.map(|a| a.warm).unwrap_or(0.0),
                    on_demand_spillover_rps: admission
                        .map(|a| a.on_demand_spillover_rps)
                        .unwrap_or(0.0),
                    timed_out_rps: nodes::state_of(&acc.timed_out, n.id).unwrap_or(0.0),
                    queue_len: if info.is_some_and(|i| i.role == Role::Queue) {
                        nodes::state_of(&self.backlogs, n.id).unwrap_or(0.0)
                    } else {
                        0.0
                    },
                    bottleneck: info.and_then(|i| nodes::unit_capacity(i).1),
                    units: info
                        .filter(|i| i.elastic.is_some())
                        .map(|i| nodes::units_for(&self.elastic_units, i) as u32),
                }
            })
            .collect();

        let served_total: f64 = acc
            .samples
            .iter()
            .map(|(_, w)| w)
            .sum::<f64>()
            .max(acc.served);
        let latency_ms = if served_total > 0.0 {
            acc.samples.iter().map(|(l, w)| l * w).sum::<f64>() / served_total
        } else {
            0.0
        };

        // 枠で弾いた量は独立に積む（docs/19 §11-B）——`dropped` から引き算しない。
        // 畳む順は `NodeId` 昇順（`BTreeMap`）なので、盤面の並びで値が動かない
        let throttled: f64 = admitted.per_node.values().map(|a| a.throttled_rps).sum();
        // 溢れも独立に積む（docs/21 §2.2）。`throttled` とも `dropped` とも別の話
        let spillover: f64 = admitted
            .per_node
            .values()
            .map(|a| a.on_demand_spillover_rps)
            .sum();

        // 入口も可用性に数える（docs/25 §4）——`Job`（内部負荷）との違いがここ。
        // 入口が無ければ `requested` は `demand` と厳密に同じ値
        self.total_requests += inp.requested * 60.0;
        self.served_requests += acc.served * 60.0;
        // `served` の一部を別の軸で数え直したもの（docs/49 §4）——
        // 引き算では作れない（DB 経路を通って成功した量と混ざる）
        self.served_without_db_requests += acc.served_without_db * 60.0;
        self.blocked_requests += acc.blocked * 60.0;
        self.throttled_requests += throttled * 60.0;
        for (l, w) in &acc.samples {
            if *w > 0.0 {
                self.latency_samples.push((*l, w * 60.0));
            }
        }
        self.t_min += 1;

        let entry_flows = inp
            .injected
            .iter()
            .filter_map(|&(node, rps)| {
                let limit_rps = inp.eff_cap(inp.info_of(node)?);
                Some(EntryFlow {
                    node,
                    rps,
                    limit_rps,
                })
            })
            .collect();

        TickReport {
            t_min: t,
            demand_rps: inp.demand,
            requested_rps: inp.requested,
            injected_rps: inp.injected_total,
            served_rps: acc.served,
            // 門で止まった量も含む「画面向けの残差」。`throttled` を引くと、どこで失われたのかが
            // 読めなくなる（docs/19 §11-B）。基準が `requested` なのは docs/25 §5——入口で入れた
            // 量が落ちても残差に出ないと、「設定できたのに何も変わらない」に戻る
            dropped_rps: (inp.requested - acc.served).max(0.0),
            blocked_rps: acc.blocked,
            throttled_rps: throttled,
            on_demand_spillover_rps: spillover,
            timed_out_rps: acc.timed_out.iter().map(|(_, v)| *v).sum(),
            regions: admitted.regions,
            latency_ms,
            backlog_total,
            backlog_settled,
            cost_usd_total: self.cost_usd,
            cost_breakdown: acc.meters.lines(),
            node_stats,
            edge_flows: acc.edge_flows,
            blocked_flows: acc.blocked_flows,
            node_costs,
            job_flows,
            job_overflow,
            load_factor: self.inputs.scale.at(t),
            entry_flows,
        }
    }
}
