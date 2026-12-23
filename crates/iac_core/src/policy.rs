//! IAM ポリシー本文の1行要約（docs/55 §7）。
//!
//! 構造を解釈する責任は負わない。往復は [`crate::cfn::CfnValue`] の opaque 保持で守っており、
//! ここは読む手掛かりを1行出すだけ。`Statement` を表で見せるのは v1 ではやらない
//! （`NotAction` / `Condition` / `Principal` の5形まで読むことになる。docs/55 §12）。
//!
//! # 読めなければ「読めません」と言う
//!
//! 推測で数えない。IAM の文法は揺れる:
//!
//! - `Statement` は単一オブジェクトでも配列でもよい
//! - `Action` は文字列でも配列でもよい
//! - `NotAction` / `NotResource` という裏返しの形が在る
//! - ポリシー全体が文字列で埋め込まれていることもある（`Fn::Sub` の中など）
//!
//! ⚠️ 数えられなかったものを 0 と出すと「許可0件」という嘘になる——
//! [`PolicySummary::Unreadable`] で読めなかったと言う。

use crate::cfn::CfnValue;

/// ポリシー本文を1行にしたもの。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicySummary {
    /// 読めた。
    Read {
        /// `Statement` の数
        statements: usize,
        /// `Effect: Allow` の数
        allow: usize,
        /// `Effect: Deny` の数
        deny: usize,
        /// 主な `Action`（先頭のいくつか。全部は出さない）
        actions: Vec<String>,
        /// `NotAction` / `NotResource` が在るか——裏返しの形は意味が逆なので、
        /// 数だけ見て「許可2件」と読むと取り違える
        has_negation: bool,
    },
    /// 読めなかった（形が違う・文字列で埋め込まれている）。
    Unreadable,
}

/// 1行に出す `Action` の数（多いと行が伸びて他の項目を押し出す）。
const SHOWN_ACTIONS: usize = 3;

impl PolicySummary {
    /// 画面に出す1行（docs/55 §7）。
    ///
    /// `※` で始め、値そのものではなく注記であることを字で示す（`reproducible_note` と同じ扱い）。
    pub fn line(&self) -> String {
        match self {
            // 「0件」と言わず、読めなかったことを言う
            PolicySummary::Unreadable => {
                "※ 中身を読めませんでした（そのまま保持しています）".into()
            }
            PolicySummary::Read {
                statements,
                allow,
                deny,
                actions,
                has_negation,
            } => {
                let mut s = format!("※ {statements}文・許可{allow}・拒否{deny}");
                if !actions.is_empty() {
                    s.push('・');
                    s.push_str(&actions.join(" "));
                }
                if *has_negation {
                    // 裏返しの形が在ることは必ず言う
                    s.push_str("・⚠️ NotAction/NotResource あり");
                }
                s
            }
        }
    }
}

/// ポリシー本文を要約する（純関数）。
///
/// `Fn::Sub` などの式が入っていたら読まない——式は解決しないと決めてあり（docs/17 §5）、
/// 中身が確定していない。
pub fn summarize(value: &CfnValue) -> PolicySummary {
    let CfnValue::Map(doc) = value else {
        // 文字列で埋め込まれた形も在るが、JSON として解釈し直さない
        return PolicySummary::Unreadable;
    };
    let Some(statement) = doc.get("Statement") else {
        return PolicySummary::Unreadable;
    };
    // 単一オブジェクトと配列の両方を受ける（IAM の文法）
    let items: Vec<&CfnValue> = match statement {
        CfnValue::List(items) => items.iter().collect(),
        CfnValue::Map(_) => vec![statement],
        _ => return PolicySummary::Unreadable,
    };
    if items.is_empty() {
        return PolicySummary::Unreadable;
    }

    let mut allow = 0usize;
    let mut deny = 0usize;
    let mut actions: Vec<String> = Vec::new();
    let mut has_negation = false;
    for item in &items {
        let CfnValue::Map(st) = item else {
            // 1文でも読めなければ全体を読めなかったことにする
            // （読めたぶんだけ数えると、実際より少ない数を出す）
            return PolicySummary::Unreadable;
        };
        match st.get("Effect") {
            Some(CfnValue::Str(e)) if e == "Allow" => allow += 1,
            Some(CfnValue::Str(e)) if e == "Deny" => deny += 1,
            // `Effect` が無い・式である・知らない字
            _ => return PolicySummary::Unreadable,
        }
        if st.contains_key("NotAction") || st.contains_key("NotResource") {
            has_negation = true;
        }
        // `Action` は文字列でも配列でもよく、無い形も在る（`NotAction` のとき）
        match st.get("Action") {
            Some(CfnValue::Str(a)) => push_action(&mut actions, a),
            Some(CfnValue::List(list)) => {
                for a in list {
                    match a {
                        CfnValue::Str(a) => push_action(&mut actions, a),
                        // 式が1つでも混ざったら読めない（上の1文と同じ規律）
                        _ => return PolicySummary::Unreadable,
                    }
                }
            }
            None => {}
            // 式が来たら読まない
            Some(_) => return PolicySummary::Unreadable,
        }
    }
    PolicySummary::Read {
        statements: items.len(),
        allow,
        deny,
        actions,
        has_negation,
    }
}

/// 重複を出さない（`s3:GetObject` が3文に出ても1度）。
fn push_action(actions: &mut Vec<String>, a: &str) {
    if actions.len() >= SHOWN_ACTIONS || actions.iter().any(|x| x == a) {
        return;
    }
    actions.push(a.to_string());
}

/// この行がポリシー本文か（docs/55 §7）。
///
/// プロパティ名で決める——台帳の型は `object|string` で、ポリシーかどうかを型からは引けない。
pub fn is_policy_document(property: &str) -> bool {
    matches!(
        property,
        "PolicyDocument" | "AssumeRolePolicyDocument" | "Policy"
    )
}
