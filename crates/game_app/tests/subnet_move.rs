//! 囲いをまたぐ移動を、取り込みから正本の書き換えまで通す（docs/28 §4.2.2・段4）。
//!
//! 純関数と構造の番人だけでは足りない——取り込み済みの VPC/Subnet と、ノードと論理IDの
//! 対応表がある構成まで組み上がって初めて意味を持つ。通す順は本番と同じ:
//!
//! 1. `import_cfn_template` → `build_board`
//! 2. 建物と移動先 Subnet の矩形を特定（`enclosures::current` / `subnet_at`）
//! 3. ドロップの判断（`subnet_move::decide`）→ 確認待ちを作る
//! 4. 「移す」→ `EditAction` → 本番と同じ適用入口 → 正本と盤面
//! 5. 「取消」→ 正本も盤面の位置も変わらない
//!
//! egui のクリックそのものは通さない——確認の窓が作る意図と、適用する経路が結べていれば足りる。

use game_app::board::Board;
use game_app::iac::build::{Layout, WiringPolicy, build_board};
use game_app::iac::import::import_cfn_template;
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::placement::subnet_move_window::{self, PendingMove};
use game_app::play::rendering::enclosures;

use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::subnet_move::{DropOutcome, decide};
use iac_core::{IaCDocument, plan_import};
use sim_core::catalog::Catalog;

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// 同梱フィクスチャを本番と同じ順で盤面まで通す（番人の共用）。
fn board_of_fixture(fixture: &str) -> (CityGraph, IaCState) {
    let json = std::fs::read_to_string(format!("../../assets/fixtures/{fixture}")).unwrap();
    let document: IaCDocument = import_cfn_template(&json)
        .unwrap_or_else(|e| panic!("{fixture}: 取り込めない: {e}"))
        .document;
    let catalog = Catalog::slice_default();
    let plan = plan_import(&document.resources, &catalog).expect("計画できない");
    let built = build_board(
        &plan,
        &document,
        &Board::default(),
        BOARD,
        WiringPolicy {
            catalog: &catalog,
            default_region: None,
        },
        &Default::default(),
    )
    .expect("盤面を組めない");
    let mut city = CityGraph::default();
    let bindings = city.apply_board(built.board);
    let iac = IaCState {
        document: Some(document),
        bindings,
        ..Default::default()
    };
    (city, iac)
}

/// 同梱テンプレートを本番と同じ順で取り込む（1.）。
fn imported() -> (CityGraph, IaCState, Catalog) {
    let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json")
        .expect("同梱テンプレートが読めない");
    let document: IaCDocument = import_cfn_template(&json)
        .unwrap_or_else(|e| panic!("取り込めない: {e}"))
        .document;
    let catalog = Catalog::slice_default();
    let plan = plan_import(&document.resources, &catalog).expect("同梱カタログはAWS");
    let built = build_board(
        &plan,
        &document,
        &Board::default(),
        BOARD,
        WiringPolicy {
            catalog: &catalog,
            default_region: None,
        },
        &Default::default(),
    )
    .expect("盤面を組めない");

    let mut city = CityGraph::default();
    let bindings = city.apply_board(built.board);
    let iac = IaCState {
        document: Some(document),
        bindings,
        ..Default::default()
    };
    (city, iac, catalog)
}

/// 正本に書いてある `SubnetId`（参照の指す先）。
fn subnet_of(iac: &IaCState, logical: &str) -> Option<LogicalId> {
    iac_core::enclosure::subnet_of(iac.resources(), &id(logical))
}

/// 本番（`play::project::hud_requests::apply_hud_requests`）と同じ適用入口（4.）。
///
/// 正本を書くのは1本という契約（`tests/structure.rs`）に合わせ、
/// `edit::apply_action` → `projection::apply_document_to_board` の順で通す。
fn apply_like_hud(
    city: &mut CityGraph,
    iac: &mut IaCState,
    action: game_app::play::project::edit::EditAction,
) {
    let document = iac.document.as_mut().expect("正本が無い");
    game_app::play::project::edit::apply_action(document, action);
    let _ = game_app::iac::projection::apply_document_to_board(
        document,
        &Catalog::slice_default(),
        &iac.bindings,
        &Default::default(),
        &mut city.graph,
    );
}

/// その Subnet へ実際に落とせるマスを探す（純関数の合成）。
///
/// 矩形の中心を使わない——矩形は重なるので、中心が別の Subnet の中ということが起きる。
/// 落とし先は本番と同じ `subnet_at` に訊く。空きマスかつ建てられるマスに限る（`drop_target` の規則）。
fn a_cell_that_lands_in(
    shown: &[game_app::board::enclosure_layout::PlacedEnclosure],
    city: &CityGraph,
    target: &LogicalId,
) -> (i32, i32) {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    let rect = shown
        .iter()
        .find(|p| p.id == *target)
        .unwrap_or_else(|| panic!("{} の矩形が出ていない", target.as_str()))
        .rect;
    for y in rect.min.1..=rect.max.1 {
        for x in rect.min.0..=rect.max.0 {
            let cell = (x, y);
            if game_app::play::design::city::is_buildable(cell)
                && proj.node_at(city, cell).is_none()
                && enclosures::subnet_at(shown, cell).map(|p| &p.id) == Some(target)
            {
                return cell;
            }
        }
    }
    panic!(
        "{} へ落とせるマスが1つも無い（矩形が他の囲いに覆われている）",
        target.as_str()
    )
}

/// 「移す」まで通す（1.〜4.）。
///
/// `AppA` は `SubnetPrivate` に居る。`SubnetPublic`（WebA/WebB が居る）の
/// 矩形へ落として、正本の `SubnetId` が変わるところまで見る。
#[test]
fn dropping_a_building_into_another_subnet_rewrites_the_template() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    let (mut city, mut iac, _catalog) = imported();
    assert_eq!(
        subnet_of(&iac, "AppA"),
        Some(id("SubnetPrivate")),
        "前提が崩れている（AppA が SubnetPrivate に居ない）"
    );

    // --- 2. 移動先の矩形を、画面と同じ1本から引く ---
    let shown = enclosures::current(&city, &proj, &iac);
    let drop_cell = a_cell_that_lands_in(&shown, &city, &id("SubnetPublic"));
    let landed = enclosures::subnet_at(&shown, drop_cell).expect("どの Subnet にも落ちない");
    assert_eq!(
        landed.id,
        id("SubnetPublic"),
        "光る枠と落ちる先が食い違っている"
    );

    // --- 3. ドロップの判断 → 確認待ち ---
    let node = iac
        .bindings
        .owner_of(&id("AppA"))
        .expect("AppA が盤面に居ない");
    let from_cell = proj.display_pos(&city, node).expect("位置が無い");
    let DropOutcome::Confirm(mv) = decide(iac.resources(), &id("AppA"), Some(&landed.id)) else {
        panic!("確認が出ない（黙って移るか、何も起きていない）");
    };
    let pending = PendingMove {
        node,
        // 落とした先は「仮位置」（docs/59 §18.6）——設計（`pos`）はまだ書かない
        to_cell: drop_cell,
        mv,
    };
    assert_eq!(
        city.pos.get(&node).copied(),
        Some(from_cell),
        "⚠️ **確認を出しただけで設計が動いている**——答えを待たずに書いている"
    );

    // --- 4. 「移す」→ 盤面と正本が同じ「はい」で一緒に変わる ---
    game_app::play::project::apply_move(&mut city, pending.node, pending.to_cell);
    let action = subnet_move_window::to_action(&pending.mv);
    apply_like_hud(&mut city, &mut iac, action);
    assert_eq!(
        city.pos.get(&node).copied(),
        Some(drop_cell),
        "確定したのに盤面の位置が動いていない"
    );

    assert_eq!(
        subnet_of(&iac, "AppA"),
        Some(id("SubnetPublic")),
        "正本の SubnetId が変わっていない"
    );
    // 書いたのは `Ref`——生の文字列だと囲いの親子が切れる
    let written = iac
        .resources()
        .get(&id("AppA"))
        .and_then(|r| r.properties.as_ref())
        .and_then(|p| p.get("SubnetId"))
        .cloned();
    assert_eq!(written, Some(CfnValue::reference("SubnetPublic").unwrap()));

    // 盤面の側でも囲いが移っている（矩形が AppA を含むようになる）
    let after = enclosures::current(&city, &proj, &iac);
    let public = after
        .iter()
        .find(|p| p.id == id("SubnetPublic"))
        .expect("移動先の矩形が消えた");
    let at = proj.display_pos(&city, node).expect("位置が無い");
    assert!(
        public.rect.contains(at),
        "移した先の矩形が建物を囲んでいない: 枠 {:?} 建物 {at:?}",
        public.rect
    );
    // 元の囲いはもう含まない——含んだままだと両方に属して見える
    if let Some(private) = after.iter().find(|p| p.id == id("SubnetPrivate")) {
        assert!(
            !private.rect.contains(at),
            "元の Subnet がまだ建物を囲んでいる"
        );
    }
}

/// 「取消」では正本も盤面の位置も変わらない（5.）。
/// 確認を出した時点で正本が変わると、押す前に取り消しようがない。
#[test]
fn cancelling_the_confirmation_changes_neither_the_template_nor_the_board() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    // `city` は不変で足りる——取消の道は設計を1バイトも書かない
    let (city, iac, _catalog) = imported();
    let before_doc = iac.document.clone();

    let node = iac.bindings.owner_of(&id("AppA")).expect("AppA が居ない");
    let from_cell = proj.display_pos(&city, node).expect("位置が無い");

    let shown = enclosures::current(&city, &proj, &iac);
    let drop_cell = a_cell_that_lands_in(&shown, &city, &id("SubnetPublic"));
    let landed = enclosures::subnet_at(&shown, drop_cell).unwrap();
    let DropOutcome::Confirm(mv) = decide(iac.resources(), &id("AppA"), Some(&landed.id)) else {
        panic!("確認が出ない");
    };

    // 落とした先は「仮位置」（docs/59 §18.6）——設計（`pos`）は書かず、見せ方だけが動く
    let mut proj = proj;
    proj.pending_move = Some((node, drop_cell));
    let _pending = PendingMove {
        node,
        to_cell: drop_cell,
        mv,
    };
    assert_eq!(
        proj.display_pos(&city, node),
        Some(drop_cell),
        "⚠️ **確認の最中に建物が落とした先に見えていない**——何を承認するのか分からない"
    );

    // --- 5. 取消: 窓を閉じるだけ。戻す処理は存在しない ---
    proj.pending_move = None;

    assert_eq!(
        iac.document, before_doc,
        "取消なのに正本が変わっている（確認を出した時点で書いている）"
    );
    assert_eq!(
        city.pos.get(&node).copied(),
        Some(from_cell),
        "⚠️ **設計の位置が動いている**——答えを待たずに書いている"
    );
    assert_eq!(
        proj.display_pos(&city, node),
        Some(from_cell),
        "見せ方が仮位置のまま残っている"
    );
    assert_eq!(
        subnet_of(&iac, "AppA"),
        Some(id("SubnetPrivate")),
        "所属が変わっている"
    );
}

/// 移せない型は確認まで行かない——`Rt`（RouteTable）や、配列で Subnet を持つものは理由が返る。
/// 取り込んだ実物の型で確かめる（型名の表を書き写さない）。
#[test]
fn a_resource_that_cannot_move_is_refused_with_a_reason() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    let (city, iac, _catalog) = imported();
    let shown = enclosures::current(&city, &proj, &iac);
    let to = shown
        .iter()
        .find(|p| p.id == id("SubnetPublic"))
        .map(|p| p.id.clone())
        .expect("移動先が無い");

    // `Rt` は囲いにも建物にもなっていない（docs/28 §2.3）
    match decide(iac.resources(), &id("Rt"), Some(&to)) {
        DropOutcome::Refuse(why) => assert!(!why.is_empty(), "理由が空"),
        // 黙って移ってはいけない
        DropOutcome::Confirm(_) => panic!("移せないはずの RouteTable が移せている"),
        // `RouteTable` は入れ子で Subnet を持たないので、訊く道にも入らない
        // （訊けば書ける型だけが `NeedsSubnetSelection`）
        DropOutcome::NeedsSubnetSelection { .. } => {
            panic!("書き先が無い型に Subnet を訊いている")
        }
        DropOutcome::Nothing => {}
    }
}

/// 同じ Subnet の中の並べ替えでは確認が出ない——出すと、少し動かすたびに窓が開く。
#[test]
fn rearranging_inside_the_same_subnet_asks_nothing() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    let (city, iac, _catalog) = imported();
    let shown = enclosures::current(&city, &proj, &iac);
    let here = shown.iter().find(|p| p.id == id("SubnetPrivate")).unwrap();
    assert_eq!(
        decide(iac.resources(), &id("AppA"), Some(&here.id)),
        DropOutcome::Nothing,
        "同じ Subnet へ落としたのに確認が出ている"
    );
}

// =============================================================================
// 段5: VPC の到達判定（docs/28 §4.3）
// =============================================================================

/// 矩形を変えても到達判定は変わらない（段5の受入条件）。
///
/// 判定が座標を見ていたら、正本が同じなのに建物を動かすだけで答えが変わる。
/// 実際に建物を動かして矩形を変え、答えが同じことを見る（引数に座標が無いだけでは証明にならない）。
#[test]
fn the_vpc_verdict_does_not_change_when_the_rects_move() {
    let proj = game_app::play::rendering::board_view::BoardProjection::default();
    use iac_core::vpc_reach::same_vpc;

    let (mut city, iac, _catalog) = imported();
    let before = same_vpc(iac.resources(), &id("WebA"), &id("AppA"));
    assert_eq!(before, Ok(()), "同じ VPC なのに繋がらない");
    let rects_before = enclosures::current(&city, &proj, &iac);

    // 建物を動かす——矩形が確かに変わることまで確かめる
    let node = iac.bindings.owner_of(&id("AppA")).unwrap();
    city.pos.insert(node, (9, 6));
    let rects_after = enclosures::current(&city, &proj, &iac);
    assert_ne!(
        rects_before, rects_after,
        "矩形が変わっていない（この番人が何も試せていない）"
    );

    assert_eq!(
        same_vpc(iac.resources(), &id("WebA"), &id("AppA")),
        before,
        "矩形が変わっただけで到達判定が変わった（座標を見ている）"
    );
}

/// 取り込んだ実物で、同じ VPC は許可・VPC 不明は拒否。
#[test]
fn the_bundled_template_is_one_vpc_but_the_route_table_is_not_a_host() {
    use iac_core::vpc_reach::{NotReachable, same_vpc, vpc_of};

    let (_city, iac, _catalog) = imported();
    // 建物3台はすべて同じ VPC
    for (a, b) in [("WebA", "WebB"), ("WebA", "AppA")] {
        assert_eq!(same_vpc(iac.resources(), &id(a), &id(b)), Ok(()), "{a}→{b}");
    }
    // RouteTable は `VpcId` を直接持つので VPC は分かる（繋げるかは別の話）
    assert_eq!(vpc_of(iac.resources(), &id("Rt")), Ok(id("Vpc")));
    // 正本に居ないものは拒否
    assert!(matches!(
        same_vpc(iac.resources(), &id("WebA"), &id("Gone")),
        Err(NotReachable::UnknownVpc { .. })
    ));
}

/// VPC の境界を配線判定へ足した（docs/28 §4.3・段5・⑤）。リージョン判定とは AND。
mod wiring {
    use super::*;
    use game_app::play::input::wiring::{LinkAction, link_action};
    use sim_core::ServiceRef;

    /// VPC 2つ・それぞれに Subnet と EC2・ALB は VPC の外（`Subnets` 配列）。
    fn two_vpcs() -> IaCDocument {
        import_cfn_template(
            r#"{"Resources":{
              "VpcA":{"Type":"AWS::EC2::VPC","Properties":{}},
              "VpcB":{"Type":"AWS::EC2::VPC","Properties":{}},
              "SubA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcA"}}},
              "SubB":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"VpcB"}}},
              "Lb":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{"Subnets":[{"Ref":"SubA"}]}},
              "A1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubA"}}},
              "A2":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubA"}}},
              "B1":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubB"}}}
            }}"#,
        )
        .expect("取り込めない")
        .document
    }

    fn board_of(doc: &IaCDocument) -> (CityGraph, IaCState) {
        let catalog = Catalog::slice_default();
        let plan = plan_import(&doc.resources, &catalog).unwrap();
        let built = build_board(
            &plan,
            doc,
            &Board::default(),
            BOARD,
            WiringPolicy {
                catalog: &catalog,
                default_region: None,
            },
            &Default::default(),
        )
        .unwrap();
        let mut city = CityGraph::default();
        let bindings = city.apply_board(built.board);
        let iac = IaCState {
            document: Some(doc.clone()),
            bindings,
            ..Default::default()
        };
        (city, iac)
    }

    fn node(iac: &IaCState, logical: &str) -> sim_core::NodeId {
        iac.bindings
            .owner_of(&id(logical))
            .unwrap_or_else(|| panic!("{logical} が盤面に無い"))
    }

    /// 同じ VPC どうしは繋がる。
    #[test]
    fn two_hosts_in_the_same_vpc_can_be_linked() {
        let doc = two_vpcs();
        let (city, iac) = board_of(&doc);
        let catalog = Catalog::slice_default();
        // ALB → 同じ VPC の EC2
        assert_eq!(
            link_action(&city, &catalog, &iac, node(&iac, "Lb"), node(&iac, "A1")),
            LinkAction::Connect
        );
    }

    /// 別々の VPC は拒否され、リージョン跨ぎとは別の理由が出る。
    #[test]
    fn two_hosts_in_different_vpcs_are_refused_with_their_own_reason() {
        let doc = two_vpcs();
        let (mut city, iac) = board_of(&doc);
        let catalog = Catalog::slice_default();
        // ALB は `Subnets`（配列）で持つ——`vpc_of` は配列も辿るので VpcA に居ると分かる
        // （§4.3。単一の `SubnetId` だけだと、ALB・Lambda・RDS で判定が働かない）
        let (lb, b1) = (node(&iac, "Lb"), node(&iac, "B1"));
        let got = link_action(&city, &catalog, &iac, lb, b1);
        assert_eq!(
            got,
            LinkAction::CrossVpc,
            "別々の VPC なのに拒否されていない（または理由が違う）"
        );
        assert!(
            got.hint().contains("VPC"),
            "理由が画面の言葉になっていない: {}",
            got.hint()
        );
        // 盤面を触っても答えは変わらない（座標を見ていない）
        city.pos.insert(b1, (9, 6));
        assert_eq!(
            link_action(&city, &catalog, &iac, lb, b1),
            LinkAction::CrossVpc
        );
    }

    /// VPC が分からないものは通す（docs/28 §4.3 の実装註）。
    ///
    /// 純関数は保守的に拒否するが、盤面の建物は正本を持たないことがあり、
    /// 「分からない＝繋げない」にすると普通の構成が繋げなくなる。
    #[test]
    fn nodes_with_no_template_behind_them_are_still_linkable() {
        let catalog = Catalog::slice_default();
        let mut city = CityGraph::default();
        let sref = |id: &str| {
            let def = catalog.service(id).expect("同梱カタログに在る");
            ServiceRef::new(&def.id, &def.default_variant().id)
        };
        let alb = city.graph.add_node(sref("alb"));
        let ec2 = city.graph.add_node(sref("ec2"));
        city.pos.insert(alb, (1, 1));
        city.pos.insert(ec2, (2, 1));
        // 正本がまったく無い（サンドボックスで置いただけ）
        let iac = IaCState::default();
        assert_eq!(
            link_action(&city, &catalog, &iac, alb, ec2),
            LinkAction::Connect,
            "正本を持たない建物が繋げなくなっている"
        );
    }

    /// リージョン判定を置き換えていない——同じ VPC でも別リージョンなら拒否。
    #[test]
    fn the_region_rule_still_wins_even_inside_one_vpc() {
        let doc = two_vpcs();
        let (mut city, iac) = board_of(&doc);
        let catalog = Catalog::slice_default();
        let (lb, a1) = (node(&iac, "Lb"), node(&iac, "A1"));
        // 同じ VPC なので、そのままなら繋がる
        assert_eq!(
            link_action(&city, &catalog, &iac, lb, a1),
            LinkAction::Connect
        );
        // 片方だけ別のリージョンへ——VPC は同じまま
        city.graph.set_region(a1, Some("us-east-1".into()));
        city.default_region = Some("ap-northeast-1".into());
        assert_eq!(
            link_action(&city, &catalog, &iac, lb, a1),
            LinkAction::CrossRegion,
            "同じ VPC だからとリージョンの制約を迂回している"
        );
    }

    /// 片側だけ VPC が分かっているときは繋げる。
    ///
    /// `vpc_reach` は診断なので拒否するが、ここは操作ポリシー。拒否すると、
    /// VPCの外に居る建物（SNS・S3 など）へ一切繋げなくなる。
    #[test]
    fn one_side_without_a_vpc_is_still_linkable() {
        let doc = import_cfn_template(
            r#"{"Resources":{
              "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
              "Sub":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
              "Lb":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{"Subnets":[{"Ref":"Sub"}]}},
              "Web":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"Sub"}}}
            }}"#,
        )
        .unwrap()
        .document;
        let (mut city, iac) = board_of(&doc);
        let catalog = Catalog::slice_default();
        // VPCの外の建物を盤面へ足す（正本を持たない＝VPC不明）
        let def = catalog.service("ec2").unwrap();
        let outside = city
            .graph
            .add_node(ServiceRef::new(&def.id, &def.default_variant().id));
        city.pos.insert(outside, (12, 6));
        assert_eq!(
            link_action(&city, &catalog, &iac, node(&iac, "Lb"), outside),
            LinkAction::Connect,
            "片側が VPC 不明というだけで繋げなくなっている"
        );
    }

    /// 参照が輪になっていても繋げる（分からない側として扱う）。
    /// 診断は「決められない」と言うが、操作を止める理由にはしない。
    #[test]
    fn a_reference_loop_does_not_block_linking() {
        let doc = import_cfn_template(
            r#"{"Resources":{
              "SubA":{"Type":"AWS::EC2::Subnet","Properties":{"SubnetId":{"Ref":"SubB"}}},
              "SubB":{"Type":"AWS::EC2::Subnet","Properties":{"SubnetId":{"Ref":"SubA"}}},
              "Lb":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{"Subnets":[{"Ref":"SubA"}]}},
              "Web":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SubA"}}}
            }}"#,
        )
        .unwrap()
        .document;
        let (city, iac) = board_of(&doc);
        let catalog = Catalog::slice_default();
        assert_eq!(
            link_action(&city, &catalog, &iac, node(&iac, "Lb"), node(&iac, "Web")),
            LinkAction::Connect,
            "参照の輪で配線が止まっている（診断の保守性を操作へ流している）"
        );
    }
}

/// 手で動かして読み違えを増やせない（docs/28 §4.2.3）。
///
/// 取り込みの席配りは重ならないよう保証しているが、手で動かすとその保証が消える。
/// 断るのは「新しい組が出たとき」ではなく「件数が増えたとき」——相手が入れ替わっただけの
/// 移動は通す（docs/32 段3）。
mod overlap {
    use super::*;
    use game_app::play::rendering::enclosures::{current, subnet_at, worsening_clash};
    use std::collections::BTreeSet;

    fn setup() -> (CityGraph, IaCState, IaCDocument) {
        let json = std::fs::read_to_string("../../assets/fixtures/two-vpcs-demo.json").unwrap();
        let doc = doc_from_str(&json);
        let (city, iac) = board_of(&doc);
        (city, iac, doc)
    }

    fn doc_from_str(json: &str) -> IaCDocument {
        import_cfn_template(json).expect("取り込めない").document
    }

    fn board_of(doc: &IaCDocument) -> (CityGraph, IaCState) {
        let catalog = Catalog::slice_default();
        let plan = plan_import(&doc.resources, &catalog).unwrap();
        let built = build_board(
            &plan,
            doc,
            &Board::default(),
            BOARD,
            WiringPolicy {
                catalog: &catalog,
                default_region: None,
            },
            &Default::default(),
        )
        .unwrap();
        let mut city = CityGraph::default();
        let bindings = city.apply_board(built.board);
        let iac = IaCState {
            document: Some(doc.clone()),
            bindings,
            ..Default::default()
        };
        (city, iac)
    }

    fn cells<'a>(
        city: &'a CityGraph,
        iac: &'a IaCState,
    ) -> impl Fn(&LogicalId) -> Option<(i32, i32)> + 'a {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        move |id: &LogicalId| {
            iac.bindings
                .owner_of(id)
                .and_then(|n| proj.display_pos(city, n))
        }
    }

    /// 別の VPC の枠へ食い込む移動は「読み違えが増える」と分かる。
    #[test]
    fn moving_a_building_into_another_vpc_area_worsens_the_reading() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac, doc) = setup();
        let occupied: BTreeSet<(i32, i32)> = city.pos.values().copied().collect();
        let shown = current(&city, &proj, &iac);
        // もう一方の VPC の枠の中のマスを探す
        let other = shown
            .iter()
            .find(|p| p.id == id("SubnetB"))
            .expect("SubnetB の矩形が無い");
        let inside = (
            (other.rect.min.0 + other.rect.max.0) / 2,
            (other.rect.min.1 + other.rect.max.1) / 2,
        );
        assert!(
            worsening_clash(
                &doc.resources,
                &occupied,
                cells(&city, &iac),
                &id("WebA"),
                inside,
                // 別 VPC なので所属は変わらない（移動そのものが拒否される）
                None,
                proj.empty_seats.here()
            )
            .is_some(),
            "別の VPC の枠へ入れても重なりが増えないと判定している"
        );
    }

    /// 同じ Subnet の中で少し動かすだけなら止めない。
    #[test]
    fn a_small_move_inside_the_same_subnet_is_not_refused() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac, doc) = setup();
        let occupied: BTreeSet<(i32, i32)> = city.pos.values().copied().collect();
        let node = iac.bindings.owner_of(&id("WebA")).unwrap();
        let at = proj.display_pos(&city, node).unwrap();
        // 自分の Subnet の枠の中へ1マスずらす
        let shown = current(&city, &proj, &iac);
        let mine = shown.iter().find(|p| p.id == id("SubnetA")).unwrap();
        let next = (at.0, (at.1 + 1).min(mine.rect.max.1));
        assert!(
            worsening_clash(
                &doc.resources,
                &occupied,
                cells(&city, &iac),
                &id("WebA"),
                next,
                // 同じ Subnet の中なので所属は変わらない
                None,
                proj.empty_seats.here()
            )
            .is_none(),
            "同じ Subnet の中で動かしただけで止めている"
        );
    }

    /// 別 VPC の Subnet へは、そもそも移せない（§4.2.3）。
    /// 「別 Subnet なら無条件に許可」だと、別 VPC への移動まで通ってしまう。
    #[test]
    fn dropping_into_another_vpcs_subnet_is_refused_not_confirmed() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac, _doc) = setup();
        let shown = current(&city, &proj, &iac);
        let other = shown.iter().find(|p| p.id == id("SubnetB")).unwrap();
        let inside = (
            (other.rect.min.0 + other.rect.max.0) / 2,
            (other.rect.min.1 + other.rect.max.1) / 2,
        );
        let landed = subnet_at(&shown, inside).map(|p| p.id.clone());
        assert_eq!(landed, Some(id("SubnetB")), "落とし先の判定が違う");
        // 確認ではなく拒否
        match iac_core::subnet_move::decide(iac.resources(), &id("WebA"), landed.as_ref()) {
            iac_core::subnet_move::DropOutcome::Refuse(why) => {
                assert!(why.contains("VPC"), "理由が具体的でない: {why}")
            }
            other => panic!("別の VPC なのに拒否されていない: {other:?}"),
        }
    }

    /// 所属の仮変更を織り込んで判定する（docs/28 §4.2.3）。
    ///
    /// Subnet を移すと元の Subnet・親の VPC・兄弟の Subnet の矩形も変わるので、
    /// 座標だけ差し替えて見ると、移った先以外との重なりを見落とす。
    #[test]
    fn the_check_accounts_for_the_new_membership_not_just_the_new_cell() {
        use game_app::play::rendering::enclosures::{visible, visible_with};

        let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json").unwrap();
        let doc = doc_from_str(&json);
        let (city, iac) = board_of(&doc);
        let occupied: BTreeSet<(i32, i32)> = city.pos.values().copied().collect();
        let at = cells(&city, &iac);

        // 所属を差し替えると矩形が変わる——差し替えを無視していたら同じになる
        let plain = visible(&doc.resources, &at, &occupied);
        let moved = visible_with(
            &doc.resources,
            &at,
            &occupied,
            Some((&id("AppA"), &id("SubnetPublic"))),
        );
        assert_ne!(
            plain, moved,
            "所属を仮に差し替えても矩形が変わらない（仮変更が効いていない）"
        );

        // 最後の1台を移しても、元の Subnet は空の囲いとして残る（§2.1.3）
        let private_before = plain
            .iter()
            .find(|p| p.id == id("SubnetPrivate"))
            .expect("移す前に SubnetPrivate が出ていない");
        let private_after = moved
            .iter()
            .find(|p| p.id == id("SubnetPrivate"))
            .expect("最後の1台を移したら、元の SubnetPrivate が画面から消えた");
        assert_ne!(
            private_before.rect, private_after.rect,
            "移した元の Subnet の矩形が変わっていない（抜けていない）"
        );
    }

    /// 正本は複製せず、差し替えは導出の中だけ（§4.2.3）——向きは常に正本 → 表示。
    #[test]
    fn the_provisional_move_does_not_touch_the_template() {
        use game_app::play::rendering::enclosures::visible_with;

        let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json").unwrap();
        let doc = doc_from_str(&json);
        let (city, iac) = board_of(&doc);
        let occupied: BTreeSet<(i32, i32)> = city.pos.values().copied().collect();
        let before = doc.clone();

        let _ = visible_with(
            &doc.resources,
            cells(&city, &iac),
            &occupied,
            Some((&id("AppA"), &id("SubnetPublic"))),
        );
        assert_eq!(doc, before, "仮の差し替えで正本が変わっている");
    }
}

/// 新しく置いた建物（どの Subnet にも属さない）を Subnet の枠へ入れる（docs/28 §4.2）。
///
/// `Loose` → Subnet の道は在る（`can_move` はいま値が入っているかを見ない・`plan` は
/// `from: None` を通す）。詰まりうるのは幾何の門（`refuses_overlap`）——枠の中の空きマスは
/// 余白の輪の上にあり、落とすと枠が1マス広がって、隣に触れる側では断られる。
/// 「触れない側なら通る」を固定する。
mod loose_to_subnet {
    use super::*;
    use game_app::iac::author::place;
    use sim_core::catalog::ServiceRef;

    /// 枠の中のマス。左が落とせる・右が断られる。
    type Sorted = (Vec<(i32, i32)>, Vec<(i32, i32)>);

    /// 枠の中で落とせる／落とせないマスを数える。
    fn cells_in(
        shown: &[game_app::board::enclosure_layout::PlacedEnclosure],
        city: &CityGraph,
        iac: &IaCState,
        who: &LogicalId,
        target: &LogicalId,
    ) -> Sorted {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let rect = shown.iter().find(|p| p.id == *target).unwrap().rect;
        let occupied: std::collections::BTreeSet<(i32, i32)> = city
            .graph
            .nodes()
            .iter()
            .filter(|n| proj.is_shown(n.id))
            .filter_map(|n| proj.display_pos(city, n.id))
            .collect();
        let before = |i: &LogicalId| {
            let node = iac.bindings.owner_of(i)?;
            proj.is_shown(node).then(|| proj.display_pos(city, node))?
        };
        let (mut ok, mut refused) = (Vec::new(), Vec::new());
        for y in rect.min.1..=rect.max.1 {
            for x in rect.min.0..=rect.max.0 {
                let cell = (x, y);
                if !game_app::play::design::city::is_buildable(cell)
                    || proj.node_at(city, cell).is_some()
                {
                    continue;
                }
                if enclosures::subnet_at(shown, cell).map(|p| &p.id) != Some(target) {
                    continue;
                }
                // 本番と同じ門（`placement::refuses_overlap` が読むのと同じ1本）
                if enclosures::worsening_clash(
                    iac.resources(),
                    &occupied,
                    before,
                    who,
                    cell,
                    Some(target),
                    proj.empty_seats.here(),
                )
                .is_some()
                {
                    refused.push(cell);
                } else {
                    ok.push(cell);
                }
            }
        }
        (ok, refused)
    }

    #[test]
    fn a_freshly_placed_building_can_be_dropped_into_a_subnet() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (mut city, mut iac, _catalog) = imported();
        let mut allocator = Default::default();

        // パレットで EC2 を置く（どの Subnet の外の空きマス）
        let placed = place(
            &mut city,
            &mut iac.document,
            &mut iac.bindings,
            &mut allocator,
            ServiceRef::new("ec2", "t3.micro"),
            (14, 8),
            None,
            // 選ばない経路（docs/33 段3）——正本に何も書かれない
            game_app::iac::author::Into::Nowhere,
            &Default::default(),
        )
        .expect("置けない");
        let new_id = placed.logical_id;
        // 置いた直後は何も書かれていない（docs/20 §2.1）
        assert_eq!(
            iac_core::enclosure::subnet_of(iac.resources(), &new_id),
            None,
            "新規配置で SubnetId が書かれている（誰も選んでいないものを書いている）"
        );

        let shown = enclosures::current(&city, &proj, &iac);
        let (ok, refused) = cells_in(&shown, &city, &iac, &new_id, &id("SubnetPublic"));
        // 1マスも通らないなら、この操作は実機で不可能
        assert!(
            !ok.is_empty(),
            "枠の中のどのマスも幾何の門に断られる（Loose を Subnet へ入れられない）"
        );
        // 隣の Subnet に触れる側は断られる——枠が1マス広がるため（正しい拒否。
        // 文言は `refusal_message` が見る・docs/32 §3.2）
        assert!(
            !refused.is_empty(),
            "枠の広がりを誰も見ていない（この番人の前提が変わった）"
        );

        // 空の Subnet にも入れられるが、どのマスでもではない（`SUBNET_GAP` = 2・docs/52）。
        // 1台入れると外接矩形＋余白で枠が右へ1つずれ、右端の列へ落とすと
        // `grown(SUBNET_GAP)` が隣の `SubnetPrivate` に届く——正しい拒否。
        // 「全部通る」に戻さない（戻すと、隣に食い込む配置を通す）
        let (empty_ok, empty_refused) = cells_in(&shown, &city, &iac, &new_id, &id("SubnetEmpty"));
        assert!(
            !empty_ok.is_empty(),
            "空の Subnet へ1マスも入れられない（この操作が実機で不可能になっている）"
        );
        // 断られるのは隣に近い側だけ——枠ごと入れなくなっていたら、別の壊れ方
        assert!(
            empty_ok.len() > empty_refused.len(),
            "空の Subnet で断られるほうが多い: 通る {empty_ok:?} / 断られる {empty_refused:?}"
        );

        // --- 通るマスへ落とす: 確認 → 適用 → 正本に `Ref` が入る ---
        let drop_cell = ok[0];
        let landed = enclosures::subnet_at(&shown, drop_cell).expect("落ちない");
        let DropOutcome::Confirm(mv) = decide(iac.resources(), &new_id, Some(&landed.id)) else {
            panic!("確認が出ない（まだどこにも属していない建物を移せていない）");
        };
        // `from` は「未設定」——移せない理由ではない
        assert_eq!(mv.from, None, "from が未設定になっていない");

        apply_like_hud(&mut city, &mut iac, subnet_move_window::to_action(&mv));
        assert_eq!(
            iac_core::enclosure::subnet_of(iac.resources(), &new_id),
            Some(id("SubnetPublic")),
            "確認を通したのに SubnetId が書かれていない"
        );
        // `VpcId` は書かない（所属は Subnet 参照から導く・docs/28 §4.2.3）
        assert!(
            iac.resources()
                .get(&new_id)
                .and_then(|r| r.props())
                .map(|p| p.get("VpcId").is_none())
                .unwrap_or(true),
            "VpcId を直接書いている（所属は Subnet 参照から導くこと）"
        );
    }
}

/// 掴んだ建物は、少なくとも隣のどこかへ動かせる（docs/32 段3）。
///
/// 「囲ってしまう嘘」までドラッグに効かせると、建物が1マスも動かせなくなる
/// ——建物を動かせば、属する枠は必ず伸びるから。
/// 動かせることだけを見る（どこへ動かせるかは構成によって変わってよい）。
mod can_still_move {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn no_building_is_frozen_in_place() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        for fixture in ["enclosure-demo.json", "two-vpcs-demo.json"] {
            let (city, iac) = board_of_fixture(fixture);
            let occupied: BTreeSet<(i32, i32)> = city
                .graph
                .nodes()
                .iter()
                .filter(|n| proj.is_shown(n.id))
                .filter_map(|n| proj.display_pos(&city, n.id))
                .collect();
            let before = |i: &LogicalId| {
                let node = iac.bindings.owner_of(i)?;
                proj.is_shown(node).then(|| proj.display_pos(&city, node))?
            };
            let shown = enclosures::current(&city, &proj, &iac);
            let ids: Vec<LogicalId> = iac
                .resources()
                .iter()
                .filter(|(id, _)| iac.bindings.owner_of(id).is_some())
                .map(|(id, _)| id.clone())
                .collect();
            assert!(!ids.is_empty(), "{fixture}: 盤面に建物が無い");

            for id in &ids {
                let at = before(id).unwrap_or_else(|| panic!("{fixture}/{id:?} が盤面に無い"));
                // 8近傍のうち、置けるマス
                let around: Vec<(i32, i32)> = (-1..=1)
                    .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
                    .filter(|(dx, dy)| (*dx, *dy) != (0, 0))
                    .map(|(dx, dy)| (at.0 + dx, at.1 + dy))
                    .filter(|c| {
                        game_app::play::design::city::is_buildable(*c)
                            && proj.node_at(&city, *c).is_none()
                    })
                    .collect();
                assert!(
                    !around.is_empty(),
                    "{fixture}/{}: 隣に空きマスが無い（前提が崩れている）",
                    id.as_str()
                );
                let movable = around.iter().filter(|c| {
                    let landed = enclosures::subnet_at(&shown, **c).map(|p| p.id.clone());
                    let into = landed.as_ref().filter(|to| {
                        matches!(
                            decide(iac.resources(), id, Some(to)),
                            DropOutcome::Confirm(_)
                        )
                    });
                    enclosures::worsening_clash(
                        iac.resources(),
                        &occupied,
                        before,
                        id,
                        **c,
                        into,
                        proj.empty_seats.here(),
                    )
                    .is_none()
                });
                assert!(
                    movable.count() > 0,
                    "{fixture}/{}: 隣接する {} マスのどこへも動かせない\
                     （幾何の判定が厳しすぎる——docs/32 段3）",
                    id.as_str(),
                    around.len()
                );
            }
        }
    }
}

/// 断るなら、どの枠とぶつかるのかを言う（docs/32 §2.1・段2）。
///
/// 一律に「別のネットワークの枠と重なります」と出すと、同じ VPC の中の別 Subnet との
/// ぶつかりでも別の VPC に入れようとしたと読め、原因を取り違えたまま操作を諦める。
mod refusal_message {
    use super::*;
    use game_app::play::rendering::enclosures::{Clash, worsening_clash};
    use std::collections::BTreeSet;

    /// その盤面で起きうる拒否を全部集める。
    fn all_refusals(fixture: &str) -> Vec<Clash> {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac) = board_of_fixture(fixture);
        let occupied: BTreeSet<(i32, i32)> = city
            .graph
            .nodes()
            .iter()
            .filter(|n| proj.is_shown(n.id))
            .filter_map(|n| proj.display_pos(&city, n.id))
            .collect();
        let before = |i: &LogicalId| {
            let node = iac.bindings.owner_of(i)?;
            proj.is_shown(node).then(|| proj.display_pos(&city, node))?
        };
        let shown = enclosures::current(&city, &proj, &iac);
        let ids: Vec<LogicalId> = iac
            .resources()
            .iter()
            .filter(|(id, _)| iac.bindings.owner_of(id).is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut out = Vec::new();
        for id in &ids {
            for y in 0..game_app::play::design::city::GRID_H {
                for x in 0..game_app::play::design::city::GRID_W {
                    let cell = (x, y);
                    if !game_app::play::design::city::is_buildable(cell)
                        || proj.node_at(&city, cell).is_some()
                    {
                        continue;
                    }
                    let landed = enclosures::subnet_at(&shown, cell).map(|p| p.id.clone());
                    let into = landed.as_ref().filter(|to| {
                        matches!(
                            decide(iac.resources(), id, Some(to)),
                            DropOutcome::Confirm(_)
                        )
                    });
                    if let Some(c) = worsening_clash(
                        iac.resources(),
                        &occupied,
                        before,
                        id,
                        cell,
                        into,
                        proj.empty_seats.here(),
                    ) {
                        out.push(c);
                    }
                }
            }
        }
        out
    }

    /// 文言に、ぶつかる両方の囲いの名前が出る。
    #[test]
    fn every_refusal_names_the_two_frames() {
        for fixture in ["enclosure-demo.json", "two-vpcs-demo.json"] {
            let refusals = all_refusals(fixture);
            assert!(!refusals.is_empty(), "{fixture}: 拒否が1件も起きない");
            for c in &refusals {
                let msg = c.message(enclosures::Doing::Moving);
                for name in [c.between.0.as_str(), c.between.1.as_str()] {
                    assert!(
                        msg.contains(name),
                        "{fixture}: 文言に {name} が出ていない: {msg}"
                    );
                }
                // 名前を出しても「重なる」ことが読めなければ意味がない
                assert!(
                    msg.contains("重なります"),
                    "{fixture}: 何が起きるか読めない: {msg}"
                );
            }
        }
    }

    /// 同じ VPC の中のぶつかりを「別のネットワーク」と言わない。
    /// `enclosure-demo.json` は VPC 1つなので、ここで起きる拒否はすべて同じネットワークの中。
    #[test]
    fn a_clash_inside_one_vpc_does_not_claim_another_network() {
        let refusals = all_refusals("enclosure-demo.json");
        assert!(!refusals.is_empty(), "拒否が1件も起きない");
        for c in &refusals {
            assert!(
                !c.across_vpcs,
                "VPC が1つしか無いのに別のネットワーク扱い: {:?}",
                c.between
            );
            assert!(
                !c.message(enclosures::Doing::Moving)
                    .contains("別のネットワーク"),
                "同じ VPC の中なのに「別のネットワーク」と出ている: {}",
                c.message(enclosures::Doing::Moving)
            );
        }
    }

    /// VPC をまたぐぶつかりは、そう言う。
    #[test]
    fn a_clash_across_vpcs_says_so() {
        let refusals = all_refusals("two-vpcs-demo.json");
        let across: Vec<&Clash> = refusals.iter().filter(|c| c.across_vpcs).collect();
        assert!(
            !across.is_empty(),
            "VPC が2つある盤面で、またぐ拒否が1件も出ない"
        );
        for c in across {
            assert!(
                c.message(enclosures::Doing::Moving)
                    .contains("別のネットワーク"),
                "またいでいるのに言っていない: {}",
                c.message(enclosures::Doing::Moving)
            );
        }
    }
}

/// Subnet 間の移動が幾何の門で塞がれていないか。
///
/// 最後の1台を移すと元の Subnet が空になり、席を探し直す。席の条件が厳しすぎると全候補が
/// 落ちて `FALLBACK_SEAT` へ行き、兄弟と同じ矩形になって「枠が重なります」で移動が断られる。
/// 判定は「増やさないことだけ止める」——崩れると、初期構成で最初にやりたい操作が塞がる。
mod moving_between_subnets {
    use super::*;
    use game_app::iac::author::{
        SANDBOX_PRIVATE_SUBNET, SANDBOX_PUBLIC_SUBNET, place, sandbox_network,
    };
    use sim_core::catalog::ServiceRef;

    fn id_of(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 種まきしたネットワーク＋Public に EC2 を1台。
    fn seeded_with_one_ec2() -> (CityGraph, IaCState, LogicalId) {
        let mut city = CityGraph::default();
        let mut iac = IaCState {
            document: Some(sandbox_network()),
            ..Default::default()
        };
        let into = id_of(SANDBOX_PUBLIC_SUBNET);
        let state = &mut iac;
        let placed = place(
            &mut city,
            &mut state.document,
            &mut state.bindings,
            &mut state.allocator,
            ServiceRef::new("ec2", "t3.micro"),
            (10, 8),
            None,
            game_app::iac::author::Into::Subnet(&into),
            &Default::default(),
        )
        .expect("置けない");
        let logical = placed.logical_id;
        (city, iac, logical)
    }

    /// 初期構成で Public → Private の移動ができる。
    #[test]
    fn the_only_building_can_move_to_the_other_subnet() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac, logical) = seeded_with_one_ec2();
        let private = id_of(SANDBOX_PRIVATE_SUBNET);

        let shown = enclosures::current(&city, &proj, &iac);
        let target = a_cell_that_lands_in(&shown, &city, &private);
        let landed = enclosures::subnet_at(&shown, target).map(|p| p.id.clone());
        assert_eq!(landed, Some(private.clone()), "Private の枠に落ちない");

        // ① 操作の規則は確認を出す
        let outcome = decide(iac.resources(), &logical, landed.as_ref());
        assert!(
            matches!(outcome, DropOutcome::Confirm(_)),
            "確認が出ない: {outcome:?}"
        );

        // ② 幾何の門が断らない
        let occupied: std::collections::BTreeSet<(i32, i32)> = city
            .graph
            .nodes()
            .iter()
            .filter(|n| proj.is_shown(n.id))
            .filter_map(|n| proj.display_pos(&city, n.id))
            .collect();
        let at = |i: &LogicalId| {
            let node = iac.bindings.owner_of(i)?;
            proj.is_shown(node).then(|| proj.display_pos(&city, node))?
        };
        let clash = enclosures::worsening_clash(
            iac.resources(),
            &occupied,
            at,
            &logical,
            target,
            landed.as_ref(),
            proj.empty_seats.here(),
        );
        assert!(
            clash.is_none(),
            "幾何の門が Subnet 間の移動を断っている: {:?}",
            clash.map(|c| c.message(enclosures::Doing::Moving))
        );
    }

    /// 落とし先は「動かす前」の枠で決まる——プレイヤーが狙うのは、見えている枠。
    ///
    /// 掴んだ建物の枠は中身の外接矩形なので一緒に動く。動かした後に決めると、建物は
    /// 「自分の Subnet の中」に居ることになり、確認が出ないまま枠だけが動く。
    #[test]
    fn judging_after_the_move_would_lose_the_target() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (mut city, iac, logical) = seeded_with_one_ec2();
        let private = id_of(SANDBOX_PRIVATE_SUBNET);
        let before = enclosures::current(&city, &proj, &iac);
        let target = a_cell_that_lands_in(&before, &city, &private);
        let node = iac.bindings.owner_of(&logical).expect("盤面に居ない");

        // 動かす前——狙った枠が落とし先
        let landed_before = enclosures::subnet_at(&before, target).map(|p| p.id.clone());
        assert_eq!(landed_before, Some(private.clone()));

        // 動かした後——自分の枠が付いてきて、答えが変わる
        city.pos.insert(node, target);
        let after = enclosures::current(&city, &proj, &iac);
        let landed_after = enclosures::subnet_at(&after, target).map(|p| p.id.clone());
        assert_ne!(
            landed_after, landed_before,
            "動かした後でも同じ答えになる（この番人の前提が変わった——\
             変わったなら順序の制約は要らなくなったということ）"
        );
        assert_eq!(
            decide(iac.resources(), &logical, landed_after.as_ref()),
            DropOutcome::Nothing,
            "動かした後で決めると「何も起きない」——実機の症状そのもの"
        );
        // 動かす前で決めれば確認が出る
        assert!(matches!(
            decide(iac.resources(), &logical, landed_before.as_ref()),
            DropOutcome::Confirm(_)
        ));
    }

    /// 空になった元の Subnet が、移った先と同じ場所に座らない。
    /// 同じ矩形になると「枠が重なる」で断られ、移動が永久にできなくなる。
    #[test]
    fn the_emptied_subnet_does_not_land_on_top_of_the_other() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac, logical) = seeded_with_one_ec2();
        let private = id_of(SANDBOX_PRIVATE_SUBNET);
        let shown = enclosures::current(&city, &proj, &iac);
        let target = a_cell_that_lands_in(&shown, &city, &private);
        let occupied: std::collections::BTreeSet<(i32, i32)> = city
            .graph
            .nodes()
            .iter()
            .filter(|n| proj.is_shown(n.id))
            .filter_map(|n| proj.display_pos(&city, n.id))
            .collect();
        let at = |i: &LogicalId| {
            let node = iac.bindings.owner_of(i)?;
            proj.is_shown(node).then(|| proj.display_pos(&city, node))?
        };
        let after = enclosures::visible_with(
            iac.resources(),
            |i: &LogicalId| {
                if *i == logical { Some(target) } else { at(i) }
            },
            &occupied,
            Some((&logical, &private)),
        );
        let rect = |name: &str| {
            after
                .iter()
                .find(|p| p.id == id_of(name))
                .unwrap_or_else(|| panic!("{name} の矩形が無い"))
                .rect
        };
        assert_ne!(
            rect(SANDBOX_PUBLIC_SUBNET),
            rect(SANDBOX_PRIVATE_SUBNET),
            "空になった Subnet が移った先と同じ矩形に座った（席が見つからず落ちている）"
        );
    }
}

/// 枠が広がっても行き止まりにしない（docs/33 段4）。
///
/// 選んだ Subnet の枠から離して置くと枠は必ず伸びる（外接矩形＋余白・docs/28 §2.1.3）。
/// 伸びることは正しく、画面もそう伝えるので禁止も補正もしない（段4 は現状維持で閉じた）。
/// 代わりに置き直せることを固定する——塞がると「広げてしまったが直せない」になる（docs/28 §4.2.3）。
mod a_stretched_frame_is_not_a_dead_end {
    use super::*;
    use game_app::iac::author::{SANDBOX_PUBLIC_SUBNET, place, sandbox_network};
    use sim_core::catalog::ServiceRef;
    use std::collections::BTreeSet;

    #[test]
    fn a_building_placed_far_away_can_still_be_moved_back() {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let mut city = CityGraph::default();
        let mut iac = IaCState {
            document: Some(sandbox_network()),
            ..Default::default()
        };
        let into = LogicalId::parse(SANDBOX_PUBLIC_SUBNET).unwrap();
        let mut far = None;
        // 枠の中に1台、そして遠くに1台（枠が大きく伸びる）
        for cell in [(6, 2), (20, 12)] {
            let st = &mut iac;
            let placed = place(
                &mut city,
                &mut st.document,
                &mut st.bindings,
                &mut st.allocator,
                ServiceRef::new("ec2", "t3.micro"),
                cell,
                None,
                game_app::iac::author::Into::Subnet(&into),
                &Default::default(),
            )
            .expect("置けない");
            far = Some(placed.logical_id);
        }
        let far = far.expect("正本のリソースが無い");

        let shown = enclosures::current(&city, &proj, &iac);
        let occupied: BTreeSet<(i32, i32)> = city
            .graph
            .nodes()
            .iter()
            .filter(|n| proj.is_shown(n.id))
            .filter_map(|n| proj.display_pos(&city, n.id))
            .collect();
        let at = |i: &LogicalId| {
            let n = iac.bindings.owner_of(i)?;
            proj.is_shown(n).then(|| proj.display_pos(&city, n))?
        };
        // 盤面のどこへでも動かせるかを数える
        let (mut movable, mut refused) = (0, 0);
        for y in 0..game_app::play::design::city::GRID_H {
            for x in 0..game_app::play::design::city::GRID_W {
                let cell = (x, y);
                if !game_app::play::design::city::is_buildable(cell)
                    || proj.node_at(&city, cell).is_some()
                {
                    continue;
                }
                let landed = enclosures::subnet_at(&shown, cell).map(|p| p.id.clone());
                let moving = landed.as_ref().filter(|to| {
                    matches!(
                        decide(iac.resources(), &far, Some(to)),
                        DropOutcome::Confirm(_)
                    )
                });
                match enclosures::worsening_clash(
                    iac.resources(),
                    &occupied,
                    at,
                    &far,
                    cell,
                    moving,
                    proj.empty_seats.here(),
                ) {
                    Some(_) => refused += 1,
                    None => movable += 1,
                }
            }
        }
        // ほとんどどこへでも動かせる——広げてしまっても直せる
        assert!(
            movable > refused * 10,
            "枠が広がった後、動かせるマスが少なすぎる（置き直せない＝行き止まり）: \
             動かせる {movable} / 断られる {refused}"
        );

        // 書き出しも通る——見た目が広いだけで、正本は壊れていない
        assert!(
            game_app::iac::export::export_cfn_template(
                iac.document.as_ref().unwrap(),
                game_app::iac::export::ExportSource::TemplateOnly,
                &Default::default(),
            )
            .is_ok(),
            "枠が広がると書き出せなくなる"
        );
    }
}

// =============================================================================
// 確認の答えを当てる（本番の `subnet_move_window::settle`・docs/71 R3-2 まとまり C）
// =============================================================================

mod settle {
    use super::*;
    use game_app::dialogs::{FrontDialog, FrontWindow};
    use game_app::play::diagnostics::notice::{NoticeStyle, Notices, Topic};
    use game_app::play::placement::subnet_move_window::{Answer, PendingSubnetMove, settle};

    /// AppA（SubnetPrivate）を SubnetPublic のマスへ落として、確認を開いたところ
    struct Asking {
        city: CityGraph,
        iac: IaCState,
        catalog: Catalog,
        dialog: FrontDialog,
        pending: PendingSubnetMove,
        notices: Notices,
        node: sim_core::NodeId,
        from_cell: (i32, i32),
        drop_cell: (i32, i32),
    }

    fn asking() -> Asking {
        let proj = game_app::play::rendering::board_view::BoardProjection::default();
        let (city, iac, catalog) = imported();
        let node = iac.bindings.owner_of(&id("AppA")).expect("AppA が居ない");
        let from_cell = city.pos[&node];
        let shown = enclosures::current(&city, &proj, &iac);
        let drop_cell = a_cell_that_lands_in(&shown, &city, &id("SubnetPublic"));
        let landed = enclosures::subnet_at(&shown, drop_cell).unwrap();
        let DropOutcome::Confirm(mv) = decide(iac.resources(), &id("AppA"), Some(&landed.id))
        else {
            panic!("確認が出ない");
        };
        let mut dialog = FrontDialog::default();
        let mut pending = PendingSubnetMove::default();
        subnet_move_window::open(
            &mut dialog,
            &mut pending,
            PendingMove {
                node,
                to_cell: drop_cell,
                mv,
            },
        );
        Asking {
            city,
            iac,
            catalog,
            dialog,
            pending,
            notices: Notices::default(),
            node,
            from_cell,
            drop_cell,
        }
    }

    fn answer(a: &mut Asking, answer: Answer) -> Option<game_app::play::project::edit::EditAction> {
        let resources = a.iac.resources().clone();
        settle(
            answer,
            &mut a.dialog,
            &mut a.pending,
            &mut a.city,
            &resources,
            &mut a.notices,
        )
    }

    /// 答えるまで設計を書かず、「はい」で位置が動き、正本は編集の経路で変わる
    #[test]
    fn only_yes_moves_the_building_and_the_template_changes_through_the_edit_path() {
        let mut a = asking();
        let before_doc = a.iac.document.clone();

        assert!(answer(&mut a, Answer::Waiting).is_none());
        assert_eq!(a.city.pos[&a.node], a.from_cell, "答える前に位置が動いた");
        assert_eq!(a.iac.document, before_doc, "答える前に正本が変わった");
        assert!(a.pending.0.is_some(), "答える前に確認が消えた");

        let action = answer(&mut a, Answer::Move).expect("「はい」で編集が返らない");
        assert_eq!(
            a.city.pos[&a.node], a.drop_cell,
            "「はい」で位置が動いていない"
        );
        assert!(a.pending.0.is_none(), "答えたのに確認が残った");
        assert!(
            !a.dialog.is_open(FrontWindow::ConfirmSubnetMove),
            "答えたのに窓が開いている"
        );
        assert_eq!(
            a.iac.document, before_doc,
            "⚠️ **settle が正本を直に書いた**——正本を書く入口は編集の経路の1本"
        );

        game_app::play::project::apply_edits(
            &mut a.city,
            &mut a.iac,
            &Default::default(),
            &a.catalog,
            game_app::play::project::TuneRule::Free,
            [action],
        )
        .expect("当てられる");
        assert_eq!(
            subnet_of(&a.iac, "AppA"),
            Some(id("SubnetPublic")),
            "所属が変わっていない"
        );
    }

    /// 「はい」の時点で判定し直し、成り立たなければ書かずに理由を出す
    #[test]
    fn yes_after_the_board_changed_writes_nothing_and_says_why() {
        let mut a = asking();
        // 確認を出している間に、同じ移動が別の道で済んだ（もう確認の要る移動ではない）
        let mv = a.pending.0.as_ref().unwrap().mv.clone();
        apply_like_hud(&mut a.city, &mut a.iac, subnet_move_window::to_action(&mv));
        let doc_now = a.iac.document.clone();

        assert!(
            answer(&mut a, Answer::Move).is_none(),
            "成り立たないのに編集を返した"
        );
        assert_eq!(
            a.city.pos[&a.node], a.from_cell,
            "成り立たないのに位置が動いた"
        );
        assert_eq!(a.iac.document, doc_now, "成り立たないのに正本が変わった");
        let notice = a.notices.get(Topic::Board).expect("理由を出していない");
        assert_eq!(notice.style, NoticeStyle::Failure);
        assert!(a.pending.0.is_none(), "答えたのに確認が残った");
    }

    /// 取消は閉じるだけ——戻す処理は無く、何も書いていない
    #[test]
    fn cancelling_closes_and_writes_nothing() {
        let mut a = asking();
        let before_doc = a.iac.document.clone();
        assert!(answer(&mut a, Answer::Cancel).is_none());
        assert_eq!(a.city.pos[&a.node], a.from_cell);
        assert_eq!(a.iac.document, before_doc);
        assert!(a.pending.0.is_none());
        assert!(!a.dialog.is_open(FrontWindow::ConfirmSubnetMove));
        assert!(a.notices.get(Topic::Board).is_none(), "取消で報せが出た");
    }
}
