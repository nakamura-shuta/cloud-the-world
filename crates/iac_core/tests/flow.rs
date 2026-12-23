//! 参照を辿った経路（docs/17 §9.3）。
//!
//! 本命は ALB → EC2。テンプレートのどこにも1本の参照としては書かれておらず、向きのばらばらな
//! 4本を辿って初めて出る。ここが落ちると、取り込んだ構成が「線の無いバラバラの建物」になる。

use std::collections::BTreeMap;

use iac_core::flow::{Direction, TRAFFIC_HOPS, UnexpectedTarget, derive_traffic_paths};
use iac_core::relation::{PRIMARY_RESOURCES, primary_service_of};
use iac_core::{CfnValue, IaCProperties, IaCResource, LogicalId, PropertyBag, ledger};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn r(cfn_type: &str, props: PropertyBag) -> IaCResource {
    IaCResource::with_properties(cfn_type, props)
}

fn refer(to: &str) -> CfnValue {
    CfnValue::reference(to).unwrap()
}

/// `{"TargetGroupArn": {"Ref": tg}}` のような1要素のアクション。
fn action(key: &str, to: &str) -> CfnValue {
    CfnValue::Map(BTreeMap::from([(key.to_string(), refer(to))]))
}

fn paths_of(props: &IaCProperties) -> Vec<(String, String, Vec<String>)> {
    derive_traffic_paths(props, "aws")
        .paths
        .into_iter()
        .map(|p| {
            (
                p.from.to_string(),
                p.to.to_string(),
                p.via.iter().map(|v| v.to_string()).collect(),
            )
        })
        .collect()
}

/// 実物に近い ALB: LoadBalancer → Listener → TargetGroup → EC2 2台。
fn alb_to_ec2() -> IaCProperties {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            r("AWS::ElasticLoadBalancingV2::LoadBalancer", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Listener1"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[
                    ("LoadBalancerArn", refer("LoadBalancer1")),
                    (
                        "DefaultActions",
                        CfnValue::List(vec![action("TargetGroupArn", "TargetGroup1")]),
                    ),
                ]),
            ),
        )
        .unwrap();
    props
        .insert(
            id("TargetGroup1"),
            r(
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                bag(&[(
                    "Targets",
                    CfnValue::List(vec![action("Id", "Instance1"), action("Id", "Instance2")]),
                )]),
            ),
        )
        .unwrap();
    for i in ["Instance1", "Instance2"] {
        props
            .insert(
                id(i),
                r(
                    "AWS::EC2::Instance",
                    bag(&[("InstanceType", CfnValue::Str("t3.micro".into()))]),
                ),
            )
            .unwrap();
    }
    props
}

// =============================================================================
// 本命: 主リソース以外を経由して辿り着く
// =============================================================================

#[test]
fn an_alb_reaches_its_instances_through_two_intermediates() {
    // 1本の参照としてはどこにも書かれていない。Listener と TargetGroup を経由して初めて出る経路
    assert_eq!(
        paths_of(&alb_to_ec2()),
        [
            (
                "LoadBalancer1".into(),
                "Instance1".into(),
                vec!["Listener1".into(), "TargetGroup1".into()]
            ),
            (
                "LoadBalancer1".into(),
                "Instance2".into(),
                vec!["Listener1".into(), "TargetGroup1".into()]
            ),
        ]
    );
}

#[test]
fn the_route_it_took_is_kept() {
    // 経路が見えないと、勝手に線が引かれたようにしか見えない。
    // 「なぜ繋がっているか」を画面に出すために `via` を持つ
    let derived = derive_traffic_paths(&alb_to_ec2(), "aws");
    assert!(
        derived.paths.iter().all(|p| p.via.len() == 2),
        "{derived:?}"
    );
    assert_eq!(derived.unexpected, [], "規則どおりの構成で予想外が出た");
}

#[test]
fn the_direction_of_the_reference_is_not_the_direction_of_the_flow() {
    // `Listener.LoadBalancerArn` は所属を指す（Listener → LB）。
    // 素直に辿ると EC2 から LB へ流れる線ができる
    let paths = paths_of(&alb_to_ec2());
    assert!(
        paths.iter().all(|(from, _, _)| from == "LoadBalancer1"),
        "向きが逆: {paths:?}"
    );
    assert!(paths.iter().all(|(_, to, _)| to.starts_with("Instance")));
}

#[test]
fn an_auto_scaling_group_behind_a_target_group_is_reached_too() {
    // ASG は `TargetGroupARNs` で自分から TG を指す。流れは逆（TG → ASG）
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            r("AWS::ElasticLoadBalancingV2::LoadBalancer", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Listener1"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[
                    ("LoadBalancerArn", refer("LoadBalancer1")),
                    (
                        "DefaultActions",
                        CfnValue::List(vec![action("TargetGroupArn", "TargetGroup1")]),
                    ),
                ]),
            ),
        )
        .unwrap();
    props
        .insert(
            id("TargetGroup1"),
            r("AWS::ElasticLoadBalancingV2::TargetGroup", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Group1"),
            r(
                "AWS::AutoScaling::AutoScalingGroup",
                bag(&[(
                    "TargetGroupARNs",
                    CfnValue::List(vec![refer("TargetGroup1")]),
                )]),
            ),
        )
        .unwrap();

    assert_eq!(
        paths_of(&props),
        [(
            "LoadBalancer1".into(),
            "Group1".into(),
            vec!["Listener1".into(), "TargetGroup1".into()]
        )]
    );
}

#[test]
fn an_ecs_service_behind_a_target_group_is_reached_too() {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            r("AWS::ElasticLoadBalancingV2::LoadBalancer", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Listener1"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[
                    ("LoadBalancerArn", refer("LoadBalancer1")),
                    (
                        "DefaultActions",
                        CfnValue::List(vec![action("TargetGroupArn", "TargetGroup1")]),
                    ),
                ]),
            ),
        )
        .unwrap();
    props
        .insert(
            id("TargetGroup1"),
            r("AWS::ElasticLoadBalancingV2::TargetGroup", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Service1"),
            r(
                "AWS::ECS::Service",
                bag(&[(
                    "LoadBalancers",
                    CfnValue::List(vec![action("TargetGroupArn", "TargetGroup1")]),
                )]),
            ),
        )
        .unwrap();

    assert_eq!(
        paths_of(&props),
        [(
            "LoadBalancer1".into(),
            "Service1".into(),
            vec!["Listener1".into(), "TargetGroup1".into()]
        )]
    );
}

#[test]
fn a_listener_rule_makes_its_own_route() {
    // `ListenerRule` は Listener に属し（逆向き）、別の TG へ振り分ける。
    // 既定の転送先とは別の後段が出る
    let mut props = alb_to_ec2();
    props
        .insert(
            id("TargetGroup2"),
            r(
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                bag(&[("Targets", CfnValue::List(vec![action("Id", "Instance3")]))]),
            ),
        )
        .unwrap();
    props
        .insert(id("Instance3"), r("AWS::EC2::Instance", bag(&[])))
        .unwrap();
    props
        .insert(
            id("Rule1"),
            r(
                "AWS::ElasticLoadBalancingV2::ListenerRule",
                bag(&[
                    ("ListenerArn", refer("Listener1")),
                    (
                        "Actions",
                        CfnValue::List(vec![action("TargetGroupArn", "TargetGroup2")]),
                    ),
                ]),
            ),
        )
        .unwrap();

    let paths = paths_of(&props);
    assert!(
        paths.contains(&(
            "LoadBalancer1".into(),
            "Instance3".into(),
            vec!["Listener1".into(), "Rule1".into(), "TargetGroup2".into()]
        )),
        "{paths:?}"
    );
    // 既定の転送先も消えていない（先に見つけた道が他を塞がない）
    assert!(paths.iter().any(|(_, to, _)| to == "Instance1"));
    assert_eq!(paths.len(), 3);
}

#[test]
fn a_shared_target_group_gives_every_load_balancer_the_same_backend() {
    // 共有リソース（docs/17 §9-1）。2つの LB が同じ TG を使う構成で、
    // 片方だけに線が引かれると盤面が実物と違う
    let mut props = alb_to_ec2();
    props
        .insert(
            id("LoadBalancer2"),
            r("AWS::ElasticLoadBalancingV2::LoadBalancer", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Listener2"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[
                    ("LoadBalancerArn", refer("LoadBalancer2")),
                    (
                        "DefaultActions",
                        CfnValue::List(vec![action("TargetGroupArn", "TargetGroup1")]),
                    ),
                ]),
            ),
        )
        .unwrap();

    let paths = paths_of(&props);
    for lb in ["LoadBalancer1", "LoadBalancer2"] {
        for i in ["Instance1", "Instance2"] {
            assert!(
                paths.iter().any(|(f, t, _)| f == lb && t == i),
                "{lb} → {i} が無い: {paths:?}"
            );
        }
    }
    assert_eq!(paths.len(), 4);
}

#[test]
fn a_cloudfront_origin_connects_two_primaries_directly() {
    // 経由なしの唯一の規則。`via` が空になることを固定する
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            r("AWS::ElasticLoadBalancingV2::LoadBalancer", bag(&[])),
        )
        .unwrap();
    let origin = CfnValue::Map(BTreeMap::from([(
        "DomainName".to_string(),
        CfnValue::Expr(Box::new(iac_core::CfnExpr::GetAtt {
            logical_id: id("LoadBalancer1"),
            attribute: "DNSName".into(),
        })),
    )]));
    props
        .insert(
            id("Distribution1"),
            r(
                "AWS::CloudFront::Distribution",
                bag(&[(
                    "DistributionConfig",
                    CfnValue::Map(BTreeMap::from([(
                        "Origins".to_string(),
                        CfnValue::List(vec![origin]),
                    )])),
                )]),
            ),
        )
        .unwrap();

    assert_eq!(
        paths_of(&props),
        [("Distribution1".into(), "LoadBalancer1".into(), vec![])]
    );
}

// =============================================================================
// 引かない線
// =============================================================================

#[test]
fn nothing_is_drawn_when_the_template_does_not_say_so() {
    // EC2 → RDS はテンプレートに現れない（接続先はアプリの設定に在る）。
    // 推測すると、たまたま当たったときだけ正しい線を引くことになる
    let mut props = IaCProperties::new();
    props
        .insert(id("Instance1"), r("AWS::EC2::Instance", bag(&[])))
        .unwrap();
    props
        .insert(
            id("Db1"),
            r(
                "AWS::RDS::DBInstance",
                bag(&[("DBInstanceClass", CfnValue::Str("db.t3.small".into()))]),
            ),
        )
        .unwrap();
    // 参照としては在るが、経路の規則に無いプロパティ
    props
        .insert(
            id("Function1"),
            r(
                "AWS::Lambda::Function",
                bag(&[(
                    "Environment",
                    CfnValue::Map(BTreeMap::from([("QUEUE_URL".to_string(), refer("Queue1"))])),
                )]),
            ),
        )
        .unwrap();
    props
        .insert(id("Queue1"), r("AWS::SQS::Queue", bag(&[])))
        .unwrap();

    assert_eq!(paths_of(&props), [] as [(String, String, Vec<String>); 0]);
}

#[test]
fn a_reference_to_a_parameter_is_not_a_route() {
    // Parameter・擬似パラメータはリソースではない（docs/17 §9-1）
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Listener1"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[("LoadBalancerArn", refer("LoadBalancerParam"))]),
            ),
        )
        .unwrap();
    let derived = derive_traffic_paths(&props, "aws");
    assert_eq!(derived.paths, []);
    // 「予想外の型」として報告もしない——型が違うのではなく、そもそもリソースではない。
    // 混ぜると、Parameter を使う普通のテンプレートが毎回「壊れている」と報告される
    assert_eq!(derived.unexpected, [], "誤報が出た");
}

#[test]
fn a_route_does_not_pass_through_a_primary_resource() {
    // CloudFront → LB → EC2 のとき、CloudFront から EC2 への直通は作らない。
    // 通り抜けを許すと、盤面に「実際には無い直結」が生える
    let mut props = alb_to_ec2();
    let origin = CfnValue::Map(BTreeMap::from([(
        "DomainName".to_string(),
        CfnValue::Expr(Box::new(iac_core::CfnExpr::GetAtt {
            logical_id: id("LoadBalancer1"),
            attribute: "DNSName".into(),
        })),
    )]));
    props
        .insert(
            id("Distribution1"),
            r(
                "AWS::CloudFront::Distribution",
                bag(&[(
                    "DistributionConfig",
                    CfnValue::Map(BTreeMap::from([(
                        "Origins".to_string(),
                        CfnValue::List(vec![origin]),
                    )])),
                )]),
            ),
        )
        .unwrap();

    let paths = paths_of(&props);
    assert!(
        !paths
            .iter()
            .any(|(f, t, _)| f == "Distribution1" && t.starts_with("Instance")),
        "通り抜けた: {paths:?}"
    );
    assert_eq!(
        paths
            .iter()
            .filter(|(f, _, _)| f == "Distribution1")
            .count(),
        1
    );
}

#[test]
fn a_target_of_an_unexpected_type_is_reported_instead_of_followed() {
    // 規則は「ここは TargetGroup を指す」と言っている。Bucket を指しているなら
    // テンプレートが壊れているか、こちらの規則が古い。黙って飛ばさない
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Listener1"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[(
                    "DefaultActions",
                    CfnValue::List(vec![action("TargetGroupArn", "Bucket1")]),
                )]),
            ),
        )
        .unwrap();
    props
        .insert(id("Bucket1"), r("AWS::S3::Bucket", bag(&[])))
        .unwrap();

    let derived = derive_traffic_paths(&props, "aws");
    assert_eq!(derived.paths, []);
    assert_eq!(
        derived.unexpected,
        [UnexpectedTarget {
            from: id("Listener1"),
            property_path: "DefaultActions[0].TargetGroupArn".into(),
            to: id("Bucket1"),
            expected_cfn_type: "AWS::ElasticLoadBalancingV2::TargetGroup",
            actual_cfn_type: "AWS::S3::Bucket".into(),
        }]
    );
}

#[test]
fn a_cycle_through_related_resources_does_not_hang() {
    // テンプレートは循環しうる。印を付けないと止まらなくなる
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Listener1"),
            r(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[
                    ("LoadBalancerArn", refer("LoadBalancer1")),
                    (
                        "DefaultActions",
                        CfnValue::List(vec![action("TargetGroupArn", "TargetGroup1")]),
                    ),
                ]),
            ),
        )
        .unwrap();
    props
        .insert(
            id("LoadBalancer1"),
            r("AWS::ElasticLoadBalancingV2::LoadBalancer", bag(&[])),
        )
        .unwrap();
    // TG → ASG → 同じTG
    props
        .insert(
            id("TargetGroup1"),
            r("AWS::ElasticLoadBalancingV2::TargetGroup", bag(&[])),
        )
        .unwrap();
    props
        .insert(
            id("Group1"),
            r(
                "AWS::AutoScaling::AutoScalingGroup",
                bag(&[(
                    "TargetGroupARNs",
                    CfnValue::List(vec![refer("TargetGroup1"), refer("TargetGroup1")]),
                )]),
            ),
        )
        .unwrap();

    assert_eq!(
        paths_of(&props),
        [(
            "LoadBalancer1".into(),
            "Group1".into(),
            vec!["Listener1".into(), "TargetGroup1".into()]
        )]
    );
}

#[test]
fn an_empty_document_has_no_routes() {
    let derived = derive_traffic_paths(&IaCProperties::new(), "aws");
    assert_eq!(derived, Default::default());
}

#[test]
fn another_provider_derives_nothing() {
    // 主リソースが AWS の表にしか無いので、別プロバイダでは起点が無い
    assert_eq!(derive_traffic_paths(&alb_to_ec2(), "gcp").paths, []);
}

// =============================================================================
// 表の機械照合（手で書いた判断がずれないように）
// =============================================================================

#[test]
fn every_hop_names_types_that_exist_in_the_ledger() {
    for h in &TRAFFIC_HOPS {
        assert!(
            !ledger::for_type(h.from_cfn_type).is_empty(),
            "{} が台帳に無い",
            h.from_cfn_type
        );
        assert!(
            !ledger::for_type(h.to_cfn_type).is_empty(),
            "{} が台帳に無い",
            h.to_cfn_type
        );
    }
}

#[test]
fn every_hop_names_a_property_that_exists() {
    // 経路の根が台帳に在ること。台帳の書き換えで名前が変わったら落ちる
    for h in &TRAFFIC_HOPS {
        let root = h.property.split(['.', '[']).next().expect("空でない");
        assert!(
            ledger::find(h.from_cfn_type, root).is_some(),
            "{} に {root} が無い（{}）",
            h.from_cfn_type,
            h.property
        );
    }
}

#[test]
fn a_hop_never_writes_a_concrete_index() {
    // `[0]` と書くと2つ目の要素が黙って経路から外れる
    for h in &TRAFFIC_HOPS {
        assert!(
            !h.property.contains(|c: char| c.is_ascii_digit()),
            "{} に添字がある",
            h.property
        );
    }
}

#[test]
fn no_hop_is_written_twice() {
    let mut seen = std::collections::BTreeSet::new();
    for h in &TRAFFIC_HOPS {
        assert!(
            seen.insert((h.from_cfn_type, h.property)),
            "{}/{} が2度",
            h.from_cfn_type,
            h.property
        );
    }
}

#[test]
fn the_endpoints_of_a_route_are_primary_and_the_middle_is_not() {
    // 主リソース以外は経由するだけ（docs/17 §9-1）。ずれると、
    // `TargetGroup` がノードになったり、`LoadBalancer` が経由地になったりする
    let derived = derive_traffic_paths(&alb_to_ec2(), "aws");
    let type_of = |logical: &LogicalId| {
        alb_to_ec2()
            .get(logical)
            .map(|res| res.cfn_type.clone())
            .unwrap()
    };
    for p in &derived.paths {
        for end in [&p.from, &p.to] {
            assert!(
                primary_service_of("aws", &type_of(end)).is_some(),
                "{end} が主リソースでない"
            );
        }
        for mid in &p.via {
            assert!(
                primary_service_of("aws", &type_of(mid)).is_none(),
                "{mid} が経由地なのに主リソース"
            );
        }
    }
}

#[test]
fn upstream_hops_are_the_ones_written_from_the_registering_side() {
    // 向きの判断が表に正しく入っているか。1つ反転すると盤面の矢印が逆になる
    // （EC2 が LB へ流すことになる）
    let upstream: Vec<&str> = TRAFFIC_HOPS
        .iter()
        .filter(|h| h.direction == Direction::Upstream)
        .map(|h| h.property)
        .collect();
    assert_eq!(
        upstream,
        [
            "LoadBalancerArn",                 // Listener の所属
            "ListenerArn",                     // ListenerRule の所属
            "TargetGroupARNs[*]",              // ASG が自分を登録する
            "LoadBalancers[*].TargetGroupArn", // ECS Service が自分を登録する
            // Route の所属（docs/54）——流れは Api → Route なので上流
            "ApiId",
        ]
    );
}

#[test]
fn the_table_cannot_make_a_loop_through_related_resources() {
    // 無限ループの安全網に頼らせない（変異テストで判明）。
    //
    // `walk_from` は通った先を覚えて同じところを2度通らないが、その番人はいまの表では
    // 発火しない（非主リソース型だけで輪ができないため）。それでも番人は消さない——表に1行
    // 足すだけで輪はでき、そのとき起きるのはキューが伸び続ける無限ループ（docs/11 §2.1）。
    //
    // 番人は残し、輪ができていないことをここで固定する。危ない行が足されたらこのテストが
    // 落ちるので、番人が本当に要る状態に気付ける。
    let is_primary = |t: &str| {
        PRIMARY_RESOURCES
            .iter()
            .any(|p| p.provider == "aws" && p.cfn_type == t)
    };
    // 流れの向きに揃えた型レベルの辺（非主リソース同士だけ）
    let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for h in &TRAFFIC_HOPS {
        let (a, b) = match h.direction {
            Direction::Downstream => (h.from_cfn_type, h.to_cfn_type),
            Direction::Upstream => (h.to_cfn_type, h.from_cfn_type),
        };
        if !is_primary(a) && !is_primary(b) {
            next.entry(a).or_default().push(b);
        }
    }

    // 深さ優先で後退辺を探す
    fn has_cycle<'a>(
        at: &'a str,
        next: &BTreeMap<&'a str, Vec<&'a str>>,
        on_stack: &mut Vec<&'a str>,
        done: &mut std::collections::BTreeSet<&'a str>,
    ) -> Option<Vec<String>> {
        if on_stack.contains(&at) {
            let mut loop_path: Vec<String> = on_stack.iter().map(|s| s.to_string()).collect();
            loop_path.push(at.to_string());
            return Some(loop_path);
        }
        if done.contains(at) {
            return None;
        }
        on_stack.push(at);
        for child in next.get(at).into_iter().flatten() {
            if let Some(found) = has_cycle(child, next, on_stack, done) {
                return Some(found);
            }
        }
        on_stack.pop();
        done.insert(at);
        None
    }

    let mut done = std::collections::BTreeSet::new();
    for start in next.keys() {
        let found = has_cycle(start, &next, &mut Vec::new(), &mut done);
        assert!(
            found.is_none(),
            "関連リソースだけで輪ができている: {found:?}"
        );
    }
}

#[test]
fn every_hop_endpoint_type_is_either_primary_or_a_known_related_type() {
    // 表が主リソース表と噛み合っていること。経路の端に台帳外の型が混じると、
    // 辿り着いた先がノードにならず経路が宙に浮く
    let related = [
        "AWS::ElasticLoadBalancingV2::Listener",
        "AWS::ElasticLoadBalancingV2::ListenerRule",
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        // API Gateway の経由地（docs/54 §3.1）——どちらも建物にならず、主リソースにしない
        "AWS::ApiGatewayV2::Route",
        "AWS::ApiGatewayV2::Integration",
    ];
    for h in &TRAFFIC_HOPS {
        for t in [h.from_cfn_type, h.to_cfn_type] {
            let is_primary = PRIMARY_RESOURCES
                .iter()
                .any(|p| p.provider == "aws" && p.cfn_type == t);
            assert!(
                is_primary || related.contains(&t),
                "{t} が主リソースでも既知の関連型でもない"
            );
        }
    }
}

// =============================================================================
// API Gateway → Lambda（docs/54 §3.1）
// =============================================================================

/// 普通の書き方——`Api → Route → Integration → Lambda`。`Route` と `Integration` は
/// 主リソースではないので `via` に残る（ALB が `Listener` / `TargetGroup` を経由するのと同じ形）。
#[test]
fn an_api_reaches_its_function_through_route_and_integration() {
    let mut props = IaCProperties::new();
    props
        .insert(id("Api1"), r("AWS::ApiGatewayV2::Api", bag(&[])))
        .unwrap();
    props
        .insert(id("Fn1"), r("AWS::Lambda::Function", bag(&[])))
        .unwrap();
    props
        .insert(
            id("Integration1"),
            r(
                "AWS::ApiGatewayV2::Integration",
                // `AWS_PROXY` は関数を指す（`GetAtt` の形）
                bag(&[(
                    "IntegrationUri",
                    CfnValue::Expr(Box::new(iac_core::CfnExpr::GetAtt {
                        logical_id: id("Fn1"),
                        attribute: "Arn".into(),
                    })),
                )]),
            ),
        )
        .unwrap();
    props
        .insert(
            id("Route1"),
            r(
                "AWS::ApiGatewayV2::Route",
                bag(&[("ApiId", refer("Api1")), ("Target", refer("Integration1"))]),
            ),
        )
        .unwrap();

    assert_eq!(
        paths_of(&props),
        [(
            "Api1".into(),
            "Fn1".into(),
            vec!["Route1".to_string(), "Integration1".to_string()]
        )],
        "⚠️ **Api → Route → Integration → Lambda** が1本にならない"
    );
}

/// クイック作成——`Route` も `Integration` も作らずに繋ぐ道（docs/54 §3.1）。
///
/// 見落とすと「繋がっているのに盤面に線が出ない」。CloudFront のオリジンと同じく、
/// 主リソース同士が直接つながるので `via` は空。
#[test]
fn a_quick_created_api_reaches_its_function_without_a_route() {
    let mut props = IaCProperties::new();
    props
        .insert(id("Fn1"), r("AWS::Lambda::Function", bag(&[])))
        .unwrap();
    props
        .insert(
            id("Api1"),
            r("AWS::ApiGatewayV2::Api", bag(&[("Target", refer("Fn1"))])),
        )
        .unwrap();

    assert_eq!(
        paths_of(&props),
        [("Api1".into(), "Fn1".into(), vec![])],
        "⚠️ **クイック作成の道が線にならない**"
    );
}

/// Route から指されていない Integration は線にしない（docs/54 §3.1）。
///
/// トラフィックを受けない統合なので、`Integration.ApiId` を規則に入れると在りもしない線が
/// 引かれる。足りないより、間違った線が引かれるほうが悪い。
#[test]
fn an_integration_nobody_routes_to_is_not_a_path() {
    let mut props = IaCProperties::new();
    props
        .insert(id("Api1"), r("AWS::ApiGatewayV2::Api", bag(&[])))
        .unwrap();
    props
        .insert(id("Fn1"), r("AWS::Lambda::Function", bag(&[])))
        .unwrap();
    props
        .insert(
            id("Integration1"),
            r(
                "AWS::ApiGatewayV2::Integration",
                // API には属している（`ApiId` を持つ）が、Route が指していない
                bag(&[("ApiId", refer("Api1")), ("IntegrationUri", refer("Fn1"))]),
            ),
        )
        .unwrap();

    assert!(
        paths_of(&props).is_empty(),
        "⚠️ **誰も経路を向けていない統合に線を引いた**: {:?}",
        paths_of(&props)
    );
}

// =============================================================================
// イベント辺（docs/56 §4・段4b）
// =============================================================================

use iac_core::flow::{EVENT_HOPS, EVENT_JOINS, ProtocolProblem, derive_event_paths};

fn events_of(props: &IaCProperties) -> Vec<(String, String, f64)> {
    derive_event_paths(props, "aws")
        .paths
        .into_iter()
        .map(|p| (p.from.to_string(), p.to.to_string(), p.calls_per_request()))
        .collect()
}

fn get_att(logical: &str, attribute: &str) -> CfnValue {
    CfnValue::Expr(Box::new(iac_core::cfn::CfnExpr::GetAtt {
        logical_id: id(logical),
        attribute: attribute.to_string(),
    }))
}

/// `(論理ID, リソース)` の並びから正本を組む。
fn props_of(items: Vec<(LogicalId, IaCResource)>) -> IaCProperties {
    let mut props = IaCProperties::new();
    for (lid, res) in items {
        props.insert(lid, res).expect("論理IDは重複しない");
    }
    props
}

/// 順位6a がここへ吸収された（docs/56 §2）——S3 の通知が辺になる。
#[test]
fn a_bucket_notification_becomes_an_event_edge() {
    let props = props_of(vec![
        (
            id("Bucket1"),
            r(
                "AWS::S3::Bucket",
                bag(&[(
                    "NotificationConfiguration",
                    CfnValue::Map(BTreeMap::from([(
                        "LambdaConfigurations".to_string(),
                        CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
                            (
                                "Event".to_string(),
                                CfnValue::Str("s3:ObjectCreated:*".into()),
                            ),
                            ("Function".to_string(), get_att("Fn1", "Arn")),
                        ]))]),
                    )])),
                )]),
            ),
        ),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Bucket1".to_string(), "Fn1".to_string(), 1.0)]
    );
}

/// `Rule.Targets` が辺になる（docs/56 §4）——配り先が2つなら辺も2本。
#[test]
fn a_rule_fans_out_to_every_target_it_names() {
    let targets = CfnValue::List(vec![
        CfnValue::Map(BTreeMap::from([
            ("Id".to_string(), CfnValue::Str("t1".into())),
            ("Arn".to_string(), get_att("Fn1", "Arn")),
        ])),
        CfnValue::Map(BTreeMap::from([
            ("Id".to_string(), CfnValue::Str("t2".into())),
            ("Arn".to_string(), get_att("Q1", "Arn")),
        ])),
    ]);
    let props = props_of(vec![
        (
            id("Rule1"),
            r("AWS::Events::Rule", bag(&[("Targets", targets)])),
        ),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
        (id("Q1"), r("AWS::SQS::Queue", bag(&[]))),
    ]);
    let mut got = events_of(&props);
    got.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    assert_eq!(
        got,
        vec![
            ("Rule1".to_string(), "Fn1".to_string(), 1.0),
            ("Rule1".to_string(), "Q1".to_string(), 1.0),
        ],
        "⚠️ **配り先の1つが落ちている**（`Targets[*].Arn` は Lambda も SQS も指す）"
    );
}

/// 同じ相手を2度指したら2倍発火する（docs/56 §4.3）。
///
/// 盤面は多重辺を持たないので1本へ畳むが、畳んだ数を捨てると「2つ書いたのに1つぶんしか
/// 流れない」——実物では2回呼ばれる。
#[test]
fn two_targets_pointing_at_the_same_function_fire_twice() {
    let targets = CfnValue::List(vec![
        CfnValue::Map(BTreeMap::from([
            ("Id".to_string(), CfnValue::Str("t1".into())),
            ("Arn".to_string(), get_att("Fn1", "Arn")),
        ])),
        CfnValue::Map(BTreeMap::from([
            ("Id".to_string(), CfnValue::Str("t2".into())),
            ("Arn".to_string(), get_att("Fn1", "Arn")),
        ])),
    ]);
    let props = props_of(vec![
        (
            id("Rule1"),
            r("AWS::Events::Rule", bag(&[("Targets", targets)])),
        ),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Rule1".to_string(), "Fn1".to_string(), 2.0)],
        "⚠️ **畳んだ数を捨てている**"
    );
}

/// `EventBridgeConfiguration` は宛先を書かない（スキーマ）ので、`S3 → Rule` の辺は正本から
/// 復元できない。
///
/// 「在るはずだから引いておく」をやると、`EventPattern` が合わない規則にも線が出る——
/// 合致判定はしないと決めてある（docs/56 §10）。
#[test]
fn enabling_eventbridge_on_a_bucket_draws_no_edge_because_it_names_no_target() {
    let props = props_of(vec![
        (
            id("Bucket1"),
            r(
                "AWS::S3::Bucket",
                bag(&[(
                    "NotificationConfiguration",
                    CfnValue::Map(BTreeMap::from([(
                        "EventBridgeConfiguration".to_string(),
                        CfnValue::Map(BTreeMap::from([(
                            "EventBridgeEnabled".to_string(),
                            CfnValue::Bool(true),
                        )])),
                    )])),
                )]),
            ),
        ),
        (id("Rule1"), r("AWS::Events::Rule", bag(&[]))),
    ]);
    assert!(
        events_of(&props).is_empty(),
        "⚠️ **宛先の書かれていない設定から線を引いている**"
    );
}

/// テンプレートの外を指す `Targets` は辺にしない（docs/56 §4.3）。正本には残る（往復を
/// 壊さない）が、盤面には出ない。
#[test]
fn a_target_outside_the_template_is_kept_but_not_drawn() {
    let targets = CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
        ("Id".to_string(), CfnValue::Str("t1".into())),
        (
            "Arn".to_string(),
            CfnValue::Str("arn:aws:lambda:ap-northeast-1:123456789012:function:other".into()),
        ),
    ]))]);
    let props = props_of(vec![(
        id("Rule1"),
        r("AWS::Events::Rule", bag(&[("Targets", targets.clone())])),
    )]);
    assert!(
        events_of(&props).is_empty(),
        "⚠️ **外部 ARN に線を引いている**"
    );
    assert_eq!(
        props
            .get(&id("Rule1"))
            .unwrap()
            .props()
            .unwrap()
            .get("Targets"),
        Some(&targets),
        "⚠️ **正本から落としている**（往復が壊れる）"
    );
}

/// 違う型を指していたら黙って飛ばさない（[`TRAFFIC_HOPS`] と同じ規律）。
#[test]
fn an_event_target_of_an_unexpected_type_is_reported() {
    let targets = CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
        ("Id".to_string(), CfnValue::Str("t1".into())),
        ("Arn".to_string(), get_att("Db1", "Arn")),
    ]))]);
    let props = props_of(vec![
        (
            id("Rule1"),
            r("AWS::Events::Rule", bag(&[("Targets", targets)])),
        ),
        (id("Db1"), r("AWS::RDS::DBInstance", bag(&[]))),
    ]);
    let d = derive_event_paths(&props, "aws");
    assert!(d.paths.is_empty(), "⚠️ **RDS へイベント辺を引いている**");
    assert_eq!(
        d.unexpected,
        vec![UnexpectedTarget {
            from: id("Rule1"),
            property_path: "Targets[0].Arn".into(),
            to: id("Db1"),
            expected_cfn_type: "AWS::Lambda::Function",
            actual_cfn_type: "AWS::RDS::DBInstance".into(),
        }],
        "⚠️ **黙って飛ばしている**"
    );
}

/// プロパティを消せば辺も消える（docs/56 §4.3 の要）——`EventBinding` は保存された関係表では
/// なく派生値。取り込みのときだけ作ると「消したのに線が残る」。
#[test]
fn removing_the_property_removes_the_edge() {
    let targets = CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
        ("Id".to_string(), CfnValue::Str("t1".into())),
        ("Arn".to_string(), get_att("Fn1", "Arn")),
    ]))]);
    let with = props_of(vec![
        (
            id("Rule1"),
            r("AWS::Events::Rule", bag(&[("Targets", targets)])),
        ),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert_eq!(events_of(&with).len(), 1, "前提が崩れている");
    let without = props_of(vec![
        (id("Rule1"), r("AWS::Events::Rule", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert!(
        events_of(&without).is_empty(),
        "⚠️ **消したのに線が残っている**"
    );
}

// --- 表の機械照合（[`TRAFFIC_HOPS`] と同じ規律）---

#[test]
fn every_event_hop_names_types_and_a_property_that_exist_in_the_ledger() {
    for h in &EVENT_HOPS {
        assert!(
            !ledger::for_type(h.from_cfn_type).is_empty(),
            "{} が台帳に無い",
            h.from_cfn_type
        );
        for t in h.to_cfn_types {
            assert!(!ledger::for_type(t).is_empty(), "{t} が台帳に無い");
        }
        let root = h.property.split(['.', '[']).next().expect("空でない");
        assert!(
            ledger::find(h.from_cfn_type, root).is_some(),
            "{} に {root} が無い（{}）",
            h.from_cfn_type,
            h.property
        );
    }
}

#[test]
fn an_event_hop_never_writes_a_concrete_index() {
    for h in &EVENT_HOPS {
        assert!(
            !h.property.contains(|c: char| c.is_ascii_digit()),
            "{} に添字がある",
            h.property
        );
    }
}

#[test]
fn no_event_hop_is_written_twice_and_none_of_them_is_empty() {
    let mut seen = std::collections::BTreeSet::new();
    for h in &EVENT_HOPS {
        assert!(
            seen.insert((h.from_cfn_type, h.property)),
            "{}/{} が2度",
            h.from_cfn_type,
            h.property
        );
        // 指し先が空の行は、何も引かないのに表には在る（在るように見えて効かない）
        assert!(
            !h.to_cfn_types.is_empty(),
            "{}/{} の指し先が空",
            h.from_cfn_type,
            h.property
        );
    }
}

/// 両端とも主リソースであること（[`TrafficHop`] との違い——経由しない）。
#[test]
fn both_ends_of_an_event_hop_are_primary_resources() {
    for h in &EVENT_HOPS {
        assert!(
            primary_service_of("aws", h.from_cfn_type).is_some(),
            "{} は主リソースではない",
            h.from_cfn_type
        );
        for t in h.to_cfn_types {
            assert!(
                primary_service_of("aws", t).is_some(),
                "{t} は主リソースではない"
            );
        }
    }
}

/// 同じ (型, プロパティ) を通常経路とイベント辺の両方に書かない——書くと同じ関係が2本の線に
/// なる（`tests/import.rs` の `a_notification_target_appears_once_...` が守ろうとしているもの）。
#[test]
fn no_property_is_both_a_traffic_hop_and_an_event_hop() {
    for e in &EVENT_HOPS {
        assert!(
            !TRAFFIC_HOPS
                .iter()
                .any(|t| t.from_cfn_type == e.from_cfn_type && t.property == e.property),
            "{}/{} が両方の表に在る",
            e.from_cfn_type,
            e.property
        );
    }
}

/// S3 の通知は設定の数を倍率にしない。
///
/// 発火する条件（`Event` と `Filter`）が設定ごとに違う——`ObjectCreated` と `ObjectRemoved` は
/// 同時に起きないので、同じ宛先への2つを「常に2倍」と数えると、書いた覚えのない負荷が常時出る。
/// 公式も「同じイベント型で重なるフィルターは拒否する」と言っている（重複できるのは異なる
/// イベント型のとき）。
#[test]
fn two_bucket_notifications_to_the_same_function_do_not_double_the_load() {
    let lambda_config = |event: &str| {
        CfnValue::Map(BTreeMap::from([
            ("Event".to_string(), CfnValue::Str(event.into())),
            ("Function".to_string(), get_att("Fn1", "Arn")),
        ]))
    };
    let props = props_of(vec![
        (
            id("Bucket1"),
            r(
                "AWS::S3::Bucket",
                bag(&[(
                    "NotificationConfiguration",
                    CfnValue::Map(BTreeMap::from([(
                        "LambdaConfigurations".to_string(),
                        // 排他の2つ——作成と削除は同時に起きない
                        CfnValue::List(vec![
                            lambda_config("s3:ObjectCreated:*"),
                            lambda_config("s3:ObjectRemoved:*"),
                        ]),
                    )])),
                )]),
            ),
        ),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Bucket1".to_string(), "Fn1".to_string(), 1.0)],
        "⚠️ **設定の数を倍率にしている**（S3 は条件つきで発火する）"
    );
    // 設定そのものは畳んで持っている——数えないだけで、落としてはいない
    let path = &derive_event_paths(&props, "aws").paths[0];
    assert_eq!(path.property_paths.len(), 2, "⚠️ **設定を落としている**");
    assert_eq!(path.fan_out, iac_core::FanOut::Once);
}

/// どちらの数え方かは表が宣言する——服の色で決めない。
#[test]
fn every_event_hop_declares_how_to_count_repeats() {
    use iac_core::{Direction, FanOut};
    // 鍵に向きを入れる（docs/68 §2 ⑧）——型だけで束ねると、`AWS::Events::Rule` の2本が
    // 同じ籠に入るが、あの2本は発火元が逆:
    //
    // | `Targets[*].Arn`（`Downstream`） | 規則が発火元——配り先の数だけ出来事が生まれる（`PerSetting`） |
    // |---|---|
    // | `EventPattern.resources[*]`（`Upstream`） | アラームが発火元——`resources` に2回書いても状態変化は1つ（`Once`） |
    //
    // 守りたいのは「1つの発火元の中で数え方が割れていないこと」で、1つの CFn 型の中で、ではない。
    let by_origin: std::collections::BTreeMap<(&str, Direction), Vec<FanOut>> =
        EVENT_HOPS.iter().fold(Default::default(), |mut acc, h| {
            acc.entry((h.from_cfn_type, h.direction))
                .or_default()
                .push(h.fan_out);
            acc
        });
    // 同じ発火元の中で数え方が割れていない——割れると「どの設定を数えたか」が読めない
    for ((cfn_type, direction), kinds) in &by_origin {
        assert!(
            kinds.windows(2).all(|w| w[0] == w[1]),
            "{cfn_type}（{direction:?}）の中で数え方が割れている: {kinds:?}"
        );
    }
    assert_eq!(
        by_origin[&("AWS::S3::Bucket", Direction::Downstream)][0],
        FanOut::Once
    );
    assert_eq!(
        by_origin[&("AWS::Events::Rule", Direction::Downstream)][0],
        FanOut::PerSetting
    );
    // 積む（docs/68 §2 ⑧）——逆向きの1本も名指しで固定する
    assert_eq!(
        by_origin[&("AWS::Events::Rule", Direction::Upstream)][0],
        FanOut::Once,
        "⛔ **アラームの状態変化は `resources` に何回書いても1つ**である"
    );
    // 向きが混ざった型が在ることそのものも固定する——`Upstream` が消えたら、
    // `Alarm → 規則` の辺が引けなくなる（docs/68 §2 ⑧）
    assert_eq!(
        EVENT_HOPS
            .iter()
            .filter(|h| h.direction == Direction::Upstream)
            .count(),
        1,
        "⛔ **逆向きのイベント辺の本数が変わった**——**いまは Alarm → 規則 の1本だけ**"
    );
}

// =============================================================================
// 結合型の規則（docs/57 §4.1）
// =============================================================================

/// 購読1本ぶんの `AWS::SNS::Subscription`。
fn subscription(topic: &str, protocol: &str, endpoint: CfnValue) -> IaCResource {
    r(
        "AWS::SNS::Subscription",
        bag(&[
            ("TopicArn", CfnValue::reference(topic).expect("論理ID")),
            ("Protocol", CfnValue::Str(protocol.into())),
            ("Endpoint", endpoint),
        ]),
    )
}

/// これが段2 の要——同一リソースの2つの参照を結合して初めて辺になる。
///
/// `EventHop`（1参照＝1辺）では `Topic1 → Subscription1` までしか作れず、`Subscription1` は
/// 建物にならないので、そこで行き止まりになる（docs/57 §4.1）。
#[test]
fn a_subscription_joins_two_references_into_one_edge_between_the_buildings() {
    let props = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
        (
            id("Sub1"),
            subscription("Topic1", "lambda", get_att("Fn1", "Arn")),
        ),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Topic1".to_string(), "Fn1".to_string(), 1.0)],
        "⚠️ **購読を結合していない**（`Topic → Fn` の辺が出ていない）"
    );
    // `Subscription` 自身は端にならない（建物にしていないので線が行き止まる）
    let out = derive_event_paths(&props, "aws");
    assert!(
        out.paths
            .iter()
            .all(|p| p.from.as_str() != "Sub1" && p.to.as_str() != "Sub1"),
        "⚠️ **購読が辺の端になっている**"
    );
    // どこを直せばよいかが読める——設定を書いているのは第三のリソースなので、
    // 論理IDまで持っていないと画面から辿れない
    assert_eq!(
        out.paths[0].property_paths,
        vec!["Sub1.Endpoint".to_string()]
    );
}

/// `Protocol` と宛先の型を照合する（docs/57 §4.1）——`Protocol: sqs` で Lambda を指した
/// テンプレートは CFn では通るが、実物では配信されない。
#[test]
fn a_subscription_whose_protocol_disagrees_with_its_target_draws_no_edge() {
    let props = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
        (
            id("Sub1"),
            // `sqs` と書いて Lambda を指している
            subscription("Topic1", "sqs", get_att("Fn1", "Arn")),
        ),
    ]);
    assert!(
        events_of(&props).is_empty(),
        "⚠️ **実物では届かない線が盤面に出ている**"
    );
    // 黙って飛ばさない——「なぜ線が出ないのか」を持って帰る
    let out = derive_event_paths(&props, "aws");
    assert_eq!(out.mismatched.len(), 1);
    assert_eq!(
        out.mismatched[0].problem,
        ProtocolProblem::DoesNotMatchTarget {
            protocol: "sqs".to_string(),
            expects_cfn_type: "AWS::SQS::Queue",
            actual_cfn_type: "AWS::Lambda::Function".to_string(),
        }
    );
    assert_eq!(out.mismatched[0].holder.as_str(), "Sub1");
}

/// 盤面の外への購読は「間違い」ではない（docs/57 §4.2）——線にしないだけ。
#[test]
fn a_subscription_to_something_off_the_board_is_not_an_error() {
    let props = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
        (
            id("Sub1"),
            // `email` は盤面に無い（宛先だけ Lambda を指す壊れた形にして、
            // 参照は在るのに線にしないことを見る）
            subscription("Topic1", "email", get_att("Fn1", "Arn")),
        ),
    ]);
    assert!(events_of(&props).is_empty());
    let out = derive_event_paths(&props, "aws");
    assert_eq!(
        out.mismatched[0].problem,
        ProtocolProblem::NotOnTheBoard {
            protocol: "email".to_string()
        }
    );
    // `unexpected` には入れない——型の表には在る（`Protocol` で落ちただけ）
    assert!(out.unexpected.is_empty(), "⚠️ **別の袋へ入っている**");
}

/// `Protocol` が読めなければ通さない（docs/17 §5「参照は解決しない」）——
/// 「合っているものとして通す」と、間違った線が黙って引かれる。
#[test]
fn a_protocol_written_as_a_reference_is_not_assumed_to_be_correct() {
    let props = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
        (
            id("Sub1"),
            r(
                "AWS::SNS::Subscription",
                bag(&[
                    ("TopicArn", CfnValue::reference("Topic1").expect("論理ID")),
                    // パラメータ由来——解決しないので照合できない
                    (
                        "Protocol",
                        CfnValue::reference("ProtocolParam").expect("名前"),
                    ),
                    ("Endpoint", get_att("Fn1", "Arn")),
                ]),
            ),
        ),
    ]);
    assert!(events_of(&props).is_empty());
    assert_eq!(
        derive_event_paths(&props, "aws").mismatched[0].problem,
        ProtocolProblem::Unreadable
    );
}

/// 同じ購読が入れ子でも別リソースでも書ける（docs/57 §4.1）——両方読まないと
/// 「繋がっているのに線が出ない」（`Api.Target` と同じ形）。
#[test]
fn a_subscription_written_inside_the_topic_draws_the_same_edge() {
    let inline = |protocol: &str, endpoint: CfnValue| {
        CfnValue::Map(BTreeMap::from([
            ("Protocol".to_string(), CfnValue::Str(protocol.into())),
            ("Endpoint".to_string(), endpoint),
        ]))
    };
    let props = props_of(vec![
        (
            id("Topic1"),
            r(
                "AWS::SNS::Topic",
                bag(&[(
                    "Subscription",
                    CfnValue::List(vec![inline("sqs", get_att("Q1", "Arn"))]),
                )]),
            ),
        ),
        (id("Q1"), r("AWS::SQS::Queue", bag(&[]))),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Topic1".to_string(), "Q1".to_string(), 1.0)]
    );
}

/// 添字まで同じ要素の `Protocol` を読む——添字を落とすと、隣の購読の `Protocol` で照合してしまう。
#[test]
fn an_inline_subscription_reads_the_protocol_of_its_own_element() {
    let inline = |protocol: &str, endpoint: CfnValue| {
        CfnValue::Map(BTreeMap::from([
            ("Protocol".to_string(), CfnValue::Str(protocol.into())),
            ("Endpoint".to_string(), endpoint),
        ]))
    };
    let props = props_of(vec![
        (
            id("Topic1"),
            r(
                "AWS::SNS::Topic",
                bag(&[(
                    "Subscription",
                    // たすき掛けにする——両方 `sqs` だと、隣の要素を読む変異でも同じ答えになって
                    // 番人が鳴らない。2つとも単独では正しいので、交差したときだけ両方落ちる
                    CfnValue::List(vec![
                        // 0番: `sqs` → Queue（正しい）
                        inline("sqs", get_att("Q1", "Arn")),
                        // 1番: `lambda` → Function（正しい）
                        inline("lambda", get_att("Fn1", "Arn")),
                    ]),
                )]),
            ),
        ),
        (id("Q1"), r("AWS::SQS::Queue", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert_eq!(
        events_of(&props),
        vec![
            ("Topic1".to_string(), "Fn1".to_string(), 1.0),
            ("Topic1".to_string(), "Q1".to_string(), 1.0),
        ],
        "⚠️ **隣の要素の `Protocol` で照合している**（交差すると両方落ちる）"
    );
    assert!(
        derive_event_paths(&props, "aws").mismatched.is_empty(),
        "⚠️ **単独では正しい2本を落としている**"
    );
}

/// 同じ宛先への購読が何本あっても最大1倍（docs/57 §4.4）——購読は `FilterPolicy` を持てるので、
/// 2本が両方届くとは限らない。`Events::Rule.Targets`（無条件に全部配る）とは逆の判断。
#[test]
fn two_subscriptions_to_the_same_target_do_not_double_the_load() {
    let props = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        (id("Q1"), r("AWS::SQS::Queue", bag(&[]))),
        (
            id("Sub1"),
            subscription("Topic1", "sqs", get_att("Q1", "Arn")),
        ),
        (
            id("Sub2"),
            subscription("Topic1", "sqs", get_att("Q1", "Arn")),
        ),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Topic1".to_string(), "Q1".to_string(), 1.0)],
        "⚠️ **購読の数を倍率にしている**"
    );
    // 数えないだけで、落としてはいない（2本とも持っている）
    assert_eq!(
        derive_event_paths(&props, "aws").paths[0]
            .property_paths
            .len(),
        2
    );
}

/// S3 → SNS（docs/57 §4.2）——`EVENT_HOPS` の doc が待っていた1件。
#[test]
fn a_bucket_notification_to_a_topic_is_an_edge_now_that_sns_is_on_the_board() {
    let props = props_of(vec![
        (
            id("Bucket1"),
            r(
                "AWS::S3::Bucket",
                bag(&[(
                    "NotificationConfiguration",
                    CfnValue::Map(BTreeMap::from([(
                        "TopicConfigurations".to_string(),
                        CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
                            (
                                "Event".to_string(),
                                CfnValue::Str("s3:ObjectCreated:*".into()),
                            ),
                            (
                                "Topic".to_string(),
                                CfnValue::reference("Topic1").expect("論理ID"),
                            ),
                        ]))]),
                    )])),
                )]),
            ),
        ),
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
    ]);
    assert_eq!(
        events_of(&props),
        vec![("Bucket1".to_string(), "Topic1".to_string(), 1.0)]
    );
}

/// 消したら線も消える——派生値であることの確認（`Targets` と同じ規律）。
#[test]
fn removing_the_subscription_resource_removes_the_edge() {
    let without = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
    ]);
    assert!(events_of(&without).is_empty());
}

// --- 表の機械照合（[`EVENT_HOPS`] と同じ規律）---

#[test]
fn every_event_join_names_types_and_properties_that_exist_in_the_ledger() {
    for j in &EVENT_JOINS {
        assert!(
            !ledger::for_type(j.joiner_cfn_type).is_empty(),
            "{} が台帳に無い",
            j.joiner_cfn_type
        );
        for prop in [j.from_property, j.to_property, j.protocol] {
            assert!(
                ledger::find(j.joiner_cfn_type, prop).is_some(),
                "{} に {prop} が無い",
                j.joiner_cfn_type
            );
        }
        for t in j.from_cfn_types.iter().chain(j.to_cfn_types) {
            assert!(
                primary_service_of("aws", t).is_some(),
                "{t} は主リソースではない"
            );
        }
    }
}

/// 繋ぐ側は主リソースであってはならない——建物になるなら [`EventHop`] で書ける。
/// 主にしたまま結合型で書くと、同じ購読が「建物」と「線」の2通りで盤面に出る。
#[test]
fn the_joiner_of_an_event_join_is_never_a_building() {
    for j in &EVENT_JOINS {
        assert!(
            primary_service_of("aws", j.joiner_cfn_type).is_none(),
            "{} が主リソースになっている（建物になるなら EventHop で書ける）",
            j.joiner_cfn_type
        );
    }
}

/// 同じ関係を2つの表に書かない——書くと同じ購読が2本の線になる。
#[test]
fn no_event_join_repeats_a_hop_that_is_already_in_the_hop_table() {
    for j in &EVENT_JOINS {
        for h in &EVENT_HOPS {
            assert!(
                h.from_cfn_type != j.joiner_cfn_type,
                "{} が両方の表に在る",
                j.joiner_cfn_type
            );
        }
    }
}

/// 照合の表に在る型は、必ずどこかの規則の指し先である——`SUBSCRIPTION_PROTOCOLS` だけに在る型は、
/// 狭めるどころか何も指さない。
#[test]
fn every_protocol_names_a_type_some_rule_can_actually_point_at() {
    for (protocol, cfn_type) in &iac_core::SUBSCRIPTION_PROTOCOLS {
        let reachable = EVENT_JOINS
            .iter()
            .any(|j| j.to_cfn_types.contains(cfn_type))
            || EVENT_HOPS
                .iter()
                .any(|h| h.protocol.is_some() && h.to_cfn_types.contains(cfn_type));
        assert!(
            reachable,
            "{protocol} の指す {cfn_type} をどの規則も指せない"
        );
    }
    // 逆向き——照合する規則の指し先は、必ず表に在る。
    // 無いと、その型を指した購読が「盤面の外」に見えて全部消える
    for j in &EVENT_JOINS {
        for t in j.to_cfn_types {
            assert!(
                iac_core::SUBSCRIPTION_PROTOCOLS.iter().any(|(_, c)| c == t),
                "{t} を指せるのに、対応する Protocol が表に無い"
            );
        }
    }
}

/// 誤りを報せるとき、欄と指し先が一致する。
///
/// 結合型は1リソースが2つの参照を持つので、片方の変数を使い回すと `TopicArn` の誤りを
/// `Endpoint` の指し先で報せてしまう。「どの欄が、どこを指していて誤りなのか」が読めないと直せない。
#[test]
fn a_join_reports_the_target_that_belongs_to_the_property_it_names() {
    let props = props_of(vec![
        // `TopicArn` が Topic ではなく Queue を指している
        (id("NotATopic"), r("AWS::SQS::Queue", bag(&[]))),
        (id("Fn1"), r("AWS::Lambda::Function", bag(&[]))),
        (
            id("Sub1"),
            r(
                "AWS::SNS::Subscription",
                bag(&[
                    (
                        "TopicArn",
                        CfnValue::reference("NotATopic").expect("論理ID"),
                    ),
                    ("Protocol", CfnValue::Str("lambda".into())),
                    ("Endpoint", get_att("Fn1", "Arn")),
                ]),
            ),
        ),
    ]);
    let out = derive_event_paths(&props, "aws");
    assert!(out.paths.is_empty(), "⚠️ **誤った線が出ている**");
    let bad: Vec<&iac_core::UnexpectedTarget> = out
        .unexpected
        .iter()
        .filter(|u| u.property_path == "TopicArn")
        .collect();
    assert_eq!(bad.len(), 1, "{:?}", out.unexpected);
    assert_eq!(
        bad[0].to.as_str(),
        "NotATopic",
        "⚠️ **`TopicArn` の誤りなのに `Endpoint` の指し先を報せている**"
    );
    assert_eq!(bad[0].actual_cfn_type, "AWS::SQS::Queue");
    assert_eq!(bad[0].expected_cfn_type, "AWS::SNS::Topic");
    // `Endpoint` 側は正しいので、そちらは報せない（対にする）
    assert!(
        out.unexpected.iter().all(|u| u.property_path != "Endpoint"),
        "⚠️ **正しい欄まで誤りにしている**: {:?}",
        out.unexpected
    );
}

/// 逆向き——`Endpoint` が誤りなら、報せるのは `Endpoint` の指し先。
#[test]
fn a_join_reports_the_endpoint_target_when_the_endpoint_is_wrong() {
    let props = props_of(vec![
        (id("Topic1"), r("AWS::SNS::Topic", bag(&[]))),
        // 配り先が受けられない型（RDS は購読できない）
        (id("Db1"), r("AWS::RDS::DBInstance", bag(&[]))),
        (
            id("Sub1"),
            r(
                "AWS::SNS::Subscription",
                bag(&[
                    ("TopicArn", CfnValue::reference("Topic1").expect("論理ID")),
                    ("Protocol", CfnValue::Str("sqs".into())),
                    ("Endpoint", get_att("Db1", "Endpoint.Address")),
                ]),
            ),
        ),
    ]);
    let out = derive_event_paths(&props, "aws");
    assert!(out.paths.is_empty());
    let bad: Vec<&iac_core::UnexpectedTarget> = out
        .unexpected
        .iter()
        .filter(|u| u.property_path == "Endpoint")
        .collect();
    assert_eq!(bad.len(), 1, "{:?}", out.unexpected);
    assert_eq!(bad[0].to.as_str(), "Db1");
    assert!(
        out.unexpected.iter().all(|u| u.property_path != "TopicArn"),
        "⚠️ **正しい欄まで誤りにしている**"
    );
}
