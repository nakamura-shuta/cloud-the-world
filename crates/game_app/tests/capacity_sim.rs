//! 処理能力の総覧とシムは、同じ伸縮の選び方を通る（docs/66 受入4・docs/71 R3-1 で番人から置き換え）。
//!
//! 正本から導いた伸縮の範囲（`Graph::set_elastic`）は、カタログの既定より優先される。
//! 総覧（`capacity::overview`）とシムのどちらかだけがカタログの既定を読むと、
//! 画面とシムが別々の上限を言う。ここでは、カタログ（`t3.micro-x1..6`）より広い
//! `min 2 / max 10` を置き、総覧の台数の上限・`design_capacity`・シムが飽和したときの
//! 台数が、3つとも 10 になることを確かめる。

use game_app::play::design::city::CityGraph;
use game_app::play::simulation::capacity;
use iac_core::NodeBindings;
use sim_core::{Catalog, Elastic, Mission, ServiceRef, Simulation};

const WIDE: Elastic = Elastic {
    min_units: 2,
    max_units: 10,
    target_util: 0.7,
    scale_per_min: 1,
};

/// `ALB → ASG`。ASG にカタログより広い範囲を正本から置く。
fn board() -> (CityGraph, sim_core::NodeId) {
    let mut city = CityGraph::default();
    let alb = city.graph.add_node(ServiceRef::new("alb", "default"));
    let asg = city
        .graph
        .add_node(ServiceRef::new("asg", "t3.micro-x1..6"));
    city.graph.connect(alb, asg);
    city.graph.set_elastic(asg, Some(WIDE), None);
    (city, asg)
}

/// 需要を十分に高くして、台数が上限まで増えきる長さを走らせる。
fn units_when_saturated(city: &CityGraph, asg: sim_core::NodeId) -> (u32, u32) {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 40, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 100000.0)],
        initial: (nodes: [(service: "alb", variant: "default")], edges: []),
        clear: (budget_usd: 100000000.0, p95_ms: 100000.0, availability_pct: 0.0),
    )"#;
    let mission = Mission::from_ron(ron).expect("ミッション");
    let mut sim = Simulation::new(mission, Catalog::slice_default(), city.graph.clone());
    let (mut last, mut most) = (0, 0);
    for _ in 0..30 {
        let r = sim.tick();
        last = r
            .node_stats
            .iter()
            .find(|s| s.id == asg)
            .and_then(|s| s.units)
            .expect("ASG の台数が報告される");
        most = most.max(last);
    }
    (last, most)
}

#[test]
fn the_overview_and_the_simulation_grow_to_the_same_limit() {
    let catalog = Catalog::slice_default();
    let (city, asg) = board();

    let node = city.graph.node(asg).expect("ASG");
    let (_, variant) = catalog.resolve(&node.service).expect("カタログに在る");
    let design = sim_core::design_capacity(node, variant);
    assert_eq!(
        design.units_max, WIDE.max_units,
        "⚠️ **`design_capacity` が正本の範囲を使っていない**（カタログの既定を読んでいる）"
    );

    let overview = capacity::overview(&city, &catalog, &NodeBindings::new(), None, &[]);
    let row = overview
        .capacities
        .iter()
        .find(|r| r.place.node == asg)
        .expect("総覧に ASG の行がある");
    let grows = row
        .grows
        .expect("⚠️ **総覧が台数の増える建物として出していない**");
    assert_eq!(
        (grows.units_now, grows.units_max),
        (design.units_now, design.units_max),
        "⚠️ **総覧の台数が `design_capacity` と違う**"
    );
    assert_eq!(
        grows.max.to_bits(),
        design.scaled().to_bits(),
        "⚠️ **総覧の上限が `design_capacity` と違う**"
    );

    let (last, most) = units_when_saturated(&city, asg);
    assert_eq!(
        (last, most),
        (WIDE.max_units, WIDE.max_units),
        "⚠️ **シムが飽和したときの台数が、総覧の上限 {} と違う**（最後 {last} 台・最大 {most} 台）",
        grows.units_max
    );
}
