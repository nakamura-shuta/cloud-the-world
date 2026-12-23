//! オブジェクト間アクセスの挙動（Dα1-0 ②: 需要駆動の一般化。docs/07 §11.2-1・§11.2-1b）。
//!
//! `access.rs` がスキーマ（読めるか・弾かれるか）を見るのに対し、ここはシムを通した挙動を見る。
//!
//! ゴールデンではここを検出できない——全シナリオで各ワーカーの DB ターゲットは1台で
//! （`scaled_graph` は Compute/Serverless だけを複製する）、出荷 RON に辺の定義も無い。
//! ゴールデンが押さえるのは「旧挙動が変わっていない」ことだけ。

use sim_core::{
    Axis, Catalog, EdgeSpec, Graph, Mission, NodeId, Role, ServiceRef, Simulation, TickReport,
    Workload,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 需要一定のミッション（`rps` を引数にして飽和・非飽和を作り分ける）。
fn mission(rps: f64) -> Mission {
    let ron = format!(
        r#"(
        id: "access", title: "A", brief: "B",
        duration_min: 3, seed: 7, par_changes: 99,
        demand: [(t_min: 0, rps: {rps}), (t_min: 3, rps: {rps})],
        initial: (nodes: [], edges: []),
        clear: (budget_usd: 1000.0, p95_ms: 5000.0, availability_pct: 0.0),
    )"#
    );
    Mission::from_ron(&ron).expect("mission")
}

/// ALB → EC2 → RDS×`dbs`。辺の定義はテストごとに付けるので、ここでは既定のまま繋ぐ。
fn city(dbs: usize) -> (Graph, NodeId, Vec<NodeId>) {
    let mut g = Graph::new();
    let alb = g.add_node(ServiceRef::new("alb", "default"));
    let ec2 = g.add_node(ServiceRef::new("ec2", "t3.small"));
    g.connect(alb, ec2);
    let db_ids: Vec<NodeId> = (0..dbs)
        .map(|_| {
            let id = g.add_node(ServiceRef::new("rds", "db.t3.small"));
            g.connect(ec2, id);
            id
        })
        .collect();
    (g, ec2, db_ids)
}

/// 最終tickの観測（需要が一定なので定常状態を見ればよい）。
fn last_tick(mission: Mission, graph: Graph) -> TickReport {
    let mut s = Simulation::new(mission, catalog(), graph);
    let mut last = s.tick();
    while !s.is_finished() {
        last = s.tick();
    }
    last
}

fn flow_to(r: &TickReport, from: NodeId, to: NodeId) -> f64 {
    r.edge_flows
        .iter()
        .filter(|(f, t, _)| *f == from && *t == to)
        .map(|(_, _, v)| *v)
        .sum()
}

fn util_of(r: &TickReport, id: NodeId) -> f64 {
    r.node_stats
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.utilization)
        .expect("ノードが報告に居ること")
}

// ---- ファンアウト: 全DBターゲットへ配る ----

/// ②の核。DBを2台繋いだら両方に流量が行く（最初の1台だけ使う実装を捕まえる）。
#[test]
fn a_worker_calls_every_database_it_is_connected_to() {
    let (g, ec2, dbs) = city(2);
    let r = last_tick(mission(50.0), g);
    for (i, db) in dbs.iter().enumerate() {
        assert!(
            flow_to(&r, ec2, *db) > 0.0,
            "{i}台目のDBにも呼び出しが届くこと（旧実装は1台目だけ）"
        );
    }
    // 全量ファンアウト＝各辺に同じ量が流れる（等分ではない。docs/07 §11.2-1）
    assert_eq!(
        flow_to(&r, ec2, dbs[0]),
        flow_to(&r, ec2, dbs[1]),
        "分岐は各辺へ全量が流れる（自動で等分はしない）"
    );
}

/// 1台のときは旧挙動そのまま（互換の直接確認。ゴールデンと二重の網）。
#[test]
fn a_single_database_target_behaves_as_before() {
    let (g, ec2, dbs) = city(1);
    let r = last_tick(mission(50.0), g);
    let flow = flow_to(&r, ec2, dbs[0]);
    assert!(flow > 0.0);
    assert!(
        (flow - r.served_rps).abs() < 1e-12,
        "飽和していない単一DBでは、DBへの流量と処理量が一致する（flow={flow} served={}）",
        r.served_rps
    );
}

// ---- calls_per_request: 1リクエストが何回呼ぶか ----

/// N+1問題。同じ需要でも呼び出し回数を10倍にするとDBの利用率が10倍になる。
#[test]
fn calls_per_request_multiplies_the_load_on_the_target() {
    let (g, ec2, dbs) = city(1);
    let base = last_tick(mission(20.0), g.clone());

    let mut g10 = g.clone();
    assert!(g10.set_edge_spec(
        ec2,
        dbs[0],
        EdgeSpec {
            calls_per_request: 10.0,
            workload: None,
        }
    ));
    let n_plus_one = last_tick(mission(20.0), g10);

    let (u1, u10) = (util_of(&base, dbs[0]), util_of(&n_plus_one, dbs[0]));
    assert!(u1 > 0.0, "前提: 1倍でも負荷がある");
    assert!(
        (u10 / u1 - 10.0).abs() < 1e-9,
        "呼び出し10回でDBの利用率も10倍（{u1} -> {u10}）"
    );
    assert!(
        flow_to(&n_plus_one, ec2, dbs[0]) > flow_to(&base, ec2, dbs[0]),
        "辺の流量も増える（描画のドットが増える＝プレイヤーに見える）"
    );
}

/// 呼び出し回数を上げるとDBが先に飽和し、系のスループットが落ちる（ボトルネックが DB に移る）。
#[test]
fn enough_calls_per_request_makes_the_database_the_bottleneck() {
    let (g, ec2, dbs) = city(1);
    let mut heavy = g.clone();
    // EC2 cap=220 / RDS cap=500 なので、1リクエストで10回呼べばDBが先に尽きる
    heavy.set_edge_spec(
        ec2,
        dbs[0],
        EdgeSpec {
            calls_per_request: 10.0,
            workload: None,
        },
    );
    let plain = last_tick(mission(200.0), g);
    let loaded = last_tick(mission(200.0), heavy);

    assert!(
        util_of(&loaded, dbs[0]) > 1.0,
        "DBが過負荷になること（util={}）",
        util_of(&loaded, dbs[0])
    );
    assert!(
        loaded.served_rps < plain.served_rps,
        "DBで詰まるので処理量が落ちる（{} -> {}）",
        plain.served_rps,
        loaded.served_rps
    );
    assert!(
        loaded.served_rps > 0.0,
        "全滅ではなく、残り容量ぶんは通ること（一律スロットル）"
    );
}

// ---- 辺ごとの workload: 同じDBでも呼び出し元で重さが違う ----

/// 辺の `workload` は、その呼び出し1回の軸別負荷。同じDBでも「軽い読み取り」と
/// 「重い集計」を区別できる——これが辺に持たせた理由。
#[test]
fn an_edge_workload_overrides_the_target_node_default() {
    let (g, ec2, dbs) = city(1);
    let base = last_tick(mission(20.0), g.clone());

    let mut heavy = g.clone();
    heavy.set_edge_spec(
        ec2,
        dbs[0],
        EdgeSpec {
            calls_per_request: 1.0,
            // disk_io だけ重い集計クエリ（他の軸は既定1.0）
            workload: Some(Workload {
                disk_io: 8.0,
                ..Default::default()
            }),
        },
    );
    let r = last_tick(mission(20.0), heavy);

    let (u1, u8) = (util_of(&base, dbs[0]), util_of(&r, dbs[0]));
    assert!(
        (u8 / u1 - 8.0).abs() < 1e-9,
        "重い軸で利用率が決まる（max_axis。{u1} -> {u8}）"
    );
}

/// 軸別に合算されること（§11.2-1b）。重さの違う2本の流入が同じDBへ入ると、
/// 消費は `Σ(流量 × 辺workload)` になる——「どちらの辺が優先か」では決まらない。
#[test]
fn inflows_with_different_weights_are_summed_per_axis() {
    // ALB → EC2×2 → 同じRDS。片方の辺だけ重くする
    let mut g = Graph::new();
    let alb = g.add_node(ServiceRef::new("alb", "default"));
    let light = g.add_node(ServiceRef::new("ec2", "t3.small"));
    let heavy = g.add_node(ServiceRef::new("ec2", "t3.small"));
    let db = g.add_node(ServiceRef::new("rds", "db.t3.small"));
    for w in [light, heavy] {
        g.connect(alb, w);
        g.connect(w, db);
    }
    let plain = last_tick(mission(20.0), g.clone());

    let mut mixed = g.clone();
    mixed.set_edge_spec(
        heavy,
        db,
        EdgeSpec {
            calls_per_request: 4.0,
            workload: None,
        },
    );
    let r = last_tick(mission(20.0), mixed);

    // 流入は容量が同じなので等分（各 flow）。
    // 消費 = flow×1 + flow×4 = 5×flow に対し、素の消費は flow×1 + flow×1 = 2×flow
    let ratio = util_of(&r, db) / util_of(&plain, db);
    assert!(
        (ratio - 2.5).abs() < 1e-9,
        "消費は辺ごとに重み付けして合算される（2 -> 5 なので2.5倍。実際: {ratio}）"
    );

    // 重い辺の流量だけが増える（軽い辺は変わらない）
    assert!(
        (flow_to(&r, light, db) - flow_to(&plain, light, db)).abs() < 1e-9,
        "軽い側の呼び出し回数は変わらない"
    );
    assert!(
        flow_to(&r, heavy, db) > flow_to(&plain, heavy, db) * 3.0,
        "重い側は4倍呼ぶので流量が増える"
    );
}

// ---- 過負荷時の一律スロットル ----

/// 全ユーザー流入に同じ率を掛ける（§11.2-1b）。流入ごとに別の率（先着順など）にすると、
/// 辺の並び順で結果が変わって決定性が壊れる。
#[test]
fn an_overloaded_database_throttles_every_inflow_by_the_same_ratio() {
    // 容量の違うワーカー2本 → 同じDB。DBを飽和させる
    let mut g = Graph::new();
    let alb = g.add_node(ServiceRef::new("alb", "default"));
    let big = g.add_node(ServiceRef::new("ec2", "t3.small")); // cap 220
    let small = g.add_node(ServiceRef::new("ec2", "t3.micro")); // cap 100
    let db = g.add_node(ServiceRef::new("rds", "db.t3.small")); // cap 500
    for w in [big, small] {
        g.connect(alb, w);
        g.connect(w, db);
    }
    // 1リクエスト5回呼べば 320×5 = 1600 > 500 で確実に飽和する
    for w in [big, small] {
        g.set_edge_spec(
            w,
            db,
            EdgeSpec {
                calls_per_request: 5.0,
                workload: None,
            },
        );
    }
    let r = last_tick(mission(400.0), g);

    assert!(util_of(&r, db) > 1.0, "前提: DBが過負荷");
    // 通った量 / 送った量 が両経路で等しい＝同じ率が掛かっている
    let sent = |w: NodeId| flow_to(&r, alb, w) * 5.0;
    let ratio_big = flow_to(&r, big, db) / sent(big);
    let ratio_small = flow_to(&r, small, db) / sent(small);
    assert!(
        (ratio_big - ratio_small).abs() < 1e-9,
        "容量の違う流入にも同一のスロットル率（big={ratio_big} small={ratio_small}）"
    );
    assert!(
        ratio_big < 1.0 && ratio_big > 0.0,
        "率は0と1の間（全通しでも全落ちでもない）"
    );
}

/// ファンアウト先の1台が詰まると、そのリクエストは成功しない（全ての呼び出しが通って初めて成功）。
#[test]
fn a_request_is_served_only_when_every_fanned_out_call_gets_through() {
    let (g, ec2, dbs) = city(2);
    let mut skewed = g.clone();
    // 2台目だけ重い呼び出しにして詰まらせる
    skewed.set_edge_spec(
        ec2,
        dbs[1],
        EdgeSpec {
            calls_per_request: 20.0,
            workload: None,
        },
    );
    let r = last_tick(mission(200.0), skewed);

    assert!(util_of(&r, dbs[0]) < 1.0, "1台目は余裕がある");
    assert!(util_of(&r, dbs[1]) > 1.0, "2台目は過負荷");
    // 余裕のある1台目だけ見て「全部成功」にはならない
    let sent = flow_to(&r, ec2, dbs[0]);
    assert!(
        r.served_rps < sent * 0.9,
        "詰まった側に律速されること（送信={sent} 成功={}）",
        r.served_rps
    );
}

/// 門が閉じたDBがファンアウト先にあると、そのリクエストは成功しない（Blockedに出る）。
#[test]
fn a_closed_gate_on_any_target_blocks_the_request() {
    let (mut g, _ec2, dbs) = city(2);
    g.set_gate(dbs[1], false);
    let r = last_tick(mission(50.0), g);

    assert!(r.blocked_rps > 0.0, "閉じた門はBlockedとして数える");
    assert_eq!(
        r.served_rps, 0.0,
        "1台でも門が閉じていればリクエストは完了しない"
    );
    assert!(
        r.blocked_flows.iter().any(|(_, t, _)| *t == dbs[1]),
        "どの門で弾かれたかが描画用に出ること"
    );
}

// ---- ボトルネック軸との整合 ----

/// 既知のずれを固定する: 辺で重くしても、報告されるボトルネック軸は変わらない。
///
/// `bottleneck` はノード定義（resources vs node workload）だけで決まるので、辺で重くしても
/// `None` のまま。辺由来のボトルネック表示は docs/07 §11.4（§9.1 の argmax と同じ規則にする）。
#[test]
fn edge_driven_load_does_not_yet_change_the_reported_bottleneck_axis() {
    let (g, ec2, dbs) = city(1);
    let mut heavy = g.clone();
    heavy.set_edge_spec(
        ec2,
        dbs[0],
        EdgeSpec {
            calls_per_request: 1.0,
            workload: Some(Workload {
                disk_io: 8.0,
                ..Default::default()
            }),
        },
    );
    let r = last_tick(mission(20.0), heavy);
    let db_stat = r.node_stats.iter().find(|s| s.id == dbs[0]).expect("db");
    assert_eq!(
        db_stat.bottleneck, None,
        "既知のずれ: 軸表示はノード定義由来のみ（辺由来はDα1で対応。§11.4）"
    );
    // ただし利用率には効いている（数値は正しく、表示だけが追いついていない）
    assert!(util_of(&r, dbs[0]) > util_of(&last_tick(mission(20.0), g), dbs[0]));
}

// ---- 検証: v1で効かない辺への指定は弾く ----

/// 効かない場所に書いた定義は黙って無視せず拒否する（動かない理由が画面にもログにも出ないため）。
#[test]
fn an_edge_spec_on_an_unsupported_edge_is_rejected() {
    // ALB(LoadBalancer) → EC2(Compute) の辺に定義を書く
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 3, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 1.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "default"),
                (service: "ec2", variant: "t3.small"),
            ],
            edges: [(0, 1)],
            edge_specs: {0: (calls_per_request: 3.0)},
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let m = Mission::from_ron(ron).expect("スキーマとしては正当");
    let e = m
        .validate_against(&catalog())
        .expect_err("カタログ照合で弾かれること")
        .to_string();
    assert!(
        e.contains("Database"),
        "効く辺の条件が理由として出ること: {e}"
    );
}

/// 支持される辺（Compute → Database）なら通る。
#[test]
fn an_edge_spec_on_a_worker_to_database_edge_is_accepted() {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 3, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 1.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "default"),
                (service: "ec2", variant: "t3.small"),
                (service: "rds", variant: "db.t3.small"),
            ],
            edges: [(0, 1), (1, 2)],
            edge_specs: {1: (calls_per_request: 3.0, workload: Some((disk_io: 2.0)))},
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let m = Mission::from_ron(ron).expect("mission");
    m.validate_against(&catalog())
        .expect("ワーカー→DBの辺は支持される");

    // RONの「辺の添字」が、組み立てたグラフの実際の辺へ移し替わっていること
    let g = m.initial.to_graph();
    let ids: Vec<NodeId> = g.nodes().iter().map(|n| n.id).collect();
    let spec = g.edge_spec(ids[1], ids[2]);
    assert_eq!(spec.calls_per_request, 3.0);
    assert_eq!(spec.workload.map(|w| w.disk_io), Some(2.0));
    assert_eq!(
        g.edge_spec(ids[0], ids[1]),
        EdgeSpec::default(),
        "定義していない辺は既定のまま"
    );
}

// ---- 互換: 定義が無ければ辺仕様の機構ごと休眠 ----

/// 出荷ミッションは辺の定義を持たないので、組み立てたグラフにも載らない
/// （崩れたらゴールデンが動くので、原因の切り分けが早くなる）。
#[test]
fn shipped_missions_produce_graphs_with_no_edge_specs() {
    for (id, ron) in common::MISSIONS {
        let m = Mission::from_ron(ron).unwrap_or_else(|e| panic!("{id}: {e}"));
        for scenario in common::ALL_SCENARIOS {
            let g = common::graph_for(scenario, &m, &catalog());
            assert!(
                g.edge_specs().is_empty(),
                "{id}/{}: 辺の定義は空（＝互換モード）",
                scenario.suffix()
            );
        }
    }
}

/// ゴールデンが②を検証できない理由を固定する——全シナリオで各ワーカーの DB ターゲットは
/// 1台以下なので、ファンアウトの一般化はゴールデンに現れない。
#[test]
fn no_golden_scenario_has_a_worker_with_two_databases() {
    let c = catalog();
    for (id, ron) in common::MISSIONS {
        let m = Mission::from_ron(ron).unwrap_or_else(|e| panic!("{id}: {e}"));
        for scenario in common::ALL_SCENARIOS {
            let g = common::graph_for(scenario, &m, &c);
            for n in g.nodes() {
                if !matches!(
                    c.role_of(&n.service),
                    Some(Role::Compute) | Some(Role::Serverless)
                ) {
                    continue;
                }
                let dbs = g
                    .targets_of(n.id)
                    .filter(|t| {
                        g.node(*t)
                            .and_then(|x| c.role_of(&x.service))
                            .map(|r| r == Role::Database)
                            .unwrap_or(false)
                    })
                    .count();
                assert!(
                    dbs <= 1,
                    "{id}/{}: ワーカーのDBターゲットが{dbs}台ある。\
                     ゴールデンにファンアウトが現れる＝②の互換確認の前提が変わったので、\
                     フル精度の新旧突き合わせをやり直すこと",
                    scenario.suffix()
                );
            }
        }
    }
}

/// 軸の反復順は固定（消費の合算・max/min の結果を決定的にするため）。
#[test]
fn the_axis_iteration_order_is_fixed() {
    assert_eq!(
        Axis::ALL,
        [Axis::Cpu, Axis::Mem, Axis::DiskIo, Axis::Net],
        "軸の順が変わると合算・比較の丸めが動きうる"
    );
}

use crate::common;
