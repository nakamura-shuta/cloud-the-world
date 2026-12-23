//! 1種1件のときだけ階層を畳む（docs/18 §5.9）。
//!
//! 素の Lambda を型と論理IDで2回開かせないために畳むが、§5.6 の「型で畳まない」は覆さない——
//! 衝突が起こりうる構成（同じ型が2件・型が2種以上）では階層がそのまま現れる。
//!
//! 判定は「対応するCFnリソースの集合」であって、表示する行の数ではない。既定の絞り込み
//! （§5.7）で行が0になった型もリソースとしては在り、行数で見ると誤って畳む
//! （[`the_decision_is_the_resource_set_not_the_visible_rows`] が固定する）。

use game_app::iac::author::place;
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::ui::inspector::{self, DetailLayout, DetailScope};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::{IaCProperties, IaCResource, LogicalIdAllocator};
use sim_core::catalog::ServiceRef;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn props_of(resources: &[(&str, &str, PropertyBag)]) -> IaCProperties {
    let mut props = IaCProperties::new();
    for (logical, cfn_type, bag) in resources {
        props
            .insert(
                id(logical),
                IaCResource::with_properties(*cfn_type, bag.clone()),
            )
            .unwrap();
    }
    props
}

/// ゲーム内でパレットから置いた状態を作る（docs/20 の入口をそのまま通る）。
///
/// 手で `IaCDocument` を組むと本番と違う正本を作れてしまう——受入1は「置いた直後が
/// どう見えるか」なので、入口を通すこと自体が前提。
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

fn group_of<'a>(
    groups: &'a [inspector::ResourceGroup],
    short_name: &str,
) -> &'a inspector::ResourceGroup {
    groups
        .iter()
        .find(|g| g.short_name == short_name)
        .unwrap_or_else(|| panic!("{short_name} のまとまりが無い"))
}

// =============================================================================
// 受入1・2: 1種1件なら畳む／畳んでも論理IDは消えない
// =============================================================================

/// 素の Lambda は `Function` が1件だけ——型も論理IDも折りたたまないで、
/// プロパティが `Properties` の直下に並ぶ。
#[test]
fn a_lambda_with_a_single_resource_is_flattened() {
    let (state, node) = placed_in_game("lambda", "mem-128");
    let view = state.view_for(node);

    let layout = inspector::detail_layout(view.props, view.bound);
    assert_eq!(
        layout,
        DetailLayout::Flat(id("Function1")),
        "1種1件なのに畳んでいない"
    );

    // 畳む対象は `Function` のまとまりだけで、その直下が既定の8行（§5.7 受入1）
    let shown = inspector::visible(
        inspector::iac_details("lambda", view.props, view.bound),
        DetailScope::Relevant,
    );
    let function = group_of(&shown, "Function");
    assert!(
        layout.flattens(function),
        "実体のあるまとまりを畳んでいない"
    );
    let rows: Vec<&str> = function
        .instances
        .iter()
        .flat_map(|i| i.rows.iter())
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(
        rows,
        [
            "Architectures",
            "EphemeralStorage",
            "MemorySize",
            "ReservedConcurrentExecutions",
            // docs/55 §8.2 段2 で `Role` を ✅ へ上げて加わった
            "Role",
            "Tags",
            "Timeout",
            "VpcConfig",
        ],
        "畳んだ直下に並ぶ行が §5.7 の8行と違う"
    );
}

/// 論理IDが消えない（畳んでも併記される）。
///
/// 「畳むかどうか」だけを真偽で返すとここが落ちる——
/// 画面は `LogicalId` を出せず、書き出したテンプレートとの対応が読めなくなる。
#[test]
fn the_logical_id_survives_the_flattening() {
    let (state, node) = placed_in_game("lambda", "mem-128");
    let view = state.view_for(node);
    let layout = inspector::detail_layout(view.props, view.bound);

    assert_eq!(
        layout.flattened(),
        Some(&id("Function1")),
        "畳んだのに論理IDを持っていない"
    );
    // 正本に在るIDそのもの——画面が別名を作っていない（docs/18 §3.4）
    assert!(view.props.contains(layout.flattened().unwrap()));

    // 畳まないときは併記する相手が無い
    assert_eq!(DetailLayout::Nested.flattened(), None);
}

// =============================================================================
// 受入3: 同じ型が2件なら畳まない（混ざらない）
// =============================================================================

/// ALB の Listener が2つ。畳むと `Port = 80` と `Port = 443` が同じ名前で並び、
/// どちらがどの Listener か言えなくなる。
#[test]
fn two_listeners_of_the_same_type_keep_the_hierarchy() {
    let props = props_of(&[
        (
            "LoadBalancer1",
            "AWS::ElasticLoadBalancingV2::LoadBalancer",
            bag(&[("Name", CfnValue::Str("front".into()))]),
        ),
        (
            "Listener2",
            "AWS::ElasticLoadBalancingV2::Listener",
            bag(&[("Port", CfnValue::num("80").unwrap())]),
        ),
        (
            "Listener3",
            "AWS::ElasticLoadBalancingV2::Listener",
            bag(&[("Port", CfnValue::num("443").unwrap())]),
        ),
    ]);
    let bound = [id("LoadBalancer1"), id("Listener2"), id("Listener3")];

    let layout = inspector::detail_layout(&props, &bound);
    assert_eq!(layout, DetailLayout::Nested, "同じ型が2件あるのに畳んだ");

    // 型が1種類でも実体が2件なら畳まない——2つの条件は別（docs/18 §5.9）。
    // LoadBalancer を外して `Listener` だけにしても、畳めば同じ衝突が起きる
    assert_eq!(
        inspector::detail_layout(&props, &[id("Listener2"), id("Listener3")]),
        DetailLayout::Nested,
        "型が1種類なら実体が2件でも畳む、になっている"
    );

    let groups = inspector::visible(
        inspector::iac_details("alb", &props, &bound),
        DetailScope::Relevant,
    );
    let listener = group_of(&groups, "Listener");
    assert!(!layout.flattens(listener), "Listener のまとまりを畳んだ");

    // どちらの `Port` がどの Listener のものか、行の中身で言えること
    let ports: Vec<(&str, &str)> = listener
        .instances
        .iter()
        .map(|i| {
            let logical = i.logical_id.as_ref().expect("実体が在る").as_str();
            let port = i
                .rows
                .iter()
                .find(|r| r.name == "Port")
                .and_then(|r| r.value.as_deref())
                .expect("Port の値");
            (logical, port)
        })
        .collect();
    assert_eq!(
        ports,
        [("Listener2", "80"), ("Listener3", "443")],
        "Listener の値が混ざっている"
    );
    // 畳んだら `Port` という同じ名前の行が2つ並ぶ——それがここで防いでいる形
    assert_eq!(
        listener
            .instances
            .iter()
            .flat_map(|i| i.rows.iter())
            .filter(|r| r.name == "Port")
            .count(),
        2
    );
}

// =============================================================================
// 受入4: 型が2種以上なら畳まない
// =============================================================================

/// Lambda に `Alias` / `Version` まで取り込んだ構成。
/// 1件ずつでも型が3種なので、畳むとどの型のプロパティか消える。
#[test]
fn several_types_keep_the_hierarchy_even_with_one_instance_each() {
    let props = props_of(&[
        (
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("MemorySize", CfnValue::num("512").unwrap())]),
        ),
        (
            "Alias1",
            "AWS::Lambda::Alias",
            bag(&[
                ("Name", CfnValue::Str("live".into())),
                ("FunctionName", CfnValue::reference("Fn1").unwrap()),
            ]),
        ),
        (
            "Version1",
            "AWS::Lambda::Version",
            bag(&[("FunctionName", CfnValue::reference("Fn1").unwrap())]),
        ),
    ]);
    // 結ぶのは主リソースだけ——`Alias1` / `Version1` は参照から辿る（docs/17 §9-1）
    let bound = [id("Fn1")];

    assert_eq!(
        inspector::detail_layout(&props, &bound),
        DetailLayout::Nested,
        "型が3種あるのに畳んだ"
    );

    // 前提: 3種とも実体として出ている（辿れていなければこの試験は無意味）
    let groups = inspector::iac_details("lambda", &props, &bound);
    for short in ["Function", "Alias", "Version"] {
        assert!(
            group_of(&groups, short)
                .instances
                .iter()
                .any(|i| i.logical_id.is_some()),
            "{short} の実体が辿れていない"
        );
    }
}

// =============================================================================
// 受入5: 判定はリソースの集合（行数ではない）
// =============================================================================

/// リソースは2件・既定表示に出る実体は1つという構成。
///
/// 台帳に無い型（Lambda のロググループ）はプロパティを持たなければ行が0になり、既定の
/// 絞り込みがまとまりごと落とす（§5.7）。行数で畳むかを決める実装はここで落ちる
/// （同じ壊れ方が ALB では Listener を混ぜる）。
#[test]
fn the_decision_is_the_resource_set_not_the_visible_rows() {
    let props = props_of(&[
        (
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("MemorySize", CfnValue::num("512").unwrap())]),
        ),
        // 台帳に無い型・プロパティ無し——既定表示では1行も出ない
        ("LogGroup1", "AWS::Logs::LogGroup", PropertyBag::new()),
    ]);
    let bound = [id("Fn1"), id("LogGroup1")];

    // 前提①: 既定の絞り込みを通すと、実体は1つしか残らない
    let shown = inspector::visible(
        inspector::iac_details("lambda", &props, &bound),
        DetailScope::Relevant,
    );
    let instances: Vec<&LogicalId> = shown
        .iter()
        .flat_map(|g| g.instances.iter())
        .filter_map(|i| i.logical_id.as_ref())
        .collect();
    assert_eq!(
        instances,
        [&id("Fn1")],
        "この試験の前提（行が0の型が絞り込みで落ちる）が崩れた"
    );

    // 前提②: リソースとしては2件在る（正本からも、組み立てた全件からも見える）
    let all = inspector::iac_details("lambda", &props, &bound);
    let live: Vec<&LogicalId> = all
        .iter()
        .flat_map(|g| g.instances.iter())
        .filter_map(|i| i.logical_id.as_ref())
        .collect();
    assert_eq!(live, [&id("Fn1"), &id("LogGroup1")]);

    // それでも畳まない
    assert_eq!(
        inspector::detail_layout(&props, &bound),
        DetailLayout::Nested,
        "表示行の数で畳むかを決めている（リソースは2件在る）"
    );
}

// =============================================================================
// 畳む対象は「実体を含むまとまり」だけ
// =============================================================================

/// 全件表示では、実体の無い `Alias` / `Version` の定義も並ぶ（§5.7 受入6）。
/// 畳むのは実体のあるまとまりだけ——定義だけのまとまりまで畳むと、
/// どの型の定義だったのかが消える。
#[test]
fn only_the_group_that_holds_the_single_resource_is_flattened() {
    let (state, node) = placed_in_game("lambda", "mem-128");
    let view = state.view_for(node);
    let layout = inspector::detail_layout(view.props, view.bound);
    let all = inspector::visible(
        inspector::iac_details("lambda", view.props, view.bound),
        DetailScope::All,
    );

    let flattened: Vec<&str> = all
        .iter()
        .filter(|g| layout.flattens(g))
        .map(|g| g.short_name.as_str())
        .collect();
    assert_eq!(
        flattened,
        ["Function"],
        "畳む対象が実体のあるまとまりでない"
    );
    // 定義だけのまとまりは残る（見出しが無いと型が読めない）
    assert!(!layout.flattens(group_of(&all, "Alias")));
    assert!(!layout.flattens(group_of(&all, "Version")));
}

/// 何も取り込んでいないノード（実体が0件）は畳まない。
///
/// 畳む相手の論理IDが無いので、併記もできない。
#[test]
fn a_node_without_any_resource_is_not_flattened() {
    let props = IaCProperties::new();
    assert_eq!(
        inspector::detail_layout(&props, &[]),
        DetailLayout::Nested,
        "実体が0件なのに畳んだ"
    );
    // 対応表が指す先が正本に無いときも実体は無い（docs/18 §3.4 `DanglingBinding`）
    assert_eq!(
        inspector::detail_layout(&props, &[id("Ghost1")]),
        DetailLayout::Nested,
        "正本に無いIDを実体として数えた"
    );
}
