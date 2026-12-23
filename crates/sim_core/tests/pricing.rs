//! 課金明細（docs/06 課金明細）の契約。
//!
//! コスト計算は `ServiceDef::effective_pricing()` 経由（★優先-1）。額が変わらないことは
//! ゴールデンが担保するので、ここはゴールデンでは見えない性質——内訳が総額と辻褄が合うか——を見る。

use sim_core::{
    Axis, BillingMeter, Catalog, CostLine, Fidelity, Mission, PricingComponent, Role, Simulation,
    UsageBasis, source_ref_for,
};

const MISSIONS: &[(&str, &str)] = &[
    (
        "m01",
        include_str!("../../../assets/missions/mission01.ron"),
    ),
    (
        "m02",
        include_str!("../../../assets/missions/mission02.ron"),
    ),
    (
        "m03",
        include_str!("../../../assets/missions/mission03.ron"),
    ),
    (
        "m04",
        include_str!("../../../assets/missions/mission04.ron"),
    ),
    (
        "m05",
        include_str!("../../../assets/missions/mission05.ron"),
    ),
];

/// 内訳は総額を組み替えた和なので、浮動小数の再結合で最下位ビットがずれうる
/// （厳密一致にすると「実装が正しくても落ちるテスト」になる）。
const TOL: f64 = 1e-9;

fn sim(src: &str) -> Simulation {
    let mission = Mission::from_ron(src).expect("mission");
    let graph = mission.initial.to_graph();
    Simulation::new(mission, Catalog::slice_default(), graph)
}

fn total_of(breakdown: &[CostLine]) -> f64 {
    breakdown.iter().map(|l| l.amount_usd).sum()
}

#[test]
fn each_tick_breakdown_accounts_for_that_ticks_increase() {
    // tick単位で見る: 内訳の合計が「そのtickで総額が増えた分」と一致すること。
    // 通算だけを見ると、あるtickの取りこぼしを別のtickの重複計上が相殺しても気付けない。
    for (name, src) in MISSIONS {
        let mut s = sim(src);
        let mut prev_total = 0.0;
        let mut ticks = 0;
        while !s.is_finished() {
            let r = s.tick();
            let delta = r.cost_usd_total - prev_total;
            prev_total = r.cost_usd_total;
            ticks += 1;
            let sum = total_of(&r.cost_breakdown);
            assert!(
                (sum - delta).abs() <= TOL * delta.abs().max(1e-6),
                "{name} t={}: 内訳 {sum} がこのtickの増分 {delta} と合わない",
                r.t_min
            );
        }
        assert!(ticks > 0, "{name}: tickが1度も回っていない");
    }
}

#[test]
fn cumulative_breakdown_matches_the_summary_total() {
    for (name, src) in MISSIONS {
        let mut s = sim(src);
        while !s.is_finished() {
            s.tick();
        }
        let sum = s.summary();
        let parts = total_of(&sum.cost_breakdown);
        assert!(
            (parts - sum.total_cost_usd).abs() <= TOL * sum.total_cost_usd.abs().max(1e-6),
            "{name}: 通算内訳 {parts} が総額 {} と合わない",
            sum.total_cost_usd
        );
        assert!(sum.total_cost_usd > 0.0, "{name}: コストが0のまま");
    }
}

#[test]
fn breakdown_lists_the_meters_the_placed_services_actually_bill() {
    // M1 = alb/ec2/rds（時間課金のみ） / M3 = cloudfront+s3（時間課金 + リクエスト課金）。
    // 「内訳が出ている」だけでなく中身が構成と対応していることまで見る
    let mut m1 = sim(MISSIONS[0].1);
    while !m1.is_finished() {
        m1.tick();
    }
    let m1_lines = m1.summary().cost_breakdown;
    // ALBのLCU（処理量課金）とEC2の転送料があるので時間課金だけではない。
    // alb/ec2/rds の時間額は同じ component_id "uptime" なので1行にまとまる
    assert_eq!(
        m1_lines
            .iter()
            .map(|l| (l.meter, l.component_id.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (BillingMeter::UptimeHours, "uptime"),
            (BillingMeter::PerRequest, "lcu"),
            (BillingMeter::DataTransferOut, "transfer-out"),
        ],
        "M1は「3サービス分の時間額が1行」+「ALBのLCU」+「EC2の転送」: {m1_lines:?}"
    );
    // 転送料が時間額を上回る（トラフィック量がコストの主役）
    let amount = |id: &str| {
        m1_lines
            .iter()
            .find(|l| l.component_id == id)
            .map(|l| l.amount_usd)
            .unwrap_or(0.0)
    };
    assert!(
        amount("transfer-out") > amount("uptime"),
        "転送料が固定費を上回ること（transfer={} uptime={}）",
        amount("transfer-out"),
        amount("uptime")
    );

    let mut m3 = sim(MISSIONS[2].1);
    while !m3.is_finished() {
        m3.tick();
    }
    let m3_breakdown = m3.summary().cost_breakdown;
    // M3 = cloudfront + s3。実物はどちらも時間額を持たないので従量だけ（転送料を含む）
    assert_eq!(
        m3_breakdown
            .iter()
            .map(|l| (l.meter, l.component_id.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (BillingMeter::PerRequest, "get-requests"),
            (BillingMeter::PerRequest, "requests"),
            (BillingMeter::DataTransferOut, "transfer-out"),
        ],
        "M3はCF/S3のリクエストとCFの転送（時間額は実在しない）: {m3_breakdown:?}"
    );
    // CDNの請求は転送が支配する（実物のCloudFront請求の姿）
    let cf_requests = m3_breakdown
        .iter()
        .find(|l| l.component_id == "requests")
        .map(|l| l.amount_usd)
        .unwrap_or(0.0);
    let transfer = m3_breakdown
        .iter()
        .find(|l| l.component_id == "transfer-out")
        .map(|l| l.amount_usd)
        .unwrap_or(0.0);
    assert!(
        transfer > cf_requests * 5.0,
        "転送料がリクエスト課金を大きく上回ること（transfer={transfer} requests={cf_requests}）"
    );
    assert!(
        m3_breakdown.iter().all(|l| l.amount_usd > 0.0),
        "0の行は内訳に載せない: {m3_breakdown:?}"
    );
}

#[test]
fn unimplemented_meters_never_appear() {
    // ComputeDuration（Lambdaのduration）と DataTransferOut（ネット軸から算出）は出る。
    // StorageGbMonth / ProvisionedUnits は保存量という状態量が無いため計測できない——
    // 出てきたら「量ゼロなのに項目だけ出る」バグを疑う。
    for (name, src) in MISSIONS {
        let mut s = sim(src);
        while !s.is_finished() {
            s.tick();
        }
        for line in s.summary().cost_breakdown {
            assert!(
                !matches!(
                    line.meter,
                    BillingMeter::StorageGbMonth | BillingMeter::ProvisionedUnits
                ),
                "{name}: まだ計測できないメーターが出た: {line:?}"
            );
        }
    }
}

/// 明示的な `pricing` だけを持つカタログを組む。
///
/// 全サービスの明細を一旦空にしてから指定分を入れる——追加するだけだと、「合計>0」が
/// 出荷カタログの実額のせいか検査対象のせいか区別できない。
///
/// `entries` = (サービスid, メーター, 計測元, 単価, 単価の基準量)。
fn catalog_with_pricing(entries: &[(&str, BillingMeter, UsageBasis, f64, f64)]) -> Catalog {
    let mut catalog = Catalog::slice_default();
    for def in &mut catalog.services {
        for v in &mut def.variants {
            v.cost_per_hour_usd = 0.0;
            v.cost_per_1k_req_usd = 0.0;
            v.pricing.clear();
        }
        for (svc, meter, basis, rate, qpr) in entries {
            if def.id != *svc {
                continue;
            }
            for v in &mut def.variants {
                // 同じvariantに複数入れても衝突しないIDにする（variant内で一意が必須）
                let component_id = format!("t{}", v.pricing.len());
                v.pricing.push(PricingComponent {
                    component_id,
                    meter: *meter,
                    rate_usd: *rate,
                    quantity_per_rate: *qpr,
                    usage_basis: *basis,
                    // 軸消費のときだけ pt_to_unit が必須（それ以外では指定できない）
                    pt_to_unit: matches!(basis, UsageBasis::AxisConsumption(_)).then_some(1.0),
                    fidelity: Fidelity::Exact,
                    note: String::new(),
                    source_ref: None,
                    unit_label: String::new(),
                });
            }
        }
    }
    catalog
}

fn run_to_end(mission_src: &str, catalog: Catalog) -> sim_core::SimSummary {
    let mission = Mission::from_ron(mission_src).expect("mission");
    let graph = mission.initial.to_graph();
    let mut s = Simulation::new(mission, catalog, graph);
    while !s.is_finished() {
        s.tick();
    }
    s.summary()
}

#[test]
fn cache_hit_and_origin_request_actually_bill() {
    // コストは usage_basis の完全一致で明細を拾うため、シム側に計測点が無い計測元は
    // 「エラーも出ず、ただ0円」になる。M3 = cloudfront + s3（キャッシュミスがS3へ流れる構成）で、
    // S3=OriginRequest / CloudFront=CacheHit が実際に請求されることを固定する。
    let cache_hit = run_to_end(
        MISSIONS[2].1,
        catalog_with_pricing(&[(
            "cloudfront",
            BillingMeter::PerRequest,
            UsageBasis::CacheHit,
            0.01,
            1000.0,
        )]),
    );
    let hit_total: f64 = total_of(&cache_hit.cost_breakdown);
    assert!(
        hit_total > 0.0,
        "CacheHitが請求されていない（0円のまま）: {:?}",
        cache_hit.cost_breakdown
    );

    let origin = run_to_end(
        MISSIONS[2].1,
        catalog_with_pricing(&[(
            "s3",
            BillingMeter::PerRequest,
            UsageBasis::OriginRequest,
            0.01,
            1000.0,
        )]),
    );
    assert!(
        total_of(&origin.cost_breakdown) > 0.0,
        "OriginRequestが請求されていない（0円のまま）: {:?}",
        origin.cost_breakdown
    );

    // OriginRequest の基準は「キャッシュミスがオリジンへ到達した量」。
    // ヒット率0.6のM3ではミス分しか流れないので、Cacheの受信量課金より必ず小さい
    let received = run_to_end(
        MISSIONS[2].1,
        catalog_with_pricing(&[(
            "cloudfront",
            BillingMeter::PerRequest,
            UsageBasis::Received,
            0.01,
            1000.0,
        )]),
    );
    assert!(
        total_of(&origin.cost_breakdown) < total_of(&received.cost_breakdown),
        "オリジン到達分(ミスのみ)がエッジ受信分より多いのはおかしい: origin={:?} received={:?}",
        origin.cost_breakdown,
        received.cost_breakdown
    );
    // 同じ理由で、ヒット分課金 < 受信量課金（ヒット+ミス）
    assert!(
        hit_total < total_of(&received.cost_breakdown),
        "ヒット分が受信量を超えている"
    );
}

#[test]
fn the_load_balancer_bills_on_what_reached_it() {
    // 実ALBのLCU（処理量課金）を近似で載せるための計測点（無いと validate() が拒否して載せられない）
    let sum = run_to_end(
        MISSIONS[0].1,
        catalog_with_pricing(&[(
            "alb",
            BillingMeter::PerRequest,
            UsageBasis::Received,
            0.008,
            90_000.0, // 1 LCU時間 = 25接続/秒 × 3600秒（→ assets/catalog-provenance.md §3 alb）
        )]),
    );
    assert!(
        total_of(&sum.cost_breakdown) > 0.0,
        "LBに到達した量が請求されていない: {:?}",
        sum.cost_breakdown
    );
}

/// 検査用の経路。テスト自身がグラフを組む——ミッションの初期構成に頼ると
/// 「置かれていないから0円」なのか「計測点が無いから0円」なのか区別できない。
enum Path {
    /// cloudfront → alb → {ec2, fargate} / ec2 → sqs → lambda / ec2・lambda → rds
    Dynamic,
    /// cloudfront → s3（静的配信。Storageに流量が届く唯一の経路）
    Static,
}

fn graph_for(path: &Path) -> sim_core::Graph {
    use sim_core::{Graph, ServiceRef};
    let mut g = Graph::new();
    match path {
        Path::Static => {
            let s3 = g.add_node(ServiceRef::new("s3", "standard"));
            let cf = g.add_node(ServiceRef::new("cloudfront", "basic"));
            g.connect(cf, s3);
        }
        Path::Dynamic => {
            let cf = g.add_node(ServiceRef::new("cloudfront", "basic"));
            let alb = g.add_node(ServiceRef::new("alb", "default"));
            let ec2 = g.add_node(ServiceRef::new("ec2", "t3.micro"));
            let fargate = g.add_node(ServiceRef::new("fargate", "task-0.5vcpu"));
            let sqs = g.add_node(ServiceRef::new("sqs", "standard"));
            let lambda = g.add_node(ServiceRef::new("lambda", "mem-128"));
            // `ProvisionedUptime` の計測点を通す——0 のままだと
            // 「supportedと言っているのに請求が出ない」を検出できない（docs/21 §2.3）
            g.set_provisioned_concurrency(lambda, Some(2));
            let rds = g.add_node(ServiceRef::new("rds", "db.t3.small"));
            for (a, b) in [
                (cf, alb),
                (alb, ec2),
                (alb, fargate),
                (ec2, sqs),
                (sqs, lambda),
                (ec2, rds),
                (lambda, rds),
            ] {
                g.connect(a, b);
            }
        }
    }
    g
}

fn run_path(path: &Path, catalog: Catalog) -> sim_core::SimSummary {
    let mission = Mission::from_ron(MISSIONS[0].1).expect("mission"); // 需要カーブだけ借りる
    let mut s = Simulation::new(mission, catalog, graph_for(path));
    while !s.is_finished() {
        s.tick();
    }
    s.summary()
}

/// `UsageBasis::is_metered_for` が実態と一致していること——表だけ開けて計測点を足し忘れる
/// （0円になる）事故を防ぐため、「supported なら本当に請求が出る」を1組ずつ確かめる。
#[test]
fn every_basis_the_matrix_claims_to_support_produces_a_real_charge() {
    let cases: &[(Role, &str, Path)] = &[
        (Role::Cache, "cloudfront", Path::Static),
        (Role::Storage, "s3", Path::Static),
        (Role::LoadBalancer, "alb", Path::Dynamic),
        (Role::Compute, "ec2", Path::Dynamic),
        (Role::Database, "rds", Path::Dynamic),
        (Role::Queue, "sqs", Path::Dynamic),
        (Role::Serverless, "lambda", Path::Dynamic),
    ];
    let all_bases = [
        UsageBasis::Received,
        UsageBasis::Served,
        UsageBasis::Enqueued,
        UsageBasis::CacheHit,
        UsageBasis::OriginRequest,
        UsageBasis::UnitUptime,
        UsageBasis::AxisConsumption(Axis::Cpu),
        UsageBasis::ProvisionedUptime,
    ];

    for (role, service, path) in cases {
        for basis in all_bases {
            if !basis.is_metered_for(*role) {
                continue;
            }
            let meter = if matches!(
                basis,
                UsageBasis::UnitUptime | UsageBasis::ProvisionedUptime
            ) {
                BillingMeter::UptimeHours
            } else {
                BillingMeter::PerRequest
            };
            let sum = run_path(
                path,
                catalog_with_pricing(&[(service, meter, basis, 1.0, 1.0)]),
            );
            assert!(
                total_of(&sum.cost_breakdown) > 0.0,
                "{service}({role:?}) の {basis:?} は「計測される」はずなのに0円。\
                 sim.rs の計測点か is_metered_for の表が食い違っている"
            );
        }
    }
}

#[test]
fn a_basis_with_no_measurement_point_is_rejected_at_load_time() {
    // 計測点の無い計測元は「黙って0円」ではなくロード時エラーにする（いちばん気付きにくい壊れ方）
    let mut catalog = catalog_with_pricing(&[(
        "rds",
        BillingMeter::PerRequest,
        UsageBasis::Served, // Databaseには処理量の計測点が無い
        0.01,
        1000.0,
    )]);
    let err = catalog
        .validate()
        .expect_err("計測されない組み合わせは弾かれるべき");
    let msg = format!("{err}");
    assert!(
        msg.contains("計測されない"),
        "理由が読み取れるエラーであること: {msg}"
    );

    // Databaseの軸消費も拒否（他のRoleと違い件数の計測点が無い）。対応済み/未対応の境界
    // そのものを見る——別の理由（component_id の重複など）で落ちる形にしない
    catalog = Catalog::slice_default();
    for def in &mut catalog.services {
        if def.id != "rds" {
            continue;
        }
        for v in &mut def.variants {
            v.cost_per_hour_usd = 0.0;
            v.cost_per_1k_req_usd = 0.0;
            v.pricing.clear();
            v.pricing.push(PricingComponent {
                component_id: "duration".into(),
                meter: BillingMeter::ComputeDuration,
                rate_usd: 0.0000166667,
                quantity_per_rate: 1.0,
                usage_basis: UsageBasis::AxisConsumption(Axis::Cpu),
                pt_to_unit: Some(1.0),
                fidelity: Fidelity::Approximate,
                note: "軸消費からの近似".into(),
                source_ref: None,
                unit_label: "GB秒".into(),
            });
        }
    }
    let msg = format!(
        "{}",
        catalog
            .validate()
            .expect_err("Databaseの軸消費は計測点が無いので弾かれるべき")
    );
    assert!(
        msg.contains("計測されない"),
        "component_id重複などの別要因ではなく「計測されない」で落ちること: {msg}"
    );
}

#[test]
fn axis_consumption_is_accepted_where_the_sim_measures_it() {
    // 上のテストの対。Databaseを除く全Roleで軸消費が使えることを、出荷カタログを汚さない形で
    // 1サービスずつ確かめる
    for (service, role) in [
        ("alb", Role::LoadBalancer),
        ("ec2", Role::Compute),
        ("lambda", Role::Serverless),
        ("cloudfront", Role::Cache),
        ("sqs", Role::Queue),
        ("s3", Role::Storage),
    ] {
        let mut catalog = Catalog::slice_default();
        for def in &mut catalog.services {
            if def.id != service {
                continue;
            }
            for v in &mut def.variants {
                v.cost_per_hour_usd = 0.0;
                v.cost_per_1k_req_usd = 0.0;
                v.pricing.clear(); // 既存明細を消す＝component_id重複で落ちる余地を無くす
                v.pricing.push(PricingComponent {
                    component_id: "axis-probe".into(),
                    meter: BillingMeter::DataTransferOut,
                    rate_usd: 0.114,
                    quantity_per_rate: 1.0,
                    usage_basis: UsageBasis::AxisConsumption(Axis::Net),
                    pt_to_unit: Some(0.0001),
                    fidelity: Fidelity::Approximate,
                    note: "軸消費からの近似".into(),
                    source_ref: None,
                    unit_label: "GB".into(),
                });
            }
        }
        catalog
            .validate()
            .unwrap_or_else(|e| panic!("{service}({role:?}) の軸消費は許可されるべき: {e}"));
        assert!(
            UsageBasis::AxisConsumption(Axis::Net).is_metered_for(role),
            "{service}({role:?}) は対応表でも許可されていること"
        );
    }
    // 計測点が無い Role は表でも閉じている——開いていると「単価を入れたのに
    // 請求が出ない」という最悪の壊れ方をする（`is_metered_for` の doc）。
    //
    // | `Database` | 件数の計測点が無い（他の Role は「そのノードが処理した件数」を持つ） |
    // |---|---|
    // | `Inference` | 量は届いている（段3 で流路が入った）が、数えているのはトークンであって、軸（CPU/IO/…）の消費は1つも持たない（docs/60 §5.3） |
    for closed in [Role::Database, Role::Inference] {
        assert!(
            !UsageBasis::AxisConsumption(Axis::Net).is_metered_for(closed),
            "{closed:?}: 計測点が無いのに軸課金が許可されている（黙って0円になる）"
        );
    }
}

/// 旧形式のリクエスト単価を `Inference` に書くと、読み込みが失敗する（docs/60）。
///
/// 異常な入力を別の意味へ変換せず、水際で断る。`Served` へ寄せると計測点が無いので黙って0円、
/// `UnitUptime` へ寄せると「1Kリクエスト」と書いた明細が稼働時間で計算される別の嘘になる。
///
/// これが崩れる変異: `validate` の判定を消す／`legacy_request_basis` が
/// `Inference` に何かを返すようにする。
#[test]
fn a_legacy_request_rate_on_inference_is_refused_when_the_catalog_loads() {
    let ron = |role: &str| {
        format!(
            r#"(
        services: [(
            id: "x", name: "X", role: {role},
            default_variant: "v",
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1,
                        cost_per_1k_req_usd: 0.5, base_latency_ms: 1.0)],
        )],
    )"#
        )
    };
    // 前提——計測点が在る Role では今までどおり読める
    // （これが無いと「何を書いても失敗する」でも緑になる）
    Catalog::from_ron(&ron("Compute")).expect("Compute では旧形式が読めること");

    let err = Catalog::from_ron(&ron("Inference"))
        .expect_err("⚠️ **`Inference` に旧形式のリクエスト単価が通ってしまう**");
    let text = format!("{err}");
    assert!(
        text.contains("cost_per_1k_req_usd"),
        "⚠️ **何が悪いのか言っていない**: {text}"
    );

    // 0 なら通る——「書いていない」を失敗にしない
    let zero = r#"(
        services: [(
            id: "x", name: "X", role: Inference,
            default_variant: "v",
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1,
                        base_latency_ms: 1.0)],
        )],
    )"#;
    Catalog::from_ron(zero).expect("旧形式の単価を書かなければ読めること");
}

/// `Inference` に開いている計測元は3つだけ（docs/60 §5.3）——稼働時間と、入力・出力トークン。
///
/// `Received`・`Served`・`AxisConsumption` は計測点が無いので閉じたまま
/// （書けてしまうと、単価を入れたのに請求が出ない）。
///
/// これが崩れる変異: `is_metered_for` の `Inference` の枝を余分に開ける／
/// トークンの枝を閉じる（段3 の課金がまるごと 0 になる）。
#[test]
fn inference_is_only_charged_by_uptime_and_tokens() {
    use sim_core::catalog::Axis;
    // 候補を数え漏らさない——新しい計測元をここへ足し忘れると、
    // 「開いているのに見ていない」が黙って通る
    let allowed: Vec<UsageBasis> = [
        UsageBasis::UnitUptime,
        UsageBasis::ProvisionedUptime,
        UsageBasis::EphemeralStorageGbSeconds,
        UsageBasis::Received,
        UsageBasis::Served,
        UsageBasis::Enqueued,
        UsageBasis::CacheHit,
        UsageBasis::OriginRequest,
        UsageBasis::AxisConsumption(Axis::Cpu),
        UsageBasis::AxisConsumption(Axis::Net),
        UsageBasis::InputTokens,
        UsageBasis::OutputTokens,
    ]
    .into_iter()
    .filter(|b| b.is_metered_for(Role::Inference))
    .collect();
    assert_eq!(
        allowed,
        vec![
            UsageBasis::UnitUptime,
            UsageBasis::InputTokens,
            UsageBasis::OutputTokens,
        ],
        "⚠️ **`Inference` に開いている計測元が変わった**——\
         **開けすぎなら「書けても黙って0円」、閉じすぎなら「課金が消える」**"
    );
}

#[test]
fn two_components_on_the_same_meter_stay_separate_lines() {
    // Fargateの形: vCPU時間とメモリGB時間はどちらも UptimeHours。メーター単位で集計すると
    // 2つが合算され、画面で区別できず出典IDも衝突する。出荷カタログがこの形なので、そのまま検査する。
    let catalog = Catalog::slice_default();
    let fargate = catalog.service("fargate").expect("fargate");
    let pricing = fargate.effective_pricing(fargate.default_variant());
    assert!(
        pricing
            .iter()
            .filter(|p| p.meter == BillingMeter::UptimeHours)
            .count()
            == 2,
        "Fargateは vCPU と メモリ で2件の時間課金を持つ: {pricing:?}"
    );

    // fargateを置いたグラフを回して、内訳が2行に分かれることを確かめる
    let mission = Mission::from_ron(MISSIONS[4].1).expect("mission");
    let mut graph = mission.initial.to_graph();
    graph.add_node(sim_core::ServiceRef::new("fargate", "task-0.5vcpu"));
    let mut s = Simulation::new(mission, catalog, graph);
    while !s.is_finished() {
        s.tick();
    }
    let lines = s.summary().cost_breakdown;
    let ids: Vec<&str> = lines
        .iter()
        .filter(|l| l.meter == BillingMeter::UptimeHours)
        .map(|l| l.component_id.as_str())
        .collect();
    assert!(
        ids.contains(&"vcpu") && ids.contains(&"memory"),
        "同じ UptimeHours でも component_id ごとに別行で出ること: {lines:?}"
    );
    let amount = |id: &str| {
        lines
            .iter()
            .find(|l| l.component_id == id)
            .map(|l| l.amount_usd)
            .unwrap_or(0.0)
    };
    // vCPU($0.02528/h) > メモリ($0.00553/h)。合算していたら片方が0になる
    assert!(
        amount("vcpu") > amount("memory") && amount("memory") > 0.0,
        "金額も別々に出ること: vcpu={} memory={}",
        amount("vcpu"),
        amount("memory")
    );
}

#[test]
fn component_ids_must_be_unique_and_source_refs_must_match_the_id_rule() {
    // 内訳の集計キーと出典IDの語幹が同じものなので、重複すると
    // 「画面では別項目に見えるのに同じIDで出典が引ける」矛盾になる
    let mut dup = Catalog::slice_default();
    for def in &mut dup.services {
        if def.id != "ec2" {
            continue;
        }
        for v in &mut def.variants {
            v.cost_per_hour_usd = 0.0;
            v.cost_per_1k_req_usd = 0.0;
            for _ in 0..2 {
                v.pricing.push(PricingComponent {
                    component_id: "uptime".into(), // わざと重複
                    meter: BillingMeter::UptimeHours,
                    rate_usd: 0.01,
                    quantity_per_rate: 1.0,
                    usage_basis: UsageBasis::UnitUptime,
                    pt_to_unit: None,
                    fidelity: Fidelity::Exact,
                    note: String::new(),
                    source_ref: None,
                    unit_label: String::new(),
                });
            }
        }
    }
    let msg = format!("{}", dup.validate().expect_err("重複は弾かれる"));
    assert!(msg.contains("重複"), "理由が読めること: {msg}");

    // 空・非kebab-caseも弾く（Markdownの見出しアンカーとして使えなくなるため）
    for bad in ["", "Uptime", "up_time", "-uptime"] {
        let mut c = catalog_with_pricing(&[(
            "ec2",
            BillingMeter::UptimeHours,
            UsageBasis::UnitUptime,
            0.01,
            1.0,
        )]);
        for def in &mut c.services {
            if def.id == "ec2" {
                for v in &mut def.variants {
                    v.pricing[0].component_id = bad.to_string();
                }
            }
        }
        assert!(c.validate().is_err(), "component_id {bad:?} は弾かれるべき");
    }

    // source_ref は ID規則から組み立てた形でなければ弾く（手書きのズレを防ぐ）
    let mut c = catalog_with_pricing(&[(
        "ec2",
        BillingMeter::UptimeHours,
        UsageBasis::UnitUptime,
        0.01,
        1.0,
    )]);
    let expected = source_ref_for("aws", "ec2", "t3.micro", "t0");
    assert_eq!(
        expected, "catalog-provenance.md#aws-ec2-t3micro-t0",
        "ID規則: provider-service-variant-component（'.'や'_'は落とす）"
    );
    for def in &mut c.services {
        if def.id == "ec2" {
            for v in &mut def.variants {
                v.pricing[0].source_ref = Some("https://aws.amazon.com/ec2/pricing/".into());
            }
        }
    }
    let msg = format!("{}", c.validate().expect_err("URL直書きは弾かれる"));
    assert!(msg.contains("source_ref"), "理由が読めること: {msg}");
}

// ---- ノード別内訳（Dα1-0④ / docs/05 §4）----

/// ノード別コストの合計が総額と一致すること。
///
/// 計上を `charge` 系に通す理由そのもの——計上点は多く、どこかで「総額には足したがノード別には
/// 足さない」と内訳が静かに欠ける。合計の一致を固定しておけば、計上点を足した人が気付ける。
///
/// 許容誤差は、総額（固定費→従量の一括）とノード別（建物ごとに組み替えた和）で
/// 加算順が違い、最下位ビットがずれうるため。
#[test]
fn per_node_costs_add_up_to_the_total() {
    let catalog = Catalog::slice_default();
    for (id, src) in MISSIONS {
        let mission = Mission::from_ron(src).expect("mission");
        let graph = mission.initial.to_graph();
        let mut sim = Simulation::new(mission, catalog.clone(), graph);
        while !sim.is_finished() {
            sim.tick();
        }
        let sum = sim.summary();
        let per_node: f64 = sum.node_costs.iter().map(|(_, c)| *c).sum();
        assert!(
            (per_node - sum.total_cost_usd).abs() < 1e-9,
            "{id}: ノード別の合計が総額と一致すること（{per_node} vs {}）",
            sum.total_cost_usd
        );
        assert!(!sum.node_costs.is_empty(), "{id}: 内訳が空でないこと");
    }
}

/// tickごとの内訳も、そのtickの増分と辻褄が合う。
#[test]
fn each_tick_reports_its_own_node_costs() {
    let catalog = Catalog::slice_default();
    let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
    let graph = mission.initial.to_graph();
    let mut sim = Simulation::new(mission, catalog, graph);
    let mut prev_total = 0.0;
    let mut ticks = 0;
    while !sim.is_finished() {
        let r = sim.tick();
        let per_node: f64 = r.node_costs.iter().map(|(_, c)| *c).sum();
        let delta = r.cost_usd_total - prev_total;
        assert!(
            (per_node - delta).abs() < 1e-9,
            "t={}: このtickのノード別合計が総額の増分と一致すること（{per_node} vs {delta}）",
            r.t_min
        );
        // 0の行は落としてある・ノードID順に並んでいる（内訳UIのちらつき防止）
        assert!(
            r.node_costs.iter().all(|(_, c)| *c != 0.0),
            "0の行は含まない"
        );
        let mut sorted = r.node_costs.clone();
        sorted.sort_by_key(|(id, _)| *id);
        assert_eq!(r.node_costs, sorted, "ノードID順であること");
        prev_total = r.cost_usd_total;
        ticks += 1;
    }
    assert!(ticks > 0, "前提: tickが回っている");
}

/// 内訳の軸が明細とは別であること——明細（component_id別）では ec2/rds/alb の `uptime` が
/// 1行に合算され、「どの建物にいくら」に答えられないので、ノード別を別に持つ。
#[test]
fn the_component_breakdown_cannot_answer_which_building() {
    let catalog = Catalog::slice_default();
    let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
    let graph = mission.initial.to_graph();
    let mut sim = Simulation::new(mission, catalog, graph);
    while !sim.is_finished() {
        sim.tick();
    }
    let sum = sim.summary();
    let uptime_lines = sum
        .cost_breakdown
        .iter()
        .filter(|l| l.component_id == "uptime")
        .count();
    assert_eq!(
        uptime_lines, 1,
        "明細では uptime が1行に合算される（サービス別に分かれない）"
    );
    // 一方ノード別は建物の数だけ出る
    assert!(
        sum.node_costs.len() > 1,
        "ノード別は建物ごとに分かれる（{}件）",
        sum.node_costs.len()
    );
}

// =============================================================================
// arm64（docs/22 §4.2 手順2'-b）
// =============================================================================

/// arm64 は「一律20%安」ではない（2026-08-04取得の一次資料）。
///
/// 安くなるのは実行時間ベースの2軸だけ——`duration` と `provisioned`。
/// `requests` と `ephemeral-storage` は同額（SKUは別）。
/// カタログの単価がシムの結果として本当に出ることを見る（計上経路が別を向いていれば動かない）。
#[test]
fn arm64_costs_twenty_percent_less_on_time_based_meters_only() {
    fn run(variant: &str) -> Vec<CostLine> {
        use sim_core::{Graph, ServiceRef};
        let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
        let mut g = Graph::new();
        let a = g.add_node(ServiceRef::new("alb", "default"));
        let l = g.add_node(ServiceRef::new("lambda", variant));
        g.connect(a, l);
        // `provisioned` の計測点も通す——0 のままだと「20%安い」を確かめられない
        g.set_provisioned_concurrency(l, Some(2));
        let mut sim = Simulation::new(mission, Catalog::slice_default(), g);
        while !sim.is_finished() {
            sim.tick();
        }
        sim.summary().cost_breakdown
    }
    let amount = |lines: &[CostLine], id: &str| {
        lines
            .iter()
            .find(|l| l.component_id == id)
            .unwrap_or_else(|| panic!("{id} の明細が無い（計上経路が通っていない）"))
            .amount_usd
    };

    let x86 = run("mem-128");
    let arm = run("mem-128-arm64");

    for id in ["duration", "provisioned"] {
        let (a, x) = (amount(&arm, id), amount(&x86, id));
        assert!(x > 0.0, "{id}: x86_64 側が0では比べられない");
        // 単価は 0.0000133334 / 0.0000166667（＝ちょうど 0.8 ではない）
        assert!(
            (a / x - 0.8).abs() < 1e-4,
            "{id}: arm64 が {a} / x86_64 が {x}（比 {}）——20%安くなっていない",
            a / x
        );
    }
    // 実行回数で決まるものは同額。安くなっていたら「arm64は一律20%安」という誤りが
    // カタログに入っている（`ephemeral-storage` も同額だが、この盤面では明細に出ない）
    let (a, x) = (amount(&arm, "requests"), amount(&x86, "requests"));
    assert!(x > 0.0, "requests: x86_64 側が0では比べられない");
    assert_eq!(a, x, "requests: arm64 と x86_64 で額が違う");
}

/// arm64 バリアントは x86_64 と「単価だけ」が違う（docs/22 §4.2 決定5）。
///
/// 性能値に差を付けると、出典の無い数がシムを動かす（arm64 の性能差はワークロード次第で
/// 一次資料に数値が無い）。単価は成分ごとに規則が違う（実行時間ベースだけ20%安い）。
#[test]
fn an_arm64_variant_differs_from_its_x86_64_twin_only_in_price() {
    let catalog = Catalog::slice_default();
    let lambda = catalog.service("lambda").expect("lambda が在る");
    let mut pairs = 0;
    for arm in lambda.variants.iter().filter(|v| v.id.ends_with("-arm64")) {
        let twin = arm.id.trim_end_matches("-arm64");
        let x86 = lambda
            .variants
            .iter()
            .find(|v| v.id == twin)
            .unwrap_or_else(|| panic!("{}: 無印の相方 {twin} がカタログに無い", arm.id));

        // 性能は据え置き
        assert_eq!(
            arm.capacity_rps, x86.capacity_rps,
            "{}: capacity_rps",
            arm.id
        );
        assert_eq!(
            arm.base_latency_ms, x86.base_latency_ms,
            "{}: base_latency_ms",
            arm.id
        );
        assert_eq!(
            arm.cold_start_ms, x86.cold_start_ms,
            "{}: cold_start_ms",
            arm.id
        );
        assert_eq!(arm.scale, x86.scale, "{}: scale", arm.id);

        // 明細の構成も同じ——片方だけ成分が増減したら比べようがない
        assert_eq!(
            arm.pricing.len(),
            x86.pricing.len(),
            "{}: 明細の件数が相方と違う",
            arm.id
        );
        for a in &arm.pricing {
            let x = x86
                .pricing
                .iter()
                .find(|p| p.component_id == a.component_id)
                .unwrap_or_else(|| panic!("{}/{}: 相方に無い成分", arm.id, a.component_id));
            assert_eq!(a.meter, x.meter, "{}/{}", arm.id, a.component_id);
            assert_eq!(
                a.usage_basis, x.usage_basis,
                "{}/{}",
                arm.id, a.component_id
            );
            // 換算係数は据え置き（ここを動かすと性能差を付けたのと同じことになる）
            assert_eq!(a.pt_to_unit, x.pt_to_unit, "{}/{}", arm.id, a.component_id);
            assert_eq!(
                a.quantity_per_rate, x.quantity_per_rate,
                "{}/{}",
                arm.id, a.component_id
            );
            let want = match a.component_id.as_str() {
                // 実行時間ベースだけ20%安い（GB秒で課金されるもの）
                "duration" | "provisioned" => x.rate_usd * 0.8,
                // 実行回数・保存量ベースは同額（SKUは別だが単価は同じ）
                _ => x.rate_usd,
            };
            // 厳密な 0.8 にはならない——公表値がそれぞれ6桁で丸められているため
            // （0.0000166667 × 0.8 = 0.00001333336 に対し arm64 は 0.0000133334）。
            // 相対 1e-5 は「1桁打ち間違えた」を通さない程度には狭い
            assert!(
                (a.rate_usd - want).abs() <= want * 1e-5,
                "{}/{}: 単価 {} （期待 {want}）——arm64 は「一律20%安」ではない",
                arm.id,
                a.component_id,
                a.rate_usd
            );
            // 出典は arm64 側のものを引く（同額でもSKUが別なので使い回さない）
            assert_ne!(
                a.source_ref, x.source_ref,
                "{}/{}: x86_64 の出典を使い回している",
                arm.id, a.component_id
            );
        }
        pairs += 1;
    }
    assert_eq!(pairs, 2, "mem-128-arm64 / mem-1024-arm64 の2組");
}

// =============================================================================
// DB の従量課金（docs/51 §7.4）
// =============================================================================

/// `Role::Database` でも `Received`（届いた量）を計測できる——DynamoDB の on-demand
/// （リクエスト課金）を表すため。
#[test]
fn a_database_can_be_charged_per_request() {
    // この判断は `catalog.rs` の1本——ここで表を書き写さない
    assert!(
        UsageBasis::Received.is_metered_for(Role::Database),
        "DB に届いた量で課金できない（DynamoDB の on-demand が表せない）"
    );
    // 他の Role を壊していない——足したのであって、置き換えたのではない
    for role in [Role::LoadBalancer, Role::Cache, Role::Storage] {
        assert!(
            UsageBasis::Received.is_metered_for(role),
            "{role:?} の計測点が落ちた"
        );
    }
}

/// DynamoDB は課金の形が RDS と違う（docs/51 §1.1）——「Database が2つある」だけに
/// なっていないことを、カタログの中身で見る。
#[test]
fn the_two_databases_are_billed_in_different_ways() {
    let c = Catalog::slice_default();
    let rds = c.service("rds").expect("rds");
    let ddb = c.service("dynamodb").expect("dynamodb");
    assert_eq!(rds.role, ddb.role, "同じ Role に立っていない");

    let bases = |def: &sim_core::ServiceDef, variant: &str| -> Vec<UsageBasis> {
        def.variants
            .iter()
            .find(|v| v.id == variant)
            .unwrap_or_else(|| panic!("{variant} が無い"))
            .pricing
            .iter()
            .map(|p| p.usage_basis)
            .collect()
    };
    // RDS は時間だけ——動かしている間ずっと掛かる
    assert_eq!(bases(rds, "db.t3.small"), vec![UsageBasis::UnitUptime]);
    // DynamoDB の従量は「届いた量」——使わなければ掛からない
    assert_eq!(bases(ddb, "on-demand"), vec![UsageBasis::Received]);
    // 確保のほうは時間（RCU と WCU の2本）——使わなくても掛かる
    assert_eq!(
        bases(ddb, "provisioned"),
        vec![UsageBasis::UnitUptime, UsageBasis::UnitUptime]
    );

    // 詰まり方も違う——従量は事実上詰まらない（docs/51 §4.2 決定）
    let cap = |def: &sim_core::ServiceDef, variant: &str| {
        def.variants
            .iter()
            .find(|v| v.id == variant)
            .expect("variant")
            .capacity_rps
    };
    assert!(
        cap(ddb, "on-demand") > cap(rds, "db.t3.small") * 10.0,
        "従量が「詰まらない」と言える容量になっていない"
    );
}

/// 従量の DB は、届いた量に比例して課金される（docs/51 §7.4）。
///
/// `edge_flows` から取っているので、盤面に描いている量と同じ数。`is_metered_for` が通っても、
/// シムが charge を呼んでいなければ0円のまま——その形が復活したら鳴る。
#[test]
fn a_pay_per_request_database_costs_nothing_until_traffic_arrives() {
    use sim_core::{Graph, ServiceRef};
    let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
    let catalog = Catalog::slice_default();

    // 繋がない DynamoDB を1台だけ置く——到達量0
    let mut alone = Graph::default();
    let db = alone.add_node(ServiceRef::new("dynamodb", "on-demand"));
    alone.set_gate(db, true);
    let mut sim_alone = Simulation::new(mission.clone(), catalog.clone(), alone);
    for _ in 0..3 {
        sim_alone.tick();
    }

    assert_eq!(
        sim_alone.summary().total_cost_usd,
        0.0,
        "誰も来ていないのに従量課金が掛かった（従量の意味が無い）"
    );

    // 繋いだら掛かる——同じ盤面に道を1本足すだけ
    let mut wired = mission.initial.to_graph();
    for id in wired.nodes().iter().map(|n| n.id).collect::<Vec<_>>() {
        wired.set_gate(id, true);
    }
    let computes: Vec<_> = wired
        .nodes()
        .iter()
        .filter(|n| catalog.role_of(&n.service) == Some(Role::Compute))
        .map(|n| n.id)
        .collect();
    assert!(!computes.is_empty(), "前提: 繋ぐ元が居る");
    let ddb = wired.add_node(ServiceRef::new("dynamodb", "on-demand"));
    wired.set_gate(ddb, true);
    for c in computes {
        wired.connect(c, ddb);
    }
    let mut sim_wired = Simulation::new(mission, catalog, wired);
    let mut ddb_cost = 0.0;
    for _ in 0..3 {
        let r = sim_wired.tick();
        ddb_cost += r
            .node_costs
            .iter()
            .filter(|(id, _)| *id == ddb)
            .map(|(_, c)| *c)
            .sum::<f64>();
    }
    assert!(
        ddb_cost > 0.0,
        "繋いで流れているのに従量課金が0円（計測点が効いていない）"
    );
}

// =============================================================================
// トークンの課金（docs/60 §4.1）
// =============================================================================

/// モデルを置き、トークン量を設定して走らせ、明細を返す（docs/60 §4.1 の通しの契約を見る土台）。
fn run_bedrock(variant: &str, tokens: Option<sim_core::TokenUsage>) -> Vec<CostLine> {
    use sim_core::{Graph, ServiceRef};
    let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
    let mut g = Graph::new();
    let a = g.add_node(ServiceRef::new("alb", "default"));
    let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
    let b = g.add_node(ServiceRef::new("bedrock", variant));
    g.connect(a, l);
    g.connect(l, b);
    g.set_tokens(b, tokens);
    let mut sim = Simulation::new(mission, Catalog::slice_default(), g);
    while !sim.is_finished() {
        sim.tick();
    }
    sim.summary().cost_breakdown
}

fn line(lines: &[CostLine], id: &str) -> f64 {
    lines
        .iter()
        .find(|l| l.component_id == id)
        .unwrap_or_else(|| panic!("{id} の明細が無い（計上経路が通っていない）"))
        .amount_usd
}

/// 入力と出力が別々の明細として出て、単価差が額に出る。
///
/// これが崩れる変異（docs/60 §4.2 の1）: 出力の単価を入力と同じにする。
#[test]
fn tokens_are_charged_separately_for_input_and_output() {
    let lines = run_bedrock("standard", None);
    let input = line(&lines, "input-tokens");
    let output = line(&lines, "output-tokens");
    assert!(input > 0.0, "⚠️ **入力トークンの料金が出ていない**");
    assert!(output > 0.0, "⚠️ **出力トークンの料金が出ていない**");

    // 既定は 入力1,000 / 出力500 トークン（`TokenUsage::GAME_DEFAULT`）で、
    // `standard` の単価は 入力0.00018 / 出力0.00036（実測）。
    // 額の比は `(500 × 0.00036) / (1000 × 0.00018) = 1.0` ——量が半分・単価が倍で
    // 釣り合うので、比だけでは何も守れない。だから同じ量を流して比べる。
    //
    // 「出力は入力の N 倍」を一般則として固定しない——実測は 0.5〜15倍で、出力のほうが安い
    // モデルも在る（`Ministral 8B 3.0`）。見るのは「カタログの2つの単価が、そのままシムの額の比に
    // なる」ことだけ。実測との一致は `iac_core` の試験 `model_tier` が見る（そちらが正本）。
    let catalog = Catalog::slice_default();
    let def = catalog
        .service("bedrock")
        .expect("カタログに bedrock が在る");
    for variant in ["light", "standard", "advanced", "frontier"] {
        let rate = |basis: UsageBasis| -> f64 {
            def.variant(variant)
                .expect("variant が在る")
                .pricing
                .iter()
                .find(|c| c.usage_basis == basis)
                .unwrap_or_else(|| panic!("{variant}: {basis:?} の明細が無い"))
                .rate_usd
        };
        let only_input = run_bedrock(
            variant,
            Some(sim_core::TokenUsage {
                input_per_request: 1000.0,
                output_per_request: 0.0,
            }),
        );
        let only_output = run_bedrock(
            variant,
            Some(sim_core::TokenUsage {
                input_per_request: 0.0,
                output_per_request: 1000.0,
            }),
        );
        let i = line(&only_input, "input-tokens");
        let o = line(&only_output, "output-tokens");
        assert!(i > 0.0 && o > 0.0, "{variant}: 片方が0では比べられない");
        // 同じ量を流したときの額の比＝カタログの単価の比。
        // 出力の単価を入力と同じにする変異は、`iac_core` 側の
        // 「カタログと実測がちょうど一致する」番人が捕まえる。
        let expected = rate(UsageBasis::OutputTokens) / rate(UsageBasis::InputTokens);
        assert!(
            (o / i - expected).abs() < 1e-9,
            "{variant}: ⚠️ **同じ量を流したのに額の比が {} で、カタログの単価の比 {expected} と違う**——\
             **入出力が混ざっているか、片方の単価を読んでいない**",
            o / i
        );
    }

    // メーターが「1,000トークン」であること——`PerRequest` に化けていたら、
    // 「何回呼んだか」で課金していることになる（docs/60 §1.1 の踏んではいけない道）
    for id in ["input-tokens", "output-tokens"] {
        let l = lines
            .iter()
            .find(|l| l.component_id == id)
            .expect("明細が在る");
        assert_eq!(
            l.meter,
            BillingMeter::TokensThousand,
            "{id}: メーターがトークンでない"
        );
    }
}

/// トークン量を変えると請求が変わる（量がシムに入っている）。
///
/// これが崩れる変異（docs/60 §4.2 の2）:
/// トークン量を無視して1リクエスト1トークンにする。
#[test]
fn the_token_amount_on_the_node_actually_changes_the_bill() {
    use sim_core::TokenUsage;
    let base = run_bedrock("standard", None);
    // 入力だけ10倍——出力の額は動かないことまで見る
    let more_input = run_bedrock(
        "standard",
        Some(TokenUsage {
            input_per_request: TokenUsage::GAME_DEFAULT.input_per_request * 10.0,
            output_per_request: TokenUsage::GAME_DEFAULT.output_per_request,
        }),
    );
    let (b_in, m_in) = (
        line(&base, "input-tokens"),
        line(&more_input, "input-tokens"),
    );
    let (b_out, m_out) = (
        line(&base, "output-tokens"),
        line(&more_input, "output-tokens"),
    );
    assert!(
        (m_in / b_in - 10.0).abs() < 1e-9,
        "⚠️ **入力を10倍にしたのに額が {} 倍**（量が効いていない）",
        m_in / b_in
    );
    assert_eq!(
        b_out, m_out,
        "⚠️ **入力を変えたのに出力の額が動いた**（入出力が混ざっている）"
    );

    // 0 にすれば 0 になる——「呼んでいるが無料」も表現できる。
    // 額が0の明細は内訳に出ない（既存の畳み方）ので、「無いか0」で見る
    let none = run_bedrock(
        "standard",
        Some(TokenUsage {
            input_per_request: 0.0,
            output_per_request: 0.0,
        }),
    );
    for id in ["input-tokens", "output-tokens"] {
        let amount = none
            .iter()
            .find(|l| l.component_id == id)
            .map_or(0.0, |l| l.amount_usd);
        assert_eq!(amount, 0.0, "{id}: トークン0なのに料金が出ている");
    }
}

/// 価格帯を変えると請求が変わる（4つに畳んだ意味）。
///
/// これが崩れる変異（docs/60 §4.2 の3）: variant の単価を1つに畳む。
#[test]
fn the_price_band_actually_changes_the_bill() {
    let light = run_bedrock("light", None);
    let frontier = run_bedrock("frontier", None);
    let total = |lines: &[CostLine]| line(lines, "input-tokens") + line(lines, "output-tokens");
    let (l, f) = (total(&light), total(&frontier));
    assert!(l > 0.0, "light 側が0では比べられない");
    // 実測の単価: light 0.00005/0.0001 ／ frontier 0.0012/0.00384。
    // 既定の量（1000/500）で 20倍以上開く
    assert!(
        f / l > 20.0,
        "⚠️ **`light` と `frontier` の差が {} 倍しかない**（価格帯が効いていない）",
        f / l
    );
}

/// `Inference` へ量が届いている（流路が在る）。
///
/// 下流の腕を `Role::Database` で名指しすると届かない（docs/60 §5.2）。利用率で見る番人。
#[test]
fn the_model_node_actually_receives_load() {
    use sim_core::{Graph, ServiceRef};
    let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
    let mut g = Graph::new();
    let a = g.add_node(ServiceRef::new("alb", "default"));
    let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
    let b = g.add_node(ServiceRef::new("bedrock", "standard"));
    g.connect(a, l);
    g.connect(l, b);
    let mut sim = Simulation::new(mission, Catalog::slice_default(), g);
    let mut seen_util = false;
    let mut seen_edge = false;
    while !sim.is_finished() {
        let r = sim.tick();
        if r.node_stats
            .iter()
            .any(|n| n.id == b && n.utilization > 0.0)
        {
            seen_util = true;
        }
        if r.edge_flows
            .iter()
            .any(|(f, t, q)| *f == l && *t == b && *q > 0.0)
        {
            seen_edge = true;
        }
    }
    assert!(seen_util, "⚠️ **モデルのノードが一度も動いていない**");
    assert!(
        seen_edge,
        "⚠️ **`Lambda → Bedrock` の辺に流量が出ていない**（線が描かれない）"
    );
}

/// 同期の呼び出しなら、通らないときは要求も通らない（待ち先が閉じていても成功する、を作らない）。
///
/// これが崩れる変異: 門の判定を消す／`inference_of` の割合を常に 1.0 にする。
#[test]
fn a_closed_model_fails_the_requests_that_were_waiting_for_it() {
    use sim_core::{Graph, ServiceRef};
    let run = |gate_open: bool| {
        let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
        let mut g = Graph::new();
        let a = g.add_node(ServiceRef::new("alb", "default"));
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        let b = g.add_node(ServiceRef::new("bedrock", "standard"));
        g.connect(a, l);
        g.connect(l, b);
        if !gate_open {
            g.set_gate(b, false);
        }
        let mut sim = Simulation::new(mission, Catalog::slice_default(), g);
        while !sim.is_finished() {
            sim.tick();
        }
        sim.summary()
    };
    let open = run(true);
    let closed = run(false);
    assert!(
        open.availability_pct > 0.0,
        "前提: 門が開いていれば捌けている"
    );
    assert_eq!(
        closed.availability_pct, 0.0,
        "⚠️ **モデルの門を閉じたのに要求が成功している**——\\
         **待っているのに、待ち先が閉じていても通る**（同期の意味が壊れている）"
    );
    // 料金も出ない——AWS へ届いていない呼び出しは課金されない
    let tokens: f64 = closed
        .cost_breakdown
        .iter()
        .filter(|l| l.meter == BillingMeter::TokensThousand)
        .map(|l| l.amount_usd)
        .sum();
    assert_eq!(tokens, 0.0, "⚠️ **届いていない呼び出しに課金している**");
}

/// 容量を超えたぶんは通らない（DB の段と同じ規則）。
///
/// 容量は1モデルの持ち物で、繋いだワーカーの数では増えない——ワーカーごとに飽和させると、
/// 台数がそのまま容量倍率になる。
///
/// これが崩れる変異: 割合をワーカーごとに計算する／割合を常に 1.0 にする。
#[test]
fn a_model_over_its_capacity_drops_the_excess_and_charges_only_what_got_through() {
    use sim_core::{Graph, ServiceRef};
    // ワーカーを2台にする——1台なら per-worker と合算が同じ値になり、
    // 「ワーカーごとに飽和させる」変異を捕まえられない。
    //
    // 容量は「1台ぶんの呼び出しでは足りるが、2台ぶんでは足りない」に取る:
    //
    // | ワーカー1台あたりの呼び出し | Lambda の容量 400 rps が上限（`mem-128`） |
    // |---|---|
    // | モデルの容量 600 rps | 1台（〜400）なら通る／2台（〜800）なら溢れる |
    //
    // ワーカーごとに飽和させる実装だと、2台とも「自分は容量内」と判断して全部通ってしまう。
    let with_capacity = |rps: f64| {
        let mut catalog = Catalog::slice_default();
        for def in &mut catalog.services {
            if def.id == "bedrock" {
                for v in &mut def.variants {
                    v.capacity_rps = rps;
                }
            }
        }
        catalog
    };
    let run = |catalog: Catalog, workers: usize| {
        let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
        let mut g = Graph::new();
        let a = g.add_node(ServiceRef::new("alb", "default"));
        let b = g.add_node(ServiceRef::new("bedrock", "standard"));
        for _ in 0..workers {
            let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.connect(a, l);
            g.connect(l, b);
        }
        let mut sim = Simulation::new(mission, catalog, g);
        while !sim.is_finished() {
            sim.tick();
        }
        sim.summary()
    };

    // ①どのワーカーも単独では容量内、合計では容量超過——「ワーカーごとに飽和させる」変異を
    // 捕まえる唯一の形。値は実測: この盤面ではワーカー1台あたり約 10 rps・2台で約 20 rps が
    // モデルへ流れる（上限は Lambda の容量ではなくミッションの需要）。合っているかは下の「前提」が毎回確かめる。
    const MODEL_CAP: f64 = 15.0;
    //
    // 飽和させる前の値で見る——`edge_flows` は割合を掛けたあとなので、「合計 > 容量」を
    // 見ようとすると丸め誤差頼みになる。モデルの利用率は飽和させる前の `合計 ÷ 容量`
    // （`sim/workers.rs` の ②'）で 1 を超えうるので、そこで見る。
    //
    // | 利用率 > 1 | 合計が容量を超えている（合算しないと出ない） |
    // |---|---|
    // | 利用率 < 台数 | 1台あたりの取り分は容量以下（ワーカーごとなら通ってしまう） |
    //
    // 「1台あたり＝合計÷台数」は取り分が同じときだけ言えるので、取り分が等しいことも確かめる
    // （割合は両者に同じだけ掛かるので、掛けたあとの `edge_flows` が等しければ掛ける前も等しい）。
    {
        let mission = Mission::from_ron(MISSIONS[0].1).expect("mission");
        let mut g = Graph::new();
        let a = g.add_node(ServiceRef::new("alb", "default"));
        let b = g.add_node(ServiceRef::new("bedrock", "standard"));
        let mut workers = Vec::new();
        for _ in 0..2 {
            let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.connect(a, l);
            g.connect(l, b);
            workers.push(l);
        }
        let mut sim = Simulation::new(mission, with_capacity(MODEL_CAP), g);
        let mut saw_the_shape = false;
        while !sim.is_finished() {
            let r = sim.tick();
            // 飽和させる前の合計 ÷ 容量
            let util = r
                .node_stats
                .iter()
                .find(|n| n.id == b)
                .map_or(0.0, |n| n.utilization);
            // 取り分が等しいか（割合を掛けたあとでも比は変わらない）
            let per_worker: Vec<f64> = workers
                .iter()
                .map(|w| {
                    r.edge_flows
                        .iter()
                        .filter(|(f, t, _)| f == w && *t == b)
                        .map(|(_, _, q)| *q)
                        .sum()
                })
                .collect();
            let even = per_worker
                .iter()
                .all(|q| (q - per_worker[0]).abs() < 1e-9 && *q > 0.0);
            // `1 < 利用率 < 2`——合計は溢れているが、1台あたりは容量内
            if even && util > 1.0 && util < workers.len() as f64 {
                saw_the_shape = true;
            }
        }
        assert!(
            saw_the_shape,
            "⚠️ **前提が立っていない**——**「1台では容量内・合計では超過」という tick が1つも無い**。\
             ⚠️ **この形が無いと、ワーカーごとに飽和させる変異を捕まえられない**（1台構成と同じ）"
        );
    }
    // ②ワーカーを増やしてもモデルの詰まり方は変わらない——容量はモデル1台の持ち物なので、
    // 何台で運ぼうがモデルへ届く合計も通る割合も同じ。ワーカーごとに飽和させる実装だと、
    // 台数を増やすほど通る。
    //
    // 実測: 1台 19.149% / 2台 19.149%（同じ）。ワーカーごとに判定する変異では 2台が 37.480%。
    // 「2台のほうが悪い」では捕まらない（変異でも悪いまま）。
    let one_tight = run(with_capacity(MODEL_CAP), 1);
    let two_tight = run(with_capacity(MODEL_CAP), 2);
    assert_eq!(
        two_tight.availability_pct, one_tight.availability_pct,
        "⚠️ **ワーカーの台数でモデルの詰まり方が変わっている**（1台 {} / 2台 {}）——\
         **ワーカーごとに容量を判定している**（台数がそのまま容量倍率になっている）",
        one_tight.availability_pct, two_tight.availability_pct
    );
    // 前提——容量を広げれば、どちらの台数でも詰まらない。
    // これが無いと「常に同じ値」を返す実装でも通る
    let two_roomy = run(Catalog::slice_default(), 2);
    assert_eq!(
        two_roomy.availability_pct, 100.0,
        "前提: 広ければ2台でも全部通る"
    );
    assert!(
        two_tight.availability_pct < two_roomy.availability_pct,
        "前提: 狭めれば落ちる（{} vs {}）",
        two_tight.availability_pct,
        two_roomy.availability_pct
    );

    // ③極端に狭めれば、ほとんど通らない——割合の掛かり方そのものの確認
    let roomy = run(Catalog::slice_default(), 1);
    let tight = run(with_capacity(1.0), 1);
    assert!(roomy.availability_pct > 0.0, "前提: 広ければ捌けている");
    assert!(
        tight.availability_pct < roomy.availability_pct,
        "⚠️ **モデルの容量を 1 rps にしたのに可用性が下がらない**（{} → {}）——\\
         **同期なのに容量超過が成功率へ出ていない**",
        roomy.availability_pct,
        tight.availability_pct
    );
    // 通ったぶんだけ課金する——溢れた呼び出しは AWS へ届いていない
    let tokens = |s: &sim_core::SimSummary| -> f64 {
        s.cost_breakdown
            .iter()
            .filter(|l| l.meter == BillingMeter::TokensThousand)
            .map(|l| l.amount_usd)
            .sum()
    };
    assert!(
        tokens(&tight) < tokens(&roomy),
        "⚠️ **溢れた呼び出しにも課金している**（{} vs {}）",
        tokens(&tight),
        tokens(&roomy)
    );
    assert!(tokens(&tight) > 0.0, "⚠️ **通ったぶんまで消えている**");
}
