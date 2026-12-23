//! オブジェクト間アクセスのスキーマ適合テスト（Dα1-0 ①）。
//!
//! docs/07 §11.2-3 の検証規則がロード時に効いているかを見る。主眼は2点:
//!
//! 1. 省略時は現行挙動と完全互換（`edge_specs` / `jobs` を書かなければ何も変わらない）
//! 2. 曖昧・矛盾した定義はロード時に弾く（黙って無視すると後で謎の挙動になる）

use sim_core::{Catalog, EdgeSpec, JobSpec, Mission, Schedule, Workload, has_demand_cycle};

/// 検証を通すのに最小限のミッションRON。`extra` に検査したいフィールドを差し込む。
///
/// 経路は LB → Compute → Database（v1の基本形）。ノード数3・辺2本を前提に添字を書く。
fn mission_ron(extra: &str) -> String {
    format!(
        r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "standard"),
                (service: "ec2", variant: "t3.micro"),
                (service: "rds", variant: "db.t3.micro"),
            ],
            edges: [(0, 1), (1, 2)],
            {extra}
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#
    )
}

/// `initial` の外側（`jobs` 等）に差し込む版。
fn mission_ron_top(extra: &str) -> String {
    format!(
        r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "standard"),
                (service: "ec2", variant: "t3.micro"),
                (service: "rds", variant: "db.t3.micro"),
            ],
            edges: [(0, 1), (1, 2)],
        ),
        {extra}
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#
    )
}

fn err_of(ron: &str) -> String {
    match Mission::from_ron(ron) {
        Ok(_) => panic!("弾かれるべき定義が受理された:\n{ron}"),
        Err(e) => e.to_string(),
    }
}

// ---- 後方互換: 省略時は現行挙動 ----

/// Dα1-0 ①の合格条件の核。定義を書かなければ既定値に落ち、挙動は現行と一致する。
#[test]
fn omitted_access_definitions_keep_current_behaviour() {
    let m = Mission::from_ron(&mission_ron("")).expect("省略形が読めること");
    assert!(
        m.initial.edge_specs.is_empty(),
        "edge_specs省略時は空（＝全辺が EdgeSpec::default）"
    );
    assert!(m.jobs.is_empty(), "jobs省略時は空（＝時刻駆動の負荷なし）");

    let d = EdgeSpec::default();
    assert_eq!(
        d.calls_per_request, 1.0,
        "既定は1リクエスト1回＝現行の「辺を1回通る」"
    );
    assert_eq!(
        d.workload, None,
        "既定はNone＝呼び出し先ノードのworkloadに従う（docs/07 §11.2-1b）"
    );
}

/// 出荷済みミッションはアクセス定義を持たない——うっかり RON へ足したとき、
/// ゴールデン差分の原因がすぐ分かる。
#[test]
fn shipped_missions_declare_no_access_definitions_yet() {
    for (id, ron) in common::MISSIONS {
        let m = Mission::from_ron(ron).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(
            m.initial.edge_specs.is_empty() && m.jobs.is_empty(),
            "{id}: Dα1-0 ①の時点では未使用（挙動を変えないため）"
        );
    }
}

/// 一部の辺だけ定義しても、残りは既定に落ちる（全辺書かせない）。
#[test]
fn partially_specified_edges_leave_the_rest_at_default() {
    let m = Mission::from_ron(&mission_ron("edge_specs: {1: (calls_per_request: 10.0)},"))
        .expect("一部指定が読めること");
    assert_eq!(m.initial.edge_specs.len(), 1);
    let spec = m.initial.edge_specs[&1];
    assert_eq!(spec.calls_per_request, 10.0, "N+1問題の表現");
    assert_eq!(
        spec.workload, None,
        "workloadだけ省略できる（回数と重さは独立に指定できる）"
    );
    assert!(
        !m.initial.edge_specs.contains_key(&0),
        "書かなかった辺は既定のまま"
    );
}

// ---- calls_per_request: 有限かつ正 ----

/// 分岐は「各辺へ全量ファンアウト」で、分配は 0.8 / 0.2 のような比率で書く（docs/07 §11.2-1）。
/// 1未満が正当な値であることを固定する——「1以上」に締めると分配が書けなくなる。
#[test]
fn fractional_calls_express_a_split() {
    let m = Mission::from_ron(&mission_ron(
        "edge_specs: {0: (calls_per_request: 0.8), 1: (calls_per_request: 0.2)},",
    ))
    .expect("比率での分配が読めること");
    assert_eq!(m.initial.edge_specs[&0].calls_per_request, 0.8);
    assert_eq!(m.initial.edge_specs[&1].calls_per_request, 0.2);
}

/// 0は「呼ばれない辺」で、辺を張らないのと同義なので弾く——繋がって見えるのに流量0は嘘になる。
#[test]
fn zero_calls_per_request_is_rejected() {
    let e = err_of(&mission_ron("edge_specs: {0: (calls_per_request: 0.0)},"));
    assert!(
        e.contains("calls_per_request"),
        "0が理由として報告されること: {e}"
    );
}

#[test]
fn negative_or_non_finite_calls_per_request_is_rejected() {
    for bad in ["-1.0", "inf", "NaN"] {
        let e = err_of(&mission_ron(&format!(
            "edge_specs: {{0: (calls_per_request: {bad})}},"
        )));
        assert!(
            e.contains("calls_per_request"),
            "{bad} が弾かれ理由が報告されること: {e}"
        );
    }
}

/// 辺の添字が範囲外なら黙って無視せず弾く（書いたのに効かないのが最悪の失敗）。
#[test]
fn out_of_range_edge_index_is_rejected() {
    let e = err_of(&mission_ron("edge_specs: {9: (calls_per_request: 2.0)},"));
    assert!(e.contains("範囲外"), "範囲外が報告されること: {e}");
}

/// 辺のworkloadは「各軸が有限かつ非負・少なくとも1軸は正」。
/// 全軸0を許すと消費0＝容量無限のノードができてしまう。
#[test]
fn edge_workload_must_be_finite_and_used() {
    let e = err_of(&mission_ron(
        "edge_specs: {0: (workload: Some((cpu: 0.0, mem: 0.0, disk_io: 0.0, net: 0.0)))},",
    ));
    assert!(e.contains("workload"), "全軸0が弾かれること: {e}");

    let e = err_of(&mission_ron(
        "edge_specs: {0: (workload: Some((cpu: -1.0)))},",
    ));
    assert!(e.contains("workload"), "負の軸が弾かれること: {e}");

    // 一部の軸だけ書ける（省略軸は1.0）
    let m = Mission::from_ron(&mission_ron(
        "edge_specs: {1: (workload: Some((disk_io: 5.0)))},",
    ))
    .expect("軸の部分指定が読めること");
    let w = m.initial.edge_specs[&1].workload.expect("workloadがある");
    assert_eq!(w.disk_io, 5.0, "重い集計クエリ");
    assert_eq!(w.cpu, 1.0, "省略軸は1.0（Workloadの既定）");
}

// ---- 重複辺: edge_specs の指す先を一意にする ----

/// `Graph` は同じ from→to を1本しか持てない。重複辺を許すと、どの `EdgeSpec` の
/// 回数・workload が効くのか決められないので、ロード時に弾く（docs/07 §11.2-3）。
#[test]
fn duplicate_edges_are_rejected() {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "standard"),
                (service: "ec2", variant: "t3.micro"),
            ],
            edges: [(0, 1), (0, 1)],
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let e = err_of(ron);
    assert!(e.contains("重複"), "重複辺が理由として報告されること: {e}");
}

/// 逆向きは重複ではない（別の辺）——輪になるので循環側で弾かれる。「重複」と「循環」を混同しない。
#[test]
fn the_reverse_edge_is_not_a_duplicate_but_is_still_a_cycle() {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "ec2", variant: "t3.micro"),
                (service: "ec2", variant: "t3.micro"),
            ],
            edges: [(0, 1), (1, 0)],
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let e = err_of(ron);
    assert!(!e.contains("重複"), "逆向きは重複ではない: {e}");
    assert!(e.contains("循環"), "輪として弾かれること: {e}");
}

/// ファンアウト（1つの元から複数の先へ）と合流は重複ではない。
/// ここを弾くと §11 のアクセスモデルそのものが書けなくなる。
#[test]
fn fan_out_and_fan_in_are_not_duplicates() {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "standard"),
                (service: "ec2", variant: "t3.micro"),
                (service: "rds", variant: "db.t3.micro"),
                (service: "sqs", variant: "standard"),
            ],
            edges: [(0, 1), (1, 2), (1, 3)],
            edge_specs: {1: (calls_per_request: 10.0), 2: (calls_per_request: 0.2)},
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let m = Mission::from_ron(ron).expect("ファンアウトが受理されること");
    assert_eq!(m.initial.edges.len(), 3);
    assert_eq!(
        m.initial.edge_specs.len(),
        2,
        "辺ごとに別の定義が付けられる"
    );
}

/// 出荷済みミッションが新しい規則を通ること（重複辺・ID一意の追加で壊れていない）。
#[test]
fn shipped_missions_have_no_duplicate_edges() {
    for (id, ron) in common::MISSIONS {
        let m = Mission::from_ron(ron).unwrap_or_else(|e| panic!("{id}: {e}"));
        let mut seen = std::collections::BTreeSet::new();
        for e in &m.initial.edges {
            assert!(seen.insert(*e), "{id}: 辺 {e:?} が重複している");
        }
    }
}

// ---- Job: target / rate / schedule ----

#[test]
fn a_valid_job_is_accepted() {
    let m = Mission::from_ron(&mission_ron_top(
        r#"jobs: [(id: "nightly", target: 2, schedule: Every(period_min: 60, offset_min: 0), rate_per_min: 30.0, workload: Some((disk_io: 20.0)))],"#,
    ))
    .expect("正当なジョブが読めること");
    assert_eq!(m.jobs.len(), 1);
    assert_eq!(m.jobs[0].target, 2, "DBへ重いバッチを注入する");
}

/// rate は非負（0を許す）。`calls_per_request` と違い、0のジョブは「止めてある定義」として
/// 意味を持つ（辺のように描画されないので嘘にならない）。
#[test]
fn zero_job_rate_is_allowed_but_negative_is_not() {
    Mission::from_ron(&mission_ron_top(
        r#"jobs: [(id: "off", target: 1, schedule: Window(from_min: 0, to_min: 5), rate_per_min: 0.0)],"#,
    ))
    .expect("rate 0 は「止めてある定義」として許す");

    for bad in ["-1.0", "inf", "NaN"] {
        let e = err_of(&mission_ron_top(&format!(
            r#"jobs: [(id: "j", target: 1, schedule: Window(from_min: 0, to_min: 5), rate_per_min: {bad})],"#
        )));
        assert!(e.contains("rate_per_min"), "{bad} が弾かれること: {e}");
    }
}

#[test]
fn job_target_must_be_an_existing_node() {
    let e = err_of(&mission_ron_top(
        r#"jobs: [(id: "j", target: 9, schedule: Window(from_min: 0, to_min: 5), rate_per_min: 1.0)],"#,
    ));
    assert!(e.contains("target") && e.contains("範囲外"), "{e}");
}

/// ID は非空。ジョブ由来の負荷・溢れは別掲するので、空だと無名の行が出て辿れなくなる。
#[test]
fn an_empty_job_id_is_rejected() {
    for bad in ["", "   "] {
        let e = err_of(&mission_ron_top(&format!(
            r#"jobs: [(id: "{bad}", target: 1, schedule: Window(from_min: 0, to_min: 5), rate_per_min: 1.0)],"#
        )));
        assert!(e.contains("id"), "空ID({bad:?})が弾かれること: {e}");
    }
}

/// IDはミッション内で一意。同じIDが並ぶと識別・表示・テストのどれもできない。
#[test]
fn duplicate_job_ids_are_rejected() {
    let e = err_of(&mission_ron_top(
        r#"jobs: [
            (id: "batch", target: 1, schedule: Window(from_min: 0, to_min: 5), rate_per_min: 1.0),
            (id: "batch", target: 2, schedule: Window(from_min: 5, to_min: 10), rate_per_min: 1.0),
        ],"#,
    ));
    assert!(e.contains("重複"), "同一IDが弾かれること: {e}");

    // 別IDなら同じ対象・同じ時間帯でも通る（多重定義そのものは正当）
    Mission::from_ron(&mission_ron_top(
        r#"jobs: [
            (id: "batch-a", target: 1, schedule: Window(from_min: 0, to_min: 5), rate_per_min: 1.0),
            (id: "batch-b", target: 1, schedule: Window(from_min: 0, to_min: 5), rate_per_min: 1.0),
        ],"#,
    ))
    .expect("IDが違えば同じノードへ複数のジョブを載せられる");
}

// ---- Schedule::Every: period > 0 かつ 0 <= offset < period ----

#[test]
fn every_requires_a_positive_period() {
    let e = err_of(&mission_ron_top(
        r#"jobs: [(id: "j", target: 1, schedule: Every(period_min: 0, offset_min: 0), rate_per_min: 1.0)],"#,
    ));
    assert!(e.contains("period_min"), "period 0 が弾かれること: {e}");
}

/// `offset >= period` を弾くのは、剰余で畳むと書いた値と走る時刻が違うことになるため。
#[test]
fn every_offset_must_be_inside_the_period() {
    let e = err_of(&mission_ron_top(
        r#"jobs: [(id: "j", target: 1, schedule: Every(period_min: 60, offset_min: 60), rate_per_min: 1.0)],"#,
    ));
    assert!(
        e.contains("offset_min"),
        "offset == period が弾かれること: {e}"
    );

    Mission::from_ron(&mission_ron_top(
        r#"jobs: [(id: "j", target: 1, schedule: Every(period_min: 60, offset_min: 59), rate_per_min: 1.0)],"#,
    ))
    .expect("offset = period - 1 は正当");
}

#[test]
fn every_fires_on_the_offset_minute_of_each_period() {
    let s = Schedule::Every {
        period_min: 60,
        offset_min: 15,
    };
    assert!(
        s.is_active(15) && s.is_active(75) && s.is_active(135),
        "毎時15分に走る"
    );
    for t in [0, 14, 16, 59, 60, 74] {
        assert!(!s.is_active(t), "t={t} では走らない");
    }
}

// ---- Schedule::Window: 半開区間 [from, to) ----

/// 半開区間を固定する。閉区間だと、隣接する窓（0..5 と 5..10）で t=5 の負荷が二重に載る。
#[test]
fn window_is_half_open_so_adjacent_windows_do_not_overlap() {
    let a = Schedule::Window {
        from_min: 0,
        to_min: 5,
    };
    let b = Schedule::Window {
        from_min: 5,
        to_min: 10,
    };
    assert!(a.is_active(0) && a.is_active(4), "[0,5) の内側");
    assert!(!a.is_active(5), "to_min は含まない");
    assert!(b.is_active(5), "隣の窓の from_min は含む");
    for t in 0..10 {
        assert!(
            a.is_active(t) ^ b.is_active(t),
            "t={t}: 隣接する窓は排他（二重計上しない）"
        );
    }
}

#[test]
fn window_requires_from_before_to() {
    for (from, to) in [(5u32, 5u32), (6, 5)] {
        let e = err_of(&mission_ron_top(&format!(
            r#"jobs: [(id: "j", target: 1, schedule: Window(from_min: {from}, to_min: {to}), rate_per_min: 1.0)],"#
        )));
        assert!(e.contains("from < to"), "{from}..{to} が弾かれること: {e}");
    }
}

/// `to <= duration_min`。はみ出した窓は黙って切り詰めず弾く——
/// ミッション長を縮めたときに「効かなくなったジョブ」を見逃さないため。
#[test]
fn window_must_fit_inside_the_mission() {
    let e = err_of(&mission_ron_top(
        r#"jobs: [(id: "j", target: 1, schedule: Window(from_min: 0, to_min: 11), rate_per_min: 1.0)],"#,
    ));
    assert!(e.contains("ミッション長"), "duration 10 を超える窓: {e}");

    Mission::from_ron(&mission_ron_top(
        r#"jobs: [(id: "j", target: 1, schedule: Window(from_min: 0, to_min: 10), rate_per_min: 1.0)],"#,
    ))
    .expect("to == duration_min は正当（半開なので最終tickまで）");
}

// ---- 循環拒否 ----

#[test]
fn a_dag_has_no_cycle() {
    // 0→1→2, 0→2（ダイヤモンド。合流は循環ではない）
    assert_eq!(has_demand_cycle(3, &[(0, 1), (1, 2), (0, 2)]), None);
    assert_eq!(has_demand_cycle(3, &[]), None, "辺なし");
    assert_eq!(has_demand_cycle(0, &[]), None, "ノードなし");
}

#[test]
fn cycles_of_any_length_are_detected() {
    assert!(has_demand_cycle(1, &[(0, 0)]).is_some(), "自己ループ");
    assert!(
        has_demand_cycle(2, &[(0, 1), (1, 0)]).is_some(),
        "2ノードの往復"
    );
    assert!(
        has_demand_cycle(4, &[(0, 1), (1, 2), (2, 3), (3, 1)]).is_some(),
        "入口から辿り着く先にある輪（1→2→3→1）"
    );
    assert!(
        has_demand_cycle(5, &[(0, 1), (2, 3), (3, 4), (4, 2)]).is_some(),
        "入口から到達できない孤立した輪（全ノードを起点に探すこと）"
    );
}

/// 検出は辿れる限り深く——探索の打ち切りで見逃さない。
#[test]
fn a_long_chain_with_a_cycle_at_the_end_is_detected() {
    let n = 200;
    let mut edges: Vec<(usize, usize)> = (0..n - 1).map(|i| (i, i + 1)).collect();
    assert_eq!(has_demand_cycle(n, &edges), None, "純粋な鎖には循環なし");
    edges.push((n - 1, n - 2)); // 末尾で折り返す
    assert!(
        has_demand_cycle(n, &edges).is_some(),
        "鎖の末端の輪も検出する"
    );
}

/// RON の検証で循環が弾かれること。ゲーム層の手動配線も同じ関数を使う
/// （配線側は game_app の play::input::wiring のテストで固定）。
#[test]
fn a_cyclic_mission_is_rejected_at_load_time() {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "standard"),
                (service: "ec2", variant: "t3.micro"),
                (service: "ec2", variant: "t3.micro"),
            ],
            edges: [(0, 1), (1, 2), (2, 1)],
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let e = err_of(ron);
    assert!(e.contains("循環"), "循環が理由として報告されること: {e}");
}

/// 出荷済みミッションに循環が無いこと。
#[test]
fn shipped_missions_are_acyclic() {
    for (id, ron) in common::MISSIONS {
        let m = Mission::from_ron(ron).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(
            has_demand_cycle(m.initial.nodes.len(), &m.initial.edges),
            None,
            "{id}: 需要駆動の循環"
        );
    }
}

// ---- 型そのものの契約 ----

/// `Workload` の既定は全軸1.0＝旧挙動（`EdgeSpec`/`Job` の省略時にこれへ落ちる）。
#[test]
fn workload_default_is_all_axes_one() {
    let w = Workload::default();
    assert_eq!((w.cpu, w.mem, w.disk_io, w.net), (1.0, 1.0, 1.0, 1.0));
}

/// `Job` は `Clone` が要る（サンドボックスでの複製・シムへの持ち回り）。コンパイルが通ること自体がテスト。
#[test]
fn job_is_cloneable_for_the_sim_to_carry() {
    let j = JobSpec {
        id: "j".into(),
        target: 0,
        schedule: Schedule::Every {
            period_min: 5,
            offset_min: 1,
        },
        rate_per_min: 2.0,
        workload: None,
    };
    let k = j.clone();
    assert_eq!(k.id, "j");
    assert_eq!(k.schedule, j.schedule);
}

use crate::common;

// ---- 発火の辺（docs/41 §5-1）----

/// `Storage → Queue|Serverless` にもアクセス定義が効く（docs/41 §5-1）。
///
/// `docs/07 §11.4` を DB 以外の辺へ広げたもの。意味は「到達1回につき何回発火するか」。
#[test]
fn a_fire_edge_can_carry_an_access_definition() {
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "s3", variant: "standard"),
                (service: "sqs", variant: "standard"),
                (service: "lambda", variant: "mem-128"),
            ],
            edges: [(0, 1), (0, 2)],
            edge_specs: {0: (calls_per_request: 3.0), 1: (calls_per_request: 2.0)},
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let m = Mission::from_ron(ron).expect("発火の辺に係数を書ける");
    m.validate_against(&Catalog::slice_default())
        .expect("⚠️ **発火の辺が拒否された**");
    assert_eq!(m.initial.edge_specs[&0].calls_per_request, 3.0);
}

/// 広げたのは発火の辺だけ——他の辺は今も拒否する。
///
/// 「書いたのに効かない」を作らないための拒否——緩めると黙って無視される辺が復活する。
#[test]
fn other_edges_still_refuse_an_access_definition() {
    // Compute → Queue（同期の投入。係数は読まれない）
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 10, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 10.0)],
        initial: (
            nodes: [
                (service: "ec2", variant: "t3.micro"),
                (service: "sqs", variant: "standard"),
            ],
            edges: [(0, 1)],
            edge_specs: {0: (calls_per_request: 3.0)},
        ),
        clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
    )"#;
    let m = Mission::from_ron(ron).expect("RON としては読める");
    let e = m
        .validate_against(&Catalog::slice_default())
        .expect_err("⚠️ **効かない辺への指定が通った**");
    assert!(e.to_string().contains("アクセス定義が効くのは"), "{e}");

    // LB → Compute（需要駆動の途中。ここも読まれない）
    let ron = ron
        .replace(
            r#"(service: "sqs", variant: "standard")"#,
            r#"(service: "ec2", variant: "t3.micro")"#,
        )
        .replace(
            r#"(service: "ec2", variant: "t3.micro"),
                (service: "ec2""#,
            r#"(service: "alb", variant: "standard"),
                (service: "ec2""#,
        );
    let m = Mission::from_ron(&ron).expect("RON としては読める");
    assert!(
        m.validate_against(&Catalog::slice_default()).is_err(),
        "⚠️ **LB → Compute への指定が通った**"
    );
}
