//! 見張るものの右パネル（[docs/68](../../../../../docs/68-cloudwatch.md) §2 ⑥）。
//!
//! CloudWatch で新しく足す面はここだけ——警報・📊 総覧・実測値には足さない（同じ数字を2箇所で作らない）。
//! 状態は [`crate::play::simulation::run::SimRes::watch_states`] から、届け先は
//! [`iac_core::rule::alarm_deliveries`] から読み、ここで閾値の評価や5条件の書き直しをしない。
//! egui の外の純関数で組む（`ui::sim_section::CapacityView` と同じ形）。

use iac_core::LogicalId;

use crate::play::simulation::alarm::CauseKind;
use crate::play::simulation::run::{SimRes, WatchState};

/// いまの状態の出し方（docs/68 §2 ⑥・2026-09-08 利用者指定）。
///
/// 未走行を `OK` と出さない——まだ評価していないものを「正常」と断定してしまう。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateLabel {
    /// 走らせていない／この見張り塔がまだ評価されていない
    NotEvaluated,
    /// 走っていて、鳴っていない
    Ok,
    /// 鳴っている
    Alarm,
}

impl StateLabel {
    /// 画面に出す1語。
    pub fn text(self) -> &'static str {
        match self {
            StateLabel::NotEvaluated => "未実行",
            StateLabel::Ok => "OK",
            StateLabel::Alarm => "ALARM",
        }
    }
}

/// 届け先の出し方（docs/68 §2 ⑥・2026-09-08 利用者指定）。
///
/// 「受け手なし」と「対象外」を同じ言い方にしない（`AlarmActions` を書いた人が
/// 「書いたのに何も起きない」と読む）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetLabel {
    /// 5条件を満たす経路が在る——呼ばれる関数の呼び名（昇順）。
    Lambda(Vec<String>),
    /// 受け手が本当に無い
    None,
    /// 有効だが、このシミュレーションの対象外の経路が在る
    OutOfScope,
}

impl TargetLabel {
    /// 画面に出す1行。
    pub fn text(&self) -> String {
        match self {
            TargetLabel::Lambda(names) => names.join("・"),
            TargetLabel::None => "受け手なし".to_string(),
            TargetLabel::OutOfScope => "有効だが対象外".to_string(),
        }
    }
}

/// 何を見張っているか（docs/68 §2 ⑥）。
///
/// 「書いていない」と「知らない名前が書いてある」を混ぜない——`MetricName: "Errors"`
/// （実 AWS の名前）で「決めていません」と出ると、何を直せばよいか分からない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Watching {
    /// 決まっている
    Decided(CauseKind),
    /// 欄に値は在るが、このゲームが見張れる原因ではない（実 AWS の名前など）
    Unknown(String),
    /// 欄そのものが無い
    Unset,
}

/// 見張るものについて画面に出すもの（純関数で組む）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatcherView {
    /// 何を見張っているか。既定へ倒さない（「決めていない」と「門を見張っている」は別）
    pub watching: Watching,
    /// 見張る地域（`None` はミッション既定）
    pub region: Option<String>,
    /// いまの状態
    pub state: StateLabel,
    /// 届け先
    pub target: TargetLabel,
    /// これまで何回鳴ったか（docs/68 §2 ①）。1回/分は容量に対して小さすぎ、流量や負荷では
    /// 「0.1%未満」としか出ず動いているのが見えないので、件数で出す。
    pub fired: u32,
}

/// この建物が処理した警報イベントの件数（docs/68 §2 ①）。
///
/// `0` なら呼び側が行を出さない（関係の無い建物に「0 件」と出さない）。
/// 流量の数え直しではなく、出来事の件数という別の事実である（⑥が禁じるのは流量の再計算）。
pub fn handled_by(sim: Option<&SimRes>, node: sim_core::NodeId) -> u32 {
    sim.and_then(|s| s.handled_total.get(&node))
        .copied()
        .unwrap_or(0)
}

/// 入れてよい値の一覧（画面に出す1行）。[`CauseKind::ALL`] から組むので、原因を足せば画面も増える。
pub fn choices() -> String {
    CauseKind::ALL
        .iter()
        .map(|k| k.metric_name())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// 右パネルに出すものを組む（docs/68 §2 ⑥）。
///
/// 走らせていない、またはこの見張り塔がまだ評価されていない（置いた直後の1フレーム）なら
/// 状態は `未実行`。届け先の区別は [`iac_core::rule`] の2本から導く。
pub fn watcher_view(
    props: &iac_core::IaCProperties,
    bindings: &iac_core::NodeBindings,
    alarm: &LogicalId,
    node: sim_core::NodeId,
    region: Option<String>,
    sim: Option<&SimRes>,
    name_of: &dyn Fn(&LogicalId) -> String,
) -> WatcherView {
    let watching = match props
        .get(alarm)
        .and_then(|r| r.props())
        .and_then(|b| b.get("MetricName"))
    {
        // 式は解かない（docs/17 §5）——中身が確定していないので「知らない」側へ
        Some(iac_core::CfnValue::Str(s)) => match CauseKind::from_metric_name(s) {
            Some(k) => Watching::Decided(k),
            None => Watching::Unknown(s.clone()),
        },
        Some(_) => Watching::Unknown("（式）".to_string()),
        None => Watching::Unset,
    };

    let state = match sim.and_then(|s| s.watch_states.get(&node)) {
        Some(WatchState::Alarm) => StateLabel::Alarm,
        Some(WatchState::Ok) => StateLabel::Ok,
        Some(WatchState::NotEvaluated) | None => StateLabel::NotEvaluated,
    };

    let deliveries = iac_core::rule::alarm_deliveries(props, alarm);
    let target = if deliveries.is_empty() {
        // 経路が無いとき、対象外の経路が在るかで言い方を変える（docs/68 §2 ⑦）。
        let problems = iac_core::rule::alarm_problems(props, alarm);
        if problems.contains(&iac_core::rule::AlarmProblem::OutOfScopePath) {
            TargetLabel::OutOfScope
        } else {
            TargetLabel::None
        }
    } else {
        // 呼び名は呼び側の `naming::building` が組む——ここで綴ると、総覧と違う名前で
        // 同じ建物を指す（docs/50 §3.1）。
        let mut names: Vec<String> = deliveries
            .iter()
            .filter(|d| bindings.owner_of(&d.target).is_some())
            .map(|d| name_of(&d.target))
            .collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            // 正本には在るが盤面に居ない——届けようがない。
            TargetLabel::None
        } else {
            TargetLabel::Lambda(names)
        }
    };

    WatcherView {
        watching,
        region,
        state,
        target,
        fired: sim
            .and_then(|s| s.fired_total.get(&node))
            .copied()
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iac_core::{CfnValue, IaCProperties, IaCResource, NodeBindings, PropertyBag};
    use sim_core::NodeId;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
        props
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    fn strs(items: &[&str]) -> CfnValue {
        CfnValue::List(items.iter().map(|s| CfnValue::Str((*s).into())).collect())
    }

    fn arn_of(to: &str) -> CfnValue {
        CfnValue::Expr(Box::new(iac_core::CfnExpr::GetAtt {
            logical_id: id(to),
            attribute: "Arn".into(),
        }))
    }

    const ALARM: NodeId = NodeId(1);
    const TARGET: NodeId = NodeId(2);

    /// アラーム（`GateClosed` を見張る）＋ 5条件を満たす規則 ＋ 関数。
    fn scene(with_rule: bool) -> (IaCProperties, NodeBindings) {
        let mut props = IaCProperties::new();
        props
            .insert(
                id("HighErrors"),
                IaCResource::with_properties(
                    "AWS::CloudWatch::Alarm",
                    bag(&[("MetricName", CfnValue::Str("GateClosed".into()))]),
                ),
            )
            .unwrap();
        props
            .insert(
                id("Responder"),
                IaCResource::with_properties("AWS::Lambda::Function", bag(&[])),
            )
            .unwrap();
        if with_rule {
            let pattern = CfnValue::Map(std::collections::BTreeMap::from([
                ("source".into(), strs(&["aws.cloudwatch"])),
                (
                    "detail-type".into(),
                    strs(&["CloudWatch Alarm State Change"]),
                ),
                (
                    "resources".into(),
                    CfnValue::List(vec![arn_of("HighErrors")]),
                ),
            ]));
            let targets = CfnValue::List(vec![CfnValue::Map(std::collections::BTreeMap::from([
                ("Id".into(), CfnValue::Str("r".into())),
                ("Arn".into(), arn_of("Responder")),
            ]))]);
            props
                .insert(
                    id("OnAlarm"),
                    IaCResource::with_properties(
                        "AWS::Events::Rule",
                        bag(&[("EventPattern", pattern), ("Targets", targets)]),
                    ),
                )
                .unwrap();
        }
        let mut bindings = NodeBindings::new();
        bindings.bind(ALARM, vec![id("HighErrors")]).unwrap();
        bindings.bind(TARGET, vec![id("Responder")]).unwrap();
        (props, bindings)
    }

    fn view(props: &IaCProperties, bindings: &NodeBindings, sim: Option<&SimRes>) -> WatcherView {
        watcher_view(props, bindings, &id("HighErrors"), ALARM, None, sim, &|l| {
            format!("{}（関数）", l.as_str())
        })
    }

    /// 走らせていなければ `未実行`——`OK` にしない（2026-09-08 利用者指定）。
    #[test]
    fn before_running_the_state_is_not_evaluated() {
        let (props, bindings) = scene(true);
        let v = view(&props, &bindings, None);
        assert_eq!(v.state, StateLabel::NotEvaluated);
        assert_eq!(v.state.text(), "未実行");
        // 届け先は走らせなくても分かる（正本だけで決まる）。
        assert_eq!(
            v.target,
            TargetLabel::Lambda(vec!["Responder（関数）".to_string()])
        );
    }

    /// 見張る原因が読める——`MetricName` から引く。
    #[test]
    fn the_watched_cause_comes_from_the_metric_name() {
        let (props, bindings) = scene(true);
        assert_eq!(
            view(&props, &bindings, None).watching,
            Watching::Decided(CauseKind::GateClosed)
        );
    }

    /// `MetricName` が無ければ既定へ倒さない（「決めていない」と「門を見張っている」は別）。
    #[test]
    fn a_missing_metric_name_is_not_a_default() {
        let mut props = IaCProperties::new();
        props
            .insert(
                id("HighErrors"),
                IaCResource::with_properties("AWS::CloudWatch::Alarm", bag(&[])),
            )
            .unwrap();
        let bindings = NodeBindings::new();
        assert_eq!(view(&props, &bindings, None).watching, Watching::Unset);
    }

    /// 知らないメトリクス名も既定へ倒さず、「書いていない」とも区別する。
    #[test]
    fn an_unknown_metric_name_is_not_a_default() {
        let mut props = IaCProperties::new();
        props
            .insert(
                id("HighErrors"),
                IaCResource::with_properties(
                    "AWS::CloudWatch::Alarm",
                    bag(&[("MetricName", CfnValue::Str("CPUUtilization".into()))]),
                ),
            )
            .unwrap();
        let bindings = NodeBindings::new();
        assert_eq!(
            view(&props, &bindings, None).watching,
            Watching::Unknown("CPUUtilization".to_string()),
            "⛔ **書いていないのと同じ扱いにしている**——**直しようが分からなくなる**"
        );
    }

    /// 実 AWS のメトリクス名（`Errors`）は「知らない名前」として出す——値は入っている。
    #[test]
    fn a_real_aws_metric_name_is_reported_as_unknown_not_unset() {
        let mut props = IaCProperties::new();
        props
            .insert(
                id("HighErrors"),
                IaCResource::with_properties(
                    "AWS::CloudWatch::Alarm",
                    bag(&[("MetricName", CfnValue::Str("Errors".into()))]),
                ),
            )
            .unwrap();
        let bindings = NodeBindings::new();
        assert_eq!(
            view(&props, &bindings, None).watching,
            Watching::Unknown("Errors".to_string()),
            "⛔ **書いていないのと同じ扱いにしている**"
        );
    }

    /// 入れてよい値の一覧は `CauseKind::ALL` から組む——画面で綴らない。
    #[test]
    fn the_choices_come_from_the_one_list() {
        let text = choices();
        for k in CauseKind::ALL {
            assert!(
                text.contains(k.metric_name()),
                "⛔ **{} が一覧から漏れている**: {text}",
                k.metric_name()
            );
        }
    }

    /// 受け手が本当に無いとき——規則が1本も無い。
    #[test]
    fn with_no_rule_the_target_is_none() {
        let (props, bindings) = scene(false);
        assert_eq!(view(&props, &bindings, None).target, TargetLabel::None);
        assert_eq!(TargetLabel::None.text(), "受け手なし");
    }

    /// 有効だが対象外の経路が在るとき——「受け手なし」と同じ言い方にしない。
    #[test]
    fn a_direct_action_shows_as_out_of_scope() {
        // `insert` は既に在る鍵を拒むので、最初から `AlarmActions` 付きで組む。
        let mut props = IaCProperties::new();
        props
            .insert(
                id("HighErrors"),
                IaCResource::with_properties(
                    "AWS::CloudWatch::Alarm",
                    bag(&[
                        ("MetricName", CfnValue::Str("GateClosed".into())),
                        ("AlarmActions", CfnValue::List(vec![arn_of("Responder")])),
                    ]),
                ),
            )
            .unwrap();
        props
            .insert(
                id("Responder"),
                IaCResource::with_properties("AWS::Lambda::Function", bag(&[])),
            )
            .unwrap();
        let mut bindings = NodeBindings::new();
        bindings.bind(ALARM, vec![id("HighErrors")]).unwrap();
        bindings.bind(TARGET, vec![id("Responder")]).unwrap();
        let v = view(&props, &bindings, None);
        assert_eq!(v.target, TargetLabel::OutOfScope);
        assert_eq!(TargetLabel::OutOfScope.text(), "有効だが対象外");
    }

    /// 正本には在るが盤面に居ない関数へは届けようがない——`受け手なし` と出す。
    #[test]
    fn a_target_that_is_not_on_the_board_is_none() {
        let (props, _) = scene(true);
        // アラームだけを結び、関数は結ばない。
        let mut bindings = NodeBindings::new();
        bindings.bind(ALARM, vec![id("HighErrors")]).unwrap();
        assert_eq!(view(&props, &bindings, None).target, TargetLabel::None);
    }

    /// 3つの状態が、それぞれ違う語で出る。
    #[test]
    fn the_three_states_have_three_words() {
        let words = [
            StateLabel::NotEvaluated.text(),
            StateLabel::Ok.text(),
            StateLabel::Alarm.text(),
        ];
        let unique: std::collections::BTreeSet<&str> = words.into_iter().collect();
        assert_eq!(unique.len(), 3, "同じ語が2つの状態を指している: {words:?}");
        assert_ne!(StateLabel::NotEvaluated.text(), StateLabel::Ok.text());
    }
}
