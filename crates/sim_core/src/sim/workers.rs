//! 3) LB 層 → ワーカー（docs/71 R5-9）——アプリ層キャッシュとモデルの合算もここ。DB 段は `database.rs`。
//!
//! アプリ層キャッシュとモデルは、容量が盤面で共有される（1台の持ち物で、繋いだワーカーの数では
//! 増えない）。ワーカーごとに `min(cap)` を掛けると台数がそのまま容量の倍率になるので、
//! Serverless の受付（docs/19 §10）と同じ形に割る——①収集（`CachedWorker`）→ ②合算
//! （`merge_app_calls`）→ ③配り戻し（docs/46 §12.11・docs/60 §3.1）。

use super::nodes::NodeInfo;
use super::{
    ArrivalStage, DbStageInput, DbTarget, Simulation, TickAcc, TickInputs, add_flow, admission,
    cost, inference_of, nodes,
};
use crate::catalog::{AxisValues, Role, UsageBasis};
use crate::graph::NodeId;

/// アプリ層キャッシュ・モデルを通す前のワーカー1台ぶんの記録（docs/46 §12.11 ①収集）。
///
/// `out` をここで持つのは、本体で組み直さないため——判断を2か所に置くと、片方だけ直して食い違う。
struct CachedWorker {
    id: NodeId,
    /// このワーカーが呼ぶ Database（キャッシュの向こう側も含む）
    db_targets: Vec<DbTarget>,
    /// この tick にこのワーカーが処理した量（rps）
    out: f64,
    /// このワーカーが出すデータ呼び出しの総数（rps）＝ `out × 呼び出し倍率`
    calls: f64,
    /// 通す先のキャッシュと、そこへ流した呼び出し量（rps）。空 = キャッシュ無し（値を動かさない経路）
    cache_calls: Vec<(NodeId, f64)>,
    /// 呼ぶモデルと、そこへ流した呼び出し量（rps・docs/60 §3.1）。空 = モデルを呼ばない
    inference_calls: Vec<(NodeId, f64)>,
    /// 門が閉じたモデルを呼んでいる——このワーカーの要求は通らない。
    /// `inference_calls` に入れずに旗で持つ——門の先へは流量が無いので、合算に混ぜると
    /// 「呼び出しはあるのに 0」という別の意味になる。
    inference_gate_closed: bool,
    /// DB へ繋がっているか（成功の勘定をどちらの段でするか）
    goes_to_db: bool,
    /// このワーカーの時点でのレイテンシ（`lat_cache + lat_lb + lat_worker`）。
    /// ワーカーの段で取っておく——③ で `lat_worker` を読むと「全ワーカーの最大」に変わって値が動く
    /// （docs/49 §3 受入1 の但し書き）。
    sample_lat: f64,
}

/// 段 3) のアプリ層キャッシュとモデルの合算（docs/46 §12.11・docs/60 §3.1・docs/71 R5-6）——
/// ワーカーの呼び出しを宛先ごとに足し、1回だけ飽和させる。盤面の状態（`self`）は読まない。
///
/// 利用率は `add_util` で書く（生 `push` にしない）——表示側の畳み込みは `max` なので、書き手が
/// 増えた日に「一番多く投げたワーカーの取り分」しか見えなくなり、合算の過負荷が消える
/// （docs/41 §5-5 で Compute が踏んだ穴）。
fn merge_app_calls(
    inp: &TickInputs,
    acc: &mut TickAcc,
    cached_workers: &[CachedWorker],
) -> MergedCalls {
    // --- ②合算: キャッシュごとに呼び出しを足し、1回だけ飽和させる ---
    // `capacity_rps` がここで初めて効く（docs/46 §12.11）。
    //
    // (キャッシュ, 合計呼び出し, ヒット総量)
    let mut cache_totals: Vec<(NodeId, f64, f64)> = Vec::new();
    for w in cached_workers {
        for (cache_id, calls) in &w.cache_calls {
            match cache_totals.iter_mut().find(|(id, _, _)| id == cache_id) {
                Some((_, total, _)) => *total += calls,
                None => cache_totals.push((*cache_id, *calls, 0.0)),
            }
        }
    }
    for (cache_id, total, hit) in cache_totals.iter_mut() {
        let Some(cache) = inp.info_of(*cache_id) else {
            continue; // 収集で解決済みなので到達しない
        };
        let cap = inp.eff_cap(cache);
        nodes::add_util(
            &mut acc.utils,
            *cache_id,
            if cap > 0.0 { *total / cap } else { 0.0 },
        );
        // 捌けたぶんだけがヒットしうる（容量超過はミス）
        *hit = total.min(cap) * cache.hit_ratio;
        // 受け取った量で課金（ヒット/ミスを問わない）
        acc.req_cost += cost::charge(
            cache,
            UsageBasis::Received,
            *total * 60.0,
            &mut acc.meters,
            &mut acc.node_costs,
        );
    }

    // --- ②' モデルの合算（docs/60 §3.1。キャッシュの ② と同じ形）---
    //
    // (モデル, 合計呼び出し, 通る割合, 遅延)
    let mut model_totals: Vec<(NodeId, f64, f64, f64)> = Vec::new();
    for w in cached_workers {
        for (model_id, calls) in &w.inference_calls {
            match model_totals.iter_mut().find(|(id, _, _, _)| id == model_id) {
                Some((_, total, _, _)) => *total += calls,
                None => model_totals.push((*model_id, *calls, 1.0, 0.0)),
            }
        }
    }
    for (model_id, total, ratio, lat) in model_totals.iter_mut() {
        let Some(m) = inp.info_of(*model_id) else {
            // 収集で解決済みなので到達しない。それでも成功扱いにしない
            *ratio = 0.0;
            continue;
        };
        let cap = inp.eff_cap(m);
        let util = if cap > 0.0 { *total / cap } else { 0.0 };
        nodes::add_util(&mut acc.utils, *model_id, util);
        *lat = m.base_latency * nodes::congestion_factor(util);
        // 容量を超えたぶんは通らない（同期なので要求も失敗する）——DB の段と同じ規則
        *ratio = if *total > 0.0 && cap > 0.0 {
            (cap / *total).min(1.0)
        } else if cap > 0.0 {
            1.0
        } else {
            0.0
        };
        // 課金は通ったぶんだけ（docs/60 §3.1.1。通らなかった呼び出しは AWS へ届いていない）。
        // 1分ぶんの呼び出し数 × 1呼び出しあたりのトークン数
        let per_min = *total * *ratio * 60.0;
        acc.req_cost += cost::charge(
            m,
            UsageBasis::InputTokens,
            per_min * m.tokens.input_per_request,
            &mut acc.meters,
            &mut acc.node_costs,
        );
        acc.req_cost += cost::charge(
            m,
            UsageBasis::OutputTokens,
            per_min * m.tokens.output_per_request,
            &mut acc.meters,
            &mut acc.node_costs,
        );
        // 通った量を辺に載せる——絵と課金が同じ数から出る
        for w in cached_workers {
            for (id, calls) in &w.inference_calls {
                if id == model_id {
                    add_flow(&mut acc.edge_flows, w.id, *model_id, calls * *ratio);
                }
            }
        }
    }

    // ワーカーごとの「モデルを通れた割合」と「待った時間」。門が閉じた先を1つでも
    // 呼んでいたら 0（同期なので要求は通らない）。一度だけ作り、ワーカー ID で引く
    // （DB 段は `CachedWorker` を持たず `db_flows` を回すので、同じ表を両方から引く）
    let inference_result: Vec<(NodeId, f64, f64)> = cached_workers
        .iter()
        .map(|w| {
            if w.inference_gate_closed {
                return (w.id, 0.0, 0.0);
            }
            let mut ratio = 1.0_f64;
            let mut lat = 0.0_f64;
            for (model_id, _) in &w.inference_calls {
                if let Some((_, _, r, l)) = model_totals.iter().find(|(id, _, _, _)| id == model_id)
                {
                    ratio = ratio.min(*r);
                    lat = lat.max(*l);
                }
            }
            (w.id, ratio, lat)
        })
        .collect();
    MergedCalls {
        cache_totals,
        inference_result,
    }
}

/// 3) のアプリ層キャッシュとモデルの合算が渡すもの
struct MergedCalls {
    /// (キャッシュ, 呼び出しの合計, ヒット)
    cache_totals: Vec<(NodeId, f64, f64)>,
    /// (ワーカー, 通す割合, 足すレイテンシ)
    inference_result: Vec<(NodeId, f64, f64)>,
}

/// 3) のワーカー段が渡すもの
struct WorkerStage {
    /// ワーカー段で一番遅かったレイテンシ（推論・DB 段が後から足すことがある）
    lat_worker: f64,
    /// ①収集の置き場（docs/46 §12.11）——LB 配下で門の開いたワーカー全部
    cached_workers: Vec<CachedWorker>,
}

impl Simulation {
    /// 3) LB 層 → ワーカー（Compute/Serverless）→ DB/Queue（docs/71 R5-6）。
    pub(super) fn route_through_workers(
        &self,
        inp: &TickInputs,
        acc: &mut TickAcc,
        arrivals: &ArrivalStage<'_>,
        admitted: &admission::Admissions,
        region_hop_paid: bool,
        lat_cache: f64,
    ) {
        let ArrivalStage {
            lbs,
            open_lbs,
            workers,
            ..
        } = arrivals;
        let (lb_active, per_lb, lb_util) = (arrivals.lb_active, arrivals.per_lb, arrivals.lb_util);
        if lb_active {
            acc.blocked += per_lb * (lbs.len() - open_lbs.len()) as f64;

            if !open_lbs.is_empty() {
                for lb in open_lbs {
                    acc.utils.push((lb.id, lb_util));
                    // 処理量に応じた課金（実 ALB の LCU=接続数/ルール評価等）の計測点。
                    // 数えるのはその LB に到達した量——実物の ALB は接続が届いた時点で課金対象に
                    // なり、ターゲットが捌けたかは関係ない。門が閉じた LB には届かない
                    acc.req_cost += cost::charge(
                        lb,
                        UsageBasis::Received,
                        per_lb * 60.0,
                        &mut acc.meters,
                        &mut acc.node_costs,
                    );
                    acc.req_cost +=
                        cost::charge_axes(lb, per_lb * 60.0, &mut acc.meters, &mut acc.node_costs);
                }
                // キャッシュが無ければ LB が入口。Global キャッシュ経由の場合も、
                // ミスはここでオリジンの大陸まで渡る（Regional キャッシュ経由なら既払い）
                let lb_hop = if region_hop_paid {
                    0.0
                } else {
                    open_lbs
                        .iter()
                        .map(|i| i.region_distance)
                        .fold(0.0, f64::max)
                };
                let lat_lb = lb_hop
                    + open_lbs.iter().map(|i| i.base_latency).fold(0.0, f64::max)
                        * nodes::congestion_factor(lb_util);

                if !workers.is_empty() {
                    // (ワーカー, DB ターゲット全部, そのワーカーの処理量, キャッシュを抜けて DB に
                    // 届く割合)。DB 未接続のワーカーは積まない。4つ目は消費と詰まり方の両方で
                    // 同じ値を使う（docs/46 段4）
                    let mut db_flows: Vec<(NodeId, Vec<DbTarget>, f64, f64)> = Vec::new();
                    // DB ごとの軸別消費（docs/07 §11.2-1b）。流入辺ごとに重さが違いうるので軸別に持つ
                    let mut db_consumption: Vec<(NodeId, AxisValues)> = Vec::new();
                    let WorkerStage {
                        lat_worker,
                        cached_workers,
                    } = self.run_workers(inp, acc, arrivals, admitted, lat_cache, lat_lb);

                    let MergedCalls {
                        cache_totals,
                        inference_result,
                    } = merge_app_calls(inp, acc, &cached_workers);

                    let inference_of = |id: NodeId| inference_of(&inference_result, id);

                    // --- DB へ繋がっていないワーカーの勘定（docs/49 §3 受入1）---
                    //
                    // モデルの通る割合は全ワーカーを合算するまで決まらないので、ここで勘定する
                    // （`sample_lat` はワーカーの段で取ってあるので、値は動かない）
                    for w in &cached_workers {
                        if w.goes_to_db {
                            continue;
                        }
                        let (ratio, lat) = inference_of(w.id);
                        let ok = w.out * ratio;
                        acc.served += ok;
                        // 達成条件（`clear.require_db_path`）のために、DB を経由しなかった量を
                        // 別に積む（docs/49 §4）。物理には効かない
                        acc.served_without_db += ok;
                        // モデルで落ちたぶんは失敗（同期なので要求が返らない）
                        acc.blocked += w.out - ok;
                        acc.samples.push((w.sample_lat + lat, ok));
                    }

                    // --- ③配り戻し: 合算したヒットを呼び出し量の比で各ワーカーへ返す ---
                    // 並び順が公平性を決めてはいけない（docs/19 §10 ④ と同じ理屈）——先に回った
                    // ワーカーがヒットを総取りすると、並べ替えただけで DB 負荷が変わる
                    for w in &cached_workers {
                        // キャッシュ無しは 1.0 を直に置く——式を通すと丸めで動きうる
                        let db_pass = if w.cache_calls.is_empty() || w.calls <= 0.0 {
                            1.0
                        } else {
                            let mut hit_total = 0.0;
                            for (cache_id, calls) in &w.cache_calls {
                                if let Some((_, total, hit)) =
                                    cache_totals.iter().find(|(id, _, _)| id == cache_id)
                                {
                                    hit_total += hit * (calls / total);
                                }
                            }
                            (1.0 - hit_total / w.calls).clamp(0.0, 1.0)
                        };

                        // キャッシュへ投げた呼び出しを、その辺の流量として出す（docs/48 §9）——
                        // ②が利用率と課金に使った量（`cache_calls`）そのもの。同じ量を2つの数え方で
                        // 作らない（絵と負荷が食い違う）。ミッションの宣言では絞らない
                        for (cache_id, calls) in &w.cache_calls {
                            add_flow(&mut acc.edge_flows, w.id, *cache_id, *calls);
                        }

                        // DB ターゲットが在るワーカーだけが DB 経路へ入る（docs/49 §3 受入1）。
                        // 空の `db_flows` を積まない——積むと DB 段の `sync_served += out * ratio_all` が
                        // `ratio_all = 1.0` のまま通り、上で `served` に足したぶんを二重に数える
                        if !w.db_targets.is_empty() {
                            for t in &w.db_targets {
                                let db_id = &t.id;
                                let flow = w.out * t.spec.calls_per_request * db_pass;
                                // 辺に指定が無ければ呼び出し先ノードの workload が既定（docs/07 §11.2-1b）
                                let w_axes = t
                                    .spec
                                    .workload
                                    .map(|w| w.per_request())
                                    .or_else(|| inp.info_of(*db_id).map(|i| i.workload))
                                    .unwrap_or_else(|| AxisValues::uniform(1.0));
                                match db_consumption.iter_mut().find(|(id, _)| id == db_id) {
                                    Some((_, cons)) => cons.add_scaled(&w_axes, flow),
                                    None => {
                                        let mut cons = AxisValues::uniform(0.0);
                                        cons.add_scaled(&w_axes, flow);
                                        db_consumption.push((*db_id, cons));
                                    }
                                }
                            }
                            db_flows.push((w.id, w.db_targets.clone(), w.out, db_pass));
                        }
                    }

                    // DB へ向かうワーカーが1台でも居れば DB 段を通す（docs/49 §3 受入1・判定は
                    // `settle_databases` の中）。無条件に通すと `samples.push((…, 0.0))` が増え、
                    // DB を1つも繋いでいない盤面の P95 のサンプル列が変わる
                    self.settle_databases(
                        inp,
                        acc,
                        &DbStageInput {
                            db_flows: &db_flows,
                            db_consumption: &db_consumption,
                            inference_result: &inference_result,
                            lat_cache,
                            lat_lb,
                            lat_worker,
                        },
                    );
                }
            }
        }
    }

    /// 段 3) のワーカー段——LB から配られた量をワーカーごとに捌く（docs/71 R5-6）。
    /// キャッシュ・モデル・DB の成否は記録だけして返す（合算は呼び側で1回だけ）。
    fn run_workers(
        &self,
        inp: &TickInputs,
        acc: &mut TickAcc,
        arrivals: &ArrivalStage<'_>,
        admitted: &admission::Admissions,
        lat_cache: f64,
        lat_lb: f64,
    ) -> WorkerStage {
        let ArrivalStage {
            workers,
            worker_arrivals,
            worker_sources,
            ..
        } = arrivals;
        let mut lat_worker: f64 = 0.0;
        // ①収集の置き場（docs/46 §12.11）
        let mut cached_workers: Vec<CachedWorker> = Vec::new();
        for ((c, share), sources) in workers.iter().zip(worker_arrivals).zip(worker_sources) {
            // ①収集が決めた到着をそのまま使う——本体で組み直さない
            let share = *share;
            if c.elastic.is_some() {
                acc.elastic_demand.push((c.id, share));
            }
            // 門が閉じたワーカーへの流入は門前で Blocked
            if !c.gate_open {
                acc.blocked += share;
                for lb in sources {
                    acc.blocked_flows
                        .push((*lb, c.id, share / sources.len() as f64));
                }
                continue;
            }
            // ④配り戻しの結果を読むだけ。Serverless 以外は受付段を通っていないので到着が
            // そのまま進む。`throttled` されたぶんは先へ渡さない——容量判定で二重に落とさない（docs/19 §9）
            let arrived = admission::admitted_on(&admitted.per_edge, sources.iter().copied(), c.id)
                .unwrap_or(share);
            let cap = inp.eff_cap(c);
            let util = arrived / cap;
            nodes::add_util(&mut acc.utils, c.id, util);
            // コールドスタートは溢れたぶんにだけ乗る（docs/21 §2.2）。`duration`（＝`base_latency`）
            // には足さない——足すとスロット需要（`rps × duration`）まで太る
            let cold = admission::cold_start_penalty(c, admitted, arrived);
            lat_worker = lat_worker.max(c.base_latency * nodes::congestion_factor(util) + cold);
            let mut out = arrived.min(cap);
            // 実行はしたので課金は `out` に対して（docs/22 §4.1）——実機もタイムアウトした
            // 呼び出しに `Timeout` まで課金する
            acc.req_cost += cost::charge(
                c,
                UsageBasis::Served,
                out * 60.0,
                &mut acc.meters,
                &mut acc.node_costs,
            );
            acc.req_cost += cost::charge_axes(c, out * 60.0, &mut acc.meters, &mut acc.node_costs);
            acc.req_cost +=
                cost::charge_ephemeral_storage(c, out, &mut acc.meters, &mut acc.node_costs);
            for lb in sources {
                acc.edge_flows.push((*lb, c.id, out / sources.len() as f64));
            }
            // タイムアウトを超えたら失敗（docs/22 §4.1）。短縮して成功にはしない。
            // `throttled`（枠で弾いた）とも `dropped`（後段で落ちた）とも別に積む
            let failed = admission::timed_out_of(c, admitted, out);
            if failed > 0.0 {
                nodes::set_state_add(&mut acc.timed_out, c.id, failed);
                out -= failed;
            }
            // enqueue: Queue ターゲットがあれば処理分を投入（開いた先頭キュー）。
            // 開いているキューが無い（=全部閉）なら同期リクエストごと失敗（Blocked）
            let queue_targets: Vec<NodeId> = self
                .graph
                .targets_of(c.id)
                .filter(|tid| inp.info_of(*tid).is_some_and(|i| i.role == Role::Queue))
                .collect();
            if !queue_targets.is_empty() {
                match queue_targets
                    .iter()
                    .find(|tid| inp.info_of(**tid).is_some_and(|i| i.gate_open))
                {
                    Some(qid) => {
                        nodes::set_state_add(&mut acc.enqueued, *qid, out);
                        acc.edge_flows.push((c.id, *qid, out));
                        if let Some(q) = inp.info_of(*qid) {
                            // キューは投入量で課金（SQS のリクエスト課金）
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
                        acc.blocked += out;
                        acc.blocked_flows.push((c.id, queue_targets[0], out));
                        out = 0.0;
                    }
                }
            }
            // 全 Database ターゲットへ配る（docs/07 §11.2-3）。
            // 1リクエストが辺を通る回数は辺の定義に従う（既定1回）
            let db_targets: Vec<DbTarget> = self
                .graph
                .targets_of(c.id)
                .filter(|tgt| inp.info_of(*tgt).is_some_and(|i| i.role == Role::Database))
                .map(|tgt| DbTarget {
                    id: tgt,
                    spec: self.graph.edge_spec(c.id, tgt),
                    via_cache: None,
                })
                .collect();

            // --- アプリ層のキャッシュ（docs/46 段4）---
            //
            // 間に在れば先に通す——ヒットはキャッシュが返し、ミスだけが DB へ行く
            // （「DB が詰まる → 手前にキャッシュ」）。容量を超えたぶんはミス扱い——詰まった
            // キャッシュはエラーを返すのではなく、単に助けなくなる。
            // - エッジのキャッシュ（CDN）はここに来ない（向きが違う。あちらは `Cache → LB` で需要の入口）。
            // - Compute か Serverless かで絞らない（docs/48）——実物でも VPC 内の Lambda が SDK で
            //   ElastiCache を叩ける。参加するのは LB 配下のワーカーだけで、キュー消費側（5) の
            //   ドレイン）は参加しない（docs/48 §3）。
            // - 効くのは `worker → cache → db` が繋がっているときだけ（docs/49 §3 受入2）。キャッシュは
            //   経路の中継で、向こう側が無いキャッシュは呼ばれる理由が無い。
            // - 門は見ない——閉じているのは「繋がっているが今は通れない」で、`blocked` として数える話。
            //   ここで落とすと、門を閉じた瞬間にキャッシュの課金と利用率が消える。
            let app_caches: Vec<&NodeInfo> = self
                .graph
                .targets_of(c.id)
                .filter_map(|id| inp.info_of(id))
                .filter(|i| i.role == Role::Cache && !i.edge_cache)
                .filter(|i| {
                    self.graph
                        .targets_of(i.id)
                        .any(|t| inp.info_of(t).is_some_and(|d| d.role == Role::Database))
                })
                .collect();
            // キャッシュの向こうの DB も呼び先（直結の DB と合わせて配る）。どのキャッシュを
            // 抜けて来たかを覚えておく——描画はこの辺を通った量として出す（`DbTarget::via_cache`）
            let mut db_targets = db_targets;
            for cache in &app_caches {
                for tgt in self.graph.targets_of(cache.id) {
                    if inp.info_of(tgt).is_some_and(|i| i.role == Role::Database)
                        && !db_targets.iter().any(|t| t.id == tgt)
                    {
                        db_targets.push(DbTarget {
                            id: tgt,
                            spec: self.graph.edge_spec(cache.id, tgt),
                            via_cache: Some(cache.id),
                        });
                    }
                }
            }
            // ここでは通り抜ける割合を出さない——キャッシュの飽和は全ワーカーの呼び出しが
            // 揃うまで決められない（docs/46 §12.11 ①収集）
            let calls: f64 = out
                * db_targets
                    .iter()
                    .map(|t| t.spec.calls_per_request)
                    .fold(0.0, f64::max)
                    .max(1.0);
            // 複数台のキャッシュには均等に割る
            let per_cache = calls / app_caches.len() as f64;
            // --- モデルの呼び出し（docs/60 §3.1・段3）---
            //
            // DB とは別の段にする（`db_targets` へ混ぜない）——DB は接続プール・`require_db_path`・
            // 手前のキャッシュという固有の意味を持ち、混ぜると Bedrock にそれが全部かかる（docs/60 §3.4）。
            // 同期の呼び出しなので、通らなければ要求も通らない:
            //
            // | 門が閉じている | その要求は失敗する（`blocked`） |
            // |---|---|
            // | 容量を超えた | 超えたぶんは失敗する（DB の段と同じ規則） |
            // | 遅延 | 待つぶんだけ足す |
            //
            // ここでは集めるだけ（①収集）。基準は `out`（`arrived` ではない）——ワーカーが
            // 処理できた呼び出しだけがモデルを叩く。
            let mut inference_calls: Vec<(NodeId, f64)> = Vec::new();
            let mut inference_gate_closed = false;
            for tgt in self.graph.targets_of(c.id) {
                let Some(m) = inp.info_of(tgt) else { continue };
                if m.role != Role::Inference {
                    continue;
                }
                // 1要求が何回モデルを叩くかは辺が持つ（既定1回）
                let calls = out * self.graph.edge_spec(c.id, tgt).calls_per_request;
                if !m.gate_open {
                    // 門が閉じたモデルへの呼び出しは扉前で止まる——止まった量を止まった辺に載せる
                    add_flow(&mut acc.blocked_flows, c.id, tgt, calls);
                    inference_gate_closed = true;
                    continue;
                }
                inference_calls.push((tgt, calls));
            }

            // このワーカーが DB 経路へ入るか（docs/49 §3 受入1）。判定は DB ターゲット
            // （キャッシュの向こう側も含む）が在るかだけで、ミッションの宣言は見ない。
            // DB へ繋がっていないワーカーの成否は呼び側で勘定するが、`sample_lat` はこの時点の
            // 値（自分より後ろのワーカーのレイテンシを含まない）を持っておく——後で `lat_worker` を
            // 読むと全ワーカーの最大に変わって値が動く
            let goes_to_db = !db_targets.is_empty();
            cached_workers.push(CachedWorker {
                id: c.id,
                db_targets,
                out,
                calls,
                cache_calls: app_caches
                    .iter()
                    .map(|cache| (cache.id, per_cache))
                    .collect(),
                inference_calls,
                inference_gate_closed,
                goes_to_db,
                sample_lat: lat_cache + lat_lb + lat_worker,
            });
        }
        WorkerStage {
            lat_worker,
            cached_workers,
        }
    }
}
