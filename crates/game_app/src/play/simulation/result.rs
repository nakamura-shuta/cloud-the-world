//! 走り終えた結果の読み方（純関数。描くのは `ui::panels::result`）。
//!
//! 結果で知りたいのは「何が足りないか」「前よりよくなったか」「次に何を見るか」の3つ。
//! 数字は実測した差だけを言い、何が原因で変わったかは断定しない——盤面は何か所も同時に変えられる。

use bevy::prelude::Resource;
use sim_core::{ClearConditions, Evaluation, SimSummary};

use super::run::SimRes;

/// 達成条件の1行。
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    pub ok: bool,
    pub text: String,
    /// 専門の言葉の説明（ホバー）
    pub help: &'static str,
}

/// 実績の字。未達なのに丸めで目標と同じ字になるときは、桁を増やす
/// （`250ms ／ 目標 250ms以下` で未達、と出ると判定が壊れて見える）。
fn actual(value: f64, target: f64, ok: bool, digits: usize) -> String {
    let s = format!("{value:.digits$}");
    if !ok && s == format!("{target:.digits$}") {
        return format!("{value:.*}", digits + 3);
    }
    s
}

/// この依頼が求めている条件だけを、足りないものから並べる。
///
/// 求めていない条件は出さない——評価の側では真になるので、並べると「達成」と読める。
pub fn conditions(ev: &Evaluation, sum: &SimSummary, clear: &ClearConditions) -> Vec<Condition> {
    let mut rows = vec![
        Condition {
            ok: ev.availability_ok,
            text: format!(
                "可用性  実績 {}% ／ 目標 {}%以上",
                actual(
                    sum.availability_pct,
                    clear.availability_pct,
                    ev.availability_ok,
                    2
                ),
                clear.availability_pct
            ),
            help: "届いたリクエストのうち、失敗せずに応答できた割合です",
        },
        Condition {
            ok: ev.p95_ok,
            text: format!(
                "応答時間（p95）  実績 {}ms ／ 目標 {:.0}ms以下",
                actual(sum.p95_ms, clear.p95_ms, ev.p95_ok, 0),
                clear.p95_ms
            ),
            help: "95%のリクエストが、この時間以内に応答しました",
        },
        Condition {
            ok: ev.budget_ok,
            text: format!(
                "料金  実績 ${} ／ 予算 ${:.2}以内",
                actual(sum.total_cost_usd, clear.budget_usd, ev.budget_ok, 2),
                clear.budget_usd
            ),
            help: "ゲーム内の予測料金です。AWS への請求ではありません",
        },
    ];
    if clear.require_empty_queues {
        rows.push(Condition {
            ok: ev.queues_ok,
            text: format!(
                "終了時の処理待ち  実績 {}件 ／ 目標 100件未満",
                actual(sum.backlog_settled, 100.0, ev.queues_ok, 0)
            ),
            help: "キューに残った仕事の数です（終了の直前に届いた分は数えません）",
        });
    }
    if clear.require_db_path {
        rows.push(Condition {
            ok: ev.db_path_ok,
            text: format!(
                "データベースを通らず終わったリクエスト  実績 {}件 ／ 目標 0件",
                actual(sum.served_without_db_path, 0.0, ev.db_path_ok, 0)
            ),
            help: "この依頼では、すべてのリクエストがデータベースを使う必要があります",
        });
    }
    rows.sort_by_key(|r| r.ok);
    rows
}

/// 数字のメーターにならない達成条件（走らせる前から左パネルに出す）。求めていないものは出さない。
pub fn other_goals(clear: &ClearConditions) -> Vec<&'static str> {
    let mut out = Vec::new();
    if clear.require_db_path {
        out.push("データベースを通らず終わるリクエストが0件");
    }
    if clear.require_empty_queues {
        out.push("終了時の処理待ちが100件未満");
    }
    out
}

/// 次に見る場所。足りないものが複数あるときは、ほかの数字も動かすものから言う
/// ——線が足りないまま建物を増やしても、条件は満たせない。
pub fn next_step(ev: &Evaluation) -> Option<&'static str> {
    if ev.cleared {
        None
    } else if !ev.db_path_ok {
        Some("次は、データベースへの線が足りない建物を探しましょう（左の欄の注意に出ています）")
    } else if !ev.availability_ok || !ev.p95_ok {
        Some("次は、負荷が高い建物を確認しましょう（左下の「📊 処理能力」で一覧できます）")
    } else if !ev.queues_ok {
        Some("次は、キューの仕事を受け取る建物が足りているか確認しましょう")
    } else {
        Some("次は、下の「料金（建物別）」で高い建物を確認しましょう")
    }
}

/// 1回分の数字。
#[derive(Debug, Clone, PartialEq)]
pub struct Numbers {
    pub availability_pct: f64,
    pub p95_ms: f64,
    pub cost_usd: f64,
    /// 終了時の処理待ち（件）
    pub waiting: f64,
    /// 変更回数
    pub changes: u32,
}

/// 最後まで走った1回。
#[derive(Debug, Clone, PartialEq)]
pub struct FinishedRun {
    mission: String,
    demand_region: Option<String>,
    total_requests: f64,
    pub numbers: Numbers,
}

impl FinishedRun {
    /// 走り終えていなければ `None`（途中でやめた回は、量が違うので比べられない）。
    pub fn of(sim: &SimRes, changes: u32) -> Option<Self> {
        sim.outcome.as_ref()?;
        let sum = sim.sim.summary();
        let mission = sim.sim.mission();
        Some(Self {
            mission: mission.id.clone(),
            demand_region: mission.effective_demand_region().map(str::to_string),
            total_requests: sum.total_requests,
            numbers: Numbers {
                availability_pct: sum.availability_pct,
                p95_ms: sum.p95_ms,
                cost_usd: sum.total_cost_usd,
                waiting: sum.backlog_settled,
                changes,
            },
        })
    }

    /// 同じ依頼に、同じ場所から、同じ量のリクエストが来た回か。
    /// 量が違えば数字も違って当たり前で、盤面を直した差には見えない。
    pub fn comparable(&self, other: &Self) -> bool {
        self.mission == other.mission
            && self.demand_region == other.demand_region
            && (self.total_requests - other.total_requests).abs() < 0.5
    }
}

/// 直前に走り終えた回。プレイに入り直すと消える（[`crate::play::TransientUiReset`]）。
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct LastFinishedRun(pub Option<FinishedRun>);

/// 前回との差の1行。`better` は `None` なら良し悪しを言わない。
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub better: Option<bool>,
    pub text: String,
}

/// 前回との差。画面に出る桁へ丸めてから引く——丸める前の差を出すと、並んだ2つの数字と合わない。
pub fn compare(before: &Numbers, now: &Numbers) -> Vec<Change> {
    fn row(
        label: &str,
        (before, now): (f64, f64),
        digits: usize,
        show: impl Fn(String) -> String,
        (up, down): (&str, &str),
        up_is_better: bool,
    ) -> Change {
        let unit = 10f64.powi(digits as i32);
        let diff = ((now * unit).round() - (before * unit).round()) / unit;
        let text = |v: f64| show(format!("{v:.digits$}"));
        if diff == 0.0 {
            return Change {
                better: None,
                text: format!("{label} {}（変わらず）", text(now)),
            };
        }
        let word = if diff > 0.0 { up } else { down };
        Change {
            better: Some((diff > 0.0) == up_is_better),
            text: format!(
                "{label} {} → {}（{word}）",
                text(before),
                text(now),
                word = word.replace("{}", &format!("{:.digits$}", diff.abs()))
            ),
        }
    }
    let mut out = vec![
        row(
            "可用性",
            (before.availability_pct, now.availability_pct),
            2,
            |v| format!("{v}%"),
            ("{}ポイント改善", "{}ポイント悪化"),
            true,
        ),
        row(
            "応答時間（p95）",
            (before.p95_ms, now.p95_ms),
            0,
            |v| format!("{v}ms"),
            ("{}ms長い", "{}ms短い"),
            false,
        ),
    ];
    // キューの無い構成で「0件（変わらず）」を並べない
    if before.waiting >= 0.5 || now.waiting >= 0.5 {
        out.push(row(
            "終了時の処理待ち",
            (before.waiting, now.waiting),
            0,
            |v| format!("{v}件"),
            ("{}件増加", "{}件減少"),
            false,
        ));
    }
    out.push(row(
        "料金",
        (before.cost_usd, now.cost_usd),
        2,
        |v| format!("${v}"),
        ("${}増加", "${}減少"),
        false,
    ));
    out.push(Change {
        better: None,
        text: format!("変更 {}回 → {}回", before.changes, now.changes),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers() -> Numbers {
        Numbers {
            availability_pct: 87.44,
            p95_ms: 412.0,
            cost_usd: 16.67,
            waiting: 0.0,
            changes: 0,
        }
    }

    /// 差は、画面に並ぶ2つの数字の引き算と合う
    #[test]
    fn the_difference_matches_the_numbers_on_the_screen() {
        let now = Numbers {
            availability_pct: 96.38,
            p95_ms: 416.0,
            cost_usd: 18.38,
            waiting: 0.0,
            changes: 3,
        };
        let rows: Vec<_> = compare(&numbers(), &now)
            .into_iter()
            .map(|c| (c.better, c.text))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    Some(true),
                    "可用性 87.44% → 96.38%（8.94ポイント改善）".into()
                ),
                (
                    Some(false),
                    "応答時間（p95） 412ms → 416ms（4ms長い）".into()
                ),
                (Some(false), "料金 $16.67 → $18.38（$1.71増加）".into()),
                (None, "変更 0回 → 3回".into()),
            ]
        );
    }

    #[test]
    fn the_same_result_is_called_unchanged() {
        let rows = compare(&numbers(), &numbers());
        assert!(rows.iter().all(|r| r.better.is_none()), "{rows:?}");
        assert!(rows[0].text.contains("変わらず"), "{rows:?}");
    }

    /// 量・場所・依頼のどれかが違う回とは比べない
    #[test]
    fn only_the_same_request_is_compared() {
        let run = FinishedRun {
            mission: "m1".into(),
            demand_region: Some("ap-northeast-1".into()),
            total_requests: 1000.0,
            numbers: numbers(),
        };
        assert!(run.comparable(&run.clone()));
        for other in [
            FinishedRun {
                mission: "m2".into(),
                ..run.clone()
            },
            FinishedRun {
                demand_region: Some("us-east-1".into()),
                ..run.clone()
            },
            FinishedRun {
                total_requests: 2000.0,
                ..run.clone()
            },
        ] {
            assert!(!run.comparable(&other), "{other:?}");
        }
    }
}
