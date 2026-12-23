//! プロパティ間の依存の検証（docs/18 §5.2）。
//!
//! 「FIFO キューなら名前が `.fifo` で終わる」はどのプロパティの型にも書けないが、守らないと
//! 実物では作れない。検証しないと「import できるが export するとデプロイできない」テンプレートが
//! できる（docs/17 §3 の T1）。
//!
//! # 決められないものを違反にしない
//!
//! ```jsonc
//! { "FifoQueue": { "Ref": "UseFifo" }, "ContentBasedDeduplication": true }
//! ```
//!
//! これは有効な CFn で、FIFO かどうかはデプロイ時に決まる。違反にすると参照式を第一級で
//! 保持する設計（docs/17 §5）と衝突する。そこで結果を違反（[`DepViolation`]）と
//! 保留（[`DepDeferred`]）に分ける——保留は「こちらでは判定できない」で、黙って通すのとも
//! 違反とも違う（docs/17 §7）。
//!
//! 入れるのは台帳の判断から出た規則だけ（いまは SQS の3つ）。根拠のない依存を書くと
//! 実物より厳しい検証になる。

use crate::cfn::{CfnValue, PropertyBag};

/// 依存を満たしていない箇所。どのプロパティが原因かまで言う（でないと直しようがない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepViolation {
    /// FIFOキューなのに名前が `.fifo` で終わっていない
    FifoNameSuffix { name: String },
    /// FIFO専用のプロパティなのに `FifoQueue` が true でない
    FifoOnlyProperty { property: &'static str },
    /// FIFO専用のプロパティが在るのに `FifoQueue` 自体が書かれていない
    FifoQueueUnset { property: &'static str },
}

impl std::fmt::Display for DepViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DepViolation::FifoNameSuffix { name } => write!(
                f,
                "FIFOキューの名前は .fifo で終わる必要がある（実際: {name:?}）"
            ),
            DepViolation::FifoOnlyProperty { property } => write!(
                f,
                "{property} は FIFOキュー専用（FifoQueue=true のときだけ設定できる）"
            ),
            DepViolation::FifoQueueUnset { property } => write!(
                f,
                "{property} が設定されているのに FifoQueue が書かれていない\
                 （実物では作れない構成）"
            ),
        }
    }
}

impl std::error::Error for DepViolation {}

/// こちらでは判定できない箇所。違反ではないが、黙って通すのとも違う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepDeferred {
    /// 判定したかったプロパティ
    pub property: &'static str,
    /// なぜ決められないか
    pub reason: DeferReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeferReason {
    /// 判定に要るプロパティが参照式や組み込み関数で、デプロイ時にしか決まらない
    DecidedAtDeployTime { by: &'static str },
    /// 判定に要るプロパティが想定外の形（真偽値でも文字列でもない）。
    /// 型の検査は担当外だが、黙って通さず保留にする
    UnexpectedShape { of: &'static str },
}

impl std::fmt::Display for DepDeferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.reason {
            DeferReason::DecidedAtDeployTime { by } => write!(
                f,
                "{} は検証できない（{by} がデプロイ時に決まる参照式）",
                self.property
            ),
            DeferReason::UnexpectedShape { of } => {
                write!(f, "{} は検証できない（{of} が想定外の形）", self.property)
            }
        }
    }
}

/// 依存検証の結果。空の `violations` は「問題なし」ではない——`deferred` が在れば
/// 判定できなかったものが在る。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DepReport {
    pub violations: Vec<DepViolation>,
    pub deferred: Vec<DepDeferred>,
}

impl DepReport {
    /// 違反も保留も無い（確実に問題なし）。
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty() && self.deferred.is_empty()
    }
}

/// `AWS::SQS::Queue` の FIFO 専用プロパティ（docs/18 §5.2）。
const FIFO_ONLY: [&str; 3] = [
    "ContentBasedDeduplication",
    "DeduplicationScope",
    "FifoThroughputLimit",
];

/// 真偽値の4値。`Option<bool>` だと「未設定」と「決められない」が同じになる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tri {
    Yes,
    No,
    /// 書かれていない
    Unset,
    /// 参照式など、静的に決められない
    Unknown,
}

/// 真偽値として読む。
///
/// `"true"` / `"false"` も真偽値として扱う——既知スキーマで真偽型と確定した箇所は
/// `"true"` ≡ `true`（docs/17 §3）。
fn read_bool(v: Option<&CfnValue>) -> Tri {
    match v {
        None => Tri::Unset,
        Some(CfnValue::Bool(true)) => Tri::Yes,
        Some(CfnValue::Bool(false)) => Tri::No,
        Some(CfnValue::Str(s)) if s.eq_ignore_ascii_case("true") => Tri::Yes,
        Some(CfnValue::Str(s)) if s.eq_ignore_ascii_case("false") => Tri::No,
        // 参照式も読めない形も「決められない」。false とみなすと FIFO 専用プロパティを誤って弾く
        Some(_) => Tri::Unknown,
    }
}

/// リソース1つぶんの依存を検証する。台帳に規則が無い型は何も言わない。
/// 最初の1件で止めない——直したら別のエラーが出る、を繰り返させない。
pub fn check(cfn_type: &str, props: &PropertyBag) -> DepReport {
    match cfn_type {
        "AWS::SQS::Queue" => check_sqs_queue(props),
        _ => DepReport::default(),
    }
}

fn check_sqs_queue(props: &PropertyBag) -> DepReport {
    let mut out = DepReport::default();
    let fifo = read_bool(props.get("FifoQueue"));

    // 規則1: FifoQueue=true なら QueueName は .fifo で終わる。
    // 名前の未指定は合法——CFn が自動で付ける（そのとき .fifo も付く）
    if fifo == Tri::Yes {
        match props.get("QueueName") {
            Some(CfnValue::Str(name)) if !name.ends_with(".fifo") => {
                out.violations
                    .push(DepViolation::FifoNameSuffix { name: name.clone() });
            }
            Some(CfnValue::Str(_)) | None => {}
            // `{"Fn::Sub": "${env}-orders"}` のような名前は綴りが分からない
            Some(_) => out.deferred.push(DepDeferred {
                property: "QueueName",
                reason: DeferReason::DecidedAtDeployTime { by: "QueueName" },
            }),
        }
    }

    // 規則2・3: FIFO専用プロパティは FifoQueue=true のときだけ。
    // 「false」と「書かれていない」は直し方が違うので分けて報告する
    // （前者は消すか true にする、後者は FifoQueue を足す）
    for property in FIFO_ONLY {
        if !props.contains_key(property) {
            continue;
        }
        match fifo {
            Tri::Yes => {}
            Tri::No => out
                .violations
                .push(DepViolation::FifoOnlyProperty { property }),
            Tri::Unset => out
                .violations
                .push(DepViolation::FifoQueueUnset { property }),
            // 参照式は違反にしない（docs/17 §5）
            Tri::Unknown => out.deferred.push(DepDeferred {
                property,
                reason: shape_reason(props.get("FifoQueue")),
            }),
        }
    }

    // FIFOかどうかが決まらないなら、名前の規則も判定できない
    if fifo == Tri::Unknown && props.contains_key("QueueName") {
        out.deferred.push(DepDeferred {
            property: "QueueName",
            reason: shape_reason(props.get("FifoQueue")),
        });
    }
    out
}

fn shape_reason(fifo: Option<&CfnValue>) -> DeferReason {
    match fifo {
        Some(CfnValue::Expr(_)) => DeferReason::DecidedAtDeployTime { by: "FifoQueue" },
        _ => DeferReason::UnexpectedShape { of: "FifoQueue" },
    }
}
