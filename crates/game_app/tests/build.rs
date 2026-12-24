//! C2b: `ImportPlan` → 盤面（docs/17 §9.1 段階C2b）。
//!
//! 見るのは3つ:
//!
//! 1. 一括で確定する——失敗したとき、呼び側の盤面が指一本触られていない
//! 2. 全リソースの行方が分かる——置いたものと置かなかったものの合計が計画と一致する
//! 3. `check_integrity` が実際に効いている——壊れた盤面の上に積まない／取り違えを捕まえる

use game_app::board::Board;
use game_app::iac::build::{BuildError, Layout, UnwiredReason, WiringPolicy, build_board};
use game_app::iac::import::import_cfn_template;
use std::collections::{BTreeMap, BTreeSet};

use iac_core::cfn::LogicalId;
use iac_core::flow::{Direction, TRAFFIC_HOPS};
use iac_core::plan::Placement;
use iac_core::relation::PRIMARY_RESOURCES;
use iac_core::{
    IaCDocument, IaCResource, ImportSource, IntegrityProblem, UnplacedReason, plan_import,
};
use sim_core::catalog::Catalog;
use sim_core::{NodeId, Role};

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

/// 実物と同じ盤（docs/52）。
///
/// `SUBNET_GAP` が広く、囲いが 16×9 に入らない。並びの不変条件を見る番人は入らないと何も
/// 試せないので、実物の大きさで試す。`BOARD`（16×9）は「入りきらないと言う」道を試すために残す。
/// 数を直書きしない（盤の大きさが動いたら追随する）。
const REAL_BOARD: Layout = Layout {
    width: game_app::play::design::city::GRID_W,
    height: game_app::play::design::city::GRID_H,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn doc_from(json: &str) -> IaCDocument {
    import_cfn_template(json)
        .unwrap_or_else(|e| panic!("取り込めない: {e}"))
        .document
}

/// ALB 1 + EC2 2 + Listener 1（部品）+ SNS 1（未対応）。
/// 置けるもの3・置けないもの2という、実物に近い混ざり方。
fn mixed() -> IaCDocument {
    doc_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener"},
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
            "Instance2":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.small"}},
            "Policy1":{"Type":"AWS::SNS::TopicPolicy","Properties":{"PolicyDocument":{},"Topics":[]}}
        }}"#,
    )
}

/// [`mixed`] に SQS を1つ足した正本＝2つ目のテンプレートを併合した後の姿。
fn merged() -> IaCDocument {
    doc_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener"},
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
            "Instance2":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.small"}},
            "Policy1":{"Type":"AWS::SNS::TopicPolicy","Properties":{"PolicyDocument":{},"Topics":[]}},
            "Q9":{"Type":"AWS::SQS::Queue"}
        }}"#,
    )
}

/// 実アカウント由来の正本（SQS 1つ）。
fn live_doc(region: &str) -> IaCDocument {
    let mut doc = IaCDocument::new(ImportSource::LiveAccount {
        region: region.to_string(),
    });
    doc.resources
        .insert(id("Q"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    doc
}

fn policy(catalog: &Catalog) -> WiringPolicy<'_> {
    WiringPolicy {
        catalog,
        default_region: None,
    }
}

fn build(
    doc: &IaCDocument,
    into: &Board,
    layout: Layout,
) -> Result<game_app::iac::build::Built, BuildError> {
    build_in(doc, into, layout, None)
}

/// 既定リージョンを指定して組み上げる（リージョン判定を試すため）。
fn build_in(
    doc: &IaCDocument,
    into: &Board,
    layout: Layout,
    default_region: Option<&str>,
) -> Result<game_app::iac::build::Built, BuildError> {
    let catalog = catalog();
    let plan = plan_import(&doc.resources, &catalog).expect("同梱カタログはAWS");
    build_board(
        &plan,
        doc,
        into,
        layout,
        WiringPolicy {
            catalog: &catalog,
            default_region,
        },
        &Default::default(),
    )
}

// =============================================================================
// 1. 全リソースの行方が分かる
// =============================================================================

#[test]
fn what_was_placed_and_what_was_not_adds_up_to_the_whole_plan() {
    let doc = mixed();
    let built = build(&doc, &Board::default(), BOARD).unwrap();

    assert_eq!(built.report.placed.len(), 3, "ALB1 + EC2 2台");
    assert_eq!(
        built
            .report
            .not_placed
            .iter()
            .map(|u| u.logical_id.clone())
            .collect::<Vec<_>>(),
        [id("Listener1"), id("Policy1")]
    );
    // 理由も一緒に運ぶ——名前だけだと、部品なので正常なのか未対応で落ちたのかが画面で区別できない。
    // 2件とも `NotPrimary`（`SNS::TopicPolicy` も台帳に在るが主リソースではない・docs/57）。
    // `UnknownType` の道は `a_document_with_nothing_placeable_still_succeeds` が見る。
    // `[..2]` は2件未満なら panic する（添字で回していた頃と同じ強さ）
    for (i, item) in built.report.not_placed[..2].iter().enumerate() {
        assert_eq!(
            item.reason,
            iac_core::UnplacedReason::NotPrimary,
            "{i}件目: {item:?}"
        );
    }
    // 合計が計画と一致する——どちらにも入らない行を作らない
    assert_eq!(built.report.accounted(), doc.resources.len());
    assert_eq!(built.board.graph.nodes().len(), 3);
}

#[test]
fn every_placed_node_is_bound_to_its_primary_resource() {
    let built = build(&mixed(), &Board::default(), BOARD).unwrap();
    for (node, logical) in &built.report.placed {
        assert_eq!(
            built.board.bindings.resources_of(*node),
            std::slice::from_ref(logical),
            "{logical} の対応表が違う"
        );
        assert_eq!(built.board.bindings.owner_of(logical), Some(*node));
    }
    // 置かなかったものは結ばない（部品は参照から辿る＝docs/17 §9-1）
    for logical in &built.report.not_placed {
        assert_eq!(
            built.board.bindings.owner_of(&logical.logical_id),
            None,
            "{}",
            logical.logical_id
        );
    }
}

#[test]
fn the_variant_from_the_plan_reaches_the_node() {
    // ここが落ちると、盤面の見た目と料金が実物と違う（t3.small が t3.micro になる）
    let built = build(&mixed(), &Board::default(), BOARD).unwrap();
    let of = |logical: &str| {
        let node = built.board.bindings.owner_of(&id(logical)).unwrap();
        built.board.graph.node(node).unwrap().service.clone()
    };
    assert_eq!(of("Instance1").variant, "t3.micro");
    assert_eq!(of("Instance2").variant, "t3.small");
    assert_eq!(of("Instance1").provider, "aws");
    assert_eq!(of("LoadBalancer1").service, "alb");
}

#[test]
fn a_live_account_import_puts_the_nodes_in_that_region() {
    // 実アカウント由来はリージョンが分かっている（`ImportSource::LiveAccount`）。
    // 捨てると、取り込んだ構成が既定リージョンに引っ越したことになる
    let mut doc = IaCDocument::new(ImportSource::LiveAccount {
        region: "ap-northeast-1".into(),
    });
    doc.resources
        .insert(id("Q"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();

    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let node = built.board.bindings.owner_of(&id("Q")).unwrap();
    assert_eq!(
        built.board.graph.node(node).unwrap().region.as_deref(),
        Some("ap-northeast-1")
    );

    // テンプレート由来はリージョンを名乗らない（ミッション既定に従う）
    let from_template = build(&mixed(), &Board::default(), BOARD).unwrap();
    assert!(
        from_template
            .board
            .graph
            .nodes()
            .iter()
            .all(|n| n.region.is_none())
    );
}

// =============================================================================
// 2. 並びと置き場所
// =============================================================================

#[test]
fn the_same_document_always_lands_on_the_same_cells() {
    // 並びが揺れると毎回違う盤面になる——差分も画面も読めない
    let doc = mixed();
    let a = build(&doc, &Board::default(), BOARD).unwrap();
    let b = build(&doc, &Board::default(), BOARD).unwrap();
    assert_eq!(a.report, b.report);
    assert_eq!(a.board.positions, b.board.positions);
}

#[test]
fn the_entry_comes_before_what_it_feeds() {
    // 入口（LB）→ 処理（EC2）の順に並べる。取り込んだ直後の盤面が読める形に
    // なっていないと、どこに何が来たのか分からない
    let built = build(&mixed(), &Board::default(), BOARD).unwrap();
    let cell = |logical: &str| {
        let node = built.board.bindings.owner_of(&id(logical)).unwrap();
        built.board.positions[&node]
    };
    // 席の順で見る——マス座標の順で代用すると、配り方を変えたとき嘘になる
    let seats = game_app::iac::build::free_cells(BOARD, &BTreeSet::new());
    let seat = |logical: &str| seats.iter().position(|c| *c == cell(logical)).unwrap();

    let lb = seat("LoadBalancer1");
    for ec2 in ["Instance1", "Instance2"] {
        assert!(lb < seat(ec2), "{ec2} がLBより手前に来ている");
    }
}

#[test]
fn a_second_import_does_not_sit_on_the_first() {
    // 既存の盤面へ足すときに同じマスへ重ねない（重ねると片方が見えないまま盤面に居る）。
    // 正本はゲーム状態にひとつなので、2つ目のテンプレートは先に正本へ併合してから来る。
    let first = build(&mixed(), &Board::default(), BOARD).unwrap();
    let second = build(&merged(), &first.board, BOARD).unwrap();

    // 重ならないのは「同じ地面の中で」（docs/28 §1.7）——リージョンごとに別の地面なので、
    // 別の地面なら同じマスを使ってよい（対の試験: `an_import_into_another_region_may_reuse_the_same_cells`）
    let mut by_region: std::collections::BTreeMap<Option<String>, Vec<(i32, i32)>> =
        Default::default();
    for (node, cell) in &second.board.positions {
        let region = second
            .board
            .graph
            .node(*node)
            .and_then(|n| n.region.clone());
        by_region.entry(region).or_default().push(*cell);
    }
    for (region, cells) in &by_region {
        let unique: std::collections::BTreeSet<_> = cells.iter().copied().collect();
        assert_eq!(
            cells.len(),
            unique.len(),
            "同じ地面（{region:?}）でマスが重なった: {cells:?}"
        );
    }
    assert_eq!(second.board.graph.nodes().len(), 4, "前の3つが残っている");
    assert_eq!(
        second.report.placed,
        [(NodeId(3), id("Q9"))],
        "新しいのは1つ"
    );
    assert_eq!(second.report.already_placed.len(), 3);
}

#[test]
fn a_changed_variant_stops_instead_of_reusing_the_old_node() {
    // `Instance1: t3.micro` を取り込んだ後、同じ `LogicalId` を `t3.small` に変えたテンプレートを
    // 取り込む。`LogicalId` だけで既存ノードを使い回すと、盤面は micro のまま・正本と書き出しは
    // small になる。`check_integrity` は `LogicalId` しか見ないので、そこでは捕まらない
    let first = build(&mixed(), &Board::default(), BOARD).unwrap();
    let node = first.board.bindings.owner_of(&id("Instance1")).unwrap();

    let changed = doc_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener"},
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.small"}},
            "Instance2":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.small"}},
            "Policy1":{"Type":"AWS::SNS::TopicPolicy","Properties":{"PolicyDocument":{},"Topics":[]}}
        }}"#,
    );
    let err = build(&changed, &first.board, BOARD).unwrap_err();
    let BuildError::ExistingBindingDiffersFromPlan(m) = err else {
        panic!("理由が違う: {err}");
    };
    let (on_board, in_plan) = (m.on_board, m.in_plan);
    assert_eq!(m.id, id("Instance1"));
    assert_eq!(m.node, node);
    // どちらがどうなのかを添える——「違います」だけでは、盤面を直すのかテンプレートを戻すのか
    // 判断できない
    assert_eq!(on_board.variant, "t3.micro");
    assert_eq!(in_plan.variant, "t3.small");
    assert_eq!(on_board.service, "ec2");

    // 盤面は無傷（自動更新もしない）
    assert_eq!(
        first.board.graph.node(node).unwrap().service.variant,
        "t3.micro"
    );
}

#[test]
fn a_binding_pointing_at_a_missing_node_is_refused() {
    // `check_integrity` は正本と対応表しか見ないので、対応表→グラフの食い違いは素通りする。
    // 使い回す前にここで止める。主リソースでない側（`Listener1`）でも止まる——計画の側から
    // 辿ると `Placeable` の行しか通らない
    for logical in ["Instance1", "Listener1"] {
        let mut broken = Board::default();
        broken.bindings.bind(NodeId(42), vec![id(logical)]).unwrap();

        assert_eq!(
            build(&mixed(), &broken, BOARD).unwrap_err(),
            BuildError::BindingWithoutNode {
                id: id(logical),
                node: NodeId(42),
            },
            "{logical}"
        );
    }
}

#[test]
fn a_node_bound_to_something_that_is_not_a_primary_resource_is_refused() {
    // docs/17 §9-1「ノードが所有するのは主リソースだけ」。`Listener` や `TargetGroup` は
    // 共有されうるので、結ぶと「1リソース1ノード」が崩れる。
    //
    // ノードは実在させる——`BindingWithoutNode` で先に止まると、こちらの検査が効いているか分からない
    let seed = build(&mixed(), &Board::default(), BOARD).unwrap();
    let live_node = seed.report.placed[0].0;

    let mut wrong = seed.board.clone();
    // 主リソースでないものを、実在するノードとは別のノードへ結ぶ
    let extra = wrong
        .graph
        .add_node(sim_core::ServiceRef::new("alb", "default"));
    wrong.positions.insert(extra, (15, 8));
    wrong.bindings.bind(extra, vec![id("Listener1")]).unwrap();
    assert!(wrong.graph.node(live_node).is_some(), "土台は健全な前提");

    let err = build(&mixed(), &wrong, BOARD).unwrap_err();
    assert_eq!(
        err,
        BuildError::BindingToUnplaceableResource {
            id: id("Listener1"),
            node: extra,
            reason: UnplacedReason::NotPrimary,
        },
        "{err}"
    );
}

#[test]
fn a_node_owning_two_primary_resources_is_refused() {
    // docs/17 §9-1「ノードが所有する主リソースは1つ」。`NodeBindings` は `Vec<LogicalId>` を
    // 持てる器なので、入れられてしまう。
    //
    // 中身をわざと揃える（どちらも t3.micro）——揃っていないと `ExistingBindingDiffersFromPlan` が
    // 先に止め、この検査が効いているか分からない。揃っていると両方 `already_placed` になり、
    // 盤面には1ノードしか無いのに「2つ置いてある」と報告することになる
    let doc = doc_from(
        r#"{"Resources":{
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
            "Instance2":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}
        }}"#,
    );
    let mut wrong = Board::default();
    let node = wrong
        .graph
        .add_node(sim_core::ServiceRef::new("ec2", "t3.micro"));
    wrong.positions.insert(node, (0, 0));
    wrong
        .bindings
        .bind(node, vec![id("Instance1"), id("Instance2")])
        .expect("器としては入る（だから検査が要る）");

    let err = build(&doc, &wrong, BOARD).unwrap_err();
    assert_eq!(
        err,
        BuildError::NodeOwnsMultiplePrimaryResources {
            node,
            ids: vec![id("Instance1"), id("Instance2")],
        },
        "{err}"
    );

    // 1つだけなら通る（個数そのもので止めていない）
    let mut ok = Board::default();
    let single = ok
        .graph
        .add_node(sim_core::ServiceRef::new("ec2", "t3.micro"));
    ok.positions.insert(single, (0, 0));
    ok.bindings.bind(single, vec![id("Instance1")]).unwrap();
    let built = build(&doc, &ok, BOARD).expect("1つなら通る");
    assert_eq!(built.report.already_placed.len(), 1);
    assert_eq!(built.report.placed.len(), 1, "Instance2 は新しく置かれる");
}

#[test]
fn a_live_account_reimport_from_another_region_is_refused() {
    // `ap-northeast-1` として取り込んだ後、`eu-central-1` の実状態を重ねると、盤面は東京のまま
    // 成功する——値だけがフランクフルトになり、盤面が嘘をつく
    let tokyo = live_doc("ap-northeast-1");
    let first = build(&tokyo, &Board::default(), BOARD).unwrap();
    let node = first.board.bindings.owner_of(&id("Q")).unwrap();

    let frankfurt = live_doc("eu-central-1");
    assert_eq!(
        build(&frankfurt, &first.board, BOARD).unwrap_err(),
        BuildError::ExistingBindingInAnotherRegion {
            id: id("Q"),
            node,
            on_board: Some("ap-northeast-1".into()),
            expected: "eu-central-1".into(),
        }
    );
    // 同じリージョンなら通る（リージョンそのもので止めていない）
    assert!(build(&tokyo, &first.board, BOARD).is_ok());
}

#[test]
fn a_template_reimport_does_not_complain_about_regions() {
    // CFn テンプレートはリージョンを持たないので、「未指定だから違う」とは言えない。
    // `Option` の単純一致にすると、テンプレートからの再取り込みが必ず失敗する
    let first = build(&mixed(), &Board::default(), BOARD).unwrap();
    assert!(
        first.board.graph.nodes().iter().all(|n| n.region.is_none()),
        "テンプレート由来はリージョン未指定"
    );
    assert!(build(&mixed(), &first.board, BOARD).is_ok());

    // 実アカウントで置いた盤面へテンプレートを重ねても止めない——
    // テンプレート側が何も言っていないのだから、食い違いようがない
    let live = build(&live_doc("ap-northeast-1"), &Board::default(), BOARD).unwrap();
    let mut merged_doc = mixed();
    merged_doc
        .resources
        .insert(id("Q"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    assert!(build(&merged_doc, &live.board, BOARD).is_ok());
}

#[test]
fn what_is_already_on_the_board_is_reported_not_refused() {
    // 2度目を失敗にすると、既存の盤面へ2つ目のテンプレートを足すことが原理的にできなくなる
    // （併合後の正本には既存ぶんが必ず入っているため）
    let first = build(&mixed(), &Board::default(), BOARD).unwrap();
    let again = build(&mixed(), &first.board, BOARD).expect("2度目も通る");

    assert!(again.report.placed.is_empty(), "同じものを二重に置いた");
    assert_eq!(again.report.already_placed, first.report.placed);
    assert_eq!(again.board.graph.nodes().len(), 3, "ノードが増えた");
    // どこに居るかを添えて返す——「すでにあります」だけでは盤面で探せない
    for (node, logical) in &again.report.already_placed {
        assert_eq!(again.board.bindings.owner_of(logical), Some(*node));
    }
}

#[test]
fn every_entry_of_the_plan_ends_up_in_exactly_one_bucket() {
    // 置いた・すでに居た・置かなかった の合計が計画と一致する。
    // どれにも入らない行があると、「取り込んだのに消えた」が起きる
    let first = build(&mixed(), &Board::default(), BOARD).unwrap();
    let second = build(&merged(), &first.board, BOARD).unwrap();
    assert_eq!(second.report.accounted(), merged().resources.len());
    assert_eq!(second.report.placed.len(), 1);
    assert_eq!(second.report.already_placed.len(), 3);
    assert_eq!(second.report.not_placed.len(), 2);
}

#[test]
fn a_board_that_is_too_small_places_nothing_at_all() {
    // 「入るぶんだけ置く」をしない——どれが落ちたか分からない盤面ができる
    let doc = mixed();
    let tiny = Layout {
        width: 1,
        height: 2,
    };
    assert_eq!(
        build(&doc, &Board::default(), tiny).unwrap_err(),
        BuildError::BoardTooSmall {
            needed: 3,
            capacity: 2,
            // どの地面か。既定リージョン未指定なので `None`
            region: None,
            reason: game_app::iac::build::TooSmallReason::NotEnoughCells,
        }
    );
    // ちょうど入るなら通る（境界そのもので止めていない）
    let exact = Layout {
        width: 1,
        height: 3,
    };
    assert!(build(&doc, &Board::default(), exact).is_ok());
}

// =============================================================================
// 3. 一括で確定する（失敗したら呼び側は無傷）
// =============================================================================

#[test]
fn a_failure_leaves_the_destination_board_untouched() {
    let before = build(&mixed(), &Board::default(), BOARD).unwrap().board;
    let snapshot = (
        before.graph.nodes().len(),
        before.positions.clone(),
        before.bindings.clone(),
    );

    // 併合前の正本を渡した＝盤面が指すリソースを含まない
    let err = build(
        &doc_from(r#"{"Resources":{"Q9":{"Type":"AWS::SQS::Queue"}}}"#),
        &before,
        BOARD,
    )
    .unwrap_err();
    assert!(
        matches!(err, BuildError::BoardDoesNotMatchDocument { .. }),
        "{err}"
    );

    assert_eq!(before.graph.nodes().len(), snapshot.0);
    assert_eq!(before.positions, snapshot.1);
    assert_eq!(before.bindings, snapshot.2);
}

#[test]
fn a_document_that_does_not_cover_the_board_is_refused_with_the_names() {
    // 正本はゲーム状態にひとつ。既存の盤面を含まない正本で組み上げると、盤面のノードが指す先が
    // 無くなる。名前を添えて止める——「合いません」だけでは、併合し忘れか盤面が壊れたか分からない
    let first = build(&mixed(), &Board::default(), BOARD).unwrap();
    let err = build(
        &doc_from(r#"{"Resources":{"Q9":{"Type":"AWS::SQS::Queue"}}}"#),
        &first.board,
        BOARD,
    )
    .unwrap_err();
    let BuildError::BoardDoesNotMatchDocument { problems } = err else {
        panic!("理由が違う: {err}");
    };
    assert_eq!(problems.len(), 3, "置いてあった3つが宙に浮く: {problems:?}");
}

#[test]
fn nothing_is_placed_when_the_board_is_too_small() {
    let existing = build(
        &doc_from(r#"{"Resources":{"Q9":{"Type":"AWS::SQS::Queue"}}}"#),
        &Board::default(),
        BOARD,
    )
    .unwrap()
    .board;
    let cells = existing.positions.clone();

    let tiny = Layout {
        width: 1,
        height: 2,
    };
    assert!(build(&mixed(), &existing, tiny).is_err());
    assert_eq!(existing.positions, cells, "失敗したのに置き場所が動いた");
    assert_eq!(existing.graph.nodes().len(), 1);
}

// =============================================================================
// 4. check_integrity の実結線
// =============================================================================

#[test]
fn a_board_that_is_already_broken_is_not_built_upon() {
    // 壊れたセーブや、正本から消えたリソースを指したままの盤面。
    // 嘘の上に積むと、壊れている場所が増えるだけで原因が分からなくなる
    let mut broken = Board::default();
    broken.bindings.bind(NodeId(99), vec![id("Ghost")]).unwrap();

    let err = build(&mixed(), &broken, BOARD).unwrap_err();
    let BuildError::BoardDoesNotMatchDocument { problems } = err else {
        panic!("理由が違う: {err}");
    };
    assert_eq!(
        problems,
        [IntegrityProblem::DanglingBinding {
            node: NodeId(99),
            id: id("Ghost"),
        }]
    );
}

#[test]
fn a_plan_from_another_document_is_caught_at_the_door() {
    // 計画は正本を持ち歩かない（`LogicalId` しか持たない）ので、呼び側が取り違えられる。
    // 「起こらないはず」として省くと、盤面が指す先の無いノードが黙って出来上がる
    let other = mixed();
    let plan = plan_import(&other.resources, &catalog()).unwrap();
    let unrelated = doc_from(r#"{"Resources":{"Q9":{"Type":"AWS::SQS::Queue"}}}"#);

    let err = build_board(
        &plan,
        &unrelated,
        &Board::default(),
        BOARD,
        policy(&catalog()),
        &Default::default(),
    )
    .unwrap_err();
    let BuildError::PlanDoesNotMatchDocument {
        only_in_plan,
        only_in_document,
        duplicated,
    } = err
    else {
        panic!("理由が違う: {err}");
    };
    assert_eq!(only_in_plan.len(), 5, "mixed の5件が正本に無い");
    assert_eq!(only_in_document, [id("Q9")], "正本の Q9 が計画に無い");
    assert!(duplicated.is_empty());
}

#[test]
fn a_plan_that_is_missing_a_resource_is_refused() {
    // 計画から ID が欠けていると、そのリソースは placed / already_placed / not_placed のどれにも
    // 入らない——「全リソースを3区分へ必ず分類する」契約が静かに破れる。
    // 後段の整合検査では「計画にある ID が正本に無い」しか見えないので通ってしまう
    let doc = mixed();
    let mut plan = plan_import(&doc.resources, &catalog()).unwrap();
    let dropped = plan.entries.remove(0).logical_id;

    let err = build_board(
        &plan,
        &doc,
        &Board::default(),
        BOARD,
        policy(&catalog()),
        &Default::default(),
    )
    .unwrap_err();
    let BuildError::PlanDoesNotMatchDocument {
        only_in_plan,
        only_in_document,
        ..
    } = err
    else {
        panic!("理由が違う: {err}");
    };
    assert!(only_in_plan.is_empty());
    assert_eq!(only_in_document, [dropped], "欠けたIDを名指しする");
}

#[test]
fn a_plan_with_a_duplicated_id_is_refused_instead_of_panicking() {
    // 重複した計画で `bind` の `expect` が panic しない。落ちるのではなく、どの ID が二重かを返す
    let doc = mixed();
    let mut plan = plan_import(&doc.resources, &catalog()).unwrap();
    let dup = plan.entries[0].clone();
    plan.entries.push(dup.clone());

    let err = build_board(
        &plan,
        &doc,
        &Board::default(),
        BOARD,
        policy(&catalog()),
        &Default::default(),
    )
    .unwrap_err();
    let BuildError::PlanDoesNotMatchDocument { duplicated, .. } = err else {
        panic!("理由が違う: {err}");
    };
    assert_eq!(duplicated, [dup.logical_id]);
}

#[test]
fn a_placeable_entry_without_a_service_is_refused_instead_of_panicking() {
    let doc = mixed();
    let mut plan = plan_import(&doc.resources, &catalog()).unwrap();
    let target = plan
        .entries
        .iter_mut()
        .find(|e| matches!(e.placement, Placement::Placeable { .. }))
        .unwrap();
    target.service = None;
    let logical = target.logical_id.clone();

    assert_eq!(
        build_board(
            &plan,
            &doc,
            &Board::default(),
            BOARD,
            policy(&catalog()),
            &Default::default()
        )
        .unwrap_err(),
        BuildError::PlaceableWithoutService { id: logical }
    );
}

#[test]
fn an_unplaced_resource_is_not_treated_as_a_problem() {
    // 未配置は正常な状態（docs/17 §9-1）。ここで止めると、Listener を含む
    // 実物に近い構成ほど取り込めなくなる
    let built = build(&mixed(), &Board::default(), BOARD).unwrap();
    assert!(!built.report.not_placed.is_empty(), "未配置がある前提");
    // 正本には残っている——捨てていない
    for logical in &built.report.not_placed {
        assert!(
            mixed().resources.contains(&logical.logical_id),
            "{}",
            logical.logical_id
        );
    }
}

// =============================================================================
// 参照を辿った配線（docs/17 §9.3）
// =============================================================================

/// ALB → Listener → TargetGroup → EC2 2台（実物に近い形）。
fn wired_stack() -> IaCDocument {
    doc_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                "LoadBalancerArn":{"Ref":"LoadBalancer1"},
                "DefaultActions":[{"TargetGroupArn":{"Ref":"TargetGroup1"}}]}},
            "TargetGroup1":{"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
                "Targets":[{"Id":{"Ref":"Instance1"}},{"Id":{"Ref":"Instance2"}}]}},
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
            "Instance2":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.small"}}
        }}"#,
    )
}

#[test]
fn the_board_gets_the_edges_the_template_describes() {
    // 取り込んだ直後に線があること。無いと、実物では繋がっている構成が「バラバラの建物」に見える
    let built = build(&wired_stack(), &Board::default(), BOARD).unwrap();
    let node = |logical: &str| built.board.bindings.owner_of(&id(logical)).unwrap();

    assert_eq!(built.report.wired.len(), 2, "{:?}", built.report.wired);
    for target in ["Instance1", "Instance2"] {
        assert!(
            built
                .board
                .graph
                .edges()
                .contains(&(node("LoadBalancer1"), node(target))),
            "LB → {target} の線が無い"
        );
    }
    assert_eq!(built.report.accounted_edges(), 2);
    assert!(built.report.unexpected_targets.is_empty());
}

/// 取り込みの配線は「置く」を通らない（docs/47 §5・性質の確認）。
///
/// 自動配線を消したのは「置いたときに勝手に繋ぐ」ほうで、取り込みの線はテンプレートが書いている
/// 事実（`iac_core::flow` の関係表）。どちらも消すと、実物では繋がっている構成がバラバラになる。
///
/// 通っていたら設計が違う——`build_board` は `CityGraph::place*` を呼ばず、`Board` を組んでから
/// 当てる（`apply_board`）。盤面へ置く操作と取り込みは別の道。
#[test]
fn importing_still_wires_the_board_even_though_placing_never_does() {
    let built = build(&wired_stack(), &Board::default(), BOARD).unwrap();
    assert!(
        !built.board.graph.edges().is_empty(),
        "⚠️ **取り込んだ盤面に線が1本も無い**——配線を消す範囲を広げすぎている（docs/47）"
    );
    assert!(
        !built.report.wired.is_empty(),
        "⚠️ **どの辺がどの関係から来たかの記録まで消えている**"
    );
    // `place` は辺を作らない——同じ盤面を「置いて」組み直しても線はゼロ
    let mut by_hand = game_app::play::design::city::CityGraph::default();
    for (i, node) in built.board.graph.nodes().iter().enumerate() {
        by_hand.place(node.service.clone(), (i as i32, 0));
    }
    assert!(
        by_hand.graph.edges().is_empty(),
        "⚠️ **置く道でも辺が生えている**（docs/47 の前提が崩れた）"
    );
}

#[test]
fn every_edge_carries_the_route_it_came_from() {
    // なぜ繋がっているかを出せないと、勝手に線が引かれたようにしか見えない
    let built = build(&wired_stack(), &Board::default(), BOARD).unwrap();
    for e in &built.report.wired {
        assert_eq!(
            e.path.via,
            [id("Listener1"), id("TargetGroup1")],
            "経由が残っていない"
        );
        assert_eq!(e.path.from, id("LoadBalancer1"));
    }
}

#[test]
fn every_pair_the_traffic_table_can_produce_is_a_legal_role_transition() {
    // fixture 1つでは足りない。表から型レベルで到達可能な主リソースの組をすべて出し、
    // どれもゲームの Role 規則で成立する向きであることを確かめる。
    // 落ちたら、引いた瞬間にシムがリクエストを流せない盤面になる規則が表へ入ったということ
    let catalog = catalog();
    let is_primary = |t: &str| {
        PRIMARY_RESOURCES
            .iter()
            .any(|p| p.provider == "aws" && p.cfn_type == t)
    };
    // 流れの向きに揃えた型レベルの辺
    let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for h in &TRAFFIC_HOPS {
        let (a, b) = match h.direction {
            Direction::Downstream => (h.from_cfn_type, h.to_cfn_type),
            Direction::Upstream => (h.to_cfn_type, h.from_cfn_type),
        };
        next.entry(a).or_default().push(b);
    }
    // 主リソースから、非主リソースだけを通って着ける主リソース
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    for start in next.keys().filter(|t| is_primary(t)) {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut queue = vec![*start];
        while let Some(at) = queue.pop() {
            for child in next.get(at).into_iter().flatten() {
                if !seen.insert(child) {
                    continue;
                }
                if is_primary(child) {
                    pairs.push((start, child));
                } else {
                    queue.push(child);
                }
            }
        }
    }
    // ALB→EC2 / ALB→ASG / ALB→ECS / CloudFront→ALB / API Gateway→Lambda（docs/54 §3.1）の5組。
    // API Gateway→Lambda は2つの道（`Route → Integration` 経由と `Api.Target` の直指し）が
    // 同じ組を作るが、組としては1つ
    assert_eq!(pairs.len(), 5, "{pairs:?}");

    // 接続規則はサービス単位（docs/46 §12）——Role へ畳むと CDN とアプリ層のキャッシュが混ざる
    let def_of = |cfn_type: &str| {
        let service = PRIMARY_RESOURCES
            .iter()
            .find(|p| p.provider == "aws" && p.cfn_type == cfn_type)
            .expect("主リソース")
            .service;
        catalog.service(service).expect("カタログに在る")
    };
    for (from, to) in pairs {
        assert!(
            game_app::board::wiring::can_connect(def_of(from), def_of(to)),
            "{from} → {to} は {:?} → {:?} で繋げない向き",
            def_of(from).role,
            def_of(to).role
        );
    }
}

#[test]
fn the_direction_of_the_edges_makes_sense_for_the_game() {
    // 引いた線がゲームの配線規則で成立する向きになっているか。
    // 逆だと、シムがリクエストを流せない盤面になる
    let built = build(&wired_stack(), &Board::default(), BOARD).unwrap();
    let catalog = catalog();
    assert!(!built.report.wired.is_empty(), "線がある前提");
    for e in &built.report.wired {
        // サービス単位で見る（docs/46 §12）——Role では CDN とアプリ層のキャッシュが見分けられない
        let def = |n: NodeId| {
            catalog
                .resolve(&built.board.graph.node(n).unwrap().service)
                .unwrap()
                .0
        };
        assert!(
            game_app::board::wiring::can_connect(def(e.from), def(e.to)),
            "{} → {} は繋げない向き",
            def(e.from).id,
            def(e.to).id
        );
    }
}

#[test]
fn a_second_import_does_not_draw_the_same_edge_twice() {
    let first = build(&wired_stack(), &Board::default(), BOARD).unwrap();
    let again = build(&wired_stack(), &first.board, BOARD).unwrap();

    assert!(again.report.wired.is_empty(), "二重に引いた");
    assert_eq!(again.report.already_wired.len(), 2);
    assert_eq!(again.board.graph.edges().len(), 2);
}

#[test]
fn a_route_whose_end_is_not_on_the_board_is_reported_not_dropped() {
    // `p4d.24xlarge` はカタログに無いので EC2 が未配置になり、線も引けない——
    // 黙って落とすと、実物では繋がっているのに盤面に何も残らない
    let doc = doc_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                "LoadBalancerArn":{"Ref":"LoadBalancer1"},
                "DefaultActions":[{"TargetGroupArn":{"Ref":"TargetGroup1"}}]}},
            "TargetGroup1":{"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
                "Targets":[{"Id":{"Ref":"Instance1"}}]}},
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).unwrap();

    assert!(built.report.wired.is_empty());
    assert_eq!(built.report.not_wired.len(), 1);
    assert_eq!(built.report.not_wired[0].path.to, id("Instance1"));
    assert_eq!(
        built.report.not_wired[0].reason,
        UnwiredReason::EndpointNotOnBoard {
            id: id("Instance1")
        }
    );
    assert_eq!(
        built.report.accounted_edges(),
        1,
        "どこにも入らない経路を作らない"
    );
    assert!(built.board.graph.edges().is_empty());
}

#[test]
fn a_route_across_regions_is_refused_and_reported() {
    // `Graph::connect` を直に呼ぶと、既存ノードが別リージョンへ移動済みでも海を渡る線が引ける。
    // レイテンシも料金も嘘になるので、手動配線と同じ判定を通す
    let first = build_in(
        &wired_stack(),
        &Board::default(),
        BOARD,
        Some("ap-northeast-1"),
    )
    .unwrap();
    let moved = first.board.bindings.owner_of(&id("Instance1")).unwrap();

    // プレイヤーが1台だけフランクフルトへ引っ越した
    let mut board = first.board.clone();
    board.graph.set_region(moved, Some("eu-central-1".into()));
    // 引っ越しで辺が残るのは既存の挙動。取り込みが新しく引かないことを見たいので落とす
    let lb = board.bindings.owner_of(&id("LoadBalancer1")).unwrap();
    board.graph.disconnect(lb, moved);

    let again = build_in(&wired_stack(), &board, BOARD, Some("ap-northeast-1")).unwrap();
    let cross: Vec<_> = again
        .report
        .not_wired
        .iter()
        .filter(|u| matches!(u.reason, UnwiredReason::CrossRegion { .. }))
        .collect();
    assert_eq!(cross.len(), 1, "{:?}", again.report.not_wired);
    assert_eq!(cross[0].path.to, id("Instance1"));
    assert_eq!(
        cross[0].reason,
        UnwiredReason::CrossRegion {
            from: Some("ap-northeast-1".into()),
            to: Some("eu-central-1".into()),
        }
    );
    assert!(
        !again.board.graph.edges().contains(&(lb, moved)),
        "海を渡る線を引いた"
    );
    // もう1台は同じリージョンなので繋がったまま（一律に止めていない）
    let stay = again.board.bindings.owner_of(&id("Instance2")).unwrap();
    assert!(again.board.graph.edges().contains(&(lb, stay)));
}

#[test]
fn a_global_service_reaches_any_region() {
    // CloudFront は `scope=Global`（エッジ網）なので、どのリージョンのオリジンへも繋げる
    // （docs/07 §10.2-6）。一律に弾くと、実物どおりの構成が盤面で切れる
    let doc = doc_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Distribution1":{"Type":"AWS::CloudFront::Distribution","Properties":{
                "DistributionConfig":{"Origins":[
                    {"DomainName":{"Fn::GetAtt":["LoadBalancer1","DNSName"]}}]}}}
        }}"#,
    );
    let first = build_in(&doc, &Board::default(), BOARD, Some("ap-northeast-1")).unwrap();
    let lb = first.board.bindings.owner_of(&id("LoadBalancer1")).unwrap();

    let mut board = first.board.clone();
    board.graph.set_region(lb, Some("eu-central-1".into()));
    let cf = board.bindings.owner_of(&id("Distribution1")).unwrap();
    board.graph.disconnect(cf, lb);

    let again = build_in(&doc, &board, BOARD, Some("ap-northeast-1")).unwrap();
    assert_eq!(again.report.wired.len(), 1, "{:?}", again.report.not_wired);
    assert!(again.board.graph.edges().contains(&(cf, lb)));
}

#[test]
fn a_document_with_no_routes_draws_nothing() {
    // 経路の規則に当たらない構成では線を作らない（推測しない）
    let built = build(&mixed(), &Board::default(), BOARD).unwrap();
    assert!(built.board.graph.edges().is_empty(), "推測で線を引いた");
    assert_eq!(built.report.accounted_edges(), 0);
}

// =============================================================================
// 端
// =============================================================================

#[test]
fn a_document_with_nothing_placeable_still_succeeds() {
    // 部品と未対応の型だけ。空の盤面が正しい答えで、失敗ではない
    let doc = doc_from(
        r#"{"Resources":{
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener"},
            "Policy1":{"Type":"AWS::SNS::TopicPolicy","Properties":{"PolicyDocument":{},"Topics":[]}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    assert!(built.report.placed.is_empty());
    assert_eq!(built.report.not_placed.len(), 2);
    assert_eq!(built.board.graph.nodes().len(), 0);
    assert!(built.board.bindings.is_empty());
}

#[test]
fn the_role_order_covers_every_role_in_the_catalog() {
    // 並び順の表に `_ =>` を置いていないことの裏取り——Role が増えたら、どこに置くか誰も
    // 決めていないまま末尾へ回る、という壊れ方をさせない。カタログに在る全 Role が実際に置けること
    let catalog = catalog();
    let roles: std::collections::BTreeSet<&str> = catalog
        .services
        .iter()
        .map(|s| match s.role {
            Role::Cache => "Cache",
            Role::LoadBalancer => "LoadBalancer",
            Role::Compute => "Compute",
            Role::Serverless => "Serverless",
            Role::Queue => "Queue",
            Role::Database => "Database",
            Role::Storage => "Storage",
            // docs/56（`eventbridge` が居るので現れる）
            Role::EventRouter => "EventRouter",
            // docs/60（`bedrock` が居るので現れる）
            Role::Inference => "Inference",
            // docs/68（カタログに載せた時点で現れる）
            Role::Observability => "Observability",
        })
        .collect();
    // `Role` の腕の数ではなく、カタログに現れた数——腕を足しただけでは増えず、サービスを載せて増える
    assert_eq!(
        roles.len(),
        10,
        "カタログのRoleが10種でなくなった: {roles:?}"
    );
}

/// 参照で繋がったものは続けて置く（docs/14 §2.4a 契約2）。
///
/// `(Role, LogicalId)` だけで並べると、全部の LB が先頭に固まり、その先の EC2 は盤面の反対側に
/// なる——取り込んだ直後の盤面が読めない。
///
/// 左右どちらへ伸びるかは見ない（契約2）——守るのは「同じ集合が続けて置かれる」だけ。
/// 方向を固定すると、並びの規則を変えたとき作り直しになる。
#[test]
fn things_joined_by_a_reference_are_placed_next_to_each_other() {
    // 2つの独立した構成——それぞれ LB → EC2 が繋がっている。繋がりを見ずに Role で並べると
    // LB・LB・EC2・EC2 の順になり、各構成の LB と EC2 が離れる。
    // Listener と TargetGroup まで書く——`derive_traffic_paths` はその鎖を辿って初めて
    // `Alb → Web` の経路を出す。部品を省くと参照が1本も出ず、集合が作られない
    let doc = doc_from(
        r#"{"Resources":{
          "AlbA": {"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{}},
          "LisA": {"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                     "LoadBalancerArn":{"Ref":"AlbA"},
                     "DefaultActions":[{"Type":"forward","TargetGroupArn":{"Ref":"TgA"}}]}},
          "TgA":  {"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
                     "Targets":[{"Id":{"Ref":"WebA"}}]}},
          "WebA": {"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
          "AlbB": {"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{}},
          "LisB": {"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                     "LoadBalancerArn":{"Ref":"AlbB"},
                     "DefaultActions":[{"Type":"forward","TargetGroupArn":{"Ref":"TgB"}}]}},
          "TgB":  {"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
                     "Targets":[{"Id":{"Ref":"WebB"}}]}},
          "WebB": {"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let cell = |logical: &str| {
        let node = built
            .board
            .bindings
            .owner_of(&id(logical))
            .unwrap_or_else(|| panic!("{logical} が盤面に無い"));
        built.board.positions[&node]
    };
    // 席の順そのものを読む——マス座標の順で代用すると、配り方を変えたときに
    // 契約は守られているのに試験だけ落ちる
    let seats = game_app::iac::build::free_cells(BOARD, &BTreeSet::new());
    let index = |logical: &str| seats.iter().position(|c| *c == cell(logical)).unwrap();

    // A と B が混ざらない——一方の集合が続いてから、もう一方が始まる
    let a: Vec<usize> = ["AlbA", "WebA"].iter().map(|l| index(l)).collect();
    let b: Vec<usize> = ["AlbB", "WebB"].iter().map(|l| index(l)).collect();
    let a_max = *a.iter().max().unwrap();
    let b_min = *b.iter().min().unwrap();
    let b_max = *b.iter().max().unwrap();
    let a_min = *a.iter().min().unwrap();
    assert!(
        a_max < b_min || b_max < a_min,
        "2つの構成が混ざって置かれている（A={a:?} B={b:?}）"
    );
}

/// 同じ入力なら同じ位置（契約3）。書いた順を変えても同じであること。
///
/// 代表元が入力の順で変わると、テンプレートのキー順が変わっただけで盤面の並びが変わる。
/// だから代表はその集合で最小の `LogicalId` にしてある。
///
/// この番人は確率的にしか落ちない——隣接表を `HashMap` へ変える変異では5回中2回だけ落ちた
/// （走査順はプロセスごとに決まる）。落ちなかった回を見て「安定している」と読まないこと。
#[test]
fn the_cells_do_not_depend_on_the_order_the_template_was_written_in() {
    // 参照のある正本で試す——参照が無いと集合が1つも作られず、集合の経路を通らないまま緑になる
    const STACK_A: &str = r#"
          "AlbA": {"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{}},
          "LisA": {"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                     "LoadBalancerArn":{"Ref":"AlbA"},
                     "DefaultActions":[{"Type":"forward","TargetGroupArn":{"Ref":"TgA"}}]}},
          "TgA":  {"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
                     "Targets":[{"Id":{"Ref":"WebA"}}]}},
          "WebA": {"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}"#;
    const STACK_B: &str = r#"
          "AlbB": {"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{}},
          "LisB": {"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                     "LoadBalancerArn":{"Ref":"AlbB"},
                     "DefaultActions":[{"Type":"forward","TargetGroupArn":{"Ref":"TgB"}}]}},
          "TgB":  {"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
                     "Targets":[{"Id":{"Ref":"WebB"}}]}},
          "WebB": {"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}"#;
    let forward = doc_from(&format!("{{\"Resources\":{{{STACK_A},{STACK_B}}}}}"));
    let backward = doc_from(&format!("{{\"Resources\":{{{STACK_B},{STACK_A}}}}}"));
    let a = build(&forward, &Board::default(), BOARD).unwrap();
    let b = build(&backward, &Board::default(), BOARD).unwrap();
    let cells = |built: &game_app::iac::build::Built| -> BTreeMap<LogicalId, (i32, i32)> {
        ["AlbA", "WebA", "AlbB", "WebB"]
            .iter()
            .map(|l| {
                let logical = id(l);
                let node = built.board.bindings.owner_of(&logical).unwrap();
                (logical, built.board.positions[&node])
            })
            .collect()
    };
    assert_eq!(cells(&a), cells(&b), "書いた順で置き場所が変わっている");
}

/// 別の地面なら同じマスを使ってよい（docs/28 §1.7・対の2本目）。
///
/// `a_second_import_does_not_sit_on_the_first` と対。片方だけだと「重ならないこと」を全体で
/// 見てしまい、地面が分かれている意味が消える（同じ構成を2つの地面へ取り込んで比べられない）。
#[test]
fn an_import_into_another_region_may_reuse_the_same_cells() {
    // 東京の地面へ取り込む
    let tokyo = build_in(
        &live_doc("ap-northeast-1"),
        &Board::default(),
        BOARD,
        Some("ap-northeast-1"),
    )
    .unwrap();
    let used: Vec<(i32, i32)> = tokyo.board.positions.values().copied().collect();
    assert!(!used.is_empty(), "東京に何も置かれていない");

    // 同じ盤面へ、別の地面（バージニア既定）としてテンプレートを取り込む。
    // 論理IDは別にする——同じIDが2つの地面に居ることは別の契約（`ExistingBindingInAnotherRegion`）が止める
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    for id_ in ["Q", "Q2"] {
        doc.resources
            .insert(id(id_), IaCResource::new("AWS::SQS::Queue"))
            .unwrap();
    }
    let both = build_in(&doc, &tokyo.board, BOARD, Some("us-east-1")).unwrap();

    let placed: Vec<(i32, i32)> = both
        .report
        .placed
        .iter()
        .map(|(node, _)| both.board.positions[node])
        .collect();
    assert!(!placed.is_empty(), "別の地面に何も置かれていない");
    // 同じマスから詰め直している——別の地面なので東京の占有を避けない
    assert!(
        placed.iter().any(|c| used.contains(c)),
        "別の地面なのに東京の占有を避けている（地面ごとの座標になっていない）: \
         東京={used:?} 別={placed:?}"
    );
}

/// 同じ地面なら、既定リージョン経由でも重ならない。
///
/// `node.region` が `None`（意味上は既定リージョン）のノードと、明示的に同じリージョンを
/// 指定したノードは同じ地面に居る。生の `region` で比べると別の地面に見えて、同じマスに重なる。
#[test]
fn the_default_region_counts_as_the_same_ground() {
    // 既定リージョン＝東京で、テンプレート取り込み（`region` は `None` になる）
    let first = build_in(&mixed(), &Board::default(), BOARD, Some("ap-northeast-1")).unwrap();
    // 同じ既定リージョンへもう一度足す
    let second = build_in(&merged(), &first.board, BOARD, Some("ap-northeast-1")).unwrap();
    let cells: Vec<(i32, i32)> = second.board.positions.values().copied().collect();
    let unique: std::collections::BTreeSet<_> = cells.iter().copied().collect();
    assert_eq!(
        cells.len(),
        unique.len(),
        "同じ地面（既定リージョン）でマスが重なった: {cells:?}"
    );
}

// =============================================================================
// 囲い（docs/28 §2.1）
// =============================================================================

/// 囲いになった VPC / Subnet を「盤面に出なかった」と報せない。
///
/// `not_placed` は「画面に出ていない」を言う枠で、囲いは出ている（残すと嘘を報せる）。
/// かといって黙って消さない——4つ目の区分（`enclosures`）へ入れる。消すと「全リソースを
/// どれかの区分へ必ず分類する」契約が崩れ、どこにも入らないリソースが黙って生まれる。
#[test]
fn a_vpc_that_became_an_enclosure_is_not_reported_as_missing() {
    let doc = doc_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "SubnetA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).unwrap();

    let missing: Vec<&str> = built
        .report
        .not_placed
        .iter()
        .map(|u| u.logical_id.as_str())
        .collect();
    assert!(
        missing.is_empty(),
        "囲いになったのに「盤面に出なかった」と報せている: {missing:?}"
    );
    // 並びは計画の順（依存順）なので集合で比べる
    let enclosed: BTreeSet<LogicalId> = built.report.enclosures.iter().cloned().collect();
    assert_eq!(
        enclosed,
        [id("Vpc"), id("SubnetA")].into_iter().collect(),
        "囲いの区分に入っていない"
    );
    // どこにも入らない行が無い（4区分の合計＝計画の件数）
    assert_eq!(built.report.accounted(), 2);
}

/// まだどこにも載っていない型は、従来どおり未表示として報せる。
///
/// RouteTable・関連付け・Route・IGW・SecurityGroup は囲いにも建物にも関連表示にもなっていない
/// （docs/28 §2.3）。囲いを足したついでに黙って消さない。
#[test]
fn the_related_network_types_are_still_reported_as_not_shown() {
    let doc = doc_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "Rt":{"Type":"AWS::EC2::RouteTable","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "Igw":{"Type":"AWS::EC2::InternetGateway","Properties":{}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).unwrap();

    let missing: BTreeSet<&str> = built
        .report
        .not_placed
        .iter()
        .map(|u| u.logical_id.as_str())
        .collect();
    assert!(
        missing.contains("Rt") && missing.contains("Igw"),
        "関連リソースを黙って報告から消している: {missing:?}"
    );
    assert_eq!(built.report.enclosures, [id("Vpc")], "囲いはVPCだけのはず");
    assert_eq!(built.report.accounted(), 3);
}

/// 囲いになれなかった VPC / Subnet は、勝手に報告から消さない。
///
/// 除外の条件は「実際に囲いになった論理ID」であって、型名やサービスID（`vpc`）ではない。
/// 型名で判定すると、導出が失敗しても「囲いになった」ことにされ、画面に何も出ていないのに
/// 報告も消える——いちばん気付けない形になる。
#[test]
fn a_vpc_that_did_not_become_an_enclosure_stays_in_the_report() {
    use game_app::iac::build::is_drawn_as_enclosure;

    // 導出が空（囲いが1つも作られなかった）状況を直に与える
    let empty: BTreeSet<LogicalId> = BTreeSet::new();
    assert!(
        !is_drawn_as_enclosure(&empty, &id("Vpc")),
        "囲いになっていない VPC を囲いとして扱っている（画面に出ないのに報告も消える）"
    );
    // 囲いになったものは囲いへ
    let made: BTreeSet<LogicalId> = [id("Vpc")].into_iter().collect();
    assert!(is_drawn_as_enclosure(&made, &id("Vpc")));
    // 関係ない型は常に囲いではない
    assert!(!is_drawn_as_enclosure(&made, &id("Rt")));
}

/// 同梱テンプレートを実際に取り込んで、囲いの矩形まで確かめる（docs/28 §2.1.4）。
///
/// GUI へ入力を送る手段が無いので、実機の目視の代わりに取り込み経路そのものを通す。
/// 保証するのは矩形の座標が正しいところまでで、線の見え方までは保証しない。
#[test]
fn the_bundled_vpc_template_produces_the_rects_we_expect() {
    use game_app::play::rendering::enclosures::visible;

    let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json")
        .expect("同梱テンプレートが読めない");
    let doc = doc_from(&json);
    let built = build(&doc, &Board::default(), BOARD).unwrap();

    // ③ RouteTable だけが未表示に残る（VPC/Subnet は残らない）
    let missing: BTreeSet<&str> = built
        .report
        .not_placed
        .iter()
        .map(|u| u.logical_id.as_str())
        .collect();
    assert_eq!(
        missing,
        ["Rt"].into_iter().collect(),
        "未表示の顔ぶれが違う（囲いが混ざっている／関連リソースが消えている）"
    );
    assert_eq!(
        built.report.enclosures.len(),
        4,
        "VPC1つ・Subnet3つが囲いの区分に入っていない"
    );

    // --- 盤面の位置を、画面と同じ引き方で渡す ---
    let cell_of = |id: &LogicalId| {
        built
            .board
            .bindings
            .owner_of(id)
            .and_then(|n| built.board.positions.get(&n).copied())
    };
    let occupied: BTreeSet<(i32, i32)> = built.board.positions.values().copied().collect();
    let got = visible(&doc.resources, cell_of, &occupied);
    let rect = |name: &str| {
        got.iter()
            .find(|p| p.id == id(name))
            .unwrap_or_else(|| panic!("{name} の矩形が無い"))
            .rect
    };

    // ① Subnet が中身を囲み、VPC がその外側
    for (subnet, members) in [
        ("SubnetPublic", vec!["WebA", "WebB"]),
        ("SubnetPrivate", vec!["AppA"]),
    ] {
        let r = rect(subnet);
        for m in &members {
            let at = cell_of(&id(m)).unwrap_or_else(|| panic!("{m} が盤面に無い"));
            assert!(r.contains(at), "{subnet} が {m} {at:?} を囲んでいない");
        }
        let v = rect("Vpc");
        assert!(
            v.contains(r.min) && v.contains(r.max),
            "VPC が {subnet} を囲んでいない"
        );
        // 枠が中身のマスに乗っていない——外接矩形より外に余白がある。
        // 乗ると、線が建物の絵に重なってどこまでが囲いか読めない
        let cells: Vec<(i32, i32)> = members.iter().filter_map(|m| cell_of(&id(m))).collect();
        let lo = (
            cells.iter().map(|c| c.0).min().unwrap(),
            cells.iter().map(|c| c.1).min().unwrap(),
        );
        let hi = (
            cells.iter().map(|c| c.0).max().unwrap(),
            cells.iter().map(|c| c.1).max().unwrap(),
        );
        // 盤面の縁では余白が削れる——矩形は `GLOBAL` 帯へはみ出さないよう盤面へ丸めてあるので、
        // 縁に建物が居るとその側の余白だけ無くなる（建物が外へ出るのではない・上で確かめている）。
        // 建物を押し込んで余白を作る案は採らない——「建物そのものを動かさない」（§2.1.3）に反する。
        let pad_or_edge = |lo_side: i32, r_side: i32, at_edge: bool| at_edge || r_side < lo_side;
        assert!(
            pad_or_edge(lo.0, r.min.0, r.min.0 == 0)
                && pad_or_edge(lo.1, r.min.1, r.min.1 == 0)
                && pad_or_edge(-hi.0, -r.max.0, r.max.0 == BOARD.width - 1)
                && pad_or_edge(-hi.1, -r.max.1, r.max.1 == BOARD.height - 1),
            "{subnet} の枠が中身のマスに乗っている（盤面の縁でもないのに）: 枠 {r:?} 中身 {lo:?}..{hi:?}"
        );
    }

    // ② 空の Subnet が建物に重ならない
    let empty = rect("SubnetEmpty");
    for at in &occupied {
        assert!(
            !empty.contains(*at),
            "空の Subnet が建物のマス {at:?} に重なっている"
        );
    }
}

/// 盤面の建物を全部消しても、VPC の枠どうしが重ならない（docs/28 §4.5）。
///
/// 空の Subnet は 3×3 で空きを探すのに、その親 VPC は 5×5（＋`VPC_GAP`）になる——
/// 候補を置いた後の最終レイアウトを見なければ分からない。GUI へ入力を送る手段が無いので、
/// 撤去の入口（`author::remove`）を全建物へ通して実機の操作を再現する。
#[test]
fn emptying_the_board_does_not_make_the_vpc_frames_overlap() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    use game_app::board::enclosure_layout::VPC_GAP;
    use iac_core::enclosure::EnclosureKind;

    let json = std::fs::read_to_string("../../assets/fixtures/two-vpcs-demo.json")
        .expect("同梱テンプレートが読めない");
    let doc = doc_from(&json);
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let mut city = game_app::play::design::city::CityGraph::default();
    let bindings = city.apply_board(built.board);
    let mut iac = game_app::play::design::document::IaCState {
        document: Some(doc),
        bindings,
        ..Default::default()
    };

    // 建物を全部撤去する
    let mut overrides = game_app::sim_overrides::SimOverrides::default();
    let nodes: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
    for node in nodes {
        game_app::iac::author::remove(
            &mut city,
            &mut iac.document,
            &mut iac.bindings,
            &mut overrides,
            node,
        );
    }
    assert!(city.graph.nodes().is_empty(), "建物が残っている");

    let got = game_app::play::rendering::enclosures::current(&city, &proj, &iac);
    let vpcs: Vec<_> = got
        .iter()
        .filter(|p| p.kind == EnclosureKind::Vpc)
        .collect();
    assert!(vpcs.len() >= 2, "VPC が2つ出ていない: {vpcs:?}");
    let overlaps = |a: game_app::board::enclosure_layout::CellRect,
                    b: game_app::board::enclosure_layout::CellRect| {
        a.min.0 <= b.max.0 && b.min.0 <= a.max.0 && a.min.1 <= b.max.1 && b.min.1 <= a.max.1
    };
    for (i, a) in vpcs.iter().enumerate() {
        for b in &vpcs[i + 1..] {
            // 隣り合うだけでも破線が交差して見える——`VPC_GAP` ぶん離す
            assert!(
                !overlaps(a.rect.grown(VPC_GAP), b.rect),
                "{} {:?} と {} {:?} の枠が重なっている（または隣接している）",
                a.id.as_str(),
                a.rect,
                b.id.as_str(),
                b.rect
            );
        }
    }
    // 空の Subnet どうしも重ならない
    let subnets: Vec<_> = got
        .iter()
        .filter(|p| p.kind == EnclosureKind::Subnet)
        .collect();
    for (i, a) in subnets.iter().enumerate() {
        for b in &subnets[i + 1..] {
            assert!(
                !overlaps(a.rect, b.rect),
                "{} {:?} と {} {:?} の Subnet の枠が重なっている",
                a.id.as_str(),
                a.rect,
                b.id.as_str(),
                b.rect
            );
        }
    }
}

// =============================================================================
// 整列は Subnet を一塊にする（docs/28 §4.4）
// =============================================================================

/// VPC 1つ・Subnet 2つ・各2台・Subnet をまたぐ参照（ALB → 両方の EC2）。
fn two_subnets() -> IaCDocument {
    doc_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "SubnetA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "SubnetB":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "A1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubnetA"}}},
          "A2":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubnetA"}}},
          "B1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubnetB"}}},
          "B2":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubnetB"}}}
        }}"#,
    )
}

fn cell_of(built: &game_app::iac::build::Built, logical: &str) -> (i32, i32) {
    let node = built
        .board
        .bindings
        .owner_of(&id(logical))
        .unwrap_or_else(|| panic!("{logical} が盤面に無い"));
    built.board.positions[&node]
}

/// 同じ Subnet の建物が一塊になる（§4.4）——散らばると囲いの矩形が互いに食い込み、
/// どこに属するかが読めなくなる。
#[test]
fn buildings_of_the_same_subnet_end_up_together() {
    let built = build(&two_subnets(), &Board::default(), BOARD).unwrap();
    let a: Vec<(i32, i32)> = ["A1", "A2"].iter().map(|n| cell_of(&built, n)).collect();
    let b: Vec<(i32, i32)> = ["B1", "B2"].iter().map(|n| cell_of(&built, n)).collect();

    // 塊の中は隣り合う（チェビシェフ距離1）
    let close = |p: (i32, i32), q: (i32, i32)| (p.0 - q.0).abs().max((p.1 - q.1).abs()) <= 1;
    assert!(close(a[0], a[1]), "SubnetA の2台が離れている: {a:?}");
    assert!(close(b[0], b[1]), "SubnetB の2台が離れている: {b:?}");
    // 別の塊とは離れる——余白を足した矩形が食い込まない幅
    for p in &a {
        for q in &b {
            assert!(
                !close(*p, *q),
                "別の Subnet の建物が隣り合っている {p:?} {q:?}"
            );
        }
    }
}

/// 異なる Subnet の矩形が重ならない（§4.4 の目的そのもの）。
#[test]
fn the_rects_of_different_subnets_do_not_overlap() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    use game_app::play::rendering::enclosures;

    let doc = two_subnets();
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let mut city = game_app::play::design::city::CityGraph::default();
    let bindings = city.apply_board(built.board);
    let iac = game_app::play::design::document::IaCState {
        document: Some(doc),
        bindings,
        ..Default::default()
    };
    let shown = enclosures::current(&city, &proj, &iac);
    let subnets: Vec<_> = shown
        .iter()
        .filter(|p| p.kind == iac_core::enclosure::EnclosureKind::Subnet)
        .collect();
    assert!(subnets.len() >= 2, "Subnet の矩形が2つ出ていない");
    for (i, a) in subnets.iter().enumerate() {
        for b in &subnets[i + 1..] {
            let hit = a.rect.min.0 <= b.rect.max.0
                && b.rect.min.0 <= a.rect.max.0
                && a.rect.min.1 <= b.rect.max.1
                && b.rect.min.1 <= a.rect.max.1;
            assert!(
                !hit,
                "{:?} {:?} と {:?} {:?} が重なっている",
                a.id, a.rect, b.id, b.rect
            );
        }
    }
}

/// Subnet をまたぐ参照の線は残る——整列で切らない（§4.4）。
#[test]
fn references_across_subnets_are_not_cut() {
    let doc = doc_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "SubnetA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "SubnetB":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "Lb":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{"Subnets":[{"Ref":"SubnetA"},{"Ref":"SubnetB"}]}},
          "Listener":{"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{"LoadBalancerArn":{"Ref":"Lb"},"DefaultActions":[{"TargetGroupArn":{"Ref":"Tg"}}]}},
          "Tg":{"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{"Targets":[{"Id":{"Ref":"A1"}},{"Id":{"Ref":"B1"}}]}},
          "A1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubnetA"}}},
          "B1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubnetB"}}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let ends = |logical: &str| built.board.bindings.owner_of(&id(logical));
    let (lb, a1, b1) = (
        ends("Lb").expect("ALB が置かれていない"),
        ends("A1").expect("A1 が置かれていない"),
        ends("B1").expect("B1 が置かれていない"),
    );
    let edges = built.board.graph.edges();
    // 別々の Subnet の両方へ線が残る——片方だけになっていない
    for (to, name) in [(a1, "A1"), (b1, "B1")] {
        assert!(
            edges.iter().any(|(f, t)| *f == lb && *t == to),
            "ALB から {name} への線が消えた（整列が線を切っている）"
        );
    }
}

/// 同梱デモを開くと `API Gateway → Lambda` の線が2通りとも出る
/// （docs/54 §9・`assets/fixtures/apigateway-demo.json`）。
///
/// このファイルは実機確認の手順書が名指ししている——中身が腐ると、手順どおり触っても線が出ず、
/// 実装のせいだと誤診するので番人で固定する。
#[test]
fn the_bundled_api_gateway_demo_draws_both_kinds_of_line() {
    let json = std::fs::read_to_string("../../assets/fixtures/apigateway-demo.json")
        .expect("同梱テンプレートが読めない");
    let doc = doc_from(&json);
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let node = |logical: &str| {
        built
            .board
            .bindings
            .owner_of(&id(logical))
            .unwrap_or_else(|| panic!("{logical} が置かれていない"))
    };
    let edges = built.board.graph.edges();
    let has = |from: &str, to: &str| {
        edges
            .iter()
            .any(|(f, t)| *f == node(from) && *t == node(to))
    };

    // 普通の書き方——`Route → Integration → Lambda`（経由地は建物にならない）
    assert!(
        has("OrdersApi", "OrdersFunction"),
        "Route 経由の線が出ていない"
    );
    // クイック作成——`Api.Target` が関数を直接指す
    assert!(
        has("QuickApi", "PingFunction"),
        "クイック作成の線が出ていない"
    );
    // どの Route からも指されていない Integration には線を引かない（docs/54 §9.1）
    assert!(
        !has("OrdersApi", "OrphanFunction"),
        "誰も通らない統合に線が引かれている"
    );
    // `ProtocolType` がそのまま variant になる（`VariantShape::Lookup`）
    assert_eq!(
        built
            .board
            .graph
            .node(node("SocketApi"))
            .unwrap()
            .service
            .variant,
        "websocket"
    );
    assert_eq!(
        built
            .board
            .graph
            .node(node("OrdersApi"))
            .unwrap()
            .service
            .variant,
        "http"
    );
}

/// 同じ入力なら同じ配置——整列は決定的（§4.4・docs/14 §2.4a 契約3）。
#[test]
fn the_same_template_always_seats_the_same_way() {
    let doc = two_subnets();
    let a = build(&doc, &Board::default(), BOARD).unwrap();
    let b = build(&doc, &Board::default(), BOARD).unwrap();
    for name in ["A1", "A2", "B1", "B2"] {
        assert_eq!(cell_of(&a, name), cell_of(&b, name), "{name} の席が揺れる");
    }
}

/// 取り込みは盤面の中央寄りから配る（docs/28 §4.5）。
///
/// `(0,0)` はアイソ投影で菱形の一番上の角——隅に集まると、囲いの矩形が盤面へ丸められて
/// 余白が消え、ラベルまで重なる。
#[test]
fn an_import_lands_near_the_middle_of_the_board() {
    use std::collections::BTreeSet;
    let seats = game_app::iac::build::free_cells(BOARD, &BTreeSet::new());
    let first = seats[0];
    let middle = ((BOARD.width - 1) / 2, (BOARD.height - 1) / 2);
    let far = |c: (i32, i32)| (c.0 - middle.0).abs().max((c.1 - middle.1).abs());
    assert!(
        far(first) <= 1,
        "最初の席が中央から離れている: {first:?}（中央 {middle:?}）"
    );
    // 隅は最後のほう
    let corner = seats.iter().position(|c| *c == (0, 0)).unwrap();
    assert!(
        corner > seats.len() / 2,
        "隅がまだ手前に配られている（{corner} / {}）",
        seats.len()
    );
}

/// 同じ距離のマスは決定的に並ぶ（§4.5）——距離だけで並べると同点の扱いが実装依存になり、
/// 同じ入力で違う配置になる。
#[test]
fn seats_at_the_same_distance_keep_a_stable_order() {
    use std::collections::BTreeSet;
    let a = game_app::iac::build::free_cells(BOARD, &BTreeSet::new());
    let b = game_app::iac::build::free_cells(BOARD, &BTreeSet::new());
    assert_eq!(a, b, "同じ盤面で席の順が揺れる");
    // 重複が無い（同じマスを二度配らない）
    let unique: BTreeSet<(i32, i32)> = a.iter().copied().collect();
    assert_eq!(unique.len(), a.len(), "同じマスを二度配っている");
}

/// 盤面の外（`GLOBAL` 帯）と、埋まっているマスは配らない（§4.5）。
#[test]
fn seats_avoid_the_global_strip_and_anything_already_there() {
    use std::collections::BTreeSet;
    let taken: BTreeSet<(i32, i32)> = [(7, 4), (8, 4)].into_iter().collect();
    let seats = game_app::iac::build::free_cells(BOARD, &taken);
    for c in &seats {
        assert!(
            game_app::play::design::city::is_buildable(*c),
            "建てられないマス {c:?} を配っている（GLOBAL 帯など）"
        );
        assert!(!taken.contains(c), "埋まっているマス {c:?} を配っている");
    }
}

/// VPC 2つ×Subnet 2つずつ・空の Subnet・Subnet の無い VPC。
fn nested_vpcs() -> IaCDocument {
    doc_from(
        r#"{"Resources":{
          "VpcA":{"Type":"AWS::EC2::VPC","Properties":{}},
          "VpcB":{"Type":"AWS::EC2::VPC","Properties":{}},
          "VpcEmpty":{"Type":"AWS::EC2::VPC","Properties":{}},
          "A1":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcA"}}},
          "A2":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcA"}}},
          "AEmpty":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcA"}}},
          "B1":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcB"}}},
          "B2":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcB"}}},
          "HostA1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"A1"}}},
          "HostA2":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"A2"}}},
          "HostB1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"B1"}}},
          "HostB2":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"B2"}}}
        }}"#,
    )
}

/// 取り込んだ盤面の囲いを、画面と同じ1本から引く。
fn shown_enclosures(doc: &IaCDocument) -> Vec<game_app::board::enclosure_layout::PlacedEnclosure> {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    // 並びを見る番人は実物の盤で（docs/52）——16×9 では入らない
    let built = build(doc, &Board::default(), REAL_BOARD).unwrap();
    let mut city = game_app::play::design::city::CityGraph::default();
    let bindings = city.apply_board(built.board);
    let iac = game_app::play::design::document::IaCState {
        document: Some(doc.clone()),
        bindings,
        ..Default::default()
    };
    game_app::play::rendering::enclosures::current(&city, &proj, &iac)
}

fn hits(
    a: game_app::board::enclosure_layout::CellRect,
    b: game_app::board::enclosure_layout::CellRect,
) -> bool {
    a.min.0 <= b.max.0 && b.min.0 <= a.max.0 && a.min.1 <= b.max.1 && b.min.1 <= a.max.1
}

/// 異なる VPC の矩形は重ならない（docs/28 §4.5）——重なると「どちらの VPC の中か」が判別できない。
#[test]
fn the_rects_of_different_vpcs_do_not_overlap() {
    use iac_core::enclosure::EnclosureKind;
    let shown = shown_enclosures(&nested_vpcs());
    let vpcs: Vec<_> = shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Vpc)
        .collect();
    assert!(vpcs.len() >= 2, "VPC の矩形が2つ出ていない");
    for (i, a) in vpcs.iter().enumerate() {
        for b in &vpcs[i + 1..] {
            // 重ならないだけでは足りない——ぴったり隣り合うと、アイソ投影では破線が交差して
            // 見える。1マス以上離れていることを求める
            assert!(
                !hits(a.rect.grown(1), b.rect),
                "{:?} {:?} と {:?} {:?} が隣接している（破線が交差して見える）",
                a.id,
                a.rect,
                b.id,
                b.rect
            );
        }
    }
}

/// Subnet の矩形は、所属する VPC の矩形の中に収まる——はみ出すと、正本では属しているのに
/// 画面では外に居ることになる。
#[test]
fn every_subnet_rect_sits_inside_its_own_vpc_rect() {
    use iac_core::enclosure::{EnclosureKind, enclosures_of};
    let doc = nested_vpcs();
    let shown = shown_enclosures(&doc);
    // 親は正本から引く（矩形から逆算しない）
    let parent: std::collections::BTreeMap<_, _> = enclosures_of(&doc.resources)
        .into_iter()
        .filter_map(|e| e.parent.map(|p| (e.id, p)))
        .collect();
    for sub in shown.iter().filter(|p| p.kind == EnclosureKind::Subnet) {
        let Some(vpc_id) = parent.get(&sub.id) else {
            continue;
        };
        let vpc = shown
            .iter()
            .find(|p| p.id == *vpc_id)
            .unwrap_or_else(|| panic!("{:?} の親 {vpc_id:?} が出ていない", sub.id));
        assert!(
            vpc.rect.contains(sub.rect.min) && vpc.rect.contains(sub.rect.max),
            "{:?} {:?} が親 {:?} {:?} からはみ出している",
            sub.id,
            sub.rect,
            vpc.id,
            vpc.rect
        );
    }
}

/// 同じ VPC の中の Subnet どうしも重ならない。
#[test]
fn subnets_inside_one_vpc_do_not_overlap_each_other() {
    use iac_core::enclosure::{EnclosureKind, enclosures_of};
    let doc = nested_vpcs();
    let shown = shown_enclosures(&doc);
    let parent: std::collections::BTreeMap<_, _> = enclosures_of(&doc.resources)
        .into_iter()
        .filter_map(|e| e.parent.map(|p| (e.id, p)))
        .collect();
    let subs: Vec<_> = shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Subnet)
        .collect();
    for (i, a) in subs.iter().enumerate() {
        for b in &subs[i + 1..] {
            if parent.get(&a.id) != parent.get(&b.id) {
                continue; // 別の VPC どうしは上のテストが見る
            }
            assert!(
                !hits(a.rect, b.rect),
                "同じ VPC の {:?} {:?} と {:?} {:?} が重なっている",
                a.id,
                a.rect,
                b.id,
                b.rect
            );
        }
    }
}

/// Subnet の無い VPC も、空の Subnet も出る（§2.1.3）——消すと「作ったのに画面に無い」になる。
#[test]
fn an_empty_subnet_and_a_vpc_without_subnets_are_still_drawn() {
    let shown = shown_enclosures(&nested_vpcs());
    for name in ["AEmpty", "VpcEmpty"] {
        assert!(
            shown.iter().any(|p| p.id == id(name)),
            "{name} が画面に出ていない"
        );
    }
}

/// 長い名前・空の Subnet・入れ子でもラベルが重ならない（docs/28 §4.6）。
///
/// 点の距離では足りない——長い `LogicalId` は字が横に伸びるので、点が離れていても重なる。
/// 番人は幅を保守的に見積もって矩形で見る。
#[test]
fn the_labels_of_a_template_with_long_names_never_overlap() {
    use game_app::play::rendering::enclosure_labels::{Label, place};
    use game_app::play::ui::theme::{BOARD_LABEL_HALF_WIDTH_PX, wide_guess};
    let wide_guess = |text: &str| wide_guess(text, BOARD_LABEL_HALF_WIDTH_PX);
    use game_app::play::rendering::enclosures::kind_word;

    let json = std::fs::read_to_string("../../assets/fixtures/long-names-demo.json")
        .expect("同梱テンプレートが読めない");
    let doc = doc_from(&json);
    let shown = shown_enclosures(&doc);
    assert!(shown.len() >= 6, "囲いが出そろっていない: {}", shown.len());

    // 画面座標へ落とす（カメラは等倍・原点合わせと見なす——拡大縮小しても相対の重なりは
    // 変わらないので、これで足りる）
    let to_screen = |v: bevy::math::Vec2| (v.x, -v.y);
    let labels: Vec<Label> = shown
        .iter()
        .map(|p| {
            let mid_top = game_app::play::design::city::cell_corner_to_world(
                (p.rect.min.0 + p.rect.max.0) as f32 / 2.0,
                p.rect.min.1 as f32 - 0.5,
            );
            let mid_bottom = game_app::play::design::city::cell_corner_to_world(
                (p.rect.min.0 + p.rect.max.0) as f32 / 2.0,
                p.rect.max.1 as f32 + 0.5,
            );
            Label {
                id: p.id.clone(),
                kind: p.kind,
                top: to_screen(mid_top),
                bottom: to_screen(mid_bottom),
                text: format!("{} {}", kind_word(p.kind), p.id.as_str()),
            }
        })
        .collect();

    let placed = place(&labels, wide_guess);
    assert_eq!(placed.len(), shown.len(), "ラベルが落ちている");
    // 返り値の `rect` を信じない——`place` が幅を無視すると、番人も同じ細い矩形で判定して
    // 通ってしまう。字と置き場所から自分で組み直す
    let rect_of = |p: &game_app::play::rendering::enclosure_labels::PlacedLabel| {
        let w = wide_guess(&p.text);
        game_app::play::rendering::enclosure_labels::ScreenRect {
            min: (
                p.at.0,
                p.at.1 - game_app::play::rendering::enclosure_labels::LINE_H,
            ),
            max: (p.at.0 + w, p.at.1),
        }
    };
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            assert!(
                !rect_of(a).overlaps(&rect_of(b)),
                "ラベルが重なっている: {:?} と {:?}",
                a.text,
                b.text
            );
        }
    }
}

/// VPC 2つ・各1 Subnet・EC2・配列で Subnet を持つ ALB・VPC の外の S3。
fn mixed_membership() -> IaCDocument {
    doc_from(
        r#"{"Resources":{
          "VpcA":{"Type":"AWS::EC2::VPC","Properties":{}},
          "VpcB":{"Type":"AWS::EC2::VPC","Properties":{}},
          "SubA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcA"}}},
          "SubB":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcB"}}},
          "Alb":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{"Subnets":[{"Ref":"SubA"}]}},
          "WebA":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubA"}}},
          "WebB":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubB"}}},
          "Bucket":{"Type":"AWS::S3::Bucket"}
        }}"#,
    )
}

/// どの Subnet にも属さない建物が、Subnet の枠の中に入らない（docs/28 §4.8）。
///
/// ALB は `Subnets`（配列）で持つのでどの Subnet の中身でもない。枠の中に入ると、属していない
/// のに属して見える——「矩形から所属を逆算しない」契約の裏返し。
#[test]
fn a_building_that_belongs_to_no_subnet_never_sits_inside_a_subnet_rect() {
    use iac_core::enclosure::{EnclosureKind, subnet_members};

    let doc = mixed_membership();
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let shown = shown_enclosures(&doc);

    // 所属は正本から引く（矩形から逆算しない）
    let in_a_subnet: BTreeSet<LogicalId> = subnet_members(&doc.resources)
        .into_values()
        .flatten()
        .collect();

    for (logical, _res) in doc.resources.iter() {
        if in_a_subnet.contains(logical) {
            continue;
        }
        let Some(node) = built.board.bindings.owner_of(logical) else {
            continue; // 盤面に出ていない（囲い・関連リソース）
        };
        let at = built.board.positions[&node];
        for sub in shown.iter().filter(|p| p.kind == EnclosureKind::Subnet) {
            assert!(
                !sub.rect.contains(at),
                "{logical:?} はどの Subnet にも属さないのに {:?} の枠 {:?} の中に居る（{at:?}）",
                sub.id,
                sub.rect
            );
        }
    }
}

/// VPC に居る建物が、別の VPC の枠の中に入らない（§4.8）。
///
/// 「自分の VPC の中に居る」は試しても意味が無い——VPC の矩形は中身の外接矩形なので必ず
/// 中に入る（恒真）。意味があるのは他人の VPC に入っていないこと。
#[test]
fn a_building_of_one_vpc_never_sits_inside_another_vpc_rect() {
    use iac_core::enclosure::EnclosureKind;

    let doc = mixed_membership();
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let shown = shown_enclosures(&doc);

    for (vpc, ids) in iac_core::vpc_reach::vpc_members(&doc.resources) {
        for logical in ids {
            let Some(node) = built.board.bindings.owner_of(&logical) else {
                continue;
            };
            let at = built.board.positions[&node];
            for other in shown
                .iter()
                .filter(|p| p.kind == EnclosureKind::Vpc && p.id != vpc)
            {
                assert!(
                    !other.rect.contains(at),
                    "{logical:?}（{vpc:?} の中身）が別の {:?} の枠 {:?} の中に居る（{at:?}）",
                    other.id,
                    other.rect
                );
            }
        }
    }
}

/// 順を変えても、Subnet の枠が外の建物を飲み込まない（§4.8）。
///
/// いまは「Subnet に属するものから先に席を取る」並びなので衝突しにくいが、並べ替えの順に頼った
/// 規則は順を変えた瞬間に破れる。VPC のみの建物を先に置いた場合を直に試す。
#[test]
fn a_subnet_rect_never_swallows_a_building_seated_before_it() {
    use game_app::board::enclosure_layout::{CellRect, SUBNET_PAD};
    use game_app::iac::build::{SeatGroup, free_cells, seat_groups};

    let seats = free_cells(BOARD, &BTreeSet::new());
    // わざと「VPC のみ」を先頭にする
    let groups = vec![
        SeatGroup::VpcOnly(id("VpcA")),
        SeatGroup::Subnet {
            vpc: Some(id("VpcA")),
            subnet: id("SubA"),
        },
        SeatGroup::Subnet {
            vpc: Some(id("VpcA")),
            subnet: id("SubA"),
        },
    ];
    let placed = seat_groups(&seats, &groups).expect("席が足りない");
    // Subnet の矩形＝2件の外接矩形＋余白
    let mut rect = CellRect::cell(placed[1]);
    rect.include(placed[2]);
    let rect = rect.grown(SUBNET_PAD);
    assert!(
        !rect.contains(placed[0]),
        "先に置いた VPC のみの建物 {:?} を Subnet の枠 {rect:?} が飲み込んでいる",
        placed[0]
    );
}

/// どの VPC にも属さない建物は、どの囲いの枠にも入らない（§4.8）。
#[test]
fn a_building_outside_every_vpc_stays_outside_every_rect() {
    let doc = mixed_membership();
    let built = build(&doc, &Board::default(), BOARD).unwrap();
    let shown = shown_enclosures(&doc);

    let node = built
        .board
        .bindings
        .owner_of(&id("Bucket"))
        .expect("S3 が盤面に無い");
    let at = built.board.positions[&node];
    for p in &shown {
        assert!(
            !p.rect.contains(at),
            "VPC の外の S3 が {:?} の枠 {:?} の中に居る（{at:?}）",
            p.id,
            p.rect
        );
    }
}

/// `VpcOnly` と `Loose` が実際に違う場所になる（§4.8）。
///
/// 「自分の VPC の中」は恒真なので、2つの区分で置き場所が変わることを見る:
///
/// - `VpcOnly` … その VPC のすぐそば（Subnet 群の外接矩形＋余白の中）
/// - `Loose` … VPC の枠の外
#[test]
fn a_vpc_only_building_sits_closer_than_a_loose_one() {
    use game_app::board::enclosure_layout::{CellRect, SUBNET_PAD, VPC_PAD};
    use game_app::iac::build::{SeatGroup, free_cells, seat_groups};

    let seats = free_cells(BOARD, &BTreeSet::new());
    let subnet = || SeatGroup::Subnet {
        vpc: Some(id("VpcA")),
        subnet: id("SubA"),
    };
    let placed = seat_groups(
        &seats,
        &[
            subnet(),
            subnet(),
            SeatGroup::VpcOnly(id("VpcA")),
            SeatGroup::Loose,
        ],
    )
    .expect("席が足りない");

    // Subnet 群の外接矩形（VPC の枠はここから1マス外）
    let mut subnets = CellRect::cell(placed[0]);
    subnets.include(placed[1]);
    let vpc = subnets.grown(SUBNET_PAD + VPC_PAD);

    assert!(
        vpc.contains(placed[2]),
        "VPC のみの建物 {:?} が VPC の枠 {vpc:?} の外に出ている",
        placed[2]
    );
    assert!(
        !vpc.contains(placed[3]),
        "どこにも属さない建物 {:?} が VPC の枠 {vpc:?} の中に居る",
        placed[3]
    );
}

/// 密な構成でも、重なるくらいなら組めないと言う（docs/28 §4.8）。
///
/// Subnet を増やし、各 Subnet に建物を複数置き、長い論理IDを使う（1台ずつでは密度の試験に
/// ならない）。見るのは2つだけ:
///
/// 1. 組めたなら、囲いの不変条件（重ならない・親の中）が全部守られている
/// 2. 組めないなら `BoardTooSmall` で止まる——黙って重ねない
#[test]
fn a_dense_template_either_keeps_every_invariant_or_refuses_to_build() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    use iac_core::enclosure::{EnclosureKind, enclosures_of, subnet_members};

    // 何件が実際に組めたかを数える——全部 `BoardTooSmall` で素通りしていたら、
    // この番人は何も試していない（空振り）
    let mut built_count = 0;
    for (subnets, per_subnet) in [(2, 4), (3, 3), (4, 2), (6, 2), (8, 3)] {
        let mut res = String::from(r#""ProductionNetworkVpcForTokyo":{"Type":"AWS::EC2::VPC"},"#);
        for s in 0..subnets {
            res += &format!(
                r#""ProductionSubnetApNortheast1Zone{s}":{{"Type":"AWS::EC2::Subnet","Properties":{{"VpcId":{{"Ref":"ProductionNetworkVpcForTokyo"}}}}}},"#
            );
            for h in 0..per_subnet {
                res += &format!(
                    r#""ProductionWebServerInstanceZone{s}Number{h}":{{"Type":"AWS::EC2::Instance","Properties":{{"SubnetId":{{"Ref":"ProductionSubnetApNortheast1Zone{s}"}}}}}},"#
                );
            }
        }
        res.pop();
        let doc = doc_from(&format!(r#"{{"Resources":{{{res}}}}}"#));

        let built = match build(&doc, &Board::default(), REAL_BOARD) {
            Ok(b) => b,
            // 入りきらないなら「組めない」と言うのが正しい振る舞い
            Err(BuildError::BoardTooSmall { .. }) => continue,
            Err(e) => panic!("{subnets}×{per_subnet}: 想定外の失敗 {e}"),
        };

        built_count += 1;

        // --- 組めたなら、不変条件を全部見る ---
        let mut city = game_app::play::design::city::CityGraph::default();
        let bindings = city.apply_board(built.board.clone());
        let iac = game_app::play::design::document::IaCState {
            document: Some(doc.clone()),
            bindings,
            ..Default::default()
        };
        let shown = game_app::play::rendering::enclosures::current(&city, &proj, &iac);
        let subs: Vec<_> = shown
            .iter()
            .filter(|p| p.kind == EnclosureKind::Subnet)
            .collect();

        // 1. Subnet どうしが重ならない
        for (i, a) in subs.iter().enumerate() {
            for b in &subs[i + 1..] {
                assert!(
                    !hits(a.rect, b.rect),
                    "{subnets}×{per_subnet}: {:?} と {:?} が重なっている",
                    a.id,
                    b.id
                );
            }
        }
        // 2. Subnet は親 VPC の中
        let parent: std::collections::BTreeMap<_, _> = enclosures_of(&doc.resources)
            .into_iter()
            .filter_map(|e| e.parent.map(|p| (e.id, p)))
            .collect();
        for sub in &subs {
            let Some(vpc_id) = parent.get(&sub.id) else {
                continue;
            };
            let vpc = shown
                .iter()
                .find(|p| p.id == *vpc_id)
                .expect("親が出ていない");
            assert!(
                vpc.rect.contains(sub.rect.min) && vpc.rect.contains(sub.rect.max),
                "{subnets}×{per_subnet}: {:?} が親からはみ出している",
                sub.id
            );
        }
        // 3. 中身は自分の Subnet の枠の中、他人の枠の外
        for (subnet, ids) in subnet_members(&doc.resources) {
            let mine = subs
                .iter()
                .find(|p| p.id == subnet)
                .unwrap_or_else(|| panic!("{subnet:?} の矩形が無い"));
            for logical in ids {
                let Some(node) = built.board.bindings.owner_of(&logical) else {
                    continue;
                };
                let at = built.board.positions[&node];
                assert!(
                    mine.rect.contains(at),
                    "{subnets}×{per_subnet}: {logical:?} が自分の {subnet:?} の外に居る"
                );
                for other in subs.iter().filter(|p| p.id != subnet) {
                    assert!(
                        !other.rect.contains(at),
                        "{subnets}×{per_subnet}: {logical:?} が他人の {:?} の枠に入っている",
                        other.id
                    );
                }
            }
        }
    }
    assert!(
        built_count >= 3,
        "組めたのが {built_count} 件しかない——この番人は密度を試せていない"
    );
}

// =============================================================================
// 入りきらないときの報せ（docs/28 §4.10）
// =============================================================================

/// Subnet `subs` 個 × 各 `per` 台のテンプレート。
fn dense_doc(subs: usize, per: usize) -> IaCDocument {
    let mut res = String::from(r#""Vpc":{"Type":"AWS::EC2::VPC"},"#);
    for i in 1..=subs {
        res += &format!(
            r#""S{i}":{{"Type":"AWS::EC2::Subnet","Properties":{{"VpcId":{{"Ref":"Vpc"}}}}}},"#
        );
        for j in 1..=per {
            res += &format!(
                r#""H{i}x{j}":{{"Type":"AWS::EC2::Instance","Properties":{{"SubnetId":{{"Ref":"S{i}"}}}}}},"#
            );
        }
    }
    res.pop();
    doc_from(&format!(r#"{{"Resources":{{{res}}}}}"#))
}

/// 入りきらないときは1つも置かずに止める（docs/28 §4.10）。
///
/// 余白を詰めて無理に入れない——詰めると囲いの枠が重なり、どこに属するかが読めなくなる。
#[test]
fn a_template_that_does_not_fit_leaves_the_board_untouched() {
    let doc = dense_doc(30, 4);
    let before = Board::default();
    let err = build(&doc, &before, BOARD).expect_err("入るはずがない");
    assert!(matches!(err, BuildError::BoardTooSmall { .. }), "{err}");
    // 盤面は指一本触られていない
    assert_eq!(before.positions.len(), 0);
    assert_eq!(before.graph.nodes().len(), 0);
}

/// 「空きが足りない」と「囲いが並べられない」を分けて言う（§4.10）。
///
/// 空きが足りているのに失敗したとき、数字だけ見せると嘘に見える
/// （`needed` より `capacity` が大きいのに入らない）。
#[test]
fn the_reason_says_whether_the_cells_or_the_rects_ran_out() {
    use game_app::iac::build::TooSmallReason;

    // 空きは足りているが、枠を重ねずに並べられない（36個 / 144マス）
    let err = build(&dense_doc(12, 3), &Board::default(), BOARD).expect_err("入るはずがない");
    let BuildError::BoardTooSmall {
        needed,
        capacity,
        reason,
        ..
    } = &err
    else {
        panic!("違う理由で落ちた: {err}");
    };
    assert!(needed < capacity, "この規模は空きが足りているはず");
    assert_eq!(*reason, TooSmallReason::EnclosuresDoNotFit);
    let line = err.to_string();
    assert!(
        line.contains("空きはありますが"),
        "空きが足りているのに数字だけ見せている: {line}"
    );

    // 空きそのものが足りない（160個 / 144マス）
    let err = build(&dense_doc(40, 4), &Board::default(), BOARD).expect_err("入るはずがない");
    let BuildError::BoardTooSmall { reason, .. } = &err else {
        panic!("違う理由で落ちた: {err}");
    };
    assert_eq!(*reason, TooSmallReason::NotEnoughCells);
}

/// どの地面か・次に何をすればよいかを言う（§4.10）。
#[test]
fn the_message_names_the_ground_and_the_next_step() {
    let catalog = catalog();
    let doc = dense_doc(30, 4);
    let plan = plan_import(&doc.resources, &catalog).expect("同梱カタログはAWS");
    let err = build_board(
        &plan,
        &doc,
        &Board::default(),
        BOARD,
        WiringPolicy {
            catalog: &catalog,
            default_region: Some("ap-northeast-1"),
        },
        &Default::default(),
    )
    .expect_err("入るはずがない");
    let line = err.to_string();
    assert!(
        line.contains("ap-northeast-1"),
        "どの地面か分からない: {line}"
    );
    assert!(
        line.contains("地面を広げる"),
        "次に何をすればよいか分からない: {line}"
    );
}

/// 地面を広げれば、同じテンプレートがそのまま入る（§4.10 の受入条件）——
/// 「広げれば入る」と言っておいて広げても入らないなら、報せが嘘になる。
#[test]
fn the_same_template_fits_once_the_ground_is_larger() {
    let doc = dense_doc(12, 3);
    build(&doc, &Board::default(), BOARD).expect_err("いまの地面には入らないはず");

    // 同じテンプレート・同じ手順で、地面だけ広げる
    let bigger = Layout {
        width: 32,
        height: 18,
    };
    let catalog = catalog();
    let plan = plan_import(&doc.resources, &catalog).expect("同梱カタログはAWS");
    build_board(
        &plan,
        &doc,
        &Board::default(),
        bigger,
        WiringPolicy {
            catalog: &catalog,
            default_region: None,
        },
        &Default::default(),
    )
    .expect("広げたのに入らない（報せが嘘になっている）");
}

/// 広げた盤面（32×18）では、以前入らなかった構成が入る（docs/29 受入条件3）。
///
/// `GRID_W`/`GRID_H` を読む——ベタ書きすると定数を変えても追随しない（ほかの試験が小さい盤面を
/// ベタ書きするのは「小さい盤面で再現する」という別の意図・docs/29 §3.3）。
#[test]
fn the_production_board_now_fits_a_dozen_subnets() {
    use game_app::play::design::city::{GRID_H, GRID_W};

    let production = Layout {
        width: GRID_W,
        height: GRID_H,
    };
    let doc = dense_doc(12, 3);
    // いまの盤面では入る
    let catalog = catalog();
    let plan = plan_import(&doc.resources, &catalog).expect("同梱カタログはAWS");
    build_board(
        &plan,
        &doc,
        &Board::default(),
        production,
        WiringPolicy {
            catalog: &catalog,
            default_region: None,
        },
        &Default::default(),
    )
    .expect("広げた盤面に入らない");

    // 16×9 では入らないまま（広げたことが効いている証拠）
    let old = Layout {
        width: 16,
        height: 9,
    };
    build_board(
        &plan,
        &doc,
        &Board::default(),
        old,
        WiringPolicy {
            catalog: &catalog,
            default_region: None,
        },
        &Default::default(),
    )
    .expect_err("16×9 でも入るなら、この番人は何も試していない");
}

// =============================================================================
// サンドボックスの初期ネットワークが本番の経路を通る（docs/33 段1）
// =============================================================================

/// 種まきした文書が、取り込みと同じ経路を通る（docs/33 段1）。
///
/// 「作れた」だけでは足りない——`plan_import` で止まったり、盤面化で落ちたり、書き出しで
/// 往復しなかったりすれば、入場した瞬間に遊べない状態になる。
#[test]
fn the_seeded_network_goes_through_the_real_paths() {
    use game_app::iac::author::sandbox_network;
    use game_app::play::rendering::enclosures::visible;
    use iac_core::enclosure::EnclosureKind;

    let doc = sandbox_network();

    // ① 計画できる（プロバイダ不一致などで止まらない）
    let plan = plan_import(&doc.resources, &catalog()).expect("種まきした文書が計画できない");
    // 囲いは建物として置かれない（docs/28 §2.1）——3件とも囲いの区分へ
    let built = build(&doc, &Board::default(), BOARD).expect("盤面を組めない");
    assert_eq!(
        built.report.enclosures.len(),
        3,
        "VPC1つ・Subnet2つが囲いの区分に入っていない: {:?}",
        built.report.enclosures
    );
    assert!(
        built.board.positions.is_empty(),
        "囲いが建物として置かれている（盤面にノードができた）"
    );
    // 計画の側でも「置ける建物」は0件
    assert_eq!(
        plan.placeable().count(),
        0,
        "囲いが配置計画（置ける候補）に入っている"
    );

    // ② 枠が画面に出る（中身が無くても出す・docs/28 §2.1.3）
    let shown = visible(&doc.resources, |_| None, &BTreeSet::new());
    let vpcs = shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Vpc)
        .count();
    let subnets = shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Subnet)
        .count();
    assert_eq!((vpcs, subnets), (1, 2), "入場直後に枠が3つ出ない");
    // 空の Subnet どうしが重ならない（docs/28 §4.5 の規則がここでも効く）
    let rects: Vec<_> = shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Subnet)
        .map(|p| p.rect)
        .collect();
    let hit = |a: game_app::board::enclosure_layout::CellRect,
               b: game_app::board::enclosure_layout::CellRect| {
        a.min.0 <= b.max.0 && b.min.0 <= a.max.0 && a.min.1 <= b.max.1 && b.min.1 <= a.max.1
    };
    assert!(
        !hit(rects[0], rects[1]),
        "初期ネットワークの Subnet の枠が重なっている: {rects:?}"
    );
    // VPC が両方の Subnet を囲っているように見える——盤面の縁で削れると角や辺を共有し、
    // 入れ子が読めない（docs/28 §2.1.4 ①）
    let v = shown
        .iter()
        .find(|p| p.kind == EnclosureKind::Vpc)
        .expect("VPC の矩形が無い")
        .rect;
    for r in &rects {
        assert!(
            v.min.0 < r.min.0 && v.min.1 < r.min.1 && v.max.0 > r.max.0 && v.max.1 > r.max.1,
            "VPC {v:?} が Subnet {r:?} を囲っているように見えない（辺か角を共有）"
        );
    }

    // ③ 書き出して往復する（docs/17 T1）
    let out = game_app::iac::export::export_cfn_template(
        &doc,
        game_app::iac::export::ExportSource::TemplateOnly,
        // ゲーム内で作った正本は何も失っていない（docs/17）
        &Default::default(),
    )
    .expect("書き出せない");
    let back = doc_from(&out.json);
    assert_eq!(
        back.resources, doc.resources,
        "書き出して取り込み直すと中身が変わる"
    );
}

// =============================================================================
// 兄弟 Subnet は辺も角も共有しない（docs/28 §4.5）
// =============================================================================

/// 同じ VPC の Subnet どうしが隣り合わない（`SUBNET_GAP`）。
///
/// 辺を共有すると、2つの枠が「1つの枠の仕切り」に見える（アイソ投影では隣接した菱形が繋がって
/// 見える・§4.5）。色ではなく空間で分ける——色分けは Subnet が増えるほど割り当ての規則が要り、
/// 線種で分ける表現（§4.7）とも噛み合わない。空の Subnet も同じ規則——席を探す側と配る側の両方で見る。
#[test]
fn sibling_subnets_never_touch_and_the_vpc_wraps_them_all() {
    use game_app::board::enclosure_layout::SUBNET_GAP;
    use game_app::iac::author::sandbox_network;
    use game_app::play::rendering::enclosures::visible;
    use iac_core::enclosure::{EnclosureKind, enclosures_of};

    let touching = |a: game_app::board::enclosure_layout::CellRect,
                    b: game_app::board::enclosure_layout::CellRect| {
        let a = a.grown(SUBNET_GAP);
        a.min.0 <= b.max.0 && b.min.0 <= a.max.0 && a.min.1 <= b.max.1 && b.min.1 <= a.max.1
    };

    // 種まきした初期ネットワーク（建物が1つも無い＝空の Subnet どうし）
    let seeded = sandbox_network();
    let mut cases: Vec<(String, iac_core::IaCDocument, _, _)> = vec![(
        "初期 Sandbox".to_string(),
        seeded.clone(),
        BTreeMap::new(),
        BTreeSet::new(),
    )];
    // 同梱フィクスチャ（中身のある Subnet が複数ある構成）
    for name in ["enclosure-demo.json", "long-names-demo.json"] {
        let json = std::fs::read_to_string(format!("../../assets/fixtures/{name}")).unwrap();
        let doc = doc_from(&json);
        let built = build(&doc, &Board::default(), BOARD)
            .unwrap_or_else(|e| panic!("{name}: 盤面を組めない: {e:?}"));
        let at: BTreeMap<LogicalId, (i32, i32)> = doc
            .resources
            .iter()
            .filter_map(|(id, _)| {
                built
                    .board
                    .bindings
                    .owner_of(id)
                    .and_then(|n| built.board.positions.get(&n).copied())
                    .map(|c| (id.clone(), c))
            })
            .collect();
        let occ: BTreeSet<(i32, i32)> = built.board.positions.values().copied().collect();
        cases.push((name.to_string(), doc, at, occ));
    }

    for (name, doc, at, occ) in cases {
        let shown = visible(&doc.resources, |id| at.get(id).copied(), &occ);
        let parents: BTreeMap<LogicalId, Option<LogicalId>> = enclosures_of(&doc.resources)
            .into_iter()
            .map(|e| (e.id, e.parent))
            .collect();
        let subnets: Vec<_> = shown
            .iter()
            .filter(|p| p.kind == EnclosureKind::Subnet)
            .collect();
        assert!(subnets.len() >= 2, "{name}: Subnet が2つ以上出ていない");

        // ① 兄弟は辺も角も共有しない
        for (i, a) in subnets.iter().enumerate() {
            for b in &subnets[i + 1..] {
                if parents.get(&a.id) != parents.get(&b.id) {
                    continue; // 別の VPC は `VPC_GAP` の担当
                }
                assert!(
                    !touching(a.rect, b.rect),
                    "{name}: 兄弟 Subnet が隣り合っている {} {:?} / {} {:?}",
                    a.id.as_str(),
                    a.rect,
                    b.id.as_str(),
                    b.rect
                );
            }
        }

        // ② VPC はその全体を外側から囲む
        //
        // 盤面の縁で削れた側だけは例外（`clamped` の契約・docs/28 §2.1.4）——建物が縁に置かれると、
        // Subnet の矩形は縁から始まり、親の VPC は盤面の外へ出られないので辺を共有する。
        // 建物を動かして余白を作る案は採らない（§2.1.3）。席で直せる範囲（空の囲い）は
        // `the_vpc_of_an_empty_subnet_visibly_surrounds_it` が別に固定している
        for v in shown.iter().filter(|p| p.kind == EnclosureKind::Vpc) {
            for s in subnets
                .iter()
                .filter(|s| parents.get(&s.id) == Some(&Some(v.id.clone())))
            {
                let edge = |a: i32, b: i32, at_edge: bool| at_edge || a < b;
                assert!(
                    edge(v.rect.min.0, s.rect.min.0, v.rect.min.0 == 0)
                        && edge(v.rect.min.1, s.rect.min.1, v.rect.min.1 == 0)
                        && edge(
                            -v.rect.max.0,
                            -s.rect.max.0,
                            v.rect.max.0 == BOARD.width - 1
                        )
                        && edge(
                            -v.rect.max.1,
                            -s.rect.max.1,
                            v.rect.max.1 == BOARD.height - 1
                        ),
                    "{name}: VPC {} {:?} が子 {} {:?} を外側から囲っていない（盤面の縁でもないのに）",
                    v.id.as_str(),
                    v.rect,
                    s.id.as_str(),
                    s.rect
                );
            }
        }
    }
}

/// 取り込んだ ASG の台数が、シムまで届く（docs/43 段2 の受入条件1）。
///
/// 端から端まで1本で見る——JSON → 取り込み → 盤面 → `Node.elastic`。途中の関数を1つずつ
/// 試すだけでは、繋がっていないことに気づけない（docs/38・docs/30）。
#[test]
fn the_unit_range_of_an_imported_auto_scaling_group_reaches_the_simulation() {
    let doc = doc_from(
        r#"{"Resources":{
            "Fleet":{"Type":"AWS::AutoScaling::AutoScalingGroup",
                     "Properties":{"MinSize":"2","MaxSize":"17","DesiredCapacity":"9"}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).expect("組み上がる");
    let node = built
        .board
        .graph
        .nodes()
        .iter()
        .find(|n| n.service.service == "asg")
        .expect("ASG が盤面に出ていない");
    let elastic = node
        .elastic
        .as_ref()
        .expect("⚠️ **正本の台数がノードへ届いていない**");
    assert_eq!(
        (elastic.min_units, elastic.max_units),
        (2, 17),
        "⚠️ **カタログの 1..6 のままである**"
    );
    assert_eq!(
        node.start_units,
        Some(9),
        "⚠️ **DesiredCapacity が開始台数になっていない**"
    );
    // 方式と速さはカタログのまま（docs/43 §5.2・§5.3——`TargetValue` は読まない）
    assert_eq!(elastic.target_util, 0.7);
    assert_eq!(elastic.scale_per_min, 1);
}

/// 読めない範囲は、ぜんぶカタログへ戻る（docs/43 §5.5）——混ぜない。
#[test]
fn a_half_readable_range_falls_back_to_the_catalog_as_a_whole() {
    let doc = doc_from(
        r#"{"Resources":{
            "Fleet":{"Type":"AWS::AutoScaling::AutoScalingGroup",
                     "Properties":{"MinSize":"5","MaxSize":{"Ref":"MaxParam"}}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).expect("組み上がる");
    let node = built
        .board
        .graph
        .nodes()
        .iter()
        .find(|n| n.service.service == "asg")
        .expect("ASG が盤面に出ていない");
    let elastic = node.elastic.as_ref().expect("台数が付いていない");
    assert_eq!(
        (elastic.min_units, elastic.max_units),
        (1, 6),
        "⚠️ **正本の min(5) とカタログの max(6) が混ざった**——その組は誰も書いていない"
    );
}

/// 範囲を戻したら診断に出る（docs/43 段3）——なぜカタログ既定なのかが読める。
///
/// 端から端まで1本で見る——JSON → 取り込み → 射影 → 診断。
#[test]
fn falling_back_to_the_catalog_range_shows_up_as_a_diagnostic() {
    let doc = doc_from(
        r#"{"Resources":{
            "Fleet":{"Type":"AWS::AutoScaling::AutoScalingGroup",
                     "Properties":{"MinSize":"5","MaxSize":{"Ref":"MaxParam"}}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).expect("組み上がる");
    let state = game_app::play::design::document::IaCState {
        document: Some(doc),
        reservations: built.reservations,
        ..Default::default()
    };
    let found: Vec<_> = game_app::play::diagnostics::collect(&state, None)
        .into_iter()
        .filter(|d| d.message.contains("MaxSize"))
        .collect();
    assert_eq!(found.len(), 1, "診断が出ていない: {found:?}");
    assert!(
        found[0].message.contains("参照式"),
        "理由が読めない: {}",
        found[0].message
    );
}

/// 正本から採れたときは診断を出さない——常に1件出る状態にしない。
#[test]
fn a_range_taken_from_the_source_reports_nothing() {
    let doc = doc_from(
        r#"{"Resources":{
            "Fleet":{"Type":"AWS::AutoScaling::AutoScalingGroup",
                     "Properties":{"MinSize":"2","MaxSize":"17"}}
        }}"#,
    );
    let built = build(&doc, &Board::default(), BOARD).expect("組み上がる");
    let state = game_app::play::design::document::IaCState {
        document: Some(doc),
        reservations: built.reservations,
        ..Default::default()
    };
    assert!(
        !game_app::play::diagnostics::collect(&state, None)
            .iter()
            .any(|d| d.message.contains("台数")),
        "⚠️ **正常なのに診断が出ている**"
    );
}

/// 実機確認用のフィクスチャが、狙った形になっている（docs/43 段3）——実機で「出ない」ときに、
/// フィクスチャと画面のどちらが悪いか区別できるよう、先にここで固定しておく。
#[test]
fn the_fixtures_for_the_real_machine_check_show_what_they_promise() {
    // A: すべて読める → 3行とも正本・診断なし
    let a = doc_from(
        &std::fs::read_to_string("../../assets/fixtures/asg-units-readable.json")
            .expect("A が読めない"),
    );
    let built = build(&a, &Board::default(), BOARD).expect("組み上がる");
    let u = built
        .reservations
        .derived_units
        .first()
        .expect("A: 台数の報告が無い");
    assert!(u.range_line().contains("2～17") && u.range_line().contains("設計図"));
    assert!(u.start_line().contains("9 台") && u.start_line().contains("設計図"));
    assert_eq!(u.fallback_line(), None, "A: 診断が出てしまう");

    // B: MaxSize も DesiredCapacity も参照式 → どの行も「正本」と言わない
    let b = doc_from(
        &std::fs::read_to_string("../../assets/fixtures/asg-units-unreadable.json")
            .expect("B が読めない"),
    );
    let built = build(&b, &Board::default(), BOARD).expect("組み上がる");
    let u = built
        .reservations
        .derived_units
        .first()
        .expect("B: 台数の報告が無い");
    assert!(
        u.range_line().contains("カタログ既定") && u.range_line().contains("1～6"),
        "B の範囲: {}",
        u.range_line()
    );
    assert!(
        !u.start_line().contains("設計図"),
        "⚠️ **B の開始行が「正本」と言っている**: {}",
        u.start_line()
    );
    assert!(
        u.fallback_line()
            .is_some_and(|l| l.contains("MaxSize") && l.contains("参照式")),
        "B: 診断の理由が出ない"
    );
}

/// 同梱デモを開くと、権限の印が出る建物と出ない建物が並ぶ
/// （docs/55 §11・`assets/fixtures/iam-demo.json`）。
///
/// 実機確認の手順書が名指ししているファイルなので、中身が腐らないよう番人で固定する。
#[test]
fn the_bundled_iam_demo_shows_who_is_missing_a_permission() {
    use iac_core::relation::{BadgeLevel, permission_problems};

    let json = std::fs::read_to_string("../../assets/fixtures/iam-demo.json")
        .expect("同梱テンプレートが読めない");
    let doc = doc_from(&json);
    let props = &doc.resources;
    let badge = |logical: &str| {
        let id = id(logical);
        let cfn_type = &props.get(&id).expect("居る").cfn_type;
        // いちばん強い理由（`Required` が1件でも在れば `Required`）
        let problems = permission_problems(props, &id, cfn_type);
        if problems.is_empty() {
            None
        } else if problems.iter().any(|p| p.level == BadgeLevel::Required) {
            Some(BadgeLevel::Required)
        } else {
            Some(BadgeLevel::Expected)
        }
    };

    // 印が出る
    assert_eq!(
        badge("MissingRoleFunction"),
        Some(BadgeLevel::Required),
        "Role の無い Lambda に印が出ていない"
    );
    assert_eq!(
        badge("WrongShapeFunction"),
        Some(BadgeLevel::Required),
        "⚠️ **`Ref`（名前）で ARN の欄を埋めた Lambda に印が出ていない**"
    );
    assert_eq!(
        badge("NoProfileInstance"),
        Some(BadgeLevel::Expected),
        "プロファイルの無い EC2 に印が出ていない"
    );

    // 印が出ない
    assert_eq!(badge("GoodFunction"), None, "正しい Lambda に印が出ている");
    assert_eq!(
        badge("ExternalRoleFunction"),
        None,
        "⚠️ **外部 ARN は正当**なのに印が出ている"
    );
    assert_eq!(
        badge("WithProfileInstance"),
        None,
        "プロファイルを指した EC2 に印が出ている"
    );
    assert_eq!(badge("PlainBucket"), None, "IAM と無縁の建物に印が出ている");
    // IAM そのものにも出ない（建物にならないので画面には出ないが、判定でも出さない）
    assert_eq!(badge("ExecRole"), None, "Role 自身に印が出ている");

    // ポリシーの要約が読める（読めないと「読めませんでした」になる）
    let summary = |logical: &str, property: &str| {
        let v = props
            .get(&id(logical))
            .and_then(|r| r.props()?.get(property))
            .expect("値が在る");
        iac_core::policy::summarize(v)
    };
    assert_eq!(
        summary("ExecRole", "AssumeRolePolicyDocument").line(),
        "※ 1文・許可1・拒否0・sts:AssumeRole"
    );
    // 裏返しの形が在ることを言う
    let read = summary("ReadBucketPolicy", "PolicyDocument");
    assert!(read.line().contains("2文・許可1・拒否1"), "{}", read.line());
    assert!(read.line().contains("NotAction"), "{}", read.line());
}

// =============================================================================
// イベント辺を正本から復元する（docs/56 §4.3・段4b）
// =============================================================================

/// `Rule.Targets` から線が出る——取り込んだ規則が配り先へ繋がっていること。
#[test]
fn a_rule_is_wired_to_the_targets_it_names() {
    let json = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "ScheduleExpression":"rate(5 minutes)",
            "Targets":[
                {"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}},
                {"Id":"t2","Arn":{"Fn::GetAtt":["Q1","Arn"]}}
            ]
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}},
        "Q1":{"Type":"AWS::SQS::Queue","Properties":{}}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let node = |logical: &str| built.board.bindings.owner_of(&id(logical)).expect(logical);
    let (r, f, q) = (node("Rule1"), node("Fn1"), node("Q1"));
    assert!(
        built.board.graph.targets_of(r).any(|t| t == f),
        "⚠️ **関数へ繋がっていない**"
    );
    assert!(
        built.board.graph.targets_of(r).any(|t| t == q),
        "⚠️ **キューへ繋がっていない**"
    );
    // 配り先が2つでも、1つあたりは1倍（分けるのではなく生まれる）
    assert_eq!(built.board.graph.edge_spec(r, f).calls_per_request, 1.0);
    assert_eq!(built.board.graph.edge_spec(r, q).calls_per_request, 1.0);
}

/// 同じ相手を2度指したら2倍発火する（docs/56 §4.3）——盤面まで届いていること。
#[test]
fn two_targets_on_the_same_function_reach_the_board_as_a_doubled_edge() {
    let json = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Targets":[
            {"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}},
            {"Id":"t2","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}
        ]}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let r = built.board.bindings.owner_of(&id("Rule1")).unwrap();
    let f = built.board.bindings.owner_of(&id("Fn1")).unwrap();
    assert_eq!(
        built.board.graph.edge_spec(r, f).calls_per_request,
        2.0,
        "⚠️ **畳んだ数が盤面まで届いていない**（2つ書いたのに1つぶんしか流れない）"
    );
}

/// S3 の通知も同じ器で線になる（docs/56 §2）。
#[test]
fn a_bucket_notification_is_wired_by_the_same_container() {
    let json = r#"{"Resources":{
        "Bucket1":{"Type":"AWS::S3::Bucket","Properties":{
            "NotificationConfiguration":{"LambdaConfigurations":[
                {"Event":"s3:ObjectCreated:*","Function":{"Fn::GetAtt":["Fn1","Arn"]}}
            ]}
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let b = built.board.bindings.owner_of(&id("Bucket1")).unwrap();
    let f = built.board.bindings.owner_of(&id("Fn1")).unwrap();
    assert!(
        built.board.graph.targets_of(b).any(|t| t == f),
        "⚠️ **S3 の通知から線が出ていない**（順位6a はここへ吸収した）"
    );
}

/// `Targets` を消した正本を取り込み直したら、線も消えている。
///
/// `EventBinding` は保存された関係表ではなく派生値（docs/56 §4.3）——取り込み時だけ作ると
/// 「消したのに線が残る」。`connect` は既存の辺を弾くので、既に線が在る盤面へ組み直さないと
/// 消えたことに気付けない——そこを実際に通す。
#[test]
fn removing_the_targets_and_importing_again_leaves_no_edge() {
    let with = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Targets":[
            {"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}
        ]}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let without = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let built = build(
        &import_cfn_template(with).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    let r = built.board.bindings.owner_of(&id("Rule1")).unwrap();
    let f = built.board.bindings.owner_of(&id("Fn1")).unwrap();
    assert!(
        built.board.graph.targets_of(r).any(|t| t == f),
        "前提が崩れている"
    );

    // 既存の盤面へ組み直す——`Board::default()` だと消すべき辺が無く、消し忘れを通らない
    let again = build(
        &import_cfn_template(without).unwrap().document,
        &built.board,
        REAL_BOARD,
    )
    .unwrap();
    let r2 = again.board.bindings.owner_of(&id("Rule1")).unwrap();
    let f2 = again.board.bindings.owner_of(&id("Fn1")).unwrap();
    assert!(
        !again.board.graph.targets_of(r2).any(|t| t == f2),
        "⚠️ **消したのに線が残っている**"
    );
}

/// 配り先の隣に置く（docs/14 §2.4a 契約2）——規則と配り先が同じ集合であること。
///
/// 交差させて試す（`Rule1 → Fn2` と `Rule2 → Fn1`）——素直に対応させると、席の順（Serverless の
/// 次が EventRouter）だけで隣に来てしまい、材料からイベント辺を外す変異が鳴らない。
#[test]
fn a_rule_is_placed_near_what_it_delivers_to() {
    let json = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Targets":[
            {"Id":"t1","Arn":{"Fn::GetAtt":["Fn2","Arn"]}}
        ]}},
        "Rule2":{"Type":"AWS::Events::Rule","Properties":{"Targets":[
            {"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}
        ]}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}},
        "Fn2":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let cell = |logical: &str| {
        let n = built.board.bindings.owner_of(&id(logical)).expect(logical);
        *built.board.positions.get(&n).expect("置いた場所が分かる")
    };
    let dist = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() + (a.1 - b.1).abs();
    let (r1, r2, f1, f2) = (cell("Rule1"), cell("Rule2"), cell("Fn1"), cell("Fn2"));
    assert!(
        dist(r1, f2) < dist(r1, f1),
        "⚠️ **Rule1 の配り先は Fn2 なのに Fn1 のほうが近い**（{r1:?} / Fn1={f1:?} / Fn2={f2:?}）"
    );
    assert!(
        dist(r2, f1) < dist(r2, f2),
        "⚠️ **Rule2 の配り先は Fn1 なのに Fn2 のほうが近い**（{r2:?} / Fn1={f1:?} / Fn2={f2:?}）"
    );
}

/// スケジュールが取り込みで盤面へ届く（docs/56 §5・段5）。
#[test]
fn a_rate_expression_reaches_the_board_as_an_event_inflow() {
    let json = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "ScheduleExpression":"rate(1 minute)",
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let r = built.board.bindings.owner_of(&id("Rule1")).unwrap();
    let node = built
        .board
        .graph
        .nodes()
        .iter()
        .find(|n| n.id == r)
        .unwrap();
    assert_eq!(
        node.schedule_rps,
        Some(1.0 / 60.0),
        "⚠️ **取り込みの入口で射影を通していない**（編集の側だけ直した？）"
    );
}

/// `cron(...)` では量を入れない——0 にもしない（docs/56 §5）。
#[test]
fn a_cron_expression_puts_no_number_on_the_board() {
    let json = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "ScheduleExpression":"cron(0 12 * * ? *)"
        }}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let r = built.board.bindings.owner_of(&id("Rule1")).unwrap();
    let node = built
        .board
        .graph
        .nodes()
        .iter()
        .find(|n| n.id == r)
        .unwrap();
    assert_eq!(
        node.schedule_rps, None,
        "⚠️ **読めない式に数を入れている**（0 は「動かない」という嘘）"
    );
    // 報告には出る——黙って落とさない
    assert_eq!(built.reservations.schedules.len(), 1);
}

/// 撤去は正本から導いた辺だけ——手で引いた線は巻き添えにしない。
///
/// `S3 → Rule` は正本から復元できない（`EventBridgeConfiguration` が宛先を書かない）ので、
/// 手で引くしかない（docs/56 §8.4）。区別なしに全部消すと、その線が取り込みのたびに消える。
#[test]
fn a_hand_drawn_event_edge_survives_an_import_that_removes_the_derived_one() {
    let with = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Targets":[
            {"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}
        ]}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}},
        "Bucket1":{"Type":"AWS::S3::Bucket","Properties":{}}
    }}"#;
    let without = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}},
        "Bucket1":{"Type":"AWS::S3::Bucket","Properties":{}}
    }}"#;
    let mut built = build(
        &import_cfn_template(with).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    let b = built.board.bindings.owner_of(&id("Bucket1")).unwrap();
    let r = built.board.bindings.owner_of(&id("Rule1")).unwrap();
    let f = built.board.bindings.owner_of(&id("Fn1")).unwrap();
    // 手で引く（`S3 → EventBridge` は正本に書けない）
    assert!(built.board.graph.connect(b, r), "前提: 手で引ける");
    assert!(
        !built.board.graph.is_derived(b, r),
        "⚠️ **手で引いた辺に導出の印が付いている**"
    );
    assert!(
        built.board.graph.is_derived(r, f),
        "⚠️ **正本から引いた辺に印が付いていない**"
    );

    let again = build(
        &import_cfn_template(without).unwrap().document,
        &built.board,
        REAL_BOARD,
    )
    .unwrap();
    let (b2, r2, f2) = (
        again.board.bindings.owner_of(&id("Bucket1")).unwrap(),
        again.board.bindings.owner_of(&id("Rule1")).unwrap(),
        again.board.bindings.owner_of(&id("Fn1")).unwrap(),
    );
    assert!(
        again.board.graph.targets_of(b2).any(|t| t == r2),
        "⚠️ **手で引いた線まで消している**"
    );
    assert!(
        !again.board.graph.targets_of(r2).any(|t| t == f2),
        "⚠️ **正本から消えた線が残っている**"
    );
    // 黙って消さない——減ったことは報告に出す
    assert_eq!(
        again
            .report
            .unwired_stale
            .iter()
            .map(|e| (e.from, e.to))
            .collect::<Vec<_>>(),
        vec![(r2, f2)]
    );
    // 名前まで載っている——画面に出すのは名前のほう
    assert_eq!(
        again.report.unwired_stale[0].label(),
        "Rule1 → Fn1",
        "⚠️ **何が消えたか読めない文言になっている**"
    );
}

/// 同期の経路は撤去しない（この段の範囲外・docs/56 §10）。
///
/// 印は導出辺すべてに付くが、撤去する方針はイベント辺だけ。広げるなら `ALB → EC2` が消える形
/// まで通しで確かめること——ここが緑のまま広げると、既存の取り込みが黙って線を失う。
#[test]
fn a_derived_traffic_path_is_marked_but_not_yet_retired() {
    let with = r#"{"Resources":{
        "Api1":{"Type":"AWS::ApiGatewayV2::Api","Properties":{
            "Name":"api","ProtocolType":"HTTP","Target":{"Fn::GetAtt":["Fn1","Arn"]}
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let without = r#"{"Resources":{
        "Api1":{"Type":"AWS::ApiGatewayV2::Api","Properties":{"Name":"api","ProtocolType":"HTTP"}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let built = build(
        &import_cfn_template(with).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    let a = built.board.bindings.owner_of(&id("Api1")).unwrap();
    let f = built.board.bindings.owner_of(&id("Fn1")).unwrap();
    assert!(
        built.board.graph.is_derived(a, f),
        "⚠️ **印が付いていない**"
    );

    let again = build(
        &import_cfn_template(without).unwrap().document,
        &built.board,
        REAL_BOARD,
    )
    .unwrap();
    let a2 = again.board.bindings.owner_of(&id("Api1")).unwrap();
    let f2 = again.board.bindings.owner_of(&id("Fn1")).unwrap();
    assert!(
        again.board.graph.targets_of(a2).any(|t| t == f2),
        "⚠️ **同期の経路まで撤去している**（この段では撤去しないと決めた——\
         広げるなら docs/56 §10 の積み残しを外し、通しで確かめること）"
    );
}

/// 撤去した線が画面の文言まで届く（docs/56 §4.3）。
///
/// `unwired_stale` を積んでも、文言へ変換する側が読んでいなければ利用者には何も出ない——
/// 報告に在ることだけを見ず、`summarize` まで通す。
///
/// `import_template`（ファイルを落とす道）では作れない——併合は同じ論理IDを許さない
/// （`LogicalIdCollision`）。撤去が実際に走るのは、既存盤面へ組み直す道（上書きの確定・`sim_override`）。
#[test]
fn the_retired_edge_reaches_the_screen_text() {
    use game_app::play::ui::windows::import::summarize;
    let with = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Targets":[
            {"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}
        ]}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let without = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let built = build(
        &import_cfn_template(with).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    // 1回目には出ない——消えた線が無いのに節を出すと、本当に出たとき埋もれる
    assert!(
        summarize(&built.report, &Default::default(), None)
            .iter()
            .all(|(h, _)| !h.contains("外した線")),
        "⚠️ **消えた線が無いのに節が出ている**"
    );

    let again = build(
        &import_cfn_template(without).unwrap().document,
        &built.board,
        REAL_BOARD,
    )
    .unwrap();
    let sections = summarize(&again.report, &Default::default(), None);
    let retired = sections
        .iter()
        .find(|(h, _)| h.contains("外した線"))
        .unwrap_or_else(|| {
            panic!(
                "⚠️ **撤去した線が画面に出ていない**（節: {:?}）",
                sections.iter().map(|(h, _)| h).collect::<Vec<_>>()
            )
        });
    assert!(retired.0.contains('1'), "本数が出ていない: {}", retired.0);
    // 名前で言う——`NodeId(3) → NodeId(5)` では何が消えたか分からない
    assert!(
        retired
            .1
            .iter()
            .any(|l| l.contains("Rule1") && l.contains("Fn1")),
        "⚠️ **どの線が消えたか読めない**: {:?}",
        retired.1
    );
}

/// 同梱の EventBridge デモが、この回で入れた判断を一通り出す
/// （docs/56 §11・`assets/fixtures/eventbridge-demo.json`）。
///
/// 実機確認の手順書が名指ししているファイルなので、中身が腐らないよう番人で固定する。
#[test]
fn the_bundled_eventbridge_demo_shows_every_judgement_of_this_round() {
    use iac_core::rule::{PatternSummary, RuleProblem, rule_problems, summarize_pattern};

    let json = std::fs::read_to_string("../../assets/fixtures/eventbridge-demo.json")
        .expect("同梱テンプレートが読めない");
    let doc = doc_from(&json);
    let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
    let node = |logical: &str| built.board.bindings.owner_of(&id(logical)).expect(logical);
    let res = |logical: &str| doc.resources.get(&id(logical));

    // --- 配る（fan-out）---
    let (fan, worker, jobs) = (node("FanOutRule"), node("Worker"), node("Jobs"));
    assert!(
        built.board.graph.targets_of(fan).any(|t| t == worker)
            && built.board.graph.targets_of(fan).any(|t| t == jobs),
        "⚠️ **配り先の片方に線が出ていない**"
    );
    assert_eq!(
        built.board.graph.edge_spec(fan, worker).calls_per_request,
        1.0,
        "⚠️ **配り先が2つあると1つあたりが減っている**（分けてはいけない）"
    );

    // --- 同じ相手を2度指すと2倍 ---
    let doubled = node("DoubledRule");
    assert_eq!(
        built
            .board
            .graph
            .edge_spec(doubled, worker)
            .calls_per_request,
        2.0,
        "⚠️ **畳んだ数が盤面まで届いていない**"
    );

    // --- S3 の通知は設定が2つでも1倍（条件が違う）---
    let uploads = node("Uploads");
    assert_eq!(
        built
            .board
            .graph
            .edge_spec(uploads, worker)
            .calls_per_request,
        1.0,
        "⚠️ **S3 の設定数を倍率にしている**（作成と削除は同時に起きない）"
    );

    // --- 式から量を出す／出さない ---
    let rps_of = |logical: &str| {
        built
            .board
            .graph
            .node(node(logical))
            .expect("ノード")
            .schedule_rps
    };
    assert_eq!(
        rps_of("ScheduledRule"),
        Some(1.0 / 300.0),
        "rate が効いていない"
    );
    assert_eq!(
        rps_of("CronRule"),
        None,
        "⚠️ **cron に数を入れている**（0 は「動かない」という嘘）"
    );

    // --- 何も起きない規則 ---
    assert_eq!(
        rule_problems(res("EmptyRule")),
        vec![RuleProblem::RespondsToNothing, RuleProblem::NoTargets],
        "空の規則が黙っている"
    );
    assert_eq!(
        rule_problems(res("StoppedRule")),
        vec![RuleProblem::Disabled]
    );
    assert_eq!(
        rule_problems(res("CronRule")),
        vec![RuleProblem::ScheduleUnreadable]
    );
    // 正常な規則は黙る——出すと本物の欠落が埋もれる
    assert!(rule_problems(res("FanOutRule")).is_empty());

    // カスタムバスは `Ref` で渡してある——辿らないので言わない（docs/17 §5）。
    // 「見落とし」ではなく決めた線引きで、手順書もそう書く
    assert!(
        !rule_problems(res("ScheduleOnCustomBus")).contains(&RuleProblem::ScheduleOnCustomBus),
        "⚠️ **参照を辿って判定している**（辿らないと決めてある）"
    );

    // --- パターンの要約 ---
    let pattern = |logical: &str| {
        summarize_pattern(
            res(logical)
                .and_then(|r| r.props()?.get("EventPattern"))
                .expect("パターンが在る"),
        )
    };
    let line = pattern("FanOutRule").line();
    assert!(
        line.contains("aws.s3") && line.contains("Object Created"),
        "{line}"
    );
    assert!(
        matches!(
            pattern("PatternWithOperator"),
            PatternSummary::Read {
                has_operator: true,
                ..
            }
        ),
        "⚠️ **裏返しの記法を見落としている**"
    );

    // --- 建物にならないもの ---
    assert!(
        built.board.bindings.owner_of(&id("AppBus")).is_none(),
        "⚠️ **`EventBus` が建物になっている**（台帳には在るが建てない）"
    );
    // `S3 → Rule` の線は出ない——`EventBridgeConfiguration` が宛先を書かない
    for rule in ["FanOutRule", "ScheduledRule"] {
        assert!(
            !built
                .board
                .graph
                .targets_of(uploads)
                .any(|t| t == node(rule)),
            "⚠️ **宛先の書かれていない設定から線を引いている**（{rule}）"
        );
    }
}

/// `Protocol` で落ちた購読が画面の文言まで届く（docs/57 §4.1）。
///
/// 積むだけで読む側を書き忘れると、「黙って落とさない」と書いてあるのに何も出ない
/// （`unwired_stale` と同じ形）。報告に在ることだけを見ず、`summarize` まで通す。
#[test]
fn a_subscription_dropped_by_its_protocol_reaches_the_screen_text() {
    use game_app::play::ui::windows::import::summarize;
    // `sqs` と書いて Lambda を指している——CFn は通るが、実物では配信されない
    let json = r#"{"Resources":{
        "Topic1":{"Type":"AWS::SNS::Topic","Properties":{}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}},
        "Sub1":{"Type":"AWS::SNS::Subscription","Properties":{
            "TopicArn":{"Ref":"Topic1"},
            "Protocol":"sqs",
            "Endpoint":{"Fn::GetAtt":["Fn1","Arn"]}
        }}
    }}"#;
    let built = build(
        &import_cfn_template(json).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    assert_eq!(built.report.mismatched_protocols.len(), 1);
    let sections = summarize(&built.report, &Default::default(), None);
    // 見出しの文言では探さない——見出しは中立（3つの理由をまとめる枠）なので、中身の名前で
    // 見つける。文言を直すたびに番人が落ちると、番人のほうを緩める圧力になる。
    let section = sections
        .iter()
        .find(|(_, lines)| {
            lines
                .iter()
                .any(|l| l.contains("Sub1") && l.contains("sqs"))
        })
        .unwrap_or_else(|| {
            panic!(
                "⚠️ **落とした購読が画面に出ていない**（節: {:?}）",
                sections.iter().map(|(h, _)| h).collect::<Vec<_>>()
            )
        });
    // 「線にできなかった」という枠であることは見出しが言う
    assert!(
        section.0.contains("線にできなかった"),
        "⚠️ **別の枠へ紛れ込んでいる**: {}",
        section.0
    );
    // 名前で言う——「1件落ちました」では、どれを直せばよいか分からない
    let body = section.1.join("\n");
    assert!(body.contains("Sub1"), "どの購読か出ていない: {body}");
    assert!(body.contains("sqs"), "何と書いてあったか出ていない: {body}");
    // 別の枠に紛れ込ませない——直し方が違う
    assert!(
        built.report.unexpected_targets.is_empty(),
        "⚠️ **型の食い違いの枠へ入っている**（直し方が違うので混ぜない）"
    );
}

/// 正しく書かれた購読は、取り込みでちゃんと線になる（docs/57 §4.1）——上の番人だけだと
/// 「全部落とす」実装でも通るので、通る道を対にする。
#[test]
fn a_well_formed_subscription_becomes_an_edge_on_the_board() {
    let json = r#"{"Resources":{
        "Topic1":{"Type":"AWS::SNS::Topic","Properties":{}},
        "Q1":{"Type":"AWS::SQS::Queue","Properties":{}},
        "Sub1":{"Type":"AWS::SNS::Subscription","Properties":{
            "TopicArn":{"Ref":"Topic1"},
            "Protocol":"sqs",
            "Endpoint":{"Fn::GetAtt":["Q1","Arn"]}
        }}
    }}"#;
    let built = build(
        &import_cfn_template(json).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    assert!(
        built.report.mismatched_protocols.is_empty(),
        "⚠️ **正しい購読を落としている**"
    );
    let names: Vec<(String, String)> = built
        .report
        .wired
        .iter()
        .map(|w| (w.path.from.to_string(), w.path.to.to_string()))
        .collect();
    assert!(
        names.contains(&("Topic1".to_string(), "Q1".to_string())),
        "⚠️ **購読が線になっていない**: {names:?}"
    );
}

/// 同梱の SNS デモが、この回で入れた判断を一通り出す
/// （docs/57 §7 段5・`assets/fixtures/sns-demo.json`）。
///
/// 実機確認の手順書が名指ししているファイルなので、中身が腐らないよう番人で固定する。
#[test]
fn the_bundled_sns_demo_shows_every_judgement_of_this_round() {
    use iac_core::topic::{FilterSummary, TopicProblem, summarize_filter, topic_problems};

    let json = std::fs::read_to_string("../../assets/fixtures/sns-demo.json")
        .expect("同梱テンプレートが読めない");
    let built = build(
        &import_cfn_template(&json).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    let doc = import_cfn_template(&json).unwrap().document;
    let props = &doc.resources;
    let lid = |s: &str| iac_core::LogicalId::parse(s).expect("論理ID");

    // --- ① 結合型（別リソースの購読）が2本とも辺になる ---
    let wired: Vec<(String, String)> = built
        .report
        .wired
        .iter()
        .map(|w| (w.path.from.to_string(), w.path.to.to_string()))
        .collect();
    for pair in [
        // S3 → SNS（`iac_core::flow::EVENT_HOPS` の1件）
        ("UploadBucket", "FanOutTopic"),
        // 結合型（`AWS::SNS::Subscription` が2つの参照を結合する）
        ("FanOutTopic", "WorkQueue"),
        ("FanOutTopic", "Worker"),
        // 入れ子の購読も同じ辺になる
        ("InlineTopic", "WorkQueue"),
        // 正しい FIFO は SQS へ配れる
        ("GoodFifoTopic", "WorkQueue"),
    ] {
        assert!(
            wired.contains(&(pair.0.to_string(), pair.1.to_string())),
            "⚠️ **{} → {} の線が出ていない**: {wired:?}",
            pair.0,
            pair.1
        );
    }

    // --- ② Protocol の食い違いは線にせず、理由を持って帰る ---
    assert!(
        !wired.contains(&("MismatchedTopic".to_string(), "Worker".to_string())),
        "⚠️ **実物では届かない線が出ている**"
    );
    let mismatched = &built.report.mismatched_protocols;
    assert_eq!(mismatched.len(), 1, "{mismatched:?}");
    assert_eq!(mismatched[0].holder.as_str(), "MismatchedSubscription");

    // --- ③ トピックの診断が4種そろう ---
    assert_eq!(
        topic_problems(props, &lid("EmptyTopic")),
        vec![TopicProblem::DeliversToNothing]
    );
    assert_eq!(
        topic_problems(props, &lid("OffBoardTopic")),
        vec![TopicProblem::OnlyOffBoard]
    );
    // `Protocol` が盤面の型でも、生の ARN なら「外だけ」（`Protocol` だけで判定しない）
    assert_eq!(
        topic_problems(props, &lid("RawArnTopic")),
        vec![TopicProblem::OnlyOffBoard],
        "⚠️ **線が出ないのに何も言っていない**"
    );
    assert_eq!(
        topic_problems(props, &lid("BadFifoTopic")),
        vec![
            TopicProblem::FifoNameMissingSuffix,
            TopicProblem::FifoDeliversOffQueue {
                protocol: "lambda".to_string()
            },
        ],
        "⚠️ **FIFO の2つの誤りが両方出ない**"
    );
    // 正しく書いたトピックには何も出ない——対にしないと「全部咎める」でも通る
    for ok in ["FanOutTopic", "InlineTopic", "GoodFifoTopic"] {
        assert!(
            topic_problems(props, &lid(ok)).is_empty(),
            "⚠️ **正しいトピックを咎めている**: {ok}"
        );
    }

    // --- ④ FilterPolicy の要約が出る ---
    let filter = props
        .get(&lid("FanOutToFunction"))
        .and_then(|r| r.props())
        .and_then(|b| b.get("FilterPolicy"));
    assert_eq!(
        summarize_filter(filter),
        FilterSummary::Read {
            attributes: vec!["event".to_string(), "store".to_string()]
        }
    );

    // --- ⑤ variant が正本から決まる ---
    let variant_of = |logical: &str| {
        built
            .report
            .placed
            .iter()
            .find(|(_, id)| id.as_str() == logical)
            .and_then(|(node, _)| built.board.graph.node(*node))
            .map(|n| n.service.variant.clone())
    };
    assert_eq!(variant_of("FanOutTopic").as_deref(), Some("standard"));
    assert_eq!(
        variant_of("GoodFifoTopic").as_deref(),
        Some("fifo"),
        "⚠️ **`FifoTopic` から variant を決めていない**"
    );

    // --- ⑥ 購読とポリシーは建物にならない（関係であって物ではない）---
    for not_a_building in [
        "FanOutToQueue",
        "FanOutToFunction",
        "MismatchedSubscription",
        "GoodFifoToQueue",
        "WorkQueuePolicy",
    ] {
        assert!(
            built
                .report
                .placed
                .iter()
                .all(|(_, id)| id.as_str() != not_a_building),
            "⚠️ **{not_a_building} が建物になっている**"
        );
    }
}

/// 止まっている規則は、シムの側でも1件も配らない（docs/62 §4 の解決済み記録）。
///
/// 純関数の番人だけでは足りない——`RouterEntry` が正しくても、シムへ当てる側が
/// `entry.schedule` を直に読んでいたら発火し続ける。`apply_event_entry` まで通す。
#[test]
fn a_disabled_rule_delivers_nothing_in_the_simulation() {
    let template = |state: &str| {
        format!(
            r#"{{"Resources":{{
              "Rule1":{{"Type":"AWS::Events::Rule","Properties":{{
                "EventPattern":{{"source":["aws.s3"]}},
                "ScheduleExpression":"rate(1 minute)"{state},
                "Targets":[{{"Id":"t1","Arn":{{"Fn::GetAtt":["Fn1","Arn"]}}}}]
              }}}},
              "Fn1":{{"Type":"AWS::Lambda::Function","Properties":{{"Handler":"index.handler"}}}}
            }}}}"#
        )
    };
    let schedule_of = |state: &str| {
        let doc = import_cfn_template(&template(state)).unwrap().document;
        let built = build(&doc, &Board::default(), REAL_BOARD).unwrap();
        let mut graph = built.board.graph.clone();
        // 結びは報告の `placed` から組む——取り込みが実際に置いたもの
        let mut bindings = iac_core::NodeBindings::new();
        for (node, logical) in &built.report.placed {
            bindings.bind(*node, vec![logical.clone()]).expect("結べる");
        }
        // 導出の報告はここでは見ない——確かめるのは盤面に当たった値
        let _derived = game_app::iac::projection::apply_event_entry(
            &doc,
            &bindings,
            &mut graph,
            &sim_core::Catalog::slice_default(),
        );
        let node = built
            .report
            .placed
            .iter()
            .find(|(_, id)| id.as_str() == "Rule1")
            .expect("規則が建っている")
            .0;
        let n = graph
            .nodes()
            .iter()
            .find(|n| n.id == node)
            .expect("盤面に在る");
        (n.schedule_rps, n.hand_events_enabled)
    };
    // 動いている規則——両方とも効く（対にしないと「常に止める」でも通る）
    assert_eq!(schedule_of(""), (Some(1.0 / 60.0), true));
    // 止まっている規則——両方とも止まる
    assert_eq!(
        schedule_of(r#","State":"DISABLED""#),
        (None, false),
        "⚠️ **画面は「止まっています」と言うのに、シムは発火し続けている**"
    );
}

/// 見出しは3つの理由すべてに当たる中立な字にする。
///
/// `NotOnTheBoard`（盤面の外）と `Unreadable`（読めない）は誤りではないので、「Protocol と宛先が
/// 食い違う」とは書かない。理由は各行が言う。
#[test]
fn the_heading_for_dropped_subscriptions_fits_all_three_reasons() {
    use game_app::play::ui::windows::import::summarize;
    // 3つの理由を1つのテンプレートに入れる——同じ見出しの下に並ぶ
    let json = r#"{"Resources":{
        "Topic1":{"Type":"AWS::SNS::Topic","Properties":{}},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}},
        "Q1":{"Type":"AWS::SQS::Queue","Properties":{}},
        "Wrong":{"Type":"AWS::SNS::Subscription","Properties":{
            "TopicArn":{"Ref":"Topic1"},"Protocol":"sqs",
            "Endpoint":{"Fn::GetAtt":["Fn1","Arn"]}}},
        "Outside":{"Type":"AWS::SNS::Subscription","Properties":{
            "TopicArn":{"Ref":"Topic1"},"Protocol":"email",
            "Endpoint":{"Fn::GetAtt":["Q1","Arn"]}}},
        "Unknown":{"Type":"AWS::SNS::Subscription","Properties":{
            "TopicArn":{"Ref":"Topic1"},"Protocol":{"Ref":"P"},
            "Endpoint":{"Fn::GetAtt":["Q1","Arn"]}}}
    }}"#;
    let built = build(
        &import_cfn_template(json).unwrap().document,
        &Board::default(),
        REAL_BOARD,
    )
    .unwrap();
    assert_eq!(built.report.mismatched_protocols.len(), 3);
    let sections = summarize(&built.report, &Default::default(), None);
    let section = sections
        .iter()
        .find(|(h, _)| h.contains("線にできなかった"))
        .unwrap_or_else(|| {
            panic!(
                "節が無い: {:?}",
                sections.iter().map(|(h, _)| h).collect::<Vec<_>>()
            )
        });
    // 見出しが1つの理由だけを名指ししていない——3件が同じ枠に並ぶ
    for word in ["Protocol と宛先が食い違う", "食い違"] {
        assert!(
            !section.0.contains(word),
            "⚠️ **見出しが1つの理由だけを名指ししている**: {}",
            section.0
        );
    }
    // 理由は各行が言う——3つとも違う字で出る
    let body = section.1.join("\n");
    assert!(
        body.contains("Wrong") && body.contains("AWS::SQS::Queue"),
        "{body}"
    );
    assert!(
        body.contains("Outside") && body.contains("盤面で受けられません"),
        "{body}"
    );
    assert!(
        body.contains("Unknown") && body.contains("照合できません"),
        "{body}"
    );
    // 「誤り」と読ませない——正本には残る
    assert!(section.0.contains("設計図"), "{}", section.0);
}
