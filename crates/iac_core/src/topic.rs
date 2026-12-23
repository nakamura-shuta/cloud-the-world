//! 配るトピックを正本から読む（docs/57 §6・§4.4）。
//!
//! # `rule` と同じ形にしたが、同じ関数にはしない
//!
//! `AWS::Events::Rule` と `AWS::SNS::Topic` は「配るもの」という Role は同じだが、
//! 配り先の決まり方が逆:
//!
//! | `Events::Rule` | 規則が `Targets` に配り先を書く |
//! |---|---|
//! | `SNS::Topic` | 購読側が申し込む（トピックは自分の配り先を知らないことがある） |
//!
//! だから [`crate::rule::rule_problems`] は1リソースだけ見れば済むが、こちらは正本全体が要る。
//!
//! 返すのは事実だけ。印を出すか（置いた直後の空のトピックにまで出すか）はゲーム側の方針
//! （docs/55 §6.1.2 と同じ分け方）。

use crate::cfn::{CfnValue, LogicalId};
use crate::flow::SUBSCRIPTION_PROTOCOLS;
use crate::model::IaCProperties;

/// トピックの型。
pub const TOPIC_TYPE: &str = "AWS::SNS::Topic";
/// 購読の型（別リソースとして書いた購読）。
pub const SUBSCRIPTION_TYPE: &str = "AWS::SNS::Subscription";

/// トピックが思ったとおりに配らないという事実（docs/57 §6）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum TopicProblem {
    /// 購読が1件も無い（建てただけ）。`Topic` にはスキーマ上の必須が無いので正当に書ける形で、
    /// `Events::Rule` の `NoTargets` と同じ立場。
    DeliversToNothing,
    /// 購読は在るが、盤面のどれにも届かない（メール・HTTP・外部 ARN だけ）。
    ///
    /// 誤りではない（実物では動く）が言う——線が1本も出ないので、黙っていると
    /// 取り込みが壊れていると読まれる。
    OnlyOffBoard,
    /// FIFO なのに名前が `.fifo` で終わっていない——実物では作れない（公式）。
    /// `TopicName` が書かれているときだけ言う（省略すると CFn が論理 ID から作る）。
    FifoNameMissingSuffix,
    /// FIFO なのに SQS 以外へ配ろうとしている——実物では作れない（§4.3）。
    ///
    /// 公式: *"Only Amazon SQS queues can receive notifications from an
    /// Amazon SNS FIFO topic."* CFn のスキーマでは表せない制約なので書けてしまう。
    FifoDeliversOffQueue {
        /// 書かれていた `Protocol`（`lambda` / `email` …）
        protocol: String,
    },
}

impl TopicProblem {
    /// 人へ出す1行。
    pub fn note(&self) -> String {
        match self {
            TopicProblem::DeliversToNothing => {
                "配る先がありません（購読が1件もありません）".to_string()
            }
            TopicProblem::OnlyOffBoard => {
                "購読先が盤面の外だけです（実物では配信されますが、線は出ません）".to_string()
            }
            TopicProblem::FifoNameMissingSuffix => {
                "FIFO トピックの名前は .fifo で終わる必要があります（公式の要件）".to_string()
            }
            TopicProblem::FifoDeliversOffQueue { protocol } => format!(
                "FIFO トピックは SQS へしか配れません（Protocol: {protocol} が書かれています）"
            ),
        }
    }
}

/// 1つのトピックの購読を、書き方2通り（入れ子と別リソース）とも集める（docs/57 §4.1）。
/// 片方だけ読むと「繋がっているのに線が出ない」。
/// `Protocol` が読めないものは `None` で持つ（参照は解決しない・docs/17 §5）。
pub fn subscriptions_of(props: &IaCProperties, topic: &LogicalId) -> Vec<Subscription> {
    let mut out = Vec::new();
    let one = |protocol: Option<String>, endpoint: Option<CfnValue>| Subscription {
        reach: reach_of(props, protocol.as_deref(), endpoint.as_ref()),
        protocol,
        endpoint,
    };
    // --- 入れ子（`Topic.Subscription[*]`）---
    if let Some(CfnValue::List(items)) = props
        .get(topic)
        .filter(|r| r.cfn_type == TOPIC_TYPE)
        .and_then(|r| r.props())
        .and_then(|b| b.get("Subscription"))
    {
        for item in items {
            let CfnValue::Map(m) = item else { continue };
            out.push(one(
                string_of(m.get("Protocol")),
                m.get("Endpoint").cloned(),
            ));
        }
    }
    // --- 別リソース（`AWS::SNS::Subscription`）---
    // `TopicArn` がこのトピックを指しているものだけ。宛先の解決は
    // `crate::relation::derive_references` の1本（`Ref` と `GetAtt` の違いも、正本に居ないものの扱いも
    // あちらが知っている）。ここへ写すと片方だけ直す事故になる。
    let refs = crate::relation::derive_references(props);
    for (id, res) in props.iter() {
        if res.cfn_type != SUBSCRIPTION_TYPE {
            continue;
        }
        let Some(bag) = res.props() else { continue };
        let points_here = refs.iter().any(|r| {
            &r.from_logical_id == id
                && r.property_path == "TopicArn"
                && r.to == crate::relation::ReferenceTarget::Resource(topic.clone())
        });
        if !points_here {
            continue;
        }
        out.push(one(
            string_of(bag.get("Protocol")),
            bag.get("Endpoint").cloned(),
        ));
    }
    out
}

/// この購読は盤面へ届くか。
///
/// `Protocol` だけでは決まらない（`Protocol: sqs` でも生の ARN＝別スタックのキューを指しうる）。
/// 「外だ」と「決められない」を混ぜない（docs/17 §5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    /// 盤面のリソースを指している。
    ///
    /// 型が `Protocol` と合っているかは見ない——[`crate::flow::MismatchedProtocol`] が別に報せる。
    /// ここでも判定すると、同じ誤りが2つの枠で二重に出る。
    OnTheBoard,
    /// 盤面の外——メール・HTTP・SMS、生の ARN、解決しない参照。誤りではなく、線にしないだけ。
    OffTheBoard,
    /// 決められない——`Protocol` が参照、`Endpoint` が書かれていない。
    /// 「外だ」と言い切ると、参照で渡している構成に嘘を言う。
    Undetermined,
}

fn reach_of(props: &IaCProperties, protocol: Option<&str>, endpoint: Option<&CfnValue>) -> Reach {
    // `Protocol` が読めなければ、宛先を見ても決められない
    let Some(protocol) = protocol else {
        return Reach::Undetermined;
    };
    if !SUBSCRIPTION_PROTOCOLS
        .iter()
        .any(|(name, _)| *name == protocol)
    {
        // `email` / `https` / `sms` / `firehose`——盤面に受ける Role が無い
        return Reach::OffTheBoard;
    }
    let Some(endpoint) = endpoint else {
        return Reach::Undetermined;
    };
    // 参照が無い＝生の文字列（別スタックの ARN）なら外。参照が在るなら正本に居るかで決まる
    // （解決は `crate::relation` の規則に合わせる）
    let refs = endpoint.references_with_path();
    if refs.is_empty() {
        return Reach::OffTheBoard;
    }
    let on_board = refs.iter().any(|(_, r)| match r {
        crate::cfn::Reference::Name(n) => {
            crate::cfn::LogicalId::parse(n.as_str()).is_ok_and(|id| props.contains(&id))
        }
        crate::cfn::Reference::Attribute { logical_id, .. } => props.contains(logical_id),
    });
    if on_board {
        Reach::OnTheBoard
    } else {
        Reach::OffTheBoard
    }
}

/// 購読1件ぶん（書き方2通りを同じ形へ揃えたもの）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    /// 読めなければ `None`（`Ref` / 書かれていない）
    pub protocol: Option<String>,
    /// 宛先の値そのまま（解決しない）
    pub endpoint: Option<CfnValue>,
    /// 盤面へ届くか。`Protocol` と `Endpoint` の両方を見ないと決まらないので、
    /// 正本を持っている収集の場で1度だけ決める（読む側に解決させない）。
    pub reach: Reach,
}

fn string_of(v: Option<&CfnValue>) -> Option<String> {
    match v {
        Some(CfnValue::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

/// トピックとして壊れている・何も配らないを並べる（docs/57 §6）。
///
/// `AWS::SNS::Topic` 以外は空——呼び出し側で型を絞らせない（[`crate::rule::rule_problems`] と同じ規律）。
pub fn topic_problems(props: &IaCProperties, topic: &LogicalId) -> Vec<TopicProblem> {
    let Some(res) = props.get(topic).filter(|r| r.cfn_type == TOPIC_TYPE) else {
        return Vec::new();
    };
    let bag = res.props();
    let get = |name: &str| bag.and_then(|b| b.get(name));
    let subs = subscriptions_of(props, topic);
    let mut out = Vec::new();

    if subs.is_empty() {
        out.push(TopicProblem::DeliversToNothing);
    } else if subs.iter().all(|s| s.reach == Reach::OffTheBoard) {
        // 1件でも盤面へ届く（線が出る）か、`Undetermined` が1つでも在れば言わない
        out.push(TopicProblem::OnlyOffBoard);
    }

    // `FifoTopic` は真偽値でも文字列でも書ける（CFn は両方受ける）
    let is_fifo = match get("FifoTopic") {
        Some(CfnValue::Bool(b)) => *b,
        Some(CfnValue::Str(s)) => s == "true",
        // 参照は辿らないので FIFO とは言わない
        _ => false,
    };
    if is_fifo {
        // 書かれているときだけ（省略すれば CFn が論理 ID から作る）
        if let Some(CfnValue::Str(name)) = get("TopicName")
            && !name.ends_with(".fifo")
        {
            out.push(TopicProblem::FifoNameMissingSuffix);
        }
        for s in &subs {
            // 読めない `Protocol` は咎めない（参照で渡している構成が在る）
            if let Some(p) = &s.protocol
                && p != "sqs"
            {
                out.push(TopicProblem::FifoDeliversOffQueue {
                    protocol: p.clone(),
                });
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

// =============================================================================
// `FilterPolicy` の要約（docs/57 §4.4）
// =============================================================================

/// `FilterPolicy` を読んだ1行（docs/57 §4.4）。
///
/// `rule::PatternSummary` と同じ姿だが同じ関数にしない——文法が別物（あちらの `EventPattern` は
/// イベントの構造に重ねる入れ子、こちらは「属性名 → 許す値の並び」の平たい表）。
///
/// 合致判定はしない（何で絞っているかを1行で見せるだけ）。フィルタが在っても発火は最大1倍のまま（近似）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterSummary {
    /// 書かれていない。
    None,
    /// 読めた。属性名だけ（値まで出すと1行に入らない）。
    Read {
        /// 昇順（書いた順は保持しない。要約は並べ替えてよい）
        attributes: Vec<String>,
    },
    /// 読めない（`Ref` / 文字列で埋め込まれている）。黙って「無い」と言わない。
    Unreadable,
}

impl FilterSummary {
    /// 人へ出す1行。
    pub fn line(&self) -> String {
        match self {
            FilterSummary::None => "フィルタなし（届いたものは全部配ります）".to_string(),
            FilterSummary::Read { attributes } if attributes.is_empty() => {
                // 空の `{}` は公式では何も合致しないが、シムは `FilterPolicy` を評価しないので
                // 予測では流れる。どちらの事実も書く。シムを止めないのは、docs/57 §4.4 で
                // 「中身では分岐しない」と決めてあるため（空だけ特別扱いすると、効くかどうかが構成ごとに変わる）。
                "空のフィルタです（実物では何も配られません。予測では絞り込みを見ていないので流れます）"
                    .to_string()
            }
            FilterSummary::Read { attributes } => format!(
                "{} で絞ります（予測では絞り込みを見ていないので、実物より多く流れることがあります）",
                attributes.join(" / ")
            ),
            FilterSummary::Unreadable => "フィルタを読めません（参照で渡されています）".to_string(),
        }
    }
}

/// `FilterPolicy` の値を1行に畳む。
pub fn summarize_filter(value: Option<&CfnValue>) -> FilterSummary {
    match value {
        None => FilterSummary::None,
        Some(CfnValue::Map(m)) => FilterSummary::Read {
            attributes: {
                let mut v: Vec<String> = m.keys().cloned().collect();
                v.sort();
                v
            },
        },
        // 文字列で書かれた JSON も在るが parse しない（docs/17 §5）——間違って読むより「読めない」と言う
        Some(_) => FilterSummary::Unreadable,
    }
}
