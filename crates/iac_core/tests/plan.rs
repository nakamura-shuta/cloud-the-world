//! C2a: 正本 → [`ImportPlan`]（docs/17 §9.1）。
//!
//! 見るのは3つ——主リソース候補の重複なし・全リソース保持・未配置一覧。
//! どれも「取り込んだのに黙って消える」を防ぐためのもの。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::plan::{
    Placement, PlanError, PropertyOrigin, UnplacedReason, VariantOrigin, plan_import,
    variant_properties, variant_rules,
};
use iac_core::relation::PRIMARY_RESOURCES;
use iac_core::{CfnValue, IaCProperties, IaCResource, ImportPlan, LogicalId, PropertyBag, ledger};
use sim_core::catalog::{Catalog, Role};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 好きなリソースを並べて計画を作る。
fn plan_of(items: &[(&str, &str, PropertyBag)]) -> ImportPlan {
    let mut props = IaCProperties::new();
    for (logical, cfn_type, b) in items {
        props
            .insert(
                id(logical),
                IaCResource::with_properties(*cfn_type, b.clone()),
            )
            .expect("論理IDは重複しない");
    }
    plan_import(&props, &catalog()).expect("同梱カタログはAWS")
}

fn placement_of(plan: &ImportPlan, logical: &str) -> Placement {
    plan.get(&id(logical))
        .unwrap_or_else(|| panic!("{logical} が計画に無い"))
        .placement
        .clone()
}

/// ALB の実物に近い形——LoadBalancer 1 / Listener 2 / TargetGroup 1（共有）と、
/// 盤面に無いサービス（台帳に入っていない型を選ぶ）。
fn mixed_stack() -> Vec<(&'static str, &'static str, PropertyBag)> {
    vec![
        (
            "LoadBalancer1",
            "AWS::ElasticLoadBalancingV2::LoadBalancer",
            bag(&[]),
        ),
        (
            "Listener1",
            "AWS::ElasticLoadBalancingV2::Listener",
            bag(&[]),
        ),
        (
            "Listener2",
            "AWS::ElasticLoadBalancingV2::Listener",
            bag(&[]),
        ),
        (
            "TargetGroup1",
            "AWS::ElasticLoadBalancingV2::TargetGroup",
            bag(&[]),
        ),
        (
            "Instance1",
            "AWS::EC2::Instance",
            bag(&[("InstanceType", CfnValue::Str("t3.small".into()))]),
        ),
        (
            "Instance2",
            "AWS::EC2::Instance",
            bag(&[("InstanceType", CfnValue::Str("t3.micro".into()))]),
        ),
        ("Machine1", "AWS::StepFunctions::StateMachine", bag(&[])),
    ]
}

// =============================================================================
// 1. 全リソース保持
// =============================================================================

#[test]
fn every_resource_shows_up_exactly_once() {
    let items = mixed_stack();
    let plan = plan_of(&items);

    let planned: Vec<&LogicalId> = plan.entries.iter().map(|e| &e.logical_id).collect();
    let expected: Vec<LogicalId> = {
        let mut v: Vec<LogicalId> = items.iter().map(|(l, _, _)| id(l)).collect();
        v.sort();
        v
    };
    assert_eq!(plan.entries.len(), items.len(), "件数が正本と違う");
    assert_eq!(
        planned,
        expected.iter().collect::<Vec<_>>(),
        "**論理IDの昇順で1件ずつ**でなければならない（順序が揺れると差分も画面も読めない）"
    );

    // 置けたぶんと置けなかったぶんを足すと全件——どちらにも入らない行を作らない
    assert_eq!(
        plan.placeable().count() + plan.unplaced().count(),
        items.len()
    );
}

#[test]
fn a_resource_without_a_properties_block_is_still_planned() {
    // `Properties` 無しは未指定であって欠落ではない（docs/17 §3）。
    // 計画から落ちると、盤面に出ないまま export にだけ現れる
    let mut props = IaCProperties::new();
    props
        .insert(id("Queue1"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    let plan = plan_import(&props, &catalog()).expect("同梱カタログはAWS");

    assert_eq!(plan.entries.len(), 1);
    assert!(matches!(
        plan.entries[0].placement,
        Placement::Placeable {
            role: Role::Queue,
            ..
        }
    ));
}

#[test]
fn an_empty_document_plans_nothing_instead_of_failing() {
    let plan = plan_import(&IaCProperties::new(), &catalog()).expect("同梱カタログはAWS");
    assert!(plan.entries.is_empty());
    assert_eq!(plan.placeable().count(), 0);
    assert_eq!(plan.unplaced().count(), 0);
}

// =============================================================================
// 2. 主リソース候補の重複なし
// =============================================================================

#[test]
fn no_logical_id_is_planned_twice() {
    let plan = plan_of(&mixed_stack());
    let mut seen = BTreeSet::new();
    for e in &plan.entries {
        assert!(
            seen.insert(e.logical_id.clone()),
            "{} が2度計画された",
            e.logical_id
        );
    }
}

#[test]
fn two_instances_of_the_same_type_are_two_separate_candidates() {
    // 同じ型が2つあるのは重複ではない（EC2 が2台＝ノード2つ）。
    // 「重複」と数えると、実物によくある構成が取り込めなくなる
    let plan = plan_of(&mixed_stack());
    let ec2: Vec<_> = plan
        .placeable()
        .filter(|e| e.cfn_type == "AWS::EC2::Instance")
        .collect();
    assert_eq!(ec2.len(), 2);
    assert_ne!(ec2[0].logical_id, ec2[1].logical_id);
}

#[test]
fn only_primary_types_become_candidates() {
    let plan = plan_of(&mixed_stack());
    for e in plan.placeable() {
        assert!(
            PRIMARY_RESOURCES
                .iter()
                .any(|p| p.provider == "aws" && p.cfn_type == e.cfn_type),
            "{} は主リソースではないのに候補になった",
            e.cfn_type
        );
    }
    // LoadBalancer と EC2 2台のちょうど3件
    assert_eq!(plan.placeable().count(), 3);
}

#[test]
fn a_catalog_from_another_provider_is_refused_instead_of_being_planned() {
    // 未配置として黙って返さない。台帳は AWS の型しか知らないので、GCP のカタログで読むと
    // `AWS::…::Listener` が「主リソースではない」というもっともらしい嘘になる。
    // 本当は「そのカタログでは何も判断できない」
    let mut foreign = catalog();
    foreign.provider = "gcp".into();

    let mut props = IaCProperties::new();
    props
        .insert(id("Queue1"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    props
        .insert(
            id("Listener1"),
            IaCResource::new("AWS::ElasticLoadBalancingV2::Listener"),
        )
        .unwrap();

    assert_eq!(
        plan_import(&props, &foreign),
        Err(PlanError::CatalogProviderMismatch {
            expected: "aws",
            actual: "gcp".into(),
        })
    );
}

#[test]
fn a_same_named_service_in_another_provider_cannot_slip_through() {
    // サービスIDが同じでも通さない。素通しだと、GCP カタログの `s3` 相当が
    // AWS の `AWS::S3::Bucket` を置いてしまい、Role も料金も別物のまま盤面に出る
    let mut foreign = catalog();
    foreign.provider = "gcp".into();
    assert!(
        foreign.service("s3").is_some(),
        "同じサービスIDが在る状態でなければこの検査に意味が無い"
    );

    let mut props = IaCProperties::new();
    props
        .insert(id("Bucket1"), IaCResource::new("AWS::S3::Bucket"))
        .unwrap();
    assert!(plan_import(&props, &foreign).is_err());
}

// =============================================================================
// 3. 未配置一覧
// =============================================================================

#[test]
fn a_part_of_a_known_service_is_unplaced_but_still_named() {
    let plan = plan_of(&mixed_stack());
    let listener = plan.get(&id("Listener1")).unwrap();

    assert_eq!(
        listener.placement,
        Placement::Unplaced {
            reason: UnplacedReason::NotPrimary
        }
    );
    // どのサービスの部品かは分かる——`None` だと画面で孤児になる
    assert_eq!(listener.service.as_deref(), Some("alb"));
}

#[test]
fn a_type_we_know_nothing_about_says_so() {
    let plan = plan_of(&mixed_stack());
    let topic = plan.get(&id("Machine1")).unwrap();

    assert_eq!(
        topic.placement,
        Placement::Unplaced {
            reason: UnplacedReason::UnknownType
        }
    );
    assert_eq!(topic.service, None);
    // 型名は残る。捨てていないことが分かる形で出す
    assert_eq!(topic.cfn_type, "AWS::StepFunctions::StateMachine");
}

#[test]
fn the_unplaced_list_separates_parts_from_unknowns() {
    // 「未配置」を1色で塗ると、直しようのないもの（Listener）と
    // 未対応（Step Functions）が混ざり、どちらも同じ警告に見える
    let plan = plan_of(&mixed_stack());
    let reasons: Vec<&UnplacedReason> = plan
        .unplaced()
        .map(|e| match &e.placement {
            Placement::Unplaced { reason } => reason,
            Placement::Placeable { .. } => unreachable!(),
        })
        .collect();
    assert_eq!(
        reasons
            .iter()
            .filter(|r| **r == &UnplacedReason::NotPrimary)
            .count(),
        3,
        "Listener 2 + TargetGroup 1"
    );
    assert_eq!(
        reasons
            .iter()
            .filter(|r| **r == &UnplacedReason::UnknownType)
            .count(),
        1
    );
}

// =============================================================================
// バリアントの推定
// =============================================================================

#[test]
fn an_instance_type_becomes_the_variant() {
    let plan = plan_of(&mixed_stack());
    assert_eq!(
        placement_of(&plan, "Instance1"),
        Placement::Placeable {
            role: Role::Compute,
            variant: "t3.small".into(),
            origin: VariantOrigin::FromProperties(vec![PropertyOrigin::Written {
                property: "InstanceType"
            }]),
        }
    );
}

#[test]
fn an_instance_type_we_do_not_have_is_unplaced_with_the_value() {
    let plan = plan_of(&[(
        "Instance1",
        "AWS::EC2::Instance",
        bag(&[("InstanceType", CfnValue::Str("p4d.24xlarge".into()))]),
    )]);
    assert_eq!(
        placement_of(&plan, "Instance1"),
        Placement::Unplaced {
            reason: UnplacedReason::VariantNotInCatalog {
                property: "InstanceType",
                // 値を出す——「未対応です」だけでは何を直せばよいか分からない
                value: "p4d.24xlarge".into(),
            }
        }
    );
}

#[test]
fn an_unset_property_falls_back_to_the_default_and_says_so() {
    // 未指定は失敗ではない（実物でも既定が使われる）。
    // ただし「書いてあった」と区別が付く形で残す
    let plan = plan_of(&[("Instance1", "AWS::EC2::Instance", bag(&[]))]);
    let Placement::Placeable {
        variant, origin, ..
    } = placement_of(&plan, "Instance1")
    else {
        panic!("既定で置けるはず");
    };
    assert_eq!(variant, "t3.micro", "カタログが宣言した既定バリアント");
    assert_eq!(
        origin,
        VariantOrigin::FromProperties(vec![PropertyOrigin::Unset {
            property: "InstanceType"
        }])
    );
    // 1パーツの説明文は手順2'-b の前後で変わらない——
    // 画面へ出す文言を、器の拡張のついでに動かさない
    assert_eq!(origin.to_string(), "InstanceType が未指定のため既定");
}

#[test]
fn a_reference_expression_is_not_guessed_at() {
    // docs/17 §5「参照は解決しない」。勝手に既定へ落とすと嘘になる——
    // 実際には `t3.large` かもしれないものを `t3.micro` として盤面に出すことになる
    let plan = plan_of(&[(
        "Instance1",
        "AWS::EC2::Instance",
        bag(&[(
            "InstanceType",
            CfnValue::reference("InstanceTypeParam").unwrap(),
        )]),
    )]);
    assert_eq!(
        placement_of(&plan, "Instance1"),
        Placement::Unplaced {
            reason: UnplacedReason::VariantIsExpression {
                property: "InstanceType"
            }
        }
    );
}

#[test]
fn a_value_that_is_not_a_scalar_is_told_apart_from_an_expression() {
    // 壊れたテンプレートと「参照式で決まらない」は原因が違う。
    // 同じ理由にすると、直せるもの（テンプレートの誤り）が直せないものに紛れる
    for broken in [
        CfnValue::List(vec![CfnValue::Str("t3.micro".into())]),
        CfnValue::Bool(true),
        CfnValue::Null,
        CfnValue::Map(BTreeMap::new()),
    ] {
        let plan = plan_of(&[(
            "Instance1",
            "AWS::EC2::Instance",
            bag(&[("InstanceType", broken.clone())]),
        )]);
        assert_eq!(
            placement_of(&plan, "Instance1"),
            Placement::Unplaced {
                reason: UnplacedReason::VariantNotScalar {
                    property: "InstanceType"
                }
            },
            "{broken:?}"
        );
    }
}

#[test]
fn a_memory_size_keeps_the_lexeme_it_was_written_with() {
    // 字面のまま使う（docs/18 §3.7）。数として読み直すと `128` が `128.0` になり、
    // バリアントIDが `mem-128.0` になってカタログに当たらない
    let plan = plan_of(&[(
        "Function1",
        "AWS::Lambda::Function",
        bag(&[("MemorySize", CfnValue::num("128").unwrap())]),
    )]);
    assert_eq!(
        placement_of(&plan, "Function1"),
        Placement::Placeable {
            role: Role::Serverless,
            variant: "mem-128".into(),
            // `Architectures` も出す——「未指定なので x86_64（無印）」が
            // 画面から読めないと、プレイヤーは arm64 に変えられることに気付けない
            origin: VariantOrigin::FromProperties(vec![
                PropertyOrigin::Written {
                    property: "MemorySize"
                },
                PropertyOrigin::Unset {
                    property: "Architectures"
                },
            ]),
        }
    );
}

#[test]
fn a_memory_size_written_as_a_decimal_does_not_silently_match() {
    // `128.0` は `mem-128` ではない。等しい数だからと寄せると、
    // 「台帳に無い値を勝手に既知へ丸めた」ことになる
    let plan = plan_of(&[(
        "Function1",
        "AWS::Lambda::Function",
        bag(&[("MemorySize", CfnValue::num("128.0").unwrap())]),
    )]);
    assert_eq!(
        placement_of(&plan, "Function1"),
        Placement::Unplaced {
            reason: UnplacedReason::VariantNotInCatalog {
                property: "MemorySize",
                value: "128.0".into(),
            }
        }
    );
}

// =============================================================================
// `Architectures`（docs/22 §4.2 手順2'-b）
//
// 正本は CFn プロパティで、バリアントは `MemorySize` × `Architectures` の
// 導出値。x86_64 は無印（決定1）で、正本へ書き足さない（決定3）。
// =============================================================================

/// `Architectures: [...]` を組み立てる。
fn arch(values: &[&str]) -> CfnValue {
    CfnValue::List(
        values
            .iter()
            .map(|v| CfnValue::Str((*v).to_string()))
            .collect(),
    )
}

/// `MemorySize: 128` ＋ 与えたプロパティで Lambda を1件計画する。
fn lambda_128(extra: &[(&str, CfnValue)]) -> Placement {
    let mut props = vec![("MemorySize", CfnValue::num("128").unwrap())];
    props.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
    let plan = plan_of(&[("Function1", "AWS::Lambda::Function", bag(&props))]);
    placement_of(&plan, "Function1")
}

fn placeable(variant: &str) -> Placement {
    Placement::Placeable {
        role: Role::Serverless,
        variant: variant.into(),
        origin: VariantOrigin::FromProperties(vec![
            PropertyOrigin::Written {
                property: "MemorySize",
            },
            PropertyOrigin::Written {
                property: "Architectures",
            },
        ]),
    }
}

#[test]
fn every_row_of_the_architectures_table_is_fixed() {
    // docs/22 §4.2 決定4 の表をそのまま回帰にする。「読める形」を1つ広げると、読めない形の
    // 扱いが黙って変わる——空リストや複数値を先頭だけ読んで通すと、プレイヤーが書いていない
    // アーキテクチャで料金が出る
    let expr = || CfnValue::reference("Arch").unwrap();
    let cases: Vec<(&str, Option<CfnValue>, Placement)> = vec![
        ("arm64 は接尾辞になる", Some(arch(&["arm64"])), {
            placeable("mem-128-arm64")
        }),
        (
            "x86_64 は**無印**（決定1）",
            Some(arch(&["x86_64"])),
            placeable("mem-128"),
        ),
        (
            "キーが無い＝導出の上でだけ x86_64（決定3）",
            None,
            Placement::Placeable {
                role: Role::Serverless,
                variant: "mem-128".into(),
                origin: VariantOrigin::FromProperties(vec![
                    PropertyOrigin::Written {
                        property: "MemorySize",
                    },
                    PropertyOrigin::Unset {
                        property: "Architectures",
                    },
                ]),
            },
        ),
        (
            "空リストは**推測しない**",
            Some(arch(&[])),
            Placement::Unplaced {
                reason: UnplacedReason::VariantNotScalar {
                    property: "Architectures",
                },
            },
        ),
        (
            "複数値を**先頭だけ読んで通さない**",
            Some(arch(&["x86_64", "arm64"])),
            Placement::Unplaced {
                reason: UnplacedReason::VariantNotScalar {
                    property: "Architectures",
                },
            },
        ),
        (
            "要素の中が参照式——**外側だけ見て通さない**",
            Some(CfnValue::List(vec![expr()])),
            Placement::Unplaced {
                reason: UnplacedReason::VariantIsExpression {
                    property: "Architectures",
                },
            },
        ),
        (
            "リストそのものが参照式",
            Some(expr()),
            Placement::Unplaced {
                reason: UnplacedReason::VariantIsExpression {
                    property: "Architectures",
                },
            },
        ),
        (
            "宣言していない値は**未対応**として値ごと出す",
            Some(arch(&["mips"])),
            Placement::Unplaced {
                reason: UnplacedReason::VariantNotInCatalog {
                    property: "Architectures",
                    value: "mips".into(),
                },
            },
        ),
    ];
    // 行が減っても通るのを防ぐ（docs/22 §3.1 と同じ姿勢）
    assert_eq!(cases.len(), 8, "決定4 の表は8行");
    for (why, value, want) in cases {
        let extra: Vec<(&str, CfnValue)> =
            value.into_iter().map(|v| ("Architectures", v)).collect();
        assert_eq!(lambda_128(&extra), want, "{why}");
    }
}

#[test]
fn a_bare_string_where_the_ledger_says_a_list_is_a_broken_template() {
    // 台帳の型が読み方を決める——`Architectures` は `array<string>` なので、裸の文字列は
    // 壊れた形。`InstanceType: ["t3.micro"]` を通さないのと同じ判断で、「片方向だけ緩い」を作らない
    assert_eq!(
        lambda_128(&[("Architectures", CfnValue::Str("arm64".into()))]),
        Placement::Unplaced {
            reason: UnplacedReason::VariantNotScalar {
                property: "Architectures",
            }
        }
    );
}

#[test]
fn an_architecture_alone_still_gets_the_default_memory_size() {
    // 幹が未指定でも接尾辞は効く。`mem-128` に落ちると、
    // 書いてある `arm64` を黙って捨てて x86_64 の単価で課金することになる
    let plan = plan_of(&[(
        "Function1",
        "AWS::Lambda::Function",
        bag(&[("Architectures", arch(&["arm64"]))]),
    )]);
    assert_eq!(
        placement_of(&plan, "Function1"),
        Placement::Placeable {
            role: Role::Serverless,
            variant: "mem-128-arm64".into(),
            origin: VariantOrigin::FromProperties(vec![
                PropertyOrigin::Unset {
                    property: "MemorySize"
                },
                PropertyOrigin::Written {
                    property: "Architectures"
                },
            ]),
        }
    );
}

#[test]
fn the_origin_names_every_part_that_decided_the_variant() {
    // 画面の説明文（docs/17 §9.1）。幹だけ出すと「なぜ arm64 なのか」が
    // 答えられず、未指定のときも「書けば変えられる」と気付けない
    let Placement::Placeable { origin, .. } = lambda_128(&[("Architectures", arch(&["arm64"]))])
    else {
        panic!("置けるはず");
    };
    assert_eq!(
        origin.to_string(),
        "MemorySize から・Architectures から",
        "両方のパーツが出ていない"
    );
    let Placement::Placeable { origin, .. } = lambda_128(&[]) else {
        panic!("置けるはず");
    };
    assert_eq!(
        origin.to_string(),
        "MemorySize から・Architectures が未指定のため既定"
    );
}

#[test]
fn the_two_lambda_properties_round_trip_through_the_variant() {
    // 取り込み → variant → 配置が同じ2プロパティへ戻る（docs/20 §1.6）。
    // どちらか片方でも落ちると、往復のたびに構成が変わる
    let written = vec![
        ("MemorySize", CfnValue::num("128").unwrap()),
        ("Architectures", arch(&["arm64"])),
    ];
    let plan = plan_of(&[(
        "Function1",
        "AWS::Lambda::Function",
        bag(&written
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect::<Vec<_>>()),
    )]);
    let Placement::Placeable { variant, .. } = placement_of(&plan, "Function1") else {
        panic!("置けるはず");
    };
    assert_eq!(variant, "mem-128-arm64");
    assert_eq!(variant_properties("lambda", &variant), written);
}

#[test]
fn the_plain_variant_writes_no_architecture_and_the_arm64_one_does() {
    // 決定3——`mem-128` は「アーキテクチャ未指定＝AWS の既定を使う」。
    // 書き足すと取り込んだテンプレートを黙って書き換える（docs/17 §3）
    assert_eq!(
        variant_properties("lambda", "mem-128"),
        vec![("MemorySize", CfnValue::num("128").unwrap())],
        "無印に Architectures を書き足している"
    );
    assert_eq!(
        variant_properties("lambda", "mem-1024-arm64"),
        vec![
            ("MemorySize", CfnValue::num("1024").unwrap()),
            ("Architectures", arch(&["arm64"])),
        ]
    );
}

#[test]
fn a_setting_that_does_not_exist_in_cfn_says_so() {
    // CloudFront の basic/tuned はゲーム側の刻みで、対応する CFn の設定が無い。
    // 「書けば直る」と案内すると、書きようのないものを書かせることになる
    let plan = plan_of(&[("Distribution1", "AWS::CloudFront::Distribution", bag(&[]))]);
    let Placement::Placeable {
        role,
        variant,
        origin,
    } = placement_of(&plan, "Distribution1")
    else {
        panic!("既定で置けるはず");
    };
    assert_eq!(role, Role::Cache);
    assert_eq!(variant, "basic");
    // 理由を必ず持つ。「なぜ basic なのか」が出せないと、
    // プレイヤーは tuned を選び直せることに気付けない
    assert!(matches!(origin, VariantOrigin::NoSuchSettingInCfn { why } if !why.is_empty()));
}

#[test]
fn a_setting_that_lives_on_a_related_resource_is_not_called_missing() {
    // ASG の `LaunchTemplate` はテンプレートに在りうる。いま読まない理由は「CFn に無い」ではなく
    // 「§5 でここでは参照を辿らない」から。`NoSuchSettingInCfn` と同じ扱いにすると、
    // 在る値を無いと案内することになる
    for (logical, cfn_type) in [
        ("Group1", "AWS::AutoScaling::AutoScalingGroup"),
        ("Service1", "AWS::ECS::Service"),
    ] {
        let plan = plan_of(&[(logical, cfn_type, bag(&[]))]);
        let Placement::Placeable { origin, .. } = placement_of(&plan, logical) else {
            panic!("{logical} は既定で置けるはず");
        };
        assert!(
            matches!(origin, VariantOrigin::NotFollowedFromReferences { why } if !why.is_empty()),
            "{logical}: {origin:?}"
        );
    }
}

#[test]
fn a_primary_service_missing_from_the_catalog_is_reported_as_such() {
    // 主リソース表とカタログの食い違いを検出する唯一の経路。同梱カタログには全サービスが
    // 在るので、ここで実際に欠かして固定する。これが無いと、`ServiceNotInCatalog` は
    // 「書いてあるだけで動かない枝」になる
    let mut thin = catalog();
    thin.services.retain(|s| s.id != "sqs");
    assert!(thin.service("sqs").is_none(), "取り除けている前提");

    let mut props = IaCProperties::new();
    props
        .insert(id("Queue1"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    let plan = plan_import(&props, &thin).expect("プロバイダはAWSのまま");

    assert_eq!(plan.entries.len(), 1, "リソースは落とさない");
    assert_eq!(
        placement_of(&plan, "Queue1"),
        Placement::Unplaced {
            reason: UnplacedReason::ServiceNotInCatalog {
                service: "sqs".into()
            }
        }
    );
    // サービス名は残る——「置けません」だけではどの表を直せばよいか分からない
    assert_eq!(
        plan.get(&id("Queue1")).unwrap().service.as_deref(),
        Some("sqs")
    );
}

// =============================================================================
// 明示した既定バリアント（docs/20 §2.6・§2.9）
// =============================================================================

/// 未指定は「宣言した既定」へ倒れる。`variants` の先頭ではない（docs/20 §2.6・§2.9-3）。
///
/// 先頭を既定にすると、カタログを並べ替えたとき取り込んだ盤面のバリアントが変わる。
/// 宣言だけを見ていることを、並びの違う2つのカタログで確かめる——片方だけだと
/// 「たまたま先頭と一致している」を見分けられない。
#[test]
fn an_unset_property_uses_the_declared_default_whatever_the_order_is() {
    let ec2_catalog = |default: &str, variants: &str| {
        Catalog::from_ron(&format!(
            r#"(provider: "aws", services: [(
                id: "ec2", name: "EC2", role: Compute,
                default_variant: "{default}",
                variants: [{variants}],
            )])"#
        ))
        .expect("読める")
    };
    let micro =
        r#"(id: "t3.micro", capacity_rps: 100.0, cost_per_hour_usd: 0.01, base_latency_ms: 20.0)"#;
    let small =
        r#"(id: "t3.small", capacity_rps: 220.0, cost_per_hour_usd: 0.02, base_latency_ms: 18.0)"#;

    let mut props = IaCProperties::new();
    props
        .insert(
            id("Instance1"),
            IaCResource::with_properties("AWS::EC2::Instance", bag(&[])),
        )
        .unwrap();
    let variant_with = |catalog: &Catalog| {
        let plan = plan_import(&props, catalog).expect("AWSのカタログ");
        match placement_of(&plan, "Instance1") {
            Placement::Placeable { variant, .. } => variant,
            other => panic!("既定で置けるはず: {other:?}"),
        }
    };
    // 宣言が先頭でないときに宣言が勝つ——ここが本題
    assert_eq!(
        variant_with(&ec2_catalog("t3.small", &format!("{micro}, {small}"))),
        "t3.small",
        "先頭バリアントを既定にしている（宣言を見ていない）"
    );
    // 並べ替えても結果が変わらない
    assert_eq!(
        variant_with(&ec2_catalog("t3.small", &format!("{small}, {micro}"))),
        "t3.small"
    );
    assert_eq!(
        variant_with(&ec2_catalog("t3.micro", &format!("{small}, {micro}"))),
        "t3.micro",
        "宣言を変えても既定が変わらない（どこか別の値を見ている）"
    );
}

/// 読めない値を既定で埋めない（docs/20 §2.2 のシム警告3つ・§2.9-4）。
///
/// 「未指定なら既定」を入れた以上、書いてあるのに読めない値まで既定へ倒すのがいちばん
/// 有りそうな壊し方。倒すと、`p4d.24xlarge` のインスタンスが盤面に `t3.micro` として出て、
/// 未対応だと気付けない。
#[test]
fn a_value_that_cannot_be_read_is_never_replaced_by_the_default() {
    let unplaced = |value: CfnValue| {
        let plan = plan_of(&[(
            "Instance1",
            "AWS::EC2::Instance",
            bag(&[("InstanceType", value)]),
        )]);
        match placement_of(&plan, "Instance1") {
            Placement::Unplaced { reason } => reason,
            other => panic!("既定で置いてしまっている: {other:?}"),
        }
    };
    assert_eq!(
        unplaced(CfnValue::Str("p4d.24xlarge".into())),
        UnplacedReason::VariantNotInCatalog {
            property: "InstanceType",
            value: "p4d.24xlarge".into(),
        }
    );
    assert_eq!(
        unplaced(CfnValue::reference("InstanceTypeParam").unwrap()),
        UnplacedReason::VariantIsExpression {
            property: "InstanceType"
        }
    );
    assert_eq!(
        unplaced(CfnValue::Bool(true)),
        UnplacedReason::VariantNotScalar {
            property: "InstanceType"
        }
    );
}

// =============================================================================
// バリアントの逆変換（配置。docs/20 §1.6・docs/22 §4.2 決定2）
// =============================================================================

#[test]
fn the_reverse_takes_declared_parts_and_never_splits_on_hyphens() {
    // `-` で割らない。割ると `mem-128` が `mem` と `128` になり、
    // 幹（`Prefixed("mem-")`）に当たらなくなる
    assert_eq!(
        variant_properties("lambda", "mem-128"),
        vec![("MemorySize", CfnValue::num("128").unwrap())]
    );
    // 幹にハイフンが無い側も同じ道を通る（1パーツと複数で実装を分けない）
    assert_eq!(
        variant_properties("ec2", "t3.micro"),
        vec![("InstanceType", CfnValue::Str("t3.micro".into()))]
    );
}

#[test]
fn a_suffix_no_part_declares_is_not_stripped() {
    // 末尾は宣言された字面と完全一致でしか剥がれない。`-` で割る実装だと、ここから
    // `MemorySize: 128` を作って接尾辞を黙って捨てる（選んでいない設定のリソースが正本にできる）。
    // `lambda` が宣言している接尾辞は `-arm64` だけなので、`-nosuch` は剥がれず、
    // 幹が `128-nosuch` を数として読めずに全部やめる
    assert!(
        variant_properties("lambda", "mem-128-nosuch").is_empty(),
        "宣言していない接尾辞を剥がしている"
    );
}

#[test]
fn a_variant_that_does_not_fit_the_shape_writes_nothing() {
    // 推測で値を作らない（docs/20 §1.6）。`mem-` の付かないバリアントから
    // `MemorySize` をこしらえると、誰も選んでいない値が正本に入る
    assert!(variant_properties("lambda", "128").is_empty());
    // 対応する CFn の設定が無い／関連リソース側に在るものは、そもそも書く先が無い
    assert!(variant_properties("s3", "standard").is_empty());
    assert!(variant_properties("asg", "t3.micro-x1..6").is_empty());
    assert!(variant_properties("nosuch", "whatever").is_empty());
}

#[test]
fn the_reverse_only_writes_properties_the_rules_declare() {
    // 書き写さない——`variant_rules()` の列に無い名前を返したら、
    // 配置側が別表を持ったのと同じことになる（docs/20 §1.6）
    let catalog = catalog();
    let mut checked = 0;
    for (service, declared) in variant_rules() {
        let def = catalog.service(service).expect("カタログに在る");
        for variant in &def.variants {
            for (name, value) in variant_properties(service, &variant.id) {
                assert!(
                    declared.contains(&name),
                    "{service}/{}: 宣言に無い {name}={value:?} を書いている",
                    variant.id
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 3, "対象の組が少なすぎる（{checked}件）");
}

// =============================================================================
// 表どうしの機械照合（手で書いた判断がずれないように）
// =============================================================================

#[test]
fn every_primary_service_has_exactly_one_variant_rule() {
    let declared: Vec<&str> = variant_rules().iter().map(|(s, _)| *s).collect();
    let unique: BTreeSet<&str> = declared.iter().copied().collect();
    assert_eq!(
        declared.len(),
        unique.len(),
        "同じサービスが2度書かれている"
    );

    // `Placeable` だけ（docs/28 §2.2.1）——`VARIANT_RULES` は「置くときにどのプロパティへ
    // 書くか」の表なので、パレットから置かない囲い（VPC / Subnet）は対象外。
    // `Enclosure` を足すと「置けない主リソースの規則が無い」で落ちる
    let primaries: BTreeSet<&str> = PRIMARY_RESOURCES
        .iter()
        .filter(|p| p.provider == "aws" && p.kind == iac_core::PrimaryKind::Placeable)
        .map(|p| p.service)
        .collect();
    assert_eq!(
        unique, primaries,
        "主リソース表と過不足があってはならない（足し忘れは黙って既定に化ける）"
    );
}

#[test]
fn a_variant_rule_points_at_a_property_that_actually_exists() {
    for (service, properties) in variant_rules() {
        let cfn_type = PRIMARY_RESOURCES
            .iter()
            .find(|p| p.provider == "aws" && p.service == service)
            .expect("上のテストが対応を固定している")
            .cfn_type;
        // 列の全パーツを見る——先頭だけ見ると、後から足したパーツが照合から抜ける
        for prop in properties {
            assert!(
                ledger::find(cfn_type, prop).is_some(),
                "{service}: {cfn_type} に {prop} が無い（台帳の書き換えで名前が変わった）"
            );
        }
    }
}

#[test]
fn every_primary_service_exists_in_the_catalog() {
    // ずれると `ServiceNotInCatalog` になり、主リソースなのに置けない。
    // `Placeable` だけ（docs/28 §2.2.1）——囲い（`vpc`）はカタログに無い。カタログはパレットに
    // 出す建物の一覧で、囲いはそこに載らない（`game_app/tests/ledger.rs` の `NOT_IN_CATALOG`）
    let catalog = catalog();
    for p in PRIMARY_RESOURCES
        .iter()
        .filter(|p| p.provider == "aws" && p.kind == iac_core::PrimaryKind::Placeable)
    {
        assert!(
            catalog.service(p.service).is_some(),
            "{} がカタログに無い",
            p.service
        );
    }
}

#[test]
fn a_type_belongs_to_exactly_one_service_in_the_ledger() {
    // `ledger::service_of` は先頭行の値を返すので、
    // 同じ型の行が別サービスを名乗っていると型ごと別サービスに化ける
    let mut by_type: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for d in ledger::all() {
        by_type.entry(d.cfn_type).or_default().insert(d.service);
    }
    for (cfn_type, services) in &by_type {
        assert_eq!(
            services.len(),
            1,
            "{cfn_type} が {services:?} の複数サービスに属している"
        );
    }
    assert_eq!(
        ledger::service_of("AWS::ElasticLoadBalancingV2::Listener"),
        Some("alb")
    );
    // 台帳に入る予定の無い型を選ぶ（前の `AWS::SNS::Topic` は台帳へ入った）
    assert_eq!(ledger::service_of("AWS::StepFunctions::StateMachine"), None);
}

#[test]
fn the_role_comes_from_the_catalog_not_from_a_second_table() {
    // Role を主リソース表側にも書くと、同じ判断が2箇所になって片方が古くなる。
    // カタログが正——ここではそれが実際に効いていることだけ見る
    let catalog = catalog();
    let cases = [
        ("Bucket1", "AWS::S3::Bucket", "s3"),
        ("Queue1", "AWS::SQS::Queue", "sqs"),
        ("Db1", "AWS::RDS::DBInstance", "rds"),
        ("Lb1", "AWS::ElasticLoadBalancingV2::LoadBalancer", "alb"),
    ];
    for (logical, cfn_type, service) in cases {
        let plan = plan_of(&[(logical, cfn_type, bag(&[]))]);
        let Placement::Placeable { role, .. } = placement_of(&plan, logical) else {
            panic!("{logical} は置けるはず");
        };
        assert_eq!(role, catalog.service(service).unwrap().role, "{service}");
    }
}

// =============================================================================
// カタログの全 variant が正本から引ける（docs/54 §2.2）
// =============================================================================

/// variant → 正本 → variant が閉じることを、全サービス・全 variant で見る。
///
/// `VariantShape::Lookup` の表から `websocket` の行を落としても誰も鳴らなかった——カタログには
/// 在るのに、テンプレートからは決して選ばれない variant ができる（「選べるのに効かない」の裏返し）。
///
/// サービスを名指ししない——次にサービスを足した人が、この番人を書き足さなくても守られる
/// （docs/47 §5.1 の作法）。
///
/// `NoSuchSetting` / `NotFollowed` は対象外——そもそも正本に書かないので、既定のバリアントへ
/// 倒れるのが正しい（`variant_properties` が空を返す）。
#[test]
fn every_catalog_variant_can_be_recovered_from_the_document() {
    use iac_core::cfn::LogicalId;
    use iac_core::{IaCProperties, IaCResource, Placement, plan::variant_properties, plan_import};

    let catalog = sim_core::Catalog::slice_default();
    // 正本へ書く規則を持つサービス（`variant_rules()` の列が空でないもの）。
    //
    // 「空なら飛ばす」にしない——規則が壊れて `variant_properties` が空を返すようになると、
    // 番人がその variant を飛ばして黙る。規則を持つと宣言している以上、全 variant が
    // 書けなければ異常
    let writes: std::collections::BTreeSet<&str> = iac_core::plan::variant_rules()
        .into_iter()
        .filter(|(_, props)| !props.is_empty())
        .map(|(s, _)| s)
        .collect();
    let mut checked = 0;
    for def in &catalog.services {
        // 正本に書かない種類（`NoSuchSetting` / `NotFollowed`）は対象外
        if !writes.contains(def.id.as_str()) {
            continue;
        }
        for variant in &def.variants {
            let written = variant_properties(&def.id, &variant.id);
            assert!(
                !written.is_empty(),
                "{}/{}: 規則を持つのに正本へ書けない（この variant はテンプレートから決して選ばれない）",
                def.id,
                variant.id
            );
            let Some(cfn_type) =
                iac_core::relation::placeable_primary_of(iac_core::plan::PROVIDER, &def.id)
            else {
                panic!("{}: 主リソースが引けない", def.id);
            };
            // 書いたものだけを持つ正本を組んで、計画し直す
            let mut res = IaCResource::new(cfn_type);
            let mut bag = iac_core::cfn::PropertyBag::new();
            for (name, value) in &written {
                // 経路で置く（docs/60）——平らな名前とは限らない（`ModelSource.CopyFrom`）。
                // `.` を含まない名前も同じ道を通る
                assert!(
                    iac_core::cfn::insert_at(&mut bag, name, value.clone()),
                    "{}/{}: 正本へ {name} を置けない（経路の形が壊れている）",
                    def.id,
                    variant.id
                );
            }
            res.properties = Some(bag);
            let mut props = IaCProperties::new();
            props.insert(LogicalId::parse("X").unwrap(), res).unwrap();

            let plan = plan_import(&props, &catalog).expect("計画が立つ");
            match &plan.entries[0].placement {
                Placement::Placeable { variant: got, .. } => assert_eq!(
                    got, &variant.id,
                    "{}/{}: 書いた正本から別の variant になった（往復が閉じていない）",
                    def.id, variant.id
                ),
                other => panic!(
                    "{}/{}: 書いた正本から盤面に出ない: {other:?}",
                    def.id, variant.id
                ),
            }
            checked += 1;
        }
    }
    // 1件も見ていない番人にしない——`Properties` の規則が全部消えても通ってしまう
    assert!(
        checked >= 8,
        "正本へ書く variant が少なすぎる（{checked}件）——規則が消えていないか"
    );
}

/// 対応表の字面は AWS のものと一致すること。
///
/// 往復の番人では捕まらない——表を入れ替えても往復は閉じる（`http` が `WEBSOCKET` を書き、
/// `WEBSOCKET` を読むと `http` になる）。内部で辻褄が合っていても、実 AWS に対しては間違い。
/// 危ないのは `VariantShape::Lookup` を使う規則だけ（`AsIs` / `Prefixed` は字面がそのまま）。
#[test]
fn the_lookup_tables_use_the_literals_aws_uses() {
    use iac_core::cfn::CfnValue;
    use iac_core::plan::variant_properties;

    // `(サービス, variant, プロパティ, AWS の字面)`——公式・CLI で確かめたもの
    let pinned = [
        // CLI 実測: `aws apigatewayv2 create-api --protocol-type` は `HTTP` / `WEBSOCKET`
        ("apigateway", "http", "ProtocolType", "HTTP"),
        ("apigateway", "websocket", "ProtocolType", "WEBSOCKET"),
        // AWS::DynamoDB::Table の `BillingMode`（docs/51 §4.1）
        ("dynamodb", "on-demand", "BillingMode", "PAY_PER_REQUEST"),
        ("dynamodb", "provisioned", "BillingMode", "PROVISIONED"),
    ];
    for (service, variant, property, literal) in pinned {
        let written = variant_properties(service, variant);
        let got = written
            .iter()
            .find(|(name, _)| *name == property)
            .unwrap_or_else(|| panic!("{service}/{variant}: {property} を書いていない"));
        assert_eq!(
            got.1,
            CfnValue::Str(literal.to_string()),
            "{service}/{variant}: AWS の字面と違う（実 AWS で通らない値を書く）"
        );
    }
}

/// 真偽値の variant は往復する（docs/57 §4.3）。
///
/// `FifoTopic` が最初の真偽値の variant 元。読みだけ直すと `true` が `"true"` に化ける
/// （元と違うテンプレートになる）ので、読みと書き戻しを対で確かめる。
#[test]
fn a_boolean_variant_source_reads_and_writes_back_as_a_boolean() {
    // --- 読み: 真偽値からバリアントが決まる ---
    let plan = plan_of(&[(
        "Topic1",
        "AWS::SNS::Topic",
        bag(&[("FifoTopic", CfnValue::Bool(true))]),
    )]);
    assert_eq!(
        placement_of(&plan, "Topic1"),
        Placement::Placeable {
            role: sim_core::Role::EventRouter,
            variant: "fifo".to_string(),
            origin: VariantOrigin::FromProperties(vec![PropertyOrigin::Written {
                property: "FifoTopic",
            }]),
        },
        "⚠️ **真偽値の `FifoTopic` を読めていない**"
    );
    // 文字列でも同じ答え——CFn は両方受ける
    let as_string = plan_of(&[(
        "Topic1",
        "AWS::SNS::Topic",
        bag(&[("FifoTopic", CfnValue::Str("true".into()))]),
    )]);
    assert!(matches!(
        placement_of(&as_string, "Topic1"),
        Placement::Placeable { variant, .. } if variant == "fifo"
    ));

    // --- 書き戻し: バリアントから真偽値が出る ---
    let written = iac_core::plan::variant_properties("sns", "fifo");
    assert_eq!(
        written,
        vec![("FifoTopic", CfnValue::Bool(true))],
        "⚠️ **`true` が文字列に化けている**（往復で元と違うテンプレートになる）"
    );
    assert_eq!(
        iac_core::plan::variant_properties("sns", "standard"),
        vec![("FifoTopic", CfnValue::Bool(false))]
    );
}

/// 台帳が `boolean` でない欄の真偽値は、いままでどおり「型が違う」——無条件に字面へ変えると、
/// 壊れたテンプレートの見分けが消える（`InstanceType: true` は「変な値」ではなく「型が違う」）。
#[test]
fn a_boolean_written_into_a_string_property_is_still_a_broken_template() {
    let plan = plan_of(&[(
        "Instance1",
        "AWS::EC2::Instance",
        bag(&[("InstanceType", CfnValue::Bool(true))]),
    )]);
    assert_eq!(
        placement_of(&plan, "Instance1"),
        Placement::Unplaced {
            reason: UnplacedReason::VariantNotScalar {
                property: "InstanceType"
            }
        },
        "⚠️ **直せるテンプレートの誤りが「未対応の値」に紛れている**"
    );
}
