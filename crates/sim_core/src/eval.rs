use crate::mission::ClearConditions;
use crate::sim::SimSummary;

#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    pub cleared: bool,
    pub budget_ok: bool,
    pub p95_ok: bool,
    pub availability_ok: bool,
    /// `require_empty_queues` のとき、処理機会の後の滞留が基準未満か（要求なしなら常に true）。
    /// 「キューが空」ではない——直近 tick の投入は必ず残る（docs/19 §10）
    pub queues_ok: bool,
    /// `require_db_path` のとき、捌いた要求がすべて DB を経由したか（要求なしなら常に true・docs/49 §4）。
    ///
    /// 数値ではなく構造の条件。物理は盤面が決めるので DB を繋がなくても数値が出る——作者の教材意図を
    /// ここで受け止める（docs/49 §4 案A）。無いと M1/M2/M5 が DB なしでクリアできる。
    pub db_path_ok: bool,
    /// 0=未クリア、1〜3=クリア（変更回数が par 以下なら3）
    pub stars: u8,
}

/// クリア判定とスコア。
/// 変更回数 = 初期構成からの構成変更の合計（ノード追加・削除・インスタンスタイプ変更・SG門の開閉
/// ＋プレイヤーが手動で行った接続・切断。docs/07 §5）。
/// 数えない: 作者定義の初期edges / ドラッグ移動（見た目のみ）。
/// カウントはゲーム側の責務で、ここには結果だけを渡す。
pub fn evaluate(
    summary: &SimSummary,
    clear: &ClearConditions,
    par_changes: u32,
    change_count: u32,
) -> Evaluation {
    let budget_ok = summary.total_cost_usd <= clear.budget_usd;
    let p95_ok = summary.p95_ms <= clear.p95_ms;
    let availability_ok = summary.availability_pct >= clear.availability_pct;
    // `backlog_settled` を見る——`backlog_total` には直近 tick の投入が必ず含まれ、流入が続く限り
    // 0 にならない（docs/19 §10「2つ目の循環」）。total を見ると達成不能になる
    let queues_ok = !clear.require_empty_queues || summary.backlog_settled < 100.0;
    // 1件でも DB を経由せずに捌いていたら未達（docs/49 §4）。構造の条件なのでしきい値を置かない。
    // `<= 0.0` で見るのは NaN を達成扱いにしないため（`!(NaN > 0.0)` は true）——
    // 壊れているのに★を出すより、達成させないほうが安全
    let db_path_ok = !clear.require_db_path || summary.served_without_db_path <= 0.0;
    let cleared = budget_ok && p95_ok && availability_ok && queues_ok && db_path_ok;
    let stars = if !cleared {
        0
    } else if change_count <= par_changes {
        3
    } else if change_count <= par_changes * 2 {
        2
    } else {
        1
    };
    Evaluation {
        cleared,
        budget_ok,
        p95_ok,
        availability_ok,
        queues_ok,
        db_path_ok,
        stars,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(cost: f64, p95: f64, avail: f64) -> SimSummary {
        SimSummary {
            total_requests: 1000.0,
            served_requests: avail * 10.0,
            // **DB を経由せずに捌いた量は 0**（既定は「全部 DB を通った」）。
            // 構造条件を見る試験だけがここを動かす
            served_without_db_path: 0.0,
            blocked_requests: 0.0,
            throttled_requests: 0.0,
            backlog_total: 0.0,
            backlog_settled: 0.0,
            availability_pct: avail,
            p95_ms: p95,
            total_cost_usd: cost,
            // 判定は総額しか見ない（内訳は表示用）ので、ここは空で十分
            cost_breakdown: Vec::new(),
            node_costs: Vec::new(),
        }
    }

    fn clear() -> ClearConditions {
        ClearConditions {
            budget_usd: 50.0,
            p95_ms: 250.0,
            availability_pct: 99.0,
            require_empty_queues: false,
            require_db_path: false,
        }
    }

    #[test]
    fn all_conditions_must_hold() {
        let c = clear();
        assert!(evaluate(&summary(40.0, 200.0, 99.5), &c, 3, 3).cleared);
        assert!(
            !evaluate(&summary(60.0, 200.0, 99.5), &c, 3, 3).cleared,
            "budget"
        );
        assert!(
            !evaluate(&summary(40.0, 300.0, 99.5), &c, 3, 3).cleared,
            "p95"
        );
        assert!(
            !evaluate(&summary(40.0, 200.0, 98.0), &c, 3, 3).cleared,
            "availability"
        );
    }

    #[test]
    fn empty_queue_requirement() {
        let mut c = clear();
        c.require_empty_queues = true;
        let mut s = summary(40.0, 200.0, 99.5);
        s.backlog_total = 5000.0;
        s.backlog_settled = 5000.0;
        let ev = evaluate(&s, &c, 3, 3);
        assert!(!ev.cleared);
        assert!(!ev.queues_ok);
        s.backlog_total = 10.0;
        s.backlog_settled = 10.0;
        assert!(evaluate(&s, &c, 3, 3).cleared);

        // キューが空でなくても達成できる——直近 tick の投入は数えない（docs/19 §10）
        s.backlog_total = 5000.0;
        s.backlog_settled = 10.0;
        let ev = evaluate(&s, &c, 3, 3);
        assert!(
            ev.queues_ok,
            "処理機会の後の滞留は解消しているのにNGになった"
        );
        assert!(ev.cleared);
    }

    /// DB へ到達する経路の要求は、数値では代われない（docs/49 §4 案A）——DB を繋がなくても
    /// 可用性・P95・予算は満点で出る。
    ///
    /// わざと壊して落ちることを見る: `db_path_ok` を `cleared` の `&&` から外す。
    #[test]
    fn a_run_that_never_touched_a_database_does_not_clear() {
        let mut c = clear();
        c.require_db_path = true;
        // 数値は満点
        let mut s = summary(40.0, 200.0, 99.5);
        assert!(
            evaluate(&s, &c, 3, 3).cleared,
            "前提: DB を経由して捌けていれば達成する"
        );

        s.served_without_db_path = 1.0;
        let ev = evaluate(&s, &c, 3, 3);
        assert!(!ev.db_path_ok, "DB を経由しない処理が在るのに ok になった");
        assert!(
            !ev.cleared,
            "⚠️ **数値がすべて基準内でもクリアさせない**——\
             **これが無いと M1/M2/M5 は DB なしでクリアできる**（実質難度変更）"
        );
        assert_eq!(ev.stars, 0);
        // 他の条件は巻き添えにしない——未達の理由が読めなくなる
        assert!(ev.budget_ok && ev.p95_ok && ev.availability_ok && ev.queues_ok);

        // 要求していないミッションは何も変わらない
        c.require_db_path = false;
        assert!(evaluate(&s, &c, 3, 3).cleared);
    }

    #[test]
    fn stars_by_change_count() {
        let c = clear();
        let s = summary(40.0, 200.0, 99.5);
        assert_eq!(evaluate(&s, &c, 3, 2).stars, 3);
        assert_eq!(evaluate(&s, &c, 3, 3).stars, 3);
        assert_eq!(evaluate(&s, &c, 3, 5).stars, 2);
        assert_eq!(evaluate(&s, &c, 3, 7).stars, 1);
        assert_eq!(evaluate(&summary(99.0, 200.0, 99.5), &c, 3, 1).stars, 0);
    }
}
