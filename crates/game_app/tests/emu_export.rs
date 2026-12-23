//! エミュレーター測定のための書き出し入口（docs/69 §3 段0）。
//!
//! ここは外へ繋がない——デプロイは `tools/emu/deploy.py` が受け持つ。
//!
//! | 環境変数 | 振る舞い |
//! |---|---|
//! | 無し（普段） | ケースを組み、本番の書き出しを通し、書けたものが取り込み直せることだけを見る。ファイルを作らない |
//! | `EMU_EXPORT_DIR` | そこへ CFn JSON と `manifest.json` を書く（既に manifest が在れば上書きしない） |
//!
//! 測定用の別シリアライザーを作らない——画面の「書き出し」と同じ `export_cfn_template` を通す。
//! 値を補わない（docs/20 §1.2・docs/69 §1 案1）——足りないものは足りないまま書き出し、
//! 何が足りないかを `manifest.json` の `diagnostics` に残す。
//!
//! # `diagnostics` に入るもの
//!
//! | 出どころ | 中身 |
//! |---|---|
//! | 書き出しの報告（`ExportReport`） | 必須の欠落・宙に浮いた参照・readOnly の省略 |
//! | 盤面の診断（`play::diagnostics::collect`） | `DbSubnetGroupDefaulted` などの `DiagnosticCode`（画面の右パネルと同じ関数） |
//!
//! `IaCState` は正本・対応表・取り込みの記録だけで作る——予約は空なので、予約から導く診断
//! （`VariantUndecidable` など）は入らない（シムへの射影の話で、CFn として通るかとは別）。
//!
//! 系統4（結んだ構成）は盤面からは作らない——配線は正本に入らない（docs/20 §1.5）ので、
//! 盤面で結んでも系統1の和と同じ CFn になる。正本に配線を持つ取り込みは系統3（fixture）が通す。

use std::path::{Path, PathBuf};

use game_app::content::PlaySource;
use game_app::iac::author::place;
use game_app::iac::export::{ExportReport, ExportSource, export_cfn_template};
use game_app::iac::import::import_cfn_template;
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::diagnostics::{self, Scope};
use game_app::play::project::initial::InitialDesign;
use iac_core::{LogicalIdAllocator, NodeBindings};
use serde_json::{Value, json};
use sim_core::catalog::{Catalog, ServiceRef};

/// 1件のケース。書き出せなかったものも捨てずに残す（docs/69 §4）。
struct Case {
    id: String,
    system: &'static str,
    /// テンプレートに字面が無くても、ミッションが決めているリージョン
    region: Option<String>,
    outcome: Result<String, String>,
    /// ゲームが出す警告（書き出しの報告＋盤面の診断）。`tools/emu/triage.py` が拒否と突き合わせる
    diagnostics: Vec<Value>,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// 画面と同じ2本を通す——書き出し（`export_cfn_template`）と診断（`diagnostics::collect`）。
///
/// `game_state` は盤面と突き合わせて書き出すか（パレット・初期盤面）、テンプレート単体か（取り込み）。
fn measure(state: &IaCState, game_state: bool) -> (Result<String, String>, Vec<Value>) {
    let mut diags = board_diagnostics(state);
    let Some(doc) = state.document.as_ref() else {
        return (Err("正本が無い".to_string()), diags);
    };
    let source = if game_state {
        ExportSource::GameState(&state.bindings)
    } else {
        ExportSource::TemplateOnly
    };
    match export_cfn_template(doc, source, &state.losses) {
        Ok(exported) => {
            diags.extend(report_diagnostics(&exported.report));
            (Ok(exported.json), diags)
        }
        Err(e) => (Err(format!("書き出しが止まった: {e}")), diags),
    }
}

/// 系統1: パレットの各サービスを、空の盤面に既定バリアントで1つだけ置く。
fn palette_cases(catalog: &Catalog) -> Vec<Case> {
    catalog
        .services
        .iter()
        .map(|def| {
            let mut city = CityGraph::default();
            let mut state = IaCState::default();
            let mut allocator = LogicalIdAllocator::new();
            let placed = place(
                &mut city,
                &mut state.document,
                &mut state.bindings,
                &mut allocator,
                ServiceRef::new(def.id.as_str(), def.default_variant().id.as_str()),
                (0, 0),
                None,
                game_app::iac::author::Into::Nowhere,
                &Default::default(),
            );
            let (outcome, diagnostics) = match placed {
                Err(e) => (Err(format!("置けない: {e:?}")), Vec::new()),
                Ok(_) => measure(&state, true),
            };
            Case {
                id: format!("1-palette/{}", def.id),
                system: "1",
                region: None,
                outcome,
                diagnostics,
            }
        })
        .collect()
}

/// 系統2: サンドボックスの既定ネットワークと、ミッションの初期盤面。
fn initial_cases(catalog: &Catalog) -> Vec<Case> {
    let root = repo_root();
    let mut paths = vec![(root.join("assets/sandbox.ron"), PlaySource::Sandbox)];
    for entry in std::fs::read_dir(root.join("assets/missions")).expect("missions dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "ron") {
            paths.push((path, PlaySource::Mission));
        }
    }
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    paths
        .into_iter()
        .map(|(path, source)| {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let src = std::fs::read_to_string(&path).expect("read");
            let mission = sim_core::Mission::from_ron(&src)
                .unwrap_or_else(|e| panic!("{}: 読めない {e}", path.display()));
            let region = mission.default_region().map(str::to_owned);
            let design = InitialDesign::build(mission, catalog, source);
            let (outcome, diagnostics) = if design.document.is_none() {
                (
                    Err("初期の正本が無い（初期ノード0件）".to_string()),
                    Vec::new(),
                )
            } else {
                let state = IaCState {
                    document: design.document,
                    bindings: design.bindings,
                    ..Default::default()
                };
                measure(&state, true)
            };
            Case {
                id: format!("2-initial/{stem}"),
                system: "2",
                region,
                outcome,
                diagnostics,
            }
        })
        .collect()
}

/// 系統3: fixture を取り込み、書き出し直したもの（元の fixture を直接流さない）。
fn fixture_cases() -> Vec<Case> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("fixtures dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "json") {
                out.push(path);
            }
        }
    }
    let base = repo_root().join("assets/fixtures");
    let mut files = Vec::new();
    walk(&base, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let rel = path.strip_prefix(&base).unwrap().with_extension("");
            let json = std::fs::read_to_string(&path).expect("read fixture");
            let (outcome, diagnostics) = match import_cfn_template(&json) {
                Err(e) => (Err(format!("取り込めない: {e}")), Vec::new()),
                // 取り込みの記録を渡す——秘密を落としていれば本番どおり止まる
                Ok(imported) => {
                    let state = IaCState {
                        document: Some(imported.document),
                        bindings: NodeBindings::new(),
                        losses: imported.report,
                        ..Default::default()
                    };
                    measure(&state, false)
                }
            };
            Case {
                id: format!("3-fixture/{}", rel.to_string_lossy()),
                system: "3",
                region: None,
                outcome,
                diagnostics,
            }
        })
        .collect()
}

/// 書き出しの報告を、論理ID単位の警告へ。
fn report_diagnostics(report: &ExportReport) -> Vec<Value> {
    let mut out = Vec::new();
    for m in &report.missing_required {
        out.push(json!({"logical_id": m.logical_id.to_string(), "kind": "missing_required", "detail": m.property}));
    }
    for d in &report.dangling_references {
        out.push(json!({
            "logical_id": d.from.to_string(),
            "kind": "dangling_reference",
            "detail": format!("{} → {}", d.property_path, d.target),
        }));
    }
    for v in &report.invalid_values {
        out.push(json!({
            "logical_id": v.logical_id.to_string(),
            "kind": "invalid_value",
            "detail": format!("{} {}", v.property, v.reason),
        }));
    }
    for r in &report.read_only_omitted {
        out.push(json!({"logical_id": r.logical_id.to_string(), "kind": "read_only_omitted", "detail": r.property}));
    }
    out
}

/// 盤面の診断を、論理ID単位の警告へ。建物（`Node`）は対応表で論理IDへ引き直す。
fn board_diagnostics(state: &IaCState) -> Vec<Value> {
    let mut out = Vec::new();
    for d in diagnostics::collect(state, None) {
        let kind = format!("diagnostic:{:?}", d.code);
        let ids: Vec<String> = match &d.scope {
            Scope::Global => vec!["-".to_string()],
            Scope::Node(node) => state
                .bindings
                .resources_of(*node)
                .iter()
                .map(ToString::to_string)
                .collect(),
            Scope::Resource(id) | Scope::Property(id, _) => vec![id.to_string()],
        };
        for id in ids {
            out.push(json!({"logical_id": id, "kind": kind, "detail": d.message}));
        }
    }
    out
}

fn all_cases() -> Vec<Case> {
    let catalog = Catalog::slice_default();
    let mut cases = palette_cases(&catalog);
    cases.extend(initial_cases(&catalog));
    cases.extend(fixture_cases());
    cases
}

fn write_out(dir: &Path, cases: &[Case]) {
    std::fs::create_dir_all(dir).expect("EMU_EXPORT_DIR を作れない");
    let manifest_path = dir.join("manifest.json");
    assert!(
        !manifest_path.exists(),
        "⛔ {} は既に在る——前回の書き出しを上書きしない",
        manifest_path.display()
    );
    let mut manifest = Vec::new();
    for case in cases {
        let file_name = format!("{}.json", case.id.replace('/', "__"));
        let mut entry = json!({
            "id": case.id,
            "system": case.system,
            "region": case.region,
            "file": Value::Null,
            "export_error": Value::Null,
            "diagnostics": case.diagnostics,
        });
        match &case.outcome {
            Ok(json) => {
                std::fs::write(dir.join(&file_name), json).expect("書けない");
                entry["file"] = file_name.into();
            }
            Err(why) => entry["export_error"] = why.clone().into(),
        }
        manifest.push(entry);
    }
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("直列化できる"),
    )
    .expect("manifest を書けない");
}

#[test]
fn every_measurement_case_goes_through_the_real_export() {
    let catalog = Catalog::slice_default();
    let cases = all_cases();

    // 1件も組まずに緑にしない——系統ごとに数を見る
    let count = |s: &str| cases.iter().filter(|c| c.system == s).count();
    assert_eq!(
        count("1"),
        catalog.services.len(),
        "系統1はパレットの全サービス"
    );
    assert!(count("2") >= 2, "系統2はサンドボックス＋ミッション");
    assert!(count("3") >= 20, "系統3は fixture の全数");

    // 書けたものは取り込み直せる——測定に流す JSON が壊れていないこと
    for case in &cases {
        if let Ok(json) = &case.outcome {
            import_cfn_template(json)
                .unwrap_or_else(|e| panic!("{}: 書き出したものを取り込み直せない: {e}", case.id));
        }
    }

    // 盤面の診断が本当に入っている——0件のまま「警告なし」と数えると、
    // 診断で直した所見がすべて回帰に見える
    let board = cases
        .iter()
        .flat_map(|c| &c.diagnostics)
        .filter(|d| {
            d["kind"]
                .as_str()
                .is_some_and(|k| k.starts_with("diagnostic:"))
        })
        .count();
    assert!(board > 0, "盤面の診断が1件も入っていない");

    if let Some(dir) = std::env::var_os("EMU_EXPORT_DIR") {
        write_out(Path::new(&dir), &cases);
        let written = cases.iter().filter(|c| c.outcome.is_ok()).count();
        eprintln!("EMU_EXPORT_DIR へ {written} / {} 件を書いた", cases.len());
    }
}
