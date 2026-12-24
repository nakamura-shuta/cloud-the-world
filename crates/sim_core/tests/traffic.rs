//! 入口（`TrafficSource`）が tick に効く（docs/25 §4・§5・段3）。
//!
//! 固定するのは5つ:
//!
//! 1. 二重計上しない——多段構成で辺の流量が何倍あっても
//!    `requested` は入口の合計のまま（§5 の規則そのもの）
//! 2. カーブに加算する（置き換えない）。ジッタは掛けない
//! 3. 可用性に数える——`Job`（内部負荷）と混ぜない
//! 4. 入口が1つも無ければ既存と1ビットも変わらない（ゴールデン不変の根拠）
//! 5. v1 対象外の Role に付いていても壊れない——画面からは付けられないが、
//!    保存を手で書けば入りうる

use sim_core::catalog::{Catalog, Role, ServiceDef, ServiceRef};
use sim_core::{Graph, Mission, NodeId, Simulation, TickReport, TrafficSource};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 需要カーブが `rps` で一定のミッション。`0.0` を渡せば入口だけの盤面になる。
/// DB を要求する／しないの引数は無い（docs/49 §4）——物理は盤面が決めるので、
/// 盤面に DB を繋げば DB 経路を通る。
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

fn alb() -> ServiceRef {
    ServiceRef::new("alb", "default")
}
fn lambda() -> ServiceRef {
    ServiceRef::new("lambda", "mem-128")
}
fn rds() -> ServiceRef {
    ServiceRef::new("rds", "db.t3.small")
}
fn cloudfront() -> ServiceRef {
    ServiceRef::new("cloudfront", "basic")
}
fn s3() -> ServiceRef {
    ServiceRef::new("s3", "standard")
}
fn ec2() -> ServiceRef {
    ServiceRef::new("ec2", "t3.micro")
}
fn sqs() -> ServiceRef {
    ServiceRef::new("sqs", "standard")
}

fn tick(mission: Mission, graph: Graph) -> TickReport {
    Simulation::new(mission, catalog(), graph).tick()
}

fn traffic(rps: f64) -> Option<TrafficSource> {
    Some(TrafficSource { rps })
}

/// 辺の流量の合計（盤面の遍歴）。`requested` がこれに引きずられないことを見る。
fn edge_flow_total(r: &TickReport) -> f64 {
    r.edge_flows.iter().map(|(_, _, rps)| *rps).sum()
}

// =============================================================================
// 本命1: 二重計上しない（docs/25 §5）
// =============================================================================

/// 多段構成で辺の流量が何倍でも `requested` = 入口の合計（docs/25 §5）。
///
/// `ALB → Lambda → DB` で DB への呼び出しを5回にすれば、辺の流量合計は要求量の6倍になる。
/// `requested` は注入の定義からだけ作るので、この数に引きずられない。
#[test]
fn the_requested_total_does_not_grow_with_the_hops_the_request_makes() {
    let mut g = Graph::new();
    let a = g.add_node(alb());
    let l = g.add_node(lambda());
    let d = g.add_node(rds());
    g.connect(a, l);
    g.connect(l, d);
    // 1リクエストが DB を5回呼ぶ（辺の流量だけが太る）
    g.set_edge_spec(
        l,
        d,
        sim_core::EdgeSpec {
            calls_per_request: 5.0,
            workload: None,
        },
    );
    g.set_traffic(a, traffic(50.0));

    // 需要カーブは0なので、要求量は入口の 50 ちょうど
    let r = tick(mission(0.0), g);
    assert_eq!(r.demand_rps, 0.0, "前提が崩れている（カーブが0でない）");
    assert!(
        (r.requested_rps - 50.0).abs() < 1e-9,
        "入口 50rps が要求量 {} になっている（注入の定義以外から作っている）",
        r.requested_rps
    );
    // 盤面の遍歴は要求量よりずっと大きい——ここを足して作っていたら上が通らない
    assert!(
        edge_flow_total(&r) > r.requested_rps * 2.0,
        "前提が崩れている（辺の流量合計 {} が要求量 {} を大きく超えていない）",
        edge_flow_total(&r),
        r.requested_rps
    );
}

/// 入口を複数ノードへ置いても、足されるのは1回ずつ（docs/25 §5）。
///
/// Cache と LB の両方に入口を置く。Cache のミスは LB へ流れて2段を通るが、数えるのは注入点だけ。
#[test]
fn several_entrances_are_each_counted_once() {
    let mut g = Graph::new();
    let c = g.add_node(cloudfront());
    let a = g.add_node(alb());
    let e = g.add_node(ec2());
    g.connect(c, a);
    g.connect(a, e);
    g.set_traffic(c, traffic(30.0));
    g.set_traffic(a, traffic(20.0));

    let r = tick(mission(0.0), g);
    assert!(
        (r.requested_rps - 50.0).abs() < 1e-9,
        "入口 30 + 20 が要求量 {} になっている",
        r.requested_rps
    );
    assert!(
        (r.injected_rps - 50.0).abs() < 1e-9,
        "注入量が {} になっている",
        r.injected_rps
    );
}

/// `requested - demand` が入口の合計（引き算で作らせないための別掲）。
#[test]
fn the_injected_amount_is_reported_without_making_anyone_subtract() {
    let mut g = Graph::new();
    let a = g.add_node(alb());
    g.add_node(ec2());
    g.set_traffic(a, traffic(12.5));

    let r = tick(mission(100.0), g);
    assert!(
        (r.requested_rps - (r.demand_rps + r.injected_rps)).abs() < 1e-9,
        "requested({}) が demand({}) + injected({}) と合わない",
        r.requested_rps,
        r.demand_rps,
        r.injected_rps
    );
    assert_eq!(r.injected_rps, 12.5, "入れた量がそのまま出ていない");
}

// =============================================================================
// 本命2: カーブに加算する（置き換えない・ジッタを掛けない）
// =============================================================================

/// カーブを置き換えない（docs/25 §4）。カーブ 100 の盤面に 50 を入れたら 150 になる。
#[test]
fn the_entrance_adds_to_the_curve_instead_of_replacing_it() {
    let build = |rps: Option<f64>| {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let e = g.add_node(ec2());
        g.connect(a, e);
        if let Some(rps) = rps {
            g.set_traffic(a, traffic(rps));
        }
        tick(mission(100.0), g)
    };
    let plain = build(None);
    let with_entrance = build(Some(50.0));

    // カーブの値は動かない（同じ seed・同じ tick なのでジッタも同じ）
    assert_eq!(
        plain.demand_rps, with_entrance.demand_rps,
        "入口がカーブそのものを動かしている"
    );
    // 足されている——`50.0` ちょうど（ジッタを掛けていない）
    assert!(
        (with_entrance.requested_rps - plain.requested_rps - 50.0).abs() < 1e-9,
        "カーブ {} に 50 を足して {} になっていない",
        plain.requested_rps,
        with_entrance.requested_rps
    );
    // 入口にジッタを掛けない（入れた量がそのまま観測できることが教材価値。掛ければ 0.95〜1.05 倍ずれる）
    assert_eq!(
        with_entrance.injected_rps, 50.0,
        "入口にジッタが掛かっている（入れた量がそのまま観測できない）"
    );
}

/// 入れた量は実際に段へ届く（`requested` に足すだけで終わらせない）。
///
/// 需要カーブ0の盤面に LB → EC2 を置き、入口だけで処理が発生することを見る。
#[test]
fn the_entrance_actually_reaches_the_stage() {
    let mut g = Graph::new();
    let a = g.add_node(alb());
    let e = g.add_node(ec2());
    g.connect(a, e);
    g.set_traffic(a, traffic(50.0));

    let r = tick(mission(0.0), g);
    assert!(
        (r.served_rps - 50.0).abs() < 1e-6,
        "入口の 50rps が処理されていない（served={}）",
        r.served_rps
    );
    let ec2_util = r
        .node_stats
        .iter()
        .find(|s| s.id == e)
        .map(|s| s.utilization)
        .expect("EC2 の観測が在る");
    assert!(
        ec2_util > 0.0,
        "入口を置いたのに下流のノードが1件も受けていない"
    );
}

/// Storage は直配信で受ける（docs/25 §4——Cache のオリジンとしてしか届かなかった段）。
#[test]
fn a_storage_takes_a_direct_entrance() {
    let mut g = Graph::new();
    let s = g.add_node(s3());
    g.set_traffic(s, traffic(40.0));

    let r = tick(mission(0.0), g);
    assert!((r.requested_rps - 40.0).abs() < 1e-9);
    assert!(
        (r.served_rps - 40.0).abs() < 1e-6,
        "Storage への直配信が処理されていない（served={}）",
        r.served_rps
    );
}

/// Cache はノード別に受ける——付けた1台がそのぶん多く受ける（docs/25 §4）。
#[test]
fn a_cache_takes_the_entrance_on_its_own_node() {
    let mut g = Graph::new();
    let c1 = g.add_node(cloudfront());
    let c2 = g.add_node(cloudfront());
    g.set_traffic(c1, traffic(100.0));

    let r = tick(mission(0.0), g);
    let util = |id: NodeId| {
        r.node_stats
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.utilization)
            .expect("観測が在る")
    };
    assert!(util(c1) > 0.0, "入口を付けた Cache が受けていない");
    assert_eq!(
        util(c2),
        0.0,
        "入口を付けていない Cache まで受けている（Cache はノード別のはず）"
    );
}

/// LB はプールなので、付けた1台だけが受けるわけではない（docs/25 §4）。
///
/// 画面の文言（`inflow_label` の「LBグループへの入力」）の根拠。per-LB 分離を入れるならここも変わる。
#[test]
fn an_entrance_on_a_load_balancer_feeds_the_whole_pool() {
    let mut g = Graph::new();
    let lb1 = g.add_node(alb());
    let lb2 = g.add_node(alb());
    let e = g.add_node(ec2());
    g.connect(lb1, e);
    g.connect(lb2, e);
    g.set_traffic(lb1, traffic(100.0));

    let r = tick(mission(0.0), g);
    let util = |id: NodeId| {
        r.node_stats
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.utilization)
            .expect("観測が在る")
    };
    assert!(
        util(lb2) > 0.0,
        "入口を付けていない LB が1件も受けていない（プールなら分配されるはず）"
    );
    assert_eq!(
        util(lb1),
        util(lb2),
        "LB段の分配が均等でない（段の仕様が変わっている）"
    );
}

// =============================================================================
// 本命3: 可用性に数える（`Job` と混ぜない）
// =============================================================================

/// 入口は可用性に数える（docs/25 §4）——`total_requests` に入る。
#[test]
fn the_entrance_counts_towards_availability() {
    let mut g = Graph::new();
    let a = g.add_node(alb());
    g.set_traffic(a, traffic(50.0));
    // 下流が無いので1件も処理できない——要求だけが立つ
    let mut sim = Simulation::new(mission(0.0), catalog(), g);
    sim.tick();
    let s = sim.summary();

    assert!(
        (s.total_requests - 50.0 * 60.0).abs() < 1e-6,
        "入口の 50rps が総要求に入っていない: {}",
        s.total_requests
    );
    assert_eq!(s.served_requests, 0.0, "前提が崩れている（処理できている）");
    assert!(
        s.availability_pct < 1.0,
        "入口が落ちているのに可用性が下がっていない: {}",
        s.availability_pct
    );
}

/// `Job`（内部負荷）とは混ざらない（docs/25 §4）。
///
/// `Job` は可用性の対象外で `total_requests` に入らず、入口は入る。
/// 同じ盤面に両方を置いて、増えるのが入口のぶんだけであることを見る。
#[test]
fn a_job_stays_out_of_the_request_count_but_an_entrance_goes_in() {
    let with_job = |entrance: bool| {
        let src = r#"(id: "t", title: "t", brief: "t", duration_min: 1, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [(service: "ec2", variant: "t3.micro")], edges: []),
           jobs: [(id: "batch", target: 0, rate_per_min: 600.0,
                   schedule: Window(from_min: 0, to_min: 1))],
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#;
        let m = Mission::from_ron(src).expect("ミッションが読める");
        let mut g = m.initial.to_graph();
        let a = g.add_node(alb());
        if entrance {
            g.set_traffic(a, traffic(10.0));
        }
        let mut sim = Simulation::new(m, catalog(), g);
        let r = sim.tick();
        (r, sim.summary())
    };

    let (plain, plain_sum) = with_job(false);
    assert!(
        plain.job_flows.iter().any(|(_, rps)| *rps > 0.0),
        "前提が崩れている（ジョブが走っていない）"
    );
    assert_eq!(
        plain_sum.total_requests, 0.0,
        "ジョブ（内部負荷）が総要求に入っている"
    );
    assert_eq!(plain.requested_rps, 0.0, "ジョブが要求量に入っている");

    let (with, with_sum) = with_job(true);
    assert_eq!(
        with.requested_rps, 10.0,
        "入口のぶんだけが要求量になっていない"
    );
    assert!(
        (with_sum.total_requests - 10.0 * 60.0).abs() < 1e-6,
        "入口が総要求に入っていない: {}",
        with_sum.total_requests
    );
}

// =============================================================================
// 本命4: 入口が無ければ既存と1ビットも変わらない（ゴールデン不変の根拠）
// =============================================================================

/// 入口を1つも置かなければ、結果は1ビットも動かない（docs/25 §5）。
///
/// ゴールデン（`golden.rs`）が動かないことの根拠——足すのは `+ 0.0` だけなので、丸めも含めて厳密に一致する。
#[test]
fn a_board_without_entrances_reports_exactly_what_it_did_before() {
    let build = || {
        let mut g = Graph::new();
        let c = g.add_node(cloudfront());
        let a = g.add_node(alb());
        let e = g.add_node(ec2());
        let s = g.add_node(s3());
        g.connect(c, a);
        g.connect(c, s);
        g.connect(a, e);
        g
    };
    let r = tick(mission(300.0), build());
    // 要求量はカーブそのもの（`x + 0.0` は厳密に `x`）
    assert_eq!(
        r.requested_rps, r.demand_rps,
        "入口が無いのに要求量がカーブとずれている"
    );
    assert_eq!(r.injected_rps, 0.0);
    assert_eq!(
        r.dropped_rps,
        (r.demand_rps - r.served_rps).max(0.0),
        "残差の基準が変わっている"
    );
}

/// 使えない rps は入口として扱わない（`TrafficSource::is_valid` の1本）。
///
/// 画面は `parse_rps` で止めるが、保存を手で書けば入りうる。NaN は全体の数を丸ごと壊す。
#[test]
fn an_unusable_rps_is_not_an_entrance() {
    for bad in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let e = g.add_node(ec2());
        g.connect(a, e);
        g.set_traffic(a, traffic(bad));

        let r = tick(mission(100.0), g);
        assert_eq!(r.injected_rps, 0.0, "{bad} を入口として数えている");
        assert!(
            r.requested_rps.is_finite(),
            "{bad} が要求量を壊している: {}",
            r.requested_rps
        );
        assert_eq!(
            r.requested_rps, r.demand_rps,
            "{bad} が要求量に混ざっている"
        );
    }
}

// =============================================================================
// 本命5: v1 対象外の Role に付いていても壊れない
// =============================================================================

/// 受けられない Role に付いていても壊れない（docs/25 §4）。
///
/// 画面（`game_app` の `play::ui::sim_section::traffic_support`）は欄を出さないが、保存を手で書けば
/// 入りうる。要求量にも足さない——足すと、注入しない量が「必ず落ちる要求」として可用性を下げる。
#[test]
fn an_entrance_on_a_role_the_tick_cannot_receive_is_ignored() {
    for service in [ec2(), lambda(), sqs(), rds()] {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let other = g.add_node(service.clone());
        g.connect(a, other);
        g.set_traffic(other, traffic(50.0));

        let r = tick(mission(100.0), g);
        assert_eq!(
            r.injected_rps, 0.0,
            "{} に付けた入口を注入している",
            service.service
        );
        assert_eq!(
            r.requested_rps, r.demand_rps,
            "{} に付けた入口が要求量に入っている",
            service.service
        );
    }
}

/// カタログで解決できないノードに付いていても壊れない（シムに参加していない）。
#[test]
fn an_entrance_on_a_node_the_catalog_cannot_resolve_is_ignored() {
    let mut g = Graph::new();
    let a = g.add_node(alb());
    let ghost = g.add_node(ServiceRef::new("quantum-computer", "q1"));
    g.set_traffic(ghost, traffic(50.0));
    g.set_traffic(a, traffic(10.0));

    let r = tick(mission(0.0), g);
    assert_eq!(
        r.injected_rps, 10.0,
        "解決できないノードの入口まで数えている"
    );
}

// =============================================================================
// 入口の定義は1本（画面もシムもここを読む）
// =============================================================================

/// `injected_traffic` が入口の定義そのもの（docs/25 §5）。
///
/// 画面の需要カーブもシムの `requested_rps` もこれを読む（別々に数えると、グラフと数字が食い違う）。
#[test]
fn the_entrance_definition_is_one_function() {
    let mut g = Graph::new();
    let a = g.add_node(alb());
    let c = g.add_node(cloudfront());
    let e = g.add_node(ec2()); // 受けられない Role
    g.set_traffic(a, traffic(10.0));
    g.set_traffic(c, traffic(20.0));
    g.set_traffic(e, traffic(30.0));

    let listed = sim_core::injected_traffic(&g, &catalog());
    assert_eq!(
        listed,
        vec![(a, 10.0), (c, 20.0)],
        "入口の一覧が定義どおりでない"
    );
    assert_eq!(sim_core::injected_total(&g, &catalog()), 30.0);
    // シムが読むのも同じ数
    assert_eq!(tick(mission(0.0), g).injected_rps, 30.0);
}

/// シナリオの需要がどこへ入るかの答えは、実際に負荷が掛かる建物と同じ（docs/61 §3.4）。
///
/// 画面はこの答えで「入口」の印を出す——配り方とずれると、何も来ない建物を入口と言う。
#[test]
fn the_demand_enters_exactly_where_the_definition_says() {
    let boards: [(&str, Vec<ServiceRef>); 7] = [
        ("LB 1つ", vec![alb(), ec2()]),
        ("LB 2つ", vec![alb(), alb()]),
        ("CDN が在れば LB には直に来ない", vec![alb(), cloudfront()]),
        ("CDN 2つ", vec![cloudfront(), alb(), cloudfront()]),
        (
            "アプリ層のキャッシュは入口にならない",
            vec![ServiceRef::new("inapp-cache", "basic"), alb()],
        ),
        ("S3 だけ", vec![s3()]),
        ("計算と DB だけ", vec![ec2(), rds()]),
    ];
    for (what, services) in boards {
        let mut g = Graph::new();
        for s in services {
            g.add_node(s);
        }
        let catalog = catalog_with_in_app_cache();
        let says = sim_core::demand_entrances(&g, &catalog);
        let r = Simulation::new(mission(100.0), catalog, g).tick();
        // 辺が無いので、負荷が掛かるのは外から直に来た建物だけ
        let loaded: Vec<NodeId> = r
            .node_stats
            .iter()
            .filter(|s| s.utilization > 0.0)
            .map(|s| s.id)
            .collect();
        assert_eq!(says, loaded, "{what}: 答えと、負荷が掛かった建物が違う");
    }
}

/// CDN の後ろの LB は、流れて来ても入口ではない——外から直に来るのは CDN だけ
#[test]
fn a_load_balancer_behind_a_cdn_is_not_where_the_demand_enters() {
    let mut g = Graph::new();
    let (cdn, lb) = (g.add_node(cloudfront()), g.add_node(alb()));
    assert!(g.connect(cdn, lb), "前提: つながる");
    assert_eq!(sim_core::demand_entrances(&g, &catalog()), [cdn]);
    let r = tick(mission(100.0), g);
    assert!(util_of(&r, lb) > 0.0, "前提: LB にも流れている");
}

/// 受けられるかの表はシムが持つ（docs/25 §4）。
///
/// サービス単位で持つ（docs/46 §10）——`Role::Cache` には CloudFront（外から叩ける）と
/// ElastiCache（VPC の中からしか叩けない）が同居するので、Role では決められない。
///
/// 画面（`game_app` の `play::ui::sim_section::traffic_support`）はこれを写すだけで、
/// 一致は `game_app` の `tests/sim_inputs.rs` が見る。
#[test]
fn the_sim_declares_which_services_take_an_entrance() {
    let c = Catalog::slice_default();
    for id in ["cloudfront", "alb", "s3"] {
        let def = c.service(id).expect(id);
        assert!(
            sim_core::accepts_traffic(def),
            "{id} が入口を受けられないことになっている"
        );
    }
    for id in ["ec2", "asg", "fargate", "lambda", "sqs", "rds"] {
        let def = c.service(id).expect(id);
        assert!(
            !sim_core::accepts_traffic(def),
            "{id} が v1 で受けられることになっている（注入する段が無い）"
        );
    }
}

/// 需要を先に受けるのは「エッジのキャッシュ」だけ（docs/46 §10）。
///
/// `Role::Cache` であることと需要を横取りすることは別——アプリ層のキャッシュ（ElastiCache）を
/// 足しても入口の量は変わらない。
#[test]
fn only_an_edge_cache_takes_the_demand_before_the_load_balancer() {
    let c = Catalog::slice_default();
    assert!(
        c.service("cloudfront").expect("cloudfront").edge_cache,
        "CDN が需要を先に受けないことになっている"
    );
    // CDN 以外は1つも宣言していない——宣言し忘れが黙って入口になる形を作らない
    let edges: Vec<&str> = c
        .services
        .iter()
        .filter(|d| d.edge_cache)
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(edges, ["cloudfront"], "需要を先に受ける宣言が増えている");
}

// ============================================================================
// 入口ではない Cache（docs/46 §10・段1）
// ============================================================================

/// `Role::Cache` だが入口ではないサービスを、カタログへ足さずに作る。
///
/// 見るのは「見分け方」だけ（docs/46 §10 段1）。
fn in_app_cache() -> sim_core::catalog::ServiceDef {
    let mut def = Catalog::slice_default()
        .service("cloudfront")
        .expect("cloudfront")
        .clone();
    def.id = "inapp-cache".to_string();
    def.name = "In-App Cache (test)".to_string();
    // Role は Cache のまま、2つの宣言だけ false
    def.accepts_traffic = false;
    def.edge_cache = false;
    def
}

fn catalog_with_in_app_cache() -> Catalog {
    let mut c = Catalog::slice_default();
    c.services.push(in_app_cache());
    c
}

/// CDN が在るときだけ LB への流入が置き換わる（docs/46 §10）。
///
/// `served` では見えない（エッジでも LB 経由でも「捌けた」は同じ）。見るのは「奥の建物に届いた量」
/// ——CDN の存在意義はそこにある（負荷の所在）。
#[test]
fn only_a_cdn_replaces_the_flow_into_the_load_balancer() {
    let c = Catalog::slice_default();
    assert!(
        depth_load(&c, Some("cloudfront")) < depth_load(&c, None),
        "⚠️ **CDN を置いても奥の建物に届く量が減っていない**（{} 対 {}）",
        depth_load(&c, Some("cloudfront")),
        depth_load(&c, None)
    );
}

/// アプリ層のキャッシュを足しても、入口の量も LB の流入も変わらない（docs/46 §10）。
///
/// 盤面のどこに置いても入口を横取りしない（段1 の受入条件）。
#[test]
fn adding_an_in_app_cache_does_not_change_the_demand_or_the_flow() {
    let c = catalog_with_in_app_cache();
    let plain = lb_only_report(&c, None);
    let with_cache = lb_only_report(&c, Some("inapp-cache"));
    assert_eq!(
        with_cache.requested_rps, plain.requested_rps,
        "⚠️ **入口の量が変わった**"
    );
    assert_eq!(
        depth_load(&c, Some("inapp-cache")),
        depth_load(&c, None),
        "⚠️ **奥の建物に届く量が変わった**（アプリ層のキャッシュが需要を横取りしている）"
    );
}

/// 入口にできるかもサービス単位——`Role::Cache` だから入口、にしない。
#[test]
fn an_in_app_cache_is_not_offered_as_an_entrance() {
    let def = in_app_cache();
    assert_eq!(def.role, Role::Cache, "前提: Role は Cache のまま");
    assert!(
        !sim_core::accepts_traffic(&def),
        "⚠️ **Role::Cache というだけで入口にできることになっている**"
    );
}

/// 奥の建物（EC2）に届いた量——負荷の所在を1つの数で見る。
fn depth_load(catalog: &Catalog, front: Option<&str>) -> f64 {
    let (report, ec2) = lb_report(catalog, front);
    report
        .edge_flows
        .iter()
        .filter(|(_, to, _)| *to == ec2)
        .map(|(_, _, v)| *v)
        .sum()
}

/// LB 1台の盤面を1tick回す。`front` を指定するとその手前に1台置いて繋ぐ。
fn lb_only_report(catalog: &Catalog, front: Option<&str>) -> TickReport {
    lb_report(catalog, front).0
}

fn lb_report(catalog: &Catalog, front: Option<&str>) -> (TickReport, NodeId) {
    let mut g = Graph::new();
    let lb = g.add_node(ServiceRef::new("alb", "default"));
    let ec2 = g.add_node(ServiceRef::new("ec2", "t3.micro"));
    g.connect(lb, ec2);
    if let Some(id) = front {
        let variant = catalog.service(id).expect(id).default_variant.clone();
        let f = g.add_node(ServiceRef::new(id, &variant));
        g.connect(f, lb);
    }
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 5, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 60.0)],
        initial: (nodes: [(service: "alb", variant: "default")], edges: []),
        clear: (budget_usd: 100000.0, p95_ms: 100000.0, availability_pct: 0.0),
    )"#;
    let m = Mission::from_ron(ron).expect("ミッション");
    (Simulation::new(m, catalog.clone(), g).tick(), ec2)
}

/// アプリ層のキャッシュが DB の負荷を減らす（docs/46 段4）。
///
/// 「DB が詰まる → 手前にキャッシュ」が成立するかを1つの数で見る。
#[test]
fn an_app_layer_cache_takes_load_off_the_database() {
    let c = Catalog::slice_default();
    let db_load = |with_cache: bool| -> f64 {
        let mut g = Graph::new();
        let lb = g.add_node(ServiceRef::new("alb", "default"));
        let ec2 = g.add_node(ServiceRef::new("ec2", "t3.micro"));
        let rds = g.add_node(ServiceRef::new("rds", "db.t3.small"));
        g.connect(lb, ec2);
        if with_cache {
            let cache = g.add_node(ServiceRef::new("elasticache", "cache.t3.micro"));
            g.connect(ec2, cache);
            g.connect(cache, rds);
        } else {
            g.connect(ec2, rds);
        }
        let ron = r#"(
            id: "t", title: "T", brief: "B",
            duration_min: 5, seed: 1, par_changes: 1,
            demand: [(t_min: 0, rps: 60.0)],
            initial: (nodes: [(service: "alb", variant: "default")], edges: []),
            clear: (budget_usd: 100000.0, p95_ms: 100000.0, availability_pct: 0.0),
        )"#;
        let m = Mission::from_ron(ron).expect("ミッション");
        let r = Simulation::new(m, c.clone(), g).tick();
        r.edge_flows
            .iter()
            .filter(|(_, to, _)| *to == rds)
            .map(|(_, _, v)| *v)
            .sum()
    };
    let plain = db_load(false);
    let cached = db_load(true);
    assert!(plain > 0.0, "前提: キャッシュ無しでは DB に届いている");
    assert!(
        cached < plain,
        "⚠️ **キャッシュを挟んでも DB の負荷が減っていない**（{cached} 対 {plain}）"
    );
}

// =============================================================================
// アプリ層キャッシュの容量は盤面で共有（docs/46 §12.11）
// =============================================================================

/// `ALB → EC2 × workers →（キャッシュ）→ RDS` を1tick回した結果。
struct CacheBoard {
    report: TickReport,
    db: NodeId,
    cache: Option<NodeId>,
    workers: Vec<NodeId>,
}

impl CacheBoard {
    /// DB に差し出された負荷（利用率）。
    fn db_util(&self) -> f64 {
        util_of(&self.report, self.db)
    }

    /// ワーカーが実際に処理した量の合計（rps）。期待値を式で決め打ちしないため、
    /// 需要のジッタ込みの実測値をここから作る
    fn worker_out(&self) -> f64 {
        self.report
            .edge_flows
            .iter()
            .filter(|(_, to, _)| self.workers.contains(to))
            .map(|(_, _, v)| *v)
            .sum()
    }
}

/// `ALB → EC2 × workers →（キャッシュ）→ RDS` を1tick回す。
///
/// `calls_per_request` は RDS へ向かう辺に載せる——キャッシュの有無でその辺が `EC2 → RDS` と
/// `キャッシュ → RDS` に入れ替わるので、どちらでも同じ倍率にする（シムは `db_targets` を
/// 辺の定義から引くので、片方に載せ忘れると比較が倍率違いになる）。
fn app_cache_board(
    workers: usize,
    calls_per_request: f64,
    cache_variant: Option<&str>,
    demand_rps: f64,
) -> CacheBoard {
    app_cache_board_with(
        &catalog(),
        workers,
        calls_per_request,
        cache_variant,
        demand_rps,
    )
}

fn app_cache_board_with(
    cat: &Catalog,
    workers: usize,
    calls_per_request: f64,
    cache_variant: Option<&str>,
    demand_rps: f64,
) -> CacheBoard {
    let mut g = Graph::new();
    let lb = g.add_node(alb());
    let db = g.add_node(rds());
    let spec = sim_core::EdgeSpec {
        calls_per_request,
        workload: None,
    };
    let cache = cache_variant.map(|v| {
        let c = g.add_node(ServiceRef::new("elasticache", v));
        g.connect(c, db);
        g.set_edge_spec(c, db, spec);
        c
    });
    let mut ids = Vec::new();
    for _ in 0..workers {
        // 1台では出せない量を出すために `t3.small`（220rps）を並べる
        let w = g.add_node(ServiceRef::new("ec2", "t3.small"));
        g.connect(lb, w);
        match cache {
            Some(c) => {
                g.connect(w, c);
            }
            None => {
                g.connect(w, db);
                g.set_edge_spec(w, db, spec);
            }
        }
        ids.push(w);
    }
    CacheBoard {
        report: Simulation::new(mission(demand_rps), cat.clone(), g).tick(),
        db,
        cache,
        workers: ids,
    }
}

fn util_of(r: &TickReport, id: NodeId) -> f64 {
    r.node_stats
        .iter()
        .find(|n| n.id == id)
        .expect("盤面に在るノード")
        .utilization
}

/// キャッシュの上限はカタログが正。試験に書き写すと正が2つになるので引いて使う
fn cache_capacity(variant: &str) -> f64 {
    catalog()
        .resolve(&ServiceRef::new("elasticache", variant))
        .expect("カタログに在るvariant")
        .1
        .capacity_rps
}

/// キャッシュを抜けて DB に届いた割合（＝シム内部の `db_pass`）。
///
/// 辺の流量では測れない——`edge_flows` は DB の残容量で頭打ちにした後の値（`flow × ratio`）で、
/// DB を飽和させるとどの構成も同じ数になる。利用率は頭打ちを持たないので、キャッシュ有りの
/// 利用率を無しの利用率で割ると、需要・ジッタ・呼び出し倍率が約分されて `db_pass` だけが残る。
fn db_pass_ratio(
    workers: usize,
    calls_per_request: f64,
    cache_variant: &str,
    demand_rps: f64,
) -> f64 {
    let with = app_cache_board(workers, calls_per_request, Some(cache_variant), demand_rps);
    let without = app_cache_board(workers, calls_per_request, None, demand_rps);
    with.db_util() / without.db_util()
}

/// 1つのキャッシュにぶら下がる worker の呼び出しは合算されて上限に当たる
/// （docs/46 §12.11）。
///
/// 飽和を worker ごとに判定すると、台数を増やすほどキャッシュが大きくなる（4台で
/// `cache.t3.micro` が実質 16000rps）。1台ぶんの呼び出し（2100rps）は上限（4000rps）に
/// 届かないので、合算していなければこの試験は動かない。
#[test]
fn workers_share_one_cache_so_their_calls_add_up_to_saturation() {
    // 1台ぶん = 210rps × 10回 = 2100 呼び出し（上限 4000 の内側）
    let one = db_pass_ratio(1, 10.0, "cache.t3.micro", 200.0);
    // 4台ぶん = 840rps × 10回 = 8400 呼び出し（上限 4000 を超える）
    let four = db_pass_ratio(4, 10.0, "cache.t3.micro", 800.0);
    assert!(
        (one - 0.2).abs() < 1e-6,
        "前提: 1台では飽和せず、ミス率（1 - 0.8）がそのまま抜ける（実際: {one}）"
    );
    assert!(
        four > one + 0.05,
        "⚠️ **台数を増やしても合算で飽和していない**——\
         キャッシュが worker ごとに容量を持っている（{four} 対 {one}）"
    );
}

/// 1台の worker でも、呼び出しを増やせばキャッシュは飽和する（docs/46 §12.11）。
///
/// 1台なら「worker ごと」と「合算」が同じ数なので、合算の検査ではない。二相化の①③を書き間違えて
/// 飽和そのものを落としたときに、ここが最初に落ちる。
#[test]
fn one_worker_calling_often_enough_saturates_the_cache_on_its_own() {
    // 210rps × 10回 = 2100 呼び出し（上限の内側）
    let light = db_pass_ratio(1, 10.0, "cache.t3.micro", 200.0);
    // 210rps × 40回 = 8400 呼び出し（上限の外）
    let heavy = db_pass_ratio(1, 40.0, "cache.t3.micro", 200.0);
    assert!(
        (light - 0.2).abs() < 1e-6,
        "前提: 上限の内側ではミス率がそのまま抜ける（実際: {light}）"
    );
    assert!(
        heavy > light + 0.05,
        "⚠️ **上限を超えても抜ける量が増えていない**——\
         溢れたぶんがミス扱いになっていない（{heavy} 対 {light}）"
    );
}

/// 大きい variant ほど DB に残す負荷が少ない（docs/46 §12.11）。
///
/// 容量だけを分離した比較ではない——ElastiCache の variant は `capacity_rps` と `hit_ratio` が
/// 一緒に動く（4000/0.8・8000/0.85・20000/0.9）。固定するのはゲーム上の序列（「大きいのに
/// 替えたら DB が楽になる」）。容量だけは上の2本（台数・呼び出し回数）が見る。
///
/// 2つの荷重で見る——溢れる荷重（容量が効く）と溢れない荷重（`hit_ratio` だけが効く）。
/// 片方だけだと、もう片方を落としても通る（溢れる側だけだと `hit_ratio` を一律にする変異が残る）。
///
/// `hit_ratio` を変えて序列が崩れたら、カタログ側の再検討として扱う（閾値をゆるめて通さない）。
#[test]
fn a_bigger_cache_variant_leaves_less_load_on_the_database() {
    // 溢れる荷重（840rps × 10回 = 8400 呼び出し）。上限 4000/8000/20000 をまたぐ
    let over = |cache: Option<&str>| app_cache_board(4, 10.0, cache, 800.0).db_util();
    // 溢れない荷重（840rps × 1回）。どの variant も上限の内側なので
    // 差が付くのは `hit_ratio` だけになる
    let under = |cache: Option<&str>| app_cache_board(4, 1.0, cache, 800.0).db_util();
    for (label, load) in [
        ("溢れる荷重", &over as &dyn Fn(Option<&str>) -> f64),
        ("溢れない荷重", &under),
    ] {
        let none = load(None);
        let micro = load(Some("cache.t3.micro"));
        let small = load(Some("cache.t3.small"));
        let large = load(Some("cache.m5.large"));
        assert!(
            none > micro,
            "{label}: ⚠️ **キャッシュを挟んでも DB 負荷が下がっていない**（{micro} 対 {none}）"
        );
        assert!(
            micro > small,
            "{label}: ⚠️ **序列が崩れている**: \
             cache.t3.small が cache.t3.micro より悪い（{small} 対 {micro}）"
        );
        assert!(
            small > large,
            "{label}: ⚠️ **序列が崩れている**: \
             cache.m5.large が cache.t3.small より悪い（{large} 対 {small}）"
        );
    }
}

/// キャッシュの利用率は全 worker の合算（docs/46 §12.11・欠陥2）。
///
/// worker ごとに `push` すると、表示側の `max` が「一番多く投げた worker の取り分」しか見せない
/// （4台で 210% 詰まっているのに 52.5% と出て、過負荷アイコンも点かない）。
#[test]
fn the_cache_utilization_adds_up_instead_of_showing_the_largest_worker() {
    let b = app_cache_board(4, 10.0, Some("cache.t3.micro"), 800.0);
    let cache = b.cache.expect("キャッシュを置いた");
    // 実測の処理量から作る（需要のジッタを試験側の式に持ち込まない）
    let expected = b.worker_out() * 10.0 / cache_capacity("cache.t3.micro");
    let util = util_of(&b.report, cache);
    assert!(
        expected > 2.0,
        "前提: 合算すれば上限の2倍を超える構成になっている（実際: {expected}）"
    );
    assert!(
        (util - expected).abs() < 1e-9,
        "⚠️ **利用率が合算になっていない**（{util} 対 期待 {expected}）——\
         worker ごとの最大値なら {} 付近になる",
        expected / 4.0
    );
    let stat = b
        .report
        .node_stats
        .iter()
        .find(|n| n.id == cache)
        .expect("キャッシュのノード状態");
    assert!(
        stat.overloaded,
        "⚠️ **合算で上限を超えているのに過負荷になっていない**（利用率 {util}）"
    );
}

/// 従量課金付きの ElastiCache を持つ試験専用カタログ。
///
/// 出荷カタログの ElastiCache は稼働時間だけなので、受け取った量への課金を観測できない。
/// `Received` の課金を足し忘れる／二重に積む事故を捕まえるため、単価1.0の明細を1本だけ持たせる。
fn catalog_with_metered_cache() -> Catalog {
    Catalog::from_ron(
        r#"(
        provider: "aws", as_of: "", sources: [],
        services: [
            (id: "alb", name: "ALB", role: LoadBalancer, default_variant: "default", variants: [(
                id: "default", capacity_rps: 1000.0, base_latency_ms: 2.0)]),
            (id: "ec2", name: "EC2", role: Compute, default_variant: "t3.small", variants: [(
                id: "t3.small", capacity_rps: 220.0, base_latency_ms: 18.0)]),
            (id: "elasticache", name: "EC$", role: Cache, default_variant: "cache.t3.micro", variants: [(
                id: "cache.t3.micro", capacity_rps: 4000.0, base_latency_ms: 1.0, hit_ratio: 0.8,
                pricing: [(
                    component_id: "requests", meter: PerRequest, usage_basis: Received,
                    rate_usd: 1.0, quantity_per_rate: 1.0, unit_label: "リクエスト")])]),
            (id: "rds", name: "RDS", role: Database, default_variant: "db.t3.small", variants: [(
                id: "db.t3.small", capacity_rps: 500.0, base_latency_ms: 5.0)]),
        ])"#,
    )
    .expect("試験用カタログが読める")
}

/// 二相化で課金の総額は動かない（docs/46 §12.11）。
///
/// 合計を1回課金する形でも、worker ごとの寄与を足す形と同じ量になる。
/// ②で合算して課金しつつ③でも課金すると倍になる——それを捕まえる番人。
#[test]
fn splitting_the_load_across_workers_does_not_change_what_the_cache_is_charged() {
    let cat = catalog_with_metered_cache();
    // 需要は1台ぶんに収める（`t3.small` は 220rps まで）——変わるのが「何台に割ったか」だけになるように
    let charged = |workers: usize| -> (f64, f64) {
        let b = app_cache_board_with(&cat, workers, 40.0, Some("cache.t3.micro"), 200.0);
        let amount: f64 = b
            .report
            .cost_breakdown
            .iter()
            .filter(|l| l.component_id == "requests")
            .map(|l| l.amount_usd)
            .sum();
        // 課金の基準は受け取った量＝処理量 × 呼び出し倍率 × 60秒
        (amount, b.worker_out() * 40.0 * 60.0)
    };
    // 積む順が変われば最下位ビットは動きうるので、比較は相対誤差で見る
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
    let (one_amount, one_expected) = charged(1);
    let (four_amount, four_expected) = charged(4);
    assert!(
        one_expected > 0.0 && close(one_expected, four_expected),
        "前提: 1台と4台で盤面全体の呼び出し量が揃っている（{one_expected} 対 {four_expected}）"
    );
    assert!(
        close(one_amount, one_expected),
        "⚠️ **1台の課金が受け取った量と合っていない**（{one_amount} 対 {one_expected}）"
    );
    assert!(
        close(four_amount, four_expected),
        "⚠️ **台数を割ったら課金の総額が変わった**（{four_amount} 対 {four_expected}）——\
         ②の合算と③の配り戻しの両方で課金していないか"
    );
}

// =============================================================================
// アプリ層キャッシュは Serverless にも効く（docs/48）
// =============================================================================

/// カタログからワーカーになれるサービスを集める（`Compute` と `Serverless`）。
///
/// 起点はカタログの項目（docs/47 §5.1）——名前を直書きすると、次に足したサービスが番人の外に
/// 落ちる（docs/46 §12.8 の「鳴らない番人」）。
fn worker_services(c: &Catalog) -> Vec<ServiceRef> {
    services_where(c, &|d| matches!(d.role, Role::Compute | Role::Serverless))
}

/// カタログからアプリ層のキャッシュを集める（`Role::Cache` かつ入口ではないもの）。
fn app_cache_services(c: &Catalog) -> Vec<ServiceRef> {
    services_where(c, &|d| d.role == Role::Cache && !d.edge_cache)
}

fn services_where(c: &Catalog, f: &dyn Fn(&ServiceDef) -> bool) -> Vec<ServiceRef> {
    c.services
        .iter()
        .filter(|d| f(d))
        .map(|d| ServiceRef::new(&d.id, &d.default_variant))
        .collect()
}

/// `ALB → ワーカー →（キャッシュ）→ RDS` を1tick回し、DB に届いた量（rps）を返す。
///
/// DB 宛の辺を全部足す——キャッシュの有無で `ワーカー → DB` と `キャッシュ → DB` が入れ替わる。
fn db_inflow(worker: &ServiceRef, cache: Option<&ServiceRef>) -> f64 {
    let c = catalog();
    let mut g = Graph::new();
    let lb = g.add_node(alb());
    let w = g.add_node(worker.clone());
    let db = g.add_node(rds());
    g.connect(lb, w);
    match cache {
        Some(cache) => {
            let id = g.add_node(cache.clone());
            g.connect(w, id);
            g.connect(id, db);
        }
        None => {
            g.connect(w, db);
        }
    }
    let r = Simulation::new(mission(200.0), c, g).tick();
    r.edge_flows
        .iter()
        .filter(|(_, to, _)| *to == db)
        .map(|(_, _, v)| *v)
        .sum()
}

/// `LB → ワーカー → キャッシュ → DB` はワーカーの種類を問わず効く（docs/48 §1・docs/46 §13.3 の読みの検証）。
///
/// 本命は Serverless——`workers` は `Compute | Serverless` の両方を集めるので効くはず、を
/// コードの読みで済ませない。カタログを起点に回すので、ワーカーを足した日にここが先に鳴る。
///
/// わざと壊して落ちることを見る: 段3 の `app_caches` の Role 絞りを `Compute` だけへ戻す。
#[test]
fn an_app_layer_cache_takes_load_off_the_database_for_every_kind_of_worker() {
    let c = catalog();
    let workers = worker_services(&c);
    let caches = app_cache_services(&c);
    // 土台が消えたら鳴らない番人になるので、前提のほうを先に言う
    let role_of = |r: &ServiceRef| c.service(&r.service).expect("カタログに在る").role;
    assert!(
        workers.iter().any(|w| role_of(w) == Role::Compute)
            && workers.iter().any(|w| role_of(w) == Role::Serverless),
        "土台: Compute と Serverless が両方カタログに要る"
    );
    assert!(!caches.is_empty(), "土台: アプリ層のキャッシュが要る");

    for w in &workers {
        let plain = db_inflow(w, None);
        assert!(
            plain > 0.0,
            "前提: {} はキャッシュ無しで DB に届いている（実際 {plain}）",
            w.service
        );
        for cache in &caches {
            let cached = db_inflow(w, Some(cache));
            // 「減った」だけでは足りない——キャッシュ越しの DB が `db_targets` から落ちると
            // DB 到達量が 0 になり、それも「減った」を満たす。ミス率ちょうどまで見る
            // （`hit_ratio` はカタログから引く）
            let hit = c
                .resolve(cache)
                .expect("カタログに在る variant")
                .1
                .hit_ratio;
            let expected = plain * (1.0 - hit);
            assert!(
                (cached - expected).abs() <= 1e-9 * expected.abs().max(1.0),
                "⚠️ **{} → {} を挟んだときの DB 負荷がミス率と合わない**\
                 （{cached} 対 期待 {expected}／キャッシュ無し {plain}）——\
                 **0 なら段3 の `app_caches` がこのワーカーを見ておらず、\
                 キャッシュ越しの DB が呼び先から落ちている**",
                w.service,
                cache.service
            );
            assert!(
                cached < plain,
                "前提: {} の `hit_ratio` が 0 でない（{cached} 対 {plain}）",
                cache.service
            );
        }
    }
}

// =============================================================================
// キャッシュの線に流量が乗る（docs/48 §9）
// =============================================================================

/// 1本の辺の流量（同じ辺が複数回積まれていても足す）。
fn flow_on(r: &TickReport, from: NodeId, to: NodeId) -> f64 {
    r.edge_flows
        .iter()
        .filter(|(f, t, _)| *f == from && *t == to)
        .map(|(_, _, v)| *v)
        .sum()
}

/// カタログから `hit_ratio` を引く（試験に書き写すと正が2つになる）。
fn cache_hit_ratio(cache: &ServiceRef) -> f64 {
    catalog()
        .resolve(cache)
        .expect("カタログに在る variant")
        .1
        .hit_ratio
}

/// `ALB → ワーカー → キャッシュ → RDS` を1tick回し、
/// (`ワーカー → キャッシュ`, `キャッシュ → DB`, `ワーカー → DB`) の流量を返す。
///
/// 3本目は盤面に無い辺——そこに何か出ていたら絵が嘘をついている。
fn cache_path_flows(worker: &ServiceRef, cache: &ServiceRef) -> (f64, f64, f64) {
    let mut g = Graph::new();
    let lb = g.add_node(alb());
    let w = g.add_node(worker.clone());
    let db = g.add_node(rds());
    let cid = g.add_node(cache.clone());
    g.connect(lb, w);
    g.connect(w, cid);
    g.connect(cid, db);
    let r = Simulation::new(mission(200.0), catalog(), g).tick();
    (
        flow_on(&r, w, cid),
        flow_on(&r, cid, db),
        flow_on(&r, w, db),
    )
}

/// キャッシュを挟んだ経路は、キャッシュの2本の辺に出る（docs/48 §9）。
///
/// 負荷が合っていることは、絵が合っていることを保証しない——キャッシュ越しの DB 流量を
/// 盤面に無い `ワーカー → DB` で積んでも、利用率と課金は正しく、負荷の番人は緑のまま。
///
/// 固定するのは3つ:
///
/// 1. `ワーカー → キャッシュ` に投げた呼び出し量が出る（0 ではない）
/// 2. `キャッシュ → DB` にミスして抜けた量が出る（0 ではない）
/// 3. 2 は 1 × ミス率（`1 - hit_ratio`）——どちらか一方へ寄せていない
///
/// わざと壊して落ちることを見る: 段3 の DB 流量の積み先（`sim/database.rs`）を
/// `t.via_cache.unwrap_or(*c_id)` から `*c_id` へ戻す。
#[test]
fn the_flow_through_a_cache_shows_up_on_both_of_its_edges() {
    let c = catalog();
    let workers = worker_services(&c);
    let caches = app_cache_services(&c);
    // 土台が消えたら鳴らない番人になるので、前提のほうを先に言う
    let role_of = |r: &ServiceRef| c.service(&r.service).expect("カタログに在る").role;
    assert!(
        workers.iter().any(|w| role_of(w) == Role::Compute)
            && workers.iter().any(|w| role_of(w) == Role::Serverless),
        "土台: Compute と Serverless が両方カタログに要る"
    );
    assert!(!caches.is_empty(), "土台: アプリ層のキャッシュが要る");

    for w in &workers {
        for cache in &caches {
            let (into_cache, to_db, direct) = cache_path_flows(w, cache);
            assert!(
                into_cache > 0.0,
                "⚠️ **{} → {} の線に流量が1つも出ていない**——\
                 **キャッシュは呼ばれているのに（利用率は点く）、絵が動かない**",
                w.service,
                cache.service
            );
            assert!(
                to_db > 0.0,
                "⚠️ **{} → RDS の線に流量が1つも出ていない**——\
                 **ミスは DB へ抜けているのに、その線が動かない**",
                cache.service
            );
            assert_eq!(
                direct, 0.0,
                "⚠️ **盤面に無い {} → RDS に流量が出ている**（{direct} rps）——\
                 **キャッシュ経由の量を worker の id で積んでいる**",
                w.service
            );
            // 「両方に出ている」だけでは足りない——同じ量を2本に載せていても通る。
            // ミス率ちょうどまで見る（`hit_ratio` はカタログから引く）
            let expected = into_cache * (1.0 - cache_hit_ratio(cache));
            assert!(
                (to_db - expected).abs() <= 1e-9 * expected.abs().max(1.0),
                "⚠️ **{} → {} → RDS の量がミス率と合わない**\
                 （キャッシュへ {into_cache}／DB へ {to_db}／期待 {expected}）",
                w.service,
                cache.service
            );
        }
    }
}

/// 1台のキャッシュにぶら下がるワーカーが増えても、`キャッシュ → DB` は1本（docs/48 §9）。
///
/// 辺インスペクタ（`game_app` の `play/ui/panels/inspector_edge.rs`）は `find` で最初の1本しか
/// 読まない——worker ごとに `push` すると、絵は合ったまま数字だけが「1台ぶん」に小さくなる。
///
/// わざと壊して落ちることを見る: `add_flow` を生の `push` へ戻す。
#[test]
fn one_cache_edge_carries_the_sum_of_the_workers_behind_it() {
    let variant = "cache.t3.micro";
    // 上限（4000）の内側に収めて回す——飽和すると `db_pass` がミス率から外れる
    let board = app_cache_board(2, 1.0, Some(variant), 200.0);
    let cache = board.cache.expect("キャッシュを置いた");
    assert_eq!(board.workers.len(), 2, "土台: ワーカーを2台置いた");

    let into: Vec<f64> = board
        .workers
        .iter()
        .map(|w| flow_on(&board.report, *w, cache))
        .collect();
    assert!(
        into.iter().all(|v| *v > 0.0),
        "土台: どちらのワーカーからもキャッシュへ流れている（{into:?}）"
    );

    let entries: Vec<f64> = board
        .report
        .edge_flows
        .iter()
        .filter(|(f, t, _)| *f == cache && *t == board.db)
        .map(|(_, _, v)| *v)
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "⚠️ **`キャッシュ → DB` が {} 本並んでいる**（{entries:?}）——\
         **辺インスペクタは最初の1本しか読まない**ので、表示が1台ぶんに縮む",
        entries.len()
    );

    let expected: f64 = into.iter().sum::<f64>()
        * (1.0 - cache_hit_ratio(&ServiceRef::new("elasticache", variant)));
    assert!(
        (entries[0] - expected).abs() <= 1e-9 * expected.abs().max(1.0),
        "⚠️ **`キャッシュ → DB` が2台ぶんの合算になっていない**\
         （{} 対 期待 {expected}／キャッシュへ {into:?}）",
        entries[0]
    );
}

/// `ALB →（EC2 と Lambda）→ ElastiCache → RDS` を1tick回した結果。
struct SharedCacheBoard {
    report: TickReport,
    cache: NodeId,
    /// (ノード, そのワーカーが処理した量 rps)
    workers: Vec<(NodeId, f64)>,
}

/// Compute と Serverless を1台ずつ、同じキャッシュへ繋いだ盤面を1tick回す。
///
/// `calls_per_request` は `キャッシュ → RDS` の辺に載せる——シムは
/// `db_targets` を辺の定義から引くので、キャッシュ越しの倍率はここで決まる。
fn shared_cache_board(
    compute: bool,
    serverless: bool,
    calls_per_request: f64,
    demand_rps: f64,
) -> SharedCacheBoard {
    let mut g = Graph::new();
    let lb = g.add_node(alb());
    let db = g.add_node(rds());
    let cache = g.add_node(ServiceRef::new("elasticache", "cache.t3.micro"));
    g.connect(cache, db);
    g.set_edge_spec(
        cache,
        db,
        sim_core::EdgeSpec {
            calls_per_request,
            workload: None,
        },
    );
    let mut ids = Vec::new();
    for present in [
        compute.then(|| ServiceRef::new("ec2", "t3.small")),
        serverless.then(lambda),
    ]
    .into_iter()
    .flatten()
    {
        let w = g.add_node(present);
        g.connect(lb, w);
        g.connect(w, cache);
        ids.push(w);
    }
    let report = Simulation::new(mission(demand_rps), catalog(), g).tick();
    let workers = ids
        .into_iter()
        .map(|id| {
            let out = report
                .edge_flows
                .iter()
                .filter(|(_, to, _)| *to == id)
                .map(|(_, _, v)| *v)
                .sum();
            (id, out)
        })
        .collect();
    SharedCacheBoard {
        report,
        cache,
        workers,
    }
}

/// キャッシュの容量は Compute と Serverless で共有される（docs/48 段3）。
///
/// 片方だけ数えると、キャッシュが倍の容量を持つように見える（docs/46 §12.11 の台数の穴を、
/// Role をまたいで踏む形）。1台ぶんの呼び出しでは飽和しないので、合算していなければ動かない。
///
/// わざと壊して落ちることを見る: ②合算の `cached_workers` を
/// `Compute` だけへ絞る（Serverless のぶんを外す）。
#[test]
fn a_compute_and_a_serverless_worker_share_one_cache_and_saturate_it_together() {
    let cap = cache_capacity("cache.t3.micro");
    let calls = 10.0;
    // 需要は2台ぶん（EC2 t3.small 220rps + Lambda mem-128 400rps）。ALB は容量比で配るので、
    // 「片方だけの盤面」と比べず、合算そのものを見る
    let both = shared_cache_board(true, true, calls, 600.0);
    assert_eq!(both.workers.len(), 2, "土台: ワーカーを2台置いた");
    assert!(
        both.workers.iter().all(|(_, out)| *out > 0.0),
        "土台: どちらのワーカーにも流れている（実際 {:?}）",
        both.workers
    );
    let total: f64 = both.workers.iter().map(|(_, out)| *out).sum();
    let expected = total * calls / cap;
    assert!(
        expected > 1.0,
        "前提: 2台の合算なら上限を超える構成になっている（実際 {expected}）"
    );
    for (id, out) in &both.workers {
        assert!(
            out * calls < cap,
            "前提: 1台ぶんでは上限に届かない（ノード {id:?} は {} 呼び出し）",
            out * calls
        );
    }
    let util = util_of(&both.report, both.cache);
    assert!(
        (util - expected).abs() < 1e-9,
        "⚠️ **キャッシュの利用率が Compute と Serverless の合算になっていない**\
         （{util} 対 期待 {expected}）——片方だけ数えると {} 付近になる",
        both.workers[0].1 * calls / cap
    );
    let stat = both
        .report
        .node_stats
        .iter()
        .find(|n| n.id == both.cache)
        .expect("キャッシュのノード状態");
    assert!(
        stat.overloaded,
        "⚠️ **合算で上限を超えているのに過負荷になっていない**（利用率 {util}）"
    );
}

// =============================================================================
// キュー消費経路はアプリ層キャッシュモデルに参加しない（docs/48 §3・A の決め）
// =============================================================================

/// `ALB → EC2 → SQS → Lambda → RDS`（+ 任意で `Lambda → ElastiCache → RDS`）を
/// 2tick 回し、キュー経由の Lambda が DB へ流した量（rps）と
/// キャッシュの利用率を返す。
///
/// 2tick 要る——ドレインの候補は tick 開始時点の backlog だけで決まるので
/// （docs/19 §10「2つ目の循環」）、1tick 目は積むだけで消費が始まらない。
fn queue_consumer_db_flow(with_cache: bool) -> (f64, f64) {
    let mut g = Graph::new();
    let lb = g.add_node(alb());
    let ec2 = g.add_node(ServiceRef::new("ec2", "t3.small"));
    let queue = g.add_node(sqs());
    let consumer = g.add_node(lambda());
    let db = g.add_node(rds());
    g.connect(lb, ec2);
    g.connect(ec2, queue);
    g.connect(queue, consumer);
    g.connect(consumer, db);
    // キャッシュは「繋げる」——`can_connect` は `Serverless → Cache` を許すので、
    // 利用者はこの盤面を実際に作れる（docs/48 §1.1）
    let cache = with_cache.then(|| {
        let id = g.add_node(ServiceRef::new("elasticache", "cache.t3.micro"));
        g.connect(consumer, id);
        g.connect(id, db);
        id
    });
    let mut sim = Simulation::new(mission(200.0), catalog(), g);
    sim.tick();
    let r = sim.tick();
    let flow = r
        .edge_flows
        .iter()
        .filter(|(from, to, _)| *from == consumer && *to == db)
        .map(|(_, _, v)| *v)
        .sum();
    (flow, cache.map(|id| util_of(&r, id)).unwrap_or(0.0))
}

/// キュー消費経路にキャッシュを繋いでも DB の負荷は変わらない（docs/48 §3 の A）。
///
/// 「実物でキャッシュを使わない」という主張ではない（辺だけでは読むのか書くのか判断できない）。
/// v1 はキュー消費経路をアプリ層キャッシュモデルへ参加させない、と決めた——黙って効かないのと
/// 決めて効かせないのは違うので、番人で明示する。効かせるときはここが落ちるので、
/// docs/48 §3 の案B/C を選び直す（閾値をゆるめて通さない）。
///
/// わざと壊して落ちることを見る: 段5 の `drain_plans` の消費に
/// `app_caches` を見る腕を足す（`admitted * pass * calls` を `db_pass` 倍にする）。
#[test]
fn a_queue_consumer_does_not_get_the_app_layer_cache() {
    let (plain, _) = queue_consumer_db_flow(false);
    let (cached, cache_util) = queue_consumer_db_flow(true);
    assert!(
        plain > 0.0,
        "前提: キュー経由の Lambda が DB へ流している（実際 {plain}）"
    );
    assert_eq!(
        cached, plain,
        "⚠️ **キュー消費経路でキャッシュが効いている**（{cached} 対 {plain}）——\
         v1 は参加させない決め（docs/48 §3）。効かせるなら段5 の DB 規則ごと見直すこと"
    );
    assert_eq!(
        cache_util, 0.0,
        "⚠️ **キュー消費側からキャッシュへ呼び出しが届いている**（利用率 {cache_util}）"
    );
}

// =============================================================================
// 止まった量も、止まった辺に載る（docs/48 §9.5 → docs/49 §5）
// =============================================================================

/// `ALB → EC2 → ElastiCache → RDS` で RDS の門を閉じた1tick。
///
/// docs/48 §9.5 が記録した盤面そのもの。
fn blocked_through_a_cache() -> (TickReport, NodeId, NodeId, NodeId) {
    let mut g = Graph::new();
    let lb = g.add_node(alb());
    let w = g.add_node(ec2());
    let cache = g.add_node(ServiceRef::new("elasticache", "cache.t3.micro"));
    let db = g.add_node(rds());
    g.connect(lb, w);
    g.connect(w, cache);
    g.connect(cache, db);
    // 門を閉じるのは DB だけ——キャッシュは開いたまま（呼ばれてはいる）
    g.set_gate(db, false);
    (
        Simulation::new(mission(100.0), catalog(), g).tick(),
        w,
        cache,
        db,
    )
}

/// キャッシュ越しに止まった量は `キャッシュ → DB` に出る（docs/49 §5）。
///
/// `blocked` の量は可用性に効くので、固定するのは3つ:
///
/// 1. 止まった総量は `worker → cache` へ投げた呼び出しと同じ（＝量は変えていない）
/// 2. `キャッシュ → DB` に出る（在る辺）
/// 3. `worker → DB` には1つも出ない（盤面に無い辺）
///
/// わざと壊して落ちることを見る: 段3 の `blocked` の積み先（`sim/database.rs`）を
/// `t.via_cache.unwrap_or(*c_id)` から `*c_id` へ戻す（docs/48 §9.5 の姿）。
#[test]
fn the_amount_stopped_at_a_closed_database_lands_on_the_cache_edge() {
    let (r, w, cache, db) = blocked_through_a_cache();
    let blocked_on = |from: NodeId, to: NodeId| -> f64 {
        r.blocked_flows
            .iter()
            .filter(|(f, t, _)| *f == from && *t == to)
            .map(|(_, _, v)| *v)
            .sum()
    };

    // 量が変わっていないこと——辺だけを付け替えた（docs/49 の指定）。
    // `blocked_rps` は「止まった量」の唯一の作り手で、辺の付け替えでは動かない。
    // 期待値は式で決め打ちせず、キャッシュへ投げた呼び出し量から作る
    let into_cache = flow_on(&r, w, cache);
    assert!(
        into_cache > 0.0,
        "前提: キャッシュは呼ばれている（門を閉じたのは DB だけ）"
    );
    // 止まる量は「キャッシュを抜けたぶん」（ミス率ぶん）。`hit_ratio` はカタログから引く
    let expected =
        into_cache * (1.0 - cache_hit_ratio(&ServiceRef::new("elasticache", "cache.t3.micro")));
    assert!(
        (r.blocked_rps - expected).abs() <= 1e-9 * expected,
        "⚠️ **止まった総量が変わっている**（blocked_rps={} 対 期待 {expected}\
         ／キャッシュへ {into_cache}）——\
         **辺の付け替えで量を動かしてはいけない**（可用性に効く）",
        r.blocked_rps
    );

    // 在る辺に出る
    assert!(
        (blocked_on(cache, db) - r.blocked_rps).abs() <= 1e-9 * r.blocked_rps,
        "⚠️ **`キャッシュ → DB` に止まった量が出ていない**（{} 対 総量 {}）",
        blocked_on(cache, db),
        r.blocked_rps
    );
    // 盤面に無い辺には出ない——docs/48 §9.5 の違反そのもの
    assert_eq!(
        blocked_on(w, db),
        0.0,
        "⚠️ **盤面に無い `ec2 → rds` に Blocked が出ている**（{} rps）——\
         **どの辺で来たかを見ずに worker の id で積んでいる**",
        blocked_on(w, db)
    );
    // `キャッシュ → DB` は1本にまとめる——辺インスペクタは `find` で
    // 最初の1本しか読まない（docs/48 §9 と同じ理由）
    assert_eq!(
        r.blocked_flows
            .iter()
            .filter(|(f, t, _)| *f == cache && *t == db)
            .count(),
        1,
        "⚠️ **同じ辺の Blocked が複数本並んでいる**（辺インスペクタが1本ぶんだけ表示する）"
    );
}

// =============================================================================
// キャッシュは「連続した実在経路」があるときだけ効く（docs/49 §3 受入2）
// =============================================================================

/// `ALB → ワーカー → キャッシュ`（下流の DB は繋ぐか繋がないか）を1tick回す。
///
/// キャッシュ以外は同じ盤面にする——利用率と課金が出る／出ないの差だけを見る。
///
/// 従量課金付きの試験カタログを使う（`catalog_with_metered_cache` の注記）。稼働時間は
/// 繋ぐかどうかに関わらず掛かるので、見るのは `Received` の明細1本だけ。
fn cache_without_a_database(with_db_behind: bool) -> (TickReport, NodeId, f64) {
    let cat = catalog_with_metered_cache();
    let mut g = Graph::new();
    let lb = g.add_node(ServiceRef::new("alb", "default"));
    let w = g.add_node(ServiceRef::new("ec2", "t3.small"));
    let cache = g.add_node(ServiceRef::new("elasticache", "cache.t3.micro"));
    g.connect(lb, w);
    g.connect(w, cache);
    if with_db_behind {
        let db = g.add_node(ServiceRef::new("rds", "db.t3.small"));
        g.connect(cache, db);
    }
    let r = Simulation::new(mission(100.0), cat, g).tick();
    let charged: f64 = r
        .cost_breakdown
        .iter()
        .filter(|l| l.component_id == "requests")
        .map(|l| l.amount_usd)
        .sum();
    (r, cache, charged)
}

/// 下流に DB が無いキャッシュは、利用率も課金も流量も出さない（docs/49 §3 受入2）。
///
/// キャッシュは経路の中継であって終端ではないので、向こうに DB が無ければ呼ばれる理由が無い
/// （`calls = out × max(calls_per_request).max(1.0)` だと `db_targets` が空でも1呼び出しぶん流れる）。
/// 「DB がどこかにある」では弱く、`worker → cache → db` が繋がっているときだけ。
/// だから盤面には DB を置かず、キャッシュの向こうを空にしてある。
///
/// わざと壊して落ちることを見る: 段3 の `app_caches` から
/// 「下流に Database が在る」の `filter` を外す。
#[test]
fn a_cache_with_no_database_behind_it_costs_nothing_and_shows_no_load() {
    let (wired_r, wired_cache, wired_cost) = cache_without_a_database(true);
    let (loose_r, loose_cache, loose_cost) = cache_without_a_database(false);

    // 土台——繋がっている側では効いていることを先に言う（鳴らない番人にしない）
    assert!(
        util_of(&wired_r, wired_cache) > 0.0,
        "土台: `worker → cache → db` が繋がっていればキャッシュは動く"
    );
    assert!(
        wired_cost > 0.0,
        "土台: 繋がっているキャッシュには呼ばれたぶんの課金が出る（実際 {wired_cost}）"
    );

    assert_eq!(
        util_of(&loose_r, loose_cache),
        0.0,
        "⚠️ **下流に DB が無いキャッシュに利用率が出ている**——\
         **Cache だけ置いて DB を繋がない構成が「動いているように見える」**"
    );
    assert_eq!(
        loose_cost, 0.0,
        "⚠️ **下流に DB が無いキャッシュに従量課金が出ている**（{loose_cost} USD）——\
         **呼ばれていないものに請求してはいけない**（稼働時間は別の話）"
    );
    let into_loose: f64 = loose_r
        .edge_flows
        .iter()
        .filter(|(_, to, _)| *to == loose_cache)
        .map(|(_, _, v)| *v)
        .sum();
    assert_eq!(
        into_loose, 0.0,
        "⚠️ **下流に DB が無いキャッシュの線に流量が出ている**（{into_loose} rps）"
    );
    // 同期の処理そのものは通る——キャッシュを無視するだけで、
    // ワーカーが止まるわけではない（DB 未接続の worker は DB なし経路で完結する）
    assert!(
        loose_r.served_rps > 0.0,
        "⚠️ **キャッシュを効かせないことが、処理を止める理由になっている**"
    );
}

// =============================================================================
// 「どのワーカーが DB へ届かないか」と「DB を経由せずに捌いた量」は同じ盤面の話
// （docs/49 §4）
// =============================================================================

/// 構造の読み方（`workers_without_db_path`）とシムの実測（`served_without_db_path`）が
/// 食い違わないこと。
///
/// 数え方が2つ在るのは承知のうえ——画面は走らせる前に出したい（構造）が、達成条件は実際に
/// 起きたことで判断したい（実測）。食い違うと「診断は出ないのにクリアできない」（またはその逆）
/// になるので、同じ盤面へ当てて符号を合わせる。カタログ起点でワーカー全種を回す（docs/47 §5.1）。
///
/// わざと壊して落ちることを見る: `workers_without_db_path` の
/// `Role::Cache` の腕を `true` にする（＝下流を見ずにキャッシュを到達とみなす）。
#[test]
fn the_structural_reading_and_the_measured_amount_agree() {
    let c = catalog();
    let workers = worker_services(&c);
    let caches = app_cache_services(&c);
    assert!(!workers.is_empty() && !caches.is_empty(), "土台: 種が要る");

    /// 「繋がっている」の4通り——キャッシュの向こうが空の形を入れておくのが要点で、
    /// そこを「到達」に数えると受入2 の穴と同じ判断になる
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Shape {
        /// `worker → db`（直結）
        Direct,
        /// `worker → cache → db`（キャッシュ越し）
        ViaCache,
        /// `worker → cache`（キャッシュの向こうが空）
        DanglingCache,
        /// `worker` だけ（DB もキャッシュも無い）
        Alone,
    }

    for w in &workers {
        for shape in [
            Shape::Direct,
            Shape::ViaCache,
            Shape::DanglingCache,
            Shape::Alone,
        ] {
            let mut g = Graph::new();
            let lb = g.add_node(alb());
            let worker = g.add_node(w.clone());
            g.connect(lb, worker);
            match shape {
                Shape::Direct => {
                    let db = g.add_node(rds());
                    g.connect(worker, db);
                }
                Shape::ViaCache => {
                    let cache = g.add_node(caches[0].clone());
                    let db = g.add_node(rds());
                    g.connect(worker, cache);
                    g.connect(cache, db);
                }
                Shape::DanglingCache => {
                    let cache = g.add_node(caches[0].clone());
                    g.connect(worker, cache);
                }
                Shape::Alone => {}
            }
            let structural = sim_core::workers_without_db_path(&g, &c);
            let mut sim = Simulation::new(mission(100.0), c.clone(), g);
            while !sim.is_finished() {
                sim.tick();
            }
            let measured = sim.summary().served_without_db_path;
            let label = format!("worker={} shape={shape:?}", w.service);
            match shape {
                Shape::Direct | Shape::ViaCache => {
                    assert!(
                        structural.is_empty(),
                        "⚠️ **DB へ届いているのに構造が「届かない」と言っている**（{label}）"
                    );
                    assert_eq!(
                        measured, 0.0,
                        "⚠️ **DB を通ったのに「経由していない」と数えている**（{label}）"
                    );
                }
                Shape::DanglingCache | Shape::Alone => {
                    assert_eq!(
                        structural.len(),
                        1,
                        "⚠️ **DB へ届かないワーカーを構造が見落としている**（{label}）——\
                         ⚠️ **向こうが空のキャッシュを「到達」に数えていないか**"
                    );
                    assert!(
                        measured > 0.0,
                        "⚠️ **DB へ届かないのに「経由した」ことになっている**（{label}）"
                    );
                }
            }
        }
    }
}

/// 入口ごとに、倍率を掛けた後の量と、そのときの上限を返す（2026-12-24 UI チェック 24）。
///
/// 画面が設定値（掛ける前）と利用率（掛けた後）を並べると、「余力 75%」と「負荷 125%」が
/// 同じ建物に出る。比べる2つは同じ tick の計算から取る。
#[test]
fn the_report_tells_what_each_entrance_took_and_its_limit() {
    let mut g = Graph::new();
    let store = g.add_node(s3());
    let quiet = g.add_node(s3());
    g.set_traffic(store, traffic(200.0));
    let run = |factor: f64| {
        let inputs = sim_core::sim::SimInputs {
            scale: sim_core::LoadScale::new(vec![(0, factor)]).unwrap(),
            ..Default::default()
        };
        sim_core::SimulationPlan::new(mission(0.0), catalog(), g.clone(), inputs)
            .start()
            .tick()
    };
    for factor in [1.0, 5.0] {
        let r = run(factor);
        assert_eq!(r.load_factor, factor);
        assert_eq!(
            r.entry_flows.len(),
            1,
            "入口でない建物（{quiet:?}）は載せない"
        );
        let e = r.entry_flows[0];
        assert_eq!(
            (e.node, e.rps),
            (store, 200.0 * factor),
            "倍率を掛けた後の量"
        );
        let load = r.node_stats.iter().find(|s| s.id == store).unwrap();
        assert_eq!(
            (e.rps / e.limit_rps).to_bits(),
            load.utilization.to_bits(),
            "この建物の負荷は入口だけから来るので、量÷上限と一致する"
        );
    }
}
