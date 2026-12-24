//! Provisioned Concurrency（docs/21 §3 の受入条件）。
//!
//! Reserved と混ぜないのが要点——あちらは「枠の取り置き（上限であり下限）」、
//! こちらは「常時ウォームな環境の下限」。
//! 受付の判定そのものは Provisioned では変わらない（§2.1）。

use sim_core::NodeId;
use sim_core::concurrency::{
    Allocation, Arrival, ConcurrencyError, ConcurrencyLimit, PROVISIONED_HEADROOM, admit,
    allocated_total, unreserved_pool, validate_provisioned,
};

fn arrival(
    id: u32,
    rps: f64,
    duration: f64,
    limit: ConcurrencyLimit,
    provisioned: Option<u32>,
) -> Arrival {
    Arrival {
        id: NodeId(id),
        arrivals_rps: rps,
        duration_sec: duration,
        limit,
        provisioned,
    }
}

fn unreserved(id: u32, rps: f64, duration: f64, provisioned: Option<u32>) -> Arrival {
    arrival(id, rps, duration, ConcurrencyLimit::Unreserved, provisioned)
}

fn of(a: &[sim_core::Admission], id: u32) -> sim_core::Admission {
    *a.iter().find(|x| x.id == NodeId(id)).expect("居ない")
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// =============================================================================
// 受入1・2: 溢れたぶんだけがオンデマンドへ回る／`duration` は太らない
// =============================================================================

/// provisioned に収まるぶんはウォーム、溢れたぶんだけオンデマンド（§2.1）。
#[test]
fn only_the_spillover_goes_to_on_demand() {
    // 到着100rps × 0.1秒 = 10スロット。provisioned 6 なので 4 が溢れる
    let out = admit(&[unreserved(0, 100.0, 0.1, Some(6))], 1000).unwrap();
    let a = of(&out, 0);
    assert!(close(a.in_flight, 10.0), "同時実行数が違う: {a:?}");
    assert!(
        close(a.warm, 6.0),
        "ウォームが provisioned と合わない: {a:?}"
    );
    // 溢れた4スロットを rps へ戻すと 40rps
    assert!(
        close(a.on_demand_spillover_rps, 40.0),
        "溢れが「(スロット − ウォーム) ÷ 実行時間」になっていない: {a:?}"
    );
}

/// provisioned に収まっていれば溢れない（追加レイテンシ0）。
#[test]
fn nothing_spills_over_when_provisioned_covers_the_demand() {
    let out = admit(&[unreserved(0, 100.0, 0.1, Some(20))], 1000).unwrap();
    let a = of(&out, 0);
    assert_eq!(
        a.on_demand_spillover_rps, 0.0,
        "収まっているのに溢れた: {a:?}"
    );
    assert!(
        close(a.warm, 10.0),
        "ウォームがスロット需要を超えている: {a:?}"
    );
}

/// Provisioned を設定しなければ全部オンデマンド（旧挙動）。
#[test]
fn without_provisioned_everything_is_on_demand() {
    let out = admit(&[unreserved(0, 100.0, 0.1, None)], 1000).unwrap();
    let a = of(&out, 0);
    assert_eq!(a.warm, 0.0);
    assert!(close(a.on_demand_spillover_rps, 100.0), "{a:?}");
}

/// スロット需要が太らない（受入2）。
///
/// コールドスタートを `duration` に足すと `rps × duration` が太り、上限の意味が変わる。
/// Provisioned の有無で `in_flight` は動かない。
#[test]
fn the_slot_demand_does_not_change_with_provisioned() {
    let plain = of(&admit(&[unreserved(0, 100.0, 0.1, None)], 1000).unwrap(), 0);
    for provisioned in [1, 6, 10, 50] {
        let warmed = of(
            &admit(&[unreserved(0, 100.0, 0.1, Some(provisioned))], 1000).unwrap(),
            0,
        );
        assert_eq!(
            warmed.in_flight, plain.in_flight,
            "provisioned={provisioned} でスロット需要が変わった（duration に足している）"
        );
        assert_eq!(
            warmed.admitted_rps, plain.admitted_rps,
            "provisioned={provisioned} で受付が変わった（§2.1: 受付判定は変えない）"
        );
    }
}

// =============================================================================
// 受入4・5: 枠への算入（二重に引かない）
// =============================================================================

/// 使っていなくてもアカウント枠を食う（受入4）。
#[test]
fn provisioned_claims_the_account_pool_even_when_idle() {
    let idle = Allocation {
        limit: ConcurrencyLimit::Unreserved,
        provisioned: Some(100),
    };
    let plain = Allocation::reserved_only(ConcurrencyLimit::Unreserved);
    assert_eq!(unreserved_pool([plain], 1000), 1000.0);
    assert_eq!(
        unreserved_pool([idle, plain], 1000),
        900.0,
        "Provisioned が枠を取り置いていない"
    );
}

/// 算入は二重にしない（受入5・§2.4）。
///
/// 予約を持つ関数の Provisioned は `reserved` に含まれているので、足すと二重に引く。
#[test]
fn a_function_with_both_claims_only_its_reservation() {
    let both = Allocation {
        limit: ConcurrencyLimit::Reserved(100),
        provisioned: Some(80),
    };
    assert_eq!(
        allocated_total([both]),
        100,
        "reserved と provisioned を足している（二重算入）"
    );
    assert_eq!(
        unreserved_pool([both], 1000),
        900.0,
        "二重に引いている（820になっていないか）"
    );
    // 予約を持たない関数は provisioned のぶんだけ取り置く
    let only_pc = Allocation {
        limit: ConcurrencyLimit::Unreserved,
        provisioned: Some(80),
    };
    assert_eq!(allocated_total([only_pc]), 80);
}

/// 枠が減ると、他の関数の取り分も減る（受入4の帰結）。
#[test]
fn provisioned_by_one_function_shrinks_what_another_can_admit() {
    // 枠1000・実行時間1秒。予約なしの2関数、片方に provisioned 900
    let without = admit(
        &[
            unreserved(0, 5000.0, 1.0, None),
            unreserved(1, 0.0, 1.0, None),
        ],
        1000,
    )
    .unwrap();
    let with = admit(
        &[
            unreserved(0, 5000.0, 1.0, None),
            unreserved(1, 0.0, 1.0, Some(900)),
        ],
        1000,
    )
    .unwrap();
    assert!(close(of(&without, 0).admitted_rps, 1000.0));
    assert!(
        close(of(&with, 0).admitted_rps, 100.0),
        "他の関数の Provisioned が枠を食っていない: {:?}",
        of(&with, 0)
    );
}

// =============================================================================
// 受入8・9: 止める構成（実物が設定を拒む）
// =============================================================================

/// `provisioned > reserved` は構成エラー（受入8）。
#[test]
fn provisioned_above_the_reservation_is_refused() {
    let bad = [(
        NodeId(0),
        Allocation {
            limit: ConcurrencyLimit::Reserved(10),
            provisioned: Some(11),
        },
    )];
    assert_eq!(
        validate_provisioned(bad, 1000),
        Err(ConcurrencyError::ProvisionedExceedsReserved {
            id: NodeId(0),
            provisioned: 11,
            reserved: 10,
        })
    );
    // ちょうどは通る
    let ok = [(
        NodeId(0),
        Allocation {
            limit: ConcurrencyLimit::Reserved(10),
            provisioned: Some(10),
        },
    )];
    assert!(
        validate_provisioned(ok, 1000).is_ok(),
        "ちょうどを拒んでいる"
    );
}

/// 枠の検査は「リージョン全体の合計」で（受入9）。
///
/// 1件ずつ比べない——未予約枠900で予約なしの2関数に600ずつだと、合計1200で不正。
#[test]
fn the_headroom_is_checked_against_the_regional_total_not_each_function() {
    let two = |each: Option<u32>| {
        [
            (
                NodeId(0),
                Allocation {
                    limit: ConcurrencyLimit::Unreserved,
                    provisioned: each,
                },
            ),
            (
                NodeId(1),
                Allocation {
                    limit: ConcurrencyLimit::Unreserved,
                    provisioned: each,
                },
            ),
        ]
    };
    // 枠1000・予約0 → 使える上限は 1000 - 0 - 100 = 900
    assert!(
        validate_provisioned(two(Some(450)), 1000).is_ok(),
        "合計900ちょうどを拒んでいる"
    );
    let err = validate_provisioned(two(Some(600)), 1000).unwrap_err();
    assert_eq!(
        err,
        ConcurrencyError::ProvisionedExceedsUnreserved {
            provisioned: 1200,
            allowed: 900,
            account: 1000,
        },
        "各600が900以下だからと通している（合計で見ていない）"
    );
    assert_eq!(
        err.to_string(),
        "プロビジョニング済み同時実行数の合計（1200）が上限（900）を超えています\
         （この地域の上限 1000 のうち、予約の無い関数のために 100 を残します）"
    );
}

/// 未予約の関数のために 100 は残す（§2.4 の契約3）。
#[test]
fn a_hundred_units_are_kept_for_unreserved_functions() {
    assert_eq!(PROVISIONED_HEADROOM, 100);
    let one = |n: u32| {
        [(
            NodeId(0),
            Allocation {
                limit: ConcurrencyLimit::Unreserved,
                provisioned: Some(n),
            },
        )]
    };
    assert!(validate_provisioned(one(900), 1000).is_ok());
    assert!(
        validate_provisioned(one(901), 1000).is_err(),
        "残しておくはずの100を食わせている"
    );
}

/// 予約を持つ関数の Provisioned は合計に加えない（§2.4 の二重算入）。
#[test]
fn the_provisioned_of_a_reserved_function_is_not_counted_twice_in_the_headroom() {
    let mixed = [
        (
            NodeId(0),
            Allocation {
                limit: ConcurrencyLimit::Reserved(500),
                provisioned: Some(500),
            },
        ),
        (
            NodeId(1),
            Allocation {
                limit: ConcurrencyLimit::Unreserved,
                provisioned: Some(400),
            },
        ),
    ];
    // 予約500 → 使える上限は 1000 - 500 - 100 = 400。未予約側の400はちょうど収まる
    assert!(
        validate_provisioned(mixed, 1000).is_ok(),
        "予約済みの Provisioned まで合計に入れている（二重算入）"
    );
}

// =============================================================================
// 受入7: 決定的
// =============================================================================

/// 列挙順に依らない（受入7）。
#[test]
fn the_result_does_not_depend_on_the_order() {
    let a = unreserved(0, 30.0, 0.5, Some(5));
    let b = arrival(1, 40.0, 0.2, ConcurrencyLimit::Reserved(20), Some(10));
    let c = unreserved(2, 10.0, 1.0, None);
    let expected = admit(&[a, b, c], 200).unwrap();
    for order in [vec![c, b, a], vec![b, a, c], vec![a, c, b]] {
        assert_eq!(
            admit(&order, 200).unwrap(),
            expected,
            "並びを変えたら結果が変わった: {order:?}"
        );
    }
}

// =============================================================================
// 盤面ごしの受入（3・8・9・13）
// =============================================================================

use sim_core::catalog::{Catalog, ServiceRef};
use sim_core::{Graph, Mission, Simulation};

fn mission(rps: f64, region: &str, quota: u32) -> Mission {
    Mission::from_ron(&format!(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           regions: ["{region}"],
           account_concurrency: {{"{region}": {quota}}},
           demand: [(t_min: 0, rps: {rps})],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#
    ))
    .expect("ミッションが読める")
}

/// 確保しているだけで課金される（受入3）——到着0でも料金が出る。
///
/// 出荷カタログには単価を載せていない（SKU / rate code / effective date が取れず、数を作らない）。
/// 計上の経路を確かめる試験なので、`ProvisionedUptime` の明細を持つカタログをこの場で組む。
#[test]
fn provisioned_is_billed_even_when_nothing_arrives() {
    let catalog = Catalog::from_ron(
        r#"(services: [(
            id: "lambda", name: "L", role: Serverless,
            default_variant: "mem-128",
            variants: [(id: "mem-128", capacity_rps: 400.0, base_latency_ms: 45.0,
                cold_start_ms: 250.0,
                pricing: [
                    (component_id: "provisioned", meter: UptimeHours,
                     usage_basis: ProvisionedUptime, rate_usd: 0.015,
                     quantity_per_rate: 1.0, unit_label: "環境×時間"),
                ])],
        )])"#,
    )
    .expect("試験用カタログが読める");
    let build = |provisioned: Option<u32>| {
        let mut g = Graph::new();
        // 線を引かない＝到着0。それでも確保ぶんは掛かる
        let l = g.add_node_in(
            ServiceRef::new("lambda", "mem-128"),
            Some("ap-northeast-1".into()),
        );
        g.set_provisioned_concurrency(l, provisioned);
        let mut sim = Simulation::new(mission(0.0, "ap-northeast-1", 1000), catalog.clone(), g);
        let r = sim.tick();
        (
            r.cost_usd_total,
            r.node_costs.iter().map(|(_, c)| *c).sum::<f64>(),
            r.cost_breakdown,
        )
    };
    let (without_total, _, _) = build(None);
    let (with_total, with_node, lines) = build(Some(50));
    assert!(
        with_total > without_total,
        "確保しているのに課金されていない: {with_total} vs {without_total}"
    );
    assert!(with_node > 0.0, "ノード別の内訳にも出ていない");
    // `UnitUptime` と別建て（docs/21 §2.3）——混ぜると内訳が読めなくなる
    assert!(
        lines.iter().any(|l| l.component_id == "provisioned"),
        "確保ぶんが明細に出ていない: {lines:?}"
    );
}

/// 溢れたぶんにだけコールドスタートが乗る（受入1・13）。
#[test]
fn the_cold_start_penalty_only_rides_on_the_spillover() {
    let build = |provisioned: Option<u32>| {
        let mut g = Graph::new();
        let a = g.add_node_in(
            ServiceRef::new("alb", "default"),
            Some("ap-northeast-1".into()),
        );
        let l = g.add_node_in(
            ServiceRef::new("lambda", "mem-128"),
            Some("ap-northeast-1".into()),
        );
        g.connect(a, l);
        g.set_provisioned_concurrency(l, provisioned);
        let mut sim = Simulation::new(
            mission(200.0, "ap-northeast-1", 1000),
            Catalog::slice_default(),
            g,
        );
        sim.tick()
    };
    // 200rps × 45ms = 9スロット。provisioned 20 なら全部ウォーム
    let warm = build(Some(20));
    assert_eq!(
        warm.on_demand_spillover_rps, 0.0,
        "収まっているのに溢れている"
    );
    let cold = build(None);
    assert!(
        cold.on_demand_spillover_rps > 0.0,
        "Provisioned 無しなのに溢れが0"
    );
    assert!(
        cold.latency_ms > warm.latency_ms,
        "溢れているのに追加レイテンシが乗っていない: {} vs {}",
        cold.latency_ms,
        warm.latency_ms
    );
}

/// `provisioned > reserved` は tick を回す前に止める（受入8）。
#[test]
fn an_over_provisioned_function_is_a_configuration_problem() {
    let mut g = Graph::new();
    let l = g.add_node_in(
        ServiceRef::new("lambda", "mem-128"),
        Some("ap-northeast-1".into()),
    );
    g.set_reserved_concurrency(l, Some(10));
    g.set_provisioned_concurrency(l, Some(11));
    let sim = Simulation::new(
        mission(10.0, "ap-northeast-1", 1000),
        Catalog::slice_default(),
        g,
    );
    let problems = sim.reservation_problems();
    assert_eq!(problems.len(), 1, "構成エラーになっていない: {problems:?}");
    assert!(
        matches!(
            problems[0].error,
            ConcurrencyError::ProvisionedExceedsReserved { .. }
        ),
        "理由が違う: {:?}",
        problems[0].error
    );
}

/// 合計超過も止める（受入9）。1件ずつでは通る構成で見る。
#[test]
fn the_regional_total_of_provisioned_stops_the_run() {
    let mut g = Graph::new();
    for _ in 0..2 {
        let l = g.add_node_in(
            ServiceRef::new("lambda", "mem-128"),
            Some("ap-northeast-1".into()),
        );
        // 各600は「枠1000 − 予約0 − 100 = 900」以下だが、合計1200で不正
        g.set_provisioned_concurrency(l, Some(600));
    }
    let sim = Simulation::new(
        mission(10.0, "ap-northeast-1", 1000),
        Catalog::slice_default(),
        g,
    );
    let problems = sim.reservation_problems();
    assert_eq!(problems.len(), 1, "合計で見ていない: {problems:?}");
    assert!(matches!(
        problems[0].error,
        ConcurrencyError::ProvisionedExceedsUnreserved { .. }
    ));
}

/// 構成エラーのまま tick を回したら止まる（丸めない）。
#[test]
#[should_panic(expected = "構成エラー")]
fn ticking_an_over_provisioned_board_stops_instead_of_clamping() {
    let mut g = Graph::new();
    let l = g.add_node_in(
        ServiceRef::new("lambda", "mem-128"),
        Some("ap-northeast-1".into()),
    );
    g.set_reserved_concurrency(l, Some(10));
    g.set_provisioned_concurrency(l, Some(11));
    let mut sim = Simulation::new(
        mission(10.0, "ap-northeast-1", 1000),
        Catalog::slice_default(),
        g,
    );
    sim.tick();
}

/// リージョンの観測に Provisioned が出る（表示12の材料）。
#[test]
fn the_region_report_separates_provisioned_from_the_claimed_total() {
    let mut g = Graph::new();
    let reserved = g.add_node_in(
        ServiceRef::new("lambda", "mem-128"),
        Some("ap-northeast-1".into()),
    );
    g.set_reserved_concurrency(reserved, Some(100));
    g.set_provisioned_concurrency(reserved, Some(80));
    let shared = g.add_node_in(
        ServiceRef::new("lambda", "mem-128"),
        Some("ap-northeast-1".into()),
    );
    g.set_provisioned_concurrency(shared, Some(50));
    let mut sim = Simulation::new(
        mission(10.0, "ap-northeast-1", 1000),
        Catalog::slice_default(),
        g,
    );
    let r = sim.tick();
    let obs = &r.regions[0];
    assert_eq!(obs.reserved_total, 100);
    assert_eq!(obs.provisioned_total, 130, "設定されている合計が出ていない");
    // 算入は 100（予約）+ 50（予約なしのPC）= 150——80を足さない
    assert_eq!(
        obs.allocated_total, 150,
        "予約済みの Provisioned まで算入している（二重算入）"
    );
    assert_eq!(obs.unreserved_pool, 850.0);
}

/// `Provisioned: 0` は設定として不正。
///
/// 実物の最小は 1（`put-provisioned-concurrency-config` の
/// `--provisioned-concurrent-executions` は 1 以上）。0 を通すと
/// 「設定済みだが効果も課金も0」が黙って成立する。
/// `Reserved(0)` は別物で、「一切実行させない」という有効な設定（docs/20 §1.6）。
#[test]
fn a_provisioned_value_of_zero_is_a_configuration_error() {
    let zero = [(
        NodeId(0),
        Allocation {
            limit: ConcurrencyLimit::Unreserved,
            provisioned: Some(0),
        },
    )];
    assert_eq!(
        validate_provisioned(zero, 1000),
        Err(ConcurrencyError::ProvisionedMustBePositive { id: NodeId(0) }),
        "0 が通っている（設定済みなのに効果も課金も0になる）"
    );

    // 設定が無いのは正常——`None` と `Some(0)` を混ぜない
    let none = [(
        NodeId(0),
        Allocation {
            limit: ConcurrencyLimit::Unreserved,
            provisioned: None,
        },
    )];
    assert_eq!(validate_provisioned(none, 1000), Ok(()));

    // `Reserved(0)` は有効——一切実行させない、という設定
    let reserved_zero = [(
        NodeId(0),
        Allocation {
            limit: ConcurrencyLimit::Reserved(0),
            provisioned: None,
        },
    )];
    assert_eq!(
        validate_provisioned(reserved_zero, 1000),
        Ok(()),
        "Reserved(0) まで止めている（一切実行させないのは有効な設定）"
    );
}
