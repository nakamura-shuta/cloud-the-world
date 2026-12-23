//! `tick()` の挙動をビット単位で固定する指紋（docs/71 R5-0）。
//!
//! 全ミッション×シナリオ（と、カタログの全サービスを足した盤面）を最後まで回し、
//! 全 tick の `TickReport` と最後の `SimSummary` を `{:?}` で文字にして FNV-1a 64bit で畳む。
//! `f64` の `{:?}` は最短の往復表現なので、ビット列が違えば字も違う（`-0.0` も区別される）。
//! `golden.rs`（小数6桁・一部の列）より細かく、`TickReport` の全項目を見る。
//!
//! # これが落ちたときの読み方
//!
//! 合格条件ではない（docs/71 §1）。S5（`tick()` の分割）の間、文を動かしただけで
//! 計算が変わっていないことを確かめる安全網である。分割と無関係に挙動を変えたなら、
//! 理由をコミットメッセージに書いて更新する:
//!
//! ```text
//! UPDATE_TICK_FINGERPRINTS=1 cargo test -p sim_core --test billing tick_fingerprint
//! ```
//!
//! どこが変わったかは、`DUMP_TICKS=<dir>` で全文を書き出し、変える前のものと比べる。

use std::fmt::Write as _;
use std::path::PathBuf;

use sim_core::catalog::ServiceRef;
use sim_core::{Catalog, Graph, Mission, NodeId, Role, Simulation, TrafficSource};

use crate::common::{ALL_SCENARIOS, MISSIONS, coverage_graph_of, graph_for};

/// FNV-1a 64bit（依存を増やさず、Rust の版で変わらない畳み方）
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 最後まで回した全文と tick 数
fn run(mission: Mission, catalog: Catalog, graph: Graph) -> (String, usize) {
    run_with(Simulation::new(mission, catalog, graph), |_, _| {})
}

/// `before_tick` を毎 tick の前に呼んで最後まで回す（届いた出来事を入れるため）
fn run_with(
    mut sim: Simulation,
    mut before_tick: impl FnMut(usize, &mut Simulation),
) -> (String, usize) {
    let mut out = String::new();
    let mut ticks = 0;
    while !sim.is_finished() {
        before_tick(ticks, &mut sim);
        let r = sim.tick();
        writeln!(out, "{r:?}").unwrap();
        ticks += 1;
    }
    writeln!(out, "{:?}", sim.summary()).unwrap();
    (out, ticks)
}

/// 実行の組（名前・シナリオ名・全文・tick 数）
fn runs() -> Vec<(String, String, String, usize)> {
    let catalog = Catalog::slice_default();
    let every_service: Vec<String> = catalog.services.iter().map(|s| s.id.clone()).collect();
    let mut out = Vec::new();
    for (name, src) in MISSIONS {
        let mission = Mission::from_ron(src).expect("mission ron must parse");
        for scenario in ALL_SCENARIOS {
            let graph = graph_for(scenario, &mission, &catalog);
            let (text, ticks) = run(mission.clone(), catalog.clone(), graph);
            out.push((name.to_string(), scenario.suffix().to_string(), text, ticks));
        }
        // カタログの全サービスを足した盤面——初期構成やミッションの置ける一覧に無い段
        // （Cache・Storage・発火など）も通すため
        let graph = coverage_graph_of(&mission, &catalog, &every_service);
        let (text, ticks) = run(mission.clone(), catalog.clone(), graph);
        out.push((name.to_string(), "every_service".to_string(), text, ticks));
    }
    for (name, (text, ticks)) in fixtures(&catalog) {
        out.push(("fixture".to_string(), name.to_string(), text, ticks));
    }
    out
}

/// 空の盤面から始めるミッション（`event_fire.rs`・`delivered.rs` と同じ形）
fn empty_mission(duration_min: u32) -> Mission {
    Mission::from_ron(&format!(
        r#"(id: "t", title: "t", brief: "t", duration_min: {duration_min}, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#
    ))
    .expect("ミッションが読める")
}

fn svc(id: &str, variant: &str) -> ServiceRef {
    ServiceRef::new(id, variant)
}

/// ミッションの盤面では通らない段を通す組（R5-0 の変異で、段ごとに通っていない
/// ことを確かめて足した）。盤面の形は、その段を見ている既存の試験に倣う
fn fixtures(catalog: &Catalog) -> Vec<(&'static str, (String, usize))> {
    let mut out = Vec::new();

    // 0) ジョブ（jobs.rs と同じ形）——ジョブの費用と、容量を食う計算
    let jobs = Mission::from_ron(
        r#"(
        id: "jobs", title: "J", brief: "B",
        duration_min: 6, seed: 3, par_changes: 99,
        demand: [(t_min: 0, rps: 100.0), (t_min: 6, rps: 100.0)],
        initial: (nodes: [
                (service: "alb", variant: "default"),
                (service: "ec2", variant: "t3.small"),
                (service: "rds", variant: "db.t3.small"),
            ],
            edges: [(0, 1), (1, 2)],),
        jobs: [(id: "batch", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 12000.0)],
        clear: (budget_usd: 10000.0, p95_ms: 100000.0, availability_pct: 0.0),
    )"#,
    )
    .expect("mission ron");
    let g = jobs.initial.to_graph();
    out.push(("jobs", run(jobs, catalog.clone(), g)));

    // 2c・2d・5b) 発火（event_fire.rs と同じ形）——S3 → SNS → SQS×2 → Lambda → RDS、
    // 決まった時刻に発火する規則 → Lambda、FIFO の SNS、一時ストレージを持つ Lambda
    let mut g = Graph::new();
    let b = g.add_node(svc("s3", "standard"));
    let t = g.add_node(svc("sns", "standard"));
    g.connect(b, t);
    let l = g.add_node(svc("lambda", "mem-128"));
    g.set_ephemeral_storage_mb(l, Some(2048));
    let db = g.add_node(svc("rds", "db.t3.small"));
    for calls in [1.0, 3.0] {
        let q = g.add_node(svc("sqs", "standard"));
        g.connect(t, q);
        g.set_edge_spec(
            t,
            q,
            sim_core::EdgeSpec {
                calls_per_request: calls,
                workload: None,
            },
        );
        g.connect(q, l);
    }
    g.connect(l, db);
    g.set_traffic(b, Some(TrafficSource { rps: 100.0 }));
    let rule = g.add_node(svc("eventbridge", "rule"));
    let l2 = g.add_node(svc("lambda", "mem-128"));
    g.set_ephemeral_storage_mb(l2, Some(4096));
    g.connect(rule, l2);
    g.set_traffic(rule, Some(TrafficSource { rps: 10.0 }));
    g.set_schedule_rps(rule, Some(4.0));
    let b2 = g.add_node(svc("s3", "standard"));
    let fifo = g.add_node(svc("sns", "fifo"));
    g.connect(b2, fifo);
    let q2 = g.add_node(svc("sqs", "standard"));
    g.connect(fifo, q2);
    g.set_traffic(b2, Some(TrafficSource { rps: 500.0 }));
    out.push(("events", run(empty_mission(10), catalog.clone(), g)));

    // ① 届いた出来事（delivered.rs と同じ形）——数 tick ごとに関数へ届ける
    let mut g = Graph::new();
    let f = g.add_node(svc("lambda", "mem-128"));
    g.set_gate(f, true);
    g.set_ephemeral_storage_mb(f, Some(1024));
    let sim = Simulation::new(empty_mission(12), catalog.clone(), g);
    out.push((
        "delivered",
        run_with(sim, |i, s| {
            if i % 3 == 0 {
                s.deliver_arrivals(&[(f, 20.0 + i as f64)]);
            }
        }),
    ));

    // 3) 閉じた LB——開いた LB と同じ先へ繋いだ2台目を閉じる（閉じた分が締め出される）
    let m1 = Mission::from_ron(MISSIONS[0].1).expect("mission01");
    let mut g = m1.initial.to_graph();
    let lb = g
        .nodes()
        .iter()
        .find(|n| catalog.role_of(&n.service) == Some(Role::LoadBalancer))
        .map(|n| n.id)
        .expect("mission01 に LB が在る");
    let lb_service = g.node(lb).expect("LB").service.clone();
    let targets: Vec<NodeId> = g.targets_of(lb).collect();
    let closed = g.add_node(lb_service);
    for t in targets {
        g.connect(closed, t);
    }
    for n in g.nodes().iter().map(|n| n.id).collect::<Vec<_>>() {
        g.set_gate(n, n != closed);
    }
    out.push(("closed_lb", run(m1, catalog.clone(), g)));

    // 2) 同じ Storage へ2つの Cache から——Storage への負荷の合算
    let mut g = Graph::new();
    let bucket = g.add_node(svc("s3", "standard"));
    for rps in [40.0, 70.0] {
        let cf = g.add_node(svc("cloudfront", "basic"));
        g.connect(cf, bucket);
        g.set_traffic(cf, Some(TrafficSource { rps }));
    }
    out.push(("two_caches", run(empty_mission(10), catalog.clone(), g)));

    out
}

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tick_fingerprints.txt")
}

#[test]
fn tick_reports_match_their_fingerprints() {
    let runs = runs();
    if let Some(dir) = std::env::var_os("DUMP_TICKS") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, scenario, text, _) in &runs {
            std::fs::write(dir.join(format!("{name}_{scenario}.txt")), text).unwrap();
        }
    }
    let actual: String = runs
        .iter()
        .map(|(name, scenario, text, ticks)| {
            format!(
                "{name} {scenario} {ticks} {:016x}\n",
                fnv1a(text.as_bytes())
            )
        })
        .collect();
    if std::env::var_os("UPDATE_TICK_FINGERPRINTS").is_some() {
        std::fs::write(path(), &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(path()).unwrap_or_else(|_| {
        panic!(
            "指紋が無い: {}\n初回生成: UPDATE_TICK_FINGERPRINTS=1 cargo test -p sim_core --test billing tick_fingerprint",
            path().display()
        )
    });
    let changed: Vec<String> = expected
        .lines()
        .zip(actual.lines())
        .filter(|(e, a)| e != a)
        .map(|(e, a)| format!("  期待: {e}\n  実際: {a}"))
        .collect();
    assert!(
        changed.is_empty() && expected.lines().count() == actual.lines().count(),
        "tick の結果が変わった（{}件）。分割で式を動かしていないか見る。DUMP_TICKS=<dir> で全文を出せる:\n{}",
        changed.len(),
        changed.join("\n")
    );
}

/// 指紋の組が空振りしていないこと——実行が全部、何 tick か回っている
#[test]
fn every_fingerprint_run_actually_ticks() {
    for (name, scenario, _, ticks) in runs() {
        assert!(ticks > 0, "{name} {scenario} が1 tick も回っていない");
    }
}
