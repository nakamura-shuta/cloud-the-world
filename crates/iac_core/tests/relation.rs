//! §9-1: 関係の導出と主リソース表（docs/17 §9-1）。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::relation::{PRIMARY_RESOURCES, PrimaryKind, primary_service_of, referrers};
use iac_core::{
    CfnExpr, CfnValue, IaCProperties, IaCResource, LogicalId, PropertyBag, RefName, ReferenceKind,
    ReferenceTarget, ResourceReference, derive_references, is_primary, ledger,
    placeable_primary_of, primaries_of,
};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn res(cfn_type: &str, props: PropertyBag) -> IaCResource {
    IaCResource::with_properties(cfn_type, props)
}

/// ALB の実物に近い形——LoadBalancer 1 / Listener 2 / TargetGroup 1（共有）。
fn alb_stack() -> IaCProperties {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            res(
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
                bag(&[(
                    "Subnets",
                    CfnValue::List(vec![CfnValue::reference("SubnetIds").unwrap()]),
                )]),
            ),
        )
        .unwrap();
    props
        .insert(
            id("TargetGroup4"),
            res(
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                bag(&[("Port", CfnValue::num("8080").unwrap())]),
            ),
        )
        .unwrap();
    for lid in ["Listener2", "Listener3"] {
        let mut action = BTreeMap::new();
        action.insert(
            "TargetGroupArn".to_string(),
            CfnValue::reference("TargetGroup4").unwrap(),
        );
        action.insert("Type".to_string(), CfnValue::Str("forward".to_string()));
        props
            .insert(
                id(lid),
                res(
                    "AWS::ElasticLoadBalancingV2::Listener",
                    bag(&[
                        (
                            "LoadBalancerArn",
                            CfnValue::reference("LoadBalancer1").unwrap(),
                        ),
                        (
                            "DefaultActions",
                            CfnValue::List(vec![CfnValue::Map(action)]),
                        ),
                    ]),
                ),
            )
            .unwrap();
    }
    props
}

// =============================================================================
// 参照の導出
// =============================================================================

#[test]
fn a_reference_carries_where_it_came_from() {
    // 平坦化しない——`LoadBalancerArn`（属する LB）と `DefaultActions[0].TargetGroupArn`
    // （振り分け先）は意味が違う
    let refs = derive_references(&alb_stack());
    let from_listener2: Vec<&ResourceReference> = refs
        .iter()
        .filter(|r| r.from_logical_id == id("Listener2"))
        .collect();

    let paths: Vec<&str> = from_listener2
        .iter()
        .map(|r| r.property_path.as_str())
        .collect();
    assert_eq!(
        paths,
        ["DefaultActions[0].TargetGroupArn", "LoadBalancerArn"],
        "経路が落ちている（参照先だけ集めると2本の意味が区別できない）"
    );
    assert_eq!(
        from_listener2[0].to,
        ReferenceTarget::Resource(id("TargetGroup4"))
    );
    assert_eq!(
        from_listener2[1].to,
        ReferenceTarget::Resource(id("LoadBalancer1"))
    );
    assert!(from_listener2.iter().all(|r| r.kind == ReferenceKind::Ref));
}

#[test]
fn the_index_and_the_path_survive_several_siblings() {
    // 1要素のリストだけでは添字も巻き戻しも効いていることが分からない。2本以上並べて、
    // `[1]` が `[0]` にならないこと・前の枝の経路が残らないことを見る
    let mut props = IaCProperties::new();
    for lid in ["TargetGroupA", "TargetGroupB"] {
        props
            .insert(
                id(lid),
                res(
                    "AWS::ElasticLoadBalancingV2::TargetGroup",
                    PropertyBag::new(),
                ),
            )
            .unwrap();
    }
    let action = |tg: &str| {
        let mut m = BTreeMap::new();
        m.insert(
            "TargetGroupArn".to_string(),
            CfnValue::reference(tg).unwrap(),
        );
        CfnValue::Map(m)
    };
    props
        .insert(
            id("Listener1"),
            res(
                "AWS::ElasticLoadBalancingV2::Listener",
                bag(&[
                    (
                        "DefaultActions",
                        CfnValue::List(vec![action("TargetGroupA"), action("TargetGroupB")]),
                    ),
                    // リストの後に来る別のプロパティ——経路を巻き戻していなければ
                    // `DefaultActions[1].…Port` のような字面になる
                    ("Port", CfnValue::reference("PortParam").unwrap()),
                ]),
            ),
        )
        .unwrap();

    let refs = derive_references(&props);
    let paths: Vec<&str> = refs.iter().map(|r| r.property_path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "DefaultActions[0].TargetGroupArn",
            "DefaultActions[1].TargetGroupArn",
            "Port",
        ],
        "添字が潰れているか、経路が巻き戻っていない"
    );
    assert_eq!(refs[0].to, ReferenceTarget::Resource(id("TargetGroupA")));
    assert_eq!(refs[1].to, ReferenceTarget::Resource(id("TargetGroupB")));
}

#[test]
fn a_reference_to_a_parameter_is_not_a_resource_relation() {
    // Parameter・擬似パラメータはリソースではない。リソース関係にすると、
    // 盤面に存在しないものへの辺ができる
    let refs = derive_references(&alb_stack());
    let subnet = refs
        .iter()
        .find(|r| r.property_path == "Subnets[0]")
        .expect("Subnets の参照が落ちている");
    assert_eq!(
        subnet.to,
        ReferenceTarget::Unresolved(RefName::parse("SubnetIds").unwrap()),
        "Parameter 宛ての参照をリソース関係にしている"
    );

    // 擬似パラメータも同じ
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Bucket1"),
            res(
                "AWS::S3::Bucket",
                bag(&[("BucketName", CfnValue::reference("AWS::AccountId").unwrap())]),
            ),
        )
        .unwrap();
    let refs = derive_references(&props);
    assert_eq!(
        refs[0].to,
        ReferenceTarget::Unresolved(RefName::parse("AWS::AccountId").unwrap())
    );
}

#[test]
fn a_get_att_is_not_the_same_as_a_ref() {
    // 式の形が違う——書き出すときに別の式へ戻す（docs/17 §5）
    let mut props = IaCProperties::new();
    props
        .insert(id("Queue1"), res("AWS::SQS::Queue", PropertyBag::new()))
        .unwrap();
    let mut env = BTreeMap::new();
    env.insert(
        "QUEUE_ARN".to_string(),
        CfnValue::Expr(Box::new(CfnExpr::GetAtt {
            logical_id: id("Queue1"),
            attribute: "Arn".to_string(),
        })),
    );
    env.insert(
        "QUEUE_URL".to_string(),
        CfnValue::reference("Queue1").unwrap(),
    );
    props
        .insert(
            id("Function2"),
            res(
                "AWS::Lambda::Function",
                bag(&[("Environment", CfnValue::Map(env))]),
            ),
        )
        .unwrap();

    let refs = derive_references(&props);
    let arn = refs
        .iter()
        .find(|r| r.property_path == "Environment.QUEUE_ARN")
        .unwrap();
    let url = refs
        .iter()
        .find(|r| r.property_path == "Environment.QUEUE_URL")
        .unwrap();
    assert_eq!(
        arn.kind,
        ReferenceKind::GetAtt {
            attribute: "Arn".to_string()
        }
    );
    assert_eq!(url.kind, ReferenceKind::Ref);
    // 宛先は同じリソース
    assert_eq!(arn.to, ReferenceTarget::Resource(id("Queue1")));
    assert_eq!(url.to, arn.to);
}

#[test]
fn a_sub_template_reference_shows_up_with_its_property_path() {
    let mut props = IaCProperties::new();
    props
        .insert(id("Bucket1"), res("AWS::S3::Bucket", PropertyBag::new()))
        .unwrap();
    props
        .insert(
            id("Function2"),
            res(
                "AWS::Lambda::Function",
                bag(&[(
                    "Description",
                    CfnValue::Expr(Box::new(CfnExpr::Sub {
                        template: "reads s3://${Bucket1}/x and ${Bucket1.Arn}".to_string(),
                        vars: BTreeMap::new(),
                    })),
                )]),
            ),
        )
        .unwrap();
    let refs = derive_references(&props);
    let from_fn: Vec<&ResourceReference> = refs
        .iter()
        .filter(|r| r.from_logical_id == id("Function2"))
        .collect();
    assert_eq!(from_fn.len(), 2, "テンプレート内の参照が落ちている");
    assert!(from_fn.iter().all(|r| r.property_path == "Description"));
    // `${X}` と `${X.Attr}` は種類が違う
    assert_eq!(from_fn[0].kind, ReferenceKind::Ref);
    assert_eq!(
        from_fn[1].kind,
        ReferenceKind::GetAtt {
            attribute: "Arn".to_string()
        }
    );
}

#[test]
fn the_derived_order_is_stable() {
    // 導出のたびに順が変わると、画面も差分も読めない
    let props = alb_stack();
    let a = derive_references(&props);
    let b = derive_references(&props);
    assert_eq!(a, b);
    let keys: Vec<(String, String)> = a
        .iter()
        .map(|r| (r.from_logical_id.to_string(), r.property_path.clone()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "並びが安定していない");
}

#[test]
fn a_shared_resource_is_found_by_counting_who_points_at_it() {
    // TargetGroup は2つの Listener から指される——「1リソース1ノード」に載せられない
    let props = alb_stack();
    let refs = derive_references(&props);
    let to_tg: Vec<&ResourceReference> = referrers(&refs, &id("TargetGroup4")).collect();
    assert_eq!(to_tg.len(), 2, "共有されていることが見えない");
    let from: BTreeSet<String> = to_tg
        .iter()
        .map(|r| r.from_logical_id.to_string())
        .collect();
    assert_eq!(
        from,
        ["Listener2".to_string(), "Listener3".to_string()]
            .into_iter()
            .collect()
    );

    // 主リソースは1つも指されていない（このスタックでは）
    assert_eq!(referrers(&refs, &id("LoadBalancer1")).count(), 2);
}

// =============================================================================
// 主リソース表
// =============================================================================

/// 主リソースを1つも持たないサービス（docs/55）。
///
/// `iam` の4型は、どれも建物にも囲いにもならない——`Listener` や `TargetGroup` と同じ
/// 「参照から辿って詳細に出す型」だけで出来ている（他のサービスは「本体（主）＋部品」）。
///
/// 一覧にしてあるのは緩めるためではなく、例外を数えられるようにするため（`NOT_IN_CATALOG` と
/// 同じ規律）。余った例外も落ちるようにしてある——or で繋ぐと、不要になった例外が残り続ける。
const NO_PRIMARY_RESOURCE: &[&str] = &["iam"];

#[test]
fn every_placeable_service_has_exactly_one_primary_resource() {
    // 手書きの表を台帳と機械照合する
    let services: BTreeSet<&str> = ledger::all().iter().map(|d| d.service).collect();
    let declared: BTreeSet<&str> = PRIMARY_RESOURCES.iter().map(|p| p.service).collect();
    // 例外が古くなっていないか——台帳に居ないサービスを挙げたまま残さない
    for s in NO_PRIMARY_RESOURCE {
        assert!(
            services.contains(s),
            "{s}: 主リソースを持たない例外に挙げているが、台帳に居ない（消し忘れ）"
        );
        assert!(
            !declared.contains(s),
            "{s}: 主リソースを持たない例外に挙げているのに、主リソース表に居る"
        );
    }
    let expected: BTreeSet<&str> = services
        .iter()
        .copied()
        .filter(|s| !NO_PRIMARY_RESOURCE.contains(s))
        .collect();
    assert_eq!(
        declared, expected,
        "台帳のサービスと主リソース表が食い違う（片方だけ増やした？）"
    );

    // リソース型は全表で一意（docs/28 §2.2.1 の番人1）。型→サービスの逆引き
    // （`primary_service_of`）が一意でなくなると、取り込んだリソースがどのノードに属すか決まらない
    let mut types = BTreeSet::new();
    for p in &PRIMARY_RESOURCES {
        assert!(
            types.insert((p.provider, p.cfn_type)),
            "{} が主リソース表に2度出ている（型→サービスが一意でなくなる）",
            p.cfn_type
        );
    }

    // サービスは複数の主リソースを持ってよい（番人2）——`vpc` は囲いを2つ持つ。
    // 「1つだけ」に戻さない

    // カタログの置けるサービスは `Placeable` をちょうど1件（番人3）。
    // 0件だと「置けるのに正本を作れない建物」、2件だと「どちらを作るか決まらない」
    let catalog = sim_core::Catalog::slice_default();
    for def in &catalog.services {
        let n = PRIMARY_RESOURCES
            .iter()
            .filter(|p| p.service == def.id && p.kind == PrimaryKind::Placeable)
            .count();
        assert_eq!(
            n, 1,
            "{}（カタログに在る＝置ける）の Placeable が {n} 件",
            def.id
        );
    }

    // `vpc` は `Enclosure` を2件持ち、`Placeable` は0件（番人4）。囲いはパレットから置かない
    // （docs/28 §2.2.1）——崩れると「VPC をパレットから置ける」になり、囲いの意味が消える
    let vpc: Vec<PrimaryKind> = PRIMARY_RESOURCES
        .iter()
        .filter(|p| p.service == "vpc")
        .map(|p| p.kind)
        .collect();
    assert_eq!(
        vpc,
        [PrimaryKind::Enclosure, PrimaryKind::Enclosure],
        "vpc の主リソースが囲い2件でない（置けるものが混ざっている？）"
    );
    assert_eq!(
        placeable_primary_of("aws", "vpc"),
        None,
        "囲いがパレットから置けるものとして引ける"
    );
    // 全件を読む側は2件とも見える
    let all: Vec<&str> = primaries_of("aws", "vpc").map(|p| p.cfn_type).collect();
    assert_eq!(all, ["AWS::EC2::VPC", "AWS::EC2::Subnet"]);

    // RouteTable 等は主リソース表へ入らない（番人5・docs/28 §2.3）。入れると
    // 「1つの RouteTable が複数 Subnet に関連しうる」1対多を、「1リソース1ノード」の
    // 対応表へ押し込むことになる
    for t in [
        "AWS::EC2::RouteTable",
        "AWS::EC2::SubnetRouteTableAssociation",
        "AWS::EC2::Route",
        "AWS::EC2::InternetGateway",
        "AWS::EC2::NatGateway",
        "AWS::EC2::SecurityGroup",
    ] {
        assert!(
            !is_primary("aws", t),
            "{t} が主リソースになっている（関連リソースは参照から導出する）"
        );
    }
}

#[test]
fn a_primary_type_actually_exists_in_the_ledger_under_that_service() {
    // 台帳に無い型を主リソースに指定していても気付けないので照合する
    for p in &PRIMARY_RESOURCES {
        let rows = ledger::for_type(p.cfn_type);
        assert!(
            !rows.is_empty(),
            "{} は台帳に無い型を主リソースにしている: {}",
            p.service,
            p.cfn_type
        );
        assert!(
            rows.iter().all(|d| d.service == p.service),
            "{} の主リソース {} が別サービスの型",
            p.service,
            p.cfn_type
        );
    }
}

#[test]
fn no_type_is_primary_for_two_services() {
    let mut seen = BTreeSet::new();
    for p in &PRIMARY_RESOURCES {
        assert!(
            seen.insert((p.provider, p.cfn_type)),
            "{} が2つのサービスの主リソースになっている",
            p.cfn_type
        );
    }
}

#[test]
fn the_shared_and_detail_types_are_declared_as_not_primary() {
    // 非配置・共有型は主リソース0個。ノードと結ばないので、`NodeBindings` の
    // 「1リソース1ノード」に載せない
    for cfn_type in [
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "AWS::ElasticLoadBalancingV2::Listener",
        "AWS::ElasticLoadBalancingV2::ListenerRule",
        "AWS::ECS::Cluster",
        "AWS::ECS::TaskDefinition",
        "AWS::EC2::LaunchTemplate",
        "AWS::AutoScaling::ScalingPolicy",
        "AWS::CloudFront::CachePolicy",
        "AWS::Lambda::Alias",
        "AWS::Lambda::Version",
        // 購読は関係であって物ではない（docs/57）——`Topic` の入れ子でも書けるものを
        // 建物にすると、同じ購読が2通りの姿で盤面に出る
        "AWS::SNS::Subscription",
        // IAM のポリシーと同じ扱い——共有されるものを1ノードの持ち物にしない
        "AWS::SNS::TopicPolicy",
    ] {
        assert!(
            !is_primary("aws", cfn_type),
            "{cfn_type} を主リソースにしている（共有されうるので結べない）"
        );
    }

    // 台帳の型のうち、主リソースは建物になる型と囲い（`VPC` / `Subnet`・docs/28 §2.2.1）だけ。
    // 部品は主にしない——`ReplicationGroup`・`RDS::DBSubnetGroup`・ApiGatewayV2 の
    // `Route` / `Integration` / `Stage`（ALB の `Listener` と同じ線引き）・`EventBus`
    // （既定バスはテンプレートに書かれないので、主にすると普通の構成で主リソースが無くなる）・
    // SNS の `Subscription` / `TopicPolicy`。
    // Bedrock の建物は「アプリ用の推論プロファイル」（基盤モデルという CFn 型は無い・docs/60）。
    // CloudWatch は `Alarm` だけ（残り8型は v1 で扱わない管理用リソース・docs/68 §1.5.5。
    // `Dashboard` は画面の定義で docs/68 §3 の対象外）
    let all_types: BTreeSet<&str> = ledger::all().iter().map(|d| d.cfn_type).collect();
    let primary_count = all_types.iter().filter(|t| is_primary("aws", t)).count();
    assert_eq!(primary_count, 18, "主リソースの数が台帳とずれた");
    let placeable = PRIMARY_RESOURCES
        .iter()
        .filter(|p| p.kind == PrimaryKind::Placeable)
        .count();
    // サービスを足すたびに増える（経緯は docs/46 段3・docs/51・docs/54・docs/56・docs/57・
    // docs/60・docs/68）
    assert_eq!(placeable, 16, "パレットから置ける主リソースの数が変わった");
}

#[test]
fn an_unknown_provider_or_service_has_no_primary() {
    assert_eq!(
        placeable_primary_of("aws", "alb"),
        Some("AWS::ElasticLoadBalancingV2::LoadBalancer")
    );
    // provider をキーに含めてある（将来の別クラウド）
    assert_eq!(placeable_primary_of("gcp", "alb"), None);
    assert_eq!(placeable_primary_of("aws", "nonexistent"), None);
    assert!(!is_primary("gcp", "AWS::S3::Bucket"));
}

#[test]
fn the_service_of_a_primary_type_is_keyed_by_provider_too() {
    // 引き方はここ1箇所（`plan` 側は自前で走査しない）。向こうは `PROVIDER` が定数なので
    // プロバイダ鍵を落としても試せない——判断をこちらへ寄せて、ここで固定する
    assert_eq!(
        primary_service_of("aws", "AWS::S3::Bucket"),
        Some("s3"),
        "主リソースならサービスIDが返る"
    );
    assert_eq!(
        primary_service_of("gcp", "AWS::S3::Bucket"),
        None,
        "別プロバイダで引いたら**当たってはいけない**"
    );
    assert_eq!(
        primary_service_of("aws", "AWS::ElasticLoadBalancingV2::Listener"),
        None,
        "主リソースでない型（台帳では alb だが、代表する型ではない）"
    );
    // 代表は「台帳に無い型」——入れる予定の無いものを選ぶ（前の代表 `AWS::SNS::Topic` は
    // 主リソースになった）
    assert_eq!(
        primary_service_of("aws", "AWS::StepFunctions::StateMachine"),
        None
    );

    // `is_primary` と同じ答えでなければならない（2つの入口が食い違わない）
    for p in &PRIMARY_RESOURCES {
        assert_eq!(
            primary_service_of(p.provider, p.cfn_type).is_some(),
            is_primary(p.provider, p.cfn_type),
            "{}",
            p.cfn_type
        );
    }
}

// =============================================================================
// IAM の参照表（docs/55 §6）
// =============================================================================

/// 手書きの表を台帳と機械照合する（`TRAFFIC_HOPS` と同じ規律）——プロパティ名が変われば落ち、
/// 台帳に無いプロパティを指したまま残らない。
#[test]
fn every_iam_ref_points_at_a_property_that_exists() {
    for r in &iac_core::relation::IAM_REFS {
        assert!(
            ledger::find(r.from_type, r.property).is_some(),
            "{} に {} が無い（台帳の書き換えで名前が変わった）",
            r.from_type,
            r.property
        );
        assert!(
            iac_core::relation::is_iam(r.to_type),
            "{}.{} が IAM でない型 {} を指している",
            r.from_type,
            r.property,
            r.to_type
        );
    }
}

/// `Required` と書いた行は、台帳も `required` と言っていること——手書きの期待が、スキーマの
/// 事実とずれたまま残らないようにする。`Required` は「CFn がデプロイを拒否する」という意味で、
/// 「実務では必ず付ける」（`Expected`）とは別の軸（docs/55 §6.1）。
#[test]
fn a_required_expectation_matches_the_schema() {
    use iac_core::relation::IamExpectation;
    let mut required = 0;
    for r in &iac_core::relation::IAM_REFS {
        let def = ledger::find(r.from_type, r.property).expect("上の番人が固定している");
        match r.expectation {
            IamExpectation::Required => {
                assert!(
                    def.flags.required,
                    "{}.{} を Required と書いているが、台帳は required ではない",
                    r.from_type, r.property
                );
                required += 1;
            }
            // 逆向きも見る——台帳が `required` なのに Expected/Optional にしていたら、
            // 「CFn が拒否する」を見落としている
            IamExpectation::Expected | IamExpectation::Optional => assert!(
                !def.flags.required,
                "{}.{} は台帳が required なのに Required と書いていない",
                r.from_type, r.property
            ),
        }
    }
    // `Required` が0件なら、この番人は何も見ていない
    assert!(required > 0, "Required が1件も無い（軸が潰れている）");
}

/// 3つの期待がすべて実在すること——1つに潰れていたら軸として死んでいる。とくに `Optional` が
/// 消えると、「書かないのが正しいもの」に印を出すことになる（docs/55 §6.1）。
#[test]
fn all_three_expectations_are_in_use() {
    use iac_core::relation::IamExpectation;
    for want in [
        IamExpectation::Required,
        IamExpectation::Expected,
        IamExpectation::Optional,
    ] {
        assert!(
            iac_core::relation::IAM_REFS
                .iter()
                .any(|r| r.expectation == want),
            "{want:?} が1件も無い"
        );
    }
}

/// IAM の型は、台帳が知っている4型とちょうど一致する——片方だけ増やすと、関連欄の止め方
/// （docs/55 §5.1.1）が効かない型が生まれる。
#[test]
fn the_iam_types_match_the_ledger() {
    let from_ledger: BTreeSet<&str> = ledger::all()
        .iter()
        .filter(|d| d.service == "iam")
        .map(|d| d.cfn_type)
        .collect();
    let declared: BTreeSet<&str> = iac_core::relation::IAM_TYPES.iter().copied().collect();
    assert_eq!(declared, from_ledger, "IAM_TYPES と台帳の型が食い違う");
}

/// 同じ (型, プロパティ) を2度書いていないこと——重複すると `permission_problems` が
/// 同じ欄の理由を2度返す。
#[test]
fn no_iam_ref_is_declared_twice() {
    let mut seen = BTreeSet::new();
    for r in &iac_core::relation::IAM_REFS {
        assert!(
            seen.insert((r.from_type, r.property)),
            "{}.{} が2度宣言されている",
            r.from_type,
            r.property
        );
    }
}

/// IAM を指すのに表に無いプロパティが残っていないこと——これが無いと「足し忘れ」が黙って通る。
/// 台帳の側から、プロパティ名の形（`Role` / `RoleArn` / `InstanceProfile`）で拾い、
/// 拾えたものが表に在るかを見る。
#[test]
fn no_iam_pointing_property_is_missing_from_the_table() {
    let looks_like_iam = |name: &str| {
        let n = name.to_ascii_lowercase();
        n == "role" || n.ends_with("rolearn") || n.contains("instanceprofile")
    };
    for def in ledger::all() {
        // IAM の型そのものは除く（あちらは「指される側」）
        if iac_core::relation::is_iam(def.cfn_type) {
            continue;
        }
        if looks_like_iam(def.name) {
            assert!(
                iac_core::relation::IAM_REFS
                    .iter()
                    .any(|r| r.from_type == def.cfn_type && r.property == def.name),
                "{}.{} は IAM を指していそうなのに IAM_REFS に無い（足し忘れ）",
                def.cfn_type,
                def.name
            );
        }
    }
}

// =============================================================================
// 印を出すか（docs/55 §5.2・§6.1.2）
// =============================================================================

fn props_of(items: &[(&str, &str, PropertyBag)]) -> IaCProperties {
    let mut props = IaCProperties::new();
    for (logical, cfn_type, bag) in items {
        props
            .insert(
                id(logical),
                IaCResource::with_properties(*cfn_type, bag.clone()),
            )
            .expect("論理IDは重複しない");
    }
    props
}

fn get_att(logical: &str, attribute: &str) -> CfnValue {
    CfnValue::Expr(Box::new(iac_core::cfn::CfnExpr::GetAtt {
        logical_id: id(logical),
        attribute: attribute.to_string(),
    }))
}

fn badge(
    props: &IaCProperties,
    logical: &str,
    cfn_type: &str,
) -> Option<iac_core::relation::BadgeLevel> {
    strongest(iac_core::relation::permission_problems(
        props,
        &id(logical),
        cfn_type,
    ))
}

/// いちばん強い理由（`Required` が1件でも在れば `Required`）。
///
/// 本番は印を出すかだけを見て強さを使わない（`game_app` の `permission_badge_wanted`）ので、
/// 畳み方は試験の側に置く（docs/71 R8-1）
fn strongest(
    problems: Vec<iac_core::relation::PermissionProblem>,
) -> Option<iac_core::relation::BadgeLevel> {
    use iac_core::relation::BadgeLevel;
    if problems.is_empty() {
        None
    } else if problems.iter().any(|p| p.level == BadgeLevel::Required) {
        Some(BadgeLevel::Required)
    } else {
        Some(BadgeLevel::Expected)
    }
}

/// `Required` が空なら印が出る——この構成はデプロイできない。
#[test]
fn a_lambda_without_a_role_raises_the_badge() {
    let props = props_of(&[("Fn1", "AWS::Lambda::Function", bag(&[]))]);
    assert_eq!(
        badge(&props, "Fn1", "AWS::Lambda::Function"),
        Some(iac_core::relation::BadgeLevel::Required)
    );
}

/// `Optional` が空でも印は出ない——`ECS::Service.Role` は書かないのが正しい。
/// ここが緩むと、印そのものが信用されなくなる（docs/55 §6.1）。
#[test]
fn an_optional_reference_never_raises_the_badge() {
    let props = props_of(&[("Svc1", "AWS::ECS::Service", bag(&[]))]);
    assert_eq!(badge(&props, "Svc1", "AWS::ECS::Service"), None);
    // `ASG` の `ServiceLinkedRoleARN` も同じ——省略すると AWS が自動で作る
    let props = props_of(&[("Asg1", "AWS::AutoScaling::AutoScalingGroup", bag(&[]))]);
    assert_eq!(
        badge(&props, "Asg1", "AWS::AutoScaling::AutoScalingGroup"),
        None
    );
}

/// `Expected` が空なら印が出る——動くが AWS を呼べない。
#[test]
fn an_expected_reference_raises_a_weaker_badge() {
    let props = props_of(&[("Ec1", "AWS::EC2::Instance", bag(&[]))]);
    assert_eq!(
        badge(&props, "Ec1", "AWS::EC2::Instance"),
        Some(iac_core::relation::BadgeLevel::Expected)
    );
}

/// `Ref` と `GetAtt` の取り違えを捕まえる（docs/55 §6.1.1）——`AWS::IAM::Role` の `Ref` は
/// ロール名なので、ARN が要る `Lambda.Role` に `Ref` を書くと、値は在るのに動かない。
#[test]
fn a_role_reference_of_the_wrong_shape_raises_the_badge() {
    let props = props_of(&[
        ("Role1", "AWS::IAM::Role", bag(&[])),
        (
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("Role", CfnValue::reference("Role1").unwrap())]),
        ),
    ]);
    assert_eq!(
        badge(&props, "Fn1", "AWS::Lambda::Function"),
        Some(iac_core::relation::BadgeLevel::Required),
        "⚠️ **Ref（名前）で ARN の欄を埋めているのに通っている**"
    );
    // `GetAtt(Arn)` なら正しい
    let props = props_of(&[
        ("Role1", "AWS::IAM::Role", bag(&[])),
        (
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("Role", get_att("Role1", "Arn"))]),
        ),
    ]);
    assert_eq!(badge(&props, "Fn1", "AWS::Lambda::Function"), None);
}

/// 別の型を指していたら印が出る——値が在るだけでは足りない。
#[test]
fn pointing_at_the_wrong_type_raises_the_badge() {
    let props = props_of(&[
        ("Bucket1", "AWS::S3::Bucket", bag(&[])),
        (
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("Role", get_att("Bucket1", "Arn"))]),
        ),
    ]);
    assert_eq!(
        badge(&props, "Fn1", "AWS::Lambda::Function"),
        Some(iac_core::relation::BadgeLevel::Required)
    );
}

/// 外部 ARN・パラメータ・`Fn::Sub` には印を出さない（docs/55 §6.1.2）——実テンプレートは
/// パラメータ渡しとクロススタック参照が普通。
#[test]
fn an_external_arn_or_a_parameter_never_raises_the_badge() {
    // 素の ARN
    let props = props_of(&[(
        "Fn1",
        "AWS::Lambda::Function",
        bag(&[(
            "Role",
            CfnValue::Str("arn:aws:iam::123456789012:role/outside".into()),
        )]),
    )]);
    assert_eq!(badge(&props, "Fn1", "AWS::Lambda::Function"), None);
    // テンプレートに居ない名前への `Ref`（＝パラメータ）
    let props = props_of(&[(
        "Fn1",
        "AWS::Lambda::Function",
        bag(&[("Role", CfnValue::reference("RoleArnParam").unwrap())]),
    )]);
    assert_eq!(badge(&props, "Fn1", "AWS::Lambda::Function"), None);
}

/// `ManagedPolicyArns` は AWS 管理ポリシーと自作を混ぜて書く——混在を「不正」に倒すと、
/// 実物によくある書き方に印が出る。
#[test]
fn a_mixed_list_of_policies_is_not_a_problem() {
    let props = props_of(&[
        ("Pol1", "AWS::IAM::ManagedPolicy", bag(&[])),
        (
            "Role1",
            "AWS::IAM::Role",
            bag(&[(
                "ManagedPolicyArns",
                CfnValue::List(vec![
                    CfnValue::Str("arn:aws:iam::aws:policy/ReadOnlyAccess".into()),
                    CfnValue::reference("Pol1").unwrap(),
                ]),
            )]),
        ),
    ]);
    assert_eq!(badge(&props, "Role1", "AWS::IAM::Role"), None);
}

/// 空文字は未設定と同じ——`""` を書いても実物は動かない。
#[test]
fn an_empty_string_counts_as_missing() {
    let props = props_of(&[(
        "Fn1",
        "AWS::Lambda::Function",
        bag(&[("Role", CfnValue::Str("   ".into()))]),
    )]);
    assert_eq!(
        badge(&props, "Fn1", "AWS::Lambda::Function"),
        Some(iac_core::relation::BadgeLevel::Required)
    );
}

/// ARN が要る欄に、ARN でない字を入れても印は消えない。
///
/// 素の文字列を無条件に「外部＝正当」とすると、`Role` に何を入力しても印が消える。`hello` は
/// 外部の Role ではない——「外部に在るかもしれない」で通してよいのは、字面がその形のときだけ。
#[test]
fn a_plain_string_that_is_not_an_arn_is_not_an_excuse() {
    for text in ["hello", "", "  ", "ExecRole", "arn:aws:s3:::bucket"] {
        let props = props_of(&[(
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("Role", CfnValue::Str(text.into()))]),
        )]);
        assert!(
            badge(&props, "Fn1", "AWS::Lambda::Function").is_some(),
            "⚠️ **{text:?} で印が消えている**（ARN の形をしていない）"
        );
    }
    // ARN の形なら通す（パーティションが違っても）
    for text in [
        "arn:aws:iam::123456789012:role/demo",
        "arn:aws-cn:iam::123456789012:role/demo",
        "arn:aws:iam::aws:policy/ReadOnlyAccess",
    ] {
        let props = props_of(&[(
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("Role", CfnValue::Str(text.into()))]),
        )]);
        assert_eq!(
            badge(&props, "Fn1", "AWS::Lambda::Function"),
            None,
            "⚠️ **{text:?} は外部の ARN なのに印が出ている**"
        );
    }
}

/// 名前を受ける欄は、字面から真偽を判定できない（`EC2.IamInstanceProfile`）——`demo-profile` も
/// `hello` も実アカウントに在るかもしれず、弾くと「外部のプロファイル名を書けない」ことになる。
#[test]
fn a_name_shaped_reference_accepts_any_non_empty_name() {
    let props = props_of(&[(
        "Ec1",
        "AWS::EC2::Instance",
        bag(&[("IamInstanceProfile", CfnValue::Str("anything".into()))]),
    )]);
    assert_eq!(badge(&props, "Ec1", "AWS::EC2::Instance"), None);
    // 空は未設定と同じ
    let props = props_of(&[(
        "Ec1",
        "AWS::EC2::Instance",
        bag(&[("IamInstanceProfile", CfnValue::Str("  ".into()))]),
    )]);
    assert!(badge(&props, "Ec1", "AWS::EC2::Instance").is_some());
}

/// 印が出ている理由は、文言で分かれる（docs/55 §6.1）——印は色と形しか持てないので、
/// 「無い」のか「間違っている」のかは文言でしか言えない。
#[test]
fn every_problem_says_why_in_its_own_words() {
    use iac_core::relation::{IamRefState, permission_problems};
    let cases = [
        // (テンプレート, 論理ID, 型, 期待する理由, 文言に含まれること)
        (
            props_of(&[("Fn1", "AWS::Lambda::Function", bag(&[]))]),
            "Fn1",
            "AWS::Lambda::Function",
            IamRefState::Missing,
            "必須",
        ),
        (
            props_of(&[("Ec1", "AWS::EC2::Instance", bag(&[]))]),
            "Ec1",
            "AWS::EC2::Instance",
            IamRefState::Missing,
            "実務では必ず付けます",
        ),
        (
            props_of(&[(
                "Fn1",
                "AWS::Lambda::Function",
                bag(&[("Role", CfnValue::Str("hello".into()))]),
            )]),
            "Fn1",
            "AWS::Lambda::Function",
            IamRefState::WrongTarget,
            "Fn::GetAtt",
        ),
    ];
    for (props, logical, cfn_type, want_reason, want_text) in cases {
        let problems = permission_problems(&props, &id(logical), cfn_type);
        let problem = problems
            .iter()
            .find(|p| p.reason == want_reason)
            .unwrap_or_else(|| panic!("{logical}: {want_reason:?} が出ていない: {problems:?}"));
        let note = problem.note();
        assert!(
            note.contains(want_text),
            "{logical}: 文言に {want_text:?} が無い: {note}"
        );
        // 空の文言を出さない——出す場所が在るのに何も言わないのが最悪
        assert!(!note.trim().is_empty());
    }
    // 「無い」と「間違っている」で文言が違うこと——同じなら分けた意味が無い
    let missing = permission_problems(
        &props_of(&[("Fn1", "AWS::Lambda::Function", bag(&[]))]),
        &id("Fn1"),
        "AWS::Lambda::Function",
    )[0]
    .note();
    let wrong = permission_problems(
        &props_of(&[(
            "Fn1",
            "AWS::Lambda::Function",
            bag(&[("Role", CfnValue::Str("hello".into()))]),
        )]),
        &id("Fn1"),
        "AWS::Lambda::Function",
    )[0]
    .note();
    assert_ne!(missing, wrong, "理由が違うのに同じ文言になっている");
}
