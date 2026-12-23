//! `Timeout` は「`duration` の上限」ではなく「失敗」（docs/22 §4.1）。
//!
//! 実物はタイムアウトした呼び出しを短縮して成功させない。
//! `min` は枠を握る時間を頭打ちにするためだけで、成功したかは `timed_out` が決める。

use sim_core::catalog::{Catalog, ServiceRef};
use sim_core::{Graph, Mission, Simulation};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn mission(rps: f64) -> Mission {
    Mission::from_ron(&format!(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: {rps})],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#
    ))
    .expect("ミッションが読める")
}

/// ALB → Lambda を1本引いた盤面で1tick回す。
fn run(timeout_sec: Option<f64>, provisioned: Option<u32>, rps: f64) -> sim_core::TickReport {
    let mut g = Graph::new();
    let a = g.add_node(ServiceRef::new("alb", "default"));
    let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
    g.connect(a, l);
    g.set_timeout_sec(l, timeout_sec);
    g.set_provisioned_concurrency(l, provisioned);
    Simulation::new(mission(rps), catalog(), g).tick()
}

/// 超えたら失敗——短縮して成功にはならない（docs/22 §4.1）。
#[test]
fn a_call_that_exceeds_the_timeout_fails_instead_of_being_shortened() {
    // 実行時間45ms。Timeout 0.01秒（10ms）なら全部失敗する
    let r = run(Some(0.01), None, 100.0);
    assert!(r.timed_out_rps > 0.0, "タイムアウトが観測されていない");
    assert!(
        (r.timed_out_rps - r.demand_rps).abs() < 1e-6,
        "全部失敗するはずが {} しか失敗していない（需要 {}）",
        r.timed_out_rps,
        r.demand_rps
    );
    // 成功していない——短縮して成功にしていたら served が立つ
    assert_eq!(
        r.served_rps, 0.0,
        "タイムアウトしたのに成功扱いになっている"
    );

    // ウォームでも実行時間そのものが超えていれば失敗する——
    // コールドスタートが無くても `Timeout` は効く（追加レイテンシ頼みにしない）
    let warm = run(Some(0.01), Some(50), 100.0);
    assert!(
        (warm.timed_out_rps - warm.demand_rps).abs() < 1e-6,
        "ウォームな呼び出しが Timeout を超えているのに失敗していない: {}",
        warm.timed_out_rps
    );
    assert_eq!(warm.served_rps, 0.0, "ウォームだからと成功扱いにしている");
}

/// 収まっていれば失敗しない。
#[test]
fn a_call_within_the_timeout_succeeds() {
    let r = run(Some(30.0), None, 100.0);
    assert_eq!(r.timed_out_rps, 0.0, "収まっているのに失敗している");
    assert!((r.served_rps - r.demand_rps).abs() < 1e-6);
}

/// `Timeout` 未設定なら失敗しない（上限なし）。
#[test]
fn without_a_timeout_nothing_times_out() {
    let r = run(None, None, 100.0);
    assert_eq!(r.timed_out_rps, 0.0);
}

/// `min` に通すのは `execution_duration`（追加レイテンシを含まない）——受入6。
///
/// 追加レイテンシを含んだ時間を `min` に通すとそれがスロット需要へ入り、
/// docs/21 の「コールドスタートは並行実行の計算に入れない」と両立しない。
#[test]
fn the_cold_start_latency_never_enters_the_slot_demand() {
    // Provisioned の有無でコールドスタートを踏むかどうかが変わる。
    // それでも `in_flight`（スロット需要）は動いてはいけない
    let cold = run(Some(30.0), None, 100.0);
    let warm = run(Some(30.0), Some(50), 100.0);
    let slots = |r: &sim_core::TickReport| {
        r.node_stats
            .iter()
            .map(|s| s.in_flight)
            .fold(0.0f64, f64::max)
    };
    assert!(slots(&cold) > 0.0, "前提: スロットが出ていない");
    assert_eq!(
        slots(&cold),
        slots(&warm),
        "コールドスタートの有無でスロット需要が変わった（判定用の時間が枠へ入っている）"
    );
    // 絶対値で固定する——`実行時間45ms` だけで決まること。
    // `min` へ判定用の時間（45ms + コールドスタート250ms）を通すと、ここが約6.5倍になる
    let expected = cold.demand_rps * 0.045;
    assert!(
        (slots(&cold) - expected).abs() < 1e-6,
        "スロット需要が「到着 × 実行時間」になっていない: {} 期待={expected}（判定用の時間が混ざっていないか）",
        slots(&cold)
    );
}

/// 枠を握る時間は `Timeout` で頭打ち（docs/22 §4.1）。
///
/// `min` は「失敗する呼び出しが `Timeout` で解放する」を表すためだけに使う。
#[test]
fn the_slot_is_held_only_up_to_the_timeout() {
    let slots = |timeout: Option<f64>| {
        run(timeout, None, 100.0)
            .node_stats
            .iter()
            .map(|s| s.in_flight)
            .fold(0.0f64, f64::max)
    };
    // 実行時間45ms。Timeout 10ms なら 100rps × 0.01秒 = 1スロット
    let capped = slots(Some(0.01));
    let full = slots(None);
    assert!(
        capped < full,
        "Timeout で頭打ちになっていない: {capped} vs {full}"
    );
    assert!(
        (capped - 100.0 * 0.01).abs() < 0.1,
        "枠を握る時間が min(実行時間, Timeout) になっていない: {capped}"
    );
}

/// 追加レイテンシは判定にだけ効く——ウォームは通り、溢れたぶんだけ失敗する。
#[test]
fn only_the_cold_invocations_time_out_when_the_penalty_pushes_them_over() {
    // 実行時間45ms・コールドスタート250ms。Timeout 0.1秒 なら
    // ウォーム（45ms）は通り、オンデマンド（295ms）は超える
    let all_cold = run(Some(0.1), None, 100.0);
    assert!(
        (all_cold.timed_out_rps - all_cold.demand_rps).abs() < 1e-6,
        "全部オンデマンドなら全部失敗するはず: {}",
        all_cold.timed_out_rps
    );
    // Provisioned で全部ウォームにすると失敗しない
    let all_warm = run(Some(0.1), Some(50), 100.0);
    assert_eq!(
        all_warm.timed_out_rps, 0.0,
        "ウォームな呼び出しにコールドスタートを乗せている"
    );
}

/// `timed_out` は `throttled` とも `dropped` とも別の箱（docs/22 §4.1）。
#[test]
fn timed_out_is_not_mixed_with_throttled_or_dropped() {
    let r = run(Some(0.01), None, 100.0);
    assert!(r.timed_out_rps > 0.0);
    // 枠（既定1000）には当たっていない
    assert!(
        r.throttled_rps.abs() < 1e-9,
        "タイムアウトを throttled に混ぜている: {}",
        r.throttled_rps
    );
    // `dropped_rps` は `demand - served` の残差なので、定義は変えない
    assert!(
        (r.dropped_rps - (r.demand_rps - r.served_rps)).abs() < 1e-9,
        "dropped_rps の定義が変わっている"
    );
    // ノード別にも出る（警報が「どの関数か」を言える）
    assert!(
        r.node_stats.iter().any(|s| s.timed_out_rps > 0.0),
        "ノード別の観測に出ていない"
    );
}

/// 保存則: `admitted = served + timed_out`（この盤面では他の失敗が無い）。
#[test]
fn admitted_splits_into_served_and_timed_out() {
    // 実行時間45ms・Timeout 46ms → ウォームは通るが、コールドスタート込みでは超える。
    // Provisioned を半分だけ当てて、通るぶんと失敗するぶんが混ざる状態を作る
    let r = run(Some(0.046), Some(2), 100.0);
    let admitted = r.demand_rps; // 枠にも容量にも当たっていない
    assert!(
        (admitted - (r.served_rps + r.timed_out_rps)).abs() < 1e-6,
        "admitted({admitted}) ≠ served({}) + timed_out({})",
        r.served_rps,
        r.timed_out_rps
    );
}

/// `/tmp` の超過ぶんだけ課金される（docs/22 §2.3・手順2）。
#[test]
fn only_the_ephemeral_storage_above_the_free_tier_is_billed() {
    let cost = |mb: Option<u32>| {
        let mut g = Graph::new();
        let a = g.add_node(ServiceRef::new("alb", "default"));
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(a, l);
        g.set_ephemeral_storage_mb(l, mb);
        Simulation::new(mission(100.0), catalog(), g).tick()
    };
    let base = cost(None).cost_usd_total;
    // 512MBまでは無料
    assert_eq!(
        cost(Some(512)).cost_usd_total,
        base,
        "512MB（無料ぶん）で課金されている"
    );
    let big = cost(Some(2048));
    assert!(
        big.cost_usd_total > base,
        "512MB超なのに課金されていない: {} vs {base}",
        big.cost_usd_total
    );
    assert!(
        big.cost_breakdown
            .iter()
            .any(|l| l.component_id == "ephemeral-storage"),
        "明細に出ていない: {:?}",
        big.cost_breakdown
    );
}
