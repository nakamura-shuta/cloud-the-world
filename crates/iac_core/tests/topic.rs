//! 配るトピックを正本から読む（docs/57 §6・§4.4）。

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::topic::{
    FilterSummary, Reach, TopicProblem, subscriptions_of, summarize_filter, topic_problems,
};
use iac_core::{IaCProperties, IaCResource};
use std::collections::BTreeMap;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).expect("論理ID")
}

fn bag(items: &[(&str, CfnValue)]) -> PropertyBag {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn props_of(items: Vec<(LogicalId, IaCResource)>) -> IaCProperties {
    let mut p = IaCProperties::new();
    for (k, v) in items {
        p.insert(k, v).expect("論理IDは重複しない");
    }
    p
}

fn topic(items: &[(&str, CfnValue)]) -> IaCResource {
    IaCResource::with_properties("AWS::SNS::Topic", bag(items))
}

fn sub(topic_id: &str, protocol: &str, endpoint: CfnValue) -> IaCResource {
    IaCResource::with_properties(
        "AWS::SNS::Subscription",
        bag(&[
            ("TopicArn", CfnValue::reference(topic_id).expect("論理ID")),
            ("Protocol", CfnValue::Str(protocol.into())),
            ("Endpoint", endpoint),
        ]),
    )
}

/// 盤面の外を指す購読（生の文字列——別スタックの ARN・メール）。
fn inline(protocol: &str, endpoint: &str) -> CfnValue {
    CfnValue::Map(BTreeMap::from([
        ("Protocol".to_string(), CfnValue::Str(protocol.into())),
        ("Endpoint".to_string(), CfnValue::Str(endpoint.into())),
    ]))
}

/// 盤面のリソースを指す購読（参照）。
///
/// `inline` と分けてある——`Protocol: sqs` でも、生の ARN なら盤面には届かない
/// （文字列で書いていた頃は、試験が「届く」と誤って読めていた）。
fn inline_to(protocol: &str, logical: &str) -> CfnValue {
    CfnValue::Map(BTreeMap::from([
        ("Protocol".to_string(), CfnValue::Str(protocol.into())),
        (
            "Endpoint".to_string(),
            CfnValue::Expr(Box::new(iac_core::cfn::CfnExpr::GetAtt {
                logical_id: id(logical),
                attribute: "Arn".to_string(),
            })),
        ),
    ]))
}

fn queue() -> IaCResource {
    IaCResource::with_properties("AWS::SQS::Queue", bag(&[]))
}

/// 書き方2通りの購読を両方集める（docs/57 §4.1）——片方だけ読むと
/// 「繋がっているのに線が出ない」。
#[test]
fn both_ways_of_writing_a_subscription_are_counted() {
    let p = props_of(vec![
        (
            id("Topic1"),
            topic(&[(
                "Subscription",
                CfnValue::List(vec![inline("email", "a@example.com")]),
            )]),
        ),
        (
            id("Sub1"),
            sub("Topic1", "sqs", CfnValue::Str("arn:aws:sqs:...".into())),
        ),
    ]);
    let subs = subscriptions_of(&p, &id("Topic1"));
    assert_eq!(subs.len(), 2, "⚠️ **片方の書き方しか読んでいない**");
    assert_eq!(
        subs.iter()
            .filter_map(|s| s.protocol.clone())
            .collect::<Vec<_>>(),
        vec!["email".to_string(), "sqs".to_string()]
    );
}

/// 別のトピックの購読は数えない——指し先で絞る。
#[test]
fn a_subscription_pointing_at_another_topic_is_not_counted() {
    let p = props_of(vec![
        (id("Topic1"), topic(&[])),
        (id("Topic2"), topic(&[])),
        (
            id("Sub1"),
            sub("Topic2", "sqs", CfnValue::Str("arn".into())),
        ),
    ]);
    assert!(
        subscriptions_of(&p, &id("Topic1")).is_empty(),
        "⚠️ **他のトピックの購読を数えている**"
    );
    assert_eq!(subscriptions_of(&p, &id("Topic2")).len(), 1);
}

/// 建てただけのトピック（docs/57 §6）——必須が1つも無いので正当に書ける。
#[test]
fn a_topic_with_no_subscription_says_it_delivers_to_nothing() {
    let p = props_of(vec![(id("Topic1"), topic(&[]))]);
    assert_eq!(
        topic_problems(&p, &id("Topic1")),
        vec![TopicProblem::DeliversToNothing]
    );
}

/// 盤面の外だけへ配るトピック——誤りではないが、線が1本も出ない。
#[test]
fn a_topic_that_only_delivers_off_the_board_says_so() {
    let p = props_of(vec![(
        id("Topic1"),
        topic(&[(
            "Subscription",
            CfnValue::List(vec![inline("email", "a@example.com")]),
        )]),
    )]);
    assert_eq!(
        topic_problems(&p, &id("Topic1")),
        vec![TopicProblem::OnlyOffBoard]
    );
    // 1件でも盤面へ届きうるなら言わない（線が出るので黙っていて分かる）
    let mixed = props_of(vec![
        (
            id("Topic1"),
            topic(&[(
                "Subscription",
                CfnValue::List(vec![
                    inline("email", "a@example.com"),
                    inline_to("sqs", "Q1"),
                ]),
            )]),
        ),
        (id("Q1"), queue()),
    ]);
    assert!(
        topic_problems(&mixed, &id("Topic1")).is_empty(),
        "⚠️ **盤面へ届く購読が在るのに「外だけ」と言っている**"
    );
}

/// `Protocol` が読めないものを「盤面の外」と言わない（docs/17 §5）。
#[test]
fn an_unreadable_protocol_is_not_called_off_the_board() {
    let p = props_of(vec![(
        id("Topic1"),
        topic(&[(
            "Subscription",
            CfnValue::List(vec![CfnValue::Map(BTreeMap::from([
                (
                    "Protocol".to_string(),
                    CfnValue::reference("ProtocolParam").expect("名前"),
                ),
                ("Endpoint".to_string(), CfnValue::Str("x".into())),
            ]))]),
        )]),
    )]);
    assert!(
        topic_problems(&p, &id("Topic1")).is_empty(),
        "⚠️ **読めない値を「外だけ」と決めつけている**"
    );
}

/// FIFO の名前は `.fifo` で終わる（公式の要件・docs/57 §6）。
#[test]
fn a_fifo_topic_whose_name_lacks_the_suffix_is_reported() {
    let with = |name: &str| {
        props_of(vec![
            (
                id("Topic1"),
                topic(&[
                    ("FifoTopic", CfnValue::Bool(true)),
                    ("TopicName", CfnValue::Str(name.into())),
                    ("Subscription", CfnValue::List(vec![inline_to("sqs", "Q1")])),
                ]),
            ),
            (id("Q1"), queue()),
        ])
    };
    assert_eq!(
        topic_problems(&with("orders"), &id("Topic1")),
        vec![TopicProblem::FifoNameMissingSuffix]
    );
    assert!(
        topic_problems(&with("orders.fifo"), &id("Topic1")).is_empty(),
        "⚠️ **正しい名前を咎めている**"
    );
    // 書かれていなければ言わない——省略すれば CFn が論理IDから作る
    let unnamed = props_of(vec![
        (
            id("Topic1"),
            topic(&[
                ("FifoTopic", CfnValue::Bool(true)),
                ("Subscription", CfnValue::List(vec![inline_to("sqs", "Q1")])),
            ]),
        ),
        (id("Q1"), queue()),
    ]);
    assert!(
        topic_problems(&unnamed, &id("Topic1")).is_empty(),
        "⚠️ **書いていないことを咎めている**"
    );
}

/// FIFO は SQS へしか配れない（公式・docs/57 §4.3）——CFn のスキーマでは表せない制約なので
/// 書けてしまう。
#[test]
fn a_fifo_topic_delivering_to_a_function_is_reported() {
    let with_fifo = |fifo: bool| {
        let mut items = vec![(
            "Subscription",
            CfnValue::List(vec![inline_to("lambda", "Fn1")]),
        )];
        if fifo {
            items.insert(0, ("FifoTopic", CfnValue::Bool(true)));
        }
        props_of(vec![
            (id("Topic1"), topic(&items)),
            (
                id("Fn1"),
                IaCResource::with_properties("AWS::Lambda::Function", bag(&[])),
            ),
        ])
    };
    assert_eq!(
        topic_problems(&with_fifo(true), &id("Topic1")),
        vec![TopicProblem::FifoDeliversOffQueue {
            protocol: "lambda".to_string()
        }]
    );
    // 標準トピックなら言わない（制約は FIFO だけのもの）
    assert!(topic_problems(&with_fifo(false), &id("Topic1")).is_empty());
}

/// `AWS::SNS::Topic` 以外は空（`rule_problems` と同じ規律）。
#[test]
fn nothing_is_said_about_a_resource_that_is_not_a_topic() {
    let p = props_of(vec![(
        id("Q1"),
        IaCResource::with_properties("AWS::SQS::Queue", bag(&[])),
    )]);
    assert!(topic_problems(&p, &id("Q1")).is_empty());
}

// --- `FilterPolicy` の要約（docs/57 §4.4）---

#[test]
fn a_filter_policy_is_summarised_by_its_attribute_names() {
    let v = CfnValue::Map(BTreeMap::from([
        (
            "store".to_string(),
            CfnValue::List(vec![CfnValue::Str("example".into())]),
        ),
        (
            "event".to_string(),
            CfnValue::List(vec![CfnValue::Str("order_placed".into())]),
        ),
    ]));
    // 昇順——書いた順は保持しない（要約は並べ替えてよい）
    assert_eq!(
        summarize_filter(Some(&v)),
        FilterSummary::Read {
            attributes: vec!["event".to_string(), "store".to_string()]
        }
    );
    let line = summarize_filter(Some(&v)).line();
    assert!(line.contains("event / store"), "{line}");
    // 絞り込みを見ていないことまで言う（docs/57 §4.4 の近似）
    assert!(line.contains("絞り込み"), "{line}");
}

/// 空の `{}` は「何も絞らない」ではない——公式では何も合致しない。
#[test]
fn an_empty_filter_policy_is_not_the_same_as_no_filter() {
    let empty = summarize_filter(Some(&CfnValue::Map(BTreeMap::new())));
    let none = summarize_filter(None);
    assert_ne!(empty.line(), none.line(), "⚠️ **同じ字で出している**");
    assert!(empty.line().contains("配られません"), "{}", empty.line());
    assert!(none.line().contains("全部"), "{}", none.line());
}

/// 文字列の JSON は parse せず、読めないと言う（docs/17 §5）。
#[test]
fn a_filter_policy_written_as_a_string_is_not_parsed() {
    assert_eq!(
        summarize_filter(Some(&CfnValue::Str(r#"{"a":["b"]}"#.into()))),
        FilterSummary::Unreadable
    );
}

/// `Protocol` が盤面の型でも、宛先が生の ARN なら「盤面の外」。
///
/// `Protocol` だけで判定すると、別スタックのキューを購読している構成が、線が出ないのに
/// 「正常」に見える。
#[test]
fn a_subscription_to_a_raw_arn_is_off_the_board_even_with_a_board_protocol() {
    let raw = props_of(vec![(
        id("Topic1"),
        topic(&[(
            "Subscription",
            CfnValue::List(vec![inline("sqs", "arn:aws:sqs:ap-northeast-1:1:other")]),
        )]),
    )]);
    assert_eq!(
        subscriptions_of(&raw, &id("Topic1"))[0].reach,
        Reach::OffTheBoard
    );
    assert_eq!(
        topic_problems(&raw, &id("Topic1")),
        vec![TopicProblem::OnlyOffBoard],
        "⚠️ **線が出ないのに何も言っていない**"
    );
    // 同じ `Protocol` でも、盤面のリソースを指していれば届く（対にする）
    let on_board = props_of(vec![
        (
            id("Topic1"),
            topic(&[("Subscription", CfnValue::List(vec![inline_to("sqs", "Q1")]))]),
        ),
        (id("Q1"), queue()),
    ]);
    assert_eq!(
        subscriptions_of(&on_board, &id("Topic1"))[0].reach,
        Reach::OnTheBoard
    );
    assert!(topic_problems(&on_board, &id("Topic1")).is_empty());
}

/// 正本に居ない論理IDを指す参照も「盤面の外」——別スタックの出力。
#[test]
fn a_subscription_pointing_at_something_not_in_the_template_is_off_the_board() {
    let p = props_of(vec![(
        id("Topic1"),
        topic(&[(
            "Subscription",
            // `Q1` はこのテンプレートに居ない
            CfnValue::List(vec![inline_to("sqs", "Q1")]),
        )]),
    )]);
    assert_eq!(
        subscriptions_of(&p, &id("Topic1"))[0].reach,
        Reach::OffTheBoard
    );
}

/// 「外だ」と「決められない」を混ぜない（docs/17 §5）——決められない購読が1つでも在れば
/// `OnlyOffBoard` と言わない（参照で渡している構成に嘘を言う）。
#[test]
fn an_undetermined_subscription_keeps_the_topic_from_being_called_off_board() {
    let unreadable_protocol = CfnValue::Map(BTreeMap::from([
        (
            "Protocol".to_string(),
            CfnValue::reference("ProtocolParam").expect("名前"),
        ),
        ("Endpoint".to_string(), CfnValue::Str("x".into())),
    ]));
    let p = props_of(vec![(
        id("Topic1"),
        topic(&[(
            "Subscription",
            CfnValue::List(vec![inline("email", "a@example.com"), unreadable_protocol]),
        )]),
    )]);
    let reaches: Vec<Reach> = subscriptions_of(&p, &id("Topic1"))
        .iter()
        .map(|s| s.reach)
        .collect();
    assert_eq!(reaches, vec![Reach::OffTheBoard, Reach::Undetermined]);
    assert!(
        topic_problems(&p, &id("Topic1")).is_empty(),
        "⚠️ **決められない購読が在るのに「外だけ」と言い切っている**"
    );
}

/// `Endpoint` が書かれていなければ決められない——「外だ」と言わない。
#[test]
fn a_subscription_without_an_endpoint_is_undetermined() {
    let p = props_of(vec![(
        id("Topic1"),
        topic(&[(
            "Subscription",
            CfnValue::List(vec![CfnValue::Map(BTreeMap::from([(
                "Protocol".to_string(),
                CfnValue::Str("sqs".into()),
            )]))]),
        )]),
    )]);
    assert_eq!(
        subscriptions_of(&p, &id("Topic1"))[0].reach,
        Reach::Undetermined
    );
}

/// 空のフィルタは、実物と予測の両方を言う——シムは `FilterPolicy` を評価しないので、
/// 予測では流れる。「何も配られません」だけだと右パネルの挙動と矛盾する。
#[test]
fn an_empty_filter_policy_says_both_what_aws_does_and_what_the_sim_does() {
    let line = summarize_filter(Some(&CfnValue::Map(BTreeMap::new()))).line();
    assert!(
        line.contains("実物では"),
        "⚠️ **実物の挙動が出ていない**: {line}"
    );
    assert!(
        line.contains("予測では"),
        "⚠️ **予測が絞り込みを見ていないことが出ていない**: {line}"
    );
    // 書かれていないときと同じ字にはしない（意味が違う）
    assert_ne!(line, summarize_filter(None).line());
    // 中身が在るときも「予測では見ていない」と言う（近似であることを隠さない）
    let with = summarize_filter(Some(&CfnValue::Map(BTreeMap::from([(
        "store".to_string(),
        CfnValue::List(vec![CfnValue::Str("tokyo".into())]),
    )]))))
    .line();
    assert!(with.contains("予測では"), "{with}");
}
