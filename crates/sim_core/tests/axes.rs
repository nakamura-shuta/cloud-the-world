//! シムv3の多軸リソース（docs/07 §9）の契約。
//!
//! 検証の柱は2本:
//! 1. 互換規則（§9.2）——省略時は旧挙動と厳密一致。本体はゴールデンだが、規則そのものも
//!    ここで数式として固定する
//! 2. 軸が効くこと——軸を明示したときにボトルネック軸が正しく出て、容量がその軸で決まる

use sim_core::{
    Axis, AxisValues, Catalog, Mission, Role, ServiceRef, Simulation, Variant, Workload,
};

use crate::common;
use crate::common::{ALL_SCENARIOS, MISSIONS, graph_for};

const M1: &str = include_str!("../../../assets/missions/mission01.ron");

fn catalog() -> Catalog {
    Catalog::slice_default()
}

// ---- 互換規則（docs/07 §9.2）----

#[test]
fn omitting_resources_gives_every_axis_the_request_capacity() {
    // 「旧Variant（resources未定義）= 4軸すべて容量 capacity_rps」
    for def in &catalog().services {
        for v in &def.variants {
            assert!(
                v.resources.is_none(),
                "{}/{}: 出荷カタログはまだ軸を明示していない前提",
                def.id,
                v.id
            );
            let r = v.effective_resources();
            for axis in Axis::ALL {
                assert_eq!(
                    r.get(axis),
                    v.capacity_rps,
                    "{}/{}: {axis:?} の既定容量は capacity_rps",
                    def.id,
                    v.id
                );
            }
        }
    }
}

#[test]
fn omitting_the_workload_costs_one_on_every_axis() {
    // 「旧ワークロード（未定義）= 1リクエストあたり各軸の消費 = 1」
    let w = Workload::default().per_request();
    for axis in Axis::ALL {
        assert_eq!(w.get(axis), 1.0, "{axis:?} の既定消費は1");
    }
    // 1軸だけ書けば残りは1のまま（`workload: (cpu: 4.0)` と書けるための性質）
    let ron: Workload = ron::from_str("(cpu: 4.0)").expect("部分指定が読めること");
    assert_eq!(
        (ron.cpu, ron.mem, ron.disk_io, ron.net),
        (4.0, 1.0, 1.0, 1.0)
    );
}

#[test]
fn the_compatibility_defaults_reproduce_the_single_axis_utilisation() {
    // §9.2の数式: 容量4軸=capacity_rps・消費4軸=1 なら実効容量 = capacity_rps・
    // ボトルネック軸なし（Generic）。これで util = load/capacity_rps の旧式が生き続ける
    for cap in [1.0, 100.0, 0.3, 100000.0] {
        let (effective, axis) =
            AxisValues::uniform(cap).tightest(&Workload::default().per_request());
        assert_eq!(effective, cap, "実効容量が capacity_rps と厳密一致すること");
        assert_eq!(axis, None, "全軸同率なら Generic（軸アイコンを出さない）");
    }
}

// ---- 軸が効くこと ----

/// 軸を明示した variant を1つ差し込んだカタログ。
fn catalog_with_axes(service: &str, resources: AxisValues) -> Catalog {
    let mut c = catalog();
    for def in &mut c.services {
        if def.id != service {
            continue;
        }
        for v in &mut def.variants {
            v.resources = Some(resources);
        }
    }
    c
}

#[test]
fn the_tightest_axis_becomes_the_bottleneck() {
    // メモリだけ細い容量 → メモリがボトルネック。消費が同じなら容量の最小軸が出る
    let (cap, axis) = AxisValues {
        cpu: 100.0,
        mem: 10.0,
        disk_io: 100.0,
        net: 100.0,
    }
    .tightest(&Workload::default().per_request());
    assert_eq!(cap, 10.0, "実効容量は最も細い軸で決まる");
    assert_eq!(axis, Some(Axis::Mem));

    // 容量が同じでも消費が重い軸があればそこが詰まる（ワークロード側の表現）
    let heavy_cpu = Workload {
        cpu: 4.0,
        ..Workload::default()
    };
    let (cap, axis) = AxisValues::uniform(100.0).tightest(&heavy_cpu.per_request());
    assert_eq!(cap, 25.0, "CPUを1リクエストで4消費するなら容量100で25rps");
    assert_eq!(axis, Some(Axis::Cpu));
}

#[test]
fn an_axis_with_zero_consumption_never_becomes_the_bottleneck() {
    // 「その資源を使わない」軸は詰まらない（0除算で inf・NaN を撒かないことも固定する）
    let unused_disk = Workload {
        disk_io: 0.0,
        ..Workload::default()
    };
    let (cap, axis) = AxisValues {
        cpu: 100.0,
        mem: 100.0,
        disk_io: 0.001, // 極端に細いが使わないので効かない
        net: 100.0,
    }
    .tightest(&unused_disk.per_request());
    assert_eq!(cap, 100.0);
    assert!(cap.is_finite());
    assert_ne!(
        axis,
        Some(Axis::DiskIo),
        "使わない軸はボトルネックにならない"
    );
}

#[test]
fn a_narrow_axis_lowers_the_throughput_and_shows_up_in_the_report() {
    // シムを通した検証: EC2のメモリ軸だけ細くすると、
    // ①スループットがその軸で決まる ②TickReportにボトルネック軸が出る
    let mission = Mission::from_ron(M1).expect("mission");
    let graph = mission.initial.to_graph();
    let narrow = catalog_with_axes(
        "ec2",
        AxisValues {
            cpu: 100.0,
            mem: 25.0, // 元の capacity_rps=100 の1/4
            disk_io: 100.0,
            net: 100.0,
        },
    );
    let mut s = Simulation::new(mission.clone(), narrow, graph.clone());
    let mut saw_mem_bottleneck = false;
    let mut max_util: f64 = 0.0;
    while !s.is_finished() {
        let r = s.tick();
        for st in &r.node_stats {
            let is_ec2 = s
                .graph()
                .node(st.id)
                .is_some_and(|n| n.service.service == "ec2");
            if is_ec2 {
                if st.bottleneck == Some(Axis::Mem) {
                    saw_mem_bottleneck = true;
                }
                max_util = max_util.max(st.utilization);
            }
        }
    }
    assert!(
        saw_mem_bottleneck,
        "細くした軸がボトルネックとして報告されること"
    );
    assert!(
        max_util > 1.0,
        "容量が1/4になったので同じ需要では過負荷になること（util={max_util}）"
    );

    // 比較: 軸を明示しない（互換）なら Generic のまま
    let mut plain = Simulation::new(mission, catalog(), graph);
    while !plain.is_finished() {
        for st in &plain.tick().node_stats {
            assert_eq!(
                st.bottleneck, None,
                "軸を明示していないミッションでは常にGeneric（軸アイコンを出さない）"
            );
        }
    }
}

#[test]
fn an_explicit_workload_shrinks_that_nodes_share_and_the_system_capacity() {
    // ワークロードはノード単位（同じサービスでも役割で重さが違う）。
    // 「重いノードだけ利用率が上がる」は見られない——LB が容量加重で分配するので、
    // 利用率はむしろ均等化する。観測できるのは ①重いノードへ流れる量が減る
    // ②系全体の容量が落ちて処理量が減る、の2つ（実物でも弱いターゲットは重みが小さい）。
    let ron = M1.replace(
        "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],",
        "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],\n        node_workloads: {1: (cpu: 5.0)},",
    );
    assert_ne!(ron, M1, "テスト用の差し替えが効いていること");
    let mission = Mission::from_ron(&ron).expect("node_workloads付きが読めること");
    let graph = mission.initial.to_graph();
    let heavy = graph
        .nodes()
        .iter()
        .find(|n| n.workload.is_some())
        .map(|n| n.id)
        .expect("重いノードが1つ在ること");
    let light = graph
        .nodes()
        .iter()
        .find(|n| n.workload.is_none() && n.service.service == "ec2")
        .map(|n| n.id)
        .expect("軽いEC2も在ること");

    let mut s = Simulation::new(mission, catalog(), graph);
    let (mut heavy_flow, mut light_flow) = (0.0_f64, 0.0_f64);
    let mut heavy_axis = None;
    let mut light_axis = Some(Axis::Cpu); // 後で None になることを確かめる
    while !s.is_finished() {
        let r = s.tick();
        for st in &r.node_stats {
            if st.id == heavy && st.bottleneck.is_some() {
                heavy_axis = st.bottleneck;
            }
            if st.id == light {
                light_axis = st.bottleneck;
            }
        }
        for (_, to, rps) in &r.edge_flows {
            if *to == heavy {
                heavy_flow += *rps;
            } else if *to == light {
                light_flow += *rps;
            }
        }
    }
    assert_eq!(heavy_axis, Some(Axis::Cpu), "重い軸がボトルネックになる");
    assert_eq!(
        light_axis, None,
        "ワークロードを書いていないノードはGenericのまま（ノード単位で効くこと）"
    );
    assert!(
        heavy_flow < light_flow * 0.5,
        "容量加重の分配で重いノードへの流量が減ること（heavy={heavy_flow} light={light_flow}）"
    );

    // 系全体では容量が落ちるので、同じ需要でも処理量が減る
    let plain_served = {
        let m = Mission::from_ron(M1).expect("mission");
        let g = m.initial.to_graph();
        let mut p = Simulation::new(m, catalog(), g);
        while !p.is_finished() {
            p.tick();
        }
        p.summary().served_requests
    };
    assert!(
        s.summary().served_requests < plain_served,
        "重い処理を混ぜると系全体の処理量が落ちること"
    );
}

#[test]
fn a_workload_that_uses_nothing_is_rejected() {
    // 全軸0だと実効容量が無限になる（絶対に詰まらないノード）。ロード時に弾く
    let ron = M1.replace(
        "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],",
        "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],\n        node_workloads: {1: (cpu: 0.0, mem: 0.0, disk_io: 0.0, net: 0.0)},",
    );
    let err = Mission::from_ron(&ron).expect_err("全軸0は弾かれるべき");
    assert!(
        format!("{err}").contains("少なくとも1軸"),
        "理由が読めること: {err}"
    );

    // 範囲外の添字も弾く（黙って無視すると配置ミスに気づけない）
    let ron = M1.replace(
        "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],",
        "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],\n        node_workloads: {99: (cpu: 2.0)},",
    );
    assert!(Mission::from_ron(&ron).is_err(), "範囲外の添字は弾かれる");
}

#[test]
fn elastic_scaling_follows_the_effective_capacity_not_the_request_capacity() {
    // スケール判断が cap_unit ではなく軸対応の実効容量を使うこと。
    // ASGのCPU軸を細くすると、同じ需要でより多くのユニットが要る
    let mission = Mission::from_ron(M1).expect("mission");
    let mut graph = sim_core::Graph::new();
    let alb = graph.add_node(ServiceRef::new("alb", "default"));
    let asg = graph.add_node(ServiceRef::new("asg", "t3.micro-x1..6"));
    let rds = graph.add_node(ServiceRef::new("rds", "db.t3.small"));
    graph.connect(alb, asg);
    graph.connect(asg, rds);

    let units_at_end = |c: Catalog| {
        let mut s = Simulation::new(mission.clone(), c, graph.clone());
        let mut last = 0;
        while !s.is_finished() {
            for st in &s.tick().node_stats {
                if st.id == asg {
                    last = st.units.unwrap_or(0);
                }
            }
        }
        last
    };

    let plain = units_at_end(catalog());
    let narrow = units_at_end(catalog_with_axes(
        "asg",
        AxisValues {
            cpu: 25.0, // 1ユニットあたりの実効容量が1/4
            mem: 100.0,
            disk_io: 100.0,
            net: 100.0,
        },
    ));
    assert!(
        narrow > plain,
        "実効容量が下がればより多くのユニットへスケールすること（plain={plain} narrow={narrow}）"
    );
}

/// 全variantに軸を明示したカタログ（Roleごとに軸のバランスを変える）。
fn catalog_with_all_axes_declared() -> Catalog {
    let mut c = catalog();
    for def in &mut c.services {
        // Roleごとに「どの軸が細いか」を変える（=ボトルネックがRoleで変わる状況を作る）
        let (cpu, mem, disk_io, net) = match def.role {
            Role::Cache => (2.0, 1.5, 2.0, 1.0),      // CDN=ネット寄り
            Role::Storage => (2.0, 2.0, 1.0, 1.2),    // 倉庫=ディスクIO寄り
            Role::Queue => (4.0, 1.0, 4.0, 4.0),      // キュー=メモリ寄り
            Role::Database => (1.5, 1.2, 1.0, 2.0),   // DB=ディスクIO寄り
            Role::Serverless => (1.0, 1.5, 3.0, 2.0), // 関数=CPU寄り
            _ => (1.0, 1.3, 2.0, 1.5),                // Compute/LB=CPU寄り
        };
        for v in &mut def.variants {
            v.resources = Some(AxisValues {
                cpu: v.capacity_rps * cpu,
                mem: v.capacity_rps * mem,
                disk_io: v.capacity_rps * disk_io,
                net: v.capacity_rps * net,
            });
        }
    }
    c
}

#[test]
fn every_service_runs_with_axes_declared_across_all_missions_and_scenarios() {
    // ゴールデンと同じ全ミッション×シナリオを、全variantに軸を明示したカタログで走らせる
    // （M1 だけだと ALB/EC2/RDS しか通らず、他の軸対応経路が未検証で残る）。
    let catalog = catalog_with_all_axes_declared();
    catalog
        .validate()
        .expect("軸を明示したカタログが整合していること");

    // サービスID → 実行されたか（利用率>0、Queueは滞留>0でも実行とみなす）
    let mut executed: std::collections::BTreeMap<String, bool> = catalog
        .services
        .iter()
        .map(|d| (d.id.clone(), false))
        .collect();

    for (name, src) in MISSIONS {
        for scenario in ALL_SCENARIOS {
            let mission = Mission::from_ron(src).expect("mission");
            // 軸の検証では全サービスを置く（docs/46 段4・`common::coverage_graph_of` の説明）
            let graph = match scenario {
                common::Scenario::Placeable => {
                    let all: Vec<String> = catalog.services.iter().map(|d| d.id.clone()).collect();
                    common::coverage_graph_of(&mission, &catalog, &all)
                }
                _ => graph_for(scenario, &mission, &catalog),
            };
            let owner: std::collections::BTreeMap<u32, String> = graph
                .nodes()
                .iter()
                .map(|n| (n.id.0, n.service.service.clone()))
                .collect();
            let mut sim = Simulation::new(mission, catalog.clone(), graph);
            while !sim.is_finished() {
                let r = sim.tick();
                let label = format!("{name}[{}] t={}", scenario.suffix(), r.t_min);
                // 有限性の保証: 軸を挟んでも壊れた値が伝播しないこと
                for (field, value) in [
                    ("demand", r.demand_rps),
                    ("served", r.served_rps),
                    ("dropped", r.dropped_rps),
                    ("blocked", r.blocked_rps),
                    ("latency", r.latency_ms),
                    ("backlog", r.backlog_total),
                    ("cost", r.cost_usd_total),
                ] {
                    assert!(value.is_finite(), "{label}: {field} が非有限（{value}）");
                    assert!(value >= 0.0, "{label}: {field} が負（{value}）");
                }
                for st in &r.node_stats {
                    assert!(
                        st.utilization.is_finite() && st.utilization >= 0.0,
                        "{label}: node {} の利用率が壊れている（{}）",
                        st.id.0,
                        st.utilization
                    );
                    assert!(st.queue_len.is_finite() && st.queue_len >= 0.0);
                    if let Some(svc) = owner.get(&st.id.0)
                        && (st.utilization > 0.0 || st.queue_len > 0.0)
                        && let Some(flag) = executed.get_mut(svc)
                    {
                        *flag = true;
                    }
                }
            }
            let sum = sim.summary();
            assert!(
                sum.availability_pct.is_finite()
                    && sum.p95_ms.is_finite()
                    && sum.total_cost_usd.is_finite(),
                "{name}[{}]: 集計値が非有限",
                scenario.suffix()
            );
        }
    }

    // まだシムの流路が無いサービス（docs/60。一覧は `common` に1つ）。
    // 名指しにして、増えたら落ちるようにする。そこへ足して通すのは最後の手段。
    use crate::common::NO_SIM_PATH_YET;

    // 要求の流れに乗らない Role は数えない（docs/68 §2 ②）——軸の覆いも「要求が通る道」の覆い
    let missing: Vec<&str> = executed
        .iter()
        .filter(|(_, done)| !**done)
        .filter(|(id, _)| {
            catalog
                .service(id)
                .is_none_or(|def| !crate::common::never_on_the_request_path(def.role))
        })
        .map(|(id, _)| id.as_str())
        .collect();
    // 例外が「まだ通らない」ままであることも確かめる——流路が入ったら、ここが落ちて消させる
    assert_eq!(
        missing, NO_SIM_PATH_YET,
        "軸を明示した状態で1度も実行されなかったサービス（軸対応経路が未検証）。\n         ⚠️ **増えていたら流路を書くこと**。⚠️ **減っていたら NO_SIM_PATH_YET から消すこと**"
    );
}

#[test]
fn declared_axes_must_be_finite_and_positive() {
    // 0・負・NaN・∞ を通すと実効容量が 0/負/非有限になり、
    // 利用率・容量加重の分配・レイテンシ倍率へ壊れた値が伝播する。
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in Axis::ALL {
            let mut c = catalog();
            for def in &mut c.services {
                if def.id != "ec2" {
                    continue;
                }
                for v in &mut def.variants {
                    let mut r = AxisValues::uniform(v.capacity_rps);
                    match axis {
                        Axis::Cpu => r.cpu = bad,
                        Axis::Mem => r.mem = bad,
                        Axis::DiskIo => r.disk_io = bad,
                        Axis::Net => r.net = bad,
                    }
                    v.resources = Some(r);
                }
            }
            let err = c
                .validate()
                .expect_err(&format!("resources.{axis:?} = {bad} は弾かれるべき"));
            let msg = format!("{err}");
            assert!(
                msg.contains("resources"),
                "理由が読めること（{axis:?}={bad}）: {msg}"
            );
        }
    }

    // 正しい値は通る
    let mut ok = catalog();
    for def in &mut ok.services {
        for v in &mut def.variants {
            v.resources = Some(AxisValues::uniform(v.capacity_rps));
        }
    }
    ok.validate().expect("有限かつ正の軸容量は通ること");
}

#[test]
fn a_broken_axis_is_rejected_at_load_time_not_silently_used() {
    // RONから読む経路でも弾かれること（validate は from_ron の中で走る）
    let ron = r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, base_latency_ms: 1.0,
                resources: Some((cpu: 10.0, mem: 0.0, disk_io: 10.0, net: 10.0)),
                pricing: [(component_id: "uptime", meter: UptimeHours, rate_usd: 0.01, usage_basis: UnitUptime)],
            )],
        )],
    )"#;
    let err = Catalog::from_ron(ron).expect_err("mem: 0.0 は弾かれるべき");
    assert!(format!("{err}").contains("resources"));
}

/// `Variant` の軸フィールドが `#[serde(default)]` で後方互換であること（旧RONが読める）。
#[test]
fn variants_without_the_resources_field_still_parse() {
    let v: Variant =
        ron::from_str("(id: \"v\", capacity_rps: 10.0, base_latency_ms: 1.0)").expect("旧形式");
    assert!(v.resources.is_none());
    assert_eq!(v.effective_resources().cpu, 10.0);
}

// ---- Dα0-4: 軸消費ベースのメーター ----

#[test]
fn axis_based_meters_scale_with_the_workload() {
    // ComputeDuration / DataTransferOut は軸消費ベース——重い処理・大きいレスポンスの
    // ノードでは課金も増える（固定係数だと軸を書いても請求が動かない）。
    let run = |net: f64| {
        let ron = M1.replace(
            "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],",
            &format!(
                "        edges: [(0, 1), (0, 2), (1, 3), (2, 3)],\n        node_workloads: {{1: (net: {net})}},"
            ),
        );
        let mission = Mission::from_ron(&ron).expect("mission");
        let graph = mission.initial.to_graph();
        let mut s = Simulation::new(mission, catalog(), graph);
        while !s.is_finished() {
            s.tick();
        }
        s.summary()
            .cost_breakdown
            .iter()
            .find(|l| l.component_id == "transfer-out")
            .map(|l| l.amount_usd)
            .expect("転送の明細が出ること")
    };
    let base = run(1.0);
    let heavy = run(4.0);
    assert!(
        heavy > base,
        "ネット軸を重くすると転送料が増えること（base={base} heavy={heavy}）"
    );
    // 片方のEC2だけ4倍なので、系全体としては単純な4倍にはならない
    // （LBの容量加重分配でそのノードへの流量が減るため）。増えることだけを固定する
    assert!(
        heavy < base * 4.0,
        "容量加重の分配があるので単純4倍にはならない"
    );
}

#[test]
fn compute_duration_now_follows_the_cpu_axis() {
    // Lambda の duration は CPU 軸の消費量——CPU を重く宣言したノードでは実行時間の課金も増える
    let run = |cpu: f64| {
        let mut graph = sim_core::Graph::new();
        let alb = graph.add_node(ServiceRef::new("alb", "default"));
        let lambda = graph.add_node(ServiceRef::new("lambda", "mem-128"));
        graph.connect(alb, lambda);
        graph.set_workload(
            lambda,
            Workload {
                cpu,
                ..Workload::default()
            },
        );
        let mission = Mission::from_ron(M1).expect("mission");
        let mut s = Simulation::new(mission, catalog(), graph);
        while !s.is_finished() {
            s.tick();
        }
        s.summary()
            .cost_breakdown
            .iter()
            .find(|l| l.component_id == "duration")
            .map(|l| l.amount_usd)
            .expect("durationの明細が出ること")
    };
    let light = run(1.0);
    let heavy = run(3.0);
    assert!(
        heavy > light * 2.0,
        "CPU軸を3倍にすれば実行時間の課金もおおよそ比例して増えること（light={light} heavy={heavy}）"
    );
}

#[test]
fn axis_meters_need_pt_to_unit_and_non_axis_meters_must_not_have_it() {
    // pt_to_unit は「軸消費pt → 請求単位」の換算係数なので、軸消費のときだけ意味を持つ。
    // 付け忘れ（換算されず桁違いの請求になる）と付け間違い（無意味な係数）の両方を弾く。
    let base = r#"(
        services: [(
            id: "x", name: "X", role: Compute,
            default_variant: "v",
            variants: [(
                id: "v", capacity_rps: 10.0, base_latency_ms: 1.0,
                pricing: [(component_id: "c", meter: DataTransferOut, rate_usd: 0.1,
                           usage_basis: AXIS, PT fidelity: Approximate, note: "近似")],
            )],
        )],
    )"#;
    // 軸消費に pt_to_unit が無い → 拒否
    let missing = base
        .replace("AXIS", "AxisConsumption(Net)")
        .replace("PT ", "");
    assert!(
        Catalog::from_ron(&missing).is_err(),
        "軸消費に pt_to_unit が無ければ拒否されること"
    );
    // 軸消費 + pt_to_unit → OK
    let ok = base
        .replace("AXIS", "AxisConsumption(Net)")
        .replace("PT ", "pt_to_unit: Some(0.0001), ");
    Catalog::from_ron(&ok).expect("軸消費+pt_to_unit は通ること");
    // 非軸に pt_to_unit → 拒否
    let extra = base
        .replace("AXIS", "Served")
        .replace("PT ", "pt_to_unit: Some(0.0001), ");
    assert!(
        Catalog::from_ron(&extra).is_err(),
        "非軸メーターに pt_to_unit を付けたら拒否されること"
    );
}
