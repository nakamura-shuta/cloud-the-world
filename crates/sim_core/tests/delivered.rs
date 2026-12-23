//! 走行中に外から届いた出来事（[docs/68](../../../docs/68-cloudwatch.md) 段4a）。
//!
//! 純粋なシムの試験で、「アラーム」も「監視」も出てこない。`sim_core` が知るのは
//! 「宛先ノードへ n 件届いた」だけで、誰が積んだかは知らない（`reserved_concurrency` と同じ設計）。
//!
//! # 固定する契約（docs/68 段4a・2026-09-09 利用者指定）
//!
//! | 1 | 足すのは設計状態ではなく、次 tick だけ有効な一時入力 |
//! |---|---|
//! | 2 | `Graph` / `Node.traffic` を変更しない |
//! | 3 | `sim_core` は発火元を知らず、宛先 `NodeId` への到着数だけ受け取る |
//! | 4 | 知らない宛先は黙って落ちる——別ノードへ回さない |
//! | 5 | 出来事だけで、宛先の処理量・負荷・料金が増える |
//! | 6 | 盤面の線（`edge_flows`）には出ない |

use sim_core::catalog::{Catalog, ServiceRef};
use sim_core::{Graph, Mission, NodeId, Simulation, TickReport};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 需要 0 のミッション——需要が在ると「増えたのは需要のせい」と区別が付かない。
fn mission() -> Mission {
    Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 60, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める")
}

/// 関数が1つだけ在る盤面（辺は1本も無い）。
fn lone_function() -> (Graph, NodeId) {
    let mut g = Graph::new();
    let f = g.add_node(ServiceRef::new("lambda", "mem-128"));
    g.set_gate(f, true);
    (g, f)
}

fn sim() -> (Simulation, NodeId) {
    let (g, f) = lone_function();
    (Simulation::new(mission(), catalog(), g), f)
}

fn stat_of(r: &TickReport, id: NodeId) -> Option<&sim_core::NodeStat> {
    r.node_stats.iter().find(|s| s.id == id)
}

/// 届いた出来事だけで、処理量・負荷・料金が増える（契約5）。
///
/// 通らないと、①の「Lambda の効果は流量・負荷・料金」が成立しない（docs/68 §2 ①）。
#[test]
fn a_delivered_event_loads_the_function() {
    // --- 何も届かない tick（対照）---
    let (mut quiet, f) = sim();
    let idle = quiet.tick();
    let idle_stat = stat_of(&idle, f).expect("関数の観測");
    assert_eq!(idle_stat.utilization, 0.0, "前提: 何も届かなければ 0");
    assert_eq!(idle.cost_usd_total, 0.0, "前提: 従量が発生しない");

    // --- 出来事を届ける ---
    let (mut busy, f2) = sim();
    busy.deliver_arrivals(&[(f2, 20.0)]);
    let loaded = busy.tick();
    let loaded_stat = stat_of(&loaded, f2).expect("関数の観測");

    assert!(
        loaded_stat.utilization > 0.0,
        "⛔ **出来事が届いたのに負荷が乗っていない**（利用率 {}）",
        loaded_stat.utilization
    );
    assert!(
        loaded.cost_usd_total > idle.cost_usd_total,
        "⛔ **出来事が届いたのに料金が増えていない**（{} → {}）",
        idle.cost_usd_total,
        loaded.cost_usd_total
    );
}

/// 次の1 tick だけ有効（契約1）——持ち越さない。
#[test]
fn a_delivered_event_lasts_exactly_one_tick() {
    let (mut s, f) = sim();
    s.deliver_arrivals(&[(f, 20.0)]);

    let first = s.tick();
    assert!(
        stat_of(&first, f).expect("観測").utilization > 0.0,
        "前提: 1 tick 目には届いている"
    );

    let second = s.tick();
    assert_eq!(
        stat_of(&second, f).expect("観測").utilization,
        0.0,
        "⛔ **渡していないのに2 tick 目まで届いた**——**一時入力ではなくなっている**"
    );
}

/// 設計状態を1ビットも変えない（契約2）。
///
/// `TrafficSource` との違い——あれは `Node.traffic` に書くので保存され、書き出しにも出る。
#[test]
fn delivering_does_not_touch_the_design_state() {
    let (g, f) = lone_function();
    let before = g.clone();
    let mut s = Simulation::new(mission(), catalog(), g);
    s.deliver_arrivals(&[(f, 20.0)]);
    s.tick();

    let after = s.graph();
    assert_eq!(
        after.nodes().len(),
        before.nodes().len(),
        "⛔ **ノードが増減した**"
    );
    for (a, b) in after.nodes().iter().zip(before.nodes()) {
        assert_eq!(a.id, b.id, "⛔ **ノードの並びが変わった**");
        assert_eq!(
            a.traffic.is_none(),
            b.traffic.is_none(),
            "⛔ **`Node.traffic` が書き換えられた**——**設計状態に触っている**"
        );
        assert_eq!(a.gate_open, b.gate_open, "⛔ **門が変わった**");
        assert_eq!(a.service, b.service, "⛔ **サービスが変わった**");
    }
}

/// 知らない宛先は黙って落ちる（契約4）——別のノードへ回さない。
///
/// 宛先が解けないことを人へ伝えるのは呼び側の診断（docs/68 §2 ⑦）。
#[test]
fn an_unknown_destination_goes_nowhere() {
    let (mut s, f) = sim();
    // 盤面に居ない `NodeId`（関数の隣の番号）。
    let missing = NodeId(f.0 + 999);
    s.deliver_arrivals(&[(missing, 50.0)]);
    let r = s.tick();

    assert_eq!(
        stat_of(&r, f).expect("観測").utilization,
        0.0,
        "⛔ **知らない宛先ぶんが別のノードへ回された**"
    );
    assert_eq!(r.cost_usd_total, 0.0, "⛔ **誰も居ないのに料金が出た**");
}

/// 受け取れない宛先も黙って落ちる（契約4）。
///
/// `Role::Serverless` 以外へ渡すと `admit_serverless`（Serverless しか通さない）が panic していた。
/// 本番の届け先は Lambda なので起きないが、公開 API が panic するのは別の問題。
#[test]
fn a_destination_that_cannot_receive_goes_nowhere() {
    let mut g = Graph::new();
    let store = g.add_node(ServiceRef::new("s3", "standard"));
    g.set_gate(store, true);
    let mut s = Simulation::new(mission(), catalog(), g);
    s.deliver_arrivals(&[(store, 50.0)]);

    // 落ちないことが第一の契約。
    let r = s.tick();
    assert_eq!(
        stat_of(&r, store).map(|s| s.utilization),
        Some(0.0),
        "⛔ **受け取れない宛先に負荷が乗った**"
    );
    assert_eq!(r.cost_usd_total, 0.0, "⛔ **料金が出た**");
}

/// 盤面の線には出ない（契約6）——線を描くのは呼び側の仕事である。
#[test]
fn a_delivered_event_draws_no_edge() {
    let (mut s, f) = sim();
    s.deliver_arrivals(&[(f, 20.0)]);
    let r = s.tick();

    assert!(
        stat_of(&r, f).expect("観測").utilization > 0.0,
        "前提: 届いていること（0 件で緑にしない）"
    );
    assert!(
        r.edge_flows.is_empty(),
        "⛔ **辺が生えた**——**受付のために使う `(宛先, 宛先)` は盤面の線ではない**: {:?}",
        r.edge_flows
    );
}

/// 入口のレイテンシにも可用性にも乗らない——呼んだ側は待っていない
/// （S3 の発火と同じ規律・docs/41 §4.3）。
#[test]
fn a_delivered_event_is_not_a_request() {
    let (mut s, f) = sim();
    s.deliver_arrivals(&[(f, 20.0)]);
    let r = s.tick();

    assert!(
        stat_of(&r, f).expect("観測").utilization > 0.0,
        "前提: 届いていること"
    );
    assert_eq!(r.blocked_rps, 0.0, "⛔ **可用性に乗った**");
    let sum = s.summary();
    assert_eq!(
        sum.availability_pct, 100.0,
        "⛔ **出来事が可用性を下げた**——**要求ではない**"
    );
}
