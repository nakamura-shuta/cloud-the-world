//! スケジュール式を読む（docs/56 §5）。
//!
//! 固定するのは4つ:
//!
//! 1. `rate(...)` は rps へ導く——手入力させない（式が正本）
//! 2. `cron(...)` は 0 にせず「読めません」と言う（0 は「動かない」という嘘）
//! 3. 単数・複数の不一致を通さない——公式が名指しで禁じているのに CFn では書ける
//! 4. 壊れた式は理由つきで返す——黙って既定へ倒れない

use iac_core::rule::{MalformedSchedule, RateUnit, Schedule, parse_schedule};

#[test]
fn a_rate_expression_becomes_a_rate_per_second() {
    assert_eq!(
        parse_schedule("rate(1 minute)"),
        Schedule::Rate {
            value: 1,
            unit: RateUnit::Minute
        }
    );
    // 1分に1回 = 1/60 rps（docs/56 §5）
    assert_eq!(parse_schedule("rate(1 minute)").rps(), Some(1.0 / 60.0));
    assert_eq!(parse_schedule("rate(5 minutes)").rps(), Some(1.0 / 300.0));
    assert_eq!(parse_schedule("rate(1 hour)").rps(), Some(1.0 / 3600.0));
    assert_eq!(parse_schedule("rate(1 day)").rps(), Some(1.0 / 86400.0));
}

/// `cron` を 0 にしない（docs/56 §5）——「動かない」という嘘になる。
#[test]
fn a_cron_expression_is_unreadable_not_zero() {
    let s = parse_schedule("cron(0 12 * * ? *)");
    assert_eq!(s, Schedule::Cron);
    assert_eq!(s.rps(), None, "⚠️ **0 rps にしている**");
    assert!(
        s.note().contains("読めません"),
        "⚠️ **「動きません」と言っている**: {}",
        s.note()
    );
}

/// 公式が名指しで禁じている形——`rate(1 hours)` と `rate(5 hour)`。
///
/// CFn のスキーマでは表せないので書けてしまう。緩めると、AWS が受け付けない式を
/// 「動く」と言うことになる。
#[test]
fn the_singular_and_plural_must_match_the_value() {
    for bad in ["rate(1 hours)", "rate(5 hour)", "rate(2 minute)"] {
        assert_eq!(
            parse_schedule(bad),
            Schedule::Malformed(MalformedSchedule::RatePluralMismatch),
            "⚠️ **{bad} を通している**"
        );
    }
    for good in ["rate(1 hour)", "rate(5 hours)", "rate(2 minutes)"] {
        assert!(
            parse_schedule(good).rps().is_some(),
            "⚠️ **{good} を弾いている**"
        );
    }
}

#[test]
fn a_broken_expression_says_why() {
    let cases = [
        ("every 5 minutes", MalformedSchedule::NotAnExpression),
        ("rate(5)", MalformedSchedule::RateNotTwoFields),
        ("rate(5 minutes extra)", MalformedSchedule::RateNotTwoFields),
        ("rate(0 minutes)", MalformedSchedule::RateValueNotPositive),
        ("rate(-1 minutes)", MalformedSchedule::RateValueNotPositive),
        ("rate(1.5 minutes)", MalformedSchedule::RateValueNotPositive),
        ("rate(5 weeks)", MalformedSchedule::RateUnknownUnit),
        ("cron(0 12 * * ?)", MalformedSchedule::CronNotSixFields),
    ];
    for (expr, why) in cases {
        assert_eq!(
            parse_schedule(expr),
            Schedule::Malformed(why),
            "⚠️ **{expr} の読み方が違う**"
        );
        // 理由が空文字でない——画面に出す1行が無いと「壊れている」しか言えない
        assert!(!why.note().is_empty());
    }
}

/// 前後の空白は落とすが、それ以上は直さない——AWS も受けない書き方を通さない。
#[test]
fn only_the_outer_whitespace_is_forgiven() {
    assert!(parse_schedule("  rate(1 minute)  ").rps().is_some());
    assert_eq!(
        parse_schedule("Rate(1 minute)"),
        Schedule::Malformed(MalformedSchedule::NotAnExpression),
        "⚠️ **大文字を通している**"
    );
}

/// 1回ぶんの note が全部の道で出る——壊れた式だけ黙る、が起きない。
#[test]
fn every_outcome_has_a_line_to_show() {
    for expr in [
        "rate(1 minute)",
        "cron(0 12 * * ? *)",
        "rate(1 hours)",
        "nonsense",
    ] {
        let note = parse_schedule(expr).note();
        assert!(!note.is_empty(), "{expr} の文言が無い");
    }
}

// =============================================================================
// 何も起きない規則（docs/56 §6）
// =============================================================================

use iac_core::rule::{PatternSummary, RouterEntry, RuleProblem, rule_problems, summarize_pattern};
use iac_core::{CfnValue, IaCResource, PropertyBag};

fn bag(items: &[(&str, CfnValue)]) -> PropertyBag {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn rule(items: &[(&str, CfnValue)]) -> IaCResource {
    IaCResource::with_properties("AWS::Events::Rule", bag(items))
}

fn target(logical: &str) -> CfnValue {
    CfnValue::Map(std::collections::BTreeMap::from([
        ("Id".to_string(), CfnValue::Str("t1".into())),
        (
            "Arn".to_string(),
            CfnValue::Expr(Box::new(iac_core::cfn::CfnExpr::GetAtt {
                logical_id: iac_core::LogicalId::parse(logical).unwrap(),
                attribute: "Arn".into(),
            })),
        ),
    ]))
}

/// 空の規則は正当に書ける（必須が1つも無い）——だからこそ言う。
#[test]
fn an_empty_rule_says_both_of_its_problems() {
    assert_eq!(
        rule_problems(Some(&rule(&[]))),
        vec![RuleProblem::RespondsToNothing, RuleProblem::NoTargets],
        "⚠️ **建てただけの規則が黙って残る**"
    );
}

/// `Targets` が空の配列でも「書かれていない」と同じ——どちらも配り先が無い。
#[test]
fn an_empty_targets_list_counts_as_no_targets() {
    let problems = rule_problems(Some(&rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("Targets", CfnValue::List(vec![])),
    ])));
    assert!(problems.contains(&RuleProblem::NoTargets));
}

/// 配列でない `Targets`（参照など）は「空だ」と言わない——言い切ると、参照で渡している構成に
/// 嘘を言う。
#[test]
fn a_targets_reference_is_not_called_empty() {
    let problems = rule_problems(Some(&rule(&[
        ("ScheduleExpression", CfnValue::Str("rate(1 minute)".into())),
        ("Targets", CfnValue::reference("P1").unwrap()),
    ])));
    assert!(
        !problems.contains(&RuleProblem::NoTargets),
        "⚠️ **読めない値を「空」と言っている**: {problems:?}"
    );
}

/// `cron` は「動かない」ではなく「読めない」と言う。
#[test]
fn a_cron_rule_says_the_amount_cannot_be_derived() {
    let problems = rule_problems(Some(&rule(&[
        (
            "ScheduleExpression",
            CfnValue::Str("cron(0 12 * * ? *)".into()),
        ),
        ("Targets", CfnValue::List(vec![target("Fn1")])),
    ])));
    assert_eq!(problems, vec![RuleProblem::ScheduleUnreadable]);
    // 式が在るので「何にも反応しない」ではない
    assert!(!problems.contains(&RuleProblem::RespondsToNothing));
}

/// スケジュール規則はカスタムバスに作れない（公式）——CFn では書けてしまう。
#[test]
fn a_scheduled_rule_on_a_custom_bus_is_reported() {
    let on = |bus: &str| {
        rule_problems(Some(&rule(&[
            ("ScheduleExpression", CfnValue::Str("rate(1 minute)".into())),
            ("EventBusName", CfnValue::Str(bus.into())),
            ("Targets", CfnValue::List(vec![target("Fn1")])),
        ])))
    };
    assert!(on("my-bus").contains(&RuleProblem::ScheduleOnCustomBus));
    // 既定バスを名指しで書いた形も在り、それは正しい構成
    assert!(
        !on("default").contains(&RuleProblem::ScheduleOnCustomBus),
        "⚠️ **既定バスに警告を出している**"
    );
    // 式が無ければ言わない——パターンの規則はカスタムバスで正当
    let pattern_only = rule_problems(Some(&rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("EventBusName", CfnValue::Str("my-bus".into())),
        ("Targets", CfnValue::List(vec![target("Fn1")])),
    ])));
    assert!(
        !pattern_only.contains(&RuleProblem::ScheduleOnCustomBus),
        "⚠️ **パターンの規則にまで出している**"
    );
}

/// `DISABLED` は誤りではないが、黙っていると「動いているはず」と読まれる。
#[test]
fn a_disabled_rule_says_it_is_stopped() {
    let problems = rule_problems(Some(&rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("State", CfnValue::Str("DISABLED".into())),
        ("Targets", CfnValue::List(vec![target("Fn1")])),
    ])));
    assert_eq!(problems, vec![RuleProblem::Disabled]);
    // `ENABLED` では何も言わない
    let enabled = rule_problems(Some(&rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("State", CfnValue::Str("ENABLED".into())),
        ("Targets", CfnValue::List(vec![target("Fn1")])),
    ])));
    assert!(
        enabled.is_empty(),
        "⚠️ **正常な規則に印が出ている**: {enabled:?}"
    );
}

/// 規則以外は何も言わない。
#[test]
fn nothing_is_said_about_things_that_are_not_rules() {
    assert!(rule_problems(None).is_empty());
    assert!(rule_problems(Some(&IaCResource::new("AWS::S3::Bucket"))).is_empty());
}

/// 全部の理由に文言が在る——「壊れている」しか言えない道を作らない。
#[test]
fn every_problem_says_why_in_its_own_words() {
    let all = [
        RuleProblem::RespondsToNothing,
        RuleProblem::NoTargets,
        RuleProblem::ScheduleUnreadable,
        RuleProblem::ScheduleOnCustomBus,
        RuleProblem::Disabled,
    ];
    let mut seen = std::collections::BTreeSet::new();
    for p in all {
        assert!(!p.note().is_empty(), "{p:?} の文言が無い");
        assert!(seen.insert(p.note()), "⚠️ **{p:?} の文言が他と同じ**");
    }
    // 並びは宣言順——上から直せば次が繰り上がる
    let mut sorted = all;
    sorted.sort();
    assert_eq!(sorted, all, "⚠️ **宣言順と並びが食い違っている**");
}

// =============================================================================
// `EventPattern` の要約（docs/56 §7）
// =============================================================================

#[test]
fn a_pattern_is_summarised_in_one_line() {
    let pattern = CfnValue::Map(std::collections::BTreeMap::from([
        (
            "source".to_string(),
            CfnValue::List(vec![CfnValue::Str("aws.s3".into())]),
        ),
        (
            "detail-type".to_string(),
            CfnValue::List(vec![CfnValue::Str("Object Created".into())]),
        ),
    ]));
    let PatternSummary::Read {
        sources,
        detail_types,
        fields,
        has_operator,
    } = summarize_pattern(&pattern)
    else {
        panic!("読めていない");
    };
    assert_eq!(sources, ["aws.s3"]);
    assert_eq!(detail_types, ["Object Created"]);
    assert_eq!(fields, 2);
    assert!(!has_operator);
    let line = summarize_pattern(&pattern).line();
    assert!(line.starts_with("※ "), "注記の印が無い: {line}");
    assert!(line.contains("aws.s3"), "{line}");
}

/// 条件つきの記法は必ず言う——並びだけ読むと意味が逆に取れる（`policy` の `NotAction` と
/// 同じ理屈）。
#[test]
fn a_pattern_with_operators_says_so() {
    let pattern = CfnValue::Map(std::collections::BTreeMap::from([(
        "source".to_string(),
        CfnValue::List(vec![CfnValue::Map(std::collections::BTreeMap::from([(
            "anything-but".to_string(),
            CfnValue::Str("aws.s3".into()),
        )]))]),
    )]));
    let summary = summarize_pattern(&pattern);
    assert!(
        matches!(
            summary,
            PatternSummary::Read {
                has_operator: true,
                ..
            }
        ),
        "⚠️ **裏返しの記法を見落としている**: {summary:?}"
    );
    assert!(summary.line().contains("条件つき"), "{}", summary.line());
}

/// 読めない形は「0件」と言わず、読めなかったことを言う。
#[test]
fn an_unreadable_pattern_says_it_could_not_be_read() {
    for value in [
        CfnValue::Str("{\"source\":[\"aws.s3\"]}".into()),
        // 空の `{}` は「全部に合致する」——「0欄で絞り込み」とは意味が違う
        CfnValue::Map(Default::default()),
        CfnValue::reference("P1").unwrap(),
    ] {
        let summary = summarize_pattern(&value);
        assert_eq!(summary, PatternSummary::Unreadable, "{value:?}");
        assert!(summary.line().contains("読めません"), "{}", summary.line());
    }
}

/// 止まっている規則は3経路とも止まる（docs/62 §4の解決済み記録）——画面
/// （`RuleProblem::Disabled`）／手入力（`takes_hand_input`）／式から導く量
/// （`effective_schedule_rps`）。
///
/// `RouterEntry` が `State` を読んでいなかったので、画面は「止まっています」と診断するのに
/// シムは発火し続けていた。
#[test]
fn a_disabled_rule_stops_all_three_paths_at_once() {
    let running = rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("ScheduleExpression", CfnValue::Str("rate(1 minute)".into())),
    ]);
    let stopped = rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("ScheduleExpression", CfnValue::Str("rate(1 minute)".into())),
        ("State", CfnValue::Str("DISABLED".into())),
    ]);

    // --- 動いている規則: 3経路とも生きている ---
    let on = RouterEntry::of(Some(&running));
    assert!(on.takes_hand_input(), "⚠️ **手入力が効かない**");
    assert_eq!(on.effective_schedule_rps(), Some(1.0 / 60.0));
    assert!(!rule_problems(Some(&running)).contains(&RuleProblem::Disabled));

    // --- 止まっている規則: 3経路とも止まる ---
    let off = RouterEntry::of(Some(&stopped));
    assert!(
        !off.takes_hand_input(),
        "⚠️ **止まっているのに手入力が効く**"
    );
    assert_eq!(
        off.effective_schedule_rps(),
        None,
        "⚠️ **止まっているのに式から発火し続ける**"
    );
    assert!(
        rule_problems(Some(&stopped)).contains(&RuleProblem::Disabled),
        "⚠️ **画面に出ない**"
    );

    // 設定値そのものは消さない（docs/56 §5.1）——戻せば元の値で動く
    assert!(off.has_pattern, "⚠️ **パターンの設定値まで消している**");
    assert_eq!(
        off.schedule, on.schedule,
        "⚠️ **式の設定値まで消している**（戻しても元に戻らない）"
    );
}

/// `State` が参照なら「止まっている」と言わない（docs/17 §5）。
#[test]
fn a_state_written_as_a_reference_does_not_stop_the_rule() {
    let res = rule(&[
        ("EventPattern", CfnValue::Map(Default::default())),
        ("State", CfnValue::reference("StateParam").expect("名前")),
    ]);
    let entry = RouterEntry::of(Some(&res));
    assert!(!entry.disabled, "⚠️ **参照を辿って止めている**");
    assert!(entry.takes_hand_input());
}
