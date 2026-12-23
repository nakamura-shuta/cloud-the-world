//! 見張るものはシムを1ビットも動かさない（[docs/68](../../../docs/68-cloudwatch.md) §2 ②）。
//!
//! `Role::Observability` は「置けるが要求の流れに乗らない」。`sim_core::sim` の Role の扱いは
//! `i.role == Role::X` の絞り込みで網羅 `match` が無く、1つ足すだけで黙って流れに乗る
//! （コンパイラは何も言わない）。だから2種類で固定する（2026-09-08 利用者指定）:
//!
//! | 構造番人 | `game_app` の `architecture::simulation::the_watcher_does_not_join_the_capacity`——`sim_core::sim` に `Observability` の語が現れないこと |
//! |---|---|
//! | 振る舞い試験 | ここ——未接続のアラームを足しても、既存ノードの能力・流量・料金が変わらないこと |
//!
//! 片方では足りない——字面の番人は「実際に動くか」を見ず、振る舞いだけだと
//! 「たまたまこの盤面では効かなかった」と区別が付かない。

use sim_core::catalog::{Catalog, ServiceRef};
use sim_core::{BillingMeter, Graph, Mission, Simulation, TickReport};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 需要が実際に流れるミッション——rps 0 では「変わらない」が自明になり、試験が空振りする。
fn mission() -> Mission {
    Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 60, seed: 42,
           demand: [(t_min: 0, rps: 120.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める")
}

/// LB → EC2 → RDS（v1 の基本形）。
///
/// 門は開けておく（閉じていると何も流れない）。需要はミッションのカーブから LB へ入る。
fn base_graph() -> Graph {
    let mut g = Graph::new();
    let lb = g.add_node(ServiceRef::new("alb", "default"));
    let ec2 = g.add_node(ServiceRef::new("ec2", "t3.micro"));
    let db = g.add_node(ServiceRef::new("rds", "db.t3.small"));
    g.connect(lb, ec2);
    g.connect(ec2, db);
    for id in [lb, ec2, db] {
        g.set_gate(id, true);
    }
    g
}

/// 20 tick 回して、最後の観測を返す。
///
/// `duration_min` を超えて回さない——終わった後の観測は全部 0 で、「変わらない」が自明になる。
fn run(graph: Graph) -> TickReport {
    let mut sim = Simulation::new(mission(), catalog(), graph);
    let mut last = sim.tick();
    for _ in 0..19 {
        last = sim.tick();
    }
    last
}

/// 未接続のアラームを足しても、既存ノードの能力・流量・料金が変わらない
/// （docs/68 §2 ② の振る舞い試験・合格条件10）。
///
/// 「未接続」が要点——見張る相手は辺で表さない（docs/68 §2 ① 論点1）。
/// `node_stats` を丸ごと比べない（アラーム自身の行が増えるのは正しい）。既存3ノードを `id` で引いて比べる。
#[test]
fn an_unconnected_watcher_changes_nothing() {
    let before = run(base_graph());

    let mut with_watcher = base_graph();
    let watcher = with_watcher.add_node(ServiceRef::new("cloudwatch", "alarm"));
    with_watcher.set_gate(watcher, true);
    let after = run(with_watcher);

    // --- 集計値（入口から見た絵）---
    assert_eq!(
        before.blocked_rps, after.blocked_rps,
        "⛔ **弾かれた量が変わった**"
    );
    assert_eq!(
        before.backlog_settled, after.backlog_settled,
        "⛔ **滞留が変わった**"
    );
    assert_eq!(
        before.throttled_rps, after.throttled_rps,
        "⛔ **枠で弾かれた量が変わった**"
    );
    assert_eq!(
        before.timed_out_rps, after.timed_out_rps,
        "⛔ **時間ぎれの量が変わった**"
    );

    // --- 料金（③で「入れない」と決めた）---
    assert_eq!(
        before.cost_usd_total, after.cost_usd_total,
        "⛔ **料金が変わった**——**カタログの明細は `rate_usd: 0.0`** のはずである\
         （docs/68 §2 ③）"
    );

    // --- 既存ノードの能力・流量（1行ずつ）---
    //
    // 0件で緑にしない——引けなかったら落とす。
    assert!(
        !before.node_stats.is_empty(),
        "前提: 既存ノードの観測が在ること"
    );
    // 全部 0 のまま比べない——「変わらない」が自明になり、試験が空振りする。
    assert!(
        before.node_stats.iter().any(|s| s.utilization > 0.0),
        "前提: 需要が実際に流れていること（全ノードの利用率が 0 なら比較に意味が無い）"
    );
    assert!(
        before.cost_usd_total > 0.0,
        "前提: 料金が発生していること（0 同士の比較に意味が無い）"
    );
    for old in &before.node_stats {
        let new = after
            .node_stats
            .iter()
            .find(|s| s.id == old.id)
            .unwrap_or_else(|| panic!("node {:?} の観測が消えた", old.id));
        assert_eq!(
            old.utilization, new.utilization,
            "⛔ **node {:?} の利用率が変わった**",
            old.id
        );
        assert_eq!(
            old.throttled_rps, new.throttled_rps,
            "⛔ **node {:?} の枠で弾かれた量が変わった**",
            old.id
        );
        assert_eq!(
            old.in_flight, new.in_flight,
            "⛔ **node {:?} の実行中の数が変わった**",
            old.id
        );
        assert_eq!(
            old.bottleneck, new.bottleneck,
            "⛔ **node {:?} のボトルネック軸が変わった**",
            old.id
        );
        assert_eq!(
            old.queue_len, new.queue_len,
            "⛔ **node {:?} の待ち行列が変わった**",
            old.id
        );
        assert_eq!(
            old.units, new.units,
            "⛔ **node {:?} の台数が変わった**",
            old.id
        );
    }

    // アラーム自身は「置かれているが動かない」——行が在ること自体は正しい。
    // 利用率が付いたら流れに乗っている。
    if let Some(w) = after.node_stats.iter().find(|s| s.id == watcher) {
        assert_eq!(
            w.utilization, 0.0,
            "⛔ **見張るものに利用率が付いた**——**要求の流れに乗ってしまっている**"
        );
        assert_eq!(w.queue_len, 0.0, "⛔ **見張るものに待ち行列ができた**");
        assert!(!w.overloaded, "⛔ **見張るものが過負荷になった**");
    }
}

/// 課金額はゼロ。スキーマ都合の 0 円明細が1本だけ在る
/// （docs/68 §2 ③・2026-09-08 利用者指定）。
///
/// 計器（`BillingMeter::UptimeHours`）は在り、単価が 0 なだけ。明細を無くすと番人
/// `shipped_catalog_is_fully_migrated_to_explicit_pricing` が止めるので、固定するのは
/// 「明細は1本在り、その単価が 0」（EventBridge と同じ形）。
///
/// `catalog::is_metered_for` は網羅 `match` ではなく、`UsageBasis::UnitUptime => true` が
/// 全 Role に真なので、`Role::Observability` も黙って計測できる側へ入る。型では止まらないので、ここで塞ぐ。
#[test]
fn the_watcher_catalog_has_only_a_zero_priced_placeholder() {
    let c = catalog();
    let def = c
        .service("cloudwatch")
        .expect("cloudwatch がカタログに在ること");
    assert!(!def.variants.is_empty(), "前提: バリアントが在ること");
    let mut seen = 0;
    for v in &def.variants {
        let pricing = def.effective_pricing(v);
        assert!(
            !pricing.is_empty(),
            "{}/{}: 明細が空（番人が別で止めるが、ここでも前提として要る）",
            def.id,
            v.id
        );
        for p in pricing {
            assert_eq!(
                p.rate_usd, 0.0,
                "⛔ **{}/{}/{} が課金している**——**v1 では料金を入れないと決めた**\
                 （docs/68 §2 ③）。**入れるなら SoW の③を書き換えること**",
                def.id, v.id, p.component_id
            );
            // 計器の種類も固定する——`UptimeHours` 以外を借りると、
            // `is_metered_for` に計測点が無く `validate` が「黙って0円になる」と止める
            // （EventBridge が `Received` を避けたのと同じ理由）。
            assert_eq!(
                p.meter,
                BillingMeter::UptimeHours,
                "{}/{}/{}: 計器が変わった",
                def.id,
                v.id,
                p.component_id
            );
            seen += 1;
        }
    }
    // `> 0` にしない——1件でも通ってしまい、明細が減っても気付けない。
    assert_eq!(seen, 1, "CloudWatch の明細は 0 円の1本だけ");
}

/// 見張るものから出る辺は1本だけ（docs/68 §2 ①）。
///
/// `Observability → EventRouter` が唯一許される組。入ってくる辺は無い（見張る相手を辺では表さない）。
/// `(Observability, Serverless)` を許さない——それは `AlarmActions` の直接経路で、
/// 採ったのは EventBridge 経路（docs/68 §1.5.6）。
#[test]
fn the_watcher_has_exactly_one_event_edge() {
    use sim_core::Role;
    const ALL: [Role; 10] = [
        Role::LoadBalancer,
        Role::Compute,
        Role::Database,
        Role::Cache,
        Role::Queue,
        Role::Storage,
        Role::Serverless,
        Role::EventRouter,
        Role::Inference,
        Role::Observability,
    ];

    let out: Vec<Role> = ALL
        .iter()
        .copied()
        .filter(|to| sim_core::is_event_edge(Role::Observability, *to))
        .collect();
    assert_eq!(
        out,
        vec![Role::EventRouter],
        "⛔ **見張るものから出る辺が変わった**——**許されるのは EventBridge へ1本だけ**"
    );

    let into: Vec<Role> = ALL
        .iter()
        .copied()
        .filter(|from| sim_core::is_event_edge(*from, Role::Observability))
        .collect();
    assert!(
        into.is_empty(),
        "⛔ **見張るものへ入ってくる辺が在る**——**見張る相手は辺では表さない**: {into:?}"
    );
}
