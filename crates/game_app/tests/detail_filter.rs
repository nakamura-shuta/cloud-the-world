//! IaC DETAILS の既定の絞り込み（docs/18 §5.7 の受入条件1〜7）。
//!
//! 既定表示を「このノードで値を見られる／いま設定できる項目」へ絞る
//! （Lambda を置くとプロパティが多すぎて分かりづらい、が出発点）。
//! 見るのは画面が受け取るデータ（`inspector` の純関数の戻り）で、egui は通さない。

use game_app::iac::author::place;
use game_app::iac::export::{ExportSource, export_cfn_template};
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::ui::inspector::{self, Badge, DetailScope};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::{IaCDocument, IaCProperties, IaCResource, ImportSource, LogicalIdAllocator};
use sim_core::catalog::ServiceRef;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// ゲーム内でパレットから置いた状態を作る（docs/20 の入口をそのまま通る）。
///
/// 手で `IaCDocument` を組むと `ImportSource` も `Properties` の有無も本番と違うものを
/// 作れてしまう——受入1・4はどちらもそこに懸かっている。
fn placed_in_game(service: &str, variant: &str) -> (IaCState, sim_core::NodeId) {
    let mut city = CityGraph::default();
    let mut state = IaCState::default();
    let mut allocator = LogicalIdAllocator::new();
    let placed = place(
        &mut city,
        &mut state.document,
        &mut state.bindings,
        &mut allocator,
        ServiceRef::new(service, variant),
        (0, 0),
        None,
        // 選ばない経路（docs/33 段3）——正本に何も書かれない
        game_app::iac::author::Into::Nowhere,
        &Default::default(),
    )
    .expect("置ける");
    state.allocator = allocator;
    (state, placed.node)
}

/// 取り込んだ構成（`ImportSource::CfnTemplate`）を手で組む。
fn imported(resources: &[(&str, &str, PropertyBag)]) -> IaCState {
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    for (logical, cfn_type, bag) in resources {
        doc.resources
            .insert(
                id(logical),
                IaCResource::with_properties(*cfn_type, bag.clone()),
            )
            .unwrap();
    }
    let mut state = IaCState::default();
    state
        .bindings
        .bind(sim_core::NodeId(0), vec![id(resources[0].0)])
        .unwrap();
    state.document = Some(doc);
    state
}

fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

/// 本番と同じ組み立て（`IaCState::view_for`）を通す——`resources()` を直に呼ぶと、
/// 本番の組み立てが壊れても落ちない。
fn groups(
    state: &IaCState,
    service: &str,
    node: sim_core::NodeId,
    scope: DetailScope,
) -> Vec<inspector::ResourceGroup> {
    let view = state.view_for(node);
    inspector::visible(
        inspector::iac_details(service, view.props, view.bound),
        scope,
    )
}

fn row_names(groups: &[inspector::ResourceGroup]) -> Vec<String> {
    groups
        .iter()
        .flat_map(|g| g.instances.iter())
        .flat_map(|i| i.rows.iter())
        .map(|r| r.name.clone())
        .collect()
}

// =============================================================================
// 受入1: ゲーム内で置いた Lambda はちょうど8行
// =============================================================================

/// 上限（`<=`）で書かない——紐付き先の無い `Alias` / `Version` の行が復活しても通る。
/// 台帳の昇格で8が変わるなら、その変更と同じコミットでこの数を直す
/// （docs/22 の `EXPECTED_ROWS` と同じ扱い。緩めるのは誤り）。
#[test]
fn an_in_game_lambda_shows_exactly_eight_rows_by_default() {
    let (state, node) = placed_in_game("lambda", "mem-128");

    // `createOnly` でも止めないので、配置前後で行は変わらない（docs/54 §11）
    {
        let shown = groups(&state, "lambda", node, DetailScope::Relevant);
        assert_eq!(
            row_names(&shown),
            [
                // 編集可。未設定でも隠さない（隠すと入口が消える）
                "Architectures",
                "EphemeralStorage",
                "MemorySize",
                "ReservedConcurrentExecutions",
                // `required` なので出す——隠すと「このままではデプロイできない」が
                // 既定から見えない（docs/55 §8.2 段2）
                "Role",
                "Tags",
                "Timeout",
                "VpcConfig",
            ],
            "既定表示が8行でない"
        );
        // 出るのは `Function` だけ——`Alias` / `Version` は見出しごと出さない
        assert_eq!(
            shown
                .iter()
                .map(|g| g.short_name.as_str())
                .collect::<Vec<_>>(),
            ["Function"]
        );
    }
}

/// 受入2: 未設定の `MemorySize` / `Timeout` が隠れない。
///
/// 「値が無い行を隠す」だけだと、設定したい人の入口が消える。配置は正本に何も書かない
/// （docs/20 §2）ので、`MemorySize` の行が消えると置いた Lambda のメモリを変える手段が無くなる。
#[test]
fn the_unset_modeled_properties_are_still_offered() {
    let (state, node) = placed_in_game("lambda", "mem-128");
    let shown = groups(&state, "lambda", node, DetailScope::Relevant);
    let rows: Vec<&inspector::PropertyRow> = shown
        .iter()
        .flat_map(|g| g.instances.iter())
        .flat_map(|i| i.rows.iter())
        .collect();

    for name in ["Timeout", "Architectures", "MemorySize"] {
        let row = rows
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("{name} が既定表示から消えた"));
        // 置いた直後は誰も値を選んでいない（docs/20 §2.1）
        assert_eq!(row.value, None, "{name} を置いただけで値が入っている");
        assert!(row.editable_now, "{name} を設定できない");
    }
}

// =============================================================================
// 受入3: 📦 は値があるときだけ出て、編集できない
// =============================================================================

#[test]
fn a_held_only_row_shows_up_only_when_it_has_a_value() {
    let with_value = imported(&[(
        "Fn1",
        "AWS::Lambda::Function",
        bag(&[("Runtime", CfnValue::Str("python3.12".into()))]),
    )]);
    let shown = groups(
        &with_value,
        "lambda",
        sim_core::NodeId(0),
        DetailScope::Relevant,
    );
    let runtime = shown
        .iter()
        .flat_map(|g| g.instances.iter())
        .flat_map(|i| i.rows.iter())
        .find(|r| r.name == "Runtime")
        .expect("値のある 📦 が既定表示から消えた");
    // 📦 の印は付けない——値が出ていることと、編集できないことの2つで読める
    assert!(!runtime.badges.contains(&Badge::HeldOnly));
    assert_eq!(runtime.value.as_deref(), Some("python3.12"));
    // 見せるが触らせない（docs/18 §5.5.1）
    assert!(!runtime.editable_now, "📦 を編集できることにしている");

    // 値が無ければ既定には出ない（編集もできないので、出しても入口にならない）
    let (empty, node) = placed_in_game("lambda", "mem-128");
    assert!(
        !row_names(&groups(&empty, "lambda", node, DetailScope::Relevant))
            .contains(&"Runtime".to_string()),
        "値の無い 📦 を既定で出している"
    );
}

// =============================================================================
// 受入4: `required` の警告は取り込んだ構成だけ
// =============================================================================

/// ゲーム内で置いた直後、Lambda の `required` は全部未設定（docs/20 §1.2: 誰も選んでいない
/// 必須プロパティは正本へ書かない）。ここで鳴らすと常に鳴る警告になる。
#[test]
fn an_in_game_placement_does_not_warn_about_missing_required() {
    let (state, node) = placed_in_game("lambda", "mem-128");
    let view = state.view_for(node);
    let all = inspector::iac_details("lambda", view.props, view.bound);

    assert_eq!(view.source, Some(&ImportSource::InGame));
    // 未設定であることは事実——それでも警告しない
    assert!(
        all.iter()
            .flat_map(|g| g.instances.iter())
            .flat_map(|i| i.rows.iter())
            .any(|r| r.name == "Code" && r.value.is_none()),
        "`Code` が未設定である前提が崩れた（docs/20 §1.2）"
    );
    assert_eq!(inspector::missing_required(&all, view.source), Vec::new());
}

/// 人が書いたのに欠けているのは直すべき問題なので、取り込みでは出す。
#[test]
fn an_imported_template_warns_about_the_required_it_lacks() {
    let state = imported(&[(
        "Fn1",
        "AWS::Lambda::Function",
        bag(&[("Role", CfnValue::Str("arn:aws:iam::1:role/r".into()))]),
    )]);
    let view = state.view_for(sim_core::NodeId(0));
    let all = inspector::iac_details("lambda", view.props, view.bound);
    let missing = inspector::missing_required(&all, view.source);

    let names: Vec<&str> = missing.iter().map(|m| m.property.as_str()).collect();
    // 書いてある `Role` は挙げない・欠けている `Code` は挙げる
    assert_eq!(names, ["Code"], "警告の中身が違う");
    assert_eq!(missing[0].logical_id, id("Fn1"));
    assert!(
        missing[0].text().contains("Fn1.Code"),
        "どこの何かが読めない"
    );

    // 紐付いていない `Alias` の required は挙げない——直しようのない警告になる
    assert!(
        missing.iter().all(|m| m.logical_id == id("Fn1")),
        "実体の無い定義まで警告している: {missing:?}"
    );

    // 絞り込みに関わらず出る——`Code` は 📦 なので既定表示には出ていない
    let shown = inspector::visible(
        inspector::iac_details("lambda", view.props, view.bound),
        DetailScope::Relevant,
    );
    assert!(
        !row_names(&shown).contains(&"Code".to_string()),
        "この試験の前提（`Code` が既定で隠れている）が崩れた"
    );
}

// =============================================================================
// 受入5・6: 紐付き先の無い定義
// =============================================================================

#[test]
fn the_definitions_with_nowhere_to_go_are_not_in_the_default_view() {
    let (state, node) = placed_in_game("lambda", "mem-128");
    let shown = groups(&state, "lambda", node, DetailScope::Relevant);
    assert!(
        shown
            .iter()
            .all(|g| g.instances.iter().all(|i| i.logical_id.is_some())),
        "設定先の無い定義が既定に出ている"
    );
}

/// 受入6: 全件へ切り替えると出るが、編集欄は出さず、設定先が無い旨を明示する。
#[test]
fn showing_all_definitions_says_which_ones_have_nowhere_to_go() {
    // 文言の数は台帳定義の数。「このノードに48個の値がある」と読めてはいけない
    assert_eq!(
        inspector::show_all_label("lambda"),
        "すべての定義を表示 (48)"
    );

    let (state, node) = placed_in_game("lambda", "mem-128");
    let all = groups(&state, "lambda", node, DetailScope::All);
    assert_eq!(row_names(&all).len(), 48, "全件が48行でない");

    let mut unbound = 0;
    for inst in all.iter().flat_map(|g| g.instances.iter()) {
        match inst.logical_id {
            // 実体が在る側は従来どおり編集できる（切替で触れなくならない）
            Some(_) => {
                assert_eq!(inst.unbound_note(), None);
                assert!(inst.rows.iter().any(|r| r.editable_now));
            }
            None => {
                unbound += 1;
                // 黙って触れない欄を並べない
                assert!(
                    inst.unbound_note()
                        .is_some_and(|n| n.contains("ありません")),
                    "設定先が無いことを言っていない"
                );
                assert!(
                    inst.rows.iter().all(|r| !r.editable_now),
                    "設定先が無いのに編集欄を出している"
                );
            }
        }
    }
    assert_eq!(unbound, 2, "Alias / Version の2つが定義だけで出る前提");
}

// =============================================================================
// 受入7: 表示の話であって器の話ではない
// =============================================================================

/// 隠れている値は無い——絞り込みが落とすのは「値が無く、いま設定もできない」行だけ。
/// 崩れると「取り込んだのに消えた」に見える。
#[test]
fn a_row_that_has_a_value_is_never_hidden() {
    // 📦・📥（`readOnly`）・未知プロパティ・関連リソースを1つの構成に混ぜる。
    // 結ぶのは主リソース `Fn1` だけで、`Alias1` は参照から辿って出る（docs/17 §9-1）
    let state = imported(&[
        (
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[
                ("Runtime", CfnValue::Str("python3.12".into())),
                ("Arn", CfnValue::Str("arn:aws:lambda:::function:f".into())),
                ("BrandNewProperty", CfnValue::Str("from the future".into())),
                ("FunctionName", CfnValue::Str("f".into())),
            ]),
        ),
        (
            "Alias1",
            "AWS::Lambda::Alias",
            bag(&[
                ("Name", CfnValue::Str("live".into())),
                ("FunctionName", CfnValue::reference("Fn1").unwrap()),
            ]),
        ),
    ]);
    let with_values = |scope| -> Vec<(Option<LogicalId>, String, String)> {
        groups(&state, "lambda", sim_core::NodeId(0), scope)
            .into_iter()
            .flat_map(|g| g.instances)
            .flat_map(|i| {
                let logical = i.logical_id.clone();
                i.rows
                    .into_iter()
                    .filter_map(move |r| r.value.map(|v| (logical.clone(), r.name.clone(), v)))
            })
            .collect()
    };
    let shown = with_values(DetailScope::Relevant);
    assert_eq!(
        shown,
        with_values(DetailScope::All),
        "絞り込みで値のある行が消えた"
    );
    // 前提の確認——📥 も未知も関連リソースの値も入っている
    assert!(shown.iter().any(|(_, n, _)| n == "Arn"));
    assert!(shown.iter().any(|(_, n, _)| n == "BrandNewProperty"));
    assert!(
        shown
            .iter()
            .any(|(l, n, _)| l.as_ref() == Some(&id("Alias1")) && n == "Name")
    );
}

/// 絞り込みも切替も正本を変えない——書き出しの字面まで同じ。
#[test]
fn neither_the_filter_nor_the_toggle_touches_the_document() {
    let state = imported(&[(
        "Fn1",
        "AWS::Lambda::Function",
        bag(&[
            ("Runtime", CfnValue::Str("python3.12".into())),
            ("MemorySize", CfnValue::num("512").unwrap()),
            ("SnapStart", CfnValue::Str("PublishedVersions".into())),
        ]),
    )]);
    let doc = state.document.clone().expect("正本が在る");
    let before = export_cfn_template(&doc, ExportSource::TemplateOnly, &Default::default())
        .expect("書き出せる");

    for scope in [DetailScope::Relevant, DetailScope::All] {
        let _ = groups(&state, "lambda", sim_core::NodeId(0), scope);
    }

    assert_eq!(
        state.document.as_ref(),
        Some(&doc),
        "表示の絞り込みが正本を書き換えた"
    );
    let after = export_cfn_template(
        state.document.as_ref().unwrap(),
        ExportSource::TemplateOnly,
        &Default::default(),
    )
    .expect("書き出せる");
    assert_eq!(after.json, before.json, "隠れていた値が書き出しから落ちた");

    // 絞り込みは効いているのに、書き出しには全部在る
    let shown = row_names(&groups(
        &state,
        "lambda",
        sim_core::NodeId(0),
        DetailScope::Relevant,
    ));
    assert!(
        shown.len() < inspector::definition_count("lambda"),
        "絞り込みが効いていない（{}行）",
        shown.len()
    );
    for key in ["Runtime", "MemorySize", "SnapStart"] {
        assert!(after.json.contains(key), "{key} が書き出しから消えた");
    }
}

// =============================================================================
// 台帳が動いたら気付く
// =============================================================================

/// 件数の文言は台帳定義の数であって、実体の数ではない
/// ——実体で数えると、同じ型が増えるたびに「すべての定義」の数が増える。
#[test]
fn the_count_in_the_label_is_the_number_of_definitions() {
    assert_eq!(inspector::definition_count("lambda"), 48);
    assert_eq!(
        inspector::definition_count("rds"),
        // `AWS::RDS::DBSubnetGroup` の5行を含む。Group は盤面ノードに結ばない
        // （docs/52 §3.1）が、台帳は「サービス→型」で引くので定義は並ぶ（ALB と同じ形）
        104,
        "RDS の行数という前提（docs/18 §5.7）が変わった"
    );
    // 台帳に無いサービスは0——切替そのものを出さない側の判断に使う
    assert_eq!(inspector::definition_count("no-such-service"), 0);
    assert!(
        inspector::visible(
            inspector::iac_details("no-such-service", &IaCProperties::new(), &[]),
            DetailScope::All
        )
        .is_empty()
    );
}
