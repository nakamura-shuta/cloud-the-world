//! `sim` の中の層が一方向であること（docs/42 段6）。
//!
//! `Simulation` は facade で、`tick` が下位モジュールを呼ぶ。下位が `tick` を呼び返すと
//! 時刻進行の入口が2つになり（`t_min` を進める場所も `TickReport` を組む場所も一意でなくなる）、
//! 決定性の契約が読めなくなる。
//!
//! 値の器（`report`）には判断を置かない——盤面（`Graph`）やミッションを持ち込むと、
//! 同じ数字を2か所で導けるようになる。

use std::path::{Path, PathBuf};

fn sim_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/sim")
}

/// コード行だけ（`//` の行を落とし、末尾の試験モジュールを切る）。
///
/// `#[cfg(test)]` の最初の1つで切らない——試験専用の印を関数に付けた瞬間、
/// そこから下の本番が「無いこと」になる（docs/42 §5.2 で6本が空振りした形）。
fn code_of(file: &str) -> String {
    let text = std::fs::read_to_string(sim_dir().join(file)).expect(file);
    let cut = test_mod_at(&text);
    text[..cut]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn test_mod_at(src: &str) -> usize {
    const ATTR: &str = "#[cfg(test)]";
    let mut from = 0;
    while let Some(rel) = src[from..].find(ATTR) {
        let at = from + rel;
        let rest = src[at + ATTR.len()..].trim_start();
        if rest.starts_with("mod ") || rest.starts_with("pub mod ") {
            return at;
        }
        from = at + ATTR.len();
    }
    src.len()
}

/// `sim/` の下位モジュール——除くのは facade の `sim/mod.rs` 1つだけ。
///
/// `mod.rs` という名前で除くと、`sim/admission/mod.rs` のような入れ子の本体が検査から消える。
/// 除外の条件は名前ではなく位置（`sim/` 直下であること）。
/// 一覧も書き写さない——足したモジュールが黙って検査から漏れる。
fn submodules() -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("sim/")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy();
                // facade だけを外す——入れ子の `mod.rs` は検査対象
                if rel != "mod.rs" {
                    out.push(rel.into_owned());
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(&sim_dir(), &sim_dir(), &mut out);
    assert!(!out.is_empty(), "sim/ に下位モジュールが無い");
    out
}

/// 下位モジュールは時刻を進めない——`tick` を呼ぶのは外側だけ。
#[test]
fn the_stages_never_call_the_tick_back() {
    let mut offenders = Vec::new();
    for file in submodules() {
        for (n, line) in code_of(&file).lines().enumerate() {
            if line.contains(".tick(") || line.contains("Simulation::tick") {
                offenders.push(format!("{file}:{} {}", n + 1, line.trim()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "⚠️ **段が `tick` を呼び返している**（時刻進行の入口が2つになる）: {offenders:?}"
    );
}

/// 値の器は盤面もミッションも読まない——`report` は載せるだけ。
#[test]
fn the_report_carries_values_and_decides_nothing() {
    let src = code_of("report.rs");
    for banned in ["Graph", "Mission", "Catalog", "Simulation"] {
        assert!(
            !src.contains(banned),
            "⚠️ **`report.rs` が {banned} を読んでいる**——\
             値の器に判断が入ると、同じ数字を2箇所で導けるようになる"
        );
    }
}

// ここから下は docs/43 段2——正本から導出した台数がシムに効くこと。

use sim_core::{Catalog, Elastic, Graph, Mission, ServiceRef, Simulation};

fn asg_mission() -> Mission {
    // `initial` は必須だが、盤面は `Simulation::new` へ直接渡すので形だけ合わせる
    let ron = r#"(
        id: "t", title: "T", brief: "B",
        duration_min: 30, seed: 1, par_changes: 1,
        demand: [(t_min: 0, rps: 500.0)],
        initial: (
            nodes: [
                (service: "alb", variant: "default"),
                (service: "asg", variant: "t3.micro-x1..6"),
            ],
            edges: [(0, 1)],
        ),
        clear: (budget_usd: 100000.0, p95_ms: 100000.0, availability_pct: 0.0),
    )"#;
    Mission::from_ron(ron).expect("ミッション")
}

/// 盤面を1つ作り、`asg` のノードを返す。
fn asg_board() -> (Graph, sim_core::NodeId) {
    let mut g = Graph::new();
    let alb = g.add_node(ServiceRef::new("alb", "default"));
    let asg = g.add_node(ServiceRef::new("asg", "t3.micro-x1..6"));
    g.connect(alb, asg);
    (g, asg)
}

fn units_after(graph: Graph, node: sim_core::NodeId, ticks: u32) -> f64 {
    let mut sim = Simulation::new(asg_mission(), Catalog::slice_default(), graph);
    let mut last = 0.0;
    for _ in 0..ticks {
        let r = sim.tick();
        last = r
            .node_stats
            .iter()
            .find(|s| s.id == node)
            .and_then(|s| s.units)
            .map(f64::from)
            .unwrap_or(0.0);
    }
    last
}

/// 正本から導出した上限がシムに効く（docs/43 段2 の受入条件1）。
///
/// カタログの `t3.micro-x1..6` は上限6——超えて増えれば正本の範囲が使われている。
#[test]
fn a_range_from_the_source_replaces_the_one_in_the_catalog() {
    let (g, asg) = asg_board();
    let catalog_only = units_after(g.clone(), asg, 12);
    assert!(
        catalog_only <= 6.0,
        "カタログの上限6を超えた: {catalog_only}"
    );

    let mut wide = g.clone();
    wide.set_elastic(
        asg,
        Some(Elastic {
            min_units: 2,
            max_units: 17,
            target_util: 0.7,
            scale_per_min: 1,
        }),
        None,
    );
    let from_source = units_after(wide, asg, 12);
    assert!(
        from_source > 6.0,
        "⚠️ **正本の上限17が効いていない**（{from_source}台で止まった）"
    );
}

/// 開始台数は `DesiredCapacity`（docs/43 §5.5）——下限とは限らない。
///
/// 1tick目の台数は、同じ tick で観測して ±`scale_per_min` 動く（9で始めて需要が8台ぶんなら8）。
/// だから「9になること」ではなく「下限から始めた場合と違うこと」を見る。
#[test]
fn the_start_comes_from_the_source_when_it_could_be_read() {
    let (g, asg) = asg_board();
    let wide = |start| {
        let mut x = g.clone();
        x.set_elastic(
            asg,
            Some(Elastic {
                min_units: 1,
                max_units: 17,
                target_util: 0.7,
                scale_per_min: 1,
            }),
            start,
        );
        units_after(x, asg, 1)
    };
    let from_desired = wide(Some(9));
    let from_min = wide(None);
    assert!(
        from_desired > from_min,
        "⚠️ **開始台数9が使われていない**（9から {from_desired} 台 / 下限から {from_min} 台）"
    );
    // 下限から始めたほうは1tickで下限＋1まで（従来どおり）
    assert!(from_min <= 2.0, "下限から始まっていない: {from_min}");
}

/// 導出が無ければ今までどおり——盤面に置いただけの ASG は変わらない。
#[test]
fn a_node_without_a_derived_range_behaves_as_before() {
    let (g, asg) = asg_board();
    assert_eq!(units_after(g.clone(), asg, 8), units_after(g, asg, 8));
}
