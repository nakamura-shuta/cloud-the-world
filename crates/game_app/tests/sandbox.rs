//! サンドボックス（自由建設）の契約（docs/02 §1.3）。
//!
//! サンドボックスはミッションと同じ `Mission` 型を制約なしで読む。検証するのは
//! 「制約が本当に外れているか」と「進行に影響しないか」の2点。

use game_app::content::{PlaySource, load_catalog, load_sandbox};
use sim_core::{Mission, Simulation};

const SANDBOX_RON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/sandbox.ron"
));

fn catalog() -> sim_core::Catalog {
    sim_core::Catalog::slice_default()
}

#[test]
fn the_sandbox_scenario_passes_the_same_validation_as_a_mission() {
    // 制約が緩いだけで、未知サービスや壊れた需要カーブを許す理由は無い
    let m = Mission::from_ron(SANDBOX_RON).expect("サンドボックスのRONが読めること");
    m.validate_against(&catalog())
        .expect("カタログと整合していること");
    assert_eq!(m.id, "sandbox");
}

#[test]
fn every_catalog_service_can_be_placed_and_tuned() {
    // 「すべての実装済みサービスや設定が自由」（2026-07-30 利用者指定）。
    // カタログにサービスを足したらここで落ちる＝sandbox.ron の更新漏れに気付ける
    let m = Mission::from_ron(SANDBOX_RON).expect("mission");
    let c = catalog();
    for def in &c.services {
        assert!(
            m.can_place(&def.id),
            "{}: サンドボックスでは全サービスが置けること（sandbox.ron の placeable に足す）",
            def.id
        );
        assert!(
            m.can_tune(&def.id),
            "{}: サンドボックスでは全サービスの設定を変えられること",
            def.id
        );
    }
}

#[test]
fn the_sandbox_offers_every_region_so_distance_and_price_can_be_tried() {
    // リージョンを画面から選べるのがサンドボックスの狙いの1つ（距離・料金係数を触って確かめる）。
    // カタログの全リージョンが候補に出ることを保証する
    let m = Mission::from_ron(SANDBOX_RON).expect("mission");
    let c = catalog();
    assert!(!c.regions.is_empty(), "前提: カタログにリージョンがある");
    for r in &c.regions {
        assert!(
            m.regions.contains(&r.id),
            "{}: サンドボックスの regions に含まれること",
            r.id
        );
    }
    assert_eq!(
        m.effective_demand_region(),
        Some(c.regions[0].id.as_str()),
        "既定の発生リージョンは先頭"
    );
}

#[test]
fn the_sandbox_never_fails_the_clear_conditions() {
    // 自由建設で「失敗」を出さない（判定の数字は出すが、条件では落とさない）。
    //
    // 初期盤面は空（`initial` のノードは盤面にしか作られず正本を持たないため・`assets/sandbox.ron` の注記）。
    // 空の盤面でも失敗にならないことを見る——崩れると、入った瞬間に「失敗」と出る
    let m = Mission::from_ron(SANDBOX_RON).expect("mission");
    assert!(
        m.initial.nodes.is_empty(),
        "初期盤面に建物が戻っている——正本を持たない建物が生まれる"
    );
    let mut empty = Simulation::new(m.clone(), catalog(), m.initial.to_graph());
    while !empty.is_finished() {
        empty.tick();
    }
    let sum = empty.summary();
    let ev = sim_core::evaluate(&sum, &m.clear, m.par_changes, 0);
    assert!(
        ev.cleared,
        "空の盤面で失敗になっている（avail={} p95={} cost={}）",
        sum.availability_pct, sum.p95_ms, sum.total_cost_usd
    );

    // 建てれば意味のある数字が出る（読む練習になる）
    let mut graph = sim_core::Graph::default();
    let alb = graph.add_node(sim_core::ServiceRef::new("alb", "default"));
    let ec2 = graph.add_node(sim_core::ServiceRef::new("ec2", "t3.micro"));
    let rds = graph.add_node(sim_core::ServiceRef::new("rds", "db.t3.small"));
    graph.connect(alb, ec2);
    graph.connect(ec2, rds);
    let mut built = Simulation::new(m.clone(), catalog(), graph);
    while !built.is_finished() {
        built.tick();
    }
    let sum = built.summary();
    assert!(
        sim_core::evaluate(&sum, &m.clear, m.par_changes, 0).cleared,
        "建てた後も失敗しないこと"
    );
    assert!(sum.total_cost_usd > 0.0 && sum.total_requests > 0.0);
}

#[test]
fn play_source_defaults_to_mission_and_only_sandbox_reports_itself() {
    // ★の記録スキップ・クリア条件の非表示は、この判定1つに依存している
    assert_eq!(PlaySource::default(), PlaySource::Mission);
    assert!(!PlaySource::Mission.is_sandbox());
    assert!(PlaySource::Sandbox.is_sandbox());
}

#[test]
fn loading_the_sandbox_from_assets_works_or_falls_back() {
    // 実行時読込の経路（assets/sandbox.ron）。試験では BEVY_ASSET_ROOT が無く埋め込みへ
    // 落ちることもあるが、panic せず必ず Mission が返ることを保証する
    let c = load_catalog();
    let m = load_sandbox(&c);
    assert!(!m.id.is_empty(), "必ず遊べるMissionが返ること");
}
