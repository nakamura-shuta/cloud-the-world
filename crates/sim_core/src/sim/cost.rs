//! 料金の計上（docs/21 §2・docs/22 §2.3）。各段は `charge` 系の関数を通して積む。
//!
//! 足す順番は契約——浮動小数の加算は結合的でないので、まとめ方を変えると総額の下位ビットが動く。
//!
//! 段の本体の 0) ジョブのコスト（`charge_jobs`）と 6) コスト（`settle_costs`）もここに置く（docs/71 R5-9）。

use super::report::CostLine;
use super::{
    JobStage, LambdaTimes, NodeInfo, SECONDS_PER_MINUTE, Simulation, TickAcc, TickInputs, nodes,
};
use crate::catalog::{Axis, AxisValues, BillingMeter, PricingComponent, Role, UsageBasis};
use crate::graph::NodeId;

/// 1時間あたりの単価を tick（=1ゲーム分）へ割り戻す係数。
pub(super) const MINUTES_PER_HOUR: f64 = 60.0;
/// `/tmp` の無料ぶん（MB・docs/22 §2.3）。実物は 512MB まで追加課金なし。
pub(super) const EPHEMERAL_STORAGE_FREE_MB: u32 = 512;
/// `base_latency_ms`（ms）を実行時間（秒）へ直す係数。
pub(super) const MILLIS_PER_SECOND: f64 = 1000.0;
/// 内訳の積み上げ。`component_id` をキーに足し込み、表示時に並べ替える。
#[derive(Default)]
pub(super) struct CostAccum(Vec<CostLine>);
impl CostAccum {
    pub(super) fn add(&mut self, meter: BillingMeter, component_id: &str, amount: f64) {
        match self
            .0
            .iter_mut()
            .find(|l| l.meter == meter && l.component_id == component_id)
        {
            Some(l) => l.amount_usd += amount,
            None => self.0.push(CostLine {
                meter,
                component_id: component_id.to_owned(),
                amount_usd: amount,
            }),
        }
    }

    /// 他の積み上げを取り込む（tick 内訳 → 通算内訳）。
    pub(super) fn merge(&mut self, other: &CostAccum) {
        for l in &other.0 {
            self.add(l.meter, &l.component_id, l.amount_usd);
        }
    }

    /// 表示用に整える。メーターの宣言順 → component_id 順で並べ、0 の行は落とす
    /// （並びを固定するのは、tick ごとに順が入れ替わると内訳 UI がちらつくため）。
    pub(super) fn lines(&self) -> Vec<CostLine> {
        let mut out: Vec<CostLine> = self
            .0
            .iter()
            .filter(|l| l.amount_usd != 0.0)
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            a.meter
                .index()
                .cmp(&b.meter.index())
                .then_with(|| a.component_id.cmp(&b.component_id))
        });
        out
    }
}

/// 明細1件の、この tick（=1ゲーム分）ぶんの課金額。
///
/// 基本形は 計測量 ÷ quantity_per_rate × rate_usd（$0.20/1000リクエストなら qpr=1000）。
/// 時間課金だけは単価が「1時間あたり」なので、先に単価を tick 長で割ってから量を掛ける。
/// この順序は必須——`量 ÷ 60 × 単価` に変えると浮動小数の下位ビットが動く。
pub(super) fn meter_cost(c: &PricingComponent, qty: f64) -> f64 {
    match c.meter {
        BillingMeter::UptimeHours => c.rate_usd / MINUTES_PER_HOUR * qty / c.quantity_per_rate,
        _ => {
            // 軸消費は抽象 pt なので請求単位へ換算してから単価を掛ける
            // （`pt_to_unit` は AxisConsumption では必須・それ以外では None で 1.0 倍＝無変換）
            let units = qty * c.pt_to_unit.unwrap_or(1.0);
            units / c.quantity_per_rate * c.rate_usd
        }
    }
}

/// あるノードの、指定した計測元に紐づく明細をすべて足した額。内訳にも同時に積む。
/// 該当する明細が無ければ 0.0。
pub(super) fn metered(
    pricing: &[PricingComponent],
    basis: UsageBasis,
    qty: f64,
    factor: f64,
    meters: &mut CostAccum,
) -> f64 {
    let mut total = 0.0;
    for c in pricing.iter().filter(|c| c.usage_basis == basis) {
        // リージョン料金係数（docs/07 §10.2-4）。単一リージョン・Global スコープでは 1.0
        let cost = meter_cost(c, qty) * factor;
        meters.add(c.meter, &c.component_id, cost);
        total += cost;
    }
    total
}

/// 軸消費に紐づく明細を積む。量 = そのノードが処理した件数 × 1リクエストあたりの軸消費（pt）。
///
/// 資源は「行った仕事」に対して消費されるので、基準は各計測点の作業量にそろえる
/// （Cache=受け入れた量・Storage/Compute/Serverless=処理できた量・Queue=投入量）。
/// 4軸すべてを供給するので、カタログは使いたい軸の明細だけ書けばよい。
pub(super) fn metered_axes(info: &NodeInfo, work_qty: f64, meters: &mut CostAccum) -> f64 {
    let mut total = 0.0;
    for axis in Axis::ALL {
        total += metered(
            &info.pricing,
            UsageBasis::AxisConsumption(axis),
            work_qty * info.workload.get(axis),
            info.price_factor,
            meters,
        );
    }
    total
}

/// 明示した軸別消費で課金する（ジョブ用）。ジョブは自分の workload を持つので、
/// ノードの workload を使う `metered_axes` は使えない。
pub(super) fn metered_axis_values(
    info: &NodeInfo,
    axis_qty: &AxisValues,
    meters: &mut CostAccum,
) -> f64 {
    let mut total = 0.0;
    for axis in Axis::ALL {
        total += metered(
            &info.pricing,
            UsageBasis::AxisConsumption(axis),
            axis_qty.get(axis),
            info.price_factor,
            meters,
        );
    }
    total
}

/// 課金の計上はすべてここを通す。総額（戻り値）と明細（`meters`）に加えて、
/// ノード別の内訳（`per_node`）へも同時に積む——呼び出し側で2度書くと、片方だけ書き足して
/// 内訳が静かに欠ける。戻り値は `metered` と同一なので総額の加算順は変わらない。
pub(super) fn charge(
    node: &NodeInfo,
    basis: UsageBasis,
    qty: f64,
    meters: &mut CostAccum,
    per_node: &mut Vec<(NodeId, f64)>,
) -> f64 {
    let c = metered(&node.pricing, basis, qty, node.price_factor, meters);
    super::nodes::set_state_add(per_node, node.id, c);
    c
}

/// 軸消費ぶんの課金（ノードの workload 基準）。ノード別内訳へも積む。
pub(super) fn charge_axes(
    node: &NodeInfo,
    work_qty: f64,
    meters: &mut CostAccum,
    per_node: &mut Vec<(NodeId, f64)>,
) -> f64 {
    let c = metered_axes(node, work_qty, meters);
    super::nodes::set_state_add(per_node, node.id, c);
    c
}

/// 軸消費ぶんの課金（明示した軸別量＝ジョブ用）。ノード別内訳へも積む。
pub(super) fn charge_axis_values(
    node: &NodeInfo,
    axis_qty: &AxisValues,
    meters: &mut CostAccum,
    per_node: &mut Vec<(NodeId, f64)>,
) -> f64 {
    let c = metered_axis_values(node, axis_qty, meters);
    super::nodes::set_state_add(per_node, node.id, c);
    c
}

/// `/tmp` の超過ぶんの課金（GB秒・docs/22 §2.3）。
///
/// 512MB までは無料。超えたぶん × 枠を握る時間 × 実行回数 を GB秒として積む。
/// 単価はカタログの `EphemeralStorageGbSeconds` から引く（コードに書かない）。
pub(super) fn charge_ephemeral_storage(
    info: &NodeInfo,
    served_rps: f64,
    meters: &mut CostAccum,
    per_node: &mut Vec<(NodeId, f64)>,
) -> f64 {
    let Some(mb) = info.ephemeral_storage_mb else {
        return 0.0;
    };
    let excess_gb = f64::from(mb.saturating_sub(EPHEMERAL_STORAGE_FREE_MB)) / 1024.0;
    if excess_gb <= 0.0 {
        return 0.0;
    }
    let gb_seconds = excess_gb * LambdaTimes::of(info).occupied * served_rps * SECONDS_PER_MINUTE;
    charge(
        info,
        UsageBasis::EphemeralStorageGbSeconds,
        gb_seconds,
        meters,
        per_node,
    )
}

impl Simulation {
    /// 段 6) コスト（固定費 + 従量・docs/71 R5-8）。0 の行を落としてノード ID 順に並べた、
    /// ノード別のコストを返す。
    pub(super) fn settle_costs(
        &mut self,
        inp: &TickInputs,
        acc: &mut TickAcc,
    ) -> Vec<(NodeId, f64)> {
        // 足す順番は変えない（DB の従量 → 固定費をノード順 → 従量を一括）。
        //
        // DB の従量は届いた量で計る（docs/51 §7.4。DynamoDB の on-demand はリクエスト課金）。
        // すべての経路が出そろったここで、`edge_flows` から取る:
        // - DB へ流れる道は1本ではない（同期・キュー経由・イベント発火）——足す場所を
        //   段ごとに置くと、道が増えるたびに数え漏れる
        // - `edge_flows` は盤面に描く辺そのものなので、絵の量と課金が同じ数から出る
        // - `db_sync_load` は同期ぶんだけ（残容量の計算用）で、キュー経由が入っていない
        for info in inp.infos.iter().filter(|i| i.role == Role::Database) {
            let arrived: f64 = acc
                .edge_flows
                .iter()
                .filter(|(_, to, _)| *to == info.id)
                .map(|(_, _, rps)| *rps)
                .sum();
            // rps → 1 tick（1分）ぶんの件数（`Served` の課金と同じ換算）
            self.cost_usd += charge(
                info,
                UsageBasis::Received,
                arrived * 60.0,
                &mut acc.meters,
                &mut acc.node_costs,
            );
        }
        for info in &inp.infos {
            let units = nodes::units_for(&self.elastic_units, info);
            self.cost_usd += charge(
                info,
                UsageBasis::UnitUptime,
                units,
                &mut acc.meters,
                &mut acc.node_costs,
            );
            // 確保しているだけで課金される（docs/21 §2.3）——到着 0 でも掛かる。
            // `UnitUptime` とは同じノードの中の別の数なので別建て
            if let Some(provisioned) = info.provisioned {
                self.cost_usd += charge(
                    info,
                    UsageBasis::ProvisionedUptime,
                    f64::from(provisioned),
                    &mut acc.meters,
                    &mut acc.node_costs,
                );
            }
        }
        self.cost_usd += acc.req_cost;
        self.cost_lines.merge(&acc.meters);
        for (id, c) in &acc.node_costs {
            nodes::set_state_add(&mut self.node_cost_total, *id, *c);
        }
        // 0 の行は落とし、ノード ID 順に整える（tick ごとに順が入れ替わると内訳 UI がちらつく）
        let mut node_costs: Vec<(NodeId, f64)> = std::mem::take(&mut acc.node_costs)
            .into_iter()
            .filter(|(_, c)| *c != 0.0)
            .collect();
        node_costs.sort_by_key(|(id, _)| *id);
        node_costs
    }

    /// 0) ジョブのコスト（docs/71 R5-2）——ジョブが走った量・容量を超えた分・課金。
    ///
    /// docs/07 §11.2-2「容量は食う・コストは発生する」。ユーザー需要より先に計上する
    /// （順序の固定は決定性のため）。可用性には数えないので served/total には触らない。
    pub(super) fn charge_jobs(&self, inp: &TickInputs, acc: &mut TickAcc) -> JobStage {
        let t = inp.t;
        let mut job_flows: Vec<(NodeId, f64)> = Vec::new();
        let mut job_overflow: Vec<(NodeId, AxisValues)> = Vec::new();
        for (id, cons) in &inp.job_cons {
            let Some(info) = inp.info_of(*id) else {
                continue;
            };
            // ジョブが何件走ったか（rps 相当）。軸別 pt から戻すのではなく素直に足し直す
            let count: f64 = self
                .inputs
                .jobs
                .iter()
                .filter(|j| j.schedule.is_active(t) && j.target == *id)
                .map(|j| j.rate_per_min / SECONDS_PER_MINUTE)
                .sum();
            job_flows.push((*id, count));
            // 溢れ: ジョブだけで容量を超えた分を軸別に出す（可用性は下げないが、見せる）
            let units = nodes::units_for(&inp.unit_state, info);
            let cap = |axis| units * info.resources.get(axis);
            let over = AxisValues {
                cpu: (cons.cpu - cap(Axis::Cpu)).max(0.0),
                mem: (cons.mem - cap(Axis::Mem)).max(0.0),
                disk_io: (cons.disk_io - cap(Axis::DiskIo)).max(0.0),
                net: (cons.net - cap(Axis::Net)).max(0.0),
            };
            if Axis::ALL.iter().any(|a| over.get(*a) > 0.0) {
                job_overflow.push((*id, over));
            }
            acc.req_cost += charge(
                info,
                UsageBasis::Served,
                count * SECONDS_PER_MINUTE,
                &mut acc.meters,
                &mut acc.node_costs,
            );
            // 軸消費はジョブ自身の workload で課金する（ノードの workload ではない）
            let per_min = {
                let mut v = AxisValues::uniform(0.0);
                v.add_scaled(cons, SECONDS_PER_MINUTE);
                v
            };
            acc.req_cost +=
                charge_axis_values(info, &per_min, &mut acc.meters, &mut acc.node_costs);
        }
        JobStage {
            flows: job_flows,
            overflow: job_overflow,
        }
    }
}
