//! 左パネル OBSERVED の文言（docs/30 §2.1）。
//!
//! - 文言を作るのはここだけ。egui の中で組み立てると起動しないと確かめられないので、純関数にする。
//! - 縦に伸ばさない。左パネルは 320pt 固定で、伸びると下が画面外へ消える。値を増やすときは
//!   行を増やさず、既にある行へ畳む。
//! - 「いま」と「通算」を混ぜない。同じ行に出すが書き分ける（`p95 120ms（いま 340ms）`）:
//!
//! | | |
//! |---|---|
//! | `p95_ms`（`SimSummary`） | 通算。クリア条件の判定に使う |
//! | `latency_ms`（`TickReport`） | いまの tick だけ。遅くなった瞬間が読める |

use sim_core::{Graph, NodeId, NodeStat, SimSummary, TickReport};

/// 画面に出す値だけを取り出した形（docs/30 §2.1）。
///
/// `SimSummary` / `TickReport` を直に受けない——受けると、シムを走らせないと文言を試せない。
/// 変換はここ1か所（`Observed::of`）で、文言を作る側は数だけを見る。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Observed {
    pub avail_pct: f64,
    pub served: f64,
    pub total: f64,
    pub throttled: f64,
    /// 通算の p95
    pub p95_ms: f64,
    /// いまの tick だけ。走っていなければ `None`
    pub latency_ms: Option<f64>,
    pub backlog_total: f64,
    /// 直近 tick の投入を除いたぶん
    pub backlog_settled: f64,
}

impl Observed {
    /// シムの結果から取り出す。変換はここだけ。
    pub fn of(sum: &SimSummary, now: Option<&TickReport>) -> Self {
        Self {
            avail_pct: sum.availability_pct,
            served: sum.served_requests,
            total: sum.total_requests,
            throttled: sum.throttled_requests,
            p95_ms: sum.p95_ms,
            latency_ms: now.map(|t| t.latency_ms),
            backlog_total: now.map(|t| t.backlog_total).unwrap_or(0.0),
            backlog_settled: now.map(|t| t.backlog_settled).unwrap_or(0.0),
        }
    }
}

/// 左パネルの幅（`ui/hud.rs` の `exact_size` と同じ値）。
///
/// 向こうの値を直に読めないので書き写している。変えるときは両方直すこと
/// （試験がこの値で切れないことを見る）。
#[cfg(test)]
const PANEL_WIDTH: f32 = 320.0;

/// 可用性の行（docs/30 §2.1）。
///
/// `throttled` は分子・分母に足さない——`served`/`total` とは別の数え方で、足すと二重に数える。
/// 添えるだけにする。
pub fn availability_line(o: &Observed, need_pct: f64) -> String {
    // 件数に小数を出さない（`f64` だが意味は件数）。
    //
    // 分子と分母を並べると、100万件を超えたとき 320pt を超える。並べる目的は「何件落ちたか」なので、
    // 落ちた件数（差）だけを出す
    let lost = (o.total - o.served).max(0.0);
    // 日本語は1文字が ASCII 2つぶんの幅なので、言い換えるたびに幅が動く（`（99.9%以上）` は収まらなかった）
    let mut s = format!(
        "可用性 {:.2}%（{:.1}%以上）失敗 {}",
        o.avail_pct,
        need_pct,
        count(lost)
    );
    // 0 のときは書かない——常に「拒否 0」が出ると、本当に出たときに気付けない
    if o.throttled >= 0.5 {
        s.push_str(&format!(" 拒否 {}", count(o.throttled)));
    }
    s
}

/// 件数を短く。桁は落とさず区切りだけ入れる——`1.2M` のような丸めは
/// 「何件落ちたか」を知る目的と衝突する。
pub fn count(v: f64) -> String {
    let n = v.max(0.0).round() as u64;
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// 毎秒の量などを字にする。桁区切りを入れ、小さい量を 0 に丸めない——`0.4` が「0」と出ると、
/// 設定した値が効いていないように見える。
pub fn quantity(v: f64) -> String {
    if !v.is_finite() {
        return "-".into();
    }
    let tenths = (v.max(0.0) * 10.0).round();
    if tenths == 0.0 && v > 0.0 {
        return "0.1未満".into();
    }
    let whole = count((tenths / 10.0).floor());
    match tenths % 10.0 {
        0.0 => whole,
        d => format!("{whole}.{d}"),
    }
}

/// レイテンシの行。通算（p95）といま（`latency_ms`）を書き分ける。
pub fn latency_line(o: &Observed, need_ms: f64) -> String {
    let mut s = format!("p95 {:.0}ms（{:.0}ms 以下が必要）", o.p95_ms, need_ms);
    if let Some(now) = o.latency_ms {
        // 「いま」と明記する——数字を2つ並べるだけだと、どちらが通算か分からない
        s.push_str(&format!(" · いま {now:.0}ms"));
    }
    s
}

/// いま気になっている建物の総覧（純関数・docs/50 §4.2.4 判断11）。
///
/// 利用率を読むには盤面の色から1つずつクリックするしか無く、地域を跨ぐ総覧も無かった（docs/49 §10.1）。
///
/// - 全件は出さない（利用者指定）——左パネルへ常設すると情報量をまた増やす。上位3件だけ出し、
///   詳細は右パネルに残す（総覧は入口であって置き換えではない）。
/// - 並べる優先は 容量ごえ → 詰まり → 高負荷。
/// - 「変化中」は入れていない——`SimRes` は直近1つの tick しか持たず、変化を知る手立てが無い。
/// - 地域で絞らない——跨ぐ総覧が要る、というのがそもそもの困り方。
pub fn busiest(stats: &[NodeStat], graph: &Graph, take: usize) -> Vec<(NodeId, String, String)> {
    // 順位はここの整列で決める。画面側で並べ替えない
    let mut ranked: Vec<&NodeStat> = stats
        .iter()
        // 盤面から消えたものは出さない——名前が引けず、押しても居ない
        .filter(|s| graph.node(s.id).is_some())
        // 静かなものは出さない（「気になっている」総覧）
        .filter(|s| s.overloaded || s.queue_len > 0.5 || s.utilization > 0.0)
        .collect();
    ranked.sort_by(|a, b| {
        // 容量ごえが最優先（次に詰まり、最後に負荷の高い順）。
        // `!(x > 0.5)` と書かない（clippy）。NaN は「詰まっていない」側（`> 0.5` が偽）
        let key = |s: &NodeStat| {
            (
                u8::from(!s.overloaded),
                if s.queue_len > 0.5 { 0u8 } else { 1 },
            )
        };
        key(a)
            .cmp(&key(b))
            .then(b.queue_len.total_cmp(&a.queue_len))
            .then(b.utilization.total_cmp(&a.utilization))
            // 同点は id 順——並びが tick ごとに揺れない
            .then(a.id.0.cmp(&b.id.0))
    });
    ranked
        .into_iter()
        .take(take)
        .map(|s| {
            let name = graph
                .node(s.id)
                .map(|n| format!("{} {}", n.service.service, n.service.variant))
                .unwrap_or_else(|| format!("node{}", s.id.0));
            // 桁の規則は利用率の純関数1本（docs/50 §4.2 判断3）
            let mut detail = crate::play::ui::inspector::load_text(s.utilization);
            if s.queue_len > 0.5 {
                detail.push_str(&format!(" · 処理待ち {}件", count(s.queue_len)));
            }
            (s.id, name, detail)
        })
        .collect()
}

/// 基準を出さない可用性の行（サンドボックス用・docs/50 §4.4 A-8）。
///
/// サンドボックスは達成条件を持たない——`99.9% 以上が必要` を出すと、在りもしない条件に見える。
pub fn availability_only(o: &Observed) -> String {
    let lost = (o.total - o.served).max(0.0);
    let mut s = format!("可用性 {:.2}% 失敗 {}", o.avail_pct, count(lost));
    if o.throttled >= 0.5 {
        s.push_str(&format!(" 拒否 {}", count(o.throttled)));
    }
    s
}

/// 基準を出さないレイテンシの行（サンドボックス用）。
pub fn latency_only(o: &Observed) -> String {
    let mut s = format!("p95 {:.0}ms", o.p95_ms);
    if let Some(now) = o.latency_ms {
        s.push_str(&format!(" · いま {now:.0}ms"));
    }
    s
}

/// 料金の行（ミッション用）。使った額と予算を並べる——終わったときの見込みとは別の行に出す。
pub fn cost_line(spent: f64, budget: f64) -> String {
    format!("料金 累計 ${spent:.2} ／ 予算 ${budget:.2}")
}

/// 滞留の行。`backlog_total` と `backlog_settled` を分ける——前者は直近 tick の投入も含むので、
/// 常に1 tick ぶん多い。
///
/// 0 のときは行ごと出さない（`None`）——キューの無い構成で毎回「処理待ち 0件」が出ると、読む行が増える。
pub fn backlog_line(o: &Observed) -> Option<String> {
    if o.backlog_total < 0.5 && o.backlog_settled < 0.5 {
        return None;
    }
    Some(format!(
        "処理待ち {}件（直近の受付を除く {}件）",
        count(o.backlog_total),
        count(o.backlog_settled)
    ))
}

/// 未観測のときの行（docs/30 §3.1）。0 や 100% を出さない——走っていないのに走った顔をする。
pub fn not_observed_line(label: &str, need: &str, why: &str) -> String {
    // `need` と理由を並べると 320pt を超えるので短く。数字が無い理由こそ読みたいので理由を優先する
    format!("{label} {need}（{why}）")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(avail: f64, served: f64, total: f64, throttled: f64, p95: f64) -> Observed {
        Observed {
            avail_pct: avail,
            served,
            total,
            throttled,
            p95_ms: p95,
            ..Default::default()
        }
    }

    /// 左パネルの幅（320pt）で切れない。見積りは実測より広く取る——広く見ておけば実際に切れない。
    #[test]
    fn every_line_fits_the_panel() {
        let o = Observed {
            latency_ms: Some(1234.0),
            backlog_total: 98_765.0,
            backlog_settled: 12_345.0,
            ..observed(99.23, 1_204_567.0, 1_214_890.0, 3_210.0, 340.0)
        };
        let lines = [
            availability_line(&o, 99.9),
            latency_line(&o, 500.0),
            backlog_line(&o).expect("滞留の行が出ない"),
            not_observed_line("可用性", "99.9%以上", "設定の誤りで走っていません"),
            // サンドボックス用の2本も同じ幅に収める（docs/50 §4.4 A-8）
            availability_only(&o),
            latency_only(&o),
        ];
        for l in lines {
            let w =
                crate::play::ui::theme::wide_guess(&l, crate::play::ui::theme::PANEL_HALF_WIDTH_PX);
            assert!(
                w <= PANEL_WIDTH,
                "左パネル（{PANEL_WIDTH}pt）で切れる（{w}pt）: {l}"
            );
        }
    }

    /// `throttled` を分子・分母に足さない——別の数え方なので二重に数える。
    #[test]
    fn throttled_is_not_counted_into_the_ratio() {
        let o = observed(99.0, 990.0, 1000.0, 7.0, 100.0);
        let line = availability_line(&o, 99.0);
        // 落ちた件数（1000 - 990）が出る
        assert!(line.contains("失敗 10"), "落ちた件数が出ていない: {line}");
        assert!(line.contains("拒否 7"), "throttled が出ていない: {line}");
    }

    /// 0 のときは書かない——常に出ると目が滑り、本当に出たとき気付けない。
    #[test]
    fn a_zero_throttle_is_not_written() {
        let o = observed(100.0, 1000.0, 1000.0, 0.0, 10.0);
        assert!(!availability_line(&o, 99.0).contains("拒否"));
    }

    /// 通算といまを混同しない（docs/30 §2.1）。
    #[test]
    fn the_current_latency_is_labelled_apart_from_p95() {
        let o = Observed {
            latency_ms: Some(340.0),
            ..observed(99.0, 990.0, 1000.0, 0.0, 120.0)
        };
        let line = latency_line(&o, 500.0);
        assert!(line.contains("p95 120ms"), "通算が出ていない: {line}");
        assert!(line.contains("いま 340ms"), "いまの値が出ていない: {line}");
        // 走っていないなら「いま」は出ない
        let stopped = Observed {
            latency_ms: None,
            ..o
        };
        assert!(!latency_line(&stopped, 500.0).contains("いま"));
    }

    /// `backlog_total` と `backlog_settled` を分ける——前者は直近 tick の投入も含むので常に多い。
    #[test]
    fn the_backlog_line_separates_settled_from_just_pushed() {
        let o = Observed {
            backlog_total: 100.0,
            backlog_settled: 40.0,
            ..Default::default()
        };
        let line = backlog_line(&o).expect("出ない");
        assert!(line.contains("100") && line.contains("40"), "{line}");
        // どちらも0なら行ごと出さない
        assert_eq!(backlog_line(&Observed::default()), None);
    }

    /// 順序とラベルが一定——値が変わっても並びは変わらない。
    #[test]
    fn the_order_and_labels_do_not_change_with_the_values() {
        let a = availability_line(&observed(50.0, 5.0, 10.0, 1.0, 0.0), 99.0);
        let b = availability_line(&observed(99.99, 999_999.0, 1_000_000.0, 0.0, 0.0), 99.0);
        let head = |s: &str| s.split_whitespace().next().unwrap().to_string();
        assert_eq!(head(&a), head(&b));
        // 「必要な水準を括弧で添える」形（`（…%以上）`）が変わらないこと
        assert!(a.contains("%以上）") && b.contains("%以上）"), "{a} / {b}");
    }
}
