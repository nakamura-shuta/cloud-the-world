//! 選んだ建物から読むネットワーク（docs/34 段3）。
//!
//! 混入させないことがこの機能の全部——docs/34 段1 で消した「囲いを素通りして同じ VPC の
//! 全資源が出る」を、別の節で作り直さない。

use game_app::play::ui::network_panel::{Belonging, Outbound, network_of};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::{IaCProperties, IaCResource};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn res(cfn_type: &str, props: &[(&str, CfnValue)]) -> IaCResource {
    let mut bag = PropertyBag::new();
    for (k, v) in props {
        bag.insert((*k).to_string(), v.clone());
    }
    let mut r = IaCResource::new(cfn_type);
    r.properties = Some(bag);
    r
}

fn r(name: &str) -> CfnValue {
    CfnValue::reference(name).unwrap()
}

/// 2つの VPC——それぞれに Subnet・EC2・RouteTable・IGW・SG を持つ（混入を試すための構成）。
fn two_vpcs() -> IaCProperties {
    let mut p = IaCProperties::new();
    for side in ["A", "B"] {
        p.insert(id(&format!("Vpc{side}")), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        p.insert(
            id(&format!("Subnet{side}")),
            res("AWS::EC2::Subnet", &[("VpcId", r(&format!("Vpc{side}")))]),
        )
        .unwrap();
        // 兄弟 Subnet（同じ VPC の中のもう1つ）
        p.insert(
            id(&format!("Sibling{side}")),
            res("AWS::EC2::Subnet", &[("VpcId", r(&format!("Vpc{side}")))]),
        )
        .unwrap();
        p.insert(
            id(&format!("Web{side}")),
            res(
                "AWS::EC2::Instance",
                &[
                    ("SubnetId", r(&format!("Subnet{side}"))),
                    (
                        "SecurityGroupIds",
                        CfnValue::List(vec![r(&format!("Sg{side}"))]),
                    ),
                ],
            ),
        )
        .unwrap();
        // 兄弟 Subnet に居る別の建物
        p.insert(
            id(&format!("Neighbour{side}")),
            res(
                "AWS::EC2::Instance",
                &[("SubnetId", r(&format!("Sibling{side}")))],
            ),
        )
        .unwrap();
        p.insert(
            id(&format!("Rt{side}")),
            res(
                "AWS::EC2::RouteTable",
                &[("VpcId", r(&format!("Vpc{side}")))],
            ),
        )
        .unwrap();
        p.insert(
            id(&format!("Igw{side}")),
            IaCResource::new("AWS::EC2::InternetGateway"),
        )
        .unwrap();
        p.insert(
            id(&format!("Attach{side}")),
            res(
                "AWS::EC2::VPCGatewayAttachment",
                &[
                    ("VpcId", r(&format!("Vpc{side}"))),
                    ("InternetGatewayId", r(&format!("Igw{side}"))),
                ],
            ),
        )
        .unwrap();
        p.insert(
            id(&format!("Sg{side}")),
            res(
                "AWS::EC2::SecurityGroup",
                &[("VpcId", r(&format!("Vpc{side}")))],
            ),
        )
        .unwrap();
        // 同じ VPC に在るが、この建物は参照していない SG
        p.insert(
            id(&format!("SgUnused{side}")),
            res(
                "AWS::EC2::SecurityGroup",
                &[("VpcId", r(&format!("Vpc{side}")))],
            ),
        )
        .unwrap();
    }
    p
}

fn part_names(v: &[game_app::play::ui::network_panel::NetworkPart]) -> Vec<String> {
    let mut out: Vec<String> = v
        .iter()
        .map(|p| p.logical_id.as_str().to_string())
        .collect();
    out.sort();
    out
}

/// 属する VPC の部品が出る。
#[test]
fn it_shows_the_parts_of_the_vpc_the_building_belongs_to() {
    let p = two_vpcs();
    let got = network_of(&p, &id("WebA"));
    assert_eq!(
        got.vpc,
        Belonging::In(id("VpcA")),
        "属する VPC が読めていない"
    );
    let names = part_names(&got.parts);
    assert!(
        names.contains(&"RtA".to_string()),
        "RouteTable が出ない: {names:?}"
    );
    // IGW は `VpcId` を持たず、`VPCGatewayAttachment` 経由でしか辿れない——出ることを固定する
    assert!(
        names.contains(&"IgwA".to_string()),
        "InternetGateway が出ない（Attachment を辿れていない）: {names:?}"
    );
}

/// 別の VPC の部品が混ざらない。
#[test]
fn parts_from_another_vpc_never_leak() {
    let p = two_vpcs();
    let names = part_names(&network_of(&p, &id("WebA")).parts);
    for leaked in ["RtB", "IgwB", "AttachB"] {
        assert!(
            !names.contains(&leaked.to_string()),
            "別の VPC の {leaked} が混ざっている: {names:?}"
        );
    }
}

/// 兄弟 Subnet の建物が混ざらない（docs/34 段1 と同じ規律）。
#[test]
fn buildings_in_sibling_subnets_never_leak() {
    let p = two_vpcs();
    let names = part_names(&network_of(&p, &id("WebA")).parts);
    for leaked in ["NeighbourA", "NeighbourB", "SiblingA", "SubnetA", "VpcA"] {
        assert!(
            !names.contains(&leaked.to_string()),
            "ネットワーク部品でないものが混ざっている: {leaked} / {names:?}"
        );
    }
}

/// 建物が参照していない SG は出さない——「付いている」と「同じ VPC に在る」は違う。
#[test]
fn security_groups_are_only_the_ones_the_building_references() {
    let p = two_vpcs();
    let got = network_of(&p, &id("WebA"));
    let sgs = part_names(&got.security_groups);
    assert_eq!(sgs, vec!["SgA".to_string()], "SG の顔ぶれが違う: {sgs:?}");
    // SG は「ネットワーク部品」の側にも混ざらない（節を分ける）
    let parts = part_names(&got.parts);
    for sg in ["SgA", "SgUnusedA", "SgB"] {
        assert!(
            !parts.contains(&sg.to_string()),
            "SG がネットワーク部品の節に混ざっている: {sg} / {parts:?}"
        );
    }
}

/// VPC が追えないときは、空を正直に出す——部品を並べると誤った所有関係になる。
#[test]
fn an_unreachable_vpc_shows_nothing_rather_than_guessing() {
    let mut p = two_vpcs();
    // VPC に属さない建物（S3 のような形）
    p.insert(id("Loose"), IaCResource::new("AWS::S3::Bucket"))
        .unwrap();
    let got = network_of(&p, &id("Loose"));
    assert_eq!(got.vpc, Belonging::Nowhere, "追えない VPC を推測している");
    assert!(got.parts.is_empty(), "VPC 不明なのに部品を出している");
    assert!(got.is_empty(), "空だと言えていない");
}

/// 部品が1つも無い VPC でも、嘘をつかない。
#[test]
fn a_vpc_without_network_parts_is_honest_about_it() {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    p.insert(
        id("Subnet"),
        res("AWS::EC2::Subnet", &[("VpcId", r("Vpc"))]),
    )
    .unwrap();
    p.insert(
        id("Web"),
        res("AWS::EC2::Instance", &[("SubnetId", r("Subnet"))]),
    )
    .unwrap();
    let got = network_of(&p, &id("Web"));
    assert_eq!(got.vpc, Belonging::In(id("Vpc")), "VPC は読めるはず");
    assert!(got.parts.is_empty(), "無い部品を作っている");
    assert!(got.security_groups.is_empty());
    assert!(got.is_empty(), "空だと言えていない");
}

/// 1ホップの拡張が、別の VPC を引き込まない。
///
/// `InternetGateway` は `VPCGatewayAttachment` 経由で拾う。その1ホップが緩いと、2つの VPC に
/// 繋がった部品から相手側が漏れる（docs/34 段1 の再発）。
#[test]
fn the_one_hop_for_the_gateway_does_not_pull_in_another_vpc() {
    let mut p = two_vpcs();
    // 両方の VPC を指す Attachment（実物では作れないが、混入の試験として置く）
    p.insert(
        id("AttachBoth"),
        res(
            "AWS::EC2::VPCGatewayAttachment",
            &[("VpcId", r("VpcA")), ("InternetGatewayId", r("IgwB"))],
        ),
    )
    .unwrap();
    let names = part_names(&network_of(&p, &id("WebA")).parts);
    // IgwB が入るのは1ホップの定義どおり。そこから先（VpcB の RouteTable 等）へは行かない
    for leaked in ["RtB", "AttachB"] {
        assert!(
            !names.contains(&leaked.to_string()),
            "1ホップの先まで辿って別の VPC の部品が漏れている: {leaked} / {names:?}"
        );
    }
}

/// 同じ盤面の実データでも混ざらない（同梱フィクスチャ）。
#[test]
fn the_bundled_fixture_shows_only_its_own_vpcs_parts() {
    let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json").unwrap();
    let props = game_app::iac::import::import_cfn_template(&json)
        .expect("取り込めない")
        .document
        .resources;
    let got = network_of(&props, &id("AppA"));
    assert_eq!(got.vpc, Belonging::In(id("Vpc")));
    let names = part_names(&got.parts);
    assert_eq!(
        names,
        vec!["Rt".to_string()],
        "部品の顔ぶれが違う: {names:?}"
    );
    // 建物も Subnet も混ざらない
    for leaked in ["WebA", "WebB", "SubnetPublic", "SubnetEmpty", "Vpc"] {
        assert!(
            !names.contains(&leaked.to_string()),
            "{leaked} が混ざっている"
        );
    }
}

// =============================================================================
// 外向き（docs/35 §6.2）——名前ではなく経路で決める
// =============================================================================

/// `Subnet{side}` に `0.0.0.0/0` → `Igw{side}` の経路を足す。
///
/// `gateway` で行き先を差し替えられる（NAT を指す場合を試すため）。
fn with_route(mut p: IaCProperties, side: &str, destination: &str, gateway: &str) -> IaCProperties {
    p.insert(
        id(&format!("Assoc{side}")),
        res(
            "AWS::EC2::SubnetRouteTableAssociation",
            &[
                ("SubnetId", r(&format!("Subnet{side}"))),
                ("RouteTableId", r(&format!("Rt{side}"))),
            ],
        ),
    )
    .unwrap();
    p.insert(
        id(&format!("Route{side}")),
        res(
            "AWS::EC2::Route",
            &[
                ("RouteTableId", r(&format!("Rt{side}"))),
                ("DestinationCidrBlock", CfnValue::Str(destination.into())),
                ("GatewayId", r(gateway)),
            ],
        ),
    )
    .unwrap();
    p
}

/// 4つ揃えば「あり」——経由する IGW も返す。
#[test]
fn a_default_route_to_a_gateway_means_the_subnet_can_reach_out() {
    let p = with_route(two_vpcs(), "A", "0.0.0.0/0", "IgwA");
    assert_eq!(
        network_of(&p, &id("WebA")).outbound,
        Outbound::Yes(id("IgwA")),
        "0.0.0.0/0 → IGW が在るのに「外向き」と言わない"
    );
}

/// 関連付けが無ければ「なし」——`Private` 側は経路を作らない（docs/35 §7）。
#[test]
fn a_subnet_without_an_association_cannot_reach_out() {
    // `RouteTable` も `Igw` も VPC に在るが、その Subnet には結ばれていない
    assert_eq!(
        network_of(&two_vpcs(), &id("WebA")).outbound,
        Outbound::No,
        "関連付けが無いのに「外向き」と言っている"
    );
}

/// 行き先が IGW でなければ「なし」——NAT は外からは入れない。
/// 省くと private を public と読み違える（docs/35 §6.2 の④）。
#[test]
fn a_default_route_to_a_nat_gateway_is_not_outbound() {
    let mut p = two_vpcs();
    p.insert(
        id("Nat"),
        res("AWS::EC2::NatGateway", &[("SubnetId", r("SiblingA"))]),
    )
    .unwrap();
    let p = with_route(p, "A", "0.0.0.0/0", "Nat");
    assert_eq!(
        network_of(&p, &id("WebA")).outbound,
        Outbound::No,
        "NAT 行きを「外向き」と読んでいる"
    );
}

/// 宛先が `0.0.0.0/0` でなければ「なし」——VPC 内向きの経路は外向きではない。
#[test]
fn a_route_to_somewhere_else_is_not_outbound() {
    let p = with_route(two_vpcs(), "A", "10.0.0.0/16", "IgwA");
    assert_eq!(
        network_of(&p, &id("WebA")).outbound,
        Outbound::No,
        "0.0.0.0/0 でない宛先を「外向き」と読んでいる"
    );
}

/// 隣の VPC の経路を自分の物にしない——`Rt` も `Igw` も side ごとに別である。
#[test]
fn the_route_of_another_vpc_never_counts() {
    let p = with_route(two_vpcs(), "A", "0.0.0.0/0", "IgwA");
    assert_eq!(
        network_of(&p, &id("WebB")).outbound,
        Outbound::No,
        "別の VPC の経路を数えている"
    );
}

/// 兄弟 Subnet の関連付けを自分の物にしない——同じ RouteTable でも、`Association` が指す
/// Subnet が違えば別。緩めると VPC 内の全 Subnet が public になる。
#[test]
fn the_association_of_a_sibling_subnet_never_counts() {
    let p = with_route(two_vpcs(), "A", "0.0.0.0/0", "IgwA");
    // `NeighbourA` は `SiblingA` に居る——`AssocA` は `SubnetA` を指している
    assert_eq!(
        network_of(&p, &id("NeighbourA")).outbound,
        Outbound::No,
        "兄弟 Subnet の関連付けを数えている"
    );
}

/// Subnet が追えないときは「なし」と言わない——嘘になる。
#[test]
fn a_building_without_a_subnet_says_nothing_about_outbound() {
    let mut p = two_vpcs();
    // `VpcId` だけを持つ建物（Subnet に属さない）
    p.insert(
        id("Alone"),
        res(
            "AWS::ElasticLoadBalancingV2::LoadBalancer",
            &[("Subnets", CfnValue::List(vec![]))],
        ),
    )
    .unwrap();
    assert_eq!(
        network_of(&p, &id("Alone")).outbound,
        Outbound::Unknown,
        "属する Subnet が分からないのに断定している"
    );
}

/// 種まきした初期ネットワークが、実際に「外向き」である（docs/35 §6.1）。
/// `Public` を名乗る根拠がここ——名前ではなく経路が答えている。
#[test]
fn the_seeded_public_subnet_really_reaches_out() {
    use game_app::iac::author::{
        SANDBOX_IGW, SANDBOX_PRIVATE_SUBNET, SANDBOX_PUBLIC_SUBNET, sandbox_network,
    };
    use game_app::play::ui::network_panel::outbound_of;

    let props = sandbox_network().resources;
    assert_eq!(
        outbound_of(&props, &id(SANDBOX_PUBLIC_SUBNET)),
        Outbound::Yes(id(SANDBOX_IGW)),
        "種まきした Public Subnet が外へ出られない——名前だけの Public になっている"
    );
    // Private 側は経路を作らない（docs/35 §7）
    assert_eq!(
        outbound_of(&props, &id(SANDBOX_PRIVATE_SUBNET)),
        Outbound::No,
        "Private Subnet が外へ出られる"
    );
}

// =============================================================================
// 「属していない」と「追えない」を分ける（docs/36 §3.2）
// =============================================================================

/// VPC の外へ置いた EC2 は「どこにも入っていない」（正常）。
///
/// 「追えません」と出すと追跡の失敗に読める（docs/36 §3.2）。
#[test]
fn a_building_outside_every_vpc_says_it_belongs_nowhere() {
    let mut p = two_vpcs();
    // `SubnetId` も `VpcId` も持たない EC2（docs/36 の `Outside` で置いたもの）
    p.insert(id("Alone"), IaCResource::new("AWS::EC2::Instance"))
        .unwrap();
    assert_eq!(
        network_of(&p, &id("Alone")).vpc,
        Belonging::Nowhere,
        "属していないだけなのに「追えない」と言っている"
    );
}

/// S3 も「どこにも入っていない」——VPC の外が正常な種類。
#[test]
fn a_bucket_belongs_nowhere_and_that_is_normal() {
    let mut p = two_vpcs();
    p.insert(id("Bucket"), IaCResource::new("AWS::S3::Bucket"))
        .unwrap();
    assert_eq!(network_of(&p, &id("Bucket")).vpc, Belonging::Nowhere);
}

/// 本当に追えないときは、そう言う——「属していない」で黙らせない。
///
/// `SubnetId` は書かれているのに参照の先が正本に無い（別スタック・パラメータ）——
/// テンプレートが不完全という報せで、`Nowhere` とは意味が違う。
#[test]
fn a_dangling_subnet_reference_is_reported_as_unreadable() {
    let mut p = two_vpcs();
    p.insert(
        id("Dangling"),
        res("AWS::EC2::Instance", &[("SubnetId", r("NoSuchSubnet"))]),
    )
    .unwrap();
    match network_of(&p, &id("Dangling")).vpc {
        Belonging::Unreadable(why) => {
            // 理由まで出す——「追えません」だけだと直しようが無い
            assert!(!why.is_empty(), "理由が空");
        }
        other => panic!("宙に浮いた参照を「追えない」と言っていない: {other:?}"),
    }
}

/// 途中で切れた場合も「追えない」——Subnet は在るのに `VpcId` が無い。
/// 建物自身は `SubnetId` を書いているので「属していない」ではない
/// （分ける根拠は `UnknownVpc { which }` が誰を指しているか）。
#[test]
fn a_subnet_without_a_vpc_is_unreadable_not_nowhere() {
    let mut p = IaCProperties::new();
    p.insert(id("Sub"), IaCResource::new("AWS::EC2::Subnet"))
        .unwrap();
    p.insert(
        id("Web"),
        res("AWS::EC2::Instance", &[("SubnetId", r("Sub"))]),
    )
    .unwrap();
    assert!(
        matches!(network_of(&p, &id("Web")).vpc, Belonging::Unreadable(_)),
        "Subnet に VpcId が無いのを「どこにも入っていない」と言っている"
    );
}

// ══════════════════════════════════════════════════════════════
// 盤面が答えられない指定先を、字で補う（docs/62）
// ══════════════════════════════════════════════════════════════

/// VPC・2つの Subnet・SG だけの土台。建物は呼び手が足す。
fn a_vpc_with_two_subnets() -> IaCProperties {
    let mut p = IaCProperties::new();
    p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    for name in ["Public", "Private"] {
        p.insert(
            id(&format!("{name}Subnet")),
            res("AWS::EC2::Subnet", &[("VpcId", r("Vpc"))]),
        )
        .unwrap();
    }
    p.insert(
        id("Sg"),
        res("AWS::EC2::SecurityGroup", &[("VpcId", r("Vpc"))]),
    )
    .unwrap();
    p
}

/// Fargate を1つの Subnet に入れた状態（入れ子の書き先）。
fn fargate_into(p: &mut IaCProperties, subnets: &[&str]) {
    let mut awsvpc = PropertyBag::new();
    awsvpc.insert(
        "Subnets".to_string(),
        CfnValue::List(subnets.iter().map(|s| r(s)).collect()),
    );
    awsvpc.insert("SecurityGroups".to_string(), CfnValue::List(vec![r("Sg")]));
    let mut net = PropertyBag::new();
    net.insert("AwsvpcConfiguration".to_string(), CfnValue::Map(awsvpc));
    p.insert(
        id("Service1"),
        res(
            "AWS::ECS::Service",
            &[("NetworkConfiguration", CfnValue::Map(net))],
        ),
    )
    .unwrap();
}

/// 指定した Subnet が読めること（docs/62）。
///
/// 複数の Subnet を指す型は VPC 直下に描かれ、盤面からは「どれを指定したか」が分からない。
/// `NetworkConfiguration` は台帳で 📦 なので、確かめる道が他に無い。
#[test]
fn the_subnets_a_building_names_are_readable_even_when_the_board_cannot_show_them() {
    let mut p = a_vpc_with_two_subnets();
    fargate_into(&mut p, &["PrivateSubnet"]);
    let net = network_of(&p, &id("Service1"));
    assert_eq!(
        net.across_subnets,
        vec![id("PrivateSubnet")],
        "⚠️ **指定した Subnet が読めない**——盤面は VPC 直下に描くので、ここが唯一の手がかり"
    );
    // 枠の主語は空のまま——1つに絞れないものを代表に選ばない
    assert_eq!(
        net.subnet, None,
        "⚠️ **複数指定なのに1つを代表に選んでいる**——選ばなかったほうへ操作が当たる"
    );
}

/// 選んだぶんが全部出ること——「ほか1件」と畳むと、畳まれたほうを確かめる道が無くなる。
#[test]
fn every_named_subnet_is_listed_not_just_the_first() {
    let mut p = a_vpc_with_two_subnets();
    fargate_into(&mut p, &["PublicSubnet", "PrivateSubnet"]);
    let mut got = network_of(&p, &id("Service1")).across_subnets;
    got.sort();
    assert_eq!(
        got,
        vec![id("PrivateSubnet"), id("PublicSubnet")],
        "⚠️ **指定したうちの一部しか出ていない**"
    );
}

/// 枠が答えているものは繰り返さない（単一の `SubnetId`）。
///
/// EC2 は Subnet の枠の中に描かれるので、字で言うのは重複（食い違う余地を作る）。
#[test]
fn a_single_subnet_is_left_to_the_frame_and_not_repeated_in_words() {
    let mut p = a_vpc_with_two_subnets();
    p.insert(
        id("Web"),
        res("AWS::EC2::Instance", &[("SubnetId", r("PrivateSubnet"))]),
    )
    .unwrap();
    let net = network_of(&p, &id("Web"));
    assert!(
        net.across_subnets.is_empty(),
        "⚠️ **枠が答えているものを字でも言っている**: {:?}",
        net.across_subnets
    );
    // こちらは従来どおり出る——操作の主語として要る
    assert_eq!(net.subnet, Some(id("PrivateSubnet")));
}

/// どの Subnet も指していなければ空——空の行を出さない。
#[test]
fn a_building_that_names_no_subnet_says_nothing() {
    let mut p = a_vpc_with_two_subnets();
    p.insert(id("Bucket"), IaCResource::new("AWS::S3::Bucket"))
        .unwrap();
    assert!(
        network_of(&p, &id("Bucket")).across_subnets.is_empty(),
        "⚠️ **指していないのに Subnet を挙げている**"
    );
}

/// 要素が1つでも配列なら「盤面が答えられない」側（docs/28 §4.2.4）。
///
/// たまたま1件のときだけ枠へ入れる規則にしない——いつでも2つ目を足せる形だから。
/// 描き方と字の出し方が同じ判断を読んでいることを固定する。
#[test]
fn a_single_element_array_is_still_shown_in_words_because_the_frame_cannot_hold_it() {
    let mut p = a_vpc_with_two_subnets();
    fargate_into(&mut p, &["PublicSubnet"]);
    let net = network_of(&p, &id("Service1"));
    assert_eq!(
        net.across_subnets,
        vec![id("PublicSubnet")],
        "⚠️ **1件だからと枠に任せている**——枠は VPC 直下に描くので、どこにも出ない"
    );
    assert_eq!(net.subnet, None, "⚠️ **配列を単一の主語として扱っている**");
}
