//! 置いた建物にも正本のリソースを作る（docs/20 §2 の受入条件）。
//!
//! 入口が1本であることと、一括で確定することを固定する。バリアントの対応は
//! `iac_core::plan` の `VARIANT_RULES` が正本で、試験も表を写さず `variant_rules()` から回す。

use game_app::iac::author::{place, remove};
use game_app::play::design::city::CityGraph;
use game_app::play::rendering::board_view::BoardProjection;
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::{IaCDocument, ImportSource, LogicalIdAllocator, NodeBindings};
use sim_core::catalog::{Catalog, ServiceRef};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 何も無いサンドボックスの状態。
struct Sandbox {
    city: CityGraph,
    /// 見せ方は盤面と別（docs/59 §17.4）——`board_view::project` の代わりに試験が手で置く
    proj: BoardProjection,
    document: Option<IaCDocument>,
    bindings: NodeBindings,
    allocator: LogicalIdAllocator,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            city: CityGraph::default(),
            proj: BoardProjection::default(),
            document: None,
            bindings: NodeBindings::new(),
            allocator: LogicalIdAllocator::new(),
        }
    }

    fn place(&mut self, service: &str, variant: &str, cell: (i32, i32)) -> LogicalId {
        self.place_into(service, variant, cell, None)
    }

    /// 人が選んだ Subnet を渡す経路（docs/33 段3）。
    /// 戻り値は `LogicalId`——「置いたのに論理IDが無い」は型で表せない。
    fn place_into(
        &mut self,
        service: &str,
        variant: &str,
        cell: (i32, i32),
        into: Option<&LogicalId>,
    ) -> LogicalId {
        place(
            &mut self.city,
            &mut self.document,
            &mut self.bindings,
            &mut self.allocator,
            ServiceRef::new(service, variant),
            cell,
            None,
            // 試験の入口は「単一 Subnet か、どこにも入れない」。Group の道は別の入口で試す（docs/52）
            into.map(game_app::iac::author::Into::Subnet)
                .unwrap_or(game_app::iac::author::Into::Nowhere),
            &Default::default(),
        )
        .expect("配置に失敗した")
        .logical_id
    }

    /// 人が決めた名前で置く。`place_into` と違って `Result` を返す——断られることが本題。
    fn place_named(
        &mut self,
        service: &str,
        cell: (i32, i32),
        name: &str,
    ) -> Result<LogicalId, game_app::iac::author::AuthorError> {
        let chosen = iac_core::ChosenName::parse(name).expect("試験の名前は形が正しい");
        place(
            &mut self.city,
            &mut self.document,
            &mut self.bindings,
            &mut self.allocator,
            ServiceRef::new(service, "t3.micro"),
            cell,
            None,
            game_app::iac::author::Into::Nowhere,
            &chosen,
        )
        .map(|p| p.logical_id)
    }

    fn property(&self, id: &LogicalId, name: &str) -> Option<&CfnValue> {
        self.document
            .as_ref()?
            .resources
            .get(id)?
            .props()?
            .get(name)
    }
}

// =============================================================================
// 受入1・7ⓐ: 置くと主リソースができる（バリアントは正本へ書かない）
// =============================================================================

/// 配置で作るのは主リソース1件だけ（docs/20 §1.1）。
///
/// ALBを置いても `Listener` / `TargetGroup` は作らない——作ると「そのままデプロイできる」形に
/// 見えるが、器（関連リソースの所有）が無い。
#[test]
fn placing_a_building_creates_exactly_one_primary_resource() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("alb", "default", (0, 0));
    let doc = sandbox.document.as_ref().expect("正本ができている");
    assert_eq!(doc.resources.len(), 1, "主リソース以外まで作っている");
    assert_eq!(
        doc.resources.get(&id).unwrap().cfn_type,
        "AWS::ElasticLoadBalancingV2::LoadBalancer"
    );
    // 対応表も同時にできている（受入8の一部）
    assert_eq!(
        sandbox.bindings.owner_of(&id),
        Some(sandbox.city.graph.nodes()[0].id),
        "盤面ノードと主リソースが結ばれていない"
    );
}

/// 新規配置は正本に何も書かない（docs/20 §2.1・§2.4 受入2）。
///
/// パレットはサービスしか選ばないので、バリアントも誰も選んでいない値（§1.2 の線引きは
/// 「必須かどうか」ではなく「人が選んだか」）。API Gateway も、型は配置後のインスペクタで選ぶ
/// （docs/54 §11）。
///
/// 表を写さず、カタログの全サービス×全バリアントを回す。一部のサービスだけ見ると、
/// 他が書いていても気づけない。
#[test]
fn a_new_placement_writes_no_properties_at_all_not_even_the_variant() {
    let catalog = catalog();
    let rules = iac_core::plan::variant_rules();
    let mut checked = 0;
    for def in &catalog.services {
        let properties = rules
            .iter()
            .find(|(s, _)| *s == def.id)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        for variant in &def.variants {
            let mut sandbox = Sandbox::new();
            let id = sandbox.place(&def.id, &variant.id, (0, 0));
            let resource = sandbox
                .document
                .as_ref()
                .unwrap()
                .resources
                .get(&id)
                .unwrap();
            assert!(
                resource.props().is_none_or(|b| b.is_empty()),
                "{}/{}: 置いただけでプロパティを書いている: {:?}",
                def.id,
                variant.id,
                resource.properties
            );
            // バリアントを決める設定を名指しでも見る——別の理由でキーが増えたとき、
            // 「ついでにバリアントも書く」が紛れ込まないようにする
            for property in &properties {
                assert!(
                    sandbox.property(&id, property).is_none(),
                    "{}/{}: {property} を正本へ書いている（未指定の既定を書き足している）",
                    def.id,
                    variant.id
                );
            }
            checked += 1;
        }
    }
    // 全サービス×全バリアントの数。カタログにバリアントを足したら、同じ変更で直す
    // （切り方の判断: docs/46 段3・docs/51 §4.1・docs/54 §2.2・docs/56 §8・docs/57 §4.3・
    // docs/60 §3.2・docs/68 段3）
    assert_eq!(checked, 32, "全サービス×全バリアントを見ていない");
}

/// 置いた直後は、盤面も正本も「宣言した既定バリアント」で一致する（docs/20 §2.9-2・受入3）。
///
/// パレットが渡すのは既定バリアントで、正本には書かれないので、正本から計画し直すと同じ既定へ
/// 戻る——食い違うと、盤面と書き出したテンプレートが別物になる。
#[test]
fn a_new_placement_and_its_document_agree_on_the_declared_default() {
    let catalog = catalog();
    for def in &catalog.services {
        let default = def.default_variant().id.clone();
        let mut sandbox = Sandbox::new();
        // パレットが渡すもの＝宣言した既定（`tests/palette.rs` が固定している）
        sandbox.place(&def.id, &default, (0, 0));
        assert_eq!(
            sandbox.city.graph.nodes()[0].service.variant,
            default,
            "{}: 盤面が既定で置かれていない",
            def.id
        );
        let doc = sandbox.document.as_ref().unwrap();
        let plan = iac_core::plan_import(&doc.resources, &catalog).expect("計画が立つ");
        match &plan.entries[0].placement {
            iac_core::Placement::Placeable { variant, .. } => assert_eq!(
                variant, &default,
                "{}: 正本から計画し直すと別のバリアントになる（盤面と食い違う）",
                def.id
            ),
            other => panic!("{}: 置いたものが盤面に出ない: {other:?}", def.id),
        }
    }
}

/// 必須プロパティにプレースホルダを入れない（docs/20 §1.2）。
///
/// Lambda の `Code` / `Role` は誰も選んでいない。嘘の値を正本へ入れると実物だと誤解される。
/// `MemorySize` も同じ（線引きは「人が選んだか」・§2.1）。
#[test]
fn required_properties_are_left_unset_rather_than_filled_with_a_placeholder() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("lambda", "mem-128", (0, 0));
    for unchosen in ["Code", "Role", "MemorySize", "Architectures"] {
        assert!(
            sandbox.property(&id, unchosen).is_none(),
            "{unchosen} を誰も選んでいないのに正本へ入れている"
        );
    }
}

/// 旧セーブが持っている明示値を消さない（docs/20 §2.7）。
///
/// 消して回ると CFn 書き出しの字面を勝手に変える（docs/17 §3 違反）。書かないのは
/// これから置くものの話であって、移行ではない。
#[test]
fn an_explicit_property_from_an_older_save_survives_and_still_decides_the_variant() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("lambda", "mem-128", (0, 0));
    let node = sandbox.city.graph.nodes()[0].id;
    // 旧方式で置いた状態を作る——配置時に `MemorySize` が書かれていた
    let doc = sandbox.document.as_mut().unwrap();
    game_app::play::project::edit::apply_to(
        doc,
        &id,
        "MemorySize",
        game_app::play::project::edit::Committed::Set(CfnValue::num("1024").unwrap()),
    );
    sandbox.city.graph.set_variant(node, "mem-1024");

    let save = game_app::persistence::sandbox::capture(
        &sandbox.city,
        sandbox.document.as_ref(),
        &sandbox.bindings,
        &Default::default(),
        &[],
        &[],
        sandbox.allocator.next_serial(),
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");
    let back = game_app::persistence::sandbox::restore(&save).expect("復元できる");

    let restored = back.document.as_ref().expect("正本が戻る");
    assert_eq!(
        restored
            .resources
            .get(&id)
            .and_then(|r| r.props()?.get("MemorySize")),
        Some(&CfnValue::num("1024").unwrap()),
        "復元で明示した値が消えている（正本を勝手に書き換えた）"
    );
    // その値が正本なので、再計画も既定へ倒れない
    let plan = iac_core::plan_import(&restored.resources, &catalog()).expect("計画が立つ");
    match &plan.entries[0].placement {
        iac_core::Placement::Placeable { variant, .. } => {
            assert_eq!(variant, "mem-1024", "明示値ではなく既定を使っている");
        }
        other => panic!("盤面に出ない: {other:?}"),
    }
    assert_eq!(
        back.city.graph.nodes()[0].service.variant,
        "mem-1024",
        "盤面のバリアントが既定へ戻っている"
    );
}

// =============================================================================
// 受入3: 採番は前へしか進まない
// =============================================================================

/// 削除したIDを再利用しない（docs/17 §9.2）。
#[test]
fn logical_ids_are_never_reused_after_a_removal() {
    let mut sandbox = Sandbox::new();
    let first = sandbox.place("sqs", "standard", (0, 0));
    let second = sandbox.place("sqs", "standard", (1, 0));
    assert_ne!(first, second, "同じIDを2度使っている");

    let target = sandbox
        .proj
        .node_at(&sandbox.city, (1, 0))
        .expect("そのマスに建物が無い");
    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        target,
    );
    let third = sandbox.place("sqs", "standard", (1, 0));
    assert_ne!(third, second, "消したIDを再利用している");
    assert_ne!(third, first);
}

/// 取り込んだIDとぶつからない（`taken` を渡している）。
#[test]
fn a_new_resource_does_not_collide_with_an_imported_id() {
    let mut sandbox = Sandbox::new();
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    doc.resources
        .insert(
            LogicalId::parse("Queue1").unwrap(),
            iac_core::IaCResource {
                cfn_type: "AWS::SQS::Queue".into(),
                properties: None,
                depends_on: Default::default(),
                other_attributes: Default::default(),
            },
        )
        .unwrap();
    sandbox.document = Some(doc);
    let id = sandbox.place("sqs", "standard", (0, 0));
    assert_ne!(id.as_str(), "Queue1", "取り込んだIDを上書きしている");
    assert_eq!(sandbox.document.as_ref().unwrap().resources.len(), 2);
}

// =============================================================================
// 受入4: 消すと正本からも消える（参照は掃除しない）
// =============================================================================

#[test]
fn removing_a_building_removes_its_resource_and_binding() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("sqs", "standard", (0, 0));
    let node = sandbox.city.graph.nodes()[0].id;

    let target = sandbox
        .proj
        .node_at(&sandbox.city, (0, 0))
        .expect("そのマスに建物が無い");
    let removed = remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        target,
    );
    assert_eq!(removed, Some(id.clone()));
    assert!(
        !sandbox.document.as_ref().unwrap().resources.contains(&id),
        "正本にリソースが残っている"
    );
    assert_eq!(sandbox.bindings.owner_of(&id), None, "対応表が残っている");
    assert!(
        sandbox.city.graph.node(node).is_none(),
        "盤面に建物が残っている"
    );
}

/// 撤去はシムの上書きも一緒に消す（docs/25 §3）。
///
/// 上書きは `LogicalId` を鍵に持つので、残すと同じ名前で作り直した別のリソースに前の宣言が効く
/// （`author::remove` が `overrides` を引数に取る理由）。
#[test]
fn removing_a_building_also_drops_its_simulation_override() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("ec2", "t3.micro", (0, 0));
    let node = sandbox.city.graph.nodes()[0].id;

    let mut overrides = game_app::sim_overrides::SimOverrides::default();
    overrides.set_variant(id.clone(), "t3.large");
    assert!(!overrides.is_empty(), "前提: 上書きが在る");

    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut overrides,
        node,
    );
    assert!(
        overrides.variant_of(&id).is_none(),
        "⚠️ **撤去したのに上書きが残っている**——\
         同じ名前で作り直した別のリソースに前の宣言が効く"
    );
}

/// 居ないノードを撤去しても、何も変わらない。
///
/// 確認の窓を出している間に取り込みで盤面ごと入れ替わると、答えが返ったときノードはもう居ない。
/// そこで正本や対応表を触ると、関係の無いリソースが消えうる。
#[test]
fn removing_a_node_that_is_gone_changes_nothing() {
    let mut sandbox = Sandbox::new();
    let kept = sandbox.place("sqs", "standard", (0, 0));
    let mut overrides = game_app::sim_overrides::SimOverrides::default();
    overrides.set_variant(kept.clone(), "standard");

    let before_doc = sandbox.document.clone();
    let ghost = sim_core::NodeId(999);
    assert!(
        sandbox.city.graph.node(ghost).is_none(),
        "前提: そのノードは居ない"
    );

    let removed = remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut overrides,
        ghost,
    );
    assert_eq!(removed, None, "⚠️ **居ないノードを消したと言っている**");
    assert_eq!(
        sandbox.document, before_doc,
        "⚠️ **正本が変わっている**——関係の無いリソースを巻き添えにしている"
    );
    assert_eq!(
        sandbox.bindings.owner_of(&kept),
        Some(sandbox.city.graph.nodes()[0].id),
        "⚠️ **対応表が壊れている**"
    );
    assert!(
        overrides.variant_of(&kept).is_some(),
        "⚠️ **関係の無い上書きが消えている**"
    );
    assert_eq!(
        sandbox.city.graph.nodes().len(),
        1,
        "⚠️ **盤面から別の建物が消えている**"
    );
}

/// 撤去した後も保存できること。
///
/// 盤面からノードだけ消えて対応表が残ると、退場時の `capture` が `BindingToMissingNode` で
/// 保存ごと拒む——失うのは撤去した1件ではなく、その回の編集も配線も全部。
#[test]
fn the_state_after_a_removal_can_still_be_saved() {
    let mut sandbox = Sandbox::new();
    sandbox.place("sqs", "standard", (0, 0));
    let doomed = sandbox.place("sqs", "standard", (1, 0));

    let target = sandbox
        .proj
        .node_at(&sandbox.city, (1, 0))
        .expect("そのマスに建物が無い");
    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        target,
    );

    let save = game_app::persistence::sandbox::capture(
        &sandbox.city,
        sandbox.document.as_ref(),
        &sandbox.bindings,
        &Default::default(),
        &[],
        &[],
        sandbox.allocator.next_serial(),
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("撤去した後に保存が拒まれた（この回の編集ごと失われる）");
    assert_eq!(save.nodes.len(), 1, "撤去した建物が保存に残っている");
    assert_eq!(save.bindings.len(), 1, "撤去した対応表が保存に残っている");
    assert!(
        !save
            .document
            .as_ref()
            .expect("正本が在る")
            .resources
            .contains(&doomed),
        "撤去したリソースが保存に残っている"
    );

    // 戻しても同じ——保存だけ通って復元で止まる形にしない
    let back = game_app::persistence::sandbox::restore(&save).expect("復元できる");
    assert_eq!(back.city.graph.nodes().len(), 1, "戻したら建物が増えている");
}

/// 盤面からだけ消すと保存が拒まれる（上の試験が守っているものの実演）。
///
/// `iac::author::remove` を通さない撤去が1つでも在ると、保存が丸ごと落ちる——入口を1本に
/// 保つ理由。インスペクタの「取り外す」が同じ入口を通ることは `tests/hud_apply.rs` の
/// `the_remove_button_asks_then_removes_the_building_and_its_resource` が見る。
#[test]
fn removing_only_from_the_board_makes_the_whole_save_fail() {
    let mut sandbox = Sandbox::new();
    sandbox.place("sqs", "standard", (0, 0));
    let node = sandbox.city.graph.nodes()[0].id;

    // 盤面だけ消す（入口を通らない撤去）
    sandbox.city.remove(&sandbox.proj, (0, 0));

    let err = game_app::persistence::sandbox::capture(
        &sandbox.city,
        sandbox.document.as_ref(),
        &sandbox.bindings,
        &Default::default(),
        &[],
        &[],
        sandbox.allocator.next_serial(),
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect_err("置き去りの対応表があるのに保存できてしまった");
    assert_eq!(
        err,
        game_app::persistence::sandbox::CaptureError::BindingToMissingNode { node },
        "保存が拒まれる理由が変わった（実機の症状と結び付かなくなる）"
    );
}

/// 他からの参照は掃除しない（docs/20 §1.4）。
///
/// 取り込んだテンプレートの中身を、盤面の操作で黙って書き換えない。
/// 宙に浮いた参照は書き出し前検査が報告する。
#[test]
fn removing_a_building_does_not_rewrite_other_resources() {
    let mut sandbox = Sandbox::new();
    let target = sandbox.place("sqs", "standard", (0, 0));
    // 別のリソースがそのIDを指している状態を作る
    let doc = sandbox.document.as_mut().unwrap();
    let referrer = LogicalId::parse("Watcher1").unwrap();
    let mut props = iac_core::cfn::PropertyBag::new();
    props.insert(
        "QueueArn".to_string(),
        CfnValue::reference(target.as_str()).unwrap(),
    );
    doc.resources
        .insert(
            referrer.clone(),
            iac_core::IaCResource {
                cfn_type: "AWS::SQS::Queue".into(),
                properties: Some(props),
                depends_on: Default::default(),
                other_attributes: Default::default(),
            },
        )
        .unwrap();

    let target = sandbox
        .proj
        .node_at(&sandbox.city, (0, 0))
        .expect("そのマスに建物が無い");
    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        target,
    );
    let left = sandbox.document.as_ref().unwrap().resources.get(&referrer);
    assert!(
        left.and_then(|r| r.props())
            .and_then(|b| b.get("QueueArn"))
            .is_some(),
        "参照を勝手に掃除している（正本を黙って書き換えた）"
    );
}

// =============================================================================
// 受入8・9: 一括確定と明示バリアント
// =============================================================================

/// 明示バリアントは既定へ倒れない（§2.9-1）——`t3.small` は既定（`t3.micro`）ではないので、
/// 倒れていればここで落ちる。
#[test]
fn an_explicit_variant_is_not_replaced_by_the_default() {
    let mut sandbox = Sandbox::new();
    sandbox.place("ec2", "t3.small", (0, 0));
    assert_eq!(
        sandbox.city.graph.nodes()[0].service.variant,
        "t3.small",
        "明示したバリアントが既定へ差し替わっている"
    );
}

/// 置けなかったら半分も残らない（docs/20 §1.7）。
/// 主リソースが決まっていないサービスでは、盤面ノードも作らない。
#[test]
fn a_failed_placement_leaves_neither_a_building_nor_a_serial() {
    let mut sandbox = Sandbox::new();
    let failed = place(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut sandbox.allocator,
        // カタログにもRole表にも無いサービス
        ServiceRef::new("quantum-computer", "q1"),
        (0, 0),
        None,
        game_app::iac::author::Into::Nowhere,
        &Default::default(),
    );
    assert!(failed.is_err(), "主リソースが無いのに置けている");
    assert_eq!(sandbox.city.graph.nodes().len(), 0, "建物だけ残っている");
    assert!(sandbox.document.is_none(), "正本だけできている");
    assert!(sandbox.bindings.is_empty(), "対応表だけ残っている");
    assert_eq!(
        sandbox.allocator.next_serial(),
        1,
        "IDだけ進んでいる（次の配置で番号が飛ぶ）"
    );
}

// =============================================================================
// 受入6: 配線は正本に入らない
// =============================================================================

/// 線を繋いでも正本は変わらない（docs/20 §1.5）。
///
/// 辺は実物では関連リソース（`Listener` / `EventSourceMapping`）で表され、§1.1 でそれらを
/// 作らないと決めた以上、書ける先が無い。
#[test]
fn wiring_two_buildings_does_not_touch_the_document() {
    let mut sandbox = Sandbox::new();
    sandbox.place("alb", "default", (0, 0));
    sandbox.place("ec2", "t3.micro", (1, 0));
    let before = sandbox.document.clone();

    let nodes: Vec<_> = sandbox.city.graph.nodes().iter().map(|n| n.id).collect();
    // 置いた直後は繋がっていない（docs/47）ので、繋いでから切る（両方向を見る）
    assert!(
        sandbox.city.graph.connect(nodes[0], nodes[1]),
        "前提: 線が繋がらない"
    );
    assert_eq!(
        sandbox.document, before,
        "線を繋いだら正本が変わった（別SoWで決めるまで入れない）"
    );
    sandbox.city.graph.disconnect(nodes[0], nodes[1]);
    assert_eq!(
        sandbox.document, before,
        "線を切ったら正本が変わった（別SoWで決めるまで入れない）"
    );
}

// =============================================================================
// 受入1・2・5・7ⓑⓒ: 置いた建物が往復し、射影が効き、警告付きで書き出せる
// =============================================================================

/// 置く → 編集 → 書き出す → 取り込み直すが通る（docs/20 受入1）。
#[test]
fn a_placed_building_survives_a_round_trip_through_the_template() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("ec2", "t3.micro", (0, 0));
    // 画面と同じ道でプロパティを編集する
    let doc = sandbox.document.as_mut().unwrap();
    game_app::play::project::edit::apply_to(
        doc,
        &id,
        "InstanceType",
        game_app::play::project::edit::Committed::Set(CfnValue::Str("t3.small".into())),
    );

    let exported = game_app::iac::export::export_cfn_template(
        sandbox.document.as_ref().unwrap(),
        game_app::iac::export::ExportSource::GameState(&sandbox.bindings),
        &Default::default(),
    )
    .expect("書き出せる");

    let back = game_app::iac::import_pipeline::import_template(
        &exported.json,
        &catalog(),
        game_app::iac::build::Layout {
            width: 16,
            height: 9,
        },
        None,
        game_app::iac::import_pipeline::Existing::Replace,
        &Default::default(),
    )
    .expect("取り込み直せる");
    assert_eq!(
        back.board.graph.nodes().len(),
        1,
        "置いた建物が戻ってこない"
    );
    assert_eq!(
        back.board.graph.nodes()[0].service.variant,
        "t3.small",
        "編集した値が往復で消えている"
    );
}

/// ゲーム内で作った Lambda にも docs/19 の射影が効く（受入2）。
/// 取り込んだ Lambda と同じ関数（`iac::projection::apply_reserved_concurrency`）を通る。
#[test]
fn the_concurrency_projection_reaches_a_lambda_created_in_game() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("lambda", "mem-128", (0, 0));
    let node = sandbox.city.graph.nodes()[0].id;
    assert_eq!(
        sandbox.city.graph.node(node).unwrap().reserved_concurrency,
        None,
        "前提: 最初から予約が入っている"
    );

    let doc = sandbox.document.as_mut().unwrap();
    game_app::play::project::edit::apply_to(
        doc,
        &id,
        "ReservedConcurrentExecutions",
        game_app::play::project::edit::Committed::Set(CfnValue::num("9").unwrap()),
    );
    let report = game_app::iac::projection::apply_reserved_concurrency(
        sandbox.document.as_ref().unwrap(),
        &sandbox.bindings,
        &mut sandbox.city.graph,
    );
    assert!(report.is_empty(), "射影できていない: {report:?}");
    assert_eq!(
        sandbox.city.graph.node(node).unwrap().reserved_concurrency,
        Some(9),
        "ゲーム内で作った Lambda に射影が届いていない"
    );
}

/// 必須が欠けたテンプレートは、報告付きで書き出せる（受入5・§1.5）。
/// 止めるのは秘密だけ。こちらは「書き出せるが、そのままでは動かない」。
#[test]
fn a_template_missing_required_properties_is_exported_with_a_warning() {
    let mut sandbox = Sandbox::new();
    sandbox.place("lambda", "mem-128", (0, 0));
    let report = game_app::iac::export::preflight(
        sandbox.document.as_ref().unwrap(),
        game_app::iac::export::ExportSource::GameState(&sandbox.bindings),
        &Default::default(),
    )
    .expect("止まらない（書き出せる）");
    assert!(
        report.blocks_activation(),
        "必須が欠けているのに警告が出ていない"
    );
    let missing: Vec<&str> = report
        .missing_required
        .iter()
        .map(|m| m.property.as_str())
        .collect();
    assert!(
        missing.contains(&"Code") && missing.contains(&"Role"),
        "Lambda の必須が挙がっていない: {missing:?}"
    );
    let warnings = report.activation_warnings().join("\n");
    assert!(warnings.contains("Code"), "警告文が読めない: {warnings}");
}

/// 宙に浮いた参照も報告する（受入5・§1.4）。
#[test]
fn a_dangling_reference_left_by_a_removal_is_reported_but_does_not_block() {
    let mut sandbox = Sandbox::new();
    let target = sandbox.place("sqs", "standard", (0, 0));
    let doc = sandbox.document.as_mut().unwrap();
    let mut props = iac_core::cfn::PropertyBag::new();
    props.insert(
        "QueueArn".to_string(),
        CfnValue::reference(target.as_str()).unwrap(),
    );
    doc.resources
        .insert(
            LogicalId::parse("Watcher1").unwrap(),
            iac_core::IaCResource {
                cfn_type: "AWS::SQS::Queue".into(),
                properties: Some(props),
                depends_on: Default::default(),
                other_attributes: Default::default(),
            },
        )
        .unwrap();
    // 建物を消す（参照は掃除しない）
    let doomed_node = sandbox
        .proj
        .node_at(&sandbox.city, (0, 0))
        .expect("そのマスに建物が無い");
    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        doomed_node,
    );

    let report = game_app::iac::export::preflight(
        sandbox.document.as_ref().unwrap(),
        game_app::iac::export::ExportSource::GameState(&sandbox.bindings),
        &Default::default(),
    )
    .expect("止まらない（書き出せる）");
    assert_eq!(
        report.dangling_references.len(),
        1,
        "宙に浮いた参照が報告されていない: {:?}",
        report.dangling_references
    );
    assert_eq!(report.dangling_references[0].target, target.as_str());
}

/// 正当な参照（`Parameters` と擬似パラメータ）には警告を出さない——出すと警告が読まれなくなる。
#[test]
fn references_to_parameters_and_pseudo_parameters_are_not_dangling() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("sqs", "standard", (0, 0));
    let doc = sandbox.document.as_mut().unwrap();
    doc.other_sections.insert(
        "Parameters".to_string(),
        CfnValue::Map(
            [("QueueName".to_string(), CfnValue::Map(Default::default()))]
                .into_iter()
                .collect(),
        ),
    );
    let bag = doc
        .resources
        .get_mut(&id)
        .unwrap()
        .properties
        .get_or_insert_with(iac_core::cfn::PropertyBag::new);
    bag.insert(
        "QueueName".to_string(),
        CfnValue::reference("QueueName").unwrap(),
    );
    bag.insert(
        "Tags".to_string(),
        CfnValue::reference("AWS::Region").unwrap(),
    );

    let report = game_app::iac::export::preflight(
        sandbox.document.as_ref().unwrap(),
        game_app::iac::export::ExportSource::GameState(&sandbox.bindings),
        &Default::default(),
    )
    .expect("止まらない");
    assert!(
        report.dangling_references.is_empty(),
        "正当な参照を宙に浮いていると言っている: {:?}",
        report.dangling_references
    );
}

/// `variant` を直接書き換える経路が無い（受入7ⓒ）。
///
/// 盤面の `variant` は正本からの導出（`apply_action` で正本 →
/// `iac::projection::apply_document_to_board` で盤面）で、バリアントだけを変える入口を作らない。
#[test]
fn the_variant_follows_the_document_and_has_no_independent_entry() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("ec2", "t3.micro", (0, 0));
    let node = sandbox.city.graph.nodes()[0].id;

    // 正本を編集 → 射影 → `variant` が追随する（受入7ⓑ）
    let doc = sandbox.document.as_mut().unwrap();
    assert!(
        game_app::play::project::edit::apply_action(
            doc,
            game_app::play::project::edit::EditAction::Commit {
                logical_id: id.clone(),
                property: "InstanceType",
                committed: game_app::play::project::edit::Committed::Set(CfnValue::Str(
                    "t3.small".into()
                )),
                replan: true,
            },
        ),
        "正本へ書けたと言っていない"
    );
    let report = game_app::iac::projection::apply_document_to_board(
        doc,
        &catalog(),
        &sandbox.bindings,
        &Default::default(),
        &mut sandbox.city.graph,
    );
    assert!(report.is_empty(), "射影できなかった: {report:?}");
    assert_eq!(
        sandbox.city.graph.node(node).unwrap().service.variant,
        "t3.small"
    );
    // 逆向きは無い——`variant` を変えても正本は動かない（動かす経路を作らない）
    let before = sandbox.document.clone();
    sandbox.city.graph.set_variant(node, "t3.micro");
    assert_eq!(
        sandbox.document, before,
        "盤面のバリアントから正本を書き換える経路ができている（正本が2つになる）"
    );
}

// =============================================================================
// 受入3: 採番はセーブをまたいで前へ進む
// =============================================================================

/// 保存して戻しても、消したIDが再利用されない（docs/20 受入3）。
#[test]
fn the_serial_survives_a_save_and_restore() {
    let mut sandbox = Sandbox::new();
    sandbox.place("sqs", "standard", (0, 0));
    let second = sandbox.place("sqs", "standard", (1, 0));
    let target = sandbox
        .proj
        .node_at(&sandbox.city, (1, 0))
        .expect("そのマスに建物が無い");
    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        target,
    );

    let save = game_app::persistence::sandbox::capture(
        &sandbox.city,
        sandbox.document.as_ref(),
        &sandbox.bindings,
        &Default::default(),
        &[],
        &[],
        sandbox.allocator.next_serial(),
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");
    let back = game_app::persistence::sandbox::restore(&save).expect("復元できる");
    assert!(!back.allocator_migrated, "新しいセーブなのに移行扱い");

    let mut reopened = Sandbox {
        city: back.city,
        proj: BoardProjection::default(),
        document: back.document,
        bindings: back.bindings,
        allocator: back.allocator,
    };
    let third = reopened.place("sqs", "standard", (1, 0));
    assert_ne!(third, second, "出入りしたら消したIDを再利用した");
}

/// `next_serial` を持たない旧セーブは、在るIDから移行する（docs/17 §9.2）。
/// 黙って直さない——移行したことは呼び側へ伝える（削除したIDが再利用されうる）。
#[test]
fn an_old_save_without_a_serial_migrates_from_the_ids_it_has() {
    let mut sandbox = Sandbox::new();
    sandbox.place("sqs", "standard", (0, 0));
    let mut save = game_app::persistence::sandbox::capture(
        &sandbox.city,
        sandbox.document.as_ref(),
        &sandbox.bindings,
        &Default::default(),
        &[],
        &[],
        sandbox.allocator.next_serial(),
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");
    // 旧セーブ相当（`next_serial` を持たない → 既定の0）
    save.next_serial = 0;

    let back = game_app::persistence::sandbox::restore(&save).expect("復元できる");
    assert!(back.allocator_migrated, "移行したことを伝えていない");
    assert_eq!(
        back.allocator.next_serial(),
        2,
        "在るID（Queue1）から次の番号を決めていない"
    );
}

// =============================================================================
// 射影された建物の撤去
// =============================================================================

/// 帯へ射影された建物が撤去できる。
///
/// Global（CloudFront 等）は帯へ射影されるので、正本の座標（`city.pos`）と射影後の
/// `display_pos` が常に食い違う。`remove` は `NodeId` を受け、`id → 座標 → id` の往復を持たない。
#[test]
fn a_projected_building_can_still_be_demolished() {
    let mut sandbox = Sandbox::new();
    let id = sandbox.place("sqs", "standard", (0, 0));
    let node = sandbox
        .proj
        .node_at(&sandbox.city, (0, 0))
        .expect("置いた建物");

    // 帯へ射影する（`board_view::settle` が毎フレームやること）
    sandbox.proj.display.insert(node, (9, 9));
    // 前提: 射影後は正本の座標では引けない（引けるなら、この番人は何も見ていない）
    assert_eq!(
        sandbox.proj.node_at(&sandbox.city, (0, 0)),
        None,
        "射影したのに正本の座標で引ける（番人の前提が崩れた）"
    );

    let removed = remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        node,
    );

    assert_eq!(
        removed,
        Some(id.clone()),
        "射影された建物が撤去できていない"
    );
    assert!(sandbox.city.graph.node(node).is_none(), "盤面に残っている");
    assert!(
        sandbox.bindings.owner_of(&id).is_none(),
        "対応表に残っている（退場時の保存が丸ごと拒まれる）"
    );
    assert!(
        !sandbox.document.as_ref().unwrap().resources.contains(&id),
        "正本にリソースが残っている"
    );
    // 射影が残っていても、もう掴めない（docs/59 §17.4）——`display` は別 Resource なので
    // 撤去では落とせず、`pos` に居ないノードを `display_pos` が `None` にして塞ぐ
    assert!(
        sandbox.proj.display.contains_key(&node),
        "この番人の前提が崩れた（射影は撤去では落ちない）"
    );
    assert_eq!(
        sandbox.proj.display_pos(&sandbox.city, node),
        None,
        "消したノードの射影だけが居残り、まだ掴める"
    );
}

/// 射影された建物を消すとき、その正本の座標に映っている別の建物を巻き添えにしない
/// ——マスで引くと、たまたまそこへ射影された別の建物が黙って消える。
#[test]
fn demolishing_a_projected_building_does_not_take_its_neighbour() {
    let mut sandbox = Sandbox::new();
    let doomed = sandbox.place("sqs", "standard", (0, 0));
    let bystander = sandbox.place("sqs", "standard", (1, 0));
    let doomed_node = sandbox
        .proj
        .node_at(&sandbox.city, (0, 0))
        .expect("置いた建物");
    let bystander_node = sandbox
        .proj
        .node_at(&sandbox.city, (1, 0))
        .expect("置いた建物");

    // 入れ替わる射影: 消したい建物は帯へ、別の建物が消したい建物の正本の座標へ
    sandbox.proj.display.insert(doomed_node, (9, 9));
    sandbox.proj.display.insert(bystander_node, (0, 0));

    remove(
        &mut sandbox.city,
        &mut sandbox.document,
        &mut sandbox.bindings,
        &mut Default::default(),
        doomed_node,
    );

    assert!(
        sandbox.city.graph.node(bystander_node).is_some(),
        "無関係な建物が巻き添えで消えた"
    );
    let doc = sandbox.document.as_ref().unwrap();
    assert!(
        doc.resources.contains(&bystander),
        "無関係なリソースが正本から消えた"
    );
    assert!(
        !doc.resources.contains(&doomed),
        "消すべきリソースが正本に残った"
    );
}

// =============================================================================
// サンドボックスの初期ネットワーク（docs/33 段1）
// =============================================================================

/// 種まきは「置く」操作ではない（docs/20 §1.2 の例外・docs/33 §2.2）。
///
/// [`place`] はプロパティを1つも書かず、こちらは成立に必要なプロパティを書く。両方を同時に
/// 固定する——片方の線引きを持ち込むと、通常配置が嘘の値を持ち始める。
mod sandbox_network {
    use super::*;
    use game_app::iac::author::{
        SANDBOX_PRIVATE_SUBNET, SANDBOX_PUBLIC_SUBNET, SANDBOX_VPC, sandbox_network,
    };
    use iac_core::enclosure::{EnclosureKind, enclosures_of};

    fn id_of(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// VPC 1つ・Subnet 2つ・Public を外へ出す5つ・Security Group 1つを、`InGame` の文書として作る。
    /// SG はゲームが作れないので種まきする（docs/53 §3 決定1。無いと Lambda を VPC に入れられない）。
    #[test]
    fn it_creates_one_vpc_and_two_subnets() {
        let doc = sandbox_network();
        assert_eq!(
            doc.source,
            ImportSource::InGame,
            "取り込んだテンプレートと見分けが付かない"
        );
        // 並びは `LogicalId` 順（`IaCProperties` は BTreeMap）——挿入順を期待せず、顔ぶれを見る
        let mut types: Vec<&str> = doc
            .resources
            .iter()
            .map(|(_, r)| r.cfn_type.as_str())
            .collect();
        types.sort();
        assert_eq!(
            types,
            vec![
                "AWS::EC2::InternetGateway",
                "AWS::EC2::Route",
                "AWS::EC2::RouteTable",
                // VPC の中の建物に付ける1つ（docs/53 §3 決定1）
                "AWS::EC2::SecurityGroup",
                "AWS::EC2::Subnet",
                "AWS::EC2::Subnet",
                "AWS::EC2::SubnetRouteTableAssociation",
                "AWS::EC2::VPC",
                "AWS::EC2::VPCGatewayAttachment",
            ],
            "顔ぶれが違う: {types:?}"
        );
        // 囲いが `default` を名乗らない（docs/33 §2.1）——実 AWS の default VPC はアカウントに
        // 最初から在るもので、ここで作る物ではない。囲いだけを見る——`SandboxDefaultRoute` の
        // 「デフォルトルート」は `0.0.0.0/0` を指す定訳で、全論理IDを禁じると名乗れなくなる
        for (id, res) in doc.resources.iter() {
            if !matches!(res.cfn_type.as_str(), "AWS::EC2::VPC" | "AWS::EC2::Subnet") {
                continue;
            }
            assert!(
                !id.as_str().to_lowercase().contains("default"),
                "囲いが default を名乗っている: {}",
                id.as_str()
            );
        }
    }

    /// 囲いの親子が導かれる——`VpcId` は `Ref` でなければならない。生の文字列だと
    /// `enclosure::enclosures_of` が親を追えず、Subnet が VPC の外に描かれる（docs/28 §2.1）。
    #[test]
    fn the_subnets_are_linked_to_the_vpc_by_reference() {
        let doc = sandbox_network();
        let all = enclosures_of(&doc.resources);
        assert_eq!(all.len(), 3, "囲いが3つ出ない: {all:?}");
        for name in [SANDBOX_PUBLIC_SUBNET, SANDBOX_PRIVATE_SUBNET] {
            let e = all
                .iter()
                .find(|e| e.id == id_of(name))
                .unwrap_or_else(|| panic!("{name} が囲いに出ていない"));
            assert_eq!(e.kind, EnclosureKind::Subnet);
            assert_eq!(
                e.parent,
                Some(id_of(SANDBOX_VPC)),
                "{name} の親 VPC が追えない（`VpcId` が `Ref` になっていない）"
            );
        }
    }

    /// 成立に必要なプロパティは書く（この操作だけの例外）。
    #[test]
    fn it_writes_the_properties_the_network_needs_to_exist() {
        let doc = sandbox_network();
        let cidr = |name: &str| {
            doc.resources
                .get(&id_of(name))
                .and_then(|r| r.props())
                .and_then(|p| p.get("CidrBlock"))
                .cloned()
        };
        for name in [SANDBOX_VPC, SANDBOX_PUBLIC_SUBNET, SANDBOX_PRIVATE_SUBNET] {
            assert!(cidr(name).is_some(), "{name} に CidrBlock が無い");
        }
        // Subnet の CIDR は互いに違う（同じだと実物では作れない）
        assert_ne!(cidr(SANDBOX_PUBLIC_SUBNET), cidr(SANDBOX_PRIVATE_SUBNET));
    }

    /// 通常配置の線引きは変わっていない（docs/20 §1.2）——例外のせいで `place` まで
    /// 書き始めていないか、同じ試験の中で見る。
    #[test]
    fn placing_a_building_still_writes_nothing() {
        let mut sb = Sandbox::new();
        sb.document = Some(sandbox_network());
        let placed = sb.place("ec2", "t3.micro", (5, 5));
        let res = sb
            .document
            .as_ref()
            .unwrap()
            .resources
            .get(&placed)
            .expect("置いた主リソースが無い");
        assert!(
            res.properties.is_none(),
            "種まきの例外が通常配置へ漏れている（プロパティが書かれた）: {:?}",
            res.properties
        );
    }

    /// 種まきした ID を採番が奪わない——同じ名前で2つ目を作らない。
    #[test]
    fn the_allocator_does_not_reuse_the_seeded_ids() {
        let mut sb = Sandbox::new();
        sb.document = Some(sandbox_network());
        let seeded: Vec<LogicalId> = sb
            .document
            .as_ref()
            .unwrap()
            .resources
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        for i in 0..5 {
            let new_id = sb.place("ec2", "t3.micro", (i, 7));
            assert!(
                !seeded.contains(&new_id),
                "採番が種まきした ID を奪った: {}",
                new_id.as_str()
            );
        }
    }
}

// =============================================================================
// 配置時の Subnet 選択（docs/33 段3）
// =============================================================================

/// 書くのは選んだときだけ（docs/33 §0・受入2）。
///
/// `Some` を渡したときだけ `SubnetId` が書かれ、渡さなければ1つも書かない
/// ——docs/20 §1.2 の「人が選んでいない値は書かない」を守る。
mod choosing_a_subnet {
    use super::*;
    use game_app::iac::author::{SANDBOX_PUBLIC_SUBNET, sandbox_network};

    fn id_of(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn seeded() -> Sandbox {
        let mut sb = Sandbox::new();
        sb.document = Some(sandbox_network());
        sb
    }

    /// 選んで置くと `SubnetId: {Ref}` が入る。
    #[test]
    fn choosing_a_subnet_writes_a_reference() {
        let mut sb = seeded();
        let into = id_of(SANDBOX_PUBLIC_SUBNET);
        let placed = sb.place_into("ec2", "t3.micro", (5, 5), Some(&into));

        // 生の文字列ではなく `Ref`——文字列だと囲いの親子が切れる
        assert_eq!(
            sb.property(&placed, "SubnetId"),
            Some(&CfnValue::reference(SANDBOX_PUBLIC_SUBNET).unwrap()),
            "SubnetId が Ref で書かれていない"
        );
        // 所属として読める（`enclosure::subnet_of` の1本から見る）
        assert_eq!(
            iac_core::enclosure::subnet_of(&sb.document.as_ref().unwrap().resources, &placed),
            Some(into),
            "書いたのに所属として読めない"
        );
    }

    /// 選ばなければ1つも書かない（docs/20 §1.2）。
    #[test]
    fn placing_without_a_choice_writes_nothing() {
        let mut sb = seeded();
        let placed = sb.place("ec2", "t3.micro", (5, 5));
        let res = sb
            .document
            .as_ref()
            .unwrap()
            .resources
            .get(&placed)
            .expect("主リソースが無い");
        assert!(
            res.properties.is_none(),
            "選んでいないのにプロパティが書かれた: {:?}",
            res.properties
        );
    }

    /// `VpcId` は書かない（受入4）——所属は Subnet 参照から導く。書くと「別の VPC の Subnet を
    /// 指す」嘘の構成を画面だけで作れてしまう（docs/28 §4.2.3）。
    #[test]
    fn it_never_writes_the_vpc_directly() {
        let mut sb = seeded();
        let into = id_of(SANDBOX_PUBLIC_SUBNET);
        let placed = sb.place_into("ec2", "t3.micro", (5, 5), Some(&into));
        assert!(
            sb.property(&placed, "VpcId").is_none(),
            "VpcId を直接書いている"
        );
    }

    /// 単一 `SubnetId` を持てない型には書かない（受入7）。
    /// ALB は `Subnets`（配列）で持つ（docs/28 §4.2.4）。判断は `can_move` の1本から引く。
    #[test]
    fn a_type_that_cannot_hold_one_subnet_gets_nothing() {
        let mut sb = seeded();
        let into = id_of(SANDBOX_PUBLIC_SUBNET);
        let placed = sb.place_into("alb", "default", (5, 5), Some(&into));
        let res = sb
            .document
            .as_ref()
            .unwrap()
            .resources
            .get(&placed)
            .expect("主リソースが無い");
        assert!(
            res.properties.is_none(),
            "配列で持つ型に SubnetId を書いている: {:?}",
            res.properties
        );
    }

    /// 選んで置くと、種まきに1件足される（陰性対照として「足されすぎない」を見る）。
    #[test]
    fn choosing_a_subnet_adds_exactly_one_resource() {
        let mut sb = seeded();
        let into = id_of(SANDBOX_PUBLIC_SUBNET);
        sb.place_into("ec2", "t3.micro", (5, 5), Some(&into));
        assert_eq!(
            sb.document.as_ref().unwrap().resources.iter().count(),
            sandbox_network().resources.iter().count() + 1,
            "置いた1件ぶんだけ増えていない"
        );
    }
}

// =============================================================================
// RDS を VPC の中に置く（docs/52 段3）
//
// RDS は `SubnetId` を持たない——`DBSubnetGroup` を作り、名前で参照する。
// Group はどのノードにも結ばない——複数の RDS が共有できるから。
// =============================================================================

/// Group を作り、RDS がそれを参照する。
#[test]
fn placing_an_rds_in_a_vpc_creates_a_subnet_group() {
    use game_app::iac::author::{GROUP_DESCRIPTION, Into};
    let mut w = Sandbox::new();
    // Subnet を2つ作る（正本に在る前提を作るだけ）
    let subnets = vec![
        LogicalId::parse("SubnetA").unwrap(),
        LogicalId::parse("SubnetB").unwrap(),
    ];
    let placed = place(
        &mut w.city,
        &mut w.document,
        &mut w.bindings,
        &mut w.allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (5, 5),
        None,
        Into::Group {
            existing: None,
            subnets: &subnets,
        },
        &Default::default(),
    )
    .expect("置ける");
    let db = placed.logical_id;
    let doc = w.document.as_ref().expect("正本");

    // RDS は Group を名前で参照する——生の文字列ではなく `Ref`
    let rds = doc.resources.get(&db).expect("RDS");
    let name = rds
        .props()
        .and_then(|p| p.get("DBSubnetGroupName"))
        .expect("参照が書かれていない");
    let group_id = match name {
        iac_core::cfn::CfnValue::Expr(e) => match e.as_ref() {
            // `RefName` から `LogicalId` へ——同じスタックの中の名前
            iac_core::cfn::CfnExpr::Ref(to) => {
                LogicalId::parse(to.as_str()).expect("同じスタックの論理ID")
            }
            other => panic!("`Ref` ではない: {other:?}"),
        },
        other => panic!("`Ref` ではない: {other:?}"),
    };

    let group = doc
        .resources
        .get(&group_id)
        .expect("Group が作られていない");
    assert_eq!(group.cfn_type, "AWS::RDS::DBSubnetGroup");
    // 説明は固定（docs/52 §3.3.1）——利用者に文言を考えさせない
    assert_eq!(
        group
            .props()
            .and_then(|p| p.get("DBSubnetGroupDescription")),
        Some(&iac_core::cfn::CfnValue::Str(GROUP_DESCRIPTION.into()))
    );
    // 選んだ Subnet が全部入る
    let ids = group
        .props()
        .and_then(|p| p.get("SubnetIds"))
        .expect("SubnetIds");
    let iac_core::cfn::CfnValue::List(items) = ids else {
        panic!("配列ではない: {ids:?}")
    };
    assert_eq!(items.len(), 2, "選んだ数と違う: {items:?}");

    // Group はどのノードにも結ばない（docs/52 §3.1）——結ぶと「既存を選ぶ2台目」が置けず、
    // 1台目の撤去で共有中の Group まで消える
    assert_eq!(
        w.bindings.owner_of(&group_id),
        None,
        "Group がノードに結ばれている"
    );
    assert_eq!(
        w.bindings.resources_of(placed.node),
        &[db],
        "RDS のノードが Group まで抱えている"
    );
}

/// 既存の Group を選んだら、新しく作らない。
#[test]
fn choosing_an_existing_group_does_not_create_another() {
    use game_app::iac::author::Into;
    let mut w = Sandbox::new();
    let subnets = vec![
        LogicalId::parse("SubnetA").unwrap(),
        LogicalId::parse("SubnetB").unwrap(),
    ];
    let first = place(
        &mut w.city,
        &mut w.document,
        &mut w.bindings,
        &mut w.allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (5, 5),
        None,
        Into::Group {
            existing: None,
            subnets: &subnets,
        },
        &Default::default(),
    )
    .expect("1台目");
    let groups_after_first = w
        .document
        .as_ref()
        .expect("正本")
        .resources
        .iter()
        .filter(|(_, r)| r.cfn_type == "AWS::RDS::DBSubnetGroup")
        .count();
    assert_eq!(groups_after_first, 1);
    let group_id = w
        .document
        .as_ref()
        .expect("正本")
        .resources
        .iter()
        .find(|(_, r)| r.cfn_type == "AWS::RDS::DBSubnetGroup")
        .map(|(i, _)| i.clone())
        .expect("Group");

    // 2台目は同じ Group を選ぶ
    let second = place(
        &mut w.city,
        &mut w.document,
        &mut w.bindings,
        &mut w.allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (6, 5),
        None,
        Into::Group {
            existing: Some(&group_id),
            subnets: &[],
        },
        &Default::default(),
    )
    .expect("2台目");
    assert_ne!(first.node, second.node);
    let groups_after_second = w
        .document
        .as_ref()
        .expect("正本")
        .resources
        .iter()
        .filter(|(_, r)| r.cfn_type == "AWS::RDS::DBSubnetGroup")
        .count();
    assert_eq!(groups_after_second, 1, "同じ Group を選んだのに増えた");
}

/// 1台目を撤去しても、2台目が参照している Group は残る（docs/52 §3.1・§10）。
///
/// Group をノードに結ばない理由——結んでいれば `remove` が `unbind` した論理IDを正本から消し、
/// 2台目の `DBSubnetGroupName` が宙に浮く。Group を作った側（1台目）を消すのが要点
/// （2台目を消しても何も起きないので、順番を入れ替えると穴を通り抜ける）。
#[test]
fn removing_the_first_database_keeps_the_group_the_second_one_uses() {
    use game_app::iac::author::Into;
    let mut w = Sandbox::new();
    let subnets = vec![
        LogicalId::parse("SubnetA").unwrap(),
        LogicalId::parse("SubnetB").unwrap(),
    ];
    let first = place(
        &mut w.city,
        &mut w.document,
        &mut w.bindings,
        &mut w.allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (5, 5),
        None,
        Into::Group {
            existing: None,
            subnets: &subnets,
        },
        &Default::default(),
    )
    .expect("1台目");
    let group_id = w
        .document
        .as_ref()
        .expect("正本")
        .resources
        .iter()
        .find(|(_, r)| r.cfn_type == "AWS::RDS::DBSubnetGroup")
        .map(|(i, _)| i.clone())
        .expect("Group");
    let second = place(
        &mut w.city,
        &mut w.document,
        &mut w.bindings,
        &mut w.allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (6, 5),
        None,
        Into::Group {
            existing: Some(&group_id),
            subnets: &[],
        },
        &Default::default(),
    )
    .expect("2台目");
    let second_db = second.logical_id.clone();

    // Group を作った1台目を撤去する。戻り値では判定しない——`remove` が返すのは消した中の
    // 1つで、Group まで消した回はそちらを返すので、症状が読めない落ち方になる
    remove(
        &mut w.city,
        &mut w.document,
        &mut w.bindings,
        &mut Default::default(),
        first.node,
    );

    let doc = w.document.as_ref().expect("正本");
    assert!(
        doc.resources.contains(&group_id),
        "共有中の Group まで消えた（ノードに結んでいないか？）"
    );
    // 2台目の参照は宙に浮いていない——指す先が正本に在る
    let name = doc
        .resources
        .get(&second_db)
        .expect("2台目")
        .props()
        .and_then(|p| p.get("DBSubnetGroupName"))
        .expect("2台目の参照が消えた");
    let iac_core::cfn::CfnValue::Expr(e) = name else {
        panic!("`Ref` ではない: {name:?}")
    };
    let iac_core::cfn::CfnExpr::Ref(to) = e.as_ref() else {
        panic!("`Ref` ではない: {e:?}")
    };
    assert_eq!(
        LogicalId::parse(to.as_str()).expect("同じスタックの論理ID"),
        group_id,
        "2台目が別の Group を指している"
    );
    // 1台目そのものは消えている（撤去が効いていることの確認）
    let first_db = first.logical_id.clone();
    assert!(
        !doc.resources.contains(&first_db),
        "1台目が正本に残っている（撤去が効いていない）"
    );
}

/// 種まきした SG が、そのまま Lambda の選択肢になる（docs/53 §3 決定1）。
///
/// ゲームは Security Group を作れない（`network_ops::NetworkOp` に無い）ので、1つも無いと
/// Lambda を VPC に入れる道が行き止まりになる。`vpc_of` が SG を辿れることに依っている
/// ——`VpcId` を書き忘れると候補から落ちる。
#[test]
fn the_seeded_security_group_is_offered_to_a_function_in_the_sandbox() {
    use game_app::iac::author::{SANDBOX_LAMBDA_SECURITY_GROUP, SANDBOX_VPC, sandbox_network};
    use game_app::play::attachable_security_groups;
    use sim_core::catalog::ServiceRef;

    let doc = sandbox_network();
    let vpc = LogicalId::parse(SANDBOX_VPC).unwrap();
    let sg = LogicalId::parse(SANDBOX_LAMBDA_SECURITY_GROUP).unwrap();

    // 必須のプロパティが書いてある——無いとテンプレートが通らない
    let res = doc.resources.get(&sg).expect("種まきに SG が無い");
    assert_eq!(res.cfn_type, "AWS::EC2::SecurityGroup");
    assert!(
        res.props()
            .and_then(|p| p.get("GroupDescription"))
            .is_some(),
        "必須の `GroupDescription` が無い"
    );

    // その VPC のものとして辿れる
    assert_eq!(
        iac_core::vpc_reach::vpc_of(&doc.resources, &sg),
        Ok(vpc.clone()),
        "種まきした SG がどの VPC のものか辿れない（`VpcId` を書き忘れている）"
    );

    assert_eq!(
        attachable_security_groups(
            &doc.resources,
            Some(&ServiceRef::new("lambda", "default")),
            &vpc
        ),
        vec![sg],
        "種まきしたのに Lambda の選択肢に出ない（VPC に入れる道が塞がる）"
    );
}

// =============================================================================
// 置くときに名前を決める
// =============================================================================

/// 決めた名前がそのまま論理IDになる。
#[test]
fn the_name_the_player_typed_becomes_the_logical_id() {
    let mut s = Sandbox::new();
    let placed = s.place_named("ec2", (1, 1), "WebServer1").expect("置ける");
    assert_eq!(Some(placed.to_string()).as_deref(), Some("WebServer1"));
}

/// 空欄なら自動採番——既定の道を塞がない。
#[test]
fn an_empty_name_still_gets_the_automatic_number() {
    let mut s = Sandbox::new();
    let placed = s.place_named("ec2", (1, 1), "").expect("置ける");
    let id = placed.to_string();
    assert!(
        id.chars().last().is_some_and(|c| c.is_ascii_digit()),
        "⚠️ **自動採番の形になっていない**: {id}"
    );
    assert_ne!(id, "WebServer1");
}

/// 同じ名前は2つ作れない——自動採番と同じ集合で見る。
#[test]
fn the_same_name_twice_is_refused() {
    let mut s = Sandbox::new();
    s.place_named("ec2", (1, 1), "WebServer1").expect("1つ目");
    let err = s
        .place_named("ec2", (2, 1), "WebServer1")
        .expect_err("⚠️ **同じ名前で2つ置けている**");
    assert!(
        err.to_string().contains("使われています"),
        "⚠️ **理由が読めない**: {err}"
    );
}

/// 断ったら何も動かない（§1.7 の規律）——盤面も正本も採番も。
#[test]
fn a_refused_name_moves_nothing() {
    let mut s = Sandbox::new();
    s.place_named("ec2", (1, 1), "WebServer1").expect("1つ目");
    let nodes = s.city.graph.nodes().len();
    let resources = s.document.as_ref().unwrap().resources.iter().count();
    let _ = s.place_named("ec2", (2, 1), "WebServer1");
    assert_eq!(s.city.graph.nodes().len(), nodes, "⚠️ **建物が増えた**");
    assert_eq!(
        s.document.as_ref().unwrap().resources.iter().count(),
        resources,
        "⚠️ **正本が増えた**"
    );
}

/// 名前を決めても採番は進まない——次の自動採番が飛ばない
/// （「捨てれば `next_serial` は進まない」と同じ形）。
#[test]
fn choosing_a_name_does_not_burn_a_number() {
    let named = {
        let mut s = Sandbox::new();
        s.place_named("ec2", (1, 1), "WebServer1").expect("置ける");
        // 名前を決めた後の自動採番
        s.place_named("ec2", (2, 1), "").expect("置ける")
    };
    let plain = {
        let mut s = Sandbox::new();
        // 最初から自動採番
        s.place_named("ec2", (1, 1), "").expect("置ける")
    };
    assert_eq!(
        named, plain,
        "⚠️ **人が名前を決めたせいで自動採番が1つ飛んだ**"
    );
}
