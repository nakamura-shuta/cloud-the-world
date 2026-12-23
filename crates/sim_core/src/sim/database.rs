//! 3) の DB 段（docs/71 R5-9）。

use super::{DbStageInput, Simulation, TickAcc, TickInputs, add_flow, inference_of, nodes};
use crate::catalog::{Axis, AxisValues};
use crate::graph::NodeId;

impl Simulation {
    /// 3) の DB 段——DB へ向かうワーカーが1台でも居るときだけ通る（docs/49 §3 受入1・docs/71 R5-6）。
    pub(super) fn settle_databases(
        &self,
        inp: &TickInputs,
        acc: &mut TickAcc,
        db: &DbStageInput<'_>,
    ) {
        let DbStageInput {
            db_flows,
            db_consumption,
            inference_result,
            lat_cache,
            lat_lb,
            lat_worker,
        } = *db;
        let inference_of = |id: NodeId| inference_of(inference_result, id);
        if !db_flows.is_empty() {
            // DB ごとの利用率とスロットル率を先に1回だけ決める（docs/07 §11.2-1b）。
            // 流入ごとに別の率にすると、辺の並び順で結果が変わって決定性が壊れる
            let db_state: Vec<(NodeId, f64, f64)> = db_consumption
                .iter()
                .filter(|(id, _)| inp.info_of(*id).is_some_and(|i| i.gate_open))
                .map(|(id, cons)| {
                    let info = inp.info_of(*id).expect("filterで存在を確認済み");
                    let units = nodes::units_for(&inp.unit_state, info);
                    let mut util = 0.0f64;
                    let mut head = f64::INFINITY;
                    // ジョブが食った分を軸別に差し引く（§11.2-2 の「先に載せる」）。
                    // ジョブ無しなら `- 0.0` で厳密に元の値
                    let job = inp
                        .job_cons
                        .iter()
                        .find(|(id, _)| id == &info.id)
                        .map(|(_, c)| *c)
                        .unwrap_or(AxisValues::uniform(0.0));
                    for axis in Axis::ALL {
                        let cap_axis = (units * info.resources.get(axis) - job.get(axis)).max(0.0);
                        let c = cons.get(axis);
                        util = util.max(c / cap_axis);
                        head = head.min(cap_axis / c);
                    }
                    (*id, util, head.min(1.0))
                })
                .collect();
            let mut lat_db: f64 = 0.0;
            let mut sync_served = 0.0;
            // モデルを待った時間（全ワーカーの最大）
            let mut inf_lat_all = 0.0_f64;
            for (c_id, targets, out, db_pass) in db_flows {
                // DB 未接続のワーカーは積む側で弾いてあり、ここへ来ない（docs/49 §3 受入1）
                debug_assert!(
                    !targets.is_empty(),
                    "DB 未接続のワーカーが DB 段へ入っている（DB なし経路で\
                     既に `acc.served` に足しているので、ここを通ると二重に数える）"
                );
                // 1リクエストは全ての呼び出しが通って初めて成功するので、
                // 通る率は最も詰まっているターゲットに従う（ファンアウトの意味論）
                let mut ratio_all = 1.0f64;
                for t in targets {
                    let db_id = &t.id;
                    // キャッシュが吸ったぶんは DB に届かない（docs/46 段4）。消費の計算と同じ
                    // 割合を掛ける——片方だけだと「負荷は減ったのに詰まり方は元のまま」になる
                    let flow = out * t.spec.calls_per_request * db_pass;
                    let Some(db_info) = inp.info_of(*db_id) else {
                        ratio_all = 0.0; // 解決できないDBへの呼び出しは通らない
                        continue;
                    };
                    // 門が閉じた Database への問い合わせは扉前で Blocked。
                    // 止まった量は実際に止まった辺（キャッシュ越しなら `cache → db`）に載せる
                    // （docs/48 §9.5・docs/49 §5.1）。`*c_id` 固定だと盤面に無い `worker → db` に出る。
                    // `add_flow` で1本にまとめるのは、`cache → db` に書き手がワーカーの数だけ居るため
                    if !db_info.gate_open {
                        acc.blocked += flow;
                        let from = t.via_cache.unwrap_or(*c_id);
                        add_flow(&mut acc.blocked_flows, from, *db_id, flow);
                        ratio_all = 0.0;
                        continue;
                    }
                    let Some((_, util, ratio)) = db_state.iter().find(|(id, _, _)| id == db_id)
                    else {
                        // 到達しない想定（門が開いていれば必ず消費が積まれている）。
                        // 状態不明を成功扱いにすると、不変条件が崩れたとき可用性だけが良く見える
                        ratio_all = 0.0;
                        continue;
                    };
                    acc.utils.push((*db_id, *util));
                    lat_db = lat_db.max(db_info.base_latency * nodes::congestion_factor(*util));
                    ratio_all = ratio_all.min(*ratio);
                    let through = flow * ratio;
                    nodes::set_state_add(&mut acc.db_sync_load, *db_id, through);
                    // 通った量を、通った辺（キャッシュ越しか直結か）に載せる（docs/48 §9）。
                    // `through` の量は変えない——変わるのは載せる辺だけ
                    let from = t.via_cache.unwrap_or(*c_id);
                    add_flow(&mut acc.edge_flows, from, *db_id, through);
                }
                // モデルの段も同じ要求に掛かる——DB とモデルはどちらも同期なので、両方通らないと
                // 要求が返らない。DB なし経路（`workers.rs`）と同じ規則にする
                // （片方だけだと、DB へ繋いだ瞬間にモデルの詰まりが消える）
                let (inf_ratio, inf_lat) = inference_of(*c_id);
                sync_served += out * ratio_all * inf_ratio;
                // モデルで落ちたぶんは失敗。DB で落ちたぶんは `ratio_all` が見ているので二重に数えない
                acc.blocked += out * ratio_all * (1.0 - inf_ratio);
                // 待った時間は全ワーカーの最大（`lat_db` と同じ畳み方）
                inf_lat_all = inf_lat_all.max(inf_lat);
            }
            acc.served += sync_served;
            // モデルを待った時間も足す（同期なので直列）
            acc.samples.push((
                lat_cache + lat_lb + lat_worker + lat_db + inf_lat_all,
                sync_served,
            ));
        }
    }
}
