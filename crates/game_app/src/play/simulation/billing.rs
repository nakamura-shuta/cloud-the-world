//! 請求の可視化（docs/05 §4・07 §9.4）。表示用の整形と予測だけを担う純関数群。
//!
//! 独立させてある理由は2つ:
//! - カタログとの突き合わせが要る: `CostLine` は金額しか持たないので、近似か・単位・近似の理由は
//!   カタログから引き直す
//! - 着地予測に判断が入る: 単純な線形外挿では需要の山を無視して外す（`projected_total`）

use sim_core::{Axis, AxisValues, BillingMeter, Catalog, CostLine, Fidelity, Mission, Workload};

/// ボトルネック軸の短い表示名。同梱フォントに絵文字が無いので文字で出す
/// （docs/05 §4 の ⚙📦💾📶 はドット絵アイコンに差し替える前提の仮）。
pub(crate) fn axis_label(axis: Axis) -> &'static str {
    match axis {
        Axis::Cpu => "CPU",
        Axis::Mem => "MEM",
        Axis::DiskIo => "IO",
        Axis::Net => "NET",
    }
}

/// インスペクタの軸別ミニバー用に、軸ごとの利用率を出す（docs/05 §4）。
///
/// シムの `NodeStat` はノード全体の利用率とボトルネック軸しか持たない（軸別まで持たせると
/// TickReport が膨らむ）ので、表示のために逆算する:
/// `util_axis = load × workload_axis / resources_axis`（docs/07 §9.1）。
/// `load` は `utilization × 実効容量` で復元できる（実効容量は最も余裕の無い軸で決まる）。
pub(crate) fn axis_utils(
    resources: AxisValues,
    workload: &Workload,
    units: f64,
    node_util: f64,
) -> Vec<(Axis, f64)> {
    let w = workload.per_request();
    let (per_unit, _) = resources.tightest(&w);
    let load = node_util * units * per_unit; // 表示用の逆算
    Axis::ALL
        .iter()
        .map(|axis| {
            let cap = units * resources.get(*axis);
            let used = load * w.get(*axis);
            let util = if cap > 0.0 { used / cap } else { 0.0 };
            (*axis, util)
        })
        .collect()
}

/// 請求内訳の1行（表示用）。カタログから精度・単位・近似理由を解決済み。
#[derive(Debug, Clone, PartialEq)]
pub struct BillLine {
    pub component_id: String,
    pub meter: BillingMeter,
    pub amount_usd: f64,
    /// 総額に対する割合（0.0〜1.0）。総額0なら0
    pub share: f64,
    /// 1つでも近似の明細があれば真。実額と自作値を混同させないための旗で、
    /// 忠実性ポリシー（docs/06 設計原則6）が要求する「≈近似の明示」がこれ
    pub approximate: bool,
    /// 表示用の単位（"時間" / "GB(ネット1pt=100KB)" 等）
    pub unit_label: String,
    /// 近似の理由。同じ component_id が複数サービスにまたがると複数になる
    pub notes: Vec<String>,
}

/// 内訳をカタログと突き合わせて表示用に整える。金額の大きい順に並べる
/// （請求書は「何が高いのか」から読みたい）。
pub fn bill_lines(breakdown: &[CostLine], catalog: &Catalog) -> Vec<BillLine> {
    let total: f64 = breakdown.iter().map(|l| l.amount_usd).sum();
    let mut out: Vec<BillLine> = breakdown
        .iter()
        .map(|line| {
            // 同じ component_id はサービスを跨いで集約されているので、該当する明細をすべて拾う
            let matched: Vec<_> = catalog
                .services
                .iter()
                .flat_map(|def| def.variants.iter().map(move |v| (def, v)))
                .flat_map(|(def, v)| def.effective_pricing(v))
                .filter(|c| c.component_id == line.component_id && c.meter == line.meter)
                .collect();
            let approximate = matched.iter().any(|c| c.fidelity == Fidelity::Approximate);
            let mut notes: Vec<String> = matched
                .iter()
                .filter(|c| c.fidelity == Fidelity::Approximate && !c.note.trim().is_empty())
                .map(|c| c.note.clone())
                .collect();
            notes.sort();
            notes.dedup();
            let unit_label = matched
                .iter()
                .find(|c| !c.unit_label.is_empty())
                .map(|c| c.unit_label.clone())
                .unwrap_or_default();
            BillLine {
                component_id: line.component_id.clone(),
                meter: line.meter,
                amount_usd: line.amount_usd,
                share: if total > 0.0 {
                    line.amount_usd / total
                } else {
                    0.0
                },
                approximate,
                unit_label,
                notes,
            }
        })
        .collect();
    out.sort_by(|a, b| b.amount_usd.total_cmp(&a.amount_usd));
    out
}

/// ミッション終端時点のコスト見込み（USD）。
///
/// 時間比例（固定費）と需要比例（従量）を分けて外挿する。単純な
/// `これまでのコスト ÷ 経過 × 全体` では需要の山で大きく外す——スパイク前に予測すると安すぎ、
/// スパイク中だと高すぎる。
///
/// - `UptimeHours` … 稼働時間に比例するので経過時間で外挿
/// - それ以外（リクエスト・実行時間・転送） … 処理量に比例するので需要の積分で外挿
///
/// 構成を途中で変えればずれる。「このまま行けばいくら」の目安で、予測であることを明示して出す。
pub(crate) fn projected_total(breakdown: &[CostLine], elapsed_min: u32, mission: &Mission) -> f64 {
    if elapsed_min == 0 {
        return 0.0;
    }
    let duration = mission.duration_min;
    if elapsed_min >= duration {
        return breakdown.iter().map(|l| l.amount_usd).sum();
    }
    // 需要の積分（1分刻み）。tickと同じ粒度なので、シムの処理量と整合する
    let integral = |from: u32, to: u32| -> f64 { (from..to).map(|t| mission.demand_at(t)).sum() };
    let done = integral(0, elapsed_min);
    let all = integral(0, duration);
    let demand_scale = if done > 0.0 { all / done } else { 1.0 };
    let time_scale = duration as f64 / elapsed_min as f64;

    breakdown
        .iter()
        .map(|l| {
            let scale = if l.meter == BillingMeter::UptimeHours {
                time_scale
            } else {
                demand_scale
            };
            l.amount_usd * scale
        })
        .sum()
}

/// 予算に対する状態（色分けの判断を1か所に集める）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BudgetState {
    /// 着地予測が予算内
    Fine,
    /// 着地予測が予算を超える見込み（まだ超えてはいない）
    Projected,
    /// すでに予算を超えている
    Exceeded,
}

pub(crate) fn budget_state(spent: f64, projected: f64, budget: f64) -> BudgetState {
    if spent > budget {
        BudgetState::Exceeded
    } else if projected > budget {
        BudgetState::Projected
    } else {
        BudgetState::Fine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::Simulation;

    const M1: &str = include_str!("../../../../../assets/missions/mission01.ron");

    fn run_to(mission_src: &str, ticks: u32) -> (Mission, Vec<CostLine>, u32) {
        let mission = Mission::from_ron(mission_src).expect("mission");
        let graph = mission.initial.to_graph();
        let mut s = Simulation::new(mission.clone(), Catalog::slice_default(), graph);
        let mut n = 0;
        while !s.is_finished() && n < ticks {
            s.tick();
            n += 1;
        }
        // 通算の内訳を使う（tick単体ではなく積み上げ）
        (mission, s.summary().cost_breakdown, n)
    }

    #[test]
    fn axis_utils_reconstruct_the_per_axis_load() {
        // 互換モード（4軸すべて capacity_rps・消費すべて1）では全軸同率になる
        let r = AxisValues::uniform(100.0);
        let w = Workload::default();
        let utils = axis_utils(r, &w, 1.0, 0.5);
        assert_eq!(utils.len(), 4);
        for (_, u) in &utils {
            assert!((u - 0.5).abs() < 1e-12, "互換モードは全軸同率（{u}）");
        }

        // メモリだけ細い → メモリのバーだけ高い
        let narrow = AxisValues {
            cpu: 100.0,
            mem: 25.0,
            disk_io: 100.0,
            net: 100.0,
        };
        let utils = axis_utils(narrow, &w, 1.0, 1.0);
        let by = |a: Axis| utils.iter().find(|(x, _)| *x == a).unwrap().1;
        assert!((by(Axis::Mem) - 1.0).abs() < 1e-12, "ボトルネック軸が1.0");
        assert!(by(Axis::Cpu) < by(Axis::Mem), "他の軸は余裕がある");
        // ボトルネック軸の利用率がノード全体の利用率と一致する（定義どおり）
        assert_eq!(narrow.tightest(&w.per_request()).1, Some(Axis::Mem));
    }

    #[test]
    fn axis_utils_survive_a_zero_consumption_axis() {
        // 消費0の軸は詰まらない＝利用率0（0除算でinf/NaNを出さない）
        let w = Workload {
            disk_io: 0.0,
            ..Workload::default()
        };
        let utils = axis_utils(AxisValues::uniform(100.0), &w, 1.0, 0.5);
        for (axis, u) in utils {
            assert!(u.is_finite(), "{axis:?} が非有限");
            if axis == Axis::DiskIo {
                assert_eq!(u, 0.0, "使わない軸は0");
            }
        }
    }

    #[test]
    fn lines_are_sorted_by_amount_and_shares_sum_to_one() {
        let (_, breakdown, _) = run_to(M1, 200);
        let lines = bill_lines(&breakdown, &Catalog::slice_default());
        assert!(!lines.is_empty(), "内訳が出ていること");
        // 金額の降順（請求書は「何が高いか」から読む）
        for w in lines.windows(2) {
            assert!(w[0].amount_usd >= w[1].amount_usd, "金額の降順であること");
        }
        let share: f64 = lines.iter().map(|l| l.share).sum();
        assert!((share - 1.0).abs() < 1e-9, "割合の合計が1（share={share}）");
    }

    #[test]
    fn approximate_lines_carry_their_reason() {
        // 近似の項目は「≈」を出せるだけでなく、理由を読めないと「実額」と混同される（忠実性ポリシー）
        let (_, breakdown, _) = run_to(M1, 200);
        let lines = bill_lines(&breakdown, &Catalog::slice_default());

        // M1 では ALB の LCU と EC2 の転送料が近似
        let lcu = lines.iter().find(|l| l.component_id == "lcu").expect("lcu");
        assert!(lcu.approximate, "LCUは近似");
        assert!(
            lcu.notes.iter().any(|n| n.contains("LCU")),
            "近似の理由が読めること: {:?}",
            lcu.notes
        );
        let transfer = lines
            .iter()
            .find(|l| l.component_id == "transfer-out")
            .expect("transfer-out");
        assert!(transfer.approximate && !transfer.notes.is_empty());

        // 時間額は実額なので ≈ を出さない
        let uptime = lines
            .iter()
            .find(|l| l.component_id == "uptime")
            .expect("uptime");
        assert!(!uptime.approximate, "時間額は実額");
        assert!(uptime.notes.is_empty(), "実額に近似の理由は無い");
        assert!(!uptime.unit_label.is_empty(), "単位が引けること");
    }

    #[test]
    fn the_projection_beats_a_naive_linear_extrapolation_on_a_spiky_curve() {
        // 分けて外挿する理由の検証。M1 は夜にスパイクが来るので、山の前の線形外挿は従量を過小に
        // 見積もる。終端まで回した総額と比べて、分離外挿の方が近いことを示す
        let mission = Mission::from_ron(M1).expect("mission");
        let graph = mission.initial.to_graph();
        let mut s = Simulation::new(mission.clone(), Catalog::slice_default(), graph);
        let at = mission.duration_min / 3; // スパイク前の時点で予測する
        let mut n = 0;
        while !s.is_finished() && n < at {
            s.tick();
            n += 1;
        }
        let partial = s.summary().cost_breakdown;
        let spent: f64 = partial.iter().map(|l| l.amount_usd).sum();
        let split = projected_total(&partial, n, &mission);
        let naive = spent * (mission.duration_min as f64 / n as f64);

        while !s.is_finished() {
            s.tick();
        }
        let actual = s.summary().total_cost_usd;
        let (err_split, err_naive) = ((split - actual).abs(), (naive - actual).abs());
        assert!(
            err_split < err_naive,
            "分離外挿が線形外挿より実測に近いこと（actual={actual} split={split} naive={naive}）"
        );
    }

    #[test]
    fn the_projection_converges_to_the_real_total_at_the_end() {
        let (mission, breakdown, n) = run_to(M1, u32::MAX);
        assert_eq!(n, mission.duration_min, "終端まで回っていること");
        let projected = projected_total(&breakdown, n, &mission);
        let actual: f64 = breakdown.iter().map(|l| l.amount_usd).sum();
        assert_eq!(projected, actual, "終端では予測＝実績");
    }

    #[test]
    fn the_projection_is_zero_before_the_first_tick() {
        let mission = Mission::from_ron(M1).expect("mission");
        assert_eq!(projected_total(&[], 0, &mission), 0.0);
    }

    #[test]
    fn budget_state_separates_already_over_from_heading_over() {
        // 「もう超えた」と「このままだと超える」は対処が違う（前者は撤去、後者は予防）
        assert_eq!(budget_state(1.0, 2.0, 10.0), BudgetState::Fine);
        assert_eq!(budget_state(1.0, 20.0, 10.0), BudgetState::Projected);
        assert_eq!(budget_state(11.0, 20.0, 10.0), BudgetState::Exceeded);
        // 予算0（サンドボックス相当の極端な値）でも壊れない
        assert_eq!(budget_state(0.0, 0.0, 0.0), BudgetState::Fine);
    }
}
