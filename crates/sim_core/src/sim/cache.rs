//! 段 1) Cache 層と 1b) 残る段への注入（docs/71 R5-9）。
//! 需要を先に受けると宣言したサービス（`edge_cache`）が入口になる。

use super::nodes::NodeInfo;
use super::{CacheStage, Simulation, TickAcc, TickInputs, cost, nodes};
use crate::catalog::{Role, UsageBasis};
use crate::graph::NodeId;

impl Simulation {
    /// 1) Cache 層（あれば入口になる）と 1b) 残る段への注入（docs/71 R5-3）。
    pub(super) fn serve_caches(&self, inp: &TickInputs, acc: &mut TickAcc) -> CacheStage {
        // `Role::Cache` では絞らない（docs/46 §10）——アプリ層のキャッシュ（ElastiCache）は
        // 需要を横取りしない。「需要を先に受ける」と宣言したサービスだけがこの段に入る
        let caches: Vec<&NodeInfo> = inp.infos.iter().filter(|i| i.edge_cache).collect();
        let mut lb_inflow = inp.demand;
        let mut lat_cache: f64 = 0.0;
        // Regional なキャッシュが入口なら距離は既に払っている（下流は同一リージョン＝docs/07 §10.2-1）。
        // Global なキャッシュ（エッジ）はまだ払っていないので、ミス経路がオリジンの大陸まで
        // 渡るぶんを下流で払う（§10.2-3）
        let mut region_hop_paid = false;
        let mut storage_loads: Vec<(NodeId, f64, f64)> = Vec::new(); // (storage, load, 経由レイテンシ)
        // 発火で生まれた量（発火元, 配り先, 量。docs/56 段4）。
        // 2b（Storage）と 2c（EventRouter）が積み、2d が1度だけ捌く
        let mut fired_edges: Vec<(NodeId, NodeId, f64)> = Vec::new();
        if !caches.is_empty() {
            lb_inflow = 0.0;
            let per_cache = inp.demand / caches.len() as f64;
            for cache in &caches {
                // 入口はカーブに足す（置き換えない・docs/25 §4）。Cache はノード別の到着が
                // 在るので、付けた1台だけが多く受ける。入口が無ければ `+ 0.0` で値は動かない
                let inflow = per_cache + inp.injected_of(cache.id);
                acc.injected_used += inp.injected_of(cache.id);
                if !cache.gate_open {
                    acc.blocked += inflow;
                    continue;
                }
                let cap = inp.eff_cap(cache);
                let util = inflow / cap;
                acc.utils.push((cache.id, util));
                let admitted = inflow.min(cap);
                // 距離は最初の Regional ノードで1回だけ払う（docs/07 §10.2-2）。
                // Global（CloudFront）は region_distance=0 なので、ヒットは距離を受けない（§10.2-3）
                let lat =
                    cache.region_distance + cache.base_latency * nodes::congestion_factor(util);
                lat_cache = lat_cache.max(lat);
                if cache.region.is_some() {
                    region_hop_paid = true;
                }
                let hits = admitted * cache.hit_ratio;
                acc.served += hits;
                acc.samples.push((lat, hits));
                // Cache はヒット/ミスを問わず受け取った量で課金される（CloudFront のリクエスト課金）
                acc.req_cost += cost::charge(
                    cache,
                    UsageBasis::Received,
                    admitted * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                // ヒット分だけを数える単価（エッジで返した分に課金する形）にも対応する
                acc.req_cost += cost::charge(
                    cache,
                    UsageBasis::CacheHit,
                    hits * 60.0,
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
                // 軸消費（CDN の転送量など）の基準は受け入れた量——ヒットもミスも
                // ビューアへ返るので、エッジが扱ったぶん全部が転送になる
                acc.req_cost +=
                    cost::charge_axes(cache, admitted * 60.0, &mut acc.meters, &mut acc.node_costs);
                let miss = admitted - hits;
                // ミスの行き先: LB 優先、なければ Storage
                let lb_targets: Vec<NodeId> = self
                    .graph
                    .targets_of(cache.id)
                    .filter(|tid| {
                        inp.info_of(*tid)
                            .is_some_and(|i| i.role == Role::LoadBalancer)
                    })
                    .collect();
                let s_targets: Vec<NodeId> = self
                    .graph
                    .targets_of(cache.id)
                    .filter(|tid| inp.info_of(*tid).is_some_and(|i| i.role == Role::Storage))
                    .collect();
                if !lb_targets.is_empty() {
                    lb_inflow += miss;
                    for lb in &lb_targets {
                        acc.edge_flows
                            .push((cache.id, *lb, miss / lb_targets.len() as f64));
                    }
                } else if !s_targets.is_empty() {
                    for s in &s_targets {
                        let share = miss / s_targets.len() as f64;
                        storage_loads.push((*s, share, lat));
                        acc.edge_flows.push((cache.id, *s, share));
                    }
                }
                // 行き先なしのミスはdrop（servedに入らないだけ）
            }
        }

        // --- 1b) 残る2つの段への注入（docs/25 §4。Cache は上のループで足した）---
        //
        // | 段 | どう入るか |
        // |---|---|
        // | Storage | 直配信——Cache のミスと同じ棚（`storage_loads`）に載せる。上流が無いので経由レイテンシは 0 |
        // | LB | 段への注入。`lb_inflow` に足す＝プール全体へ入り、付けた1台だけが受ける保証はない（§4・画面の文言も「LBグループへの入力」） |
        //
        // どちらも入口が無ければ値は動かない
        for s in inp.infos.iter().filter(|i| i.role == Role::Storage) {
            let inflow = inp.injected_of(s.id);
            acc.injected_used += inflow;
            // 0 の行を載せない——在りもしない段の通過を作らない（値の据え置きを支えているのは
            // `x + 0.0 == x` のほうで、ここは安全網）
            if inflow > 0.0 {
                storage_loads.push((s.id, inflow, 0.0));
            }
        }
        for lb in inp.infos.iter().filter(|i| i.role == Role::LoadBalancer) {
            let inflow = inp.injected_of(lb.id);
            acc.injected_used += inflow;
            lb_inflow += inflow;
        }
        // 出来事の入口（docs/56 §5.1・段5）——上流が無く、時刻で湧く。
        //
        // - `injected_used` に足さない——`injected_traffic` は要求でないこれを載せていないので、
        //   足すと下の突き合わせが合わなくなる。
        // - `requested` にも載らない——待つ人が居ないので可用性にもレイテンシにも乗せない
        //   （docs/41 §4.3）。載せると「配れているのに落ちた」と出る。
        // - `fired_edges` へ直に積む——2c が合算して配り直すので、S3 から届いた出来事と
        //   スケジュールぶんが加算される（docs/56 §5.1）。発火元が盤面に居ないので
        //   `(自分, 自分)` で積む。2c は宛先だけを見るので合算は正しく、自己ループは
        //   `Graph::connect` が弾くので盤面に線も出ない。
        for (rid, inflow) in nodes::event_inflow(&self.graph, &self.catalog) {
            fired_edges.push((rid, rid, inflow));
        }
        // 定義どおりに配り切ったか（`accepts_traffic` と段の食い違いを止める）。
        // 受けられる Role を増やして段を書き忘れると、`requested` にだけ乗って必ず落ちる
        debug_assert!(
            (acc.injected_used - inp.injected_total).abs() < 1e-9,
            "注入した量({})が入口の定義({})と合わない\
             ——受けられる Role に対応する段が無い",
            acc.injected_used,
            inp.injected_total
        );
        CacheStage {
            lb_inflow,
            lat_cache,
            region_hop_paid,
            storage_loads,
            fired_edges,
        }
    }
}
