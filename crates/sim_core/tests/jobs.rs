//! 時刻駆動ジョブ（Dα1-0 ③。docs/07 §11.2-2）。
//!
//! 「毎時0分にDBへ重いバッチが走ってユーザーが詰まる」を表す仕組み。
//! 決めごとは3つで、どれもゴールデンでは検証できない（出荷RONにジョブが無い）。
//!
//! 1. 容量は食う・コストは発生する——これが「バッチのせいで詰まる」の核心
//! 2. 可用性には数えない——ユーザー向けリクエストではないので、溢れても可用性を下げない
//! 3. tick内の順序は ジョブ → ユーザー需要——ジョブを先に載せ、残り容量をユーザーが分け合う

use sim_core::{Catalog, Graph, Mission, NodeId, Simulation, TickReport};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// ALB → EC2 → RDS の3ノード。ジョブの `target` は初期ノードの添字なので、
/// グラフは必ず `initial.to_graph()` から作る（添字とIDの対応がそこで決まる）。
const NODES: &str = r#"nodes: [
                (service: "alb", variant: "default"),
                (service: "ec2", variant: "t3.small"),
                (service: "rds", variant: "db.t3.small"),
            ],
            edges: [(0, 1), (1, 2)],"#;

fn mission_with(jobs: &str, rps: f64) -> Mission {
    let ron = format!(
        r#"(
        id: "jobs", title: "J", brief: "B",
        duration_min: 6, seed: 3, par_changes: 99,
        demand: [(t_min: 0, rps: {rps}), (t_min: 6, rps: {rps})],
        initial: ({NODES}),
        {jobs}
        clear: (budget_usd: 10000.0, p95_ms: 100000.0, availability_pct: 0.0),
    )"#
    );
    let m = Mission::from_ron(&ron).expect("mission ron");
    m.validate_against(&catalog()).expect("catalog整合");
    m
}

/// 全tickの観測を集める（ジョブは時刻で入り切りするので、1tickだけ見ても分からない）。
fn run(m: Mission) -> (Vec<TickReport>, sim_core::SimSummary, Graph) {
    let graph = m.initial.to_graph();
    let mut s = Simulation::new(m, catalog(), graph);
    let mut ticks = Vec::new();
    while !s.is_finished() {
        ticks.push(s.tick());
    }
    let g = s.graph().clone();
    (ticks, s.summary(), g)
}

fn ids(g: &Graph) -> Vec<NodeId> {
    g.nodes().iter().map(|n| n.id).collect()
}

fn util_of(r: &TickReport, id: NodeId) -> f64 {
    r.node_stats
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.utilization)
        .expect("ノードが報告に居ること")
}

// ---- 互換: ジョブが無ければ何も変わらない ----

/// ③の合格条件の核。`jobs` を書かなければ引き算が1回も起きない。
#[test]
fn without_jobs_nothing_is_reported_and_nothing_changes() {
    let (ticks, _, _) = run(mission_with("", 100.0));
    for r in &ticks {
        assert!(
            r.job_flows.is_empty(),
            "t={}: ジョブの報告が無いこと",
            r.t_min
        );
        assert!(r.job_overflow.is_empty(), "t={}: 溢れも無いこと", r.t_min);
    }
}

/// `rate_per_min: 0.0` のジョブは「止めてある定義」（access.rs で許す）。利用率もコストも動かない。
#[test]
fn a_zero_rate_job_changes_nothing() {
    let jobs = r#"jobs: [(id: "off", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 0.0)],"#;
    let (with, sum_with, g) = run(mission_with(jobs, 100.0));
    let (without, sum_without, _) = run(mission_with("", 100.0));
    let db = ids(&g)[2];
    for (a, b) in with.iter().zip(without.iter()) {
        assert_eq!(
            util_of(a, db),
            util_of(b, db),
            "t={}: 負荷0のジョブは利用率を動かさない",
            a.t_min
        );
    }
    assert_eq!(
        sum_with.total_cost_usd, sum_without.total_cost_usd,
        "負荷0のジョブはコストも動かさない"
    );
}

// ---- 容量を食う ----

/// ジョブがDBの容量を食い、ユーザーの利用率が上がる（「重いバッチのせいで詰まる」の直接の確認）。
#[test]
fn a_job_eats_capacity_so_user_load_gets_tighter() {
    // RDS cap=500。1分あたり 12000件（=200rps相当）を注入すると容量の4割を食う
    let jobs = r#"jobs: [(id: "batch", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 12000.0)],"#;
    let (with, _, g) = run(mission_with(jobs, 100.0));
    let (without, _, _) = run(mission_with("", 100.0));
    let db = ids(&g)[2];

    let (u_with, u_without) = (util_of(&with[3], db), util_of(&without[3], db));
    assert!(u_without > 0.0, "前提: ユーザー負荷がある");
    assert!(
        u_with > u_without * 1.5,
        "ジョブが容量を食うのでユーザー側の利用率が上がる（{u_without} -> {u_with}）"
    );
    // 容量の 200/500 = 0.4 を食う → 残り0.6 → 利用率は 1/0.6 倍
    assert!(
        (u_with / u_without - 1.0 / 0.6).abs() < 1e-9,
        "残り容量に対する比で効くこと（実測 {}）",
        u_with / u_without
    );
}

/// ジョブはスロットルの対象外（§11.2-1b）。先に容量を取り、ユーザーだけが絞られる。
#[test]
fn users_are_throttled_but_the_job_is_not() {
    // ジョブだけで容量の9割を食い、ユーザーは残り1割を奪い合う
    let jobs = r#"jobs: [(id: "hog", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 27000.0)],"#;
    let (with, _, g) = run(mission_with(jobs, 200.0));
    let db = ids(&g)[2];
    let r = &with[3];

    assert!(
        util_of(r, db) > 1.0,
        "ユーザー側は過負荷（util={}）",
        util_of(r, db)
    );
    assert!(r.served_rps > 0.0, "全滅ではなく残り容量ぶんは通る");
    assert!(
        r.served_rps < 200.0 * 0.5,
        "大半は通らない（served={}）",
        r.served_rps
    );
    // ジョブの注入量は絞られない（報告される量は指定どおり）
    let injected = r.job_flows.iter().find(|(id, _)| *id == db).expect("job");
    assert!(
        (injected.1 - 27000.0 / 60.0).abs() < 1e-9,
        "ジョブはスロットルされない（{} 件/秒）",
        injected.1
    );
}

// ---- 可用性には数えない ----

/// 可用性を汚さない。ジョブは `demand`/`served`/`blocked` に一切入らない。
#[test]
fn a_job_never_enters_the_availability_numbers() {
    let jobs = r#"jobs: [(id: "batch", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 6000.0)],"#;
    let (with, sum_with, _) = run(mission_with(jobs, 50.0));
    let (without, sum_without, _) = run(mission_with("", 50.0));

    for (a, b) in with.iter().zip(without.iter()) {
        assert_eq!(
            a.demand_rps, b.demand_rps,
            "t={}: ジョブは需要に加算されない",
            a.t_min
        );
    }
    // 余裕がある構成なのでユーザー側は全て通る＝可用性は変わらない
    assert_eq!(
        sum_with.total_requests, sum_without.total_requests,
        "総リクエスト数にジョブは含まれない"
    );
    assert!(
        (sum_with.availability_pct - sum_without.availability_pct).abs() < 1e-9,
        "余裕がある限り可用性は変わらない（{} vs {}）",
        sum_with.availability_pct,
        sum_without.availability_pct
    );
}

/// 溢れても可用性は下がらないが、溢れたことは報告される（§11.2-2）。
#[test]
fn an_overflowing_job_is_reported_instead_of_hurting_availability() {
    // 容量500に対し 60000件/分（=1000rps相当）＝2倍の注入
    let jobs = r#"jobs: [(id: "flood", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 60000.0)],"#;
    let (ticks, sum, g) = run(mission_with(jobs, 10.0));
    let db = ids(&g)[2];
    let r = &ticks[3];

    let (_, over) = r
        .job_overflow
        .iter()
        .find(|(id, _)| *id == db)
        .expect("溢れが報告されること");
    // ジョブが容量の2倍 → 超過分は容量1つ分。軸別に出る（互換モードなので全軸同値）
    for axis in sim_core::Axis::ALL {
        assert!(
            (over.get(axis) - 500.0).abs() < 1e-6,
            "{axis:?}: 超過量が軸別に出ること（{}）",
            over.get(axis)
        );
    }
    // 可用性の分母はユーザー需要だけ（ジョブの溢れは入らない）
    assert!(
        sum.total_requests > 0.0,
        "前提: ユーザー需要は数えられている"
    );
    assert!(
        sum.blocked_requests == 0.0,
        "ジョブの溢れは Blocked に混ざらない（blocked={}）",
        sum.blocked_requests
    );
}

// ---- コストは発生する ----

/// 容量を食うだけでなく課金もされる（§11.2-2）。EC2 はネット転送の従量課金を持つので総額が上がる。
#[test]
fn a_job_generates_cost() {
    let jobs = r#"jobs: [(id: "batch", target: 1, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 600.0)],"#;
    let (_, sum_with, _) = run(mission_with(jobs, 50.0));
    let (_, sum_without, _) = run(mission_with("", 50.0));
    assert!(
        sum_with.total_cost_usd > sum_without.total_cost_usd,
        "ジョブぶんの従量課金が乗ること（{} -> {}）",
        sum_without.total_cost_usd,
        sum_with.total_cost_usd
    );
}

// ---- スケジュール ----

/// `Every` はその分だけ走る。走らないtickでは報告に出ない。
#[test]
fn an_every_schedule_only_runs_on_its_minute() {
    let jobs = r#"jobs: [(id: "hourly", target: 2, schedule: Every(period_min: 3, offset_min: 1), rate_per_min: 6000.0)],"#;
    let (ticks, _, _) = run(mission_with(jobs, 10.0));
    let active: Vec<u32> = ticks
        .iter()
        .filter(|r| !r.job_flows.is_empty())
        .map(|r| r.t_min)
        .collect();
    assert_eq!(active, vec![1, 4], "3分ごとの1分目だけ走る（duration=6）");
}

/// `Window` は半開区間 [from, to)。境界のtickが二重に走らないための性質。
#[test]
fn a_window_schedule_is_half_open() {
    let jobs = r#"jobs: [(id: "morning", target: 2, schedule: Window(from_min: 2, to_min: 4), rate_per_min: 6000.0)],"#;
    let (ticks, _, _) = run(mission_with(jobs, 10.0));
    let active: Vec<u32> = ticks
        .iter()
        .filter(|r| !r.job_flows.is_empty())
        .map(|r| r.t_min)
        .collect();
    assert_eq!(active, vec![2, 3], "[2,4) なので t=4 は含まない");
}

/// 同じノードへ複数のジョブを載せると合算される（IDが違えば正当・access.rsで確認済み）。
#[test]
fn several_jobs_on_one_node_add_up() {
    let one = r#"jobs: [(id: "a", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 6000.0)],"#;
    let two = r#"jobs: [
            (id: "a", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 6000.0),
            (id: "b", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 6000.0),
        ],"#;
    let (t1, _, g) = run(mission_with(one, 10.0));
    let (t2, _, _) = run(mission_with(two, 10.0));
    let db = ids(&g)[2];
    let f = |t: &[TickReport]| {
        t[3].job_flows
            .iter()
            .find(|(id, _)| *id == db)
            .map(|(_, v)| *v)
            .expect("job")
    };
    assert!(
        (f(&t2) - f(&t1) * 2.0).abs() < 1e-9,
        "2本で倍になること（{} -> {}）",
        f(&t1),
        f(&t2)
    );
}

/// ジョブの `workload` を書けば軸別の重さが変わる（省略時は対象ノードの workload）。
#[test]
fn a_job_workload_changes_how_much_capacity_it_eats() {
    let light = r#"jobs: [(id: "j", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 6000.0)],"#;
    let heavy = r#"jobs: [(id: "j", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 6000.0, workload: Some((disk_io: 4.0)))],"#;
    let (t1, _, g) = run(mission_with(light, 50.0));
    let (t2, _, _) = run(mission_with(heavy, 50.0));
    let db = ids(&g)[2];
    assert!(
        util_of(&t2[3], db) > util_of(&t1[3], db),
        "重い軸を持つジョブはより多く容量を食う（{} -> {}）",
        util_of(&t1[3], db),
        util_of(&t2[3], db)
    );
    // 注入件数は同じ（重さが変わっただけ）
    let f = |t: &[TickReport]| {
        t[3].job_flows
            .iter()
            .find(|(id, _)| *id == db)
            .map(|(_, v)| *v)
            .unwrap()
    };
    assert_eq!(f(&t1), f(&t2), "件数は同じ");
}

// ---- 軸別の残容量 ----

/// 指定サービスの全variantに軸別容量を入れたカタログ。
fn catalog_with_axes(service: &str, resources: sim_core::AxisValues) -> Catalog {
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

/// 軸を明示したカタログで走らせる（`run` はカタログを差し替えられないので別に持つ）。
fn run_with(m: Mission, c: Catalog) -> (Vec<TickReport>, Graph) {
    let graph = m.initial.to_graph();
    let mut s = Simulation::new(m, c, graph);
    let mut ticks = Vec::new();
    while !s.is_finished() {
        ticks.push(s.tick());
    }
    let g = s.graph().clone();
    (ticks, g)
}

/// CPUを食うジョブは、メモリ律速のユーザー処理を絞らない（回帰テスト1）。
///
/// 残容量を `raw × (1 − max_axis(ジョブ負荷/容量))` のように1つの数へ潰すと、どの軸を食ったかが
/// 消え、CPUだけのジョブがメモリ律速の容量を半分にする。対象は Compute（EC2）——DB段は
/// 元から軸別なので、RDS を対象にすると潰す実装でも通ってしまう。
#[test]
fn a_cpu_heavy_job_does_not_squeeze_memory_bound_user_work() {
    // EC2: CPUは潤沢(4000)・メモリが細い(500) → ユーザー処理はメモリ律速（消費は全軸1.0）
    let c = catalog_with_axes(
        "ec2",
        sim_core::AxisValues {
            cpu: 4000.0,
            mem: 500.0,
            disk_io: 4000.0,
            net: 4000.0,
        },
    );
    // CPUだけを食うジョブ: 120000件/分 = 2000/秒 × cpu 1.0 → CPU容量4000の半分
    let jobs = r#"jobs: [(id: "cpu-batch", target: 1, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 120000.0, workload: Some((cpu: 1.0, mem: 0.0, disk_io: 0.0, net: 0.0)))],"#;
    let (with, g) = run_with(mission_with(jobs, 100.0), c.clone());
    let (without, _) = run_with(mission_with("", 100.0), c);
    let ec2 = ids(&g)[1];

    assert!(util_of(&without[3], ec2) > 0.0, "前提: ユーザー負荷がある");
    assert!(
        (util_of(&with[3], ec2) - util_of(&without[3], ec2)).abs() < 1e-12,
        "メモリ律速なのでCPUを食われても利用率は変わらないこと（{} vs {}）",
        util_of(&without[3], ec2),
        util_of(&with[3], ec2)
    );
    // 溢れも起きない（CPU容量4000に対し2000なので余裕がある）
    assert!(
        !with[3].job_overflow.iter().any(|(id, _)| *id == ec2),
        "容量内なので溢れない"
    );
}

/// 実際のボトルネック軸を食うジョブは、ユーザー処理を正しく絞る（回帰テスト2）。
/// 上のテストだけだと「ジョブが何も効かない」実装でも通るので、対で置く。
#[test]
fn a_job_on_the_bottleneck_axis_does_squeeze_user_work() {
    // 同じ構成（EC2のメモリが細い）に対し、メモリを食うジョブを載せる
    let c = catalog_with_axes(
        "ec2",
        sim_core::AxisValues {
            cpu: 4000.0,
            mem: 500.0,
            disk_io: 4000.0,
            net: 4000.0,
        },
    );
    // 15000件/分 = 250/秒 × mem 1.0 → メモリ容量500の半分を食う
    let jobs = r#"jobs: [(id: "mem-batch", target: 1, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 15000.0, workload: Some((cpu: 0.0, mem: 1.0, disk_io: 0.0, net: 0.0)))],"#;
    let (with, g) = run_with(mission_with(jobs, 100.0), c.clone());
    let (without, _) = run_with(mission_with("", 100.0), c);
    let ec2 = ids(&g)[1];

    let (u1, u2) = (util_of(&without[3], ec2), util_of(&with[3], ec2));
    assert!(u1 > 0.0, "前提: ユーザー負荷がある");
    // 残容量 500-250=250 → 実効容量は半分 → 利用率は2倍
    assert!(
        (u2 / u1 - 2.0).abs() < 1e-9,
        "ボトルネック軸を半分食われたら利用率は2倍（{u1} -> {u2}）"
    );
}

/// DB段と非DB段で意味論が一致していること——同じ「CPU潤沢・メモリ細い」構成へ同じCPU偏重
/// ジョブを載せ、EC2（非DB段）とRDS（DB段）のどちらも利用率が変わらない。段ごとに別の式を書くとずれる。
#[test]
fn the_db_stage_and_the_other_stages_agree_on_axis_semantics() {
    let axes = sim_core::AxisValues {
        cpu: 4000.0,
        mem: 500.0,
        disk_io: 4000.0,
        net: 4000.0,
    };
    for (service, target, label) in [("ec2", 1usize, "非DB段"), ("rds", 2, "DB段")] {
        let c = catalog_with_axes(service, axes);
        let jobs = format!(
            r#"jobs: [(id: "cpu", target: {target}, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 120000.0, workload: Some((cpu: 1.0, mem: 0.0, disk_io: 0.0, net: 0.0)))],"#
        );
        let (with, g) = run_with(mission_with(&jobs, 100.0), c.clone());
        let (without, _) = run_with(mission_with("", 100.0), c);
        let id = ids(&g)[target];
        assert!(
            (util_of(&with[3], id) - util_of(&without[3], id)).abs() < 1e-12,
            "{label}({service}): CPUを食われてもメモリ律速の利用率は変わらないこと（{} vs {}）",
            util_of(&without[3], id),
            util_of(&with[3], id)
        );
    }
}

/// 溢れは食った軸にだけ出る（軸別に報告する意味の確認）。
#[test]
fn overflow_is_reported_only_on_the_axes_the_job_consumed() {
    let c = catalog_with_axes("rds", sim_core::AxisValues::uniform(500.0));
    // disk_io だけを容量の2倍食う: 60000件/分 = 1000/秒 × disk_io 1.0
    let jobs = r#"jobs: [(id: "io-flood", target: 2, schedule: Window(from_min: 0, to_min: 6), rate_per_min: 60000.0, workload: Some((cpu: 0.0, mem: 0.0, disk_io: 1.0, net: 0.0)))],"#;
    let (ticks, g) = run_with(mission_with(jobs, 10.0), c);
    let db = ids(&g)[2];
    let (_, over) = ticks[3]
        .job_overflow
        .iter()
        .find(|(id, _)| *id == db)
        .expect("溢れが報告されること");

    assert!(
        (over.disk_io - 500.0).abs() < 1e-6,
        "食った軸に超過量が出る（{}）",
        over.disk_io
    );
    for (label, v) in [("cpu", over.cpu), ("mem", over.mem), ("net", over.net)] {
        assert_eq!(
            v, 0.0,
            "{label}: 食っていない軸は0（rps1本に潰すと区別が消える）"
        );
    }
}

// ---- 添字とIDの対応（ジョブのtargetが効くための前提）----

/// `Job.target`（初期ノードの添字）が実際のノードへ結び付くための契約——`to_graph()` は
/// 0基点の連番でIDを振るので添字とIDが一致する。崩れるとジョブが黙って別のノードを叩く。
#[test]
fn to_graph_assigns_ids_matching_the_node_index() {
    let m = mission_with("", 10.0);
    let g = m.initial.to_graph();
    for (i, n) in g.nodes().iter().enumerate() {
        assert_eq!(
            n.id,
            sim_core::InitialGraph::node_id(i),
            "添字 {i} のノードIDが一致すること"
        );
    }
}

/// 出荷ミッションはジョブを持たない（ゴールデンは動かない）。
#[test]
fn shipped_missions_declare_no_jobs() {
    for (id, ron) in common::MISSIONS {
        let m = Mission::from_ron(ron).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(m.jobs.is_empty(), "{id}: ③の時点では未使用");
    }
}

use crate::common;

// ---- 段0 の実測を固定する（docs/66 §3） ----

/// 確認用ミッションで実機確認した内容の回帰テスト。遊ぶ一覧には混ぜない
/// （2026-09-03 利用者判断）ので、守りたい性質だけここへ移した。
///
/// # 何を守るか
///
/// | 1 | 窓の内側だけジョブが走る |
/// |---|---|
/// | 2 | `initial.node_workloads` がノードへ乗る——詰まる軸を決めるのは `Job.workload` ではない |
/// | 3 | ジョブが溢れても可用性は下がらない（利用者向けの要求ではない） |
/// | 4 | 溢れは軸別——重い軸だけが超える |
///
/// バッチ機は要求の経路から外す——経路上に置くと利用者の要求まで落ち、3 を確かめられない。
#[test]
fn a_batch_job_off_the_request_path_overflows_one_axis_only() {
    let ron = r#"(
        id: "job_check", title: "T", brief: "B",
        duration_min: 6, seed: 7, par_changes: 99,
        demand: [(t_min: 0, rps: 10.0), (t_min: 6, rps: 10.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "default"),
                (service: "ec2", variant: "t3.micro"),
                (service: "ec2", variant: "t3.micro"),
            ],
            edges: [(0, 1)],
            node_workloads: {2: (disk_io: 4.0)},
        ),
        jobs: [(id: "batch", target: 2, schedule: Window(from_min: 2, to_min: 4),
                rate_per_min: 1800.0, workload: Some((disk_io: 20.0)))],
        clear: (budget_usd: 10000.0, p95_ms: 100000.0, availability_pct: 0.0),
    )"#;
    let m = Mission::from_ron(ron).expect("mission ron");
    m.validate_against(&catalog()).expect("catalog整合");

    // ノード自身の重さが乗っていること——詰まる軸はここから出る
    let g0 = m.initial.to_graph();
    let batch = ids(&g0)[2];
    let w = g0
        .nodes()
        .iter()
        .find(|n| n.id == batch)
        .expect("バッチ機が居ること")
        .workload;
    assert_eq!(
        w.map(|w| w.disk_io),
        Some(4.0),
        "initial.node_workloads がノードへ乗っていない"
    );

    let (ticks, sum, _) = run(m);
    for r in &ticks {
        let inside = (2..4).contains(&r.t_min);
        assert_eq!(
            !r.job_flows.is_empty(),
            inside,
            "t={}: 窓の内側だけ走ること",
            r.t_min
        );
        if inside {
            let (id, over) = r.job_overflow.first().expect("溢れが出ること");
            assert_eq!(*id, batch, "溢れるのはバッチ機であること");
            assert!(over.disk_io > 0.0, "t={}: 重い軸が溢れること", r.t_min);
            // 軸別に出ることが要点——他の軸は容量内に収まっている
            assert_eq!(
                (over.cpu, over.mem, over.net),
                (0.0, 0.0, 0.0),
                "t={}: 重くない軸は溢れないこと",
                r.t_min
            );
        }
    }
    let availability = sum.served_requests / sum.total_requests;
    assert!(
        availability > 0.999,
        "ジョブが溢れても可用性は下がらないこと（{availability}）"
    );
}
