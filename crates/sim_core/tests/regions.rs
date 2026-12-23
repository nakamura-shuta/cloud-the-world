//! リージョン（docs/07 §10）の契約。
//!
//! 検証の柱は2本:
//! 1. 互換規則（§10.2-5）——regions省略なら距離0・係数1.0で現行挙動と一致。
//!    本体はゴールデンだが、規則そのものもここで固定する
//! 2. 距離と料金が意図どおり効くこと——特に「距離は入口で1回だけ」と
//!    「CDNのヒットは距離を受けない」（CDNの存在意義がルールになっているか）

use sim_core::{Catalog, Graph, Mission, Scope, ServiceRef, Simulation};

const M1: &str = include_str!("../../../assets/missions/mission01.ron");

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 東京発の需要・指定リージョンに全ノードを置いたミッションRON。
fn mission_ron(demand_region: &str, node_region: &str, with_cache: bool) -> String {
    let (nodes, edges) = if with_cache {
        (
            r#"ServiceRef(service: "cloudfront", variant: "basic"), ServiceRef(service: "alb", variant: "default"), ServiceRef(service: "ec2", variant: "t3.micro")"#,
            "[(0, 1), (1, 2)]",
        )
    } else {
        (
            r#"ServiceRef(service: "alb", variant: "default"), ServiceRef(service: "ec2", variant: "t3.micro")"#,
            "[(0, 1)]",
        )
    };
    // ノードのリージョンは全ノードへ明示する（配線は同一リージョン内のみ＝§10.2-1）
    let regions_map = if with_cache {
        format!(r#"{{0: "{node_region}", 1: "{node_region}", 2: "{node_region}"}}"#)
    } else {
        format!(r#"{{0: "{node_region}", 1: "{node_region}"}}"#)
    };
    format!(
        r#"(
        id: "t", title: "t", brief: "t", duration_min: 10, seed: 7,        regions: ["ap-northeast-1", "us-east-1", "eu-central-1"],
        demand_region: Some("{demand_region}"),
        demand: [(t_min: 0, rps: 50.0)],
        initial: (
            nodes: [{nodes}],
            edges: {edges},
            node_regions: {regions_map},
        ),
        clear: (budget_usd: 1000.0, p95_ms: 5000.0, availability_pct: 1.0),
        par_changes: 1,
    )"#
    )
}

fn run(src: &str) -> sim_core::SimSummary {
    let mission = Mission::from_ron(src).expect("mission");
    mission
        .validate_against(&catalog())
        .expect("カタログと整合していること");
    let graph = mission.initial.to_graph();
    let mut s = Simulation::new(mission, catalog(), graph);
    while !s.is_finished() {
        s.tick();
    }
    s.summary()
}

// ---- 互換規則（§10.2-5）----

#[test]
fn omitting_regions_keeps_distance_zero_and_factor_one() {
    let c = catalog();
    // 未指定・同一・未知はすべて距離0
    assert_eq!(c.inter_latency(None, None), 0.0);
    assert_eq!(c.inter_latency(Some("ap-northeast-1"), None), 0.0);
    assert_eq!(c.inter_latency(None, Some("us-east-1")), 0.0);
    assert_eq!(
        c.inter_latency(Some("ap-northeast-1"), Some("ap-northeast-1")),
        0.0,
        "同一リージョンは距離0"
    );
    assert_eq!(
        c.inter_latency(Some("nowhere"), Some("us-east-1")),
        0.0,
        "未知のリージョンは距離0（黙って落とす代わりに validate が弾く）"
    );
    // 未指定・未知は係数1.0
    assert_eq!(c.price_factor(None), 1.0);
    assert_eq!(c.price_factor(Some("nowhere")), 1.0);
    assert_eq!(c.price_factor(Some("ap-northeast-1")), 1.0, "東京が基準");
}

#[test]
fn a_single_region_mission_behaves_exactly_like_no_region() {
    // 出荷ミッションは東京を宣言している（カタログの料金が東京の実額なので、既定リージョンも
    // 東京でないと嘘になる）。東京は係数1.0・自分への距離0なので、シムの数値は変わらない
    let m = Mission::from_ron(M1).expect("mission");
    assert_eq!(m.regions, vec!["ap-northeast-1".to_string()]);
    assert_eq!(m.demand_region, None, "省略して既定リージョンに任せている");
    assert_eq!(
        m.effective_demand_region(),
        Some("ap-northeast-1"),
        "regions の先頭が既定リージョンになること"
    );
    let c = catalog();
    assert_eq!(
        c.price_factor(Some("ap-northeast-1")),
        1.0,
        "東京が基準＝1.0"
    );
    assert_eq!(
        c.inter_latency(Some("ap-northeast-1"), Some("ap-northeast-1")),
        0.0,
        "同一リージョンは距離0"
    );

    // 「regionsもdemand_regionも無い」形（旧RON・Scenario等）も単一リージョン扱いで読める
    let bare = M1
        .lines()
        .filter(|l| !l.contains("regions: [\"ap-northeast-1\"]"))
        .collect::<Vec<_>>()
        .join("\n");
    let bare = Mission::from_ron(&bare).expect("regions未指定でも読めること");
    assert!(bare.regions.is_empty());
    assert_eq!(bare.effective_demand_region(), None);
}

#[test]
fn demand_region_falls_back_to_the_default_region() {
    // 「省略時は regions の先頭（既定リージョン）」（開発計画 Dα0-5）
    let ron = mission_ron("us-east-1", "us-east-1", false).replace(
        r#"demand_region: Some("us-east-1"),"#,
        "", // demand_region を消す
    );
    let m = Mission::from_ron(&ron).expect("demand_region省略が読めること");
    assert_eq!(
        m.effective_demand_region(),
        Some("ap-northeast-1"),
        "regions の先頭が既定リージョンになること"
    );
}

// ---- 距離（§10.2-2）----

#[test]
fn the_inter_region_hop_is_paid_once_at_the_entry() {
    // 同一リージョン（東京→東京）と遠距離（東京→バージニア）でP95を比べる。
    // 差は片道86ms 1回ぶんで、経路のホップ数（LB→EC2）に比例して増えたりしない
    let near = run(&mission_ron("ap-northeast-1", "ap-northeast-1", false));
    let far = run(&mission_ron("ap-northeast-1", "us-east-1", false));
    let delta = far.p95_ms - near.p95_ms;
    let one_hop = catalog().inter_latency(Some("ap-northeast-1"), Some("us-east-1"));
    assert!(one_hop > 0.0, "前提: 距離が定義されていること");
    assert!(
        (delta - one_hop).abs() < 1.0,
        "距離は入口で1回だけ乗ること（差={delta} 期待≈{one_hop}）"
    );
}

#[test]
fn a_cache_hit_does_not_cross_the_ocean() {
    // CDNの存在意義がルールになっているか（§10.2-3）。CloudFront は scope=Global でエッジ＝
    // ユーザー近傍にあり、ヒットは距離を受けない。ミスだけがオリジンの大陸まで渡るので、
    // キャッシュがある構成のP95は「キャッシュ無しで遠い」構成より小さくなる
    let far_no_cache = run(&mission_ron("ap-northeast-1", "us-east-1", false));
    let far_with_cache = run(&mission_ron("ap-northeast-1", "us-east-1", true));
    assert!(
        far_with_cache.p95_ms < far_no_cache.p95_ms,
        "遠いオリジンでもCDNがあれば速くなること（cache={} no_cache={}）",
        far_with_cache.p95_ms,
        far_no_cache.p95_ms
    );

    // ヒット率が高いほど距離の影響が薄まる（hit_ratio 0.6 → 0.85）
    let tuned = run(&mission_ron("ap-northeast-1", "us-east-1", true)
        .replace(r#"variant: "basic""#, r#"variant: "tuned""#));
    assert!(
        tuned.p95_ms <= far_with_cache.p95_ms,
        "ヒット率が上がれば距離の影響がさらに薄まること"
    );
}

#[test]
fn cloudfront_is_global_and_therefore_takes_no_distance() {
    let c = catalog();
    let cf = c.service("cloudfront").expect("cloudfront");
    assert_eq!(cf.scope, Scope::Global, "前提: CloudFrontはGlobal");
    assert_eq!(
        c.service("s3").expect("s3").scope,
        Scope::Regional,
        "S3はRegional（グローバルなのは名前空間だけ＝図鑑の教材）"
    );
}

// ---- 料金係数（§10.2-4 / §10.2-6）----

#[test]
fn the_region_price_factor_scales_the_bill() {
    // 同じ構成を東京とバージニアに置き、コストが係数どおりに変わること。
    // 係数は EC2 t3.micro の実額比から導いてある（東京 $0.0136 / バージニア $0.0104）
    let tokyo = run(&mission_ron("ap-northeast-1", "ap-northeast-1", false));
    let virginia = run(&mission_ron("us-east-1", "us-east-1", false));
    let factor = catalog().price_factor(Some("us-east-1"));
    assert!(factor < 1.0, "前提: バージニアは東京より安い（{factor}）");
    let ratio = virginia.total_cost_usd / tokyo.total_cost_usd;
    assert!(
        (ratio - factor).abs() < 1e-9,
        "コストが料金係数どおりに変わること（比={ratio} 係数={factor}）"
    );
}

#[test]
fn a_global_service_is_exempt_from_the_region_price_factor() {
    // scope=Global（CloudFront）は係数の適用外＝一律（§10.2-6）。
    // CloudFrontだけのグラフを東京とフランクフルトで回して、コストが同じことを見る
    let cf_only = |region: &str| {
        let mission = Mission::from_ron(&format!(
            r#"(
            id: "t", title: "t", brief: "t", duration_min: 10, seed: 7,            regions: ["ap-northeast-1", "eu-central-1"],
            demand_region: Some("{region}"),
            demand: [(t_min: 0, rps: 50.0)],
            initial: (
                nodes: [ServiceRef(service: "cloudfront", variant: "basic"),
                        ServiceRef(service: "s3", variant: "standard")],
                edges: [(0, 1)],
                node_regions: {{1: "{region}"}},
            ),
            clear: (budget_usd: 1000.0, p95_ms: 5000.0, availability_pct: 1.0),
            par_changes: 1,
        )"#
        ))
        .expect("mission");
        let graph = mission.initial.to_graph();
        let mut s = Simulation::new(mission, catalog(), graph);
        let mut cf_cost = 0.0;
        while !s.is_finished() {
            let r = s.tick();
            // CloudFrontの明細（requests / transfer-out）だけを取り出す
            cf_cost += r
                .cost_breakdown
                .iter()
                .filter(|l| l.component_id == "requests" || l.component_id == "transfer-out")
                .map(|l| l.amount_usd)
                .sum::<f64>();
        }
        cf_cost
    };
    let tokyo = cf_only("ap-northeast-1");
    let frankfurt = cf_only("eu-central-1");
    assert!(tokyo > 0.0, "CloudFrontの課金が出ていること");
    assert!(
        (tokyo - frankfurt).abs() < 1e-12,
        "Globalサービスはリージョン係数の適用外＝どこでも同額（tokyo={tokyo} frankfurt={frankfurt}）"
    );
}

// ---- 検証（未知リージョンの拒否）----

#[test]
fn an_unknown_region_is_rejected_not_silently_ignored() {
    let c = catalog();
    // demand_region がカタログに無い
    let bad = mission_ron("ap-northeast-1", "ap-northeast-1", false).replace(
        r#"demand_region: Some("ap-northeast-1")"#,
        r#"demand_region: Some("mars-1")"#,
    );
    let m = Mission::from_ron(&bad).expect("構文としては読める");
    let err = format!(
        "{}",
        m.validate_against(&c)
            .expect_err("未知のdemand_regionは弾かれるべき")
    );
    assert!(err.contains("demand_region"), "理由が読めること: {err}");

    // demand_region がミッションの regions に無い（カタログには在る）
    let bad = mission_ron("ap-northeast-1", "ap-northeast-1", false)
        .replace(
            r#"regions: ["ap-northeast-1", "us-east-1", "eu-central-1"]"#,
            r#"regions: ["us-east-1"]"#,
        )
        .replace(
            r#"node_regions: {0: "ap-northeast-1", 1: "ap-northeast-1"}"#,
            r#"node_regions: {0: "us-east-1", 1: "us-east-1"}"#,
        );
    let err = format!(
        "{}",
        Mission::from_ron(&bad)
            .expect("構文としては読める")
            .validate_against(&c)
            .expect_err("regions に無い demand_region は弾かれるべき")
    );
    assert!(err.contains("demand_region"), "理由が読めること: {err}");
}

#[test]
fn nodes_can_be_placed_in_a_region_and_the_graph_carries_it() {
    // node_regions がグラフに載ること（配置リージョンの器）
    let m = Mission::from_ron(&mission_ron("us-east-1", "us-east-1", false)).expect("mission");
    let g = m.initial.to_graph();
    assert!(
        g.nodes()
            .iter()
            .all(|n| n.region.as_deref() == Some("us-east-1")),
        "全ノードに配置リージョンが載ること"
    );

    // グラフを直接組んだ場合（リージョン未指定）は None＝既定リージョン扱い
    let mut plain = Graph::new();
    plain.add_node(ServiceRef::new("alb", "default"));
    assert_eq!(plain.nodes()[0].region, None);
}

// ---- 既定リージョン解決・クロスリージョン拒否・実行中の反映 ----

#[test]
fn a_node_without_a_region_sits_in_the_default_region() {
    // node_regions を書かないノードは「無所属」ではなく既定リージョンに居る（無所属だと
    // users in を変えても何も起きない）。ノードを未指定（東京）のまま発生元だけバージニアへ
    // 変えると、距離が乗り、料金は東京の係数（1.0）のまま
    let ron = |demand: &str| {
        format!(
            r#"(
            id: "t", title: "t", brief: "t", duration_min: 10, seed: 7,            regions: ["ap-northeast-1", "us-east-1"],
            demand_region: Some("{demand}"),
            demand: [(t_min: 0, rps: 30.0)],
            initial: (
                nodes: [ServiceRef(service: "alb", variant: "default"),
                        ServiceRef(service: "ec2", variant: "t3.micro")],
                edges: [(0, 1)],
            ),
            clear: (budget_usd: 1000.0, p95_ms: 5000.0, availability_pct: 1.0),
            par_changes: 1,
        )"#
        )
    };
    let same = run(&ron("ap-northeast-1"));
    let far = run(&ron("us-east-1"));
    let hop = catalog().inter_latency(Some("us-east-1"), Some("ap-northeast-1"));
    assert!(hop > 0.0, "前提: 距離が定義されている");
    assert!(
        (far.p95_ms - same.p95_ms - hop).abs() < 1.0,
        "リージョン未指定のノードが既定リージョン（東京）に居ると解決され、\
         発生元だけ変えれば距離が乗ること（same={} far={} hop={hop}）",
        same.p95_ms,
        far.p95_ms
    );
    // 料金はノードのリージョンで決まるので、発生元を変えても変わらない
    assert!(
        (far.total_cost_usd - same.total_cost_usd).abs() < 1e-9,
        "発生元を変えても料金は変わらない（料金はノードの居場所で決まる）"
    );
}

#[test]
fn cross_region_edges_are_rejected_in_authored_data() {
    // 配線は同一リージョン内のみ（§10.2-1）。黙って許すと
    // 「海を渡る配線」が距離を受けずに成立してしまう
    let bad = r#"(
        id: "t", title: "t", brief: "t", duration_min: 10, seed: 7,        regions: ["ap-northeast-1", "us-east-1"],
        demand: [(t_min: 0, rps: 1.0)],
        initial: (
            nodes: [ServiceRef(service: "alb", variant: "default"),
                    ServiceRef(service: "ec2", variant: "t3.micro")],
            edges: [(0, 1)],
            node_regions: {0: "ap-northeast-1", 1: "us-east-1"},
        ),
        clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0),
        par_changes: 1,
    )"#;
    let err = format!(
        "{}",
        Mission::from_ron(bad)
            .expect("構文としては読める")
            .validate_against(&catalog())
            .expect_err("リージョンを跨ぐ配線は弾かれるべき")
    );
    assert!(err.contains("リージョンを跨ぐ"), "理由が読めること: {err}");
}

#[test]
fn a_global_service_may_connect_across_regions() {
    // Globalスコープ（CloudFront）は例外——どのリージョンのオリジンにも繋げる（§10.2-6）。
    // エッジ網なので「同一リージョン内のみ」の制約に縛られない
    let ok = r#"(
        id: "t", title: "t", brief: "t", duration_min: 10, seed: 7,        regions: ["ap-northeast-1", "us-east-1"],
        demand: [(t_min: 0, rps: 1.0)],
        initial: (
            nodes: [ServiceRef(service: "cloudfront", variant: "basic"),
                    ServiceRef(service: "s3", variant: "standard")],
            edges: [(0, 1)],
            node_regions: {1: "us-east-1"},
        ),
        clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0),
        par_changes: 1,
    )"#;
    Mission::from_ron(ok)
        .expect("読めること")
        .validate_against(&catalog())
        .expect("Globalスコープは跨いでよい");
}

#[test]
fn changing_the_demand_region_mid_run_affects_the_running_sim() {
    // 走行中のシムに届くこと。Simulation は生成時に Mission を clone するので、外側を
    // 書き換えても反映されない——明示 API の set_demand_region が担う
    let m = Mission::from_ron(&mission_ron("ap-northeast-1", "ap-northeast-1", false))
        .expect("mission");
    let graph = m.initial.to_graph();
    let mut s = Simulation::new(m, catalog(), graph);
    let before = s.tick().latency_ms;

    // 走行中に発生元を遠くへ移す
    s.set_demand_region(Some("us-east-1".into()));
    let after = s.tick().latency_ms;

    let hop = catalog().inter_latency(Some("us-east-1"), Some("ap-northeast-1"));
    assert!(
        after - before > hop * 0.5,
        "走行中の切替が次tickから効くこと（before={before} after={after} hop={hop}）"
    );
}
