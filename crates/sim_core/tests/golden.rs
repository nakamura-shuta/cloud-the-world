//! 挙動の回帰ゴールデン（C2移植・スキーマ拡張の安全網）。
//!
//! 各ミッションの初期構成を最後まで回し、全tickの観測値+ノード状態を
//! `tests/golden/*.txt` と突き合わせる。移植・リファクタ・スキーマ追加で
//! 数値が1つでも変われば失敗する（docs/07 §9.2 の全tick回帰基準の先行実装）。
//!
//! # これが落ちたときの読み方（2026-07-31 利用者指示）
//!
//! 落ちた＝実装ミス、ではない。縛るのは既存ミッションの数値の再現だけで、
//! 設定の網羅・実AWSとの往復・負荷の所在は見ていない。
//! 差分の中身を見て、意図した変化なら更新する:
//!
//! ```text
//! UPDATE_GOLDEN=1 cargo test -p sim_core --test billing golden
//! ```
//!
//! 更新した差分は必ずレビューし、変更理由をコミットメッセージに書く。
//! 「ゴールデンを不変に保つ」ために設計を曲げない（開発計画の Dα0 方針）。

use std::fmt::Write as _;
use std::path::PathBuf;

use sim_core::{Catalog, Mission, Role, Simulation};

use crate::common;
use crate::common::{ALL_SCENARIOS, MISSIONS, Scenario, coverage_graph_of, graph_for};

/// シナリオを最後まで回した全tickの記録を1本の文字列にする。
fn series(mission_src: &str, scenario: Scenario) -> String {
    let mission = Mission::from_ron(mission_src).expect("mission ron must parse");
    let catalog = Catalog::slice_default();
    let graph = graph_for(scenario, &mission, &catalog);
    let mut sim = Simulation::new(mission, catalog, graph);

    let mut out = String::new();
    // `backlog` は `backlog_total`——直近tickの投入を含むので、
    // 掃けていても流入がある限り0にならない（docs/19 §10）。
    // 「掃けているか」は `backlog_settled` で、そちらは列に出していない
    out.push_str(
        "# t_min,demand,served,dropped,blocked,latency_ms,backlog_total,cost | node=id:util:queue:units\n",
    );
    while !sim.is_finished() {
        let r = sim.tick();
        write!(
            out,
            "{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
            r.t_min,
            r.demand_rps,
            r.served_rps,
            r.dropped_rps,
            r.blocked_rps,
            r.latency_ms,
            r.backlog_total,
            r.cost_usd_total
        )
        .unwrap();
        out.push_str(" | ");
        for (i, n) in r.node_stats.iter().enumerate() {
            if i > 0 {
                out.push(';');
            }
            let units = n.units.map(|u| u.to_string()).unwrap_or_else(|| "-".into());
            write!(
                out,
                "{}:{:.6}:{:.6}:{}",
                n.id.0, n.utilization, n.queue_len, units
            )
            .unwrap();
        }
        out.push('\n');
    }

    let s = sim.summary();
    writeln!(
        out,
        "# summary total={:.6} served={:.6} blocked={:.6} backlog_total={:.6} avail={:.6} p95={:.6} cost={:.6}",
        s.total_requests,
        s.served_requests,
        s.blocked_requests,
        s.backlog_total,
        s.availability_pct,
        s.p95_ms,
        s.total_cost_usd
    )
    .unwrap();
    out
}

fn golden_path(name: &str, scenario: Scenario) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}_{}.txt", scenario.suffix()))
}

#[test]
fn mission_series_match_golden() {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut mismatches = Vec::new();

    for (name, src) in MISSIONS {
        for scenario in ALL_SCENARIOS {
            let actual = series(src, scenario);
            let path = golden_path(name, scenario);

            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, &actual).unwrap();
                continue;
            }

            let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
                panic!(
                    "ゴールデンが無い: {}\n初回生成: UPDATE_GOLDEN=1 cargo test -p sim_core --test golden",
                    path.display()
                )
            });

            if actual == expected {
                continue;
            }
            // 最初に食い違った行を示す（全文diffは長すぎるため）
            let first_diff = expected
                .lines()
                .zip(actual.lines())
                .enumerate()
                .find(|(_, (e, a))| e != a)
                .map(|(i, (e, a))| format!("  L{}:\n    期待: {e}\n    実際: {a}", i + 1))
                .unwrap_or_else(|| {
                    format!(
                        "  行数が違う（期待{}行 / 実際{}行）",
                        expected.lines().count(),
                        actual.lines().count()
                    )
                });
            mismatches.push(format!(
                "{name}[{}] の挙動が変化:\n{first_diff}",
                scenario.suffix()
            ));
        }
    }

    assert!(
        mismatches.is_empty(),
        "\n{}\n\n意図した変更なら UPDATE_GOLDEN=1 で更新し、差分をレビューして理由をコミットに記すこと。",
        mismatches.join("\n\n")
    );
}

/// ゴールデンが「動いているシム」を捉えていること自体の検査
/// （全ゼロ・極端に短い系列をゴールデンとして固定しない）。
#[test]
fn golden_covers_meaningful_activity() {
    let served_of = |line: &str| -> f64 {
        line.split(" | ")
            .next()
            .and_then(|head| head.split(',').nth(2))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
    };

    for (name, src) in MISSIONS {
        for scenario in ALL_SCENARIOS {
            let s = series(src, scenario);
            let ticks: Vec<&str> = s.lines().filter(|l| !l.starts_with('#')).collect();
            assert!(
                ticks.len() >= 60,
                "{name}[{}]: tick数が少なすぎる（{}）",
                scenario.suffix(),
                ticks.len()
            );
            assert!(
                ticks.iter().all(|l| l.contains(" | ")),
                "{name}[{}]: ノード状態が記録されていない",
                scenario.suffix()
            );
            // Scaled/Placeable は全門を開けるので、必ず処理が発生していること。
            // Initial は「初期構成では失敗する」設計のミッションがあるため、この検査は課さない。
            if scenario != Scenario::Initial {
                assert!(
                    ticks.iter().any(|l| served_of(l) > 0.0),
                    "{name}[{}]: servedが常に0（シムが動いていない）",
                    scenario.suffix()
                );
            }
        }
    }
}

/// サービスごとの「実際に動いた証拠」。グラフに置かれただけでは記録されない。
#[derive(Default)]
struct Observed {
    max_util: f64,
    max_queue_len: f64,
    /// 観測されたユニット数の種類（elastic が実際に増減したかの判定に使う）
    units_seen: Vec<u32>,
}

/// カバレッジ保証: カタログの全サービスが、いずれかのシナリオで実際に実行されたこと。
///
/// 置かれても負荷が通らなければコードパスは未到達なので、全シナリオを実走させ、サービスごとに
/// `utilization > 0`（Queue は `queue_len > 0` でも可）を要求する。elastic なサービスは
/// units が実際に変化したことまで要求する（スケーリング経路の未到達を防ぐ）。
///
/// 網羅のため、全サービスを置いたグラフを1本「足す」（docs/46 段4）。ミッションの `placeable`
/// に足して済ませない（試験の都合で広げるものではない・docs/46 §12.5）。既存の3シナリオは
/// 置き換えない——`Placeable` を全サービスに差し替えると、Compute 系が並んで LB の流量が分かれ、
/// `asg`・`fargate` がスケールしなくなる。観測を足し算にしておけば既存の網羅は減らない。
/// ゴールデンの字面には影響しない（`series()` は `graph_for` のまま）。
#[test]
fn golden_exercises_every_catalog_service() {
    let catalog = Catalog::slice_default();
    let mut observed: std::collections::BTreeMap<String, Observed> = Default::default();
    let all_services: Vec<String> = catalog.services.iter().map(|d| d.id.clone()).collect();

    for (_, src) in MISSIONS {
        // 既存3シナリオ ＋ 網羅専用の追加パス（足すだけ。差し替えると既存の網羅が減る）
        let mut graphs: Vec<sim_core::Graph> = ALL_SCENARIOS
            .iter()
            .map(|s| graph_for(*s, &Mission::from_ron(src).expect("mission ron"), &catalog))
            .collect();
        graphs.push(coverage_graph_of(
            &Mission::from_ron(src).expect("mission ron"),
            &catalog,
            &all_services,
        ));
        for graph in graphs {
            let mission = Mission::from_ron(src).expect("mission ron");
            // NodeId → サービスID（TickReport のノード統計をサービス単位へ集約するため）
            let owner: std::collections::BTreeMap<u32, String> = graph
                .nodes()
                .iter()
                .map(|n| (n.id.0, n.service.service.clone()))
                .collect();
            let mut sim = Simulation::new(mission, catalog.clone(), graph);
            while !sim.is_finished() {
                for stat in sim.tick().node_stats {
                    let Some(service) = owner.get(&stat.id.0) else {
                        continue;
                    };
                    let e = observed.entry(service.clone()).or_default();
                    e.max_util = e.max_util.max(stat.utilization);
                    e.max_queue_len = e.max_queue_len.max(stat.queue_len);
                    if let Some(u) = stat.units
                        && !e.units_seen.contains(&u)
                    {
                        e.units_seen.push(u);
                    }
                }
            }
        }
    }

    let mut problems = Vec::new();
    for def in &catalog.services {
        // 要求の流れに乗らない Role は、配置されないのが正しい（docs/68 §2 ②）——この覆いは
        // 「要求が通る道」の覆い。`NO_SIM_PATH_YET` へは入れない（あれは「まだ」の一覧）。
        // 未接続で置いても何も変わらないことは `watcher.rs` の
        // `an_unconnected_watcher_changes_nothing` が見る
        if common::never_on_the_request_path(def.role) {
            continue;
        }
        let Some(o) = observed.get(&def.id) else {
            problems.push(format!("{}: どのシナリオにも配置されていない", def.id));
            continue;
        };
        // 実行された証拠: 負荷が通ったか、Queueなら滞留が発生したか
        let executed = o.max_util > 0.0 || (def.role == Role::Queue && o.max_queue_len > 0.0);
        // まだ流路が無いサービスは、動かないのが正しい（docs/60 段1。一覧は `common` に1つ）。
        // 下で「ちょうど一覧どおり」を確かめるので、黙って通ることはない
        if !executed && common::NO_SIM_PATH_YET.contains(&def.id.as_str()) {
            continue;
        }
        if !executed {
            problems.push(format!(
                "{}: 配置はされたが一度も動いていない（max_util={:.6} max_queue={:.6}）",
                def.id, o.max_util, o.max_queue_len
            ));
        }
        // elastic を持つサービスは、ユニット数が実際に変化したことまで要求する
        if def.variants.iter().any(|v| v.elastic.is_some()) && o.units_seen.len() < 2 {
            problems.push(format!(
                "{}: elasticだがユニット数が変化していない（観測値={:?}）——スケーリング経路が未到達",
                def.id, o.units_seen
            ));
        }
    }

    // 例外が「まだ動かない」ままであることも確かめる——流路が入ったら、ここが落ちて
    // `NO_SIM_PATH_YET` から消させる（例外を置きっぱなしにしない）
    let still_idle: Vec<&str> = catalog
        .services
        .iter()
        .filter(|def| {
            observed
                .get(&def.id)
                .is_some_and(|o| o.max_util == 0.0 && o.max_queue_len == 0.0)
        })
        .map(|def| def.id.as_str())
        .collect();
    assert_eq!(
        still_idle,
        common::NO_SIM_PATH_YET,
        "⚠️ **流路の無いサービスの一覧がずれた**——\n\
         **増えていたら流路を書くこと**／**減っていたら `common::NO_SIM_PATH_YET` から消すこと**"
    );

    assert!(
        problems.is_empty(),
        "ゴールデンが実行を捉えていないサービスがある:\n  {}\n\
         → 対象を動かすシナリオを足すか、カタログから外すか判断すること",
        problems.join("\n  ")
    );
}
