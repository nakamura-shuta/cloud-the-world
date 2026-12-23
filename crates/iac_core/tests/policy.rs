//! ポリシー本文の1行要約（docs/55 §7）。
//!
//! 見るのは2つ——読めたときに正しく数えることと、読めなかったときに 0 と数えないこと。

use iac_core::cfn::CfnValue;
use iac_core::policy::{PolicySummary, summarize};

// JSON からの変換は `game_app::iac::import` に在り `iac_core` からは呼べないので、値を組み立てて
// 書く（そのぶん、どの形を試しているかが読める）。
fn s(x: &str) -> CfnValue {
    CfnValue::Str(x.into())
}
fn l(items: Vec<CfnValue>) -> CfnValue {
    CfnValue::List(items)
}
fn m(pairs: &[(&str, CfnValue)]) -> CfnValue {
    CfnValue::Map(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    )
}
fn statements(items: Vec<CfnValue>) -> CfnValue {
    m(&[("Version", s("2012-10-17")), ("Statement", l(items))])
}

#[test]
fn a_trust_policy_reads_as_one_statement() {
    let v = statements(vec![m(&[
        ("Effect", s("Allow")),
        ("Principal", m(&[("Service", s("lambda.amazonaws.com"))])),
        ("Action", s("sts:AssumeRole")),
    ])]);
    assert_eq!(
        summarize(&v),
        PolicySummary::Read {
            statements: 1,
            allow: 1,
            deny: 0,
            actions: vec!["sts:AssumeRole".into()],
            has_negation: false,
        }
    );
    assert_eq!(summarize(&v).line(), "※ 1文・許可1・拒否0・sts:AssumeRole");
}

/// `Statement` は単一オブジェクトでもよい（IAM の文法）。
#[test]
fn a_single_statement_object_is_read_too() {
    let v = m(&[(
        "Statement",
        m(&[("Effect", s("Deny")), ("Action", l(vec![s("s3:*")]))]),
    )]);
    match summarize(&v) {
        PolicySummary::Read {
            statements,
            allow,
            deny,
            ..
        } => {
            assert_eq!((statements, allow, deny), (1, 0, 1));
        }
        other => panic!("配列でない `Statement` を読めていない: {other:?}"),
    }
}

/// `Action` が重複しても1度しか出さない（行が伸びる）。多すぎるときは先頭のいくつかだけ。
#[test]
fn the_actions_are_deduplicated_and_capped() {
    let v = statements(vec![
        m(&[
            ("Effect", s("Allow")),
            (
                "Action",
                l(vec![
                    s("s3:GetObject"),
                    s("s3:GetObject"),
                    s("s3:PutObject"),
                ]),
            ),
        ]),
        m(&[
            ("Effect", s("Allow")),
            (
                "Action",
                l(vec![
                    s("s3:DeleteObject"),
                    s("logs:PutLogEvents"),
                    s("kms:Decrypt"),
                ]),
            ),
        ]),
    ]);
    match summarize(&v) {
        PolicySummary::Read { actions, .. } => {
            assert_eq!(actions.len(), 3, "出す数を絞れていない: {actions:?}");
            assert_eq!(
                actions,
                vec!["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]
            );
        }
        other => panic!("読めていない: {other:?}"),
    }
}

/// 裏返しの形が在ることは言う——数だけ読むと意味が逆に取れる。
#[test]
fn a_negated_statement_is_called_out() {
    let v = statements(vec![m(&[
        ("Effect", s("Deny")),
        ("NotAction", l(vec![s("s3:GetObject")])),
    ])]);
    match summarize(&v) {
        PolicySummary::Read { has_negation, .. } => assert!(has_negation),
        other => panic!("読めていない: {other:?}"),
    }
    assert!(summarize(&v).line().contains("NotAction"));
}

/// 読めなかったときに 0 と数えない（docs/55 §7・この段のいちばんの要点）。
#[test]
fn an_unreadable_policy_says_so_instead_of_guessing() {
    // `Statement` が無い
    assert_eq!(
        summarize(&m(&[("Version", s("2012-10-17"))])),
        PolicySummary::Unreadable
    );
    // `Effect` が知らない字
    assert_eq!(
        summarize(&statements(vec![m(&[
            ("Effect", s("Maybe")),
            ("Action", s("s3:*"))
        ])])),
        PolicySummary::Unreadable
    );
    // 1文でも読めなければ全体を読めなかったことにする
    assert_eq!(
        summarize(&statements(vec![
            m(&[("Effect", s("Allow")), ("Action", s("s3:*"))]),
            m(&[("Action", s("s3:*"))]),
        ])),
        PolicySummary::Unreadable
    );
    // 式が混ざっていたら読まない（`Ref` は解決しないと決めてある）
    assert_eq!(
        summarize(&statements(vec![m(&[
            ("Effect", s("Allow")),
            (
                "Action",
                l(vec![CfnValue::reference("ActionParam").expect("組める")])
            ),
        ])])),
        PolicySummary::Unreadable
    );
    // 文字列で埋め込まれた形
    assert_eq!(
        summarize(&CfnValue::Str("{...}".into())),
        PolicySummary::Unreadable
    );
    // 「0件」と言わない
    let line = PolicySummary::Unreadable.line();
    assert!(
        line.contains("読めませんでした"),
        "読めなかったと言っていない: {line}"
    );
    assert!(!line.contains('0'), "0 と数えている: {line}");
}

/// どの行がポリシー本文かは、台帳の型からは引けない（`object|string`）。
#[test]
fn the_policy_rows_are_named_explicitly() {
    for name in ["PolicyDocument", "AssumeRolePolicyDocument"] {
        assert!(iac_core::policy::is_policy_document(name), "{name}");
    }
    for name in ["Role", "Policies", "ManagedPolicyArns", "Tags"] {
        assert!(!iac_core::policy::is_policy_document(name), "{name}");
    }
}

/// 名前が台帳と食い違っていたら、要約は永遠に出ない。`is_policy_document` は文字列で
/// 照合するので、台帳の側から「ポリシー本文らしい行」を数えて突き合わせる。
#[test]
fn every_policy_row_in_the_ledger_is_recognised() {
    use iac_core::ledger;
    let mut seen = 0;
    for def in ledger::all() {
        // IAM の型に在る「…PolicyDocument」を全部拾う
        if def.service == "iam" && def.name.ends_with("PolicyDocument") {
            assert!(
                iac_core::policy::is_policy_document(def.name),
                "{}.{} がポリシー本文として認識されない（要約が出ない）",
                def.cfn_type,
                def.name
            );
            seen += 1;
        }
    }
    // 0件なら何も見ていない——`Role.AssumeRolePolicyDocument` / `ManagedPolicy.PolicyDocument` /
    // `Policy.PolicyDocument` の3件が在るはず
    assert_eq!(seen, 3, "台帳のポリシー本文の数が変わった");
}
