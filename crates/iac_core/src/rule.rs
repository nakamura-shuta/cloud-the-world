//! `AWS::Events::Rule` を読む（docs/56 §5・§6・§7）。
//!
//! 式の解釈も「入口になるか」（§5.1）も「何も起きない規則」（§6）も、同じ1つのリソースを読んで
//! 決まるので1つのモジュールに置く。分けると「式は読めるのに規則としては壊れている」が
//! 別々の場所で判断される。
//!
//! `iac_core::policy` の隣に置くが、同じ関数にしない——文法が別物（docs/56 §7。
//! あちらは JSON、こちらは `rate(...)` / `cron(...)` の字面）。
//!
//! # 読めないものを 0 にしない
//!
//! `cron(...)` は換算しない——「いつ何回か」は式を評価しないと出ない。`0 rps` にすると
//! 「動かない規則」という嘘になる（docs/56 §5.1）。「読めません」と言って入口にしない。
//!
//! # [rate/cron 式] の仕様（公式）
//!
//! | `rate(value unit)` | 2つの欄。`value` は正の数、`unit` は `minute\|minutes\|hour\|hours\|day\|days` |
//! |---|---|
//! | 単数・複数の一致が要る | `rate(1 hours)` と `rate(5 hour)` は無効（公式が名指し）。`rate(1 hour)` と `rate(5 hours)` が正しい |
//! | `cron(fields)` | 6つの欄（分・時・日・月・曜日・年）。1分より細かくはできない |
//!
//! [rate/cron 式]: https://docs.aws.amazon.com/eventbridge/latest/userguide/eb-scheduled-rule-pattern.html

/// `rate(...)` の単位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateUnit {
    Minute,
    Hour,
    Day,
}

impl RateUnit {
    /// 1単位あたりの秒数。
    pub fn seconds(self) -> f64 {
        match self {
            RateUnit::Minute => 60.0,
            RateUnit::Hour => 3600.0,
            RateUnit::Day => 86400.0,
        }
    }

    /// 画面に出す単数形（`1 分ごと`）。
    pub fn label(self) -> &'static str {
        match self {
            RateUnit::Minute => "分",
            RateUnit::Hour => "時間",
            RateUnit::Day => "日",
        }
    }
}

/// 式が壊れている理由（docs/56 §6 の診断に出す）。
///
/// 「読めない」と混ぜない——`cron` は正しい式で、こちらが換算しないだけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MalformedSchedule {
    /// `rate(...)` でも `cron(...)` でもない
    NotAnExpression,
    /// `rate(...)` の中身が2つの欄になっていない
    RateNotTwoFields,
    /// 値が正の整数でない
    RateValueNotPositive,
    /// 単位が `minute` / `hour` / `day` の系統でない
    RateUnknownUnit,
    /// 単数・複数が値と合っていない（`rate(1 hours)` / `rate(5 hour)`）——
    /// 公式が禁じているが、CFn のスキーマでは表せないので書けてしまう
    RatePluralMismatch,
    /// `cron(...)` の欄が6つでない
    CronNotSixFields,
}

impl MalformedSchedule {
    /// 人へ出す1行。
    pub fn note(self) -> &'static str {
        match self {
            MalformedSchedule::NotAnExpression => "`rate(...)` でも `cron(...)` でもありません",
            MalformedSchedule::RateNotTwoFields => "`rate(値 単位)` の2つの欄が要ります",
            MalformedSchedule::RateValueNotPositive => "`rate(...)` の値は正の整数です",
            MalformedSchedule::RateUnknownUnit => "単位は minute / hour / day のいずれかです",
            MalformedSchedule::RatePluralMismatch => {
                "値が1なら単数、2以上なら複数にします（`rate(1 hour)` / `rate(5 hours)`）"
            }
            MalformedSchedule::CronNotSixFields => {
                "`cron(...)` は6つの欄です（分 時 日 月 曜日 年）"
            }
        }
    }
}

/// スケジュール式を読んだ結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schedule {
    /// 導出できた——[`Schedule::rps`] が値を返す
    Rate { value: u64, unit: RateUnit },
    /// 正しい式だが換算しない——「読めません」と言う。0 にしない
    Cron,
    /// 式が壊れている（診断に出す）
    Malformed(MalformedSchedule),
}

impl Schedule {
    /// 1秒あたり何回起きるか。`cron` と壊れた式は `None`——`Some(0.0)` は「動かない」という嘘になる。
    pub fn rps(self) -> Option<f64> {
        match self {
            Schedule::Rate { value, unit } => Some(1.0 / (value as f64 * unit.seconds())),
            Schedule::Cron | Schedule::Malformed(_) => None,
        }
    }

    /// 画面に出す1行。
    pub fn note(self) -> String {
        match self {
            Schedule::Rate { value, unit } => {
                format!("{value} {} ごとに1回", unit.label())
            }
            // 「動きません」と言わない——動くが、こちらが読めない
            Schedule::Cron => "cron 式は読めません（入口の量を出せません）".to_string(),
            Schedule::Malformed(why) => format!("式が正しくありません: {}", why.note()),
        }
    }
}

/// スケジュール式を読む（純関数）。
///
/// 前後の空白は落とすが、それ以上は直さない——`Rate ( 1 minute )` のような書き方は AWS も受けない。
pub fn parse_schedule(expr: &str) -> Schedule {
    let s = expr.trim();
    if let Some(body) = strip_call(s, "rate") {
        return parse_rate(body);
    }
    if let Some(body) = strip_call(s, "cron") {
        // 中身は評価しないと意味が出ないので検算せず、欄の数だけ見る
        let fields = body.split_whitespace().count();
        return if fields == 6 {
            Schedule::Cron
        } else {
            Schedule::Malformed(MalformedSchedule::CronNotSixFields)
        };
    }
    Schedule::Malformed(MalformedSchedule::NotAnExpression)
}

/// `name(...)` の中身を返す。
fn strip_call<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(name)?;
    let rest = rest.strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn parse_rate(body: &str) -> Schedule {
    let mut fields = body.split_whitespace();
    let (Some(value), Some(unit)) = (fields.next(), fields.next()) else {
        return Schedule::Malformed(MalformedSchedule::RateNotTwoFields);
    };
    if fields.next().is_some() {
        return Schedule::Malformed(MalformedSchedule::RateNotTwoFields);
    }
    let Ok(value) = value.parse::<u64>() else {
        return Schedule::Malformed(MalformedSchedule::RateValueNotPositive);
    };
    if value == 0 {
        return Schedule::Malformed(MalformedSchedule::RateValueNotPositive);
    }
    // 単数・複数の一致まで見る——緩めると、AWS が受け付けない式を「動く」と言うことになる
    let (unit, plural) = match unit {
        "minute" => (RateUnit::Minute, false),
        "minutes" => (RateUnit::Minute, true),
        "hour" => (RateUnit::Hour, false),
        "hours" => (RateUnit::Hour, true),
        "day" => (RateUnit::Day, false),
        "days" => (RateUnit::Day, true),
        _ => return Schedule::Malformed(MalformedSchedule::RateUnknownUnit),
    };
    if plural != (value > 1) {
        return Schedule::Malformed(MalformedSchedule::RatePluralMismatch);
    }
    Schedule::Rate { value, unit }
}

/// 規則が「いま発火できるか」を決める正本の事実（docs/56 §5.1）。
///
/// 画面に欄を出すか（`game_app::play::ui::sim_section::traffic_support`）も、シムで手入力ぶんを
/// 効かせるか（`iac::projection::apply_event_entry`）も、ここを読む。2か所で別々に判断すると
/// 「画面は入口ではないと言うのにシムは発火し続ける」が起きる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RouterEntry {
    /// `EventPattern` が書かれているか——中身は読まない（合致判定はしない・docs/56 §10）
    pub has_pattern: bool,
    /// `ScheduleExpression` を読んだ結果。`None` = 書かれていない
    pub schedule: Option<Schedule>,
    /// `State: DISABLED`（docs/62 §4）。
    ///
    /// 辺も設定値も消さず、実効の入力だけ 0 にする（docs/56 §5.1）——戻せば元の値で動くのが
    /// 実 AWS の `DISABLED`。
    pub disabled: bool,
}

impl RouterEntry {
    /// 正本から読む。`AWS::Events::Rule` 以外は既定（何も無い）。
    pub fn of(res: Option<&crate::IaCResource>) -> Self {
        let Some(res) = res.filter(|r| r.cfn_type == "AWS::Events::Rule") else {
            return Self::default();
        };
        let Some(props) = res.props() else {
            return Self::default();
        };
        Self {
            has_pattern: props.contains_key("EventPattern"),
            // 書かれていて `DISABLED` のときだけ（既定は `ENABLED`）。
            // 参照で渡している値は辿らない（docs/17 §5）ので、止まっているとは言わない
            disabled: matches!(props.get("State"), Some(crate::CfnValue::Str(s)) if s == "DISABLED"),
            schedule: match props.get("ScheduleExpression") {
                Some(crate::CfnValue::Str(s)) => Some(parse_schedule(s)),
                // 式でない値（`Ref` / `Fn::Sub`）は解決しない（docs/17 §5）。
                // 「書かれていない」と同じ扱いにせず、壊れた式として返す
                Some(_) => Some(Schedule::Malformed(MalformedSchedule::NotAnExpression)),
                None => None,
            },
        }
    }

    /// 人が打った量が効くか（docs/56 §5.1）。
    ///
    /// `EventPattern` が在るときだけ——上流が publish する量は人しか知らないが、パターンが無ければ
    /// 実物でも外からの出来事は届かない。`ScheduleExpression` は関係しない（量は
    /// [`Schedule::rps`] から来て、2つは足される）。
    pub fn takes_hand_input(self) -> bool {
        // 止まっている規則は何も受けない（docs/62 §4）
        self.has_pattern && !self.disabled
    }

    /// 式から導く量（`rate(...)`）。止まっていれば `None`。
    ///
    /// `schedule` を直に読ませないための入口——`takes_hand_input` と対で、人が打った量と
    /// 式から導く量が同時に止まる（docs/14 §1）。設定値そのものは消さない。
    pub fn effective_schedule_rps(self) -> Option<f64> {
        (!self.disabled).then_some(self.schedule).flatten()?.rps()
    }
}

// =============================================================================
// 何も起きない規則（docs/56 §6）
// =============================================================================

/// 規則として壊れている・止まっているという事実（docs/56 §6・§5.2）。
///
/// 「印を出すか」はここで決めない（docs/55 §6.1.2 と同じ分け方）——置いた直後の空の規則にまで
/// 出すかはゲーム側の方針。事実と方針を混ぜると、片方を直したいときに両方が動く。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RuleProblem {
    /// `EventPattern` も `ScheduleExpression` も無い——何にも反応しない。
    ///
    /// スキーマに必須が1つも無いので正当に書けるが、黙っていると盤面に何も配らない建物が残る。
    RespondsToNothing,
    /// `Targets` が空——配る先が無い（建てただけ）。
    NoTargets,
    /// スケジュール式から量を出せない（`cron(...)` か、壊れた式）。
    /// 「動かない」ではない——動くが、こちらが読めない（docs/56 §5）。
    ScheduleUnreadable,
    /// スケジュール規則をカスタムバスに載せている（docs/56 §5.2）。
    ///
    /// 公式の制約「You can only create scheduled rules using the default event bus」。
    /// CFn のスキーマでは表せないので書けてしまうが、実物では作れない。
    ScheduleOnCustomBus,
    /// `State: DISABLED`——止まっている。誤りではない（意図して止めることが在る）。
    /// 設定値も消さない——戻せば元の値で動く（docs/56 §5.1）。
    Disabled,
}

impl RuleProblem {
    /// 人へ出す1行。
    pub fn note(self) -> &'static str {
        match self {
            RuleProblem::RespondsToNothing => {
                "何にも反応しません（EventPattern か ScheduleExpression が要ります）"
            }
            RuleProblem::NoTargets => "配る先がありません（Targets が空です）",
            RuleProblem::ScheduleUnreadable => {
                "スケジュール式から発火の量を出せません（cron 式か、式が正しくありません）"
            }
            RuleProblem::ScheduleOnCustomBus => {
                "スケジュール規則は既定バスにしか作れません（公式の制約・CFn では書けてしまいます）"
            }
            RuleProblem::Disabled => "止まっています（State: DISABLED。設定値は残ります）",
        }
    }
}

/// 既定のイベントバスの名前。書かれていなければこれ。
pub const DEFAULT_EVENT_BUS: &str = "default";

/// 規則を読んで、事実を並べる（純関数・docs/56 §6）。
///
/// `AWS::Events::Rule` 以外は空。並びは [`RuleProblem`] の宣言順——上から直せば次が繰り上がる（docs/24 §5）。
pub fn rule_problems(res: Option<&crate::IaCResource>) -> Vec<RuleProblem> {
    let Some(res) = res.filter(|r| r.cfn_type == "AWS::Events::Rule") else {
        return Vec::new();
    };
    let props = res.props();
    let get = |name: &str| props.and_then(|p| p.get(name));
    let entry = RouterEntry::of(Some(res));
    let mut out = Vec::new();

    if !entry.has_pattern && entry.schedule.is_none() {
        out.push(RuleProblem::RespondsToNothing);
    }
    // 「書かれていない」と「空の配列」は同じ（配り先が無い）。配列でない値（`Ref` 等）は
    // 読めないので数えない——「空だ」と言い切ると、参照で渡している構成に嘘を言う
    let targets_empty = match get("Targets") {
        None => true,
        Some(crate::CfnValue::List(items)) => items.is_empty(),
        Some(_) => false,
    };
    if targets_empty {
        out.push(RuleProblem::NoTargets);
    }
    // 式が在るのに量が出せないときだけ（式が無いのは `RespondsToNothing` の側）
    if entry.schedule.is_some_and(|s| s.rps().is_none()) {
        out.push(RuleProblem::ScheduleUnreadable);
    }
    // 既定バスは書かれないことが多いので、書かれていて既定でないときだけ言う。
    // 式が読めなくても言う（`cron` でもスケジュール規則である）
    let custom_bus = match get("EventBusName") {
        Some(crate::CfnValue::Str(name)) => name != DEFAULT_EVENT_BUS,
        // 参照で渡している——辿らない（docs/17 §5）ので言わない
        _ => false,
    };
    if entry.schedule.is_some() && custom_bus {
        out.push(RuleProblem::ScheduleOnCustomBus);
    }
    // 判断は [`RouterEntry`] の1本——ここで読み直さない（画面とシムが食い違う）
    if entry.disabled {
        out.push(RuleProblem::Disabled);
    }
    out
}

// =============================================================================
// `EventPattern` の要約（docs/56 §7）
// =============================================================================

/// `EventPattern` を読んだ1行（docs/56 §7）。合致判定はしない（docs/56 §10）。
///
/// `iac_core::policy` と同じ姿だが、同じ関数にしない——文法が別物（あちらは `Statement` の並び、
/// こちらは「フィールド名 → 許す値の並び」の入れ子）。まとめると、どちらの規則で読んだか分からなくなる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternSummary {
    /// 読めた。
    Read {
        /// `source` の値——いちばん読まれる欄（`aws.s3` / 自作の名前）
        sources: Vec<String>,
        /// `detail-type` の値——「何が起きたか」の名前
        detail_types: Vec<String>,
        /// 絞り込みに使っている欄の数（`source` / `detail-type` を含む）
        fields: usize,
        /// `anything-but` などの内容ベースの記法が在るか——在ると「この値だけ」ではなくなり、
        /// 並びを読むと意味が逆に取れる
        has_operator: bool,
    },
    /// 読めなかった（形が違う・文字列で埋め込まれている・式が入っている）。
    Unreadable,
}

/// 1行に出す値の数——多いと行が伸びて他の項目を押し出す（`policy` と同じ）。
const SHOWN_VALUES: usize = 3;

impl PatternSummary {
    /// 画面に出す1行。
    ///
    /// `※` で始める——値そのものではなく注記であることを字で示す。
    pub fn line(&self) -> String {
        match self {
            // 「0件」と言わず、読めなかったことを言う
            PatternSummary::Unreadable => {
                "※ 中身を読めませんでした（そのまま保持しています）".into()
            }
            PatternSummary::Read {
                sources,
                detail_types,
                fields,
                has_operator,
            } => {
                let mut s = format!("※ {fields}欄で絞り込み");
                if !sources.is_empty() {
                    s.push_str(&format!("・source: {}", sources.join(" ")));
                }
                if !detail_types.is_empty() {
                    s.push_str(&format!("・種類: {}", detail_types.join(" ")));
                }
                if *has_operator {
                    // 記法が在ることは必ず言う
                    s.push_str("・⚠️ 条件つきの記法あり");
                }
                s
            }
        }
    }
}

/// `EventPattern` を要約する（純関数）。
///
/// 式が入っていたら読まない——解決しない（docs/17 §5）ので中身が確定していない。
pub fn summarize_pattern(value: &crate::CfnValue) -> PatternSummary {
    let crate::CfnValue::Map(pattern) = value else {
        // 文字列で埋め込まれた形も在るが、JSON として解釈し直さない
        return PatternSummary::Unreadable;
    };
    if pattern.is_empty() {
        // 空の `{}` は「全部に合致する」——「0欄で絞り込み」とは意味が違う
        return PatternSummary::Unreadable;
    }
    // 1段目の値だけを見る（`detail` の中は辿らない）——辿ると「どこまで読んだか」が行から消える
    let values_of = |key: &str| -> Vec<String> {
        match pattern.get(key) {
            Some(crate::CfnValue::List(items)) => items
                .iter()
                .filter_map(|v| match v {
                    crate::CfnValue::Str(s) => Some(s.clone()),
                    // 記法（`{"prefix": ...}`）は値として並べず、下で数える
                    _ => None,
                })
                .take(SHOWN_VALUES)
                .collect(),
            _ => Vec::new(),
        }
    };
    // 文字列でない要素が1つでも在れば「条件つき」
    // （`anything-but` / `prefix` / `numeric` はどれも入れ子の地図で来る）
    let has_operator = pattern.values().any(|v| match v {
        crate::CfnValue::List(items) => items.iter().any(|i| !matches!(i, crate::CfnValue::Str(_))),
        crate::CfnValue::Map(_) => true,
        _ => false,
    });
    PatternSummary::Read {
        sources: values_of("source"),
        detail_types: values_of("detail-type"),
        fields: pattern.len(),
        has_operator,
    }
}

// =============================================================================
// アラームの状態変化を受ける規則（[docs/68](../../../docs/68-cloudwatch.md) §2 ① 論点3）
// =============================================================================

/// アラームの出来事が1つの Lambda へ届く経路1本（docs/68 §2 ① 論点3）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AlarmDelivery {
    /// 受けている規則
    pub rule: crate::LogicalId,
    /// その規則が呼ぶ関数
    pub target: crate::LogicalId,
}

/// `EventPattern` が CloudWatch アラームの状態変化を選んでいるか。
///
/// [`summarize_pattern`] を流用しない（docs/68 §2 ① 論点3）——あれは表示用の要約で、値を先頭3つまで
/// しか持たず1段目しか見ないので、4つ目以降に `aws.cloudwatch` が在る規則を「違う」と言ってしまう。
///
/// 見るのは `source` に `aws.cloudwatch`、`detail-type` に `CloudWatch Alarm State Change`
/// （実 AWS がそう出す）。欄が無ければ偽——実物では「省略＝全部に合致」だが、本作は
/// 対象外の経路として扱う（docs/68 §2 ⑦）。
fn selects_alarm_state_change(pattern: &crate::CfnValue) -> bool {
    let crate::CfnValue::Map(map) = pattern else {
        // 文字列で埋め込まれた形は JSON として解釈し直さない（[`summarize_pattern`] と同じ）
        return false;
    };
    // 全件を見る（`take(3)` しない）——要約との違いはここ
    let has = |key: &str, want: &str| -> bool {
        match map.get(key) {
            Some(crate::CfnValue::List(items)) => items
                .iter()
                .any(|v| matches!(v, crate::CfnValue::Str(s) if s == want)),
            // 単一の文字列は EventBridge の文法では合致しない（必ず配列）
            _ => false,
        }
    };
    has("source", "aws.cloudwatch") && has("detail-type", "CloudWatch Alarm State Change")
}

/// この Alarm の状態変化を受けて Lambda を呼ぶ経路（docs/68 §2 ① 論点3）。
///
/// 受け手として認める条件は5つすべて（2026-09-08 利用者決定）:
///
/// | 1 | `AWS::Events::Rule` であること |
/// |---|---|
/// | 2 | `EventPattern.source` に `aws.cloudwatch` |
/// | 3 | `EventPattern.detail-type` に `CloudWatch Alarm State Change` |
/// | 4 | `EventPattern.resources[*]` が対象 Alarm の `Arn` を参照している |
/// | 5 | `Targets` の少なくとも1つが Lambda へ解決する |
///
/// 5条件は実物より狭い（実物では `resources` を省いて全アラームを受けられる）。それを
/// 「受け手なし」とは言わず、有効だが対象外の経路として扱う（docs/68 §2 ⑦。判定は [`alarm_problems`]）。
///
/// 同じ規則が同じ関数を2回指していれば2本返る——`Targets` は在るものへ全部配る
/// （`FanOut::PerSetting` と同じ判断）。並びは `(規則, 関数)` の昇順で安定させる。
pub fn alarm_deliveries(
    props: &crate::IaCProperties,
    alarm: &crate::LogicalId,
) -> Vec<AlarmDelivery> {
    use crate::relation::{ReferenceTarget, derive_references};
    let refs = derive_references(props);
    let type_of = |id: &crate::LogicalId| props.get(id).map(|r| r.cfn_type.clone());
    let mut out = Vec::new();
    for (rule_id, rule) in props.iter() {
        // 条件1
        if rule.cfn_type != "AWS::Events::Rule" {
            continue;
        }
        // 条件2・3
        let Some(pattern) = rule.props().and_then(|b| b.get("EventPattern")) else {
            continue;
        };
        if !selects_alarm_state_change(pattern) {
            continue;
        }
        // 条件4——添字は問わない（`resources[0]` でも `resources[3]` でもよい）
        let watches = refs.iter().any(|r| {
            &r.from_logical_id == rule_id
                && r.property_path.starts_with("EventPattern.resources[")
                && r.to == ReferenceTarget::Resource(alarm.clone())
        });
        if !watches {
            continue;
        }
        // 条件5——Lambda へ解けるものだけ（SQS を指していても、この経路では数えない）
        for r in refs.iter().filter(|r| &r.from_logical_id == rule_id) {
            if !r.property_path.starts_with("Targets[") || !r.property_path.ends_with(".Arn") {
                continue;
            }
            let ReferenceTarget::Resource(target) = &r.to else {
                continue;
            };
            if type_of(target).as_deref() != Some("AWS::Lambda::Function") {
                continue;
            }
            out.push(AlarmDelivery {
                rule: rule_id.clone(),
                target: target.clone(),
            });
        }
    }
    out.sort();
    out
}

/// 見張るものの問題（[docs/68](../../../docs/68-cloudwatch.md) §2 ⑦）。
///
/// 2つを分ける（2026-09-08 利用者決定）——1つのコードで文言だけ変えると、絞り込みで区別できない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlarmProblem {
    /// 受け手が本当に無い——5条件を満たす規則が1本も無い。
    NoDeliveringRule,
    /// 有効だが、このシミュレーションの対象外の経路が在る。
    /// 誤りではない——実物では届く。こちらが追っていないだけ。
    OutOfScopePath,
}

impl AlarmProblem {
    /// 人へ出す1行（2026-09-08 利用者が文言を指定）。
    ///
    /// 受け手なしの文言は EventBridge 経路に限った言い方にしてある——「誰も受けていません」だと
    /// `AlarmActions` の直接経路を誤って「受け手なし」と呼ぶ。
    pub fn note(self) -> &'static str {
        match self {
            AlarmProblem::NoDeliveringRule => {
                "このAlarmの状態変更をLambdaへ届けるEventBridgeルールがありません"
            }
            AlarmProblem::OutOfScopePath => {
                "この設定は保持されますが、現在のシミュレーションには反映されません"
            }
        }
    }
}

/// この規則は、アラームの状態変化を「全部」受けるか（`resources` を省いた形）。
///
/// 実物では有効（全アラームの状態変化が届く）が、本作は経路として数えない
/// （docs/68 §2 ① 論点3 の条件4）ので、「有効だが対象外」として人へ伝える。
fn catches_every_alarm(rule: &crate::IaCResource) -> bool {
    let Some(pattern) = rule.props().and_then(|b| b.get("EventPattern")) else {
        return false;
    };
    if !selects_alarm_state_change(pattern) {
        return false;
    }
    let crate::CfnValue::Map(map) = pattern else {
        return false;
    };
    // `resources` が無い＝絞っていない
    !map.contains_key("resources")
}

/// この見張るものの問題（docs/68 §2 ⑦）。並びは [`AlarmProblem`] の宣言順。
///
/// 「受けている規則が在るか」は正本全体を見るので、`rule_problems` のような単体関数にできない。
/// 2つは同時に立ちうる——`AlarmActions` を書いてあり、かつ5条件の規則が無いとき、どちらも事実。
pub fn alarm_problems(props: &crate::IaCProperties, alarm: &crate::LogicalId) -> Vec<AlarmProblem> {
    let Some(res) = props.get(alarm) else {
        return Vec::new();
    };
    if res.cfn_type != "AWS::CloudWatch::Alarm" {
        return Vec::new();
    }
    let mut out = Vec::new();
    if alarm_deliveries(props, alarm).is_empty() {
        out.push(AlarmProblem::NoDeliveringRule);
    }
    // 直接経路（`AlarmActions` / `OKActions` / `InsufficientDataActions`）。
    // 中身は問わない（SNS でも Lambda でも、このシムは追っていない）
    let has_direct = ["AlarmActions", "OKActions", "InsufficientDataActions"]
        .iter()
        .any(|k| {
            matches!(
                res.props().and_then(|b| b.get(*k)),
                Some(crate::CfnValue::List(items)) if !items.is_empty()
            )
        });
    // 全アラームを受ける規則——絞っていないので、このアラームにも届く
    let caught_by_catch_all = props
        .iter()
        .any(|(_, r)| r.cfn_type == "AWS::Events::Rule" && catches_every_alarm(r));
    if has_direct || caught_by_catch_all {
        out.push(AlarmProblem::OutOfScopePath);
    }
    out
}
