//! アラームの状態変化を受ける規則（[docs/68](../../../docs/68-cloudwatch.md) §2 ① 論点3）。
//!
//! 受け手として認める条件は5つすべて（2026-09-08 利用者決定）:
//!
//! | 1 | `AWS::Events::Rule` であること |
//! |---|---|
//! | 2 | `EventPattern.source` に `aws.cloudwatch` |
//! | 3 | `EventPattern.detail-type` に `CloudWatch Alarm State Change` |
//! | 4 | `EventPattern.resources[*]` が対象 Alarm の `Arn` を参照している |
//! | 5 | `Targets` の少なくとも1つが Lambda へ解決する |
//!
//! 1つでも欠ければ経路にならないことを、1条件ずつ確かめる。ただし「欠けている＝異常」とは
//! 言わない（docs/68 §2 ⑦）——`resources` を省いた規則も有効な CFn で、このシムの対象外なだけ。

use std::collections::BTreeMap;

use iac_core::rule::{AlarmDelivery, alarm_deliveries};
use iac_core::{CfnValue, IaCProperties, IaCResource, LogicalId, PropertyBag};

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

fn strs(items: &[&str]) -> CfnValue {
    CfnValue::List(items.iter().map(|s| CfnValue::Str((*s).into())).collect())
}

/// `{"Fn::GetAtt": [to, "Arn"]}`
fn arn_of(to: &str) -> CfnValue {
    CfnValue::Expr(Box::new(iac_core::CfnExpr::GetAtt {
        logical_id: id(to),
        attribute: "Arn".into(),
    }))
}

/// アラーム → 規則 → 関数の最小構成。`pattern` と `targets` を差し替えて試す。
fn scene(pattern: CfnValue, targets: CfnValue) -> IaCProperties {
    let mut props = IaCProperties::new();
    props
        .insert(id("HighErrors"), r("AWS::CloudWatch::Alarm", bag(&[])))
        .unwrap();
    props
        .insert(id("Responder"), r("AWS::Lambda::Function", bag(&[])))
        .unwrap();
    props
        .insert(
            id("OnAlarm"),
            r(
                "AWS::Events::Rule",
                bag(&[("EventPattern", pattern), ("Targets", targets)]),
            ),
        )
        .unwrap();
    props
}

/// 5条件をすべて満たす形。
fn good_pattern() -> CfnValue {
    CfnValue::Map(BTreeMap::from([
        ("source".into(), strs(&["aws.cloudwatch"])),
        (
            "detail-type".into(),
            strs(&["CloudWatch Alarm State Change"]),
        ),
        (
            "resources".into(),
            CfnValue::List(vec![arn_of("HighErrors")]),
        ),
    ]))
}

fn good_targets() -> CfnValue {
    CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
        ("Id".into(), CfnValue::Str("responder".into())),
        ("Arn".into(), arn_of("Responder")),
    ]))])
}

fn found(props: &IaCProperties) -> Vec<AlarmDelivery> {
    alarm_deliveries(props, &id("HighErrors"))
}

/// 5条件が揃えば経路が1本出る（対照。これが通らないと、以下の「欠けると出ない」は全部空振り）。
#[test]
fn all_five_conditions_make_one_path() {
    let props = scene(good_pattern(), good_targets());
    assert_eq!(
        found(&props),
        vec![AlarmDelivery {
            rule: id("OnAlarm"),
            target: id("Responder"),
        }]
    );
}

/// 条件2 が欠ける——`source` が違う。
#[test]
fn a_different_source_is_not_a_path() {
    let mut p = BTreeMap::from([
        ("source".into(), strs(&["aws.s3"])),
        (
            "detail-type".into(),
            strs(&["CloudWatch Alarm State Change"]),
        ),
        (
            "resources".into(),
            CfnValue::List(vec![arn_of("HighErrors")]),
        ),
    ]);
    p.insert(
        "detail-type".into(),
        strs(&["CloudWatch Alarm State Change"]),
    );
    assert!(found(&scene(CfnValue::Map(p), good_targets())).is_empty());
}

/// 条件3 が欠ける——`detail-type` が違う。
#[test]
fn a_different_detail_type_is_not_a_path() {
    let p = BTreeMap::from([
        ("source".into(), strs(&["aws.cloudwatch"])),
        (
            "detail-type".into(),
            strs(&["CloudWatch Alarm Configuration Change"]),
        ),
        (
            "resources".into(),
            CfnValue::List(vec![arn_of("HighErrors")]),
        ),
    ]);
    assert!(found(&scene(CfnValue::Map(p), good_targets())).is_empty());
}

/// 条件4 が欠ける——`resources` を省いて全アラームを受ける形。
///
/// 有効な CFn（実物では全アラームが届く）なので「受け手なし」ではなく「対象外の経路」
/// （docs/68 §2 ⑦）。経路として数えないのがここの契約で、言い方は診断が決める。
#[test]
fn omitting_resources_is_valid_but_out_of_scope() {
    let p = BTreeMap::from([
        ("source".into(), strs(&["aws.cloudwatch"])),
        (
            "detail-type".into(),
            strs(&["CloudWatch Alarm State Change"]),
        ),
    ]);
    assert!(found(&scene(CfnValue::Map(p), good_targets())).is_empty());
}

/// 条件4 が別のアラームを指している——このアラームの経路ではない。
#[test]
fn watching_another_alarm_is_not_this_alarms_path() {
    let mut props = scene(good_pattern(), good_targets());
    props
        .insert(id("OtherAlarm"), r("AWS::CloudWatch::Alarm", bag(&[])))
        .unwrap();
    assert_eq!(found(&props).len(), 1, "前提: 元の経路は残っている");
    assert!(
        alarm_deliveries(&props, &id("OtherAlarm")).is_empty(),
        "⛔ **別のアラームの経路として数えた**"
    );
}

/// 条件5 が欠ける——`Targets` が Lambda 以外（SQS）を指している。
#[test]
fn a_non_lambda_target_is_not_a_path() {
    let mut props = scene(
        good_pattern(),
        CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
            ("Id".into(), CfnValue::Str("q".into())),
            ("Arn".into(), arn_of("Backlog")),
        ]))]),
    );
    props
        .insert(id("Backlog"), r("AWS::SQS::Queue", bag(&[])))
        .unwrap();
    assert!(
        found(&props).is_empty(),
        "⛔ **SQS 宛てを経路に数えた**——**①の定義は Lambda である**"
    );
}

/// 条件5 が空——`Targets` が1つも無い。
#[test]
fn a_rule_with_no_targets_is_not_a_path() {
    assert!(found(&scene(good_pattern(), CfnValue::List(vec![]))).is_empty());
}

/// `Targets` が2つあれば2本——規則は在るものへ全部配る。
#[test]
fn two_targets_make_two_paths() {
    let mut props = scene(
        good_pattern(),
        CfnValue::List(vec![
            CfnValue::Map(BTreeMap::from([
                ("Id".into(), CfnValue::Str("a".into())),
                ("Arn".into(), arn_of("Responder")),
            ])),
            CfnValue::Map(BTreeMap::from([
                ("Id".into(), CfnValue::Str("b".into())),
                ("Arn".into(), arn_of("Auditor")),
            ])),
        ]),
    );
    props
        .insert(id("Auditor"), r("AWS::Lambda::Function", bag(&[])))
        .unwrap();
    assert_eq!(found(&props).len(), 2, "{:?}", found(&props));
}

/// 表示用の要約を判定に流用していない（docs/68 §2 ① 論点3）。
///
/// `summarize_pattern` は値を先頭3つまでしか持たないので、4つ目に `aws.cloudwatch` を置いた
/// 規則で要約と判定が食い違う。流用すると、この規則を「違う」と言ってしまう。
#[test]
fn the_fourth_source_value_still_counts() {
    let p = BTreeMap::from([
        (
            "source".into(),
            strs(&["aws.s3", "aws.ec2", "aws.rds", "aws.cloudwatch"]),
        ),
        (
            "detail-type".into(),
            strs(&["CloudWatch Alarm State Change"]),
        ),
        (
            "resources".into(),
            CfnValue::List(vec![arn_of("HighErrors")]),
        ),
    ]);
    let props = scene(CfnValue::Map(p.clone()), good_targets());
    assert_eq!(
        found(&props).len(),
        1,
        "⛔ **4つ目の `source` を読み落とした**——**要約を判定に流用している**"
    );

    // 要約のほうは実際に落としていることも見せる（流用が危ない根拠）
    let summary = iac_core::rule::summarize_pattern(&CfnValue::Map(p));
    if let iac_core::rule::PatternSummary::Read { sources, .. } = summary {
        assert!(
            !sources.contains(&"aws.cloudwatch".to_string()),
            "前提: 要約は先頭3つしか持たない（{sources:?}）"
        );
    } else {
        panic!("要約が読めること");
    }
}

/// 規則でないものは経路にならない（条件1）。
#[test]
fn a_topic_is_not_a_rule() {
    let mut props = IaCProperties::new();
    props
        .insert(id("HighErrors"), r("AWS::CloudWatch::Alarm", bag(&[])))
        .unwrap();
    props
        .insert(
            id("OnAlarm"),
            r(
                "AWS::SNS::Topic",
                bag(&[
                    ("EventPattern", good_pattern()),
                    ("Targets", good_targets()),
                ]),
            ),
        )
        .unwrap();
    assert!(found(&props).is_empty());
}

// =============================================================================
// 見張るものの問題（docs/68 §2 ⑦）
// =============================================================================

use iac_core::rule::{AlarmProblem, alarm_problems};

fn problems(props: &IaCProperties) -> Vec<AlarmProblem> {
    alarm_problems(props, &id("HighErrors"))
}

/// 5条件が揃っていれば、問題は1つも無い（対照）。
#[test]
fn a_delivered_alarm_has_no_problem() {
    assert!(problems(&scene(good_pattern(), good_targets())).is_empty());
}

/// 受け手が本当に無い——規則が1本も無い。
#[test]
fn an_alarm_with_no_rule_is_not_delivered() {
    let mut props = IaCProperties::new();
    props
        .insert(id("HighErrors"), r("AWS::CloudWatch::Alarm", bag(&[])))
        .unwrap();
    assert_eq!(problems(&props), vec![AlarmProblem::NoDeliveringRule]);
    assert_eq!(
        AlarmProblem::NoDeliveringRule.note(),
        "このAlarmの状態変更をLambdaへ届けるEventBridgeルールがありません"
    );
}

/// `AlarmActions` は「有効だが対象外」——「受け手なし」と一緒にしない。
///
/// 2つ同時に立つのが正しい——EventBridge 規則は無く（受け手なし）、直接経路は在る（対象外）。
#[test]
fn direct_alarm_actions_are_valid_but_out_of_scope() {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("HighErrors"),
            r(
                "AWS::CloudWatch::Alarm",
                bag(&[("AlarmActions", CfnValue::List(vec![arn_of("Responder")]))]),
            ),
        )
        .unwrap();
    props
        .insert(id("Responder"), r("AWS::Lambda::Function", bag(&[])))
        .unwrap();
    assert_eq!(
        problems(&props),
        vec![AlarmProblem::NoDeliveringRule, AlarmProblem::OutOfScopePath],
        "直接経路を書いてあるのに、どちらか片方しか言っていない"
    );
    assert_eq!(
        AlarmProblem::OutOfScopePath.note(),
        "この設定は保持されますが、現在のシミュレーションには反映されません"
    );
}

/// `resources` を省いた規則も「有効だが対象外」（docs/68 §2 ⑦）。
#[test]
fn a_catch_all_rule_is_valid_but_out_of_scope() {
    let p = BTreeMap::from([
        ("source".into(), strs(&["aws.cloudwatch"])),
        (
            "detail-type".into(),
            strs(&["CloudWatch Alarm State Change"]),
        ),
    ]);
    let props = scene(CfnValue::Map(p), good_targets());
    assert!(
        problems(&props).contains(&AlarmProblem::OutOfScopePath),
        "全アラームを受ける規則を「対象外」と言っていない: {:?}",
        problems(&props)
    );
}

/// 空の `AlarmActions` は対象外の経路ではない——何も書いていないのと同じ。
#[test]
fn an_empty_action_list_is_not_a_path() {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("HighErrors"),
            r(
                "AWS::CloudWatch::Alarm",
                bag(&[("AlarmActions", CfnValue::List(vec![]))]),
            ),
        )
        .unwrap();
    assert_eq!(
        problems(&props),
        vec![AlarmProblem::NoDeliveringRule],
        "空の欄を「対象外の経路が在る」と言った"
    );
}

/// アラームでないものには何も言わない。
#[test]
fn a_non_alarm_has_no_alarm_problems() {
    let mut props = IaCProperties::new();
    props
        .insert(id("HighErrors"), r("AWS::SQS::Queue", bag(&[])))
        .unwrap();
    assert!(problems(&props).is_empty());
}
