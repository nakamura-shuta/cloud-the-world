//! スキーマ適合テスト（C2-5〜7）: docs/06「課金明細モデル」「§5 provider名前空間」と
//! docs/07 §10「リージョン」で定めた器が、設計どおりに実装されているかを検査する。
//!
//! 主眼は「既存データが無修正で読め、挙動が変わらないこと」と
//! 「曖昧・不整合な定義がロード時に弾かれること」の2点。

use sim_core::{
    BillingMeter, Catalog, CatalogError, Fidelity, Mission, Role, ServiceRef, UsageBasis,
};

const CATALOG_RON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/catalog.ron"
));

const MISSION01_RON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/missions/mission01.ron"
));

// ---- 後方互換: 既存データが無修正で読めること ----

/// 省略時の既定（後方互換の要）。出荷カタログは regions を宣言しているので、
/// 「書かなければ単一リージョン扱い」の契約はフィクスチャで固定する。
#[test]
fn omitted_region_fields_fall_back_to_single_region() {
    let ron = r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)],
        )],
    )"#;
    let c = Catalog::from_ron(ron).expect("省略形のカタログが読めること");
    assert_eq!(c.provider, "aws", "provider省略時は aws");
    assert!(
        c.regions.is_empty(),
        "regions省略時は空（単一リージョン扱い＝距離0・係数1.0）"
    );
    assert_eq!(
        c.service("x").unwrap().scope,
        sim_core::Scope::Regional,
        "scope省略時は Regional"
    );
}

/// 出荷カタログ側（宣言した regions の内容）。
#[test]
fn shipped_catalog_declares_regions_and_global_scope() {
    let c = Catalog::from_ron(CATALOG_RON).expect("出荷カタログが読めること");
    assert_eq!(c.provider, "aws");
    assert!(c.regions.len() >= 3, "v1は3リージョン以上を収録する");
    for r in &c.regions {
        assert!(!r.country_code.is_empty(), "{}: 国旗表示用の国コード", r.id);
        assert!(r.price_factor > 0.0, "{}: 料金係数は正", r.id);
        // 自分自身への距離は持たない（同一リージョンは常に0として扱う）
        assert!(
            !r.inter_latency_ms.contains_key(&r.id),
            "{}: 自己距離",
            r.id
        );
        for (other, ms) in &r.inter_latency_ms {
            assert!(*ms > 0.0 && ms.is_finite(), "{} -> {other}: 片道距離", r.id);
            assert!(
                c.region(other).is_some(),
                "{} -> {other}: 未知のリージョンを指している",
                r.id
            );
        }
    }
    // CloudFrontだけGlobal・S3はRegional（名前空間だけ世界共通＝図鑑の教材）
    assert_eq!(
        c.service("cloudfront").unwrap().scope,
        sim_core::Scope::Global,
        "CloudFrontはエッジ網なのでリージョンに属さない"
    );
    assert_eq!(
        c.service("s3").unwrap().scope,
        sim_core::Scope::Regional,
        "S3はRegional（グローバルなのはバケット名の名前空間だけ）"
    );
}

/// 省略時の既定（後方互換）。出荷ミッションは東京を宣言しているので、
/// 「書かなければ単一リージョン扱い」はフィクスチャで固定する。
#[test]
fn omitted_mission_region_fields_fall_back_to_single_region() {
    let ron = r#"(
        id: "t", title: "t", brief: "t", duration_min: 10, seed: 1,        demand: [(t_min: 0, rps: 1.0)],
        initial: (nodes: [ServiceRef(service: "alb", variant: "default")], edges: []),
        clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0),
        par_changes: 1,
    )"#;
    let m = Mission::from_ron(ron).expect("省略形のミッションが読めること");
    assert!(m.regions.is_empty(), "regions省略時は空＝単一リージョン");
    assert_eq!(m.demand_region, None);
    assert_eq!(m.effective_demand_region(), None, "距離0・係数1.0の扱い");
    assert!(m.initial.node_regions.is_empty());
    assert!(
        m.initial
            .to_graph()
            .nodes()
            .iter()
            .all(|n| n.region.is_none())
    );
}

#[test]
fn existing_mission_parses_with_defaults() {
    let m = Mission::from_ron(MISSION01_RON).expect("既存ミッションは無修正で読めること");
    assert_eq!(
        m.regions,
        vec!["ap-northeast-1".to_string()],
        "出荷ミッションは東京を宣言している（カタログの料金が東京の実額なので）"
    );
    assert!(
        m.initial.node_regions.is_empty(),
        "node_regions省略時は空＝全ノードが既定リージョン"
    );
    let g = m.initial.to_graph();
    assert!(
        g.nodes().iter().all(|n| n.region.is_none()),
        "リージョン未指定のノードは None（既定リージョン）"
    );
    assert!(
        g.nodes().iter().all(|n| n.service.provider == "aws"),
        "provider省略時は aws"
    );
}

#[test]
fn node_regions_are_applied_to_graph() {
    let ron = r#"(
        id: "t", title: "t", brief: "t", duration_min: 10, seed: 1,        regions: ["ap-northeast-1", "us-east-1"],
        demand: [(t_min: 0, rps: 1.0)],
        initial: (
            nodes: [(service: "alb", variant: "default"), (service: "ec2", variant: "t3.micro")],
            edges: [(0, 1)],
            node_regions: {1: "us-east-1"},
        ),
        clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0),
        par_changes: 1,
    )"#;
    let m = Mission::from_ron(ron).expect("region付きミッションが読めること");
    assert_eq!(m.regions[0], "ap-northeast-1", "先頭が既定リージョン");
    let g = m.initial.to_graph();
    assert_eq!(g.nodes()[0].region, None, "未指定ノードは既定リージョン");
    assert_eq!(
        g.nodes()[1].region.as_deref(),
        Some("us-east-1"),
        "指定ノードにリージョンが載る"
    );
}

// ---- provider名前空間 ----

#[test]
fn other_provider_refs_do_not_resolve() {
    let c = Catalog::from_ron(CATALOG_RON).unwrap();
    assert!(
        c.resolve(&ServiceRef::new("ec2", "t3.micro")).is_some(),
        "既定プロバイダは解決できる"
    );
    assert!(
        c.resolve(&ServiceRef::with_provider("gcp", "ec2", "t3.micro"))
            .is_none(),
        "別プロバイダの参照はこのカタログでは解決されない"
    );
    assert!(
        c.role_of(&ServiceRef::with_provider("gcp", "ec2", "t3.micro"))
            .is_none()
    );
}

// ---- 課金明細（レガシー合成が現行と一致すること） ----

/// 旧2フィールドからの合成が旧実装と同じ額・同じ計測元になること（後方互換の要）。
///
/// 出荷カタログは `pricing` へ移行済みでこの経路を通らないが、合成は「旧RONを無修正で読める」
/// 保証そのものなので、レガシー形式のフィクスチャで固定する（利用者が書いた旧形式のカタログ・
/// アーカイブ済みの資産を読めなくしない）。
#[test]
fn legacy_pricing_synthesis_matches_old_fields() {
    // 7Roleすべてを旧形式（pricingなし・旧2フィールドあり）で並べる
    let ron = r#"(
        services: [
            (id: "lb", name: "LB", role: LoadBalancer, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.03, base_latency_ms: 1.0)]),
            (id: "cp", name: "CP", role: Compute, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.10, base_latency_ms: 1.0)]),
            (id: "db", name: "DB", role: Database, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.25, base_latency_ms: 1.0)]),
            (id: "ca", name: "CA", role: Cache, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.02, base_latency_ms: 1.0, cost_per_1k_req_usd: 0.0001, hit_ratio: 0.6)]),
            (id: "qu", name: "QU", role: Queue, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0, cost_per_1k_req_usd: 0.0004)]),
            (id: "st", name: "ST", role: Storage, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.01, base_latency_ms: 1.0, cost_per_1k_req_usd: 0.0004)]),
            (id: "sl", name: "SL", role: Serverless, default_variant: "v", variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0, cost_per_1k_req_usd: 0.01)]),
        ],
    )"#;
    let c = Catalog::from_ron(ron).expect("旧形式のカタログは無修正で読めること");
    for def in &c.services {
        for v in &def.variants {
            let components = def.effective_pricing(v);

            let uptime: Vec<_> = components
                .iter()
                .filter(|p| p.meter == BillingMeter::UptimeHours)
                .collect();
            if v.cost_per_hour_usd != 0.0 {
                assert_eq!(uptime.len(), 1, "{}/{}: 時間課金が1件", def.id, v.id);
                assert_eq!(uptime[0].rate_usd, v.cost_per_hour_usd);
                assert_eq!(uptime[0].quantity_per_rate, 1.0);
                assert_eq!(uptime[0].usage_basis, UsageBasis::UnitUptime);
                assert_eq!(uptime[0].fidelity, Fidelity::Exact);
                assert_eq!(uptime[0].component_id, "uptime", "合成のIDは固定");
            } else {
                assert!(
                    uptime.is_empty(),
                    "{}/{}: 固定費0なら項目なし",
                    def.id,
                    v.id
                );
            }

            let per_req: Vec<_> = components
                .iter()
                .filter(|p| p.meter == BillingMeter::PerRequest)
                .collect();
            if v.cost_per_1k_req_usd != 0.0 {
                assert_eq!(per_req.len(), 1, "{}/{}: 従量課金が1件", def.id, v.id);
                assert_eq!(per_req[0].rate_usd, v.cost_per_1k_req_usd);
                assert_eq!(
                    per_req[0].quantity_per_rate, 1000.0,
                    "旧フィールドは1000リクエスト基準"
                );
                assert_eq!(per_req[0].component_id, "requests", "合成のIDは固定");
                // docs/06: Cache=Received / Queue=Enqueued / それ以外=Served
                let expected = match def.role {
                    Role::Cache => UsageBasis::Received,
                    Role::Queue => UsageBasis::Enqueued,
                    _ => UsageBasis::Served,
                };
                assert_eq!(
                    per_req[0].usage_basis, expected,
                    "{}/{}: Role別の計測元",
                    def.id, v.id
                );
            } else {
                assert!(per_req.is_empty(), "{}/{}: 従量0なら項目なし", def.id, v.id);
            }
        }
    }
}

/// 出荷カタログ側の検査: 全variantが `pricing` へ移行し、旧フィールドが残っていないこと（★優先-2）。
#[test]
fn shipped_catalog_is_fully_migrated_to_explicit_pricing() {
    let c = Catalog::from_ron(CATALOG_RON).expect("出荷カタログが読めること");
    assert_eq!(c.as_of, "2026-07-30", "料金の基準時点が記録されていること");
    assert!(!c.sources.is_empty(), "出典URLが記録されていること");
    for def in &c.services {
        for v in &def.variants {
            assert!(
                !v.pricing.is_empty(),
                "{}/{}: pricing が空（実額化の取りこぼし）",
                def.id,
                v.id
            );
            assert_eq!(
                (v.cost_per_hour_usd, v.cost_per_1k_req_usd),
                (0.0, 0.0),
                "{}/{}: 旧フィールドが残っている（pricingへ完全移行する規則に反する）",
                def.id,
                v.id
            );
            for p in &v.pricing {
                assert!(
                    p.source_ref.is_some(),
                    "{}/{}/{}: 実額化した明細には出典IDが必要",
                    def.id,
                    v.id,
                    p.component_id
                );
                if p.fidelity == Fidelity::Approximate {
                    assert!(
                        !p.note.trim().is_empty(),
                        "{}/{}/{}: 近似には理由(note)が必要",
                        def.id,
                        v.id,
                        p.component_id
                    );
                }
            }
        }
    }
}

/// EC2は5種類のインスタンスタイプを再現できる。
///
/// 料金は AWS Pricing API の実額（東京・Linux・共有テナンシー・オンデマンド）で、
/// 出典は `catalog-provenance.md#aws-ec2-<正規化ID>-uptime` に1件ずつある。
/// `capacity_rps` / `base_latency_ms` は実測ではない——AWSが相当する値を
/// 公開していないので、vCPU/メモリの差と「t3はバースト、m5/c5は持続性能」から
/// 置いたモデリング判断である（→ provenance §3 ec2 の注記）。
///
/// 値そのものを固定している——黙って動くとミッションの想定解・予算が全部ずれるので、
/// 変えるときはこのテストごと直す。
#[test]
fn the_shipped_ec2_catalog_has_five_reproducible_instance_types() {
    let c = Catalog::from_ron(CATALOG_RON).expect("出荷カタログが読めること");
    let ec2 = c.service("ec2").expect("ec2 がカタログにある");

    // (id, capacity_rps, base_latency_ms, uptime の rate_usd)
    let expected = [
        ("t3.micro", 100.0, 20.0, 0.0136),
        ("t3.small", 220.0, 18.0, 0.0272),
        ("t3.medium", 400.0, 16.0, 0.0544),
        ("c5.large", 700.0, 12.0, 0.107),
        ("m5.large", 650.0, 14.0, 0.124),
    ];
    assert_eq!(
        ec2.variants.len(),
        expected.len(),
        "EC2のバリアント数が変わっている（在るのは {:?}）",
        ec2.variants.iter().map(|v| &v.id).collect::<Vec<_>>()
    );
    for (id, capacity, latency, rate) in expected {
        let v = ec2
            .variant(id)
            .unwrap_or_else(|| panic!("{id} がカタログから引けない"));
        assert_eq!(v.capacity_rps, capacity, "{id}: capacity_rps");
        assert_eq!(v.base_latency_ms, latency, "{id}: base_latency_ms");
        let uptime = v
            .pricing
            .iter()
            .find(|p| p.component_id == "uptime")
            .unwrap_or_else(|| panic!("{id}: uptime の明細が無い"));
        assert_eq!(uptime.rate_usd, rate, "{id}: uptime の実額");
        assert_eq!(uptime.meter, BillingMeter::UptimeHours, "{id}: メーター");
        assert_eq!(uptime.usage_basis, UsageBasis::UnitUptime, "{id}: 計測元");
        // 転送料は5種類とも同じ——インスタンスタイプで単価が変わらないので、
        // 片方だけ違うと同Role内の比較が歪む（provenance §5 の論点と同じ）
        let transfer = v
            .pricing
            .iter()
            .find(|p| p.component_id == "transfer-out")
            .unwrap_or_else(|| panic!("{id}: transfer-out の明細が無い"));
        assert_eq!(transfer.rate_usd, 0.114, "{id}: 転送の実額");
        assert_eq!(
            transfer.pt_to_unit,
            Some(0.00002),
            "{id}: ネット1ptのGB換算"
        );
    }

    // 既定は増やしても動かさない——既存のセーブ・ミッション・ゴールデンの結果が全部ずれる
    assert_eq!(
        ec2.default_variant().id,
        "t3.micro",
        "既定バリアントが動いている"
    );
}

#[test]
fn cache_and_queue_use_role_specific_basis() {
    let c = Catalog::from_ron(CATALOG_RON).unwrap();
    // CloudFront(Cache) は受信量、SQS(Queue) は投入量で数える（旧実装の課金と一致させるため）
    let cf = c.service("cloudfront").expect("cloudfront");
    let basis = cf
        .effective_pricing(cf.default_variant())
        .into_iter()
        .find(|p| p.meter == BillingMeter::PerRequest)
        .map(|p| p.usage_basis);
    assert_eq!(basis, Some(UsageBasis::Received), "Cache=Received");

    let sqs = c.service("sqs").expect("sqs");
    let basis = sqs
        .effective_pricing(sqs.default_variant())
        .into_iter()
        .find(|p| p.meter == BillingMeter::PerRequest)
        .map(|p| p.usage_basis);
    assert_eq!(basis, Some(UsageBasis::Enqueued), "Queue=Enqueued");
}

#[test]
fn explicit_pricing_takes_precedence_over_legacy() {
    let ron = r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0,
                pricing: [(
                    component_id: "c1", meter: PerRequest, rate_usd: 0.2, quantity_per_rate: 1000.0,
                    usage_basis: Served, unit_label: "1Kリクエスト",
                )],
            )],
        )],
    )"#;
    let c = Catalog::from_ron(ron).expect("明示pricingが読めること");
    let def = c.service("x").unwrap();
    let p = def.effective_pricing(def.default_variant());
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].rate_usd, 0.2);
    assert_eq!(p[0].quantity_per_rate, 1000.0);
}

// ---- 曖昧・不整合な定義はロード時に弾かれること ----

fn invalid_problems(ron: &str) -> Vec<String> {
    match Catalog::from_ron(ron) {
        Err(CatalogError::Invalid(p)) => p,
        Err(e) => panic!("整合性エラーを期待したが別のエラー: {e}"),
        Ok(_) => panic!("整合性エラーを期待したが読めてしまった"),
    }
}

#[test]
fn pricing_and_legacy_fields_cannot_coexist() {
    let problems = invalid_problems(
        r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.5, base_latency_ms: 1.0,
                pricing: [(component_id: "c1", meter: UptimeHours, rate_usd: 0.5, usage_basis: UnitUptime)],
            )],
        )],
    )"#,
    );
    assert!(
        problems.iter().any(|p| p.contains("併存")),
        "pricingと旧フィールドの併存が弾かれること: {problems:?}"
    );
}

#[test]
fn axis_consumption_requires_pt_to_unit() {
    let problems = invalid_problems(
        r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0,
                pricing: [(
                    component_id: "c1", meter: ComputeDuration, rate_usd: 0.1,
                    usage_basis: AxisConsumption(Cpu),
                    fidelity: Approximate, note: "抽象ptからの近似",
                )],
            )],
        )],
    )"#,
    );
    assert!(
        problems.iter().any(|p| p.contains("pt_to_unit が必須")),
        "AxisConsumption に pt_to_unit が無いと弾かれること: {problems:?}"
    );
}

#[test]
fn pt_to_unit_is_rejected_outside_axis_consumption() {
    let problems = invalid_problems(
        r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0,
                pricing: [(
                    component_id: "c1", meter: PerRequest, rate_usd: 0.1, usage_basis: Served, pt_to_unit: Some(2.0),
                )],
            )],
        )],
    )"#,
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("AxisConsumption 以外では指定できない")),
        "無関係な pt_to_unit が弾かれること: {problems:?}"
    );
}

#[test]
fn approximate_requires_a_reason() {
    let problems = invalid_problems(
        r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0,
                pricing: [(
                    component_id: "c1", meter: DataTransferOut, rate_usd: 0.1,
                    usage_basis: AxisConsumption(Net), pt_to_unit: Some(0.001),
                    fidelity: Approximate,
                )],
            )],
        )],
    )"#,
    );
    assert!(
        problems.iter().any(|p| p.contains("note")),
        "Approximate に理由が無いと弾かれること: {problems:?}"
    );
}

#[test]
fn unknown_region_reference_is_rejected() {
    let problems = invalid_problems(
        r#"(
        regions: [(
            id: "ap-northeast-1", name: "東京", country_code: "JP",
            inter_latency_ms: {"nowhere-1": 100.0},
        )],
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)],
        )],
    )"#,
    );
    assert!(
        problems.iter().any(|p| p.contains("未知のリージョン")),
        "存在しないリージョンへの参照が弾かれること: {problems:?}"
    );
}

#[test]
fn valid_regions_parse_with_flags_and_price_factor() {
    let c = Catalog::from_ron(
        r#"(
        regions: [
            (id: "ap-northeast-1", name: "東京", country_code: "JP",
             inter_latency_ms: {"us-east-1": 150.0}),
            (id: "us-east-1", name: "バージニア", country_code: "US", price_factor: 0.9),
        ],
        services: [(
            id: "x", name: "X", role: Compute, scope: Global,
            default_variant: "v",
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)],
        )],
    )"#,
    )
    .expect("正しいリージョン定義は読めること");

    let tokyo = c.region("ap-northeast-1").expect("東京");
    assert_eq!(tokyo.country_code, "JP", "国旗表示用のISO国コード");
    assert_eq!(tokyo.price_factor, 1.0, "price_factor省略時は1.0");
    assert_eq!(tokyo.inter_latency_ms["us-east-1"], 150.0);
    assert_eq!(c.region("us-east-1").unwrap().price_factor, 0.9);
    assert_eq!(
        c.scope_of(&ServiceRef::new("x", "v")),
        Some(sim_core::Scope::Global),
        "scopeが読める（Global=リージョンに属さない）"
    );
}

// ---- 数値の健全性（0除算・NaN汚染・負のコストを水際で止める） ----

#[test]
fn non_finite_or_negative_numbers_are_rejected() {
    let cases: [(&str, &str); 4] = [
        (
            "負の rate_usd",
            r#"pricing: [(component_id: "c1", meter: PerRequest, rate_usd: -0.1, usage_basis: Served)]"#,
        ),
        (
            "NaN の pt_to_unit",
            r#"pricing: [(component_id: "c1", meter: ComputeDuration, rate_usd: 0.1, usage_basis: AxisConsumption(Cpu), pt_to_unit: Some(NaN), fidelity: Approximate, note: "近似")]"#,
        ),
        (
            "0 の quantity_per_rate",
            r#"pricing: [(component_id: "c1", meter: PerRequest, rate_usd: 0.1, quantity_per_rate: 0.0, usage_basis: Served)]"#,
        ),
        (
            "無限大の pt_to_unit",
            r#"pricing: [(component_id: "c1", meter: DataTransferOut, rate_usd: 0.1, usage_basis: AxisConsumption(Net), pt_to_unit: Some(inf), fidelity: Approximate, note: "近似")]"#,
        ),
    ];
    for (label, pricing) in cases {
        let ron = format!(
            r#"(services: [(id: "x", name: "X", role: Compute, default_variant: "v", variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.0, base_latency_ms: 1.0, {pricing},
            )])])"#
        );
        assert!(Catalog::from_ron(&ron).is_err(), "{label} は弾かれること");
    }
}

#[test]
fn invalid_capacity_and_region_numbers_are_rejected() {
    // 容量0は「割り算の分母が0」になるため必ず弾く
    assert!(
        Catalog::from_ron(
            r#"(services: [(id: "x", name: "X", role: Compute, default_variant: "v", variants: [(
                id: "v", capacity_rps: 0.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)])])"#
        )
        .is_err(),
        "capacity_rps=0 は弾かれること"
    );
    assert!(
        Catalog::from_ron(
            r#"(regions: [(id: "a", name: "A", country_code: "JP", price_factor: -1.0)],
                services: [(id: "x", name: "X", role: Compute, default_variant: "v", variants: [(
                id: "v", capacity_rps: 1.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)])])"#
        )
        .is_err(),
        "負の price_factor は弾かれること"
    );
    assert!(
        Catalog::from_ron(
            r#"(regions: [(id: "a", name: "A", country_code: "JP", inter_latency_ms: {"a": -5.0})],
                services: [(id: "x", name: "X", role: Compute, default_variant: "v", variants: [(
                id: "v", capacity_rps: 1.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)])])"#
        )
        .is_err(),
        "負のリージョン間レイテンシは弾かれること"
    );
}

// ---- ミッションの整合性（黙って無視せず、ロード時に弾く） ----

fn mission_ron(extra_initial: &str, extra_top: &str) -> String {
    format!(
        r#"(
        id: "t", title: "t", brief: "t", duration_min: 10, seed: 1,        {extra_top}
        demand: [(t_min: 0, rps: 1.0)],
        initial: (
            nodes: [(service: "alb", variant: "default"), (service: "ec2", variant: "t3.micro")],
            edges: [(0, 1)],
            {extra_initial}
        ),
        clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0),
        par_changes: 1,
    )"#
    )
}

#[test]
fn out_of_range_indices_are_rejected() {
    assert!(
        Mission::from_ron(&mission_ron("", "").replace("edges: [(0, 1)]", "edges: [(0, 9)]"))
            .is_err(),
        "範囲外のedge添字は弾かれること"
    );
    assert!(
        Mission::from_ron(&mission_ron(
            "node_regions: {9: \"r\"},",
            "regions: [\"r\"],"
        ))
        .is_err(),
        "範囲外の node_regions キーは弾かれること（黙って無視しない）"
    );
    assert!(
        Mission::from_ron(&mission_ron("closed_gates: [7],", "")).is_err(),
        "範囲外の closed_gates は弾かれること"
    );
}

#[test]
fn node_region_must_be_within_mission_regions() {
    assert!(
        Mission::from_ron(&mission_ron(
            "node_regions: {1: \"us-east-1\"},",
            "regions: [\"ap-northeast-1\"],"
        ))
        .is_err(),
        "ミッションが許可していないリージョンへの配置は弾かれること"
    );
}

#[test]
fn demand_must_be_sorted_and_finite() {
    let ron = mission_ron("", "").replace(
        "demand: [(t_min: 0, rps: 1.0)]",
        "demand: [(t_min: 10, rps: 1.0), (t_min: 5, rps: 2.0)]",
    );
    assert!(Mission::from_ron(&ron).is_err(), "t_min降順は弾かれること");
}

#[test]
fn shipped_missions_validate_against_catalog() {
    let catalog = Catalog::from_ron(CATALOG_RON).unwrap();
    for (name, src) in shipped_missions() {
        let m = Mission::from_ron(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        m.validate_against(&catalog)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(m.provider, "aws", "{name}: provider省略時は aws");
        assert_eq!(m.chapter, 1, "{name}: chapter省略時は1");
    }
}

/// ミッションの初期構成は宣言したバリアントのまま置かれる（docs/20 §2.9-1）。
///
/// `initial.nodes` は明示指定なので、パレットの既定バリアントの影響を受けない。既定へ倒れると、
/// mission04 の `t3.small`（容量220rps）が `t3.micro`（100rps）に化けてシムの結果が黙って変わる。
#[test]
fn shipped_missions_keep_the_variant_they_declare() {
    let catalog = Catalog::from_ron(CATALOG_RON).unwrap();
    let mut non_default = 0;
    for (name, src) in shipped_missions() {
        let m = Mission::from_ron(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let graph = m.initial.to_graph();
        let placed: Vec<&ServiceRef> = graph.nodes().iter().map(|n| &n.service).collect();
        let declared: Vec<&ServiceRef> = m.initial.nodes.iter().collect();
        assert_eq!(placed, declared, "{name}: 宣言と違うバリアントで置かれた");
        // 既定と同じものばかりでは、この試験は何も見ていない——
        // 既定でないバリアントを宣言しているミッションが実在することまで見る
        non_default += declared
            .iter()
            .filter(|s| {
                catalog
                    .service(&s.service)
                    .is_some_and(|d| d.default_variant().id != s.variant)
            })
            .count();
    }
    assert!(
        non_default > 0,
        "既定でないバリアントを宣言したミッションが1つも無い（この試験が空回りしている）"
    );
}

fn shipped_missions() -> [(&'static str, &'static str); 5] {
    [
        ("mission01", MISSION01_RON),
        (
            "mission02",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission02.ron"
            )),
        ),
        (
            "mission03",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission03.ron"
            )),
        ),
        (
            "mission04",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission04.ron"
            )),
        ),
        (
            "mission05",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission05.ron"
            )),
        ),
    ]
}

// ---- 明示した既定バリアント（docs/20 §2.6） ----

/// 既定は宣言した値で、`variants` の並びを見ない（docs/20 §2.6・受入3）。
///
/// `variants[0]` を既定にすると、並べ替えで既定が変わる（明示していない既定）。
#[test]
fn the_default_variant_is_the_declared_one_not_the_first() {
    let with = |variants: &str| {
        Catalog::from_ron(&format!(
            r#"(services: [(
                id: "x", name: "X", role: Compute,
                default_variant: "small",
                variants: [{variants}],
            )])"#
        ))
        .expect("読める")
    };
    let small =
        r#"(id: "small", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)"#;
    let large =
        r#"(id: "large", capacity_rps: 99.0, cost_per_hour_usd: 0.9, base_latency_ms: 1.0)"#;

    let forward = with(&format!("{small}, {large}"));
    let reversed = with(&format!("{large}, {small}"));
    for (label, c) in [("宣言順", &forward), ("逆順", &reversed)] {
        let def = c.service("x").unwrap();
        assert_eq!(
            def.default_variant().id,
            "small",
            "{label}: 並びで既定が変わっている（先頭バリアント依存に戻っている）"
        );
        assert_eq!(def.default_variant().capacity_rps, 10.0, "{label}");
    }
}

/// 宣言値が `variants` に無ければロード時に止める（docs/20 §2.6）。
///
/// 綴り違いを実行時まで持ち越さない（通すと `default_variant()` が落ちるか、黙って先頭へ落ちる）。
#[test]
fn a_default_variant_that_does_not_exist_is_rejected() {
    let err = Catalog::from_ron(
        r#"(services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "typo",
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)],
        )])"#,
    )
    .expect_err("実在しない既定は弾かれること");
    let CatalogError::Invalid(problems) = err else {
        panic!("構文エラーではなく整合性エラーであること: {err}");
    };
    assert!(
        problems.iter().any(|p| p.contains("default_variant")),
        "何が悪いのか読めない: {problems:?}"
    );
}

/// 宣言そのものを省けない（`Option` にも `#[serde(default)]` にもしていない）。
///
/// 省けると、足し忘れたサービスだけが黙って先頭依存へ戻る。
#[test]
fn a_service_without_a_default_variant_does_not_load() {
    let err = Catalog::from_ron(
        r#"(services: [(
            id: "x", name: "X", role: Compute,
            variants: [(id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)],
        )])"#,
    )
    .expect_err("宣言の無いサービスは読めないこと");
    assert!(
        matches!(err, CatalogError::Parse(_)),
        "スキーマとして落ちること（既定で埋めていない）: {err}"
    );
}

/// 出荷カタログの全サービスが宣言している（docs/20 §2.6）。
///
/// 値の表はここに写さない（`catalog.ron` が正本）——
/// 「宣言が在って、実在するバリアントを指している」ことだけを見る。
#[test]
fn every_shipped_service_declares_a_default_variant_that_exists() {
    let c = Catalog::from_ron(CATALOG_RON).unwrap();
    for def in &c.services {
        assert!(
            !def.default_variant.is_empty(),
            "{}: default_variant が空",
            def.id
        );
        assert!(
            def.variant(&def.default_variant).is_some(),
            "{}: default_variant {:?} が variants に無い",
            def.id,
            def.default_variant
        );
    }
    // サービスを足したらここも上げる（最後は CloudWatch・docs/68 段3）
    assert_eq!(c.services.len(), 16, "サービス数（増えたら宣言も要る）");
}

#[test]
fn cross_catalog_problems_are_detected() {
    let catalog = Catalog::from_ron(CATALOG_RON).unwrap();

    let unknown_service = Mission::from_ron(
        &mission_ron("", "").replace(r#"service: "ec2""#, r#"service: "nonexistent""#),
    )
    .expect("構文としては読める");
    assert!(
        unknown_service.validate_against(&catalog).is_err(),
        "カタログに無いサービス参照が検出されること"
    );

    let unknown_region = Mission::from_ron(&mission_ron("", "regions: [\"nowhere-1\"],"))
        .expect("構文としては読める");
    assert!(
        unknown_region.validate_against(&catalog).is_err(),
        "カタログに無いリージョン参照が検出されること"
    );

    let other_provider =
        Mission::from_ron(&mission_ron("", "provider: \"gcp\",")).expect("構文としては読める");
    assert!(
        other_provider.validate_against(&catalog).is_err(),
        "provider不一致が検出されること"
    );
}

#[test]
fn invalid_clear_conditions_are_rejected() {
    // HUDは予算・P95で割って達成率を出すため、0やNaNは表示を壊す
    for (label, clear) in [
        (
            "budget 0",
            "(budget_usd: 0.0, p95_ms: 100.0, availability_pct: 99.0)",
        ),
        (
            "p95 0",
            "(budget_usd: 1.0, p95_ms: 0.0, availability_pct: 99.0)",
        ),
        (
            "budget NaN",
            "(budget_usd: NaN, p95_ms: 100.0, availability_pct: 99.0)",
        ),
        (
            "availability 120%",
            "(budget_usd: 1.0, p95_ms: 100.0, availability_pct: 120.0)",
        ),
        (
            "availability 負",
            "(budget_usd: 1.0, p95_ms: 100.0, availability_pct: -1.0)",
        ),
    ] {
        let ron = mission_ron("", "").replace(
            "clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0)",
            &format!("clear: {clear}"),
        );
        assert!(Mission::from_ron(&ron).is_err(), "{label} は弾かれること");
    }
}

#[test]
fn invalid_elastic_settings_are_rejected() {
    let elastic = |body: &str| {
        format!(
            r#"(services: [(id: "x", name: "X", role: Compute, default_variant: "v", variants: [(
                id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0,
                elastic: Some(({body})),
            )])])"#
        )
    };
    // target_util は「保とうとする使用率」なので1.0超は常時過負荷を目標にすることになる
    assert!(
        Catalog::from_ron(&elastic("min_units: 1, max_units: 4, target_util: 1.5")).is_err(),
        "target_util > 1.0 は弾かれること"
    );
    assert!(
        Catalog::from_ron(&elastic("min_units: 1, max_units: 4, target_util: 0.0")).is_err(),
        "target_util = 0 は弾かれること"
    );
    // 0 だと永久にスケールできず elastic の意味が無い
    assert!(
        Catalog::from_ron(&elastic(
            "min_units: 1, max_units: 4, target_util: 0.7, scale_per_min: 0"
        ))
        .is_err(),
        "scale_per_min = 0 は弾かれること"
    );
    assert!(
        Catalog::from_ron(&elastic("min_units: 5, max_units: 2, target_util: 0.7")).is_err(),
        "min_units > max_units は弾かれること"
    );
    assert!(
        Catalog::from_ron(&elastic("min_units: 1, max_units: 4, target_util: 1.0")).is_ok(),
        "target_util = 1.0 は許容（上限ちょうど）"
    );
}

// ---- docs/19: Serverless の実行時間は並行実行の枠の入力 ----

/// Serverless の `base_latency_ms` は 0 を許さない（docs/19 §3）。
///
/// 並行実行の件数は `到着rps × 実行時間` なので、実行時間0の関数はいくら流しても枠を食わない。
/// シム側で素通りさせず（契約違反を握り潰さず）、カタログを読む水際で弾く。
#[test]
fn a_serverless_variant_must_declare_a_positive_duration() {
    let ron = |role: &str, latency: &str| {
        format!(
            r#"(services: [(
                id: "x", name: "X", role: {role},
                default_variant: "v",
                variants: [(id: "v", capacity_rps: 10.0, base_latency_ms: {latency},
                    pricing: [(component_id: "uptime", meter: UptimeHours, rate_usd: 0.01, usage_basis: UnitUptime)],
                )],
            )])"#
        )
    };
    let err = Catalog::from_ron(&ron("Serverless", "0.0"))
        .expect_err("Serverless の base_latency_ms = 0 は弾かれるべき");
    let msg = format!("{err}");
    assert!(msg.contains("base_latency_ms"), "理由が読めること: {msg}");
    assert!(
        Catalog::from_ron(&ron("Serverless", "45.0")).is_ok(),
        "正の実行時間は通ること"
    );

    // 他のRoleの規則は変えない——遅延を持たないノードに 0 は意味がある
    assert!(
        Catalog::from_ron(&ron("Compute", "0.0")).is_ok(),
        "Serverless 以外まで巻き添えで弾いている"
    );
}

// =============================================================================
// 消したフィールドの綴りが出荷 RON に残っていないこと（docs/49 §4）
// =============================================================================

/// 出荷している `Mission` の RON（ミッション全部＋サンドボックス）。
///
/// ディレクトリを走査する——名前を直書きすると、次に足したミッションが番人の外に落ちる（docs/47 §5.1）。
fn shipped_mission_ron() -> Vec<(String, String)> {
    let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(assets.join("missions"))
        .expect("assets/missions が読める")
        .flatten()
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ron") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        out.push((name, std::fs::read_to_string(&path).expect("読める")));
    }
    out.sort();
    let sandbox = assets.join("sandbox.ron");
    out.push((
        "sandbox.ron".into(),
        std::fs::read_to_string(&sandbox).expect("assets/sandbox.ron が読める"),
    ));
    // 土台が痩せたら鳴らない番人になるので、前提のほうを先に言う
    assert!(
        out.len() >= 6,
        "土台: 出荷 RON が少なすぎる（{}件）",
        out.len()
    );
    out
}

/// `Mission` から消したフィールドの綴りが1つも残っていないこと（docs/49 §4）。
///
/// serde は既定で未知フィールドを黙って捨てる（`deny_unknown_fields` を付けていない）。
/// 消した綴りが RON に残ると「読めるが何も要求しない」状態になり、コンパイルもパースも通ったまま
/// 難度だけが下がる（`requires_db` → `clear.require_db_path` で DB 要求が静かに消える）。
///
/// わざと壊して落ちることを見る: どれか1つの RON に消した綴りの行を戻す。
#[test]
fn no_shipped_mission_keeps_a_field_the_type_no_longer_has() {
    // 消した綴りの一覧。今後フィールドを消したらここへ足す——
    // RON は型のリネームに追従しないので、消した綴りは必ずここを通す
    const REMOVED: [&str; 1] = ["requires_db"];
    let mut problems = Vec::new();
    for (name, src) in shipped_mission_ron() {
        for field in REMOVED {
            // コメントの中の言及は許す（移行の経緯を書いてある）——
            // 見るのはフィールドとして書かれている形だけ
            for (i, line) in src.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                if code.contains(&format!("{field}:")) {
                    problems.push(format!("{name}:{}: {}", i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "⚠️ **型に無いフィールドが出荷 RON に残っている**:\n  {}\n\
         ⚠️ **serde は未知フィールドを黙って捨てる**ので、\
         **パースは通るのに宣言が効かない**——`clear.require_db_path` へ移し忘れていないか",
        problems.join("\n  ")
    );
}

/// DB を経由する処理を求めるミッションが、実際にそう宣言していること（docs/49 §4）。
///
/// 上の番人は「消した綴りが無い」しか言わない——移し先へ書いたかは別の事実なので、
/// 「DB へ繋ぐ初期構成を持つミッションは要求している」を別に固定する。
///
/// わざと壊して落ちることを見る: mission01 の `require_db_path: true` を消す。
#[test]
fn a_mission_whose_initial_board_wires_a_database_asks_for_that_path() {
    let catalog = Catalog::from_ron(CATALOG_RON).unwrap();
    let mut checked = 0;
    for (name, src) in shipped_mission_ron() {
        let m = Mission::from_ron(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
        // 初期構成で LB 配下のワーカーが DB へ届いているか——
        // 判定はシムと同じ1本（`workers_without_db_path`）で、ここでは写さない
        let graph = m.initial.to_graph();
        let has_worker = graph.nodes().iter().any(|n| {
            matches!(
                catalog.role_of(&n.service),
                Some(Role::Compute) | Some(Role::Serverless)
            )
        });
        let wired = has_worker
            && sim_core::workers_without_db_path(&graph, &catalog).is_empty()
            && graph
                .nodes()
                .iter()
                .any(|n| catalog.role_of(&n.service) == Some(Role::LoadBalancer));
        if !wired {
            continue;
        }
        checked += 1;
        assert!(
            m.clear.require_db_path,
            "⚠️ **{name} は初期構成で DB へ繋いでいるのに `clear.require_db_path` が無い**——\
             ⚠️ **RDS を切り離しても達成できてしまう**（旧 `requires_db: true` の移行漏れ）"
        );
    }
    assert!(
        checked >= 3,
        "土台: DB へ繋ぐ初期構成のミッションが {checked} 本しか無い（M1/M2/M5 で3本のはず）"
    );
}
