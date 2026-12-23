//! 正本から囲いを導く（docs/28 §2.1・段3）。
//!
//! 本命は1つ: 向きは常に「正本 → 表示」。ここが返すのは正本に書いてある関係だけで、
//! 座標は一切見ない。

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::enclosure::{Enclosure, EnclosureKind, enclosures_of, subnet_members, subnet_of};
use iac_core::{IaCProperties, IaCResource};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// `Type` と `Properties` を持つリソースを1つ。
fn res(cfn_type: &str, props: &[(&str, CfnValue)]) -> IaCResource {
    let mut r = IaCResource::new(cfn_type);
    let mut bag = PropertyBag::new();
    for (k, v) in props {
        bag.insert((*k).to_string(), v.clone());
    }
    r.properties = Some(bag);
    r
}

fn reference(to: &str) -> CfnValue {
    CfnValue::reference(to).unwrap()
}

/// VPC 1つ・Subnet 2つ・EC2 2つ（片方だけ Subnet に属する）。
fn a_vpc() -> IaCProperties {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
    for s in ["SubnetA", "SubnetB"] {
        p.insert(
            id(s),
            res("AWS::EC2::Subnet", &[("VpcId", reference("Vpc"))]),
        )
        .unwrap();
    }
    p.insert(
        id("WebA"),
        res("AWS::EC2::Instance", &[("SubnetId", reference("SubnetA"))]),
    )
    .unwrap();
    // `SubnetId` を書いていない EC2（在りうる——既定VPCに置く形）
    p.insert(id("Loose"), res("AWS::EC2::Instance", &[]))
        .unwrap();
    p
}

/// 正本に在る囲いを全部出す。並びは `(kind, id)` で安定。
#[test]
fn every_vpc_and_subnet_becomes_an_enclosure() {
    let got = enclosures_of(&a_vpc());
    assert_eq!(
        got,
        vec![
            Enclosure {
                id: id("Vpc"),
                kind: EnclosureKind::Vpc,
                parent: None, // VPC に親は無い（入れ子は2段だけ）
            },
            Enclosure {
                id: id("SubnetA"),
                kind: EnclosureKind::Subnet,
                parent: Some(id("Vpc")),
            },
            Enclosure {
                id: id("SubnetB"),
                kind: EnclosureKind::Subnet,
                parent: Some(id("Vpc")),
            },
        ],
    );
}

/// 建物は囲いにならない——EC2 や ALB が矩形になってはいけない。
#[test]
fn a_building_never_becomes_an_enclosure() {
    let got = enclosures_of(&a_vpc());
    for e in &got {
        assert!(
            e.id != id("WebA") && e.id != id("Loose"),
            "建物が囲いとして出ている: {:?}",
            e.id
        );
    }
}

/// 所属は正本の `SubnetId` から決まる（docs/28 §2.1.2）。この関数は盤面を受け取ってすらいない。
#[test]
fn membership_comes_from_the_template_not_from_coordinates() {
    let props = a_vpc();
    assert_eq!(subnet_of(&props, &id("WebA")), Some(id("SubnetA")));
    // 書いていなければ属さない（矩形の中に在るかは関係ない）
    assert_eq!(subnet_of(&props, &id("Loose")), None);
}

/// `SubnetId` を持たないリソースは `None`（docs/28 §4.2.1）。
///
/// Lambda の `VpcConfig.SubnetIds`・ALB の `Subnets` は形が違う。`None` は「属していない」
/// ではなく「単一の `SubnetId` では表せない」である。
#[test]
fn a_resource_that_lists_many_subnets_is_not_read_as_one() {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
    p.insert(
        id("SubnetA"),
        res("AWS::EC2::Subnet", &[("VpcId", reference("Vpc"))]),
    )
    .unwrap();
    // ALB は `Subnets`（配列）で持つ
    p.insert(
        id("Alb"),
        res(
            "AWS::ElasticLoadBalancingV2::LoadBalancer",
            &[("Subnets", CfnValue::List(vec![reference("SubnetA")]))],
        ),
    )
    .unwrap();
    assert_eq!(
        subnet_of(&p, &id("Alb")),
        None,
        "配列の `Subnets` を単一の所属として読んでいる（実物では別のプロパティ）"
    );
}

/// 2段の入れ子でも同じ（Fargate・docs/62）。
///
/// `NetworkConfiguration.AwsvpcConfiguration.Subnets` は配列なので、要素が1つでも単一の
/// 所属としては読まず、VPC 直下に描く。要素数で所属表示を変えない（2026-08-27 利用者判断）
/// ——「1件のときだけ枠に入り、2件目を足すと飛び出す」形にしない。
///
/// それでも参照は Subnet まで辿れているので、VPC には属する。
#[test]
fn a_task_with_a_nested_subnet_list_is_not_read_as_one_either() {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
    p.insert(
        id("SubnetA"),
        res("AWS::EC2::Subnet", &[("VpcId", reference("Vpc"))]),
    )
    .unwrap();
    // 要素は1つだけでも配列である
    let mut awsvpc = PropertyBag::new();
    awsvpc.insert(
        "Subnets".to_string(),
        CfnValue::List(vec![reference("SubnetA")]),
    );
    let mut network = PropertyBag::new();
    network.insert("AwsvpcConfiguration".to_string(), CfnValue::Map(awsvpc));
    p.insert(
        id("Svc"),
        res(
            "AWS::ECS::Service",
            &[("NetworkConfiguration", CfnValue::Map(network))],
        ),
    )
    .unwrap();

    assert_eq!(
        subnet_of(&p, &id("Svc")),
        None,
        "⚠️ **入れ子の配列を単一の所属として読んでいる**——1件のときだけ枠へ入ってしまう"
    );
    // Subnet の中身としても数えない（枠の中に描かない）
    let members = subnet_members(&p);
    assert!(
        !members
            .get(&id("SubnetA"))
            .is_some_and(|m| m.contains(&id("Svc"))),
        "⚠️ **Subnet の中身に数えている**（VPC 直下に描く契約と食い違う）: {members:?}"
    );
}

/// 追えない参照を当てずっぽうで結ばない。
///
/// 別スタックの Subnet を `Fn::ImportValue` やパラメータで受けることが在る。解決できないものは
/// `None`——推測で結ぶと、画面が嘘の入れ子を出す。
#[test]
fn a_reference_we_cannot_resolve_is_left_unlinked() {
    let mut p = IaCProperties::new();
    // `VpcId` が正本に無いものを指す（＝Parameter 等）
    p.insert(
        id("Orphan"),
        res("AWS::EC2::Subnet", &[("VpcId", reference("SomeParameter"))]),
    )
    .unwrap();
    let got = enclosures_of(&p);
    assert_eq!(got.len(), 1, "囲いとしては出す（消すと画面から消える）");
    assert_eq!(
        got[0].parent, None,
        "解決できない参照を親として結んでいる（嘘の入れ子になる）"
    );
}

/// 同じ正本からは同じ並びが出る——導出のたびに順が変わると画面が踊る。
#[test]
fn the_order_is_stable() {
    let props = a_vpc();
    assert_eq!(enclosures_of(&props), enclosures_of(&props));
}

/// `subnet_members` と `subnet_of` は同じ答えを返す——片方だけ条件を直すと囲いの表と中身が
/// ずれ、「矩形は在るのに建物が入らない」という原因の分からない形になる。
#[test]
fn the_bulk_lookup_agrees_with_the_single_one() {
    let props = a_vpc();
    let table = subnet_members(&props);
    for (id, _) in props.iter() {
        let one = subnet_of(&props, id);
        let in_table = table
            .iter()
            .find(|(_, members)| members.contains(id))
            .map(|(subnet, _)| subnet.clone());
        assert_eq!(one, in_table, "{id:?} の所属が2つの引き方で食い違う");
    }
    // 属さないものが表に混ざっていない
    assert_eq!(table.get(&id("SubnetA")), Some(&vec![id("WebA")]));
    assert_eq!(table.get(&id("SubnetB")), None, "空のSubnetは行を作らない");
}

// =============================================================================
// 関係そのものは「中身」ではない（docs/35 §6.3）
// =============================================================================

/// `SubnetId` を持っていても、盤面に描かれない型は中身に数えない。
///
/// 数えると「中身は在るのに1つも映っていない」＝別の地面に在ると読まれ、枠がどの地面にも
/// 出なくなる（`SubnetRouteTableAssociation` を置くと Public Subnet と VPC の枠が消えた）。
///
/// `NatGateway` は数える——課金される実体なので建物として描く（docs/28 §2.3.1）。
/// 一緒に外すと NAT が枠から出る。
#[test]
fn a_relationship_resource_is_not_counted_as_a_member() {
    let mut p = a_vpc();
    p.insert(
        id("Assoc"),
        res(
            "AWS::EC2::SubnetRouteTableAssociation",
            &[
                ("SubnetId", reference("SubnetB")),
                ("RouteTableId", reference("Rt")),
            ],
        ),
    )
    .unwrap();
    // `SubnetB` は空のままでなければならない
    let members = subnet_members(&p);
    assert!(
        !members.contains_key(&id("SubnetB")),
        "関係そのものを中身に数えている: {members:?}"
    );

    // NAT は数える——同じ `SubnetId` でも建物である
    p.insert(
        id("Nat"),
        res(
            "AWS::EC2::NatGateway",
            &[("SubnetId", reference("SubnetB"))],
        ),
    )
    .unwrap();
    assert_eq!(
        subnet_members(&p).get(&id("SubnetB")),
        Some(&vec![id("Nat")]),
        "NAT を中身から外している——枠の外に描かれる"
    );
}

/// VPC 側も同じ——`RouteTable` / `IGW` を中身に数えると VPC の枠が消える。
#[test]
fn network_parts_are_not_counted_as_vpc_members() {
    let mut p = a_vpc();
    for (name, ty, props) in [
        (
            "Rt",
            "AWS::EC2::RouteTable",
            vec![("VpcId", reference("Vpc"))],
        ),
        ("Igw", "AWS::EC2::InternetGateway", vec![]),
        (
            "Attach",
            "AWS::EC2::VPCGatewayAttachment",
            vec![
                ("VpcId", reference("Vpc")),
                ("InternetGatewayId", reference("Igw")),
            ],
        ),
        (
            "Route",
            "AWS::EC2::Route",
            vec![
                ("RouteTableId", reference("Rt")),
                ("GatewayId", reference("Igw")),
            ],
        ),
    ] {
        p.insert(id(name), res(ty, &props)).unwrap();
    }
    let members = iac_core::vpc_reach::vpc_members(&p);
    let here: Vec<String> = members
        .get(&id("Vpc"))
        .map(|v| v.iter().map(|i| i.as_str().to_string()).collect())
        .unwrap_or_default();
    for part in ["Rt", "Igw", "Attach", "Route"] {
        assert!(
            !here.contains(&part.to_string()),
            "{part} を VPC の中身に数えている: {here:?}"
        );
    }
}

/// 一覧は1本しかない——表示する側と数える側が別々に持つと、片方だけ増えて枠が消える
/// （docs/35 §6.3）。
#[test]
fn the_list_of_undrawn_types_has_one_owner() {
    use iac_core::enclosure::{NETWORK_PARTS, is_network_part};
    for ty in NETWORK_PARTS {
        assert!(is_network_part(ty), "{ty} が判定から漏れている");
    }
    // 囲いと建物は入っていない
    for drawn in [
        "AWS::EC2::VPC",
        "AWS::EC2::Subnet",
        "AWS::EC2::NatGateway",
        "AWS::EC2::Instance",
    ] {
        assert!(
            !is_network_part(drawn),
            "{drawn} を「描かれない型」にしている"
        );
    }
}

/// 「描かれない型」と「NETWORK 節に出す型」を混ぜない（docs/37 §12）。
///
/// `SecurityGroup` は盤面に描かれないので、囲いの中身に数えてはいけない（数えると枠が消える）。
/// しかし NETWORK 節にも出さない——SG は SECURITY 節が持つ（docs/34 段3）。
/// 1つの一覧に兼ねさせると、片方の都合で他方が壊れる。
#[test]
fn the_undrawn_types_and_the_network_parts_are_different_questions() {
    use iac_core::enclosure::{is_network_part, is_undrawn};

    const SG: &str = "AWS::EC2::SecurityGroup";
    // 描かれないが、NETWORK 節には出さない
    assert!(is_undrawn(SG), "SG を中身に数えている（VPC の枠が消える）");
    assert!(
        !is_network_part(SG),
        "SG を NETWORK 節へ出している（SECURITY 節との分離が壊れる）"
    );

    // ネットワーク部品は両方に入る
    for part in iac_core::enclosure::NETWORK_PARTS {
        assert!(is_undrawn(part), "{part} を中身に数えている");
        assert!(is_network_part(part), "{part} が NETWORK 節から落ちている");
    }

    // 描かれるものはどちらにも入らない
    for drawn in [
        "AWS::EC2::VPC",
        "AWS::EC2::Subnet",
        "AWS::EC2::NatGateway",
        "AWS::EC2::Instance",
        "AWS::S3::Bucket",
    ] {
        assert!(!is_undrawn(drawn), "{drawn} を「描かれない」にしている");
        assert!(!is_network_part(drawn), "{drawn} を NETWORK 節へ出している");
    }
}

/// SG は Subnet の中身にも数えない（`SubnetId` を持つ SG は無いが、規則を揃える）。
#[test]
fn a_security_group_is_not_a_subnet_member_either() {
    let mut p = a_vpc();
    p.insert(
        id("Sg"),
        res(
            "AWS::EC2::SecurityGroup",
            &[
                ("VpcId", reference("Vpc")),
                ("SubnetId", reference("SubnetB")),
            ],
        ),
    )
    .unwrap();
    let members = subnet_members(&p);
    assert!(
        !members
            .get(&id("SubnetB"))
            .is_some_and(|v| v.contains(&id("Sg"))),
        "SG を Subnet の中身に数えている: {members:?}"
    );
}
