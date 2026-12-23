//! シムの入力と能力の上書き（docs/25・段1「モデルと保存」）。
//!
//! 固定するのは4つ:
//!
//! 1. 優先順位が1箇所で決まる——上書きが在ればそれ、無ければ導出。とくに `p4d.24xlarge` は
//!    上書きで盤面に出る（`Unplaced` → `Placeable`）。当て直しと配置の判断が別々の規則を持つと割れる
//! 2. CFn 書き出しに漏れない——上書きしても書き出しは `p4d.24xlarge` のまま（正本は動かない）
//! 3. 保存の往復で保たれる——上書きも `TrafficSource` も復元で作り直せない
//! 4. 掃除——撤去と置き換え取り込みで消え、併合では残る
//!
//! UI・グラフ・tick はこの段の範囲外（docs/25 §7）。「シムへどう注入するか」は見ない。

use bevy::prelude::*;
use game_app::iac::build::Layout;
use game_app::iac::export::{ExportSource, export_cfn_template};
use game_app::iac::import::ImportReport;
use game_app::iac::import_pipeline::{Existing, Imported, import_template};
use game_app::iac::projection::{
    EffectivePlacement, VariantSource, apply_document_to_board, effective_variant,
};
use game_app::persistence::sandbox::{
    LoadError, SANDBOX_SAVE_VERSION, capture, read_save, restore,
};
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::sim_overrides::SimOverrides;
use iac_core::cfn::LogicalId;
use iac_core::{PlannedResource, plan_import};
use sim_core::TrafficSource;
use sim_core::catalog::Catalog;

/// 盤面の広さ。取り込みの本番と同じ（`GRID_W` × `GRID_H`）。
const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

/// 導出で置けるものと置けないものを1枚に（`tests/diagnostics.rs` の `MIXED` と同じ形）。
///
/// | リソース | 導出 |
/// |---|---|
/// | `Web1` | `t3.micro` はカタログに在るので置ける |
/// | `Batch1` | `p4d.24xlarge` はカタログに無いので盤面に出ない |
const MIXED: &str = r#"{"Resources":{
    "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
    "Batch1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}}
}}"#;

/// 併合で足すぶん（`MIXED` と論理IDがぶつからない）。
const ANOTHER: &str = r#"{"Resources":{
    "Db1":{"Type":"AWS::RDS::DBInstance","Properties":{"DBInstanceClass":"db.t3.small"}}
}}"#;

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn logical(s: &str) -> LogicalId {
    LogicalId::parse(s).expect("論理IDとして正しい")
}

fn overrides_of(pairs: &[(&str, &str)]) -> SimOverrides {
    let mut out = SimOverrides::default();
    for (id, variant) in pairs {
        out.set_variant(logical(id), *variant);
    }
    out
}

/// 本番の取り込みを通す（射影だけを単体で呼ばない）。
fn import(json: &str, overrides: &SimOverrides) -> Imported {
    import_template(json, &catalog(), BOARD, None, Existing::Replace, overrides)
        .expect("取り込める")
}

/// 計画の1行を引く。`plan_import` は上書きを知らない——知らないままであることも、
/// この経路が確かめている（docs/25 §2）。
fn planned(document: &iac_core::IaCDocument, id: &str) -> PlannedResource {
    plan_import(&document.resources, &catalog())
        .expect("計画できる")
        .get(&logical(id))
        .expect("その行がある")
        .clone()
}

/// 実効の型と、それを決めたのが誰か。
fn decided(entry: &PlannedResource, overrides: &SimOverrides) -> Option<(String, VariantSource)> {
    match effective_variant(entry, overrides, &catalog()).placement {
        EffectivePlacement::Placeable {
            variant, source, ..
        } => Some((variant, source)),
        EffectivePlacement::Unplaced { .. } => None,
    }
}

// =============================================================================
// 本命1: 優先順位（上書きが在ればそれ、無ければ導出）
// =============================================================================

#[test]
fn the_derivation_decides_when_there_is_no_override() {
    let document = import(MIXED, &SimOverrides::default()).document;
    let none = SimOverrides::default();
    assert_eq!(
        decided(&planned(&document, "Web1"), &none),
        Some(("t3.micro".to_string(), VariantSource::Derived))
    );
    // 前提——`p4d.24xlarge` は導出では決まらない
    assert_eq!(decided(&planned(&document, "Batch1"), &none), None);
}

#[test]
fn the_override_wins_over_the_derivation() {
    let document = import(MIXED, &SimOverrides::default()).document;
    let over = overrides_of(&[("Web1", "m5.large")]);
    assert_eq!(
        decided(&planned(&document, "Web1"), &over),
        Some(("m5.large".to_string(), VariantSource::Override)),
        "上書きが在るのに導出が勝っている"
    );
    // 正本は1文字も動かない（同期させない・docs/25 §2）
    let written = document
        .resources
        .get(&logical("Web1"))
        .and_then(|r| r.props()?.get("InstanceType"))
        .map(|v| format!("{v:?}"))
        .unwrap_or_default();
    assert!(
        written.contains("t3.micro"),
        "上書きが正本を書き換えている: {written}"
    );
}

/// 導出では盤面に出ないリソースが、上書きで置けるようになる。
///
/// これが通らなければ上書き層は成立しない（`p4d.24xlarge` を救うのが主目的で、そのリソースには
/// `NodeId` が無い）。取り込みの配置経路をそのまま通す——新しい配置入口を作ると、
/// docs/25 §2 の「判断は1箇所」が崩れる。
#[test]
fn a_resource_with_no_building_appears_on_the_board_once_it_is_overridden() {
    // 前提: 上書きが無ければ盤面に出ない
    let plain = import(MIXED, &SimOverrides::default());
    assert!(
        plain.board.bindings.owner_of(&logical("Batch1")).is_none(),
        "前提が崩れている（導出だけで置けてしまっている）"
    );
    assert!(
        plain
            .build
            .not_placed
            .iter()
            .any(|u| u.logical_id == logical("Batch1")),
        "置けなかった理由が報告に出ていない"
    );

    // 上書きを付けて同じ取り込み経路を通す
    let over = overrides_of(&[("Batch1", "c5.large")]);
    let out = import(MIXED, &over);
    let node = out
        .board
        .bindings
        .owner_of(&logical("Batch1"))
        .expect("上書きを付けても盤面に出ない（配置の判断が上書きを読んでいない）");
    assert_eq!(
        out.board
            .graph
            .node(node)
            .expect("ノードがある")
            .service
            .variant,
        "c5.large"
    );
    assert!(
        !out.build
            .not_placed
            .iter()
            .any(|u| u.logical_id == logical("Batch1")),
        "置いたのに「置かなかった」に残っている"
    );
    // 「シムの盤面には出ていません」と言い続けない（報告も同じ1本を読む）
    assert!(
        !out.reservations
            .lines()
            .iter()
            .any(|line| line.contains("Batch1")),
        "建物が出たのに診断が残っている: {:?}",
        out.reservations.lines()
    );
}

/// 配置の判断と当て直しが同じ答えを出す（docs/25 §2 決定A）。
///
/// 片方だけが上書きを読んでいると、取り込みで置いた建物が次の当て直しで導出へ引き戻される
/// （型が戻る・報告が復活する）。
#[test]
fn the_reprojection_agrees_with_the_placement() {
    let over = overrides_of(&[("Batch1", "c5.large"), ("Web1", "m5.large")]);
    let out = import(MIXED, &over);
    let mut graph = out.board.graph.clone();
    let report = apply_document_to_board(
        &out.document,
        &catalog(),
        &out.board.bindings,
        &over,
        &mut graph,
    );
    for (id, want) in [("Batch1", "c5.large"), ("Web1", "m5.large")] {
        let node = out
            .board
            .bindings
            .owner_of(&logical(id))
            .expect("盤面に在る");
        assert_eq!(
            graph.node(node).expect("ノードがある").service.variant,
            want,
            "{id} が当て直しで導出へ引き戻された"
        );
    }
    assert!(report.is_empty(), "決まっているのに報告が出た: {report:?}");
}

/// 上書きを外せば導出へ戻る——盤面は保持したまま、黙らずに報告する。
///
/// `p4d.24xlarge` は導出では決まらないので、外した後の建物はその場に残って
/// 「シムは c5.large で動かしています」と言う（docs/22 §4.2）。
#[test]
fn dropping_the_override_falls_back_to_the_derivation_without_going_quiet() {
    let over = overrides_of(&[("Batch1", "c5.large")]);
    let out = import(MIXED, &over);
    let node = out
        .board
        .bindings
        .owner_of(&logical("Batch1"))
        .expect("上書きで盤面に出る");
    let mut graph = out.board.graph.clone();
    let report = apply_document_to_board(
        &out.document,
        &catalog(),
        &out.board.bindings,
        &SimOverrides::default(),
        &mut graph,
    );
    assert_eq!(
        graph.node(node).expect("ノードがある").service.variant,
        "c5.large",
        "決まらないのに既定の型へ倒している（盤面を保持していない）"
    );
    assert!(
        report.lines().iter().any(|l| l.contains("Batch1")),
        "決まらなくなったのに黙っている: {:?}",
        report.lines()
    );
}

/// 解決できない上書きは黙って捨てない（docs/25 §2）。
///
/// カタログに無い型を宣言されたら、盤面は導出のままにしたうえで使えなかった字面を持ち帰る。
/// 宣言そのものは対応表に残る——静かに消すと「上書きしたのに効かない」が原因不明になる。
#[test]
fn an_override_that_the_catalog_does_not_have_is_reported_not_dropped() {
    let document = import(MIXED, &SimOverrides::default()).document;
    let bogus = overrides_of(&[("Web1", "x9.enormous"), ("Batch1", "x9.enormous")]);

    let web = effective_variant(&planned(&document, "Web1"), &bogus, &catalog());
    assert_eq!(web.rejected_override.as_deref(), Some("x9.enormous"));
    assert_eq!(
        decided(&planned(&document, "Web1"), &bogus),
        Some(("t3.micro".to_string(), VariantSource::Derived)),
        "使えない上書きで建物が消えた（導出まで捨てている）"
    );

    // 導出でも決まらない側は、決まらないまま（片方だけ拾わない）
    let batch = effective_variant(&planned(&document, "Batch1"), &bogus, &catalog());
    assert_eq!(batch.rejected_override.as_deref(), Some("x9.enormous"));
    assert_eq!(decided(&planned(&document, "Batch1"), &bogus), None);

    // 宣言は残る（掃除するのは撤去と置き換え取り込みだけ）
    assert_eq!(bogus.variant_of(&logical("Web1")), Some("x9.enormous"));
}

// =============================================================================
// 本命2: CFn書き出しに漏れない
// =============================================================================

/// 上書きしても書き出しは `p4d.24xlarge` のまま（docs/25 §3）。
///
/// 上書きから `InstanceType` を逆生成すると、利用者が書いていない CFn 値がテンプレートに生える
/// （docs/22 §4.2 規則2）。器を分けてあることの値の側の証明。
#[test]
fn an_override_never_reaches_the_exported_template() {
    let over = overrides_of(&[("Batch1", "c5.large"), ("Web1", "m5.large")]);
    let out = import(MIXED, &over);
    let exported = export_cfn_template(
        &out.document,
        ExportSource::GameState(&out.board.bindings),
        &ImportReport::default(),
    )
    .expect("書き出せる");
    assert!(
        exported.json.contains("p4d.24xlarge"),
        "書き出しから正本の値が消えた: {}",
        exported.json
    );
    assert!(
        exported.json.contains("t3.micro"),
        "書き出しから正本の値が消えた: {}",
        exported.json
    );
    for leaked in ["c5.large", "m5.large"] {
        assert!(
            !exported.json.contains(leaked),
            "シムの上書き（{leaked}）が書き出しに漏れた: {}",
            exported.json
        );
    }
}

// =============================================================================
// 本命3: 保存の往復
// =============================================================================

/// 上書きと入口が往復で保たれる（docs/25 §3・§4）。
///
/// どちらも復元で作り直せない——盤面の `variant` は正本から導き直せるが、
/// こちらは人が宣言した意図そのもの。
#[test]
fn the_overrides_and_the_traffic_survive_a_round_trip() {
    let over = overrides_of(&[("Batch1", "c5.large")]);
    let out = import(MIXED, &over);
    let document = out.document.clone();
    let mut city = CityGraph::default();
    let bindings = city.apply_board(out.board);
    let node = bindings.owner_of(&logical("Web1")).expect("盤面に在る");
    let at = city
        .graph
        .nodes()
        .iter()
        .position(|n| n.id == node)
        .expect("並びに在る");
    city.graph
        .set_traffic(node, Some(TrafficSource { rps: 12.5 }));

    let save = capture(
        &city,
        Some(&document),
        &bindings,
        &Default::default(),
        &[],
        &[],
        1,
        &over,
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");
    let back = restore(&save).expect("復元できる");

    assert_eq!(back.overrides, over, "上書きが往復で失われた");
    assert_eq!(
        back.city.graph.nodes()[at].traffic,
        Some(TrafficSource { rps: 12.5 }),
        "入口が往復で失われた"
    );
    // 1ノードに1件——ほかのノードへは付かない
    assert_eq!(
        back.city
            .graph
            .nodes()
            .iter()
            .filter(|n| n.traffic.is_some())
            .count(),
        1
    );
}

/// 解決できない上書きも往復で残る（docs/25 §2・段1の完了条件）。
///
/// 上の往復試験は `c5.large`（カタログに在る）なので、解決できたものしか見ていない。
/// 捨てられやすいのは解決できないほう——保存のときに落とす実装も、復元のときに導出へ倒す
/// 実装も書ける。カタログに無い字面が保存をまたいでそのまま残ることを固定する。
#[test]
fn an_override_the_catalog_does_not_have_survives_a_round_trip() {
    let bogus = overrides_of(&[("Web1", "x9.enormous")]);
    // 取り込みは空の上書きで通す（使えない上書きで盤面が消えないことは
    // `an_override_that_the_catalog_does_not_have_is_reported_not_dropped` が見る）。
    // ここで見たいのは保存の往復だけ
    let out = import(MIXED, &SimOverrides::default());
    let document = out.document.clone();
    let mut city = CityGraph::default();
    let bindings = city.apply_board(out.board);

    let save = capture(
        &city,
        Some(&document),
        &bindings,
        &Default::default(),
        &[],
        &[],
        1,
        &bogus,
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる（使えない上書きは保存を止める理由にならない）");
    let back = restore(&save).expect("復元できる");

    assert_eq!(
        back.overrides.variant_of(&logical("Web1")),
        Some("x9.enormous"),
        "解決できない上書きが往復で消えた（宣言を静かに捨てている）"
    );
    // 導出へ倒していない——盤面の型は正本由来のままで、上書きは上書きのまま残る
    assert_eq!(
        back.overrides, bogus,
        "復元が上書きを作り直している（解決できたものだけ残す等）"
    );
}

/// ファイル形式としても往復する（RON の往復）。
#[test]
fn the_file_format_carries_the_new_inputs() {
    let over = overrides_of(&[("Web1", "m5.large")]);
    let out = import(MIXED, &over);
    let mut city = CityGraph::default();
    let bindings = city.apply_board(out.board);
    let node = bindings.owner_of(&logical("Web1")).expect("盤面に在る");
    city.graph
        .set_traffic(node, Some(TrafficSource { rps: 3.0 }));
    let save = capture(
        &city,
        Some(&out.document),
        &bindings,
        &Default::default(),
        &[],
        &[],
        1,
        &over,
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");

    let text =
        ron::ser::to_string_pretty(&save, ron::ser::PrettyConfig::default()).expect("RONにできる");
    let (back, _) = read_save(&text).expect("読み直せる");
    assert_eq!(back, save, "ファイルを通すと中身が変わる");
}

/// `serde` がどこまで弾けるか（docs/25 §3・§8.3）。
///
/// 上書き（`Option` ではない）は欠けると読めない——`#[serde(default)]` を付けるとここが通り、
/// 上書きを持たない保存が黙って混ざる。一方で入口（`Option`）は serde だけでは必須にできない
/// ので、古い保存を弾く正本は版の検査である。両方をここで固定する。
#[test]
fn a_save_without_the_new_fields_is_not_quietly_accepted() {
    // 版はいまのものなのに、上書きの節が無い
    let text = format!("(version: {SANDBOX_SAVE_VERSION}, nodes: [], edges: [])");
    assert!(
        matches!(read_save(&text), Err(LoadError::Unreadable { .. })),
        "上書きを持たない保存が読めてしまった"
    );
    // ノードの入口（`traffic`）は serde だけでは必須にできない——RON は欠けた `Option` の欄を
    // `None` として読むので、`#[serde(default)]` が無くても通る。古い保存を弾く正本は版の検査で、
    // ここで固定するのはその事実——`Option` のフィールドを足した人が「必須にしたつもり」で
    // 版を上げ忘れると、黙って混ざる
    let text = format!(
        "(version: {SANDBOX_SAVE_VERSION}, overrides: (variants: {{}}), \
         nodes: [(service: \"s3\", variant: \"standard\", cell: (0, 0))], edges: [])"
    );
    assert!(
        read_save(&text).is_ok(),
        "RONの `Option` の扱いが変わった——版の検査だけに頼らず、\
         欠けた欄で弾けるようになったなら、この番人と docs/25 の注記を直すこと"
    );
}

/// 版が違う保存は「壊れている」ではなく「版が違う」と言う（2026-08-06決定）。
///
/// 人がすべきことが違う——壊れているなら諦める話だが、版違いは「このビルドでは読めない」と分かる話。
#[test]
fn a_save_from_another_version_says_so_instead_of_calling_it_broken() {
    for found in [SANDBOX_SAVE_VERSION - 1, SANDBOX_SAVE_VERSION + 1] {
        let text = format!("(version: {found}, nodes: [], edges: [])");
        let err = read_save(&text).expect_err("読めてはいけない");
        assert!(
            matches!(err, LoadError::WrongVersion { found: f } if f == found),
            "{err:?}"
        );
        assert!(err.to_string().contains("版が違います"), "{err}");
    }
}

// =============================================================================
// 本命4: 掃除（撤去・置き換え・併合）
// =============================================================================

/// 撤去で上書きも消える（docs/25 §3）。
///
/// 残すと、同じ名前で作り直した別のリソースに古い宣言が黙って効く。
#[test]
fn a_removal_forgets_the_override() {
    let mut over = overrides_of(&[("Web1", "m5.large"), ("Batch1", "c5.large")]);
    let out = import(MIXED, &over);
    let mut document = Some(out.document);
    let mut city = CityGraph::default();
    let mut bindings = city.apply_board(out.board);
    let node = bindings.owner_of(&logical("Web1")).expect("盤面に在る");

    game_app::iac::author::remove(&mut city, &mut document, &mut bindings, &mut over, node);

    assert_eq!(
        over.variant_of(&logical("Web1")),
        None,
        "撤去しても宣言が残る"
    );
    // 撤去していないぶんは残る（まとめて消さない）
    assert_eq!(over.variant_of(&logical("Batch1")), Some("c5.large"));
}

/// 置き換え取り込みで消え、併合では残る（docs/25 §3）。
///
/// 文書ごと差し替われば、同じ `LogicalId` でも別のリソースである。
/// 足しただけなら、それまでのリソースはそのまま同じもの。
#[test]
fn a_replacing_import_forgets_the_overrides_but_a_merge_keeps_them() {
    assert!(
        overrides_after_second_import(false).is_empty(),
        "置き換えたのに前の文書の宣言が残っている"
    );
    let kept = overrides_after_second_import(true);
    assert_eq!(
        kept.variant_of(&logical("Web1")),
        Some("m5.large"),
        "足しただけなのに宣言が消えた"
    );
}

/// いま何本目をどう当てるか（試験用）。
#[derive(Resource)]
struct Merging(bool);

/// 併合かどうかだけを変えて、本番の `apply` を通す。
///
/// 擬似のシステムを書かない——本番が掃除をやめても気付けなくなる（`tests/play_state_reset.rs` と同じ理由）。
fn overrides_after_second_import(merging: bool) -> SimOverrides {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<CityGraph>()
        .init_resource::<IaCState>()
        .init_resource::<game_app::play::placement::SelectedNode>()
        .init_resource::<game_app::play::placement::DragState>()
        .init_resource::<game_app::play::rendering::board_view::BoardProjection>()
        .init_resource::<game_app::play::placement::SelectedService>()
        .init_resource::<game_app::play::input::wiring::LinkDrag>()
        .init_resource::<game_app::play::input::wiring::SelectedEdge>()
        .init_resource::<game_app::play::input::wiring::LinkHint>()
        .init_resource::<SimOverrides>()
        .insert_resource(Merging(merging))
        .add_systems(Update, apply_two_imports);
    app.update();
    app.world().resource::<SimOverrides>().clone()
}

/// 1本目を当て、上書きを宣言してから2本目を置き換え／併合で当てる（本番の `apply`）。
///
/// 宣言の後に射影を通すのが要点——本番でも上書きの確定は「正本が動いた」と同じ射影1本を通る
/// （docs/25 §2）。通さないと盤面だけ古い型のまま残り、次の併合が
/// `ExistingBindingDiffersFromPlan` で止まる。
fn apply_two_imports(
    mut city: ResMut<CityGraph>,
    mut state: ResMut<IaCState>,
    mut overrides: ResMut<SimOverrides>,
    _selection: game_app::play::BoardSelection,
    merging: Res<Merging>,
) {
    let first = import(MIXED, &overrides);
    game_app::play::project::apply_import(&mut state, &mut city, &mut overrides, Ok(first), None);
    // ここで宣言する（1本目より前だと、置き換えの掃除で消えるのが正しい）
    overrides.set_variant(logical("Web1"), "m5.large");
    let document = state.document.clone().expect("1本目が入っている");
    let report = apply_document_to_board(
        &document,
        &catalog(),
        &state.bindings,
        &overrides,
        &mut city.graph,
    );
    state.reservations = report;

    // 本番と同じ形で足す（`ui::windows::import::run_import` が組む `Board` と同じ）
    let board = game_app::board::Board {
        graph: city.graph.clone(),
        positions: city.pos.iter().map(|(k, v)| (*k, *v)).collect(),
        bindings: state.bindings.clone(),
    };
    let existing = if merging.0 {
        Existing::MergeInto {
            document: &document,
            board: &board,
            losses: &state.losses,
        }
    } else {
        Existing::Replace
    };
    let second = import_template(ANOTHER, &catalog(), BOARD, None, existing, &overrides)
        .expect("2本目も取り込める");
    game_app::play::project::apply_import(&mut state, &mut city, &mut overrides, Ok(second), None);
}
