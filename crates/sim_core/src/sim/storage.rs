//! 2) Storage 直配信（2b 発火を含む）・2c) 配る・2d) 配り先へ渡す（docs/71 R5-9）。

use super::{Simulation, TickAcc, TickInputs, cost, nodes};
use crate::catalog::{Role, UsageBasis, is_event_edge};
use crate::graph::NodeId;

impl Simulation {
    /// 段 2) Storage 直配信（Cache のオリジン）・2c) 配る・2d) 生まれた負荷を配り先へ渡す
    /// （docs/71 R5-4）。配り先が Serverless なら `event_arrivals` へ積み、① 収集で合流させる。
    pub(super) fn serve_storage_and_fan_out(
        &self,
        inp: &TickInputs,
        acc: &mut TickAcc,
        storage_loads: Vec<(NodeId, f64, f64)>,
        region_hop_paid: bool,
        mut fired_edges: Vec<(NodeId, NodeId, f64)>,
        event_arrivals: &mut Vec<((NodeId, NodeId), f64)>,
    ) {
        {
            // storage ごとに集約
            let mut agg: Vec<(NodeId, f64, f64)> = Vec::new();
            for (sid, load, lat) in storage_loads {
                match agg.iter_mut().find(|(id, _, _)| *id == sid) {
                    Some((_, l, la)) => {
                        *l += load;
                        *la = la.max(lat);
                    }
                    None => agg.push((sid, load, lat)),
                }
            }
            for (sid, load, upstream_lat) in agg {
                let Some(s) = inp.info_of(sid) else { continue };
                if !s.gate_open {
                    acc.blocked += load;
                    continue;
                }
                let cap = inp.eff_cap(s);
                let util = load / cap;
                acc.utils.push((sid, util));
                let out = load.min(cap);
                acc.served += out;
                // ミスがオリジンの大陸まで渡るぶん（Regional キャッシュ経由なら既払い）
                let hop = if region_hop_paid {
                    0.0
                } else {
                    s.region_distance
                };
                let lat = upstream_lat + hop + s.base_latency * nodes::congestion_factor(util);
                acc.samples.push((lat, out));
                acc.req_cost += cost::charge(
                    s,
                    UsageBasis::Served,
                    out * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                // オリジン側のリクエスト課金（S3 の GET 等）。基準はキャッシュミスがオリジンへ
                // 到達した量で、容量オーバーで落ちた分も届いたので含める（`out` ではなく `load`）。
                // v1 では Storage へは Cache のオリジンとしてしか届かないので Received と同量になる。
                // LB→Storage のような経路を足すなら、ここを分けて数える
                acc.req_cost += cost::charge(
                    s,
                    UsageBasis::Received,
                    load * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                acc.req_cost += cost::charge(
                    s,
                    UsageBasis::OriginRequest,
                    load * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                acc.req_cost +=
                    cost::charge_axes(s, out * 60.0, &mut acc.meters, &mut acc.node_costs);

                // --- 2b) 発火（docs/41 §5-1）---
                //
                // S3 は発火源になれる。処理された量（`out`）× 辺の `calls_per_request` が、
                // 下流の負荷として生まれる。
                // - `served` にも `blocked` にも足さない——書いた人は待っていないので、
                //   入口のレイテンシにも可用性にも乗らない（docs/41 §4.3）。
                // - 辺ごとに独立して発火する——分けるのではなく生まれるので、保存則は壊れない。
                // - ここでは誰へいくつ生まれたかを積むだけ（docs/56 段4）。受け側の処理は 2d の
                //   1か所——`EventRouter` が受けてまた配るので、2か所に書くと片方だけ直す事故になる
                for tgt in self.graph.targets_of(sid) {
                    let Some(t) = inp.info_of(tgt) else { continue };
                    if !is_event_edge(s.role, t.role) {
                        continue;
                    }
                    let fired = out * self.graph.edge_spec(sid, tgt).calls_per_request;
                    if fired > 0.0 {
                        fired_edges.push((sid, tgt, fired));
                    }
                }
            }
        }

        // --- 2c) 配る（docs/56 §4）---
        //
        // `EventRouter` は受けてまた配る——2b で積んだ発火のうちここ宛てを合算し、配り先へ
        // もう一度生ませる。
        // - 1段しか回さない。`(EventRouter, EventRouter)` を `is_event_edge` が許していない
        //   （バス間の転送は v1 の対象外）。許すなら、ここを停止条件つきの繰り返しにする。
        // - 容量を超えても捨てない（公式: スロットルされた呼び出しは
        //   "they still happen but they are delayed"）。利用率だけが 1 を超える。遅れは秒の
        //   単位で 1 分の tick では表せないので、詰まりは見えるが遅れは出ない割り切り。
        {
            let mut agg: Vec<(NodeId, f64)> = Vec::new();
            for (_, tgt, fired) in &fired_edges {
                let Some(t) = inp.info_of(*tgt) else { continue };
                if t.role != Role::EventRouter {
                    continue;
                }
                match agg.iter_mut().find(|(id, _)| id == tgt) {
                    Some((_, l)) => *l += fired,
                    None => agg.push((*tgt, *fired)),
                }
            }
            for (rid, load) in agg {
                let Some(r) = inp.info_of(rid) else { continue };
                if !r.gate_open {
                    // 門が閉じていれば配らない。`blocked` に入れないのは 2b と同じ理由
                    // （同期の要求は1つも失敗していない）。入って来た線は 2d が描く
                    continue;
                }
                let cap = inp.eff_cap(r);
                acc.utils
                    .push((rid, if cap > 0.0 { load / cap } else { 0.0 }));
                // 捨てないので `out` は `load` そのまま
                let out = load;
                // 届いた量で課金する（docs/57 §4.5）——SNS の `Publish` API 要求がこれ
                // （配信側は SQS/Lambda 宛なら $0）。`charge_axes` は `AxisConsumption` だけを
                // 見るので別に呼ぶ。配り先の数は掛けない（購読数ぶんの配信料は入っていない・§8）
                acc.req_cost += cost::charge(
                    r,
                    UsageBasis::Received,
                    load * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                acc.req_cost +=
                    cost::charge_axes(r, out * 60.0, &mut acc.meters, &mut acc.node_costs);
                for tgt in self.graph.targets_of(rid) {
                    let Some(t) = inp.info_of(tgt) else { continue };
                    if !is_event_edge(r.role, t.role) {
                        continue;
                    }
                    let fired = out * self.graph.edge_spec(rid, tgt).calls_per_request;
                    if fired > 0.0 {
                        fired_edges.push((rid, tgt, fired));
                    }
                }
            }
        }

        // --- 2d) 生まれた負荷を配り先へ渡す（docs/41 §5-1・docs/56 §4）---
        //
        // 2b と 2c が積んだものを、ここで1度だけ捌く——受け側の処理はこの1か所
        for (sid, tgt, fired) in std::mem::take(&mut fired_edges) {
            let Some(t) = inp.info_of(tgt) else { continue };
            if t.role == Role::EventRouter {
                // 配るものへ届いた量は 2c が処理済みなので、線だけ描く。スケジュールの注入は
                // `(自分, 自分)` で積んであるので、盤面に無い自己ループは描かない
                if sid != tgt {
                    acc.edge_flows.push((sid, tgt, fired));
                }
                continue;
            }
            if !t.gate_open {
                // 門が閉じていれば届かないが、`blocked` には入れない
                // ——同期の要求は1つも失敗していない。線としてだけ見せる
                acc.blocked_flows.push((sid, tgt, fired));
                continue;
            }
            match t.role {
                Role::Queue => {
                    acc.edge_flows.push((sid, tgt, fired));
                    // 投入は既存と同じ棚へ——積まれるのはドレインの後（docs/19 §10）
                    nodes::set_state_add(&mut acc.enqueued, tgt, fired);
                    acc.req_cost += cost::charge(
                        t,
                        UsageBasis::Enqueued,
                        fired * 60.0,
                        &mut acc.meters,
                        &mut acc.node_costs,
                    );
                    acc.req_cost +=
                        cost::charge_axes(t, fired * 60.0, &mut acc.meters, &mut acc.node_costs);
                }
                // 受付は①〜④の1本を通す（docs/19 §10）——ここで直に処理すると、
                // 未予約プールの取り合いに参加しない
                _ => event_arrivals.push(((sid, tgt), fired)),
            }
        }
    }
}
