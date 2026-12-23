//! `SimulationPlan` は名前であって、挙動ではない（docs/59 §16 手順2）。
//!
//! Phase 1 の約束は「挙動は変えない」——Plan を通しても通さなくても、
//! 同じ入力からは同じ実行が出ることを、tick の実測で固定する。

use sim_core::{Catalog, Mission, Simulation, SimulationPlan};

/// ALB → EC2 → RDS の小さな盤面（決定的・過負荷になる需要で警報も出る）。
const RON: &str = r#"(id: "plan", title: "t", brief: "t", duration_min: 10, seed: 42,
   regions: ["ap-northeast-1"],
   account_concurrency: {"ap-northeast-1": 1000},
   demand: [(t_min: 0, rps: 120.0), (t_min: 5, rps: 400.0)],
   initial: (nodes: [(service: "alb", variant: "default"),
                     (service: "ec2", variant: "t3.micro"),
                     (service: "rds", variant: "db.t3.small")],
             edges: [(0, 1), (1, 2)]),
   clear: (budget_usd: 100.0, p95_ms: 5000.0, availability_pct: 99.0),
   par_changes: 1)"#;

/// 添字から解いた入力——盤面を触らない試験のための近道。
fn inputs_of(m: &Mission) -> sim_core::sim::SimInputs {
    sim_core::sim::SimInputs {
        jobs: m.jobs_by_index(),
        ..Default::default()
    }
}

/// Plan 経由と直接生成が、tick 単位で同じ実行になる（shadow test）。
///
/// 崩れる変異: `start()` が seed・盤面・カタログのどれかを差し替える／捨てる。
/// 「転送しかしない」ことが Phase 1 の契約（compile を足す 59a の後段では、この番人を書き直す）。
#[test]
fn a_plan_started_is_the_same_run_as_a_direct_construction() {
    let mission = Mission::from_ron(RON).expect("mission");
    // 既定のカタログを使わない——テストも既定を渡すと、`start()` がカタログを
    // `Catalog::slice_default()` へ差し替える変異が等価変異になる。料金をずらしたカタログを渡す
    let catalog = pricier_catalog();
    let graph = mission.initial.to_graph();

    let mut direct = Simulation::new(mission.clone(), catalog.clone(), graph.clone());
    let mut planned =
        SimulationPlan::new(mission.clone(), catalog, graph, inputs_of(&mission)).start();

    for minute in 0..10 {
        let a = direct.tick();
        let b = planned.tick();
        // `Simulation` が受ける3つのどれを捨てても落ちるように、要約と流量の両方を見る:
        // ミッション → `demand_rps`、カタログ → `cost_usd_total`、盤面 → `edge_flows`
        assert_eq!(a.demand_rps, b.demand_rps, "{minute}分: 要求量");
        assert_eq!(a.served_rps, b.served_rps, "{minute}分: 捌けた量");
        assert_eq!(a.blocked_rps, b.blocked_rps, "{minute}分: 落ちた量");
        assert_eq!(a.dropped_rps, b.dropped_rps, "{minute}分: 溢れた量");
        assert_eq!(a.latency_ms, b.latency_ms, "{minute}分: 遅延");
        assert_eq!(a.cost_usd_total, b.cost_usd_total, "{minute}分: 累計料金");
        let flows = |r: &sim_core::TickReport| r.edge_flows.clone();
        assert_eq!(flows(&a), flows(&b), "{minute}分: 辺の流量");
        let utils = |r: &sim_core::TickReport| {
            r.node_stats
                .iter()
                .map(|n| (n.id, n.utilization))
                .collect::<Vec<_>>()
        };
        assert_eq!(utils(&a), utils(&b), "{minute}分: 利用率");
        // 0 で緑にしない——入力を全部捨てた実装でも「両方 0」で一致してしまう
        assert!(a.demand_rps > 0.0, "{minute}分: 前提——需要が在る");
        assert!(!a.edge_flows.is_empty(), "{minute}分: 前提——辺が在る");
        assert!(a.cost_usd_total > 0.0, "{minute}分: 前提——料金が出ている");
    }
}

/// 既定と区別できるカタログ（全 variant の単価を2倍）。`start()` がカタログを捨てて
/// 既定を使う変異を、`cost_usd_total` の差で捕まえるために要る。
fn pricier_catalog() -> Catalog {
    let mut c = Catalog::slice_default();
    for service in &mut c.services {
        for variant in &mut service.variants {
            variant.cost_per_hour_usd *= 2.0;
            for p in &mut variant.pricing {
                p.rate_usd *= 2.0;
            }
        }
    }
    c
}

/// 上の番人が等価変異にならないことを固定する——`pricier_catalog()` が既定と同じ料金を
/// 出すなら、「カタログを捨てる変異」は永久に緑で通る。
#[test]
fn the_test_catalog_is_actually_distinguishable_from_the_default() {
    let mission = Mission::from_ron(RON).expect("mission");
    let graph = mission.initial.to_graph();
    let run = |catalog: Catalog| {
        let mut sim =
            SimulationPlan::new(mission.clone(), catalog, graph.clone(), inputs_of(&mission))
                .start();
        for _ in 0..3 {
            sim.tick();
        }
        sim.tick().cost_usd_total
    };
    let plain = run(Catalog::slice_default());
    let pricey = run(pricier_catalog());
    assert!(plain > 0.0, "前提: 既定でも料金が出る");
    assert!(
        pricey > plain,
        "⚠️ **試験用カタログが既定と区別できない**（カタログを捨てる変異が通る）: {pricey} vs {plain}"
    );
}
