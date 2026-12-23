//! リソースモデル（docs/16）の契約。S1= 器と検証だけの段。
//!
//! 固定していること:
//! 1. 出荷カタログの全variantが `LegacyRps`——S3の移行完了判定（全件ゼロ）はここを裏返す
//! 2. メモリが導出に混ざらない——記述ではなく型で守れているか
//! 3. 消費に出典を書けない——`WorkloadProfile` に `source_ref` が無いこと
//! 4. 新モデルの妥当性検証——Roleとの対応・単位・出典・理由の必須性
//!
//! シムの数値が動いていないことは `golden.rs`（全tick）が見ている。

use sim_core::{
    AxisCapacityModel, CacheHitSource, CacheModel, CapacityAxis, CapacityFact, CapacityUnit,
    Catalog, DerivedThroughput, Fidelity, LegacyCacheHitRatio, LegacyRps, MemoryCapacity,
    PerfModel, QueueQuota, Role, ServiceManagedScale, StorageRequestModel, ThroughputAxis,
    TtlPolicy, WorkloadProfile,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn fact_of(value: f64, unit: CapacityUnit) -> CapacityFact {
    CapacityFact {
        value,
        unit,
        source_ref: "catalog-provenance.md#aws-x-y-capacity".into(),
        fidelity: Fidelity::Exact,
        note: String::new(),
    }
}

fn fact(value: f64, unit: CapacityUnit) -> CapacityAxis {
    CapacityAxis::Present(fact_of(value, unit))
}

/// 妥当な Axis モデル（各テストで1箇所だけ壊して落ちることを見る土台）。
fn valid_axis_model() -> AxisCapacityModel {
    AxisCapacityModel {
        cpu: fact(2000.0, CapacityUnit::VCpuMillisPerSec),
        disk_io: fact(3000.0, CapacityUnit::Iops),
        net: fact(625_000_000.0, CapacityUnit::BytesPerSec),
        memory: MemoryCapacity {
            capacity: fact(1024.0, CapacityUnit::Mebibytes),
        },
    }
}

fn problems_of(model: &PerfModel, role: Role) -> Vec<String> {
    let mut p = Vec::new();
    model.validate(role, "svc/var", &mut p);
    p
}

// ---- 1. 出荷カタログは全部 LegacyRps（S1/S2の不変条件・S3の移行完了判定の裏返し）----

#[test]
fn every_shipped_variant_is_still_on_the_legacy_model() {
    let cat = catalog();
    // サービスを足したらここも上げる（最後は CloudWatch・docs/68 段3）
    assert_eq!(cat.services.len(), 16, "出荷カタログは16サービス");
    let mut seen = 0;
    for def in &cat.services {
        for v in &def.variants {
            assert!(
                v.perf.is_none(),
                "{}/{}: S1では perf を書かない（実単位はS3）",
                def.id,
                v.id
            );
            match v.perf_model() {
                // capacity_rps がそのまま入るだけ＝機械的な移送。値を作っていない
                PerfModel::Legacy(LegacyRps { capacity_rps }) => {
                    assert_eq!(
                        capacity_rps, v.capacity_rps,
                        "{}/{}: LegacyRps は capacity_rps をそのまま持つ",
                        def.id, v.id
                    );
                }
                other => panic!("{}/{}: {} は S1では出ない", def.id, v.id, other.kind()),
            }
            assert!(v.perf_model().is_legacy());
            seen += 1;
        }
    }
    assert!(seen >= 9, "variantを1つも見ていない（テストが空回り）");
}

/// S3の完了条件を、いま失敗する形で書いておく——移行が済むと落ちるので、
/// `LegacyRps` の削除と一緒に反転させる（docs/16 §3.5）。
#[test]
fn the_migration_is_not_done_yet_and_the_legacy_type_must_still_exist() {
    let cat = catalog();
    let migrated = cat
        .services
        .iter()
        .flat_map(|d| &d.variants)
        .filter(|v| !v.perf_model().is_legacy())
        .count();
    assert_eq!(
        migrated, 0,
        "実モデルへ移ったvariantがある。S3ならここを「全件ゼロ→LegacyRpsを型ごと削除」へ反転させる"
    );
}

// ---- 2. メモリは導出に混ざらない（型で守れているか）----

#[test]
fn the_throughput_axes_are_exactly_three_and_none_of_them_is_memory() {
    assert_eq!(ThroughputAxis::ALL.len(), 3);
    // 網羅マッチ——メモリのvariantを足したらここがコンパイルエラーになる
    for axis in ThroughputAxis::ALL {
        match axis {
            ThroughputAxis::Cpu | ThroughputAxis::DiskIo | ThroughputAxis::Net => {}
        }
    }
}

#[test]
fn iterating_the_capacity_axes_can_never_reach_the_memory_field() {
    // メモリだけ他とかけ離れた値にしておき、軸の反復で出てこないことを見る
    const SENTINEL: f64 = 987_654.0;
    let mut m = valid_axis_model();
    m.memory = MemoryCapacity {
        capacity: fact(SENTINEL, CapacityUnit::Mebibytes),
    };
    for axis in ThroughputAxis::ALL {
        let got = m.axis(axis).fact().expect("Present").value;
        assert_ne!(got, SENTINEL, "{axis:?} からメモリ容量が引けている");
    }
    // 別枠からは引ける（保持も表示もするという決定。§3.2）
    assert_eq!(m.memory.capacity.fact().expect("Present").value, SENTINEL);
}

#[test]
fn iterating_the_workload_axes_can_never_reach_the_per_request_memory() {
    const SENTINEL: f64 = 123_456.0;
    let w = WorkloadProfile {
        cpu: 1.0,
        disk_io: 2.0,
        net: 3.0,
        memory_per_request: SENTINEL,
    };
    for axis in ThroughputAxis::ALL {
        assert_ne!(
            w.axis(axis),
            SENTINEL,
            "{axis:?} からメモリ消費が引けている"
        );
    }
    assert_eq!(w.memory_per_request, SENTINEL);
}

#[test]
fn a_derived_throughput_can_only_ever_point_at_a_throughput_axis() {
    // 構築経路が new(rps, ThroughputAxis) しか無い＝「メモリが律速」は型として作れない。
    // ここで見るのは、取り出した軸が必ず3軸のどれかであること
    for axis in ThroughputAxis::ALL {
        let d = DerivedThroughput::new(42.0, axis);
        assert_eq!(d.rps(), 42.0);
        assert!(ThroughputAxis::ALL.contains(&d.binding_axis()));
    }
}

// ---- 3. 消費に出典を書けない（型の分離が効いているか）----

#[test]
fn a_workload_has_no_place_to_put_a_source_ref_but_a_capacity_fact_does() {
    let w = ron::to_string(&WorkloadProfile {
        cpu: 1.0,
        disk_io: 1.0,
        net: 1.0,
        memory_per_request: 1.0,
    })
    .expect("serialize");
    for forbidden in ["source_ref", "fidelity"] {
        assert!(
            !w.contains(forbidden),
            "消費に {forbidden} が現れている（容量と混ざっている）: {w}"
        );
    }
    // 逆に容量側には必ずある——「出典を持つ側」と「持てない側」が入れ替わっていないこと
    let c = ron::to_string(&fact(1.0, CapacityUnit::VCpuMillisPerSec)).expect("serialize");
    assert!(c.contains("source_ref"), "容量に source_ref が無い: {c}");
    assert!(c.contains("fidelity"), "容量に fidelity が無い: {c}");
}

// ---- 4. 新モデルの妥当性検証 ----

#[test]
fn a_well_formed_model_passes_for_the_role_it_belongs_to() {
    // 陽性対照——これが通らないと以下の陰性テストは「何を書いても落ちる」だけになる
    for (model, role) in [
        (PerfModel::Axis(valid_axis_model()), Role::Compute),
        (PerfModel::Axis(valid_axis_model()), Role::Database),
        (PerfModel::Axis(valid_axis_model()), Role::Serverless),
        (
            PerfModel::ServiceManaged(ServiceManagedScale {
                reason: "AWSがスケールを管理する".into(),
            }),
            Role::LoadBalancer,
        ),
        (
            PerfModel::Cache(CacheModel {
                hit: CacheHitSource::Legacy(LegacyCacheHitRatio { hit_ratio: 0.6 }),
                edge_transfer: fact(1_000_000.0, CapacityUnit::BytesPerSec),
            }),
            Role::Cache,
        ),
        (
            PerfModel::Queue(QueueQuota {
                throughput: fact(3000.0, CapacityUnit::MessagesPerSec),
                retention: fact_of(4.0 * 24.0 * 60.0, CapacityUnit::Minutes),
            }),
            Role::Queue,
        ),
        (
            PerfModel::Storage(StorageRequestModel {
                get: fact(5500.0, CapacityUnit::RequestsPerSec),
                put: fact(3500.0, CapacityUnit::RequestsPerSec),
            }),
            Role::Storage,
        ),
    ] {
        assert_eq!(
            problems_of(&model, role),
            Vec::<String>::new(),
            "{} × {role:?} は通るべき",
            model.kind()
        );
    }
}

#[test]
fn a_model_that_does_not_belong_to_the_role_is_rejected() {
    // ALBにvCPUの軸を持たせる、のような取り違えを水際で止める（docs/16 §3.1）
    let wrong = [
        (PerfModel::Axis(valid_axis_model()), Role::LoadBalancer),
        (PerfModel::Axis(valid_axis_model()), Role::Queue),
        (
            PerfModel::ServiceManaged(ServiceManagedScale {
                reason: "AWSがスケールを管理する".into(),
            }),
            Role::Compute,
        ),
    ];
    for (model, role) in wrong {
        let p = problems_of(&model, role);
        assert!(
            p.iter().any(|m| m.contains("では使えない")),
            "{} × {role:?} は弾かれるべき（実際: {p:?}）",
            model.kind()
        );
    }
}

#[test]
fn the_migration_model_is_allowed_on_every_role() {
    // 移行中は全Roleが Legacy に載る（docs/16 §3.5）。ここを締めると S1 が成立しない
    for role in [
        Role::LoadBalancer,
        Role::Compute,
        Role::Database,
        Role::Cache,
        Role::Queue,
        Role::Storage,
        Role::Serverless,
    ] {
        let p = problems_of(
            &PerfModel::Legacy(LegacyRps {
                capacity_rps: 100.0,
            }),
            role,
        );
        assert_eq!(p, Vec::<String>::new(), "{role:?} で Legacy が弾かれた");
    }
}

#[test]
fn a_service_managed_model_must_say_why_it_has_no_fixed_limit() {
    // 「上限が無い」のか「調べていない」のかを区別できる状態を保つ。
    // 理由文はそのままUIに出るので、空を通すと画面でも判断が付かない
    let p = problems_of(
        &PerfModel::ServiceManaged(ServiceManagedScale {
            reason: "   ".into(),
        }),
        Role::LoadBalancer,
    );
    assert!(
        p.iter().any(|s| s.contains("reason")),
        "理由の無いサービス管理スケールが通ってしまう（実際: {p:?}）"
    );
}

#[test]
fn the_load_balancer_has_no_capacity_axes_to_fill_in() {
    // LCUを容量として持たないことの型レベルの記録。LCUは課金量の正規化単位なので、
    // 容量として持つと課金モデルと重複し、実物に無い「1 LCUで詰まる」上限を作る
    let m = PerfModel::ServiceManaged(ServiceManagedScale {
        reason: "AWSがスケールを管理する".into(),
    });
    let text = ron::to_string(&m).expect("serialize");
    assert!(
        !text.contains("source_ref"),
        "サービス管理スケールが容量値を持っている: {text}"
    );
    // 予約LCU（MinimumLoadBalancerCapacity）を入れるなら Present を持つ別モデルになり、このテストも変わる
}

#[test]
fn a_capacity_unit_that_does_not_belong_to_its_axis_is_rejected() {
    // 単位を型に持たせただけでは「cpuにMiB」を止められない。対応表まで検査していること
    let mut m = valid_axis_model();
    m.cpu = fact(2000.0, CapacityUnit::Mebibytes);
    let p = problems_of(&PerfModel::Axis(m), Role::Compute);
    assert!(
        p.iter().any(|s| s.contains("Cpu") && s.contains("単位")),
        "cpu に Mebibytes が通ってしまう（実際: {p:?}）"
    );

    // メモリ側も逆向きに締まっていること（在庫の単位に毎秒量を書けない）
    let mut m2 = valid_axis_model();
    m2.memory = MemoryCapacity {
        capacity: fact(1024.0, CapacityUnit::BytesPerSec),
    };
    let p2 = problems_of(&PerfModel::Axis(m2), Role::Compute);
    assert!(
        p2.iter()
            .any(|s| s.contains("memory") && s.contains("単位")),
        "memory に BytesPerSec が通ってしまう（実際: {p2:?}）"
    );
}

#[test]
fn a_duration_unit_can_never_be_used_on_a_throughput_axis() {
    // 期間は流量ではない。Minutes を追加したときに軸へ流れ込まないことを固定する
    for axis in ThroughputAxis::ALL {
        assert!(
            !axis.accepts(CapacityUnit::Minutes),
            "{axis:?} が Minutes を受け入れている"
        );
        let mut m = valid_axis_model();
        let broken = fact(60.0, CapacityUnit::Minutes);
        match axis {
            ThroughputAxis::Cpu => m.cpu = broken,
            ThroughputAxis::DiskIo => m.disk_io = broken,
            ThroughputAxis::Net => m.net = broken,
        }
        let p = problems_of(&PerfModel::Axis(m), Role::Compute);
        assert!(
            p.iter().any(|s| s.contains("単位")),
            "{axis:?} に Minutes が通ってしまう（実際: {p:?}）"
        );
    }
    // メモリ（在庫）にも書けないこと
    let mut m = valid_axis_model();
    m.memory = MemoryCapacity {
        capacity: fact(60.0, CapacityUnit::Minutes),
    };
    assert!(
        problems_of(&PerfModel::Axis(m), Role::Compute)
            .iter()
            .any(|s| s.contains("単位")),
        "memory に Minutes が通ってしまう"
    );
}

#[test]
fn a_capacity_without_a_source_is_rejected() {
    // 出典の無い容量は「AWSの事実」ではない。ここが緩むと
    // 実額と近似を見分ける仕組み（★優先-2）が容量側で崩れる
    let mut m = valid_axis_model();
    m.disk_io = CapacityAxis::Present(CapacityFact {
        value: 3000.0,
        unit: CapacityUnit::Iops,
        source_ref: "   ".into(),
        fidelity: Fidelity::Exact,
        note: String::new(),
    });
    let p = problems_of(&PerfModel::Axis(m), Role::Database);
    assert!(
        p.iter().any(|s| s.contains("source_ref")),
        "出典の無い容量が通ってしまう（実際: {p:?}）"
    );
}

#[test]
fn an_approximate_capacity_without_a_note_is_rejected() {
    // PricingComponent と同じ規則。近似だと分かっても理由が無ければ検算できない
    let mut m = valid_axis_model();
    m.net = CapacityAxis::Present(CapacityFact {
        value: 1.0,
        unit: CapacityUnit::BytesPerSec,
        source_ref: "catalog-provenance.md#aws-x-y-net".into(),
        fidelity: Fidelity::Approximate,
        note: "  ".into(),
    });
    let p = problems_of(&PerfModel::Axis(m), Role::Compute);
    assert!(
        p.iter().any(|s| s.contains("note")),
        "理由の無い近似が通ってしまう（実際: {p:?}）"
    );
}

#[test]
fn an_absent_axis_must_say_why_it_is_absent() {
    // 空の理由を許すと「概念が無い」のか「書き忘れ」なのかが画面からも分からない（§3.4）
    let mut m = valid_axis_model();
    m.cpu = CapacityAxis::Absent {
        reason: String::new(),
    };
    let p = problems_of(&PerfModel::Axis(m), Role::Compute);
    assert!(
        p.iter().any(|s| s.contains("reason")),
        "理由の無い Absent が通ってしまう（実際: {p:?}）"
    );

    // 理由さえ書いてあれば通る＝「軸が無い」こと自体は正当な状態
    let mut ok = valid_axis_model();
    ok.cpu = CapacityAxis::Absent {
        reason: "このサービスにCPUの概念はありません".into(),
    };
    assert_eq!(
        problems_of(&PerfModel::Axis(ok.clone()), Role::Compute),
        Vec::<String>::new()
    );
    assert_eq!(
        ok.cpu.absent_reason(),
        Some("このサービスにCPUの概念はありません")
    );
}

#[test]
fn non_finite_or_non_positive_capacities_are_rejected() {
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut m = valid_axis_model();
        m.cpu = fact(bad, CapacityUnit::VCpuMillisPerSec);
        let p = problems_of(&PerfModel::Axis(m), Role::Compute);
        assert!(
            p.iter().any(|s| s.contains("有限かつ正")),
            "容量 {bad} が通ってしまう"
        );
    }
    for bad in [0.0, -1.0, f64::NAN] {
        let p = problems_of(
            &PerfModel::Legacy(LegacyRps { capacity_rps: bad }),
            Role::Compute,
        );
        assert!(
            p.iter().any(|s| s.contains("capacity_rps")),
            "LegacyRps {bad} が通ってしまう"
        );
    }
}

#[test]
fn a_cache_hit_ratio_outside_zero_to_one_is_rejected() {
    for bad in [-0.1, 1.1, f64::NAN] {
        let p = problems_of(
            &PerfModel::Cache(CacheModel {
                hit: CacheHitSource::Legacy(LegacyCacheHitRatio { hit_ratio: bad }),
                edge_transfer: fact(1.0, CapacityUnit::BytesPerSec),
            }),
            Role::Cache,
        );
        assert!(
            p.iter().any(|s| s.contains("hit_ratio")),
            "hit_ratio {bad} が通ってしまう"
        );
    }
}

// ---- CloudFront: hit率は「結果」であって「容量」ではない（docs/15 cloudfront節）----

#[test]
fn a_cache_hit_ratio_is_never_a_capacity_fact() {
    // hit率はAWSが決める事実ではない（TTL・キャッシュキー・コンテンツ次第の結果）。
    // `CapacityFact` に入れると「出典付きの顔をした架空の数字」ができる（docs/16 §2）
    let m = PerfModel::Cache(CacheModel {
        hit: CacheHitSource::Legacy(LegacyCacheHitRatio { hit_ratio: 0.6 }),
        edge_transfer: fact(1.0, CapacityUnit::BytesPerSec),
    });
    let text = ron::to_string(&m).expect("serialize");
    // 出典を持つのは edge_transfer（容量）だけ。hit率には付かない
    assert_eq!(
        text.matches("source_ref").count(),
        1,
        "hit率にも出典が付いている（容量として扱っている）: {text}"
    );
    assert!(
        text.contains("hit_ratio"),
        "hit率が保持されていない: {text}"
    );
}

#[test]
fn the_ttl_model_and_a_directly_written_hit_ratio_cannot_coexist() {
    // 「TTLから導いた率」と「直接書いた率」が併存すると、どちらが正か分からなくなる。
    // 列挙にしてあるので型として同時に持てない。ここではその契約を記録する
    let legacy = CacheHitSource::Legacy(LegacyCacheHitRatio { hit_ratio: 0.6 });
    let derived = CacheHitSource::DerivedFromTtl(TtlPolicy {
        min_ttl_sec: 0.0,
        default_ttl_sec: 86_400.0,
        max_ttl_sec: 31_536_000.0,
    });
    assert_ne!(legacy, derived);
    // 網羅マッチ——第3の出どころを足したらここがコンパイルエラーになる
    for src in [legacy, derived] {
        match src {
            CacheHitSource::Legacy(_) | CacheHitSource::DerivedFromTtl(_) => {}
        }
    }
}

#[test]
fn the_ttl_order_must_be_min_then_default_then_max() {
    // 逆転を通すと「最大より長い既定TTL」という実物に無い設定が作れてしまう
    let with = |min: f64, def: f64, max: f64| {
        problems_of(
            &PerfModel::Cache(CacheModel {
                hit: CacheHitSource::DerivedFromTtl(TtlPolicy {
                    min_ttl_sec: min,
                    default_ttl_sec: def,
                    max_ttl_sec: max,
                }),
                edge_transfer: fact(1.0, CapacityUnit::BytesPerSec),
            }),
            Role::Cache,
        )
    };
    // 陽性対照——正しい順序は通る
    assert_eq!(with(0.0, 86_400.0, 31_536_000.0), Vec::<String>::new());
    for (min, def, max) in [
        (100.0, 10.0, 1000.0), // min > default
        (0.0, 1000.0, 100.0),  // default > max
        (1000.0, 100.0, 10.0), // 両方
    ] {
        let p = with(min, def, max);
        assert!(
            p.iter().any(|s| s.contains("min <= default <= max")),
            "TTLの逆転 {min}/{def}/{max} が通ってしまう（実際: {p:?}）"
        );
    }
    assert!(
        with(-1.0, 0.0, 1.0)
            .iter()
            .any(|s| s.contains("有限かつ非負")),
        "負のTTLが通ってしまう"
    );
}

#[test]
fn a_queue_retention_is_checked_like_any_other_aws_fact() {
    // 裸の f64 のままだと、出典も近似の印も無い数値が画面へ出る。他の容量と同じ規則を通す
    let with = |f: CapacityFact| {
        problems_of(
            &PerfModel::Queue(QueueQuota {
                throughput: fact(1.0, CapacityUnit::MessagesPerSec),
                retention: f,
            }),
            Role::Queue,
        )
    };
    for bad in [0.0, -1.0, f64::INFINITY, f64::NAN] {
        let p = with(fact_of(bad, CapacityUnit::Minutes));
        assert!(
            p.iter()
                .any(|s| s.contains("retention") && s.contains("有限かつ正")),
            "retention {bad} が通ってしまう（実際: {p:?}）"
        );
    }
    // 単位も締まっていること（分以外を書けない）
    let p = with(fact_of(60.0, CapacityUnit::MessagesPerSec));
    assert!(
        p.iter()
            .any(|s| s.contains("retention") && s.contains("単位")),
        "retention に msg/s が通ってしまう（実際: {p:?}）"
    );
    // 出典が要ること
    let mut no_src = fact_of(60.0, CapacityUnit::Minutes);
    no_src.source_ref = "  ".into();
    let p = with(no_src);
    assert!(
        p.iter()
            .any(|s| s.contains("retention") && s.contains("source_ref")),
        "出典の無い retention が通ってしまう（実際: {p:?}）"
    );
    // 近似なら理由が要ること
    let mut approx = fact_of(60.0, CapacityUnit::Minutes);
    approx.fidelity = Fidelity::Approximate;
    let p = with(approx);
    assert!(
        p.iter()
            .any(|s| s.contains("retention") && s.contains("note")),
        "理由の無い近似 retention が通ってしまう（実際: {p:?}）"
    );
}

#[test]
fn every_displayed_number_in_a_model_carries_a_source() {
    // 「裸の f64 が容量として画面に出る」経路を作らないための走査。
    // 直列化して source_ref の個数を数え、値の個数と釣り合っていることを見る
    let q = PerfModel::Queue(QueueQuota {
        throughput: fact(3000.0, CapacityUnit::MessagesPerSec),
        retention: fact_of(5760.0, CapacityUnit::Minutes),
    });
    let text = ron::to_string(&q).expect("serialize");
    assert_eq!(
        text.matches("source_ref").count(),
        2,
        "QueueQuota の数値2つが両方とも出典を持つこと: {text}"
    );
}

#[test]
fn a_workload_with_broken_numbers_is_rejected() {
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        for w in [
            WorkloadProfile {
                cpu: bad,
                disk_io: 1.0,
                net: 1.0,
                memory_per_request: 1.0,
            },
            WorkloadProfile {
                cpu: 1.0,
                disk_io: 1.0,
                net: 1.0,
                memory_per_request: bad,
            },
        ] {
            let mut p = Vec::new();
            w.validate("svc/var", &mut p);
            assert!(!p.is_empty(), "壊れた消費 {bad} が通ってしまう");
        }
    }
    // 0 は「その軸を消費しない」という正当な値なので通す
    let mut p = Vec::new();
    WorkloadProfile {
        cpu: 0.0,
        disk_io: 0.0,
        net: 0.0,
        memory_per_request: 0.0,
    }
    .validate("svc/var", &mut p);
    assert_eq!(p, Vec::<String>::new());
}

// ---- カタログのロード経路に繋がっていること ----

#[test]
fn the_catalog_rejects_a_model_that_does_not_fit_the_service_role() {
    // 検証を書いてもロード経路から呼ばれていなければ意味が無い
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "lb", name: "LB", role: LoadBalancer, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.03, base_latency_ms: 1.0,
            perf: Some(Cache((hit: Legacy((hit_ratio: 0.5)), edge_transfer: Present((
                value: 1.0, unit: BytesPerSec, source_ref: "catalog-provenance.md#x"))))),
        )])])"#;
    let err = Catalog::from_ron(ron).expect_err("Role不一致は弾かれる");
    assert!(
        format!("{err}").contains("では使えない"),
        "実際のエラー: {err}"
    );
}

#[test]
fn the_catalog_refuses_a_variant_that_has_both_the_old_hit_ratio_and_a_cache_model() {
    // `resources` と同じ罠（docs/15 cloudfront節）——シムが読むのは旧 `hit_ratio` なので、
    // 併存を許すと書いた `perf` が黙って無視される
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "ca", name: "CA", role: Cache, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.02, base_latency_ms: 1.0,
            hit_ratio: 0.6,
            perf: Some(Cache((hit: Legacy((hit_ratio: 0.85)), edge_transfer: Present((
                value: 1.0, unit: BytesPerSec, source_ref: "catalog-provenance.md#x"))))),
        )])])"#;
    let err = Catalog::from_ron(ron).expect_err("併存は弾かれる");
    assert!(
        format!("{err}").contains("旧 hit_ratio の併存"),
        "実際のエラー: {err}"
    );
}

#[test]
fn the_old_hit_ratio_still_loads_on_its_own() {
    // 併存を禁止しても旧RONは無修正で読めること（`perf` を書かなければ従来どおり）。
    // ここが崩れると出荷カタログのCloudFrontが読めなくなる
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "ca", name: "CA", role: Cache, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.02, base_latency_ms: 1.0,
            hit_ratio: 0.6,
        )])])"#;
    let cat = Catalog::from_ron(ron).expect("旧形式は読める");
    assert_eq!(cat.services[0].variants[0].hit_ratio, 0.6);
    // 出荷カタログのCloudFrontも同じ形（旧 hit_ratio のみ）
    let shipped = catalog();
    let cf = shipped
        .services
        .iter()
        .find(|d| d.id == "cloudfront")
        .expect("cloudfront");
    for v in &cf.variants {
        assert!(v.perf.is_none(), "{}: S1では perf を書かない", v.id);
        assert!(v.hit_ratio > 0.0, "{}: 旧 hit_ratio が生きている", v.id);
    }
}

#[test]
fn the_catalog_refuses_a_hand_written_legacy_model() {
    // 手書きできると capacity_rps と2つの正が並び、静かにずれる
    // （pricing と旧フィールドの併存を禁止したのと同じ理由）
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "cp", name: "CP", role: Compute, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0,
            perf: Some(Legacy((capacity_rps: 999.0))),
        )])])"#;
    let err = Catalog::from_ron(ron).expect_err("Legacy の手書きは弾かれる");
    assert!(
        format!("{err}").contains("Legacy は書けない"),
        "実際のエラー: {err}"
    );
}

#[test]
fn the_catalog_refuses_a_variant_that_has_both_the_old_resources_and_a_new_model() {
    // シムが読むのは旧 resources 側。併存を許すと書いた perf が黙って無視されるので、水際で落とす
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "cp", name: "CP", role: Compute, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0,
            resources: Some((cpu: 10.0, mem: 10.0, disk_io: 10.0, net: 10.0)),
            perf: Some(Axis((
                cpu: Present((value: 2000.0, unit: VCpuMillisPerSec, source_ref: "catalog-provenance.md#x")),
                disk_io: Present((value: 3000.0, unit: Iops, source_ref: "catalog-provenance.md#x")),
                net: Present((value: 1.0, unit: BytesPerSec, source_ref: "catalog-provenance.md#x")),
                memory: (capacity: Present((value: 1024.0, unit: Mebibytes, source_ref: "catalog-provenance.md#x"))),
            ))),
        )])])"#;
    let err = Catalog::from_ron(ron).expect_err("併存は弾かれる");
    assert!(
        format!("{err}").contains("旧 resources の併存"),
        "実際のエラー: {err}"
    );
}

#[test]
fn the_old_style_ron_still_loads_unchanged() {
    // 併存を禁止しても旧RONは無修正で読めること（perf を書かなければ従来どおり）。
    // ここが崩れると出荷カタログもミッションのカスタムvariantも読めなくなる
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "cp", name: "CP", role: Compute, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0,
            resources: Some((cpu: 40.0, mem: 10.0, disk_io: 20.0, net: 80.0)),
        )])])"#;
    let cat = Catalog::from_ron(ron).expect("旧形式は読める");
    let v = &cat.services[0].variants[0];
    // 旧経路（シムが読む側）が生きていること
    assert_eq!(v.effective_resources().cpu, 40.0);
    assert_eq!(v.effective_resources().mem, 10.0);
    // 旧形式のvariantは移行前＝Legacy のまま
    assert!(v.perf_model().is_legacy());

    // 出荷カタログ（resources 省略）も当然読める＝互換の既定が生きている
    let shipped = catalog();
    for def in &shipped.services {
        for sv in &def.variants {
            assert!(sv.resources.is_none() && sv.perf.is_none());
            assert_eq!(sv.effective_resources().cpu, sv.capacity_rps);
        }
    }
}

#[test]
fn the_catalog_accepts_a_well_formed_model_on_the_matching_role() {
    // 陰性テストが「何を書いても落ちる」だけでないことの対照
    let ron = r#"(
        provider: "aws", as_of: "", sources: [],
        services: [(id: "ca", name: "CA", role: Cache, default_variant: "v", variants: [(
            id: "v", capacity_rps: 10.0, cost_per_hour_usd: 0.02, base_latency_ms: 1.0,
            perf: Some(Cache((hit: Legacy((hit_ratio: 0.5)), edge_transfer: Present((
                value: 1.0, unit: BytesPerSec, source_ref: "catalog-provenance.md#x"))))),
        )])])"#;
    let cat = Catalog::from_ron(ron).expect("妥当なモデルは通る");
    let v = &cat.services[0].variants[0];
    assert!(!v.perf_model().is_legacy(), "書いたモデルが読めていない");
}
