//! 盤面全体の処理能力の総覧（[docs/66](../../../../../docs/history/66-load-and-capacity.md) §6）。
//!
//! 数値の利用率は右パネルの3行だけで、盤面は色だけ——70% を境に変わるので `69%` と `5%` が
//! 同じ見た目になる（docs/50 D-5）。リージョンを跨ぐ総覧も他に無い（docs/50 §3.1-4）。
//!
//! - ここで新しい計算をしない。`Catalog` の容量・`Node` の `workload`・`TickReport` の
//!   `node_stats` / `job_flows` / `job_overflow` から組む（画面専用の容量計算を作らない・docs/66 §4）。
//! - `utilization` はジョブを含まないので、ジョブの負荷と溢れは別枠で出す（docs/66 §5 の決めること5）。
//! - egui の中で組み立てない——ゲームを起動しないと確かめられなくなる。ここは純関数。

use iac_core::NodeBindings;
use sim_core::{Axis, Catalog, NodeId, TickReport};

use crate::play::design::city::CityGraph;

/// その行が指している建物。行から建物へ飛ぶのは docs/65 の経路で、ここでカメラを触らない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub node: NodeId,
    /// 行に出す呼び名（`Instance1（ec2 t3.micro）`）。組むのは
    /// [`crate::play::placement::naming::building`] の1本（docs/50 §3.1）——ここで綴ると、
    /// 警報と違う名前で同じ建物を指す。番号を推測せず `bindings` に訊く（docs/66 §3）。
    pub name: String,
    /// その建物が居る地域（`None` は Global か既定地域）。別の地域の行も出すので添える（docs/66 受入13）。
    pub region: Option<String>,
}

/// 負荷を入れている口（docs/66 §5 の決めること2——`Role` で決める）。
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRow {
    pub place: Place,
    /// 呼び方（`ui::sim_section::inflow_label`）。ここで綴らない。
    pub kind: &'static str,
    /// 単位（`ui::sim_section::inflow_unit`）。単位の違うものを足さないので、画面はこれで節を分ける
    /// （docs/66 §5 の決めること1）。
    pub unit: &'static str,
    /// 基本の入力——盤面の設定値そのもの。倍率は掛かっていない（docs/25 §4）。
    pub base: f64,
    /// 走り始めの台数での上限。[`CapacityRow::max`] と同じ出どころ。
    pub max: f64,
    /// 直近の計算で実際に入った量。走らせていない・まだ計算に入っていなければ `None`。
    pub measured: Option<EntryMeasured>,
}

/// 入口1つの、直近の計算の値。すべて同じ tick から取る——設定値（倍率を掛ける前）と
/// 混ぜて余力を作ると、「余力 75%」と「負荷 125%」が同じ建物に出る。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntryMeasured {
    pub factor: f64,
    /// 倍率を掛けた後の量
    pub input: f64,
    pub limit: f64,
    /// 建物の負荷（上限に対する割合）。ほかの建物から来たぶんも入る
    pub load: f64,
    /// 計算した後に基本の入力が変わったか
    pub outdated: bool,
}

impl EntryMeasured {
    /// 入力だけで上限をどれだけ超えたか。超えていなければ `None`
    pub fn excess(&self) -> Option<f64> {
        (self.input > self.limit).then_some(self.input - self.limit)
    }
}

/// この構成が捌ける上限（設計中でも出る・docs/66 §5 の決めること7）。
///
/// 負荷に依存しないわけではない——`Catalog::tightest` は容量と「1件あたりの `Workload`」の比。
/// 依存しないのは流入量と実行の実績だけ。
#[derive(Debug, Clone, PartialEq)]
pub struct CapacityRow {
    pub place: Place,
    /// 最も余裕の無い軸で決まる上限（件/秒）。走り始めの台数ぶん。
    pub max: f64,
    /// 詰まる軸。`None` は全軸同率（軸を明示していない構成）。
    pub axis: Option<Axis>,
    /// 台数が増えるなら、増えきったときの姿（docs/66 受入4）。これが無いと ASG／Fargate の上限が
    /// 1台ぶんで出る。
    ///
    /// `None` は「台数が増えない」——同じ値を入れて「増える」ことにしない（画面が
    /// 「いま N台・最大 N台」と無意味な行を出す）。
    pub grows: Option<Growth>,
}

/// 台数が増える建物の姿。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Growth {
    /// 走り始めの台数
    pub units_now: u32,
    /// 増えきったときの台数
    pub units_max: u32,
    /// 増えきったときに捌ける上限（件/秒）
    pub max: f64,
}

/// 時刻駆動の負荷の1行。仕込まれているジョブは走らせる前から分かるべきなので、設計中も出す。
#[derive(Debug, Clone, PartialEq)]
pub struct JobRow {
    pub place: Place,
    /// 何件/分（作者が書いた値）。
    pub per_min: f64,
    /// いつ走るか（`40分〜80分` / `60分ごと`）。
    pub when: String,
    /// いま流れている量（件/秒）。走らせていなければ `None`。
    pub now_per_sec: Option<f64>,
}

/// 困りごとの種類。色だけに頼らないので、画面は必ず語を添える（docs/28 §4.7）。
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// ジョブの負荷が容量を超えた（軸別・docs/07 §11.2-2）。利用者向けの要求ではないので
    /// 可用性は下がらない。
    Overflow { axis: Axis, over: f64 },
    /// 利用率が高い。`utilization` はジョブを含まない。
    HighLoad { ratio: f64, axis: Option<Axis> },
    /// 線は在るのに流れていない（docs/49 受入4 の残り）。「1本も辺が無い」は未接続バッジの担当で、
    /// ここには出さない。
    NoFlow,
}

/// 詰まっているところの1行。
#[derive(Debug, Clone, PartialEq)]
pub struct ProblemRow {
    pub place: Place,
    pub trouble: Trouble,
}

/// 総覧。索引ではなく、毎フレーム [`overview`] で組み直す（docs/65 と同じ規律）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overview {
    /// 走らせているか。設計中は「いまの実績」を出さない（docs/66 §5 の決めること7）。
    pub running: bool,
    /// 需要カーブの値（ジッタ込み・rps）。どの建物にも紐づかないので別に持つ。
    pub user_demand_rps: Option<f64>,
    pub entries: Vec<EntryRow>,
    pub capacities: Vec<CapacityRow>,
    /// 時刻駆動の負荷。利用者向けの要求ではないので入口に混ぜない。
    ///
    /// 出どころは正本（`ProjectJob`）なので設計中でも並ぶ——走行の結果だけから作ると、
    /// 走らせるまで「何が仕込まれているか」が読めない。
    pub jobs: Vec<JobRow>,
    pub problems: Vec<ProblemRow>,
}

/// 高負荷と呼ぶ境目。盤面の色が変わる境目（`rendering::traffic::node_tint`）と同じ値——
/// 別の境目を作ると、色と字が食い違う。
const HIGH_LOAD: f64 = 0.7;

/// 盤面と正本と直近の観測から総覧を組む（純関数）。`last` が `None` なら設計中で、
/// 上限と詰まる軸だけを出す。
pub fn overview(
    city: &CityGraph,
    catalog: &Catalog,
    bindings: &NodeBindings,
    last: Option<&TickReport>,
    project_jobs: &[crate::play::design::jobs::ProjectJob],
) -> Overview {
    let place_of = |id: NodeId| Place {
        node: id,
        // 呼び名は `naming::building` の1本（docs/50 §3.1）
        name: crate::play::placement::naming::building(&city.graph, bindings, id),
        region: city.effective_region(catalog, id).map(str::to_owned),
    };

    let mut entries = Vec::new();
    let mut capacities = Vec::new();
    for n in city.graph.nodes() {
        let Some((def, v)) = catalog.resolve(&n.service) else {
            continue;
        };
        // 上限・詰まる軸・台数は `sim_core::design_capacity` の1本から——画面で組み直すと、
        // 画面とシムが別々の上限を言い始める
        let cap = sim_core::design_capacity(n, v);
        let (max, axis) = (cap.now(), cap.axis);
        let place = place_of(n.id);
        if let Some(t) = n.traffic {
            entries.push(EntryRow {
                place: place.clone(),
                kind: crate::play::ui::sim_section::inflow_label(def.role),
                unit: crate::play::ui::sim_section::inflow_unit(def.role),
                base: t.rps,
                max,
                measured: last.and_then(|r| measured(r, n.id, t.rps)),
            });
        }
        capacities.push(CapacityRow {
            place,
            max,
            axis,
            // 増えないなら `None`（同じ値を2つ出さない）
            grows: cap.grows().then(|| Growth {
                units_now: cap.units_now,
                units_max: cap.units_max,
                max: cap.scaled(),
            }),
        });
    }

    // ジョブは正本から並べる（`job_flows` だけからだと設計中に消える）。
    // 宛先が消えたジョブはここに出ない——診断 `JobTargetMissing` の仕事
    let (resolved, _) = crate::play::design::jobs::resolve(project_jobs, bindings);
    let mut jobs: Vec<JobRow> = resolved
        .iter()
        .map(|j| JobRow {
            place: place_of(j.target),
            per_min: j.rate_per_min,
            when: when_of(j.schedule),
            now_per_sec: last.and_then(|r| {
                r.job_flows
                    .iter()
                    .find(|(id, _)| *id == j.target)
                    .map(|(_, rate)| *rate)
            }),
        })
        .collect();
    let mut problems = Vec::new();
    if let Some(r) = last {
        for (id, over) in &r.job_overflow {
            if city.graph.node(*id).is_none() {
                continue;
            }
            // 軸別に出す。rps 1本へ潰さない（docs/07 §11.2-2）
            for axis in Axis::ALL {
                let amount = over.get(axis);
                if amount > 0.0 {
                    problems.push(ProblemRow {
                        place: place_of(*id),
                        trouble: Trouble::Overflow { axis, over: amount },
                    });
                }
            }
        }
        for s in &r.node_stats {
            if city.graph.node(s.id).is_none() {
                continue;
            }
            let place = place_of(s.id);
            if s.overloaded || s.utilization >= HIGH_LOAD {
                problems.push(ProblemRow {
                    place,
                    trouble: Trouble::HighLoad {
                        ratio: s.utilization,
                        axis: s.bottleneck,
                    },
                });
            } else if s.utilization <= 0.0 && has_inbound(city, s.id) {
                // 「1本も辺が無い」建物はここに出さない（未接続バッジの担当）
                problems.push(ProblemRow {
                    place,
                    trouble: Trouble::NoFlow,
                });
            }
        }
    }

    // 並びを決めておく——毎フレーム順が入れ替わると読めない
    entries.sort_by_key(|e| e.place.node.0);
    capacities.sort_by_key(|c| c.place.node.0);
    jobs.sort_by_key(|j| j.place.node.0);
    problems.sort_by_key(|p| (rank(&p.trouble), p.place.node.0));

    Overview {
        running: last.is_some(),
        user_demand_rps: last.map(|r| r.demand_rps),
        entries,
        capacities,
        jobs,
        problems,
    }
}

/// 入口 `id` の、直近の計算の値。`base` はいまの設定値。
fn measured(r: &TickReport, id: NodeId, base: f64) -> Option<EntryMeasured> {
    let e = r.entry_flows.iter().find(|e| e.node == id)?;
    let load = r.node_stats.iter().find(|s| s.id == id)?.utilization;
    // シムと同じ規則で掛ける（×1 は掛けない）——違う式だと、変えていないのに端数でずれる
    let expected = if r.load_factor == 1.0 {
        base
    } else {
        base * r.load_factor
    };
    Some(EntryMeasured {
        factor: r.load_factor,
        input: e.rps,
        limit: e.limit_rps,
        load,
        outdated: expected != e.rps,
    })
}

/// いつ走るかを字にする。ミッションの開始時刻を知らないので壁時計へ直さない。
fn when_of(s: sim_core::Schedule) -> String {
    match s {
        sim_core::Schedule::Window { from_min, to_min } => format!("{from_min}分から{to_min}分"),
        sim_core::Schedule::Every { period_min, .. } => format!("{period_min}分ごと"),
    }
}

/// 入ってくる辺が在るか（「繋いだが流れていない」を言うための前提）。
fn has_inbound(city: &CityGraph, id: NodeId) -> bool {
    city.graph.edges().iter().any(|(_, b)| *b == id)
}

/// 重い順。`_ =>` で畳まない——腕を足した人が順位を決めないまま通るのを止める。
fn rank(t: &Trouble) -> u8 {
    match t {
        Trouble::Overflow { .. } => 0,
        Trouble::HighLoad { .. } => 1,
        Trouble::NoFlow => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heaviest_trouble_comes_first() {
        let mut rs = [
            Trouble::NoFlow,
            Trouble::HighLoad {
                ratio: 0.9,
                axis: None,
            },
            Trouble::Overflow {
                axis: Axis::DiskIo,
                over: 500.0,
            },
        ];
        rs.sort_by_key(rank);
        assert!(matches!(rs[0], Trouble::Overflow { .. }));
        assert!(matches!(rs[1], Trouble::HighLoad { .. }));
        assert!(matches!(rs[2], Trouble::NoFlow));
    }
}
