//! 落としたマスが、どの入り先を意味するか（docs/36 段1）。
//!
//! これは「矩形から所属を導出」ではない（docs/28 §2.1.2 と矛盾しない）——
//! 導出は毎フレーム黙って起きるが、こちらは人が1回落とした明示の入力を
//! 正本の編集へ翻訳する（docs/28 §4.2.2 のドラッグ＋確認と同じ形）。
//!
//! ここが決めるのは「どこへ書くか」だけで、書くのは `author::place` である。

use std::collections::BTreeSet;

use game_app::play::rendering::enclosures::{DropTarget, drop_target, visible};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::enclosure::enclosures_of;
use iac_core::{IaCProperties, IaCResource};

/// 建物の論理IDと、いま映っているマス。
type Placed = Vec<(LogicalId, (i32, i32))>;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn res(cfn_type: &str, props: &[(&str, CfnValue)]) -> IaCResource {
    let mut r = IaCResource::new(cfn_type);
    let mut bag = PropertyBag::new();
    for (k, v) in props {
        bag.insert((*k).to_string(), v.clone());
    }
    r.properties = Some(bag);
    r
}

fn refer(to: &str) -> CfnValue {
    CfnValue::reference(to).unwrap()
}

/// VPC 1つ・Subnet 2つ・それぞれに建物1つ。
///
/// 中身のある Subnet にする——空だと矩形が「席」になり、位置が席の決め方に依存する
/// （席の規則はここの主題ではない）。
fn a_vpc_with_two_subnets() -> (IaCProperties, Placed) {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    let mut at = Vec::new();
    for (subnet, host, cell) in [("SubnetA", "WebA", (4, 4)), ("SubnetB", "WebB", (12, 4))] {
        p.insert(
            id(subnet),
            res("AWS::EC2::Subnet", &[("VpcId", refer("Vpc"))]),
        )
        .unwrap();
        p.insert(
            id(host),
            res("AWS::EC2::Instance", &[("SubnetId", refer(subnet))]),
        )
        .unwrap();
        at.push((id(host), cell));
    }
    (p, at)
}

fn shown_of(
    p: &IaCProperties,
    at: &[(LogicalId, (i32, i32))],
) -> Vec<game_app::board::enclosure_layout::PlacedEnclosure> {
    let occupied: BTreeSet<(i32, i32)> = at.iter().map(|(_, c)| *c).collect();
    visible(
        p,
        |want| at.iter().find(|(i, _)| i == want).map(|(_, c)| *c),
        &occupied,
    )
}

fn target(p: &IaCProperties, at: &[(LogicalId, (i32, i32))], cell: (i32, i32)) -> DropTarget {
    drop_target(&shown_of(p, at), &enclosures_of(p), cell)
}

/// 番人1: Subnet の枠の中は、その Subnet だけ。
#[test]
fn a_drop_inside_a_subnet_names_that_subnet_only() {
    let (p, at) = a_vpc_with_two_subnets();
    assert_eq!(
        target(&p, &at, (4, 4)),
        DropTarget::Subnet(id("SubnetA")),
        "建物の居るマスが SubnetA と読めない"
    );
    assert_eq!(
        target(&p, &at, (12, 4)),
        DropTarget::Subnet(id("SubnetB")),
        "⚠️ 兄弟の Subnet を取り違えている"
    );
}

/// 番人2: VPC の中・Subnet の外は「帯」——所属を決めない。
///
/// Subnet を勝手に選ぶと「確認なしに所属を書く」ことになる（docs/36 §5.1 の2）。
#[test]
fn a_drop_between_the_subnets_decides_nothing_by_itself() {
    let (p, at) = a_vpc_with_two_subnets();
    // 2つの Subnet の間（VPC の中だが、どちらの Subnet の矩形にも入らない）
    let between = (8, 4);
    match target(&p, &at, between) {
        DropTarget::Band { vpc, subnets } => {
            assert_eq!(vpc, id("Vpc"));
            assert_eq!(
                subnets,
                vec![id("SubnetA"), id("SubnetB")],
                "その VPC の Subnet 群を出していない"
            );
        }
        other => panic!("帯として読めていない: {other:?}"),
    }
}

/// 番人3: VPC の外は何も書かない。
///
/// S3・CloudFront・素の Lambda はここが正常（docs/36 §2.2）。
#[test]
fn a_drop_outside_every_frame_writes_nothing() {
    let (p, at) = a_vpc_with_two_subnets();
    assert_eq!(
        target(&p, &at, (30, 16)),
        DropTarget::Outside,
        "囲いの外なのに入り先を決めている"
    );
}

/// 別の VPC の Subnet を選択肢に混ぜない。
///
/// 混ざると、帯の窓で実物では作れない構成を選べてしまう（docs/28 §4.2.3）。
#[test]
fn the_band_never_offers_a_subnet_from_another_vpc() {
    let mut p = IaCProperties::new();
    let mut at = Vec::new();
    for (vpc, subnet, host, cell) in [
        ("VpcA", "SubA", "WebA", (3, 3)),
        ("VpcB", "SubB", "WebB", (20, 12)),
    ] {
        p.insert(id(vpc), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        p.insert(
            id(subnet),
            res("AWS::EC2::Subnet", &[("VpcId", refer(vpc))]),
        )
        .unwrap();
        p.insert(
            id(host),
            res("AWS::EC2::Instance", &[("SubnetId", refer(subnet))]),
        )
        .unwrap();
        at.push((id(host), cell));
    }
    // VpcA の枠の中で、SubA の矩形の外を探す
    let shown = shown_of(&p, &at);
    let vpc_a = shown
        .iter()
        .find(|e| e.id == id("VpcA"))
        .expect("VpcA の枠");
    let sub_a = shown
        .iter()
        .find(|e| e.id == id("SubA"))
        .expect("SubA の枠");
    let band = (vpc_a.rect.min.0..=vpc_a.rect.max.0)
        .flat_map(|x| (vpc_a.rect.min.1..=vpc_a.rect.max.1).map(move |y| (x, y)))
        .find(|c| {
            !(sub_a.rect.min.0 <= c.0
                && c.0 <= sub_a.rect.max.0
                && sub_a.rect.min.1 <= c.1
                && c.1 <= sub_a.rect.max.1)
        })
        .expect("VpcA の枠の中に SubA の外のマスが1つも無い");
    match drop_target(&shown, &enclosures_of(&p), band) {
        DropTarget::Band { vpc, subnets } => {
            assert_eq!(vpc, id("VpcA"));
            assert_eq!(
                subnets,
                vec![id("SubA")],
                "⚠️ 別の VPC の Subnet が混ざっている"
            );
        }
        other => panic!("帯として読めていない（{band:?}）: {other:?}"),
    }
}

/// 番人4: 空 Subnet でも、配置後に再導出された枠が建物を囲む（docs/36 §2.1）。
///
/// 空の Subnet は外接矩形が作れず「席」に置かれ、建物を置くと矩形は場所も大きさも変わる。
/// それでも、落とした建物を囲んでいることはどこへ落としても成り立つこと
/// （崩れると「この枠に入れたのに、枠の外に立っている」になる）。
#[test]
fn an_empty_subnet_wraps_the_building_that_was_dropped_into_it() {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    p.insert(
        id("Empty"),
        res("AWS::EC2::Subnet", &[("VpcId", refer("Vpc"))]),
    )
    .unwrap();

    // ① 空のうちの枠——ここが「席」である
    let before = shown_of(&p, &[]);
    let seat = before
        .iter()
        .find(|e| e.id == id("Empty"))
        .expect("空の Subnet の枠が出ていない")
        .rect;

    // ② 席の中のどのマスへ落としても、③ が成り立つこと
    for x in seat.min.0..=seat.max.0 {
        for y in seat.min.1..=seat.max.1 {
            let cell = (x, y);
            // 落とした先がその Subnet だと読めること（読めなければ前提が崩れる）
            assert_eq!(
                target(&p, &[], cell),
                DropTarget::Subnet(id("Empty")),
                "席の中なのに Empty と読めない: {cell:?}"
            );
            // ③ 正本へ書いて、盤面へ置いた後の枠
            let mut after_props = p.clone();
            after_props
                .insert(
                    id("Host"),
                    res("AWS::EC2::Instance", &[("SubnetId", refer("Empty"))]),
                )
                .unwrap();
            let at = vec![(id("Host"), cell)];
            let after = shown_of(&after_props, &at);
            let rect = after
                .iter()
                .find(|e| e.id == id("Empty"))
                .expect("置いた後に Empty の枠が消えた")
                .rect;
            assert!(
                rect.contains(cell),
                "⚠️ 置いた建物を囲んでいない: 枠 {rect:?} / 建物 {cell:?}"
            );
            // 親の VPC も囲う——入れ子が読めなくなる
            let vpc = after
                .iter()
                .find(|e| e.id == id("Vpc"))
                .expect("置いた後に VPC の枠が消えた")
                .rect;
            assert!(
                vpc.contains(cell),
                "⚠️ VPC が中身を囲んでいない: 枠 {vpc:?} / 建物 {cell:?}"
            );
        }
    }
}

// =============================================================================
// 盤面に描かれないものを「中身」に数えない（docs/37 §12）
// =============================================================================

/// `SecurityGroup` だけの VPC でも枠が出ること。
///
/// SG は盤面に描かれない（docs/28 §2.3）のに中身に数えると、「中身は在るのに1つも映って
/// いない ⇒ 別の地面」と読まれ、枠が消える（docs/35 §6.3 と同じ形）。
///
/// `NETWORK_PARTS` に足す直し方は採らない——あの一覧は画面の NETWORK 節に出す型でもあり、
/// 入れると docs/34 段3 で分けた「属するネットワーク」と「この建物の Security Groups」が
/// 混ざる。「描かれるか」だけを見る `iac_core::enclosure::is_undrawn` で判定する。
#[test]
fn a_security_group_alone_does_not_hide_the_vpc_frame() {
    let show = |p: &IaCProperties| -> Vec<String> {
        visible(p, |_| None, &BTreeSet::new())
            .iter()
            .map(|e| format!("{:?} {}", e.kind, e.id.as_str()))
            .collect()
    };

    // ① VPC だけ（比較の土台）
    let mut bare = IaCProperties::new();
    bare.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    let a = show(&bare);

    // ② VPC ＋ その VPC を指す SG（盤面には何も描かれない）
    let mut with_sg = bare.clone();
    with_sg
        .insert(
            id("Sg"),
            res("AWS::EC2::SecurityGroup", &[("VpcId", refer("Vpc"))]),
        )
        .unwrap();
    let b = show(&with_sg);

    // ③ VPC ＋ SG ＋ 空の Subnet
    let mut with_subnet = with_sg.clone();
    with_subnet
        .insert(
            id("Sub"),
            res("AWS::EC2::Subnet", &[("VpcId", refer("Vpc"))]),
        )
        .unwrap();
    let c = show(&with_subnet);

    println!("\n===== SG が囲いを消すか（2026-08-12実測）=====");
    println!("  ① VPC だけ            : {a:?}");
    println!("  ② VPC ＋ SG           : {b:?}");
    println!("  ③ VPC ＋ SG ＋ 空Subnet: {c:?}");

    // これが本題——①で出ていた枠が②で消えるなら、疑いは本物
    assert!(!a.is_empty(), "前提が崩れている: VPC だけでも枠が出ない");
    assert!(
        !b.is_empty(),
        "⚠️ SG を1つ足しただけで VPC の枠が消えた（docs/37 §12 の疑いは本物）"
    );
    assert!(
        !c.is_empty(),
        "⚠️ SG が在ると、空 Subnet を足しても枠が出ない"
    );
}

// =============================================================================
// VPC の余白に落ちたとき何を訊くか（docs/52 §3.2）
// =============================================================================

/// RDS は「置けない」ではなく「複数の Subnet を選ぶ」。
///
/// `Nothing` に戻ると、VPC の中へ落としても黙って外に置かれる（docs/50 §3.4 D-19）。
#[test]
fn a_database_is_asked_for_several_subnets() {
    use game_app::play::{BandAsk, band_ask};
    use sim_core::catalog::ServiceRef;
    let s = |id: &str, v: &str| ServiceRef::new(id, v);
    assert_eq!(band_ask(Some(&s("rds", "db.t3.small"))), BandAsk::Many);
    // 単一の `SubnetId` を持つ種類は1つ選ぶ（従来のまま）
    assert_eq!(band_ask(Some(&s("ec2", "t3.small"))), BandAsk::One);
    // 書ける形が無い種類は訊かない——VPC の外へ置く
    assert_eq!(band_ask(Some(&s("s3", "standard"))), BandAsk::Nothing);
    assert_eq!(band_ask(Some(&s("alb", "default"))), BandAsk::Nothing);
    // Lambda も複数選ぶ（docs/53）——書き先の形は違うが、訊くことは同じ（`placement_shape` が分ける）
    assert_eq!(band_ask(Some(&s("lambda", "default"))), BandAsk::Many);
    // Fargate も複数選ぶ（docs/62）——書き先は2段の入れ子
    // （`NetworkConfiguration.AwsvpcConfiguration.Subnets`）
    assert_eq!(band_ask(Some(&s("fargate", "default"))), BandAsk::Many);
}

/// RDS の素材に、共有できる既存 Group が在るか。
///
/// 素材に `DBSubnetGroup` が無いと「既存を選ぶ」分岐が窓に出ず、新規作成の道しか確かめられない。
/// 同じ VPC のものだけ数える（`shareable_groups` の契約）。
#[test]
fn the_rds_fixture_offers_an_existing_group_to_share() {
    use game_app::iac::import::import_cfn_template;
    use game_app::play::shareable_groups;
    use iac_core::cfn::LogicalId;
    use sim_core::catalog::ServiceRef;

    let json = std::fs::read_to_string(format!(
        "{}/../../assets/fixtures/rds-into-subnet.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("実機確認用の素材が読めない");
    let doc = import_cfn_template(&json).expect("取り込めない").document;
    let groups = shareable_groups(
        &doc.resources,
        Some(&ServiceRef::new("rds", "db.t3.small")),
        &LogicalId::parse("Vpc").unwrap(),
    );
    assert_eq!(
        groups.len(),
        1,
        "⚠️ **共有できる既存 Group が拾えていない**——\
         窓に「既存の Group を選ぶ」が出ず、実機確認ができない: {groups:?}"
    );
}

/// 実機確認用の素材が、実際に「入れられる」状態か。
///
/// SG が1つも無い素材（`two-vpcs-demo.json`）では、awsvpc の窓は「この VPC に入れる」が
/// 押せない（docs/53 §3.1）。`fargate-into-subnet.json` が SG を持つことを、手で開く前に確かめる。
#[test]
fn the_manual_check_fixture_can_actually_hold_a_task() {
    use game_app::iac::import::import_cfn_template;
    use game_app::play::attachable_security_groups;
    use iac_core::cfn::LogicalId;
    use sim_core::catalog::ServiceRef;

    let json = std::fs::read_to_string(format!(
        "{}/../../assets/fixtures/fargate-into-subnet.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("実機確認用の素材が読めない");
    let doc = import_cfn_template(&json).expect("取り込めない").document;
    let vpc = LogicalId::parse("Vpc").unwrap();
    let sgs = attachable_security_groups(
        &doc.resources,
        Some(&ServiceRef::new("fargate", "default")),
        &vpc,
    );
    assert_eq!(
        sgs.len(),
        2,
        "⚠️ **この VPC の Security Group が拾えていない**——\
         窓の「この VPC に入れる」が押せず、実機確認ができない: {sgs:?}"
    );
}

/// 窓の形は書き先の形から引く（docs/53）——`bool` では足りない。
///
/// 真偽だけだと、窓が Lambda にも「Group を作る」と言う——作らないものの名前を出すと、
/// 撤去したときに何が残るのか読めない。
#[test]
fn the_window_knows_which_shape_it_is_asking_for() {
    use game_app::play::placement_shape;
    use iac_core::subnet_move::ManySubnets;
    use sim_core::catalog::ServiceRef;
    let s = |id: &str, v: &str| ServiceRef::new(id, v);
    assert!(matches!(
        placement_shape(Some(&s("rds", "db.t3.small"))),
        Some(ManySubnets::ViaGroup { .. })
    ));
    assert!(matches!(
        placement_shape(Some(&s("lambda", "default"))),
        Some(ManySubnets::Nested { .. })
    ));
    // 1つ選ぶ種類・入れない種類は `None`——複数選ぶ窓を出さない
    assert_eq!(placement_shape(Some(&s("ec2", "t3.small"))), None);
    assert_eq!(placement_shape(Some(&s("s3", "standard"))), None);
}

/// Lambda に付ける Security Group を出せる（docs/53 §3 決定1）。
///
/// 空を返すと、窓は「この VPC には入れられません」で必ず終わる（ゲームは SG を作れない）。
#[test]
fn a_function_can_be_offered_the_security_groups_of_its_vpc() {
    use game_app::play::attachable_security_groups;
    use sim_core::catalog::ServiceRef;
    let (mut p, _) = a_vpc_with_two_subnets();
    p.insert(
        id("Sg1"),
        res(
            "AWS::EC2::SecurityGroup",
            &[
                ("GroupDescription", CfnValue::Str("x".into())),
                ("VpcId", refer("Vpc")),
            ],
        ),
    )
    .unwrap();
    // 別の VPC の SG は混ぜない
    p.insert(id("Vpc2"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    p.insert(
        id("OtherSg"),
        res(
            "AWS::EC2::SecurityGroup",
            &[
                ("GroupDescription", CfnValue::Str("x".into())),
                ("VpcId", refer("Vpc2")),
            ],
        ),
    )
    .unwrap();

    let lambda = ServiceRef::new("lambda", "default");
    assert_eq!(
        attachable_security_groups(&p, Some(&lambda), &id("Vpc")),
        vec![id("Sg1")],
        "この VPC の SG が出ない（または別の VPC のものが混ざった）"
    );
    // RDS には出さない——`DBSubnetGroup` は SG を持たないので、選んでも書けない
    assert!(
        attachable_security_groups(&p, Some(&ServiceRef::new("rds", "db.t3.small")), &id("Vpc"))
            .is_empty(),
        "Group 経由の種類に Security Group を出している"
    );
    assert!(
        attachable_security_groups(&p, Some(&ServiceRef::new("ec2", "t3.small")), &id("Vpc"))
            .is_empty(),
        "1つの Subnet を選ぶ種類に Security Group を出している"
    );
}

/// 2台目に「既存の Group を選ぶ」を出せる（docs/52 §3.2）。
///
/// 空になると、2台目は必ず新しい Group を作り、共有が一度も起きない。`vpc_of` が Group
/// そのものを辿れることに依る——辿れなければ絞り込みではなく全滅になる（見分けが付かない）。
#[test]
fn a_second_database_can_be_offered_the_group_the_first_one_made() {
    use game_app::play::shareable_groups;
    use sim_core::catalog::ServiceRef;
    let (mut p, _) = a_vpc_with_two_subnets();
    // 1台目が作った Group（`SubnetIds` で VPC に繋がる）
    p.insert(
        id("DbGroup"),
        res(
            "AWS::RDS::DBSubnetGroup",
            &[(
                "SubnetIds",
                CfnValue::List(vec![refer("SubnetA"), refer("SubnetB")]),
            )],
        ),
    )
    .unwrap();
    // 別の VPC の Group——混ぜない（利用者指定・2026-08-16）
    p.insert(id("Vpc2"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    p.insert(
        id("SubnetC"),
        res("AWS::EC2::Subnet", &[("VpcId", refer("Vpc2"))]),
    )
    .unwrap();
    p.insert(
        id("OtherGroup"),
        res(
            "AWS::RDS::DBSubnetGroup",
            &[("SubnetIds", CfnValue::List(vec![refer("SubnetC")]))],
        ),
    )
    .unwrap();

    let rds = ServiceRef::new("rds", "db.t3.small");
    assert_eq!(
        shareable_groups(&p, Some(&rds), &id("Vpc")),
        vec![id("DbGroup")],
        "この VPC の Group が出ない（または別の VPC のものが混ざった）"
    );
    // Group を1つも作っていない VPC では空——空の選択肢を出さない
    assert!(
        shareable_groups(
            &p,
            Some(&ServiceRef::new("rds", "db.t3.small")),
            &id("Vpc2")
        )
        .contains(&id("OtherGroup")),
        "もう片方の VPC からは、そちらの Group が出る"
    );
    // 1つの Subnet を選ぶ種類には Group が無い——出すと選んでも書けない
    assert!(
        shareable_groups(&p, Some(&ServiceRef::new("ec2", "t3.small")), &id("Vpc")).is_empty(),
        "単一 Subnet の種類に Group を出している"
    );
    assert!(
        shareable_groups(&p, Some(&ServiceRef::new("s3", "standard")), &id("Vpc")).is_empty(),
        "VPC に入れない種類に Group を出している"
    );
}

/// RDS は VPC の枠の中に入る（docs/52 段4）——Subnet の枠には入らない。
///
/// 囲えないと VPC の外に出て「この VPC に居ない」と読める
/// （`rendering::enclosures` が ALB のために持っている道に、RDS も乗る）。
#[test]
fn a_database_sits_inside_the_vpc_but_outside_every_subnet() {
    let (mut p, mut at) = a_vpc_with_two_subnets();
    // Group を介して属す——`SubnetId` は持たない
    p.insert(
        id("DbGroup"),
        res(
            "AWS::RDS::DBSubnetGroup",
            &[(
                "SubnetIds",
                CfnValue::List(vec![refer("SubnetA"), refer("SubnetB")]),
            )],
        ),
    )
    .unwrap();
    p.insert(
        id("Db"),
        res(
            "AWS::RDS::DBInstance",
            &[("DBSubnetGroupName", refer("DbGroup"))],
        ),
    )
    .unwrap();
    at.push((id("Db"), (8, 8)));

    // VPC には属す
    assert_eq!(
        iac_core::vpc_reach::vpc_of(&p, &id("Db")),
        Ok(id("Vpc")),
        "RDS が VPC に属していない（枠の外に出る）"
    );
    // どの Subnet にも属さない
    assert_eq!(iac_core::enclosure::subnet_of(&p, &id("Db")), None);

    let shown = shown_of(&p, &at);
    let vpc = shown
        .iter()
        .find(|e| e.id == id("Vpc"))
        .expect("VPC の枠が出ていない");
    // RDS のマスが VPC の枠に入っている
    let (x, y) = (8, 8);
    assert!(
        vpc.rect.contains((x, y)),
        "RDS のマス {:?} が VPC の枠 {:?} の外に出ている",
        (x, y),
        vpc.rect
    );
    // どの Subnet の枠にも入っていない——入ると「この Subnet に居る」と嘘になる
    for e in shown.iter().filter(|e| e.id != id("Vpc")) {
        assert!(
            !e.rect.contains((x, y)),
            "RDS のマスが Subnet {} の枠に入っている",
            e.id.as_str()
        );
    }
}

/// VPC に入れた Lambda も、RDS と同じ帯に居る（docs/53 §3 決定3）。
///
/// 描き分けないと決めたので、docs/52 の「VPC の中・Subnet の外」にそのまま乗ること
/// ——乗らないと VPC の外に出て「この VPC に居ない」と読める。
#[test]
fn a_function_in_a_vpc_sits_inside_the_frame_but_outside_every_subnet() {
    let (mut p, mut at) = a_vpc_with_two_subnets();
    // 入れ子で属す——`SubnetId` は持たない
    let mut inner = PropertyBag::new();
    inner.insert(
        "SubnetIds".to_string(),
        CfnValue::List(vec![refer("SubnetA"), refer("SubnetB")]),
    );
    inner.insert(
        "SecurityGroupIds".to_string(),
        CfnValue::List(vec![refer("Sg1")]),
    );
    p.insert(
        id("Fn"),
        res(
            "AWS::Lambda::Function",
            &[("VpcConfig", CfnValue::Map(inner))],
        ),
    )
    .unwrap();
    at.push((id("Fn"), (8, 8)));

    // VPC には属す——入れ子の奥まで辿れている
    assert_eq!(
        iac_core::vpc_reach::vpc_of(&p, &id("Fn")),
        Ok(id("Vpc")),
        "Lambda が VPC に属していない（枠の外に出る）"
    );
    // どの Subnet にも属さない——1つに絞れない形だから
    assert_eq!(iac_core::enclosure::subnet_of(&p, &id("Fn")), None);

    let shown = shown_of(&p, &at);
    let vpc = shown
        .iter()
        .find(|e| e.id == id("Vpc"))
        .expect("VPC の枠が出ていない");
    assert!(
        vpc.rect.contains((8, 8)),
        "Lambda のマスが VPC の枠に入っていない: {:?}",
        vpc.rect
    );
    // Subnet の枠には入らない——「この Subnet に居る」と嘘をつかない
    for e in shown
        .iter()
        .filter(|e| e.kind == iac_core::enclosure::EnclosureKind::Subnet)
    {
        assert!(
            !e.rect.contains((8, 8)),
            "{} の枠が Lambda を囲っている（属していないのに）",
            e.id
        );
    }
}

/// 上限に達したら、それ以上は選ばせない（docs/53 §3.4）——窓は人が超過を作れる唯一の道。
/// 選んだものは外せるままにする（でないと上限に達した瞬間に選び直せない）。
#[test]
fn the_window_stops_picking_at_the_provider_limit() {
    use game_app::play::placement::place_into_window::{PickState, full_note, pick_state};

    // 上限まではいくらでも選べる
    assert_eq!(pick_state(0, Some(5)), PickState::Open);
    assert_eq!(pick_state(4, Some(5)), PickState::Open);
    // ちょうど上限に達したら閉じる——「超えたら」ではない（次の1つで超える）
    assert_eq!(pick_state(5, Some(5)), PickState::Full { max: 5 });
    // 超えた状態で開いても閉じたまま（復元などで在りうる）
    assert_eq!(pick_state(9, Some(5)), PickState::Full { max: 5 });
    // 固定上限が無ければ、いくつでも選べる（RDS）
    assert_eq!(pick_state(999, None), PickState::Open);

    // 理由には数を出す——いくつまでか分からないまま外す作業にさせない
    let note = full_note("Security Group", 5);
    assert!(note.contains('5'), "上限の数が出ていない: {note}");
    assert!(
        note.contains("Security Group"),
        "どちらの一覧の話か分からない: {note}"
    );
}

/// 窓は開くたびに空——`expire` で閉じた窓の選択が次の窓へ残ると、何も触っていないのに
/// 「この Subnet で作る」が押せる。
#[test]
fn the_window_opens_with_nothing_picked() {
    use game_app::dialogs::FrontDialog;
    use game_app::play::placement::place_into_window::{
        PendingPlacement, PendingSubnetWindow, open,
    };
    use sim_core::catalog::ServiceRef;

    let mut dialog = FrontDialog::default();
    let mut pending = PendingSubnetWindow::default();
    let mut picked = game_app::play::placement::place_into_window::Picks::default();
    // 前の窓の選択が残っている状態を作る
    picked.subnets.insert(id("SubnetA"));
    // SG 側も残る（docs/53）——片方だけ消すと「Subnet は空なのに SG は選ばれている」窓が開く
    picked.security_groups.insert(id("Sg"));

    open(
        &mut dialog,
        &mut pending,
        &mut picked,
        PendingPlacement {
            name: Default::default(),
            service: ServiceRef::new("rds", "db.t3.small"),
            cell: (1, 1),
            region: None,
            vpc: id("Vpc"),
            subnets: vec![id("SubnetA"), id("SubnetB")],
            groups: Vec::new(),
            security_groups: Vec::new(),
            shape: game_app::play::placement_shape(Some(&ServiceRef::new("rds", "db.t3.small"))),
        },
    );
    assert!(
        picked.subnets.is_empty(),
        "前の窓の Subnet の選択が残っている: {:?}——何も触らずに作れてしまう",
        picked.subnets
    );
    assert!(
        picked.security_groups.is_empty(),
        "前の窓の Security Group の選択が残っている: {:?}",
        picked.security_groups
    );
}

/// Subnet の上に落としたら、入り先は訊かない——そのマスが答えを持っている。
/// 「名前は訊かれたのに VPC の窓が出ない」は仕様である、と言える形で固定する。
#[test]
fn dropping_onto_a_subnet_asks_nothing_because_the_cell_already_answered() {
    let (props, placed) = a_vpc_with_two_subnets();
    let at: Vec<(LogicalId, (i32, i32))> = placed
        .iter()
        .map(|(id, cell)| (id.clone(), *cell))
        .collect();
    // Subnet の枠の中——入り先はそのマスで決まる
    let inside = target(&props, &at, (3, 3));
    assert!(
        matches!(inside, DropTarget::Subnet(_)),
        "⚠️ **Subnet の上なのに決まっていない**: {inside:?}"
    );
    // 帯（VPC の中・Subnet の外）だけが訊く
    let band = target(&props, &at, (7, 3));
    assert!(
        matches!(band, DropTarget::Band { .. }),
        "⚠️ **帯なのに訊かない**: {band:?}——どの Subnet か決まらないのに黙って置く"
    );
    // EC2 は帯なら必ず訊く（実測）——訊かない種類と混ぜない
    use sim_core::catalog::ServiceRef;
    assert_eq!(
        game_app::play::band_ask(Some(&ServiceRef::new("ec2", "t3.micro"))),
        game_app::play::BandAsk::One,
        "⚠️ **EC2 が帯で訊かなくなった**"
    );
}
