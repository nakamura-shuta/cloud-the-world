//! S3 を終端から発火源にする（docs/41 §5-1・B 案）。
//!
//! 固定するのは5つ:
//!
//! 1. 発火する——S3 に届いた量が下流の負荷になる
//! 2. 発火量 = 到達して処理された量 × `calls_per_request`
//! 3. 入口のレイテンシにも可用性にも乗らない——これが破れたら画面が嘘を言う
//!    （docs/41 §4.3）。書いた人は待っていない
//! 4. 門が閉じた先には届かない——ただし `blocked`（可用性）には入れない
//! 5. 発火の辺が無ければ1ビットも変わらない（既存の盤面への影響が無いことの根拠）

use sim_core::catalog::{Catalog, ServiceRef};
use sim_core::{Graph, Mission, NodeId, Simulation, TickReport, TrafficSource};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 需要カーブ0のミッション（入口だけの盤面にする）。
fn mission() -> Mission {
    Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める")
}

fn s3() -> ServiceRef {
    ServiceRef::new("s3", "standard")
}
fn sqs() -> ServiceRef {
    ServiceRef::new("sqs", "standard")
}
fn lambda() -> ServiceRef {
    ServiceRef::new("lambda", "mem-128")
}
fn rds() -> ServiceRef {
    ServiceRef::new("rds", "db.t3.small")
}

/// DB を要求するかの引数は無い（docs/49 §4）——発火の段はミッションの宣言を見ない。
fn tick(graph: Graph) -> TickReport {
    Simulation::new(mission(), catalog(), graph).tick()
}

fn spec(calls: f64) -> sim_core::EdgeSpec {
    sim_core::EdgeSpec {
        calls_per_request: calls,
        workload: None,
    }
}

fn flow(r: &TickReport, from: NodeId, to: NodeId) -> f64 {
    r.edge_flows
        .iter()
        .filter(|(f, t, _)| *f == from && *t == to)
        .map(|(_, _, v)| *v)
        .sum()
}

// =============================================================================
// 本命1・2: 発火する／量は到達量 × calls_per_request
// =============================================================================

/// S3 に届いた量が SQS へ積まれる（docs/41 §5-1）。
#[test]
fn what_lands_in_storage_piles_up_in_the_queue() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let q = g.add_node(sqs());
    g.connect(s, q);
    g.set_traffic(s, Some(TrafficSource { rps: 50.0 }));

    let r = tick(g);
    // 50rps × 60秒 = 3000件/分
    assert!(
        (r.backlog_total - 3000.0).abs() < 1e-6,
        "発火していない（backlog {}）",
        r.backlog_total
    );
    assert!((flow(&r, s, q) - 50.0).abs() < 1e-9, "{:?}", r.edge_flows);
}

/// 発火の係数は辺が持つ（`EdgeSpec::calls_per_request`）。
///
/// 既定は 1.0（到達1回につき1回）。`docs/07 §11.4` を DB 以外の辺へ広げたもの。
#[test]
fn the_fire_rate_comes_from_the_edge() {
    let each = |calls: f64| {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let q = g.add_node(sqs());
        g.connect(s, q);
        g.set_edge_spec(s, q, spec(calls));
        g.set_traffic(s, Some(TrafficSource { rps: 10.0 }));
        tick(g).backlog_total
    };
    assert!((each(1.0) - 600.0).abs() < 1e-6, "既定が 1.0 でない");
    // 1オブジェクトで3つの通知（種別ぶん複数飛ぶ構成の近似）
    assert!((each(3.0) - 1800.0).abs() < 1e-6);
    // 端数も落とさない
    assert!((each(0.5) - 300.0).abs() < 1e-6);
}

/// 辺ごとに独立して発火する——分けるのではなく生まれるので、2つ足しても片方が減らない。
#[test]
fn each_outgoing_edge_fires_on_its_own() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let q1 = g.add_node(sqs());
    let q2 = g.add_node(sqs());
    g.connect(s, q1);
    g.connect(s, q2);
    g.set_traffic(s, Some(TrafficSource { rps: 10.0 }));

    let r = tick(g);
    assert!((flow(&r, s, q1) - 10.0).abs() < 1e-9, "{:?}", r.edge_flows);
    assert!((flow(&r, s, q2) - 10.0).abs() < 1e-9, "{:?}", r.edge_flows);
    // 両方に 600 件ずつ
    assert!(
        (r.backlog_total - 1200.0).abs() < 1e-6,
        "{}",
        r.backlog_total
    );
}

// =============================================================================
// 本命3: 入口のレイテンシにも可用性にも乗らない
// =============================================================================

/// 書いた人は待っていないので、発火の辺を足しても
/// レイテンシ・可用性・要求量は1ビットも動かない（破れたら画面が嘘を言う・docs/41 §4.3）。
#[test]
fn firing_does_not_touch_latency_or_availability() {
    let build = |fire: bool| {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let q = g.add_node(sqs());
        let l = g.add_node(lambda());
        g.connect(q, l);
        if fire {
            g.connect(s, q);
        }
        g.set_traffic(s, Some(TrafficSource { rps: 50.0 }));
        tick(g)
    };
    let (without, with) = (build(false), build(true));

    assert_eq!(
        without.latency_ms, with.latency_ms,
        "⚠️ **発火が入口のレイテンシに乗った**"
    );
    assert_eq!(without.served_rps, with.served_rps, "⚠️ **可用性が動いた**");
    assert_eq!(without.blocked_rps, with.blocked_rps);
    assert_eq!(without.dropped_rps, with.dropped_rps);
    assert_eq!(without.requested_rps, with.requested_rps);
    // 動くのは滞留だけ（前提が崩れていないことの確認）
    assert!(
        with.backlog_total > without.backlog_total,
        "そもそも発火していない"
    );
}

// =============================================================================
// 本命4: 門が閉じた先には届かない
// =============================================================================

/// 届かないが `blocked` には入れない——同期の要求は1つも失敗していない。
///
/// 黙って消さないので、線としては出す（`blocked_flows`）。
#[test]
fn a_closed_gate_stops_the_event_without_failing_a_request() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let q = g.add_node(sqs());
    g.connect(s, q);
    g.set_gate(q, false);
    g.set_traffic(s, Some(TrafficSource { rps: 50.0 }));

    let r = tick(g);
    assert_eq!(r.backlog_total, 0.0, "閉じた門へ積んだ");
    assert_eq!(r.blocked_rps, 0.0, "⚠️ **可用性を巻き添えにした**");
    assert!(
        r.blocked_flows
            .iter()
            .any(|(f, t, v)| *f == s && *t == q && (*v - 50.0).abs() < 1e-9),
        "黙って消した: {:?}",
        r.blocked_flows
    );
}

// =============================================================================
// 本命5: 発火の辺が無ければ1ビットも変わらない
// =============================================================================

/// 既存の盤面に影響が無いことの根拠——S3 を置いても、発火の辺を引かなければ何も起きない
/// （辺は自動では張られない・docs/47）。
#[test]
fn storage_without_an_event_edge_changes_nothing() {
    let build = |with_queue: bool| {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        if with_queue {
            // 繋がない Queue が同じ盤面に居るだけ
            g.add_node(sqs());
        }
        g.set_traffic(s, Some(TrafficSource { rps: 50.0 }));
        tick(g)
    };
    let (alone, with_idle_queue) = (build(false), build(true));
    assert_eq!(alone.served_rps, with_idle_queue.served_rps);
    assert_eq!(alone.latency_ms, with_idle_queue.latency_ms);
    assert_eq!(with_idle_queue.backlog_total, 0.0, "繋いでいないのに積んだ");
}

// =============================================================================
// S3 → Lambda（キューを挟まない直の発火）
// =============================================================================

/// 受付は①〜④の1本を通る（docs/19 §10）——その場で処理すると未予約プールの取り合いに参加しない。
#[test]
fn storage_can_fire_a_function_directly() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let l = g.add_node(lambda());
    let d = g.add_node(rds());
    g.connect(s, l);
    g.connect(l, d);
    g.set_traffic(s, Some(TrafficSource { rps: 20.0 }));

    let r = tick(g);
    assert!((flow(&r, s, l) - 20.0).abs() < 1e-6, "{:?}", r.edge_flows);
    // 下流の DB へも流れる（実行されている証拠）
    assert!(flow(&r, l, d) > 0.0, "実行されていない: {:?}", r.edge_flows);
    // 可用性には数えない（書いた人は待っていない）
    assert_eq!(r.served_rps, 20.0, "S3 自身の処理だけが served のはず");
}

/// 枠で弾かれた実行は流れない——④配り戻しの結果を読んでいることの確認。
///
/// 保存則で見る——`発火量 = 流れた量 + 弾かれた量`。「5000 より小さい」では、S3 の容量で
/// 先に切れるので受付を素通しにしても通ってしまう。
#[test]
fn a_throttled_function_does_not_run_what_it_could_not_admit() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let l = g.add_node(lambda());
    g.connect(s, l);
    // 枠を1つに絞る——ほとんどが弾かれる
    g.set_reserved_concurrency(l, Some(1));
    g.set_traffic(s, Some(TrafficSource { rps: 5000.0 }));

    let r = tick(g);
    assert!(r.throttled_rps > 0.0, "そもそも弾かれていない");
    // 係数は既定 1.0 なので 発火量 = S3 が処理した量
    let fired = r.served_rps;
    let ran = flow(&r, s, l);
    assert!(
        (fired - (ran + r.throttled_rps)).abs() < 1e-6,
        "⚠️ **弾いたぶんまで流した**（発火 {fired} ≠ 流れた {ran} + 弾かれた {}）",
        r.throttled_rps
    );
    assert!(ran < fired, "1つも弾かれずに流れている");
}

// =============================================================================
// 発火で呼ばれた関数も、通常経路と同じ実行規則
// =============================================================================

/// `S3 → Lambda → SQS` が SQS に届く。
///
/// 通常経路（LB → Lambda → SQS）と同じく投入する——しないと「Lambda は動いたのに
/// メッセージが消える」という嘘になる。
#[test]
fn a_fired_function_still_enqueues_downstream() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let l = g.add_node(lambda());
    let q = g.add_node(sqs());
    g.connect(s, l);
    g.connect(l, q);
    g.set_traffic(s, Some(TrafficSource { rps: 20.0 }));

    let r = tick(g);
    assert!(
        flow(&r, l, q) > 0.0,
        "SQS へ届いていない: {:?}",
        r.edge_flows
    );
    assert!(r.backlog_total > 0.0, "積まれていない: {}", r.backlog_total);
}

/// 閉じたキューでも `blocked` を増やさない——書いた人は待っていない。
#[test]
fn a_fired_function_that_cannot_enqueue_does_not_fail_a_request() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let l = g.add_node(lambda());
    let q = g.add_node(sqs());
    g.connect(s, l);
    g.connect(l, q);
    g.set_gate(q, false);
    g.set_traffic(s, Some(TrafficSource { rps: 20.0 }));

    let r = tick(g);
    assert_eq!(r.backlog_total, 0.0, "閉じた門へ積んだ");
    assert_eq!(r.blocked_rps, 0.0, "⚠️ **可用性を巻き添えにした**");
    assert!(
        r.blocked_flows.iter().any(|(f, t, _)| *f == l && *t == q),
        "黙って消した: {:?}",
        r.blocked_flows
    );
}

/// タイムアウトした発火は成功として下流へ流れない。
///
/// 通常経路と同じく `timed_out_rps` を下流から引く——引かないと失敗した実行が DB へ書ける。
#[test]
fn a_fired_function_that_times_out_does_not_reach_the_database() {
    let build = |timeout: Option<f64>| {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let l = g.add_node(lambda());
        let d = g.add_node(rds());
        g.connect(s, l);
        g.connect(l, d);
        g.set_timeout_sec(l, timeout);
        g.set_traffic(s, Some(TrafficSource { rps: 20.0 }));
        let r = tick(g);
        (
            r.node_stats
                .iter()
                .find(|n| n.id == l)
                .unwrap()
                .timed_out_rps,
            flow(&r, l, d),
        )
    };
    // 1ms——Lambda の基準時間より確実に短い
    let (timed_out, to_db) = build(Some(0.001));
    let (_, to_db_without) = build(None);
    assert!(timed_out > 0.0, "⚠️ **タイムアウトを数えていない**");
    assert!(
        to_db < to_db_without,
        "⚠️ **失敗した実行が DB へ流れた**（{to_db} 対 {to_db_without}）"
    );
}

/// 同期入力と発火が同じ関数に来たら、利用率は足す。
///
/// 別々に積むと表示側の `max` が片方を捨てる（各50%なら実際は100%なのに50%と出る）。
/// 受付（`admit`）は合算しているので、表示だけがずれる。
#[test]
fn a_function_fed_from_both_sides_reports_the_sum() {
    let util_of = |with_event: bool| {
        let mut g = Graph::new();
        let a = g.add_node(ServiceRef::new("alb", "default"));
        let l = g.add_node(lambda());
        let s = g.add_node(s3());
        g.connect(a, l);
        if with_event {
            g.connect(s, l);
        }
        g.set_traffic(a, Some(TrafficSource { rps: 30.0 }));
        g.set_traffic(s, Some(TrafficSource { rps: 30.0 }));
        let r = tick(g);
        r.node_stats.iter().find(|n| n.id == l).unwrap().utilization
    };
    let (sync_only, both) = (util_of(false), util_of(true));
    assert!(
        sync_only > 0.0,
        "前提が崩れている（同期入力が届いていない）"
    );
    assert!(
        both > sync_only * 1.5,
        "⚠️ **片方しか数えていない**（同期のみ {sync_only} / 両方 {both}）"
    );
}

/// 一時ストレージも通常経路と同じく課金される。
///
/// 経路で課金が変わると、同じ構成でも繋ぎ方で請求が違うことになる。
#[test]
fn a_fired_function_is_billed_for_its_ephemeral_storage() {
    let cost = |mb: Option<u32>| {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let l = g.add_node(lambda());
        g.connect(s, l);
        g.set_ephemeral_storage_mb(l, mb);
        g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
        tick(g)
    };
    let base = cost(None).cost_usd_total;
    // 512MBまでは無料（通常経路と同じ規則）
    assert_eq!(cost(Some(512)).cost_usd_total, base, "無料ぶんで課金された");
    let big = cost(Some(2048));
    assert!(
        big.cost_usd_total > base,
        "⚠️ **512MB超なのに課金されていない**: {} 対 {base}",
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

/// 発火で呼ばれた関数もノードの容量で切る（通常経路と同じ）。
///
/// 切らないと、飽和した関数がいくらでも下流へ流す（「Lambda を増やさなくても捌ける」という嘘）。
#[test]
fn a_fired_function_is_capped_by_its_own_capacity() {
    // s3 standard = 800rps / lambda mem-128 = 400rps
    let piled = |rps: f64| {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let l = g.add_node(lambda());
        let q = g.add_node(sqs());
        g.connect(s, l);
        g.connect(l, q);
        g.set_traffic(s, Some(TrafficSource { rps }));
        tick(g).backlog_total
    };
    let (half, full) = (piled(400.0), piled(800.0));
    assert!(half > 0.0, "前提が崩れている（1件も流れていない）");
    // 倍入れても倍にならない——関数の容量で頭打ちになる
    assert!(
        full < half * 1.5,
        "⚠️ **容量で切っていない**（400rps で {half} / 800rps で {full}）"
    );
}

// =============================================================================
// 配るもの（docs/56 §4・段4）
// =============================================================================

fn eventbridge() -> ServiceRef {
    ServiceRef::new("eventbridge", "rule")
}

/// 配ると増える——1つの出来事が配り先の数だけ生まれる。
///
/// `LoadBalancer`（1つの要求を1つの配下へ分ける）との違い（docs/56 §2）。
/// 保存則は壊れない（docs/41 §7.1「分けるのではなく生まれる」）。
#[test]
fn one_event_becomes_one_per_target() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let r = g.add_node(eventbridge());
    let l = g.add_node(lambda());
    let q = g.add_node(sqs());
    g.connect(s, r);
    g.connect(r, l);
    g.connect(r, q);
    g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
    let rep = tick(g);
    assert_eq!(flow(&rep, s, r), 100.0, "配るものへ届いた量が違う");
    // 半分ずつではない——両方に 100 ずつ生まれる
    assert_eq!(
        flow(&rep, r, l),
        100.0,
        "⚠️ **分けてしまっている**（関数側）"
    );
    assert_eq!(
        flow(&rep, r, q),
        100.0,
        "⚠️ **分けてしまっている**（キュー側）"
    );
}

/// 間に挟んでも、上流の `out` は減らない（docs/56 §9）。
///
/// 「配るものを置いたら S3 の処理量が変わった」は保存則が壊れた合図である。
#[test]
fn putting_a_router_in_between_does_not_change_what_the_source_did() {
    let direct = {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let l = g.add_node(lambda());
        g.connect(s, l);
        g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
        tick(g)
    };
    let via = {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let r = g.add_node(eventbridge());
        let l = g.add_node(lambda());
        g.connect(s, r);
        g.connect(r, l);
        g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
        tick(g)
    };
    assert_eq!(
        direct.served_rps, via.served_rps,
        "⚠️ **上流の処理量が変わった**（配るものは通り道であって、量を作りも消しもしない）"
    );
    // 関数へ届く量も同じ——1対1で配っている限り、間に居ても素通りである
    let leaf_direct = direct.node_stats.iter().map(|s| s.queue_len).sum::<f64>();
    let leaf_via = via.node_stats.iter().map(|s| s.queue_len).sum::<f64>();
    assert_eq!(leaf_direct, leaf_via, "⚠️ **下流へ渡る量が変わった**");
}

/// 容量を超えても出来事は消えない（公式——スロットルは遅らせるだけ）。
///
/// 利用率だけが 1 を超える。頭打ちにすると、実物では届くものが画面から消える。
#[test]
fn the_router_never_drops_events_it_only_shows_the_strain() {
    // eventbridge rule = 2250rps。S3(800rps) だけでは超えられないので
    // `calls_per_request` で膨らませる（1つの書き込みが3つの出来事を生む）
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let r = g.add_node(eventbridge());
    // 配り先はキューにする——関数だと受付の容量で切られた量が線に出て、
    // 「配るものが捨てたのか、関数が受け切れなかったのか」が混ざる。
    // キューは来たぶんだけ積むので、配るものの出口をそのまま見られる。
    let q = g.add_node(sqs());
    g.connect(s, r);
    g.connect(r, q);
    g.set_edge_spec(s, r, spec(4.0));
    g.set_traffic(s, Some(TrafficSource { rps: 800.0 }));
    let rep = tick(g);
    let into = flow(&rep, s, r);
    assert_eq!(into, 3200.0, "前提が崩れている（発火量）");
    let util = rep
        .node_stats
        .iter()
        .find(|st| st.id == r)
        .map(|st| st.utilization)
        .expect("配るものの観測が無い");
    assert!(util > 1.0, "⚠️ **超えているのに利用率が {util}**");
    // 入った量がそのまま出る——1件も捨てていない
    assert_eq!(
        flow(&rep, r, q),
        into,
        "⚠️ **容量で頭打ちにして出来事を捨てている**"
    );
}

/// 門が閉じた配るものは配らない——ただし可用性には入れない。
#[test]
fn a_closed_router_delivers_nothing_and_still_blames_nobody() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let r = g.add_node(eventbridge());
    let l = g.add_node(lambda());
    g.connect(s, r);
    g.connect(r, l);
    g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
    g.set_gate(r, false);
    let rep = tick(g);
    assert_eq!(flow(&rep, r, l), 0.0, "⚠️ **閉じているのに配っている**");
    assert_eq!(
        rep.blocked_rps, 0.0,
        "⚠️ **可用性に乗せている**——書いた人は1人も失敗していない（docs/41 §4.3）"
    );
}

/// 配るものは入口のレイテンシにも可用性にも乗らない（docs/41 §4.3）。
///
/// S3 の発火で固定した性質を、1段深くしても保つこと。
#[test]
fn routing_events_never_touches_latency_or_availability() {
    let without = {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
        tick(g)
    };
    let with = {
        let mut g = Graph::new();
        let s = g.add_node(s3());
        let r = g.add_node(eventbridge());
        let l = g.add_node(lambda());
        g.connect(s, r);
        g.connect(r, l);
        g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
        tick(g)
    };
    assert_eq!(
        without.latency_ms, with.latency_ms,
        "⚠️ **遅延に乗せている**"
    );
    assert_eq!(
        without.blocked_rps, with.blocked_rps,
        "⚠️ **可用性に乗せている**"
    );
}

/// 判断は1本——盤面が引ける辺と、シムが流す辺が同じであること。
///
/// 写しが2つあると、片方だけ直して「繋げるのに流れない」辺ができる——それをここで止める。
#[test]
fn every_event_edge_the_board_allows_is_one_the_sim_actually_flows() {
    use sim_core::Role;
    let cat = catalog();
    let sample = |role: Role| -> Option<ServiceRef> {
        cat.services
            .iter()
            .find(|d| d.role == role)
            .map(|d| ServiceRef::new(&d.id, &d.default_variant().id))
    };
    let mut checked = 0usize;
    for from in [Role::Storage, Role::EventRouter] {
        for to in [Role::Queue, Role::Serverless, Role::EventRouter] {
            if !sim_core::is_event_edge(from, to) {
                continue;
            }
            let (Some(a), Some(b)) = (sample(from), sample(to)) else {
                continue;
            };
            let mut g = Graph::new();
            let x = g.add_node(a);
            let y = g.add_node(b);
            // 入口が要る——`Storage` が起点でない組は S3 を足して押し込む
            if from == Role::Storage {
                g.connect(x, y);
                g.set_traffic(x, Some(TrafficSource { rps: 100.0 }));
            } else {
                let s = g.add_node(s3());
                g.connect(s, x);
                g.connect(x, y);
                g.set_traffic(s, Some(TrafficSource { rps: 100.0 }));
            }
            let rep = tick(g);
            assert!(
                flow(&rep, x, y) > 0.0,
                "⚠️ **{from:?} → {to:?} は引けるのに流れていない**"
            );
            checked += 1;
        }
    }
    // 0件で緑にしない。5組——`(Storage, Queue|Serverless|EventRouter)` と `(EventRouter, Serverless|Queue)`
    assert_eq!(
        checked, 5,
        "⚠️ **見た組の数が変わった**（表を直したらここも直す）"
    );
}

/// 出来事の入口は可用性にもレイテンシにも乗らない（docs/56 §5.1・docs/41 §4.3）。
///
/// `injected_traffic` に載せると、発火は `served` に入らないので `requested` にだけ乗り、
/// 配れているのに「落ちた」と出る。
#[test]
fn a_scheduled_rule_delivers_without_counting_as_demand() {
    let mut g = Graph::new();
    let r = g.add_node(eventbridge());
    let l = g.add_node(lambda());
    g.connect(r, l);
    g.set_traffic(r, Some(TrafficSource { rps: 100.0 }));
    let rep = tick(g);
    assert_eq!(flow(&rep, r, l), 100.0, "⚠️ **配れていない**");
    assert_eq!(
        rep.dropped_rps, 0.0,
        "⚠️ **配れているのに落ちたと言っている**"
    );
    assert_eq!(rep.demand_rps, 0.0, "⚠️ **需要に数えている**");
    assert_eq!(rep.blocked_rps, 0.0, "⚠️ **可用性に乗せている**");
}

/// 人が打った量と式から導いた量は足す（docs/56 §5.1「両方あるなら加算」）。
///
/// 実物でも `EventPattern` と `ScheduleExpression` は独立に発火する。
#[test]
fn the_hand_written_amount_and_the_schedule_add_up() {
    let inflow = |by_hand: Option<f64>, by_schedule: Option<f64>| {
        let mut g = Graph::new();
        let r = g.add_node(eventbridge());
        let l = g.add_node(lambda());
        g.connect(r, l);
        if let Some(rps) = by_hand {
            g.set_traffic(r, Some(TrafficSource { rps }));
        }
        g.set_schedule_rps(r, by_schedule);
        let rep = tick(g);
        flow(&rep, r, l)
    };
    assert_eq!(inflow(Some(10.0), None), 10.0);
    assert_eq!(inflow(None, Some(4.0)), 4.0);
    assert_eq!(
        inflow(Some(10.0), Some(4.0)),
        14.0,
        "⚠️ **どちらか一方しか見ていない**"
    );
}

/// 式の値を消しても、人が打った値は残る（docs/56 §5.1「設定値は消さない」）。
#[test]
fn clearing_the_schedule_does_not_clear_what_the_player_typed() {
    let mut g = Graph::new();
    let r = g.add_node(eventbridge());
    let l = g.add_node(lambda());
    g.connect(r, l);
    g.set_traffic(r, Some(TrafficSource { rps: 7.0 }));
    g.set_schedule_rps(r, Some(3.0));
    g.set_schedule_rps(r, None);
    assert_eq!(
        flow(&tick(g), r, l),
        7.0,
        "⚠️ **人が打った値まで消えている**"
    );
}

/// 配るもの以外の `schedule_rps` は効かない——器は全ノードが持つが、読むのは1つの Role だけ。
#[test]
fn a_schedule_on_something_that_does_not_route_events_does_nothing() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    let l = g.add_node(lambda());
    g.connect(s, l);
    g.set_schedule_rps(s, Some(50.0));
    assert_eq!(
        flow(&tick(g), s, l),
        0.0,
        "⚠️ **配るもの以外でスケジュールが効いている**"
    );
}

// =============================================================================
// 配るものの課金（docs/57 §4.5）
// =============================================================================

fn sns(variant: &str) -> ServiceRef {
    ServiceRef::new("sns", variant)
}

/// 配るものの課金の計測点（docs/57 §4.5）は 2c の `load`（届いた量）——`out` ではないが同量。
/// 配り先の数は掛けない（課金はノードの計測量に対してで、辺ごとではない）。
#[test]
fn a_topic_is_charged_for_what_reaches_it_not_for_how_many_it_fans_out_to() {
    let build = |targets: usize| {
        let mut g = Graph::new();
        let b = g.add_node(s3());
        let t = g.add_node(sns("standard"));
        g.connect(b, t);
        for _ in 0..targets {
            let q = g.add_node(sqs());
            g.connect(t, q);
        }
        g.set_traffic(b, Some(TrafficSource { rps: 100.0 }));
        let rep = tick(g);
        rep.node_costs
            .iter()
            .find(|(id, _)| *id == t)
            .map(|(_, c)| *c)
            .unwrap_or(0.0)
    };
    // $0.50 / 100万リクエスト × 100 rps × 60秒 = 0.003 USD/分
    let one = build(1);
    assert!(
        (one - 0.003).abs() < 1e-9,
        "⚠️ **届いた量で課金していない**: {one}"
    );
    assert!(one > 0.0, "⚠️ **配るものが常に0円になっている**");
    // 配り先を増やしても増えない——publish 数は同じ
    assert!(
        (build(3) - one).abs() < 1e-9,
        "⚠️ **配り先の数を掛けている**（実物の `Publish` API 要求は1回）"
    );
}

/// FIFO は1件あたり安いが、先に詰まる（docs/57 §4.3・catalog-provenance）。
///
/// 直感と逆（$0.39 対 $0.50）——実際の請求で標準が安く見えるのは
/// 月100万件の無料枠のためで、この料金表では無料枠を適用しない（provenance §2）。
#[test]
fn a_fifo_topic_costs_less_per_message_and_saturates_far_sooner() {
    let run = |variant: &str, rps: f64| {
        let mut g = Graph::new();
        let b = g.add_node(s3());
        let t = g.add_node(sns(variant));
        let q = g.add_node(sqs());
        g.connect(b, t);
        g.connect(t, q);
        g.set_traffic(b, Some(TrafficSource { rps }));
        let rep = tick(g);
        let cost = rep
            .node_costs
            .iter()
            .find(|(id, _)| *id == t)
            .map(|(_, c)| *c)
            .unwrap_or(0.0);
        let util = rep
            .node_stats
            .iter()
            .find(|n| n.id == t)
            .map(|n| n.utilization)
            .unwrap_or(0.0);
        (cost, util)
    };
    let (standard, su) = run("standard", 1000.0);
    let (fifo, fu) = run("fifo", 1000.0);
    assert!(fifo < standard, "⚠️ **FIFO のほうが高くなっている**");
    // 容量は100分の1（30,000 対 300）——同じ量で FIFO だけ詰まる
    assert!(su < 1.0, "⚠️ **標準が詰まっている**: {su}");
    assert!(
        fu > 2.0,
        "⚠️ **FIFO が詰まっていない**（容量を絞った意味が無い）: {fu}"
    );
}
