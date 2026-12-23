//! ネットワーク部品を作る・消す操作の検証（docs/37 段1）。
//!
//! 守るのは「正本を触らない」と「実物で作れない構成を作らせない」の2つ。

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::network_ops::{NetworkOp, OpError, plan};
use iac_core::{IaCProperties, IaCResource};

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

/// VPC 2つ——それぞれに Subnet・RouteTable・IGW（＋Attachment）。
fn two_vpcs() -> IaCProperties {
    let mut p = IaCProperties::new();
    for side in ["A", "B"] {
        p.insert(id(&format!("Vpc{side}")), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        p.insert(
            id(&format!("Subnet{side}")),
            res(
                "AWS::EC2::Subnet",
                &[("VpcId", refer(&format!("Vpc{side}")))],
            ),
        )
        .unwrap();
        p.insert(
            id(&format!("Rt{side}")),
            res(
                "AWS::EC2::RouteTable",
                &[("VpcId", refer(&format!("Vpc{side}")))],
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
                    ("VpcId", refer(&format!("Vpc{side}"))),
                    ("InternetGatewayId", refer(&format!("Igw{side}"))),
                ],
            ),
        )
        .unwrap();
    }
    // IGW の付いていない VPC（新しく付けられる側）
    p.insert(id("VpcC"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    p
}

/// `plan` は正本を1バイトも触らない（docs/37 §4.1）。
#[test]
fn planning_never_touches_the_document() {
    let p = two_vpcs();
    let before = p.clone();
    for op in [
        NetworkOp::CreateRouteTable { vpc: id("VpcA") },
        NetworkOp::AddRoute {
            table: id("RtA"),
            destination: "0.0.0.0/0".into(),
            gateway: id("IgwA"),
        },
        NetworkOp::Associate {
            subnet: id("SubnetA"),
            table: id("RtA"),
        },
        NetworkOp::AttachInternetGateway { vpc: id("VpcA") },
        NetworkOp::Delete { id: id("RtA") },
    ] {
        let _ = plan(&p, &op);
    }
    assert_eq!(p, before, "plan が正本を書き換えている");
}

/// RouteTable は VPC に属する（Subnet ではない）。
#[test]
fn a_route_table_is_created_under_the_vpc() {
    let got = plan(
        &two_vpcs(),
        &NetworkOp::CreateRouteTable { vpc: id("VpcA") },
    )
    .unwrap();
    assert_eq!(got.creates.len(), 1);
    let r = &got.creates[0];
    assert_eq!(r.cfn_type, "AWS::EC2::RouteTable");
    assert_eq!(r.refs.get("VpcId"), Some(&id("VpcA")));
    // それ以外は1つも書かない（docs/20 §1.2）
    assert!(r.literals.is_empty(), "選ばれていない値を書いている: {r:?}");
}

/// IGW は「作って付ける」を一組——IGW だけではどの VPC の物か言えない。
#[test]
fn attaching_a_gateway_creates_both_halves() {
    let got = plan(
        &two_vpcs(),
        &NetworkOp::AttachInternetGateway { vpc: id("VpcC") },
    )
    .unwrap();
    assert_eq!(got.creates.len(), 2, "一組で作っていない: {got:?}");
    assert_eq!(got.creates[0].cfn_type, "AWS::EC2::InternetGateway");
    let attach = &got.creates[1];
    assert_eq!(attach.cfn_type, "AWS::EC2::VPCGatewayAttachment");
    assert_eq!(attach.refs.get("VpcId"), Some(&id("VpcC")));
    // まだ採番していない IGW を添字で指す
    assert_eq!(attach.pending_refs.get("InternetGatewayId"), Some(&0));
    // 採番して実体にすると `Ref` になる
    let made = attach.realize(&[id("InternetGateway9")]);
    let v = made
        .props()
        .and_then(|b| b.get("InternetGatewayId"))
        .unwrap();
    assert_eq!(
        v,
        &CfnValue::reference("InternetGateway9").unwrap(),
        "生の文字列を書いている（囲いの親子が切れる）"
    );
}

/// 別の VPC のものは繋がない——実物では作れない構成になる。
#[test]
fn crossing_vpcs_is_refused() {
    let p = two_vpcs();
    assert!(matches!(
        plan(
            &p,
            &NetworkOp::Associate {
                subnet: id("SubnetA"),
                table: id("RtB"),
            }
        ),
        Err(OpError::DifferentVpc { .. })
    ));
    assert!(matches!(
        plan(
            &p,
            &NetworkOp::AddRoute {
                table: id("RtA"),
                destination: "0.0.0.0/0".into(),
                gateway: id("IgwB"),
            }
        ),
        Err(OpError::DifferentVpc { .. })
    ));
}

/// 型が合わないものは断り、理由に「何だったか」を出す。
#[test]
fn the_wrong_type_is_refused_with_what_it_actually_was() {
    let p = two_vpcs();
    let Err(e) = plan(&p, &NetworkOp::CreateRouteTable { vpc: id("SubnetA") }) else {
        panic!("Subnet を VPC として通した");
    };
    let msg = e.to_string();
    assert!(msg.contains("SubnetA") && msg.contains("Subnet"), "{msg}");
    // Route の行き先は IGW だけ（v1）
    assert!(matches!(
        plan(
            &p,
            &NetworkOp::AddRoute {
                table: id("RtA"),
                destination: "0.0.0.0/0".into(),
                gateway: id("RtA"),
            }
        ),
        Err(OpError::WrongType { .. })
    ));
}

/// 2本目の関連付けは止めないが言う（docs/37 §2.2）。
#[test]
fn a_second_association_warns_but_is_not_blocked() {
    let mut p = two_vpcs();
    p.insert(
        id("Assoc1"),
        res(
            "AWS::EC2::SubnetRouteTableAssociation",
            &[
                ("SubnetId", refer("SubnetA")),
                ("RouteTableId", refer("RtA")),
            ],
        ),
    )
    .unwrap();
    let got = plan(
        &p,
        &NetworkOp::Associate {
            subnet: id("SubnetA"),
            table: id("RtA"),
        },
    )
    .expect("止めてはいけない（正本の入力を制限しない）");
    assert_eq!(got.creates.len(), 1);
    assert!(
        got.warnings.iter().any(|w| w.contains("Assoc1")),
        "既にある関連付けを名指ししていない: {:?}",
        got.warnings
    );
}

/// この経路で消せるのはネットワーク部品だけ——建物・囲いは別の入口。
#[test]
fn only_network_parts_can_be_deleted_here() {
    let mut p = two_vpcs();
    p.insert(
        id("Web"),
        res("AWS::EC2::Instance", &[("SubnetId", refer("SubnetA"))]),
    )
    .unwrap();
    for protected in ["VpcA", "SubnetA", "Web"] {
        assert!(
            matches!(
                plan(&p, &NetworkOp::Delete { id: id(protected) }),
                Err(OpError::NotDeletable { .. })
            ),
            "{protected} をこの経路で消せてしまう"
        );
    }
    assert!(plan(&p, &NetworkOp::Delete { id: id("RtA") }).is_ok());
}

/// 他から指されているものは消せない（2026-08-12決定・docs/37 §2.3 を改めた）。
///
/// 掃除もせず、宙に浮かせもしない——「消したら壊れる」を押す前に言う。参照元も同じ操作で
/// 消せるので、順に消せば必ず消せる（行き止まりではない）。
#[test]
fn deleting_something_still_referenced_is_refused_with_the_referrers() {
    let p = two_vpcs();
    // `IgwA` は `AttachA` から指されている
    let Err(OpError::StillReferenced { which, by }) =
        plan(&p, &NetworkOp::Delete { id: id("IgwA") })
    else {
        panic!("指されているのに消せてしまう");
    };
    assert_eq!(which, id("IgwA"));
    assert_eq!(by, vec![id("AttachA")], "参照元を示していない");

    // 順に消せば消せる
    let mut p2 = p.clone();
    let got = plan(&p2, &NetworkOp::Delete { id: id("AttachA") })
        .expect("誰にも指されていない Attachment は消せる");
    assert_eq!(got.deletes, vec![id("AttachA")]);
    p2.remove(&id("AttachA"));
    assert!(
        plan(&p2, &NetworkOp::Delete { id: id("IgwA") }).is_ok(),
        "参照元を消しても、まだ消せない"
    );
}

/// 既に IGW が付いている VPC には、2つ目を作らせない（2026-08-12決定）——実 AWS では
/// VPC に付けられる IGW は1つなので、作らせてから失敗させない。
#[test]
fn a_second_gateway_on_the_same_vpc_is_refused() {
    let Err(OpError::GatewayAlreadyAttached { vpc, gateway }) = plan(
        &two_vpcs(),
        &NetworkOp::AttachInternetGateway { vpc: id("VpcA") },
    ) else {
        panic!("2つ目の IGW を作れてしまう");
    };
    assert_eq!(vpc, id("VpcA"));
    assert_eq!(gateway, id("IgwA"), "既に付いているものを名指ししていない");
}

/// 宛先が空なら断る——空の `DestinationCidrBlock` は書かない。
#[test]
fn an_empty_destination_is_refused() {
    assert!(matches!(
        plan(
            &two_vpcs(),
            &NetworkOp::AddRoute {
                table: id("RtA"),
                destination: "   ".into(),
                gateway: id("IgwA"),
            }
        ),
        Err(OpError::EmptyDestination)
    ));
}

/// 正本に無いものは断る——推測で作らない。
#[test]
fn a_missing_reference_is_refused() {
    assert!(matches!(
        plan(
            &two_vpcs(),
            &NetworkOp::CreateRouteTable {
                vpc: id("NoSuchVpc")
            }
        ),
        Err(OpError::NotInDocument { .. })
    ));
}
