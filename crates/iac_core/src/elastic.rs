//! 正本の台数を読む（docs/43 段1）。
//!
//! - これは上書きではなく導出——[docs/25](../../../docs/25-simulation-inputs.md) の三層
//!   （正本 / 導出 / 上書き）のうち導出で、`SimOverrides` には入れない（あちらはカタログの
//!   バリアント指名だけを持つ・docs/43 §5.4）。
//! - カタログを知らない。読むだけで既定へ倒さない（カタログ値を当てるのは呼び側）——ここで倒すと
//!   「読めなかった」と「既定と同じ値だった」が区別できなくなる。
//! - v1 は ASG の `MinSize` / `MaxSize` / `DesiredCapacity` だけ（docs/43 §5.1）。
//!   `AWS::ECS::Service` の `DesiredCount` はタスク数で「台数の範囲」と一対一にならないので入れない。
//!
//! # `Min` と `Max` は一組
//!
//! 片方だけ正本・もう片方だけカタログ、という混ぜ方をしない（docs/43 §5.5）——
//! 「正本の `MinSize: 5`」と「カタログの `max_units: 6`」の組は誰も書いていない設定になる。

use crate::cfn::{CfnValue, PropertyBag};
use crate::model::IaCResource;

/// この段が読む唯一の型（docs/43 §5.1）。
pub const AUTO_SCALING_GROUP: &str = "AWS::AutoScaling::AutoScalingGroup";

const MIN_SIZE: &str = "MinSize";
const MAX_SIZE: &str = "MaxSize";
const DESIRED_CAPACITY: &str = "DesiredCapacity";

/// 正本から読めた台数。カタログの値は入っていない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedElastic {
    /// 台数の範囲（一組で決まる）
    pub range: Range,
    /// 開始台数の宣言（範囲内かの判定は [`start_units`]）
    pub desired: Desired,
}

/// 台数の範囲。一組で決まる（docs/43 §5.5）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Range {
    /// 両方が数として読めて `min <= max` のときだけ
    FromSource { min: u32, max: u32 },
    /// 範囲ぜんぶをカタログ値へ戻す（理由つき）
    UseCatalog(RangeProblem),
}

/// 範囲を正本から採れなかった理由。どれも黙って既定へ落ちないために在る。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeProblem {
    /// キーが無い（片方だけ在っても混ぜないので、その旨も持つ）
    Missing {
        /// 無かったほう（両方無ければ `MinSize`）
        property: &'static str,
        /// もう片方は在ったか（在ったのに使わないことを言うため）
        other_present: bool,
    },
    /// 参照式・組み込み関数（`{"Ref": …}` / `Fn::If` 等）。推測しない
    Expression { property: &'static str },
    /// 数として読めない（真偽値・配列・`"two"` 等）
    NotACount { property: &'static str, raw: String },
    /// `min > max`——テンプレートとして成立しない
    Inverted { min: u32, max: u32 },
    /// 正本としては正しいが、シムで表せない。いまは `0..0` だけ。
    ///
    /// 台数0まで落とし切った ASG は CFn として正しいが、`sim_core::catalog::Elastic` は
    /// `max_units > 0` を不変条件にしている（0台で回るノードは盤面に置けない）。
    /// `MinSize: 1, MaxSize: 0` はここではなく [`Self::Inverted`]（成立しないほうが先）。
    /// `min: 0, max: 1` は有効。
    Unrepresentable { min: u32, max: u32 },
}

/// `DesiredCapacity` の宣言。範囲内かはここでは見ない（範囲が要る）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Desired {
    /// キーが無い。異常ではない（追加の報せを出さない）
    Unspecified,
    /// 数として読めた
    Declared(u32),
    /// 参照式・数でない。推測しない
    Unreadable(DesiredProblem),
}

/// `DesiredCapacity` を読めなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesiredProblem {
    /// 参照式・組み込み関数
    Expression,
    /// 数として読めない
    NotACount { raw: String },
}

/// 開始台数と、その理由（[`start_units`] の結果）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// 実際に何台で始めるか
    pub units: u32,
    pub why: StartReason,
}

/// 開始台数がどう決まったか。「再現した」と言えるのは [`Self::FromSource`] だけ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartReason {
    /// `DesiredCapacity` が無かったので範囲の下限で始めた。追加の報せは要らない
    NoDesired,
    /// 正本の `DesiredCapacity` で始めた
    FromSource,
    /// 使えなかったので下限で始めた——理由を必ず出し、「正本の Desired を再現した」とは言わない
    /// （docs/43 §5.5）。
    MinBecause(DesiredUnusable),
}

/// 下限で始めた理由（画面に出す）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesiredUnusable {
    /// 参照式・数でない
    Unreadable(DesiredProblem),
    /// 範囲の外。丸めない（実物が受け付けない値を勝手に有効化しない）
    OutOfRange { declared: u32, min: u32, max: u32 },
}

/// 正本の1リソースから台数を読む。ASG 以外は `None`（docs/43 §5.1）。
///
/// `Properties` が無い ASG は `None` ではなく「読めなかった」を返す——範囲をカタログへ戻す判断が要る。
pub fn derive(resource: &IaCResource) -> Option<DerivedElastic> {
    if resource.cfn_type != AUTO_SCALING_GROUP {
        return None;
    }
    Some(DerivedElastic {
        range: read_range(resource.props()),
        desired: read_desired(resource.props()),
    })
}

/// 開始台数を決める（docs/43 §5.5 の3ケース）。
///
/// 有効な範囲は呼び側が渡す（正本から採れたならその値、戻したならカタログの値）。
/// ここが「導出した開始台数」の一本化された定義。
///
/// | `DesiredCapacity` | 開始台数 | |
/// |---|---|---|
/// | 未指定 | `min` | 報せなし |
/// | 数として読めて範囲内 | その値 | `正本由来` |
/// | 参照式・数でない・範囲外 | `min` | 理由を出す |
pub fn start_units(desired: &Desired, min: u32, max: u32) -> Start {
    match desired {
        Desired::Unspecified => Start {
            units: min,
            why: StartReason::NoDesired,
        },
        Desired::Declared(n) if (min..=max).contains(n) => Start {
            units: *n,
            why: StartReason::FromSource,
        },
        // 範囲外は丸めない（`project_timeout` と同じ規律・docs/19 §7）
        Desired::Declared(n) => Start {
            units: min,
            why: StartReason::MinBecause(DesiredUnusable::OutOfRange {
                declared: *n,
                min,
                max,
            }),
        },
        Desired::Unreadable(p) => Start {
            units: min,
            why: StartReason::MinBecause(DesiredUnusable::Unreadable(p.clone())),
        },
    }
}

/// 両方読めたときだけ正本を採る（一組の規則）。
fn read_range(props: Option<&PropertyBag>) -> Range {
    let min = read_count(props, MIN_SIZE);
    let max = read_count(props, MAX_SIZE);
    match (min, max) {
        // ⚠️ 腕の順序が理由の正しさを決める——`MinSize: 1, MaxSize: 0` は「シムで表せない」より
        // 前に「範囲として成立しない」。
        // 1. `min > max` → `Inverted`
        // 2. `0..0` → `Unrepresentable`（`min <= max` を満たすので、下に置くと通ってしまう）
        // 3. それ以外 → `FromSource`
        (Reading::Value(min), Reading::Value(max)) if min > max => {
            Range::UseCatalog(RangeProblem::Inverted { min, max })
        }
        (Reading::Value(0), Reading::Value(0)) => {
            Range::UseCatalog(RangeProblem::Unrepresentable { min: 0, max: 0 })
        }
        (Reading::Value(min), Reading::Value(max)) => Range::FromSource { min, max },
        // 先に見つかった問題を出す（`MinSize` から見る）
        (Reading::Missing, other) => Range::UseCatalog(RangeProblem::Missing {
            property: MIN_SIZE,
            other_present: !matches!(other, Reading::Missing),
        }),
        (Reading::Expression, _) => {
            Range::UseCatalog(RangeProblem::Expression { property: MIN_SIZE })
        }
        (Reading::NotACount(raw), _) => Range::UseCatalog(RangeProblem::NotACount {
            property: MIN_SIZE,
            raw,
        }),
        (_, Reading::Missing) => Range::UseCatalog(RangeProblem::Missing {
            property: MAX_SIZE,
            other_present: true,
        }),
        (_, Reading::Expression) => {
            Range::UseCatalog(RangeProblem::Expression { property: MAX_SIZE })
        }
        (_, Reading::NotACount(raw)) => Range::UseCatalog(RangeProblem::NotACount {
            property: MAX_SIZE,
            raw,
        }),
    }
}

fn read_desired(props: Option<&PropertyBag>) -> Desired {
    match read_count(props, DESIRED_CAPACITY) {
        Reading::Value(n) => Desired::Declared(n),
        Reading::Missing => Desired::Unspecified,
        Reading::Expression => Desired::Unreadable(DesiredProblem::Expression),
        Reading::NotACount(raw) => Desired::Unreadable(DesiredProblem::NotACount { raw }),
    }
}

/// 1つのプロパティを台数として読んだ結果（内部）。
enum Reading {
    Value(u32),
    Missing,
    Expression,
    NotACount(String),
}

/// 文字列でも数値でも受ける——CFn のスキーマ上は `string` だが、実物のテンプレートは
/// `MinSize: 2` とも `MinSize: "2"` とも書く。片方だけ通すと、もう片方が黙って既定へ落ちる。
fn read_count(props: Option<&PropertyBag>, name: &str) -> Reading {
    let Some(value) = props.and_then(|p| p.get(name)) else {
        return Reading::Missing;
    };
    match value {
        CfnValue::Num(n) => parse_count(n.as_str()),
        CfnValue::Str(s) => parse_count(s),
        CfnValue::Expr(_) => Reading::Expression,
        CfnValue::Null => Reading::NotACount("null".to_string()),
        CfnValue::Bool(b) => Reading::NotACount(b.to_string()),
        CfnValue::List(_) => Reading::NotACount("配列".to_string()),
        CfnValue::Map(_) => Reading::NotACount("オブジェクト".to_string()),
    }
}

fn parse_count(raw: &str) -> Reading {
    // `u32` として読めるものだけ（負・小数・空白つきは読めない）。`"2.0"` を 2 に丸めない
    // ——実物が受け付けない書き方を有効化しない
    match raw.parse::<u32>() {
        Ok(n) => Reading::Value(n),
        Err(_) => Reading::NotACount(raw.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn asg(props: &[(&str, CfnValue)]) -> IaCResource {
        let bag: PropertyBag = props
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect();
        IaCResource::with_properties(AUTO_SCALING_GROUP, bag)
    }

    fn num(raw: &str) -> CfnValue {
        CfnValue::num(raw).expect("数値")
    }

    fn refer() -> CfnValue {
        CfnValue::reference("Param").expect("参照")
    }

    /// ASG 以外は読まない（docs/43 §5.1。ECS の `DesiredCount` も読まない）。
    #[test]
    fn nothing_but_an_auto_scaling_group_is_read() {
        let ecs = IaCResource::with_properties(
            "AWS::ECS::Service",
            BTreeMap::from([("DesiredCount".to_string(), num("4"))]),
        );
        assert_eq!(derive(&ecs), None);
    }

    /// 両方が数として読めれば正本を採る（文字列でも数値でも）。
    #[test]
    fn a_range_written_either_way_is_taken_from_the_source() {
        for max in [num("17"), CfnValue::Str("17".to_string())] {
            let r = derive(&asg(&[("MinSize", num("2")), ("MaxSize", max)])).expect("ASG");
            assert_eq!(r.range, Range::FromSource { min: 2, max: 17 });
        }
    }

    /// 片方が読めなければ範囲ぜんぶをカタログへ戻す（docs/43 §5.5）。
    /// 「正本の min ＋ カタログの max」は誰も書いていない組なので作らない。
    #[test]
    fn one_unreadable_side_sends_the_whole_range_back_to_the_catalog() {
        let cases: Vec<(&str, Vec<(&str, CfnValue)>)> = vec![
            ("MaxSize が無い", vec![("MinSize", num("2"))]),
            ("MinSize が無い", vec![("MaxSize", num("17"))]),
            (
                "MaxSize が参照式",
                vec![("MinSize", num("2")), ("MaxSize", refer())],
            ),
            (
                "MinSize が数でない",
                vec![
                    ("MinSize", CfnValue::Str("two".to_string())),
                    ("MaxSize", num("17")),
                ],
            ),
        ];
        for (name, props) in cases {
            let r = derive(&asg(&props)).expect("ASG");
            assert!(
                matches!(r.range, Range::UseCatalog(_)),
                "{name}: 範囲が正本のまま残った（混ざる）: {:?}",
                r.range
            );
        }
    }

    /// 片方が在ったことを持つ——「両方無い」と「片方だけ在る」は別の報せになる。
    #[test]
    fn a_missing_side_remembers_whether_the_other_was_there() {
        let only_min = derive(&asg(&[("MinSize", num("2"))])).expect("ASG");
        assert_eq!(
            only_min.range,
            Range::UseCatalog(RangeProblem::Missing {
                property: "MaxSize",
                other_present: true,
            })
        );
        let neither = derive(&asg(&[])).expect("ASG");
        assert_eq!(
            neither.range,
            Range::UseCatalog(RangeProblem::Missing {
                property: "MinSize",
                other_present: false,
            })
        );
    }

    /// `min > max` は成立しない——入れ替えない。
    #[test]
    fn an_inverted_range_is_not_silently_swapped() {
        let r = derive(&asg(&[("MinSize", num("9")), ("MaxSize", num("3"))])).expect("ASG");
        assert_eq!(
            r.range,
            Range::UseCatalog(RangeProblem::Inverted { min: 9, max: 3 })
        );
    }

    /// `0..0` は正本由来の有効範囲として返さない（CFn としては正しいが、
    /// `sim_core::catalog::Elastic` は `max_units > 0` が不変条件）。
    /// `min <= max` を満たすので、腕の順序を間違えると `FromSource` として通ってしまう。
    #[test]
    fn a_range_of_zero_to_zero_is_not_usable() {
        let r = derive(&asg(&[("MinSize", num("0")), ("MaxSize", num("0"))])).expect("ASG");
        assert_eq!(
            r.range,
            Range::UseCatalog(RangeProblem::Unrepresentable { min: 0, max: 0 })
        );
    }

    /// 上限0でも、下限がそれより大きければ「範囲として成立しない」が先——
    /// 理由を取り違えると画面が嘘を言う。
    #[test]
    fn an_upper_bound_of_zero_below_the_lower_bound_is_inverted_not_unrepresentable() {
        let r = derive(&asg(&[("MinSize", num("1")), ("MaxSize", num("0"))])).expect("ASG");
        assert_eq!(
            r.range,
            Range::UseCatalog(RangeProblem::Inverted { min: 1, max: 0 }),
            "⚠️ **理由が `Unrepresentable` になっている**——先に見るのは min > max"
        );
    }

    /// 上限1は有効——弾くのは上限が0のときだけ（下限0は拒まない）。
    #[test]
    fn a_lower_bound_of_zero_is_still_a_usable_range() {
        let r = derive(&asg(&[("MinSize", num("0")), ("MaxSize", num("1"))])).expect("ASG");
        assert_eq!(r.range, Range::FromSource { min: 0, max: 1 });
    }

    /// 不変条件そのものを固定する——`FromSource` を名乗る範囲は、どれも `sim_core` の
    /// `Elastic` として成立する（`max > 0` かつ `min <= max`）。個別のケースより、これが本体。
    #[test]
    fn every_range_that_claims_the_source_is_valid_for_the_simulation() {
        let raws = ["0", "1", "2", "17", "4294967295", "-1", "2.5", "", "x"];
        for a in raws {
            for b in raws {
                let props = vec![
                    ("MinSize", CfnValue::Str(a.to_string())),
                    ("MaxSize", CfnValue::Str(b.to_string())),
                ];
                let r = derive(&asg(&props)).expect("ASG");
                if let Range::FromSource { min, max } = r.range {
                    assert!(max > 0, "MinSize={a} / MaxSize={b} → max_units が 0");
                    assert!(min <= max, "MinSize={a} / MaxSize={b} → min > max");
                }
            }
        }
    }

    /// `Properties` ごと無くても ASG なら判断を返す（`None` にしない）。
    #[test]
    fn an_auto_scaling_group_without_properties_still_reports() {
        let bare = IaCResource::new(AUTO_SCALING_GROUP);
        let r = derive(&bare).expect("ASG");
        assert!(matches!(r.range, Range::UseCatalog(_)));
        assert_eq!(r.desired, Desired::Unspecified);
    }

    /// `DesiredCapacity` の読み分け。
    #[test]
    fn the_desired_capacity_is_read_without_guessing() {
        assert_eq!(
            derive(&asg(&[])).expect("ASG").desired,
            Desired::Unspecified
        );
        assert_eq!(
            derive(&asg(&[("DesiredCapacity", num("5"))]))
                .expect("ASG")
                .desired,
            Desired::Declared(5)
        );
        assert_eq!(
            derive(&asg(&[("DesiredCapacity", refer())]))
                .expect("ASG")
                .desired,
            Desired::Unreadable(DesiredProblem::Expression)
        );
        assert_eq!(
            derive(&asg(&[("DesiredCapacity", num("2.5"))]))
                .expect("ASG")
                .desired,
            Desired::Unreadable(DesiredProblem::NotACount {
                raw: "2.5".to_string()
            })
        );
    }

    /// docs/43 §5.5 の3ケース。どれも開始台数は決まる（止めない）。
    #[test]
    fn the_start_is_always_decided_and_always_explained() {
        assert_eq!(
            start_units(&Desired::Unspecified, 2, 17),
            Start {
                units: 2,
                why: StartReason::NoDesired
            }
        );
        assert_eq!(
            start_units(&Desired::Declared(5), 2, 17),
            Start {
                units: 5,
                why: StartReason::FromSource
            }
        );
        assert_eq!(
            start_units(&Desired::Declared(99), 2, 17),
            Start {
                units: 2,
                why: StartReason::MinBecause(DesiredUnusable::OutOfRange {
                    declared: 99,
                    min: 2,
                    max: 17
                })
            }
        );
        assert_eq!(
            start_units(&Desired::Unreadable(DesiredProblem::Expression), 2, 17),
            Start {
                units: 2,
                why: StartReason::MinBecause(DesiredUnusable::Unreadable(
                    DesiredProblem::Expression
                ))
            }
        );
    }

    /// 範囲外を丸めない——`99` を `17` にしない（実物が受け付けない値を有効化しない）。
    #[test]
    fn an_out_of_range_desired_is_not_clamped_to_the_maximum() {
        let s = start_units(&Desired::Declared(99), 2, 17);
        assert_ne!(s.units, 17, "上限へ丸めた");
        assert_eq!(s.units, 2);
    }

    /// 「再現した」と言えるのは1つだけ（docs/43 §5.5）。
    #[test]
    fn only_a_usable_desired_counts_as_coming_from_the_source() {
        let from_source = [start_units(&Desired::Declared(5), 2, 17)];
        let not_from_source = [
            start_units(&Desired::Unspecified, 2, 17),
            start_units(&Desired::Declared(99), 2, 17),
            start_units(&Desired::Unreadable(DesiredProblem::Expression), 2, 17),
            start_units(
                &Desired::Unreadable(DesiredProblem::NotACount {
                    raw: "x".to_string(),
                }),
                2,
                17,
            ),
        ];
        assert!(from_source.iter().all(|s| s.why == StartReason::FromSource));
        assert!(
            not_from_source
                .iter()
                .all(|s| s.why != StartReason::FromSource),
            "読めなかったのに「正本由来」と言っている"
        );
    }
}
