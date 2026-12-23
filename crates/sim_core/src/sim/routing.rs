//! ① 収集（docs/71 R5-9）——LB とワーカー、Queue ドレインの候補、Serverless への到着を決める。

use super::nodes::NodeInfo;
use super::{ArrivalStage, DrainPlan, Simulation, TickInputs, nodes};
use crate::catalog::Role;
use crate::graph::NodeId;

impl Simulation {
    /// ① 収集: Serverless への到着を、副作用なしで集める（docs/19 §10・docs/71 R5-5）。
    ///
    /// `admit` は未予約プールを需要比で配るので、その tick の全到着が揃ってからでないと
    /// 呼べない。到着は LB 段（同期）と Queue ドレイン段（非同期）の2か所なので、両方の配分を
    /// ここだけで決め、段の本体は結果を読むだけにする。`tick` 全体は並べ替えない——
    /// Serverless だけを二相にする。
    pub(super) fn collect_arrivals<'a>(
        &self,
        inp: &'a TickInputs,
        lb_inflow: f64,
        event_arrivals: &[((NodeId, NodeId), f64)],
        delivered: &[(NodeId, f64)],
        delivered_arrivals: &mut Vec<((NodeId, NodeId), f64)>,
    ) -> ArrivalStage<'a> {
        let lbs: Vec<&NodeInfo> = inp
            .infos
            .iter()
            .filter(|i| i.role == Role::LoadBalancer)
            .collect();
        let open_lbs: Vec<&NodeInfo> = lbs.iter().filter(|l| l.gate_open).copied().collect();
        let lb_active = !lbs.is_empty() && lb_inflow > 0.0;
        let per_lb = if lb_active {
            lb_inflow / lbs.len() as f64
        } else {
            0.0
        };
        // LB 配下のワーカー（挿入順・重複なし）と、そのワーカーへの到着（rps）。
        // 容量加重で分配（実 ALB のターゲット重み付けの近似）。
        // 閉じた門のワーカーにも容量ぶんの重みで送られ、門前で Blocked になる
        let mut workers: Vec<&NodeInfo> = Vec::new();
        let mut worker_arrivals: Vec<f64> = Vec::new();
        // ワーカーごとの実在する流入元（開いている LB のみ・`workers` と同じ並び）
        let mut worker_sources: Vec<Vec<NodeId>> = Vec::new();
        let mut lb_util = 0.0;
        if lb_active && !open_lbs.is_empty() {
            let inflow = per_lb * open_lbs.len() as f64;
            let lb_cap: f64 = open_lbs.iter().map(|i| inp.eff_cap(i)).sum();
            let accepted = inflow.min(lb_cap);
            lb_util = inflow / lb_cap;
            // どの開いた LB から来たかをワーカーごとに記録する。「全ての開いた LB × 全ての
            // ワーカー」で配ると、`LB-A → Lambda-A` / `LB-B → Lambda-B` の分離構成で
            // 盤面に無い `LB-A → Lambda-B` が生まれ、「到着元は実在する辺」が崩れる
            for lb in &open_lbs {
                for tgt in self.graph.targets_of(lb.id) {
                    if let Some(info) = inp.info_of(tgt)
                        && matches!(info.role, Role::Compute | Role::Serverless)
                    {
                        match workers.iter().position(|c| c.id == tgt) {
                            Some(i) => worker_sources[i].push(lb.id),
                            None => {
                                workers.push(info);
                                worker_sources.push(vec![lb.id]);
                            }
                        }
                    }
                }
            }
            if !workers.is_empty() {
                let total_wcap: f64 = workers.iter().map(|c| inp.eff_cap(c)).sum();
                let even = accepted / workers.len() as f64;
                worker_arrivals = workers
                    .iter()
                    .map(|c| {
                        if total_wcap > 0.0 {
                            accepted * inp.eff_cap(c) / total_wcap
                        } else {
                            even
                        }
                    })
                    .collect();
            }
        }

        // Queue ドレインの候補（docs/19 §10「1つ目の循環」）。
        // DB の残容量は見ない——見ると輪になる。DB 側の不足は後段で `dropped` にする。
        //
        // キュー消費経路はアプリ層キャッシュのモデルに参加しない（docs/48 §3）——
        // `Queue → Lambda → Cache → DB` と繋いでも DB に届く量は減らない。LB から来た
        // ワーカー（段3）は `app_caches` を見るが、5) のドレインは見ない。これは v1 の決めで、
        // 実物の性質の主張ではない（辺だけでは関数が読むのか書くのか分からない）。
        // 参加させるなら段の並びごと見直しになる（docs/48 §3 の案B）——5) は DB ごとではなく
        // 「同期処理の残容量まで」の1つの数（`rem_db`）で通す量を決め、段3 より後ろに居る。
        // この非対称は `tests/traffic.rs` の `a_queue_consumer_does_not_get_the_app_layer_cache`
        // が固定している
        let drain_plans: Vec<DrainPlan> = inp
            .infos
            .iter()
            .filter(|i| i.role == Role::Queue)
            .filter_map(|q| {
                let backlog = nodes::state_of(&self.backlogs, q.id).unwrap_or(0.0);
                if backlog <= 0.0 {
                    return None;
                }
                let consumers: Vec<&NodeInfo> = self
                    .graph
                    .targets_of(q.id)
                    .filter_map(|id| inp.info_of(id))
                    .filter(|i| matches!(i.role, Role::Compute | Role::Serverless) && i.gate_open)
                    .collect();
                if consumers.is_empty() {
                    return None;
                }
                let drain_cap: f64 = consumers.iter().map(|c| inp.eff_cap(c)).sum();
                let drained = (backlog / 60.0).min(drain_cap);
                let needs_db = consumers.iter().any(|c| {
                    self.graph
                        .targets_of(c.id)
                        .any(|t| inp.info_of(t).is_some_and(|i| i.role == Role::Database))
                });
                Some(DrainPlan {
                    queue: q.id,
                    backlog,
                    per_consumer: drained / consumers.len() as f64,
                    consumers,
                    needs_db,
                })
            })
            .collect();

        // 集めた到着は辺 `(from, to)` で持つ。段ではなく辺なので、
        // 戻した量をそのまま下流（`edge_flows`・キューの残り）へ渡せる
        let mut arrival_edges: Vec<((NodeId, NodeId), f64)> = Vec::new();
        for ((c, share), sources) in workers.iter().zip(&worker_arrivals).zip(&worker_sources) {
            // 門が閉じたワーカーへは届かない（門前で Blocked）ので受付にも出さない
            if c.role != Role::Serverless || !c.gate_open {
                continue;
            }
            // 実在する辺にだけ配る（`worker_sources`）
            for lb in sources {
                arrival_edges.push(((*lb, c.id), share / sources.len() as f64));
            }
        }
        for plan in &drain_plans {
            for c in plan.consumers.iter().filter(|c| c.role == Role::Serverless) {
                arrival_edges.push(((plan.queue, c.id), plan.per_consumer));
            }
        }
        // 3つ目の到着元（docs/41 §5-1）——Storage の発火
        arrival_edges.extend(event_arrivals.iter().copied());
        // 4つ目の到着元（docs/68 段4a）——走行中に外から届いた出来事。
        // 発火元を持たないので、辺の始点に宛先自身を置く。これは受付（`admit_serverless`）が
        // 辺で引くための鍵で、盤面の線ではない（`edge_flows` には出ない）。
        for (to, rps) in delivered {
            // 知らない宛先と Serverless 以外の宛先は、別のノードへ回さず黙って落とす（docs/68 段4a の
            // 契約4）。受付まで持って行くと `admit_serverless` が「受付を通っていないノードへ
            // 到着を集めた」で panic する。人へ伝えるのは呼び側（診断）の仕事
            if *rps > 0.0 && inp.info_of(*to).is_some_and(|i| i.role == Role::Serverless) {
                arrival_edges.push(((*to, *to), *rps));
                delivered_arrivals.push(((*to, *to), *rps));
            }
        }
        ArrivalStage {
            lbs,
            open_lbs,
            lb_active,
            per_lb,
            workers,
            worker_arrivals,
            worker_sources,
            lb_util,
            drain_plans,
            arrival_edges,
        }
    }
}
