//! 台帳の値 → 盤面の設定（docs/19 §7 の射影）。
//!
//! `sim_core` に置かない——`sim_core` は IaC を知らない（docs/19 §7・番人
//! `iac_core_does_not_leak_into_sim_core`）。`Node` が持つのは上限そのもので、
//! 「`ReservedConcurrentExecutions` を読む」という判断はこちら側にある。
//!
//! 「未予約」と「射影できなかった」を `Option<u32>` 1本に潰さない——参照式や範囲外の数を
//! 黙って「未予約」や既定値へ変換すると、設定したのに効かないが原因不明になる。
//! [`Projected`] は3つの事実を型で分ける:
//!
//! | 正本の書き方 | [`Projected`] | 盤面 |
//! |---|---|---|
//! | キーが無い | `Unreserved` | 未予約（プール共有） |
//! | `10` | `Reserved(10)` | 専用枠10 |
//! | `0` | `Reserved(0)` | 全呼び出しを拒否（実物の「関数を止める」操作） |
//! | `{"Ref": "P"}` | `Unresolved(Expression)` | 未予約として動かすが、理由を報告する |
//! | `-1` / `1.5` / `"10"` / `4294967296` | `Unresolved(…)` | 同上 |
//!
//! `Unresolved` を未予約として動かすのは盤面を止めないためで、黙ってはいない——
//! [`ReservationReport`] が理由を持って画面まで届く。
//!
//! 丸ごと当て直す——入口が複数ある（取り込み＝`build_board`、編集＝`play::project`、
//! シムの上書き＝`iac::sim_override`）ので、「変わったノードだけ差分で直す」形にすると
//! 片方だけ直した実装が通る。だから対応表の全ノードを毎回書き直す（盤面は小さい）。
//! プロパティを消したら `Unreserved` へ戻る——設定と解除を別の道にしない。
//!
//! 盤面の `variant`（建物の型）も同じ射影である（docs/22 §4.2）。セーブは導出値を持つので
//! 正本と食い違ったまま古くなりうる——直す場所は [`apply_document_to_board`] の1つ。
//!
//! 「シムの値 = 上書きが在ればそれ、無ければ導出」を決めるのは [`effective_variant`] の1本で、
//! 当て直し（ここ）と配置の判断（`iac::build::build_board`）が同じそれを読む（docs/25 §2）。
//! 上書きは正本を1文字も動かさず、CFn 書き出しにも出ない。

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::{
    IaCDocument, ImportPlan, NodeBindings, Placement, PlannedResource, UnplacedReason, plan_import,
};
use sim_core::catalog::{Catalog, Elastic, Role, ServiceRef};
use sim_core::{Graph, NodeId};

use crate::sim_overrides::SimOverrides;

/// 予約並行実行数を持つリソース型とプロパティ名（docs/15 の台帳行）。
///
/// Lambda の関数だけ——他のサービスは同じ名前のプロパティを持たない。
const LAMBDA_FUNCTION: &str = "AWS::Lambda::Function";
const RESERVED_CONCURRENT_EXECUTIONS: &str = "ReservedConcurrentExecutions";

/// Provisioned が載るのは `Alias` / `Version`（docs/21 §2.5）。
///
/// 実物も「provisioned concurrency must be applied to a specific version or alias
/// of a function, not the `$LATEST` version」と言っている。`Function` 直下には無いので、
/// ゲーム内で置いた Lambda には設定できない（関連リソースを作らない・docs/20 §1.1）。
const LAMBDA_QUALIFIERS: [&str; 2] = ["AWS::Lambda::Alias", "AWS::Lambda::Version"];
const PROVISIONED_CONFIG: &str = "ProvisionedConcurrencyConfig";
const PROVISIONED_EXECUTIONS: &str = "ProvisionedConcurrentExecutions";
const TIMEOUT: &str = "Timeout";
/// 実物の下限（MB）。未指定の既定でもある
const MIN_EPHEMERAL_STORAGE_MB: u32 = 512;
/// 実物の上限（MB）
const MAX_EPHEMERAL_STORAGE_MB: u32 = 10_240;
const EPHEMERAL_STORAGE: &str = "EphemeralStorage";

/// `Timeout` の実物の既定（秒・docs/22 §4.1）。
///
/// 正本へ書き足さず、導出のときだけ当てる（足すと取り込んだものを黙って書き換える・docs/17 §3）。
const DEFAULT_TIMEOUT_SEC: u32 = 3;
/// 実物の上限（秒）。これを超える値は設定できない
const MAX_TIMEOUT_SEC: u32 = 900;

/// 射影の結果（docs/19 §7）。「未予約」と「射影できなかった」は別の事実なので潰さない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Projected {
    /// 正本に書かれていない＝未予約（アカウントの未予約プールを共有する）
    Unreserved,
    /// その関数専用の枠。`Reserved(0)` は「一切実行させない」で、
    /// 未設定とは意味が違う（docs/19 §2）
    Reserved(u32),
    /// 正本には値が在るが、シムの上限へ解決できない。正本はそのまま保持し、
    /// 効かないことだけを報告する
    Unresolved(UnresolvedReason),
}

/// なぜ上限へ解決できなかったか。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnresolvedReason {
    /// 対象の Alias / Version が複数ある（docs/21 §2.5）。
    /// どれに効くか決められない。構成としては不正ではないので止めない
    MultipleQualifiers { count: usize },
    /// 到着先の Qualifier を判定できない（docs/21 §2.5）。
    ///
    /// 実物は「make sure that event source points to the correct function alias or
    /// version. Otherwise, your function won't use provisioned concurrency environments」
    /// ——指していなければ効かないが、どこから呼ばれるかをシムは持っていない。
    /// `$LATEST` 宛てとも決めつけない——`AWS::Lambda::Permission` の `FunctionName` のように、
    /// 流量ではない参照が普通に在る
    QualifierUnknown { referrers: usize },
    /// `{"Ref": …}` / `{"Fn::GetAtt": …}` などの参照式。
    /// 展開しない（docs/18 §3.5——値はテンプレートのパラメータで決まる）
    Expression,
    /// 数ではない（文字列・真偽値・配列など）
    NotANumber { raw: String },
    /// 数だが並行実行数として使えない（負・小数・`u32` の範囲外）。
    /// 丸めない——`-1` を 0 に、`1.5` を 1 にするのは推測
    NotACount { raw: String },
    /// 入れ物は在るが必須のキーが無い。「書いていない」＝既定とは違い、書き手は設定する
    /// つもりで中身を落としている——既定へ倒すと壊れたテンプレートが黙って通る
    MissingRequired { key: String },
    /// 正本から `variant` を決められない（docs/22 §4.2）。
    ///
    /// 盤面の `variant` はそのまま保つ——`InstanceType: x9.enormous` のような書き間違いを
    /// 既定の建物へ倒すと、直せる食い違いが黙って消える。
    ///
    /// これは異常ではなく常態（2026-08-05 方針変更）——正本＝実 AWS で使える値、
    /// シム＝別の設定レイヤで、シムが再現できるのはごく一部なので、ずれているのが普通。
    /// だから「効いていません」ではなく「シムは別の設定で動いています」と言う。
    /// そう言うのに要る事実はこの1つの腕にまとめて持つ（散らすと片方だけ埋めた実装が通る）
    VariantUndecidable {
        /// 理由は計画の側（[`UnplacedReason`]）をそのまま持つ（写すと別のことを言い出す）
        reason: UnplacedReason,
        /// いまシムが何で動いているか
        now: SimVariantNow,
        /// シムが再現できる字面（`128` / `1024`）。
        /// 出どころは [`iac_core::plan::variant_spellings`] の1本で、
        /// 欄のヒント（`play::project::edit::reproducible_note`）と同じものが出る
        reproducible: Vec<String>,
    },
}

/// いま盤面の建物が何で動いているか（docs/22 §4.2）。報告に必ず載せる——載せないと、
/// 「ではシムは何で動いているのか」が画面のどこにも無い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimVariantNow {
    /// 建物が動いている設定を正本の言葉で（`MemorySize=128`）。
    ///
    /// 内部のバリアント ID（`mem-128`）は出さない（読む人の語彙ではない）。盤面の実際の値から
    /// 作る（直前の値が保持されるので、既定と決め打てない）。単位は足さない——台帳が単位を
    /// 持っていないので、出どころの無い字になる
    Properties(String),
    /// 盤面に建物が無い（取り込みで置けなかったリソース）。
    /// 「何で動いているか」は無い——在るふりをしない
    NoBuilding,
    /// 建物は在るが、その型を正本の言葉へ戻せない（盤面の型と規則の形が合わない）。
    /// 内部の ID を代わりに出さないので、型の名前は言わない
    Unnameable,
}

impl SimVariantNow {
    /// 「いま何で動いているか」の言い方。
    fn describe(&self) -> String {
        match self {
            SimVariantNow::Properties(props) => format!("想定では {props} として動かしています"),
            SimVariantNow::NoBuilding => "盤面には出ていません".to_string(),
            SimVariantNow::Unnameable => {
                "いま何として動かしているかを、設計図の言葉で言えません".to_string()
            }
        }
    }
}

impl UnresolvedReason {
    /// 画面に出す短い理由。
    pub fn describe(&self) -> String {
        match self {
            UnresolvedReason::Expression => {
                "参照式なので値が決まらない（テンプレートのパラメータ次第）".to_string()
            }
            UnresolvedReason::NotANumber { raw } => format!("数ではない（{raw}）"),
            UnresolvedReason::NotACount { raw } => {
                format!("使えない値（{raw}）です。負の数・小数・範囲外の値は、近い値に丸めません")
            }
            UnresolvedReason::MissingRequired { key } => {
                format!("必須の {key} が無いので値が決まらない")
            }
            UnresolvedReason::MultipleQualifiers { count } => {
                format!("対象の Alias / Version が{count}個あり、どれに効くか決められない")
            }
            UnresolvedReason::QualifierUnknown { referrers } => format!(
                "この関数を指す参照が{referrers}件あり、どの Alias / Version へ届く呼び出しか\
                 判定できない（Alias / Version を指していなければ効かない）"
            ),
            // 「未対応です」とは言わない（docs/22 §4.2）——AWS 側で有効かどうかは判定できない
            // （台帳は値域も enum もほとんど持っていない）。言えるのは
            // 「シムはこれで動いている」「シムが再現できるのはこれだけ」の2つ
            UnresolvedReason::VariantUndecidable {
                now, reproducible, ..
            } => {
                let mut text = now.describe();
                if !reproducible.is_empty() {
                    // 多いときは畳む（Bedrock だと数十本の ARN が1行に並ぶ）。
                    // 欄のヒントと同じ関数を通す——2箇所で違う見せ方をしない
                    text.push_str(&format!(
                        "（予測に反映できるのは {}）",
                        iac_core::plan::summarize_spellings(reproducible)
                    ));
                }
                text
            }
        }
    }
}

/// どの設定の話か。報告の文言を取り違えないために持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationKind {
    Reserved,
    Provisioned,
    /// 実行時間の上限（docs/22 §4.1）
    Timeout,
    /// `/tmp` の容量（docs/22 §2.3）
    EphemeralStorage,
    /// 建物の型（docs/22 §4.2）
    Variant,
}

impl ReservationKind {
    /// 画面に出すプロパティ名。文字列を呼び出し側で書かない
    pub fn property(self) -> &'static str {
        match self {
            ReservationKind::Reserved => RESERVED_CONCURRENT_EXECUTIONS,
            ReservationKind::Provisioned => PROVISIONED_EXECUTIONS,
            ReservationKind::Timeout => TIMEOUT,
            ReservationKind::EphemeralStorage => "EphemeralStorage.Size",
            // 決め手のプロパティは1つとは限らない（docs/22 §4.2）ので名指ししない。
            // 具体名は理由の側（[`UnplacedReason`]）が言う
            ReservationKind::Variant => "バリアント",
        }
    }
}

/// 射影できなかった1件（画面へ届ける）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedReservation {
    /// どの建物の話か。盤面に出ていないリソース（`InstanceType: p4d.24xlarge` など）は `None`
    /// ——適当なノードを充てると、無関係な建物を指して見せる
    pub node: Option<NodeId>,
    pub logical_id: LogicalId,
    /// どの設定の話か——文言を取り違えないために持つ
    pub kind: ReservationKind,
    pub reason: UnresolvedReason,
}

impl UnresolvedReservation {
    /// 画面に出す1行。
    ///
    /// バリアントだけ文の形が違う（docs/22 §4.2）——予約や `Timeout` は「正本に書いたのに
    /// シムへ届いていない」だが、バリアントは「正本とシムが別の設定で動いている」で、正本は
    /// 損なわれていない。同じ文にすると、同期しないと決めた食い違いを「壊れている」と読ませる。
    ///
    /// 出す事実は4つ——どの設定か / シムが再現できる値 / いま何で動いているか / 正本は保たれること。
    /// 「AWS では有効です」「AWS にありません」とは書かない——台帳は値域も enum もほとんど
    /// 持っていないので、判定する根拠が無い。
    pub fn line(&self) -> String {
        match &self.reason {
            UnresolvedReason::VariantUndecidable { reason, .. } => format!(
                "{} · {} — {}。{}",
                self.logical_id.as_str(),
                what_was_written(reason),
                self.reason.describe(),
                kept_in_the_template(reason),
            ),
            _ => format!(
                "{}: {} は予測に効いていません——{}",
                self.logical_id.as_str(),
                self.kind.property(),
                self.reason.describe()
            ),
        }
    }
}

/// どの設定の話か——`MemorySize=999`。
///
/// 名前は [`UnplacedReason::property`] から引く（`Display` の字面を切り出さない）。
fn what_was_written(reason: &UnplacedReason) -> String {
    match reason {
        UnplacedReason::VariantNotInCatalog { property, value } => format!("{property}={value}"),
        UnplacedReason::VariantIsExpression { property } => format!("{property} は参照式"),
        UnplacedReason::VariantNotScalar { property } => {
            format!("{property} の値が文字列でも数値でもありません")
        }
        // ここへは来ない（`is_variant_undecidable` が3つに絞っている）が、
        // 黙って空の見出しにしない——来たなら理由をそのまま出す
        UnplacedReason::NotPrimary
        | UnplacedReason::UnknownType
        | UnplacedReason::ServiceNotInCatalog { .. } => reason.to_string(),
    }
}

/// 正本は損なわれないと言う。ずれは常態なので「直してください」とは言わず、
/// 書いた値がテンプレートに残ることだけを言う。
fn kept_in_the_template(reason: &UnplacedReason) -> String {
    match reason {
        // 値が言えるなら言う——「保たれます」だけだと何が保たれるのか読めない。
        // ただし長い値は繰り返さない（行の頭で `property=value` として既に出ている。
        // ARN だと1行に2度並んで読めない）
        UnplacedReason::VariantNotInCatalog { value, .. } if value.chars().count() <= 40 => {
            format!("テンプレートの値は {value} のまま保たれます")
        }
        _ => "テンプレートの値はそのまま保たれます".to_string(),
    }
}

/// Provisioned をどう扱うか（docs/21 §2.5）。
///
/// 「効かない」ことと「設定が不正」なことを混ぜない——
/// 不正（`provisioned > reserved` ／ 合計超過）は `sim_core` が構成エラーで止める。
/// ここが返す `Unresolved` は止めない（正本は保持し、効かないことだけ言う）。
fn project_provisioned(
    document: &IaCDocument,
    function: &LogicalId,
) -> (Option<u32>, Option<UnresolvedReason>) {
    // その `Function` を指している Alias / Version を集める
    let qualifiers: Vec<(&LogicalId, &iac_core::IaCResource)> = document
        .resources
        .iter()
        .filter(|(_, r)| LAMBDA_QUALIFIERS.contains(&r.cfn_type.as_str()))
        .filter(|(_, r)| references(r, function))
        .collect();
    // Provisioned を持つものだけが対象。読めない書き方は握り潰さない——
    // 「設定なし」と同じにすると報告が出ず、黙って消える
    let mut unreadable: Option<UnresolvedReason> = None;
    let with_pc: Vec<(&LogicalId, u32)> = qualifiers
        .iter()
        .filter_map(|(id, r)| match provisioned_of(r) {
            Projected::Reserved(n) => Some((*id, n)),
            Projected::Unreserved => None,
            Projected::Unresolved(reason) => {
                // 最初の1件を報告する。`document.resources` は順序が決まっているので
                // どれが選ばれるかは入力に対して一意
                unreadable.get_or_insert(reason);
                None
            }
        })
        .collect();
    if let Some(reason) = unreadable {
        return (None, Some(reason));
    }
    match with_pc.len() {
        0 => (None, None),
        // 複数あると、どれに効くか決められない（§2.5）
        n if n > 1 => (
            None,
            Some(UnresolvedReason::MultipleQualifiers { count: n }),
        ),
        _ => {
            let (qualifier, provisioned) = with_pc[0];
            // 到着先の Qualifier を判定できるか（§2.5）。`Function` を指す参照＝到着ではない
            // （理由は `QualifierUnknown`）ので、推測せず判定できないことをそのまま言う
            let referrers = document
                .resources
                .iter()
                .filter(|(id, r)| {
                    *id != function
                        && !LAMBDA_QUALIFIERS.contains(&r.cfn_type.as_str())
                        && references(r, function)
                })
                .count();
            if referrers > 0 {
                return (None, Some(UnresolvedReason::QualifierUnknown { referrers }));
            }
            let _ = qualifier;
            (Some(provisioned), None)
        }
    }
}

/// このリソースが `target` を参照しているか。参照は解決しない（docs/17 §5）ので、
/// `Ref` / `GetAtt` の宛先が一致するかだけを見る。
fn references(resource: &iac_core::IaCResource, target: &LogicalId) -> bool {
    let Some(bag) = resource.props() else {
        return false;
    };
    bag.values().any(|v| {
        v.references_with_path().iter().any(|(_, r)| match r {
            iac_core::cfn::Reference::Name(name) => name.as_str() == target.as_str(),
            iac_core::cfn::Reference::Attribute { logical_id, .. } => logical_id == target,
        })
    })
}

/// `ProvisionedConcurrencyConfig.ProvisionedConcurrentExecutions` を読む。
///
/// 値は在るのに読めない書き方（参照式・文字列・負・小数）は `Unresolved` で返す——
/// 「設定なし」（`Unreserved`）と同じにすると報告が出ず、黙って消える。
fn provisioned_of(resource: &iac_core::IaCResource) -> Projected {
    let Some(props) = resource.props() else {
        return Projected::Unreserved;
    };
    let Some(config) = props.get(PROVISIONED_CONFIG) else {
        return Projected::Unreserved;
    };
    // 入れ物そのものが読めない形（参照式など）
    let CfnValue::Map(config) = config else {
        return match config {
            CfnValue::Expr(_) => Projected::Unresolved(UnresolvedReason::Expression),
            other => Projected::Unresolved(UnresolvedReason::NotANumber {
                raw: describe_kind(other),
            }),
        };
    };
    let Some(value) = config.get(PROVISIONED_EXECUTIONS) else {
        return Projected::Unreserved;
    };
    // `ReservedConcurrentExecutions` と同じ読み方（判断を2箇所に分けない）
    match value {
        CfnValue::Num(n) => match n.as_str().parse::<u32>() {
            Ok(provisioned) => Projected::Reserved(provisioned),
            Err(_) => Projected::Unresolved(UnresolvedReason::NotACount {
                raw: n.as_str().to_string(),
            }),
        },
        CfnValue::Expr(_) => Projected::Unresolved(UnresolvedReason::Expression),
        other => Projected::Unresolved(UnresolvedReason::NotANumber {
            raw: describe_kind(other),
        }),
    }
}

/// 使えなかったシムの上書き（docs/25 §8.2）。
///
/// カタログに無い variant を宣言されたとき、盤面は導出のままにしたうえで
/// 宣言の字面を持ち帰る（診断へ変換するため）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedOverride {
    /// 建物が在ればそのノード。無ければ `None`（`UnresolvedReservation` と同じ扱い）
    pub node: Option<NodeId>,
    pub logical_id: LogicalId,
    /// 宣言された字面。カタログに無いので `variant` とは呼ばない
    pub declared: String,
}

impl RejectedOverride {
    /// 画面に出す1行。
    ///
    /// 「いまシムが何で動いているか」は `VariantUndecidable` の仕事で、ここは「宣言が使えて
    /// いない」という別の事実だけを言う（二重に出さない・docs/24 §2・docs/25 §7）。
    /// 「直してください」とも書かない（docs/24 §3）——宣言は残っているので、選び直せば効く。
    pub fn line(&self) -> String {
        format!(
            "{}: 想定の上書き {} はカタログに無いので使っていません（宣言は残しています）",
            self.logical_id.as_str(),
            self.declared
        )
    }
}

/// 射影の報告。空なら何も起きていない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReservationReport {
    /// 正本に値は在るが、シムの上限にできなかったもの。在る間は画面に出す
    pub unresolved: Vec<UnresolvedReservation>,
    /// 使えなかった上書き（docs/25 §8.2）。`unresolved`（正本の値がシムへ届かない）とは
    /// 出どころも直し方も違うので混ぜない
    pub rejected_overrides: Vec<RejectedOverride>,
    /// 正本から導いた台数（docs/43 段2）。上の2つ（効かなかった列）と違い、正常でも載る
    /// 「由来」の列——「どこから来た値か」を画面に出すため
    pub derived_units: Vec<DerivedUnits>,
    /// 正本から導いたスケジュール（docs/56 §5）。`derived_units` と同じく正常でも載る
    pub schedules: Vec<DerivedSchedule>,
}

/// `Events::Rule.ScheduleExpression` を読んだ結果（docs/56 §5）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedSchedule {
    pub node: NodeId,
    pub logical_id: LogicalId,
    /// 正本に書かれていた式そのもの
    pub expression: String,
    pub schedule: iac_core::rule::Schedule,
}

impl ReservationReport {
    /// 由来の列（台数・スケジュール）は数えない——正常でも載るので、
    /// 数えると「何も起きていない」が永久に偽になる。
    pub fn is_empty(&self) -> bool {
        self.unresolved.is_empty() && self.rejected_overrides.is_empty()
    }

    /// この報告の行（1件1行）。
    ///
    /// 画面へ出す道はここではない（docs/24 段2）——表示は `play::diagnostics` が
    /// [`UnresolvedReservation::line`] から診断を作る。同じ `line` を通すので字面は一致し、
    /// ここは試験とログのために残す。ノードで絞る版は置かない（絞るのは診断の側の仕事）。
    pub fn lines(&self) -> Vec<String> {
        self.unresolved
            .iter()
            .map(UnresolvedReservation::line)
            .chain(self.rejected_overrides.iter().map(RejectedOverride::line))
            .collect()
    }
}

/// 正本の1リソースから上限を読む（純関数）。
///
/// 契約は [`Projected`] の表そのもの。読めない書き方を「未予約」や既定値へ倒さない。
pub fn project_reserved_concurrency(properties: Option<&PropertyBag>) -> Projected {
    let Some(value) = properties.and_then(|p| p.get(RESERVED_CONCURRENT_EXECUTIONS)) else {
        return Projected::Unreserved;
    };
    match value {
        // 字面から読む（`NumLexeme` は入力の字面のまま持つ・docs/18 §3.5）。
        // `u32::from_str` は `-1` も `1.5` も `1e2` も `4294967296` も拒む——
        // CFn の整数プロパティにそう書けない以上、こちらで解釈を足さない
        CfnValue::Num(n) => match n.as_str().parse::<u32>() {
            Ok(reserved) => Projected::Reserved(reserved),
            Err(_) => Projected::Unresolved(UnresolvedReason::NotACount {
                raw: n.as_str().to_string(),
            }),
        },
        CfnValue::Expr(_) => Projected::Unresolved(UnresolvedReason::Expression),
        other => Projected::Unresolved(UnresolvedReason::NotANumber {
            raw: describe_kind(other),
        }),
    }
}

fn describe_kind(v: &CfnValue) -> String {
    match v {
        CfnValue::Null => "null".into(),
        CfnValue::Bool(b) => b.to_string(),
        CfnValue::Str(s) => format!("\"{s}\""),
        CfnValue::List(_) => "配列".into(),
        CfnValue::Map(_) => "オブジェクト".into(),
        // 上の `match` で先に拾っているので到達しない
        CfnValue::Num(n) => n.as_str().to_string(),
        CfnValue::Expr(_) => "参照式".into(),
    }
}

// =============================================================================
// 実効のバリアント（上書き ?? 導出）——docs/25 §2
// =============================================================================

/// その型をどちらが決めたか（docs/25 §2）。
///
/// `bool` にしない——何が真なのかが読めなくなる（`AppliedAs` と同じ理由）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariantSource {
    /// 正本から導いた（[`plan_import`] の言うとおり）
    Derived,
    /// シムの上書きが決めた。正本は1文字も動いていない
    Override,
}

/// 実効の配置——盤面に出せるか、出せないか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectivePlacement {
    /// 盤面に出せる。`variant` はカタログに在ることが確かめてある
    Placeable {
        role: Role,
        variant: String,
        source: VariantSource,
    },
    /// 出せない。理由は導出の側（[`UnplacedReason`]）のものをそのまま持つ
    Unplaced { reason: UnplacedReason },
}

/// 上書きと導出を突き合わせた結果（docs/25 §2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective {
    pub placement: EffectivePlacement,
    /// 使えなかった上書きの字面。`Some` なら盤面は導出のままで、宣言だけが宙に浮いている
    /// ——導出へ倒してはいるが、黙ってはいない（docs/25 §2）
    pub rejected_override: Option<String>,
}

/// シムの値 = 上書きが在ればそれ、無ければ導出（docs/25 §2）。
///
/// 判断はここ1箇所（決定A）——読むのは既存ノードへの当て直し（`apply_variants`）と
/// 配置の判断（[`crate::iac::build::build_board`]）の2経路。`InstanceType: p4d.24xlarge` は
/// 導出では `Unplaced` なので、上書きは「置けるようになる」ことまで含む。片方だけに書くと
/// 「盤面には出るが型は導出のまま」「型は変わるが建物が出ない」に割れる。
///
/// `plan_import` は正本だけから決まる純関数のままにし、上書きの解決は `game_app` 側で行う
/// （docs/25 §2・docs/03 §1 の分離）。
///
/// カタログに無い variant（手で書いたセーブ・カタログが痩せた）を渡されたら、盤面は導出の
/// ままにし、字面を [`Effective::rejected_override`] へ載せて返す——黙って捨てると
/// 「上書きしたのに効かない」が原因不明になる。
pub fn effective_variant(
    entry: &PlannedResource,
    overrides: &SimOverrides,
    catalog: &Catalog,
) -> Effective {
    // 導出は先に作る——上書きが解決できなかったときの戻り先になる
    let derived = match &entry.placement {
        Placement::Placeable { role, variant, .. } => EffectivePlacement::Placeable {
            role: *role,
            variant: variant.clone(),
            source: VariantSource::Derived,
        },
        Placement::Unplaced { reason } => EffectivePlacement::Unplaced {
            reason: reason.clone(),
        },
    };
    let Some(declared) = overrides.variant_of(&entry.logical_id) else {
        return Effective {
            placement: derived,
            rejected_override: None,
        };
    };
    // どのサービスかは計画が知っている——置けないと判断された行でも `service` を持つ
    // （`PlannedResource::service` の契約）。持たない（未対応の型）なら当てようが無い
    let role = entry.service.as_deref().and_then(|service| {
        catalog.role_of(&ServiceRef::with_provider(
            iac_core::plan::PROVIDER,
            service,
            declared,
        ))
    });
    match role {
        Some(role) => Effective {
            placement: EffectivePlacement::Placeable {
                role,
                variant: declared.to_string(),
                source: VariantSource::Override,
            },
            rejected_override: None,
        },
        None => Effective {
            placement: derived,
            rejected_override: Some(declared.to_string()),
        },
    }
}

/// 正本 → 盤面（「盤面が在って正本が動いた」ときの射影の入口はこれ1本）。
///
/// 当てるのはバリアント（建物の型）・上限（予約・Provisioned・`Timeout`・`/tmp`）・台数・
/// 出来事の入口。編集の確定と復元（`play::project`）と上書きの変更（`iac::sim_override`）が
/// 通る。セーブは `variant` を導出値の写しとして持つので、正本が先に変われば古くなりうる——
/// 入口を分けると、どれか1つだけ抜ける。
///
/// 取り込み（`iac::build::build_board`）はここを通らない——バリアントは渡された計画のものが
/// 載り、既存ノードとの食い違いは `ExistingBindingDiffersFromPlan` で止めてある。
/// 上限・台数・入口は同じ関数を直に呼ぶ。
///
/// 正本の CFn プロパティが勝つ（docs/22 §4.2）。盤面の `variant` から `MemorySize` を補完して
/// 正本へ書くことはしない——書き出したテンプレートが人の意図していない指定を含む（docs/17 §3）。
/// 逆変換（[`iac_core::plan::variant_properties`]）で書くのは、デプロイ用の書き出しが正本の
/// 写しへ書くときだけ（[`crate::iac::deploy_export`]・docs/70）。
///
/// 上書きも引数で受ける（渡さない呼び出しはコンパイルが通らない・docs/25 §2）——別の道で
/// 盤面を直すと、廃止した `type:` コンボと同じ「正本を通らない盤面の書き換え」が復活する。
///
/// 戻り値は射影できなかったぶんの報告（`#[must_use]`）。
#[must_use]
pub fn apply_document_to_board(
    document: &IaCDocument,
    catalog: &Catalog,
    bindings: &NodeBindings,
    overrides: &SimOverrides,
    graph: &mut Graph,
) -> ReservationReport {
    let mut report = apply_reserved_concurrency(document, bindings, graph);
    apply_variants(document, catalog, bindings, overrides, graph, &mut report);
    // バリアントを確定させた後（docs/43 段2）——戻す先のカタログ `Elastic` はバリアントで
    // 変わる。前に置くと、上書きで型を替えた直後の1回だけ前の型の範囲へ戻す
    report.derived_units = apply_elastic(document, bindings, graph, catalog);
    // 取り込みの側（`build_board`）でも同じ関数を呼ぶ（docs/56 §5）。足すときは両方の入口へ
    report.schedules = apply_event_entry(document, bindings, graph, catalog);
    report
}

/// 正本から「出来事の入口」を盤面へ当てる（docs/56 §5）。
///
/// 当てるのは、式から導いた量（`schedule_rps`）と、人が打った量が効くか
/// （`hand_events_enabled`——落とすと `EventPattern` を消しても発火し続ける）。
/// - 対応表の全ノードを毎回書き直す——前回の値が残ると、正本から消えた式が効き続ける。
/// - 人が打った量（`traffic`）は触らない——2つは足される（docs/56 §5.1）。
/// - `cron(...)` では量を入れず、0 にもしない——「読めません」と言う（0 は「動かない規則」という嘘）。
#[must_use]
pub fn apply_event_entry(
    document: &IaCDocument,
    bindings: &NodeBindings,
    graph: &mut Graph,
    catalog: &Catalog,
) -> Vec<DerivedSchedule> {
    let mut out = Vec::new();
    for (node, resources) in bindings.nodes() {
        // 配るもの以外は触らない——器は全ノードが持つが、読むのは1つの Role だけ
        let is_router = graph
            .nodes()
            .iter()
            .find(|n| n.id == node)
            .and_then(|n| catalog.role_of(&n.service))
            == Some(sim_core::Role::EventRouter);
        if !is_router {
            continue;
        }
        // 毎回両方とも消してから当てる。`hand_events_enabled` は「効かない」側から始める
        // ——正本に規則が無ければ、外からの出来事は来ようがない
        graph.set_schedule_rps(node, None);
        graph.set_hand_events_enabled(node, false);
        let rule = resources
            .iter()
            .filter_map(|id| document.resources.get(id).map(|r| (id, r)))
            .find(|(_, r)| r.cfn_type == "AWS::Events::Rule");
        let Some((logical_id, res)) = rule else {
            continue;
        };
        // 判断は [`iac_core::rule::RouterEntry`] の1本（docs/56 §5.1）——画面（`traffic_support`）と
        // 同じものを読む（別々だと「画面は入口ではないと言うのにシムは発火する」になる）
        let entry = iac_core::rule::RouterEntry::of(Some(res));
        graph.set_hand_events_enabled(node, entry.takes_hand_input());
        // `entry.schedule.rps()` を直に読まない（docs/62 §4）——`State: DISABLED` を見落とす。
        // `takes_hand_input` と同じ入口から取るので、止まった規則は全経路で止まる
        if let Some(rps) = entry.effective_schedule_rps() {
            graph.set_schedule_rps(node, Some(rps));
        }
        let Some(schedule) = entry.schedule else {
            continue;
        };
        // 報告に出すのは式が在るときだけ——無い規則を「導出した」と言わない
        let expression = match res.props().and_then(|p| p.get("ScheduleExpression")) {
            Some(iac_core::CfnValue::Str(s)) => s.clone(),
            // 式でない値（`Ref` 等）——字面が無いので、そう言う
            other => other.map_or_else(String::new, |_| "（式ではない値）".to_string()),
        };
        out.push(DerivedSchedule {
            node,
            logical_id: logical_id.clone(),
            expression,
            schedule,
        });
    }
    out
}

/// 正本 → 盤面のバリアント（docs/22 §4.2）。
///
/// 導出そのものは書かず、[`effective_variant`] を読むだけ（写すと取り込みと編集で違う建物になる）。
/// 計画は1回だけ回して全ノードへ当てる。
///
/// | 実効の型（上書き ?? 導出） | 盤面 | 報告 |
/// |---|---|---|
/// | 決まった | その値へ収束 | 要らない |
/// | 決まらない（未対応のタイプ・参照式） | 保持——推測で既定へ倒さない | 載せる |
///
/// 対応表は正しい前提で読む（食い違いは `check_integrity` と取り込みの検査が止める）。
/// 盤面に出ていないリソースも [`report_variants_without_a_building`] で同じ報告へ載せる。
fn apply_variants(
    document: &IaCDocument,
    catalog: &Catalog,
    bindings: &NodeBindings,
    overrides: &SimOverrides,
    graph: &mut Graph,
    report: &mut ReservationReport,
) {
    // カタログのプロバイダが違えば何ひとつ判断できない（`PlanError`）。盤面を触らずに戻る
    // ——取り込みの入口が同じ理由で先に止まるので、「未対応」を並べても嘘の理由が増えるだけ
    let Ok(plan) = plan_import(&document.resources, catalog) else {
        return;
    };
    for (node, resources) in bindings.nodes() {
        // 1ノードが持つ主リソースは1つ（docs/17 §9-1）。`Listener` のような
        // 部品も結ばれうるので、置けると計画されたものを採る
        let mut decided: Option<String> = None;
        let mut undecidable: Option<(&PlannedResource, UnplacedReason)> = None;
        for id in resources {
            // 対応表に在って正本に無いIDはここでは黙って飛ばす——
            // それは射影ではなく整合の話（`check_integrity` が持つ）
            let Some(entry) = plan.get(id) else { continue };
            // 上書き ?? 導出は [`effective_variant`] の1本が決める（docs/25 §2）。
            // 計画の行ごと持ち続ける——報告にはサービス ID も要る（再現できる字面を引く）
            match effective_variant(entry, overrides, catalog).placement {
                EffectivePlacement::Placeable { variant, .. } => {
                    decided = Some(variant);
                    break;
                }
                EffectivePlacement::Unplaced { reason } => {
                    if undecidable.is_none() {
                        undecidable = Some((entry, reason));
                    }
                }
            }
        }
        match (decided, undecidable) {
            // 戻り値は見ない——盤面から消えたノードが対応表に残っていても、
            // ここで止める理由は無い（`apply_reserved_concurrency` と同じ）
            (Some(variant), _) => {
                graph.set_variant(node, &variant);
            }
            // 保持したうえで、黙らない（規則4）。盤面を触っていないので、いま動いている型を
            // ここで読める（決め打ちにすると `mem-1024` のノードに「128で動いています」と嘘をつく）
            (None, Some((entry, reason))) => {
                report.unresolved.push(UnresolvedReservation {
                    node: Some(node),
                    logical_id: entry.logical_id.clone(),
                    kind: ReservationKind::Variant,
                    reason: UnresolvedReason::VariantUndecidable {
                        now: running_on(entry.service.as_deref(), Some(node), graph),
                        reproducible: reproducible_spellings(
                            entry.service.as_deref(),
                            &reason,
                            catalog,
                        ),
                        reason,
                    },
                });
            }
            (None, None) => {}
        }
    }

    report_variants_without_a_building(&plan, catalog, bindings, overrides, report);
    report_rejected_overrides(&plan, catalog, bindings, overrides, report);
}

/// 使えなかった上書きの報告（docs/25 §8.2）。
///
/// [`apply_variants`] のノード走査に紛れ込ませない——あちらは置けた時点で `break` するので、
/// 導出で置けたリソースの上書き（`Web1: t3.micro` に `x9.enormous`）だけ黙る。だから計画の
/// 全行を1回走る。取り込み（[`crate::iac::build::build_board`]）も同じここを呼ぶ（作り手は1本・
/// docs/24 §5）。
///
/// 正本に無い `LogicalId` への宣言は見ない（撤去と置き換え取り込みが掃除する・docs/25 §3）。
/// 並びは `plan.entries`（`LogicalId` 昇順）。
pub(crate) fn report_rejected_overrides(
    plan: &ImportPlan,
    catalog: &Catalog,
    bindings: &NodeBindings,
    overrides: &SimOverrides,
    report: &mut ReservationReport,
) {
    for entry in &plan.entries {
        // 判断は [`effective_variant`] の1本（docs/25 §2）——ここで引き直さない
        let Some(declared) = effective_variant(entry, overrides, catalog).rejected_override else {
            continue;
        };
        report.rejected_overrides.push(RejectedOverride {
            node: bindings.owner_of(&entry.logical_id),
            logical_id: entry.logical_id.clone(),
            declared,
        });
    }
}

/// 盤面に出ていないリソースぶんの報告。
///
/// 対応表に無いので [`apply_variants`] のノード走査には掛からないが、黙って消えてよい話では
/// ない（`p4d.24xlarge` など。取り込みの `not_placed` は保存されないので、出入りすると消える）。
/// 盤面に出ないのが正常なもの（Listener・未知の型）は載せない（`is_variant_undecidable`）。
///
/// 取り込み（[`crate::iac::build::build_board`]）からも同じ1本を呼ぶ（作り手は1本・docs/24 §5）。
/// `graph` を受け取らない——取り込みで `variant` を射影し直すと、
/// [`crate::iac::build::BuildError::ExistingBindingDiffersFromPlan`] の検査が意味を失う。
/// 並びは `plan.entries`（`LogicalId` 昇順）。
pub(crate) fn report_variants_without_a_building(
    plan: &ImportPlan,
    catalog: &Catalog,
    bindings: &NodeBindings,
    overrides: &SimOverrides,
    report: &mut ReservationReport,
) {
    for entry in &plan.entries {
        // ここでも [`effective_variant`] を通す（docs/25 §2）——通さないと、上書きで建物が
        // 出た後も「盤面には出ていません」と言い続ける
        let EffectivePlacement::Unplaced { reason } =
            effective_variant(entry, overrides, catalog).placement
        else {
            continue;
        };
        if !is_variant_undecidable(&reason) || bindings.owner_of(&entry.logical_id).is_some() {
            continue;
        }
        report.unresolved.push(UnresolvedReservation {
            // 建物が無い——だから指せるノードも無い
            node: None,
            logical_id: entry.logical_id.clone(),
            kind: ReservationKind::Variant,
            reason: UnresolvedReason::VariantUndecidable {
                // 在るふりをしない——建物が無いので「何で動いているか」も無い
                now: SimVariantNow::NoBuilding,
                reproducible: reproducible_spellings(entry.service.as_deref(), &reason, catalog),
                reason,
            },
        });
    }
}

/// いま盤面の建物が何で動いているか（`mem-128` → `MemorySize=128`）。
///
/// 盤面の実際の値から作る（決め打つと、保持された `mem-1024` のノードに嘘を言う）。
/// 逆変換（[`iac_core::plan::variant_properties`]）は表示のためだけに使い、正本へは書き戻さない
/// （利用者が書いていない CFn 値が生える・docs/22 §4.2 規則2）。
fn running_on(service: Option<&str>, node: Option<NodeId>, graph: &Graph) -> SimVariantNow {
    let (Some(service), Some(node)) = (service, node) else {
        return SimVariantNow::NoBuilding;
    };
    let Some(building) = graph.node(node) else {
        return SimVariantNow::NoBuilding;
    };
    let written = iac_core::plan::variant_properties(service, &building.service.variant);
    if written.is_empty() {
        // 内部の ID を代わりに出さない（`mem-128` は読む人の語彙ではない）
        return SimVariantNow::Unnameable;
    }
    SimVariantNow::Properties(
        written
            .iter()
            .map(|(name, value)| format!("{name}={}", spelling_of(value)))
            .collect::<Vec<_>>()
            .join("・"),
    )
}

/// 正本へ書く値の字面（`["arm64"]` は `arm64`）。
fn spelling_of(value: &CfnValue) -> String {
    match value {
        CfnValue::Str(s) => s.clone(),
        // 字面のまま（docs/18 §3.7）——`128` を数として読み直さない
        CfnValue::Num(n) => n.as_str().to_string(),
        // 要素1のリストで書く（docs/22 §4.2 決定4）ので、中身だけ出す
        CfnValue::List(items) => match items.as_slice() {
            [only] => spelling_of(only),
            _ => describe_kind(value),
        },
        other => describe_kind(other),
    }
}

/// シムが再現できる字面（無ければ空）。
///
/// 出どころは [`iac_core::plan::variant_spellings`] の1本（並べ直すと欄のヒントと食い違う）。
fn reproducible_spellings(
    service: Option<&str>,
    reason: &UnplacedReason,
    catalog: &Catalog,
) -> Vec<String> {
    let (Some(service), Some(property)) = (service, reason.property()) else {
        return Vec::new();
    };
    iac_core::plan::variant_spellings(service, property, catalog).unwrap_or_default()
}

/// 「バリアントが決まらない」のか、そもそも盤面に出ないものなのか。
///
/// 盤面に出ない理由の大半は正常（Listener・TargetGroup・盤面に無いサービス）で、全部を
/// 報告すると、書き換えれば直る行（`p4d.24xlarge`）が埋もれる。`match` は網羅で書く——
/// `_ => false` にすると、理由が増えたときに黙って報告されない側へ落ちる。
///
/// 取り込み節の明細（`play::ui::windows::import::summarize`）もこの判定を通す（docs/24 段3）
/// ——「診断が言うぶん」と「取り込み節が言うぶん」の境目は1箇所。
pub(crate) fn is_variant_undecidable(reason: &UnplacedReason) -> bool {
    match reason {
        // どれも正本を書き換えれば直る。人に伝える値がある
        UnplacedReason::VariantNotInCatalog { .. }
        | UnplacedReason::VariantIsExpression { .. }
        | UnplacedReason::VariantNotScalar { .. } => true,
        // 盤面に出ないのが正常（docs/17 §9-1）
        UnplacedReason::NotPrimary | UnplacedReason::UnknownType => false,
        // こちらのカタログの食い違いで、テンプレートの問題ではない。
        // 全サービスの機械照合（`iac_core` の `tests/plan.rs`）が先に気付く
        UnplacedReason::ServiceNotInCatalog { .. } => false,
    }
}

/// 対応表の全ノードへ当て直す（docs/19 §7）。
///
/// ノードに結ばれたリソースのうち `AWS::Lambda::Function` を見る。無ければ未予約——
/// 前の値を残すと「Lambda を別のサービスへ置き換えたのに枠だけ残る」ができる。
///
/// 戻り値は射影できなかったぶんの報告（`#[must_use]`——捨てると「設定したのに効かない」が消える）。
#[must_use]
pub fn apply_reserved_concurrency(
    document: &IaCDocument,
    bindings: &NodeBindings,
    graph: &mut Graph,
) -> ReservationReport {
    let mut report = ReservationReport::default();
    for (node, resources) in bindings.nodes() {
        let function = resources
            .iter()
            .filter_map(|id| document.resources.get(id).map(|r| (id, r)))
            .find(|(_, r)| r.cfn_type == LAMBDA_FUNCTION);
        let reserved = match function {
            None => None,
            Some((id, resource)) => {
                match project_reserved_concurrency(resource.properties.as_ref()) {
                    Projected::Unreserved => None,
                    Projected::Reserved(n) => Some(n),
                    Projected::Unresolved(reason) => {
                        // 未予約として動かすが、黙ってはいない
                        report.unresolved.push(UnresolvedReservation {
                            node: Some(node),
                            logical_id: (*id).clone(),
                            kind: ReservationKind::Reserved,
                            reason,
                        });
                        None
                    }
                }
            }
        };
        // 戻り値は見ない。盤面から消えたノードが対応表に残っていても、
        // ここで止める理由は無い（整合の検査は `check_integrity` の仕事）
        graph.set_reserved_concurrency(node, reserved);

        // Provisioned は Alias / Version から引く（docs/21 §2.5）。
        // ゲーム内で置いた Lambda には Alias も Version も無いので、何も起きない
        let provisioned = match function {
            None => None,
            Some((id, _)) => {
                let (value, unresolved) = project_provisioned(document, id);
                if let Some(reason) = unresolved {
                    report.unresolved.push(UnresolvedReservation {
                        node: Some(node),
                        logical_id: (*id).clone(),
                        kind: ReservationKind::Provisioned,
                        reason,
                    });
                }
                value
            }
        };
        graph.set_provisioned_concurrency(node, provisioned);

        // `Timeout`（docs/22 §4.1）。キーが無ければ導出の上でだけ実物の既定3秒。
        // 読めない値は報告して「効かない」側へ倒す（失敗させると盤面が嘘の理由で詰まる）
        let timeout = match function {
            None => None,
            Some((id, resource)) => match project_timeout(resource.properties.as_ref()) {
                Projected::Unreserved => Some(f64::from(DEFAULT_TIMEOUT_SEC)),
                Projected::Reserved(sec) => Some(f64::from(sec)),
                Projected::Unresolved(reason) => {
                    report.unresolved.push(UnresolvedReservation {
                        node: Some(node),
                        logical_id: (*id).clone(),
                        kind: ReservationKind::Timeout,
                        reason,
                    });
                    // 上限なしとして動かす（失敗させない）
                    None
                }
            },
        };
        graph.set_timeout_sec(node, timeout);

        // `/tmp` の容量（docs/22 §2.3）。未指定だけが既定（追加課金なし）で、
        // 読めない・範囲外は報告して料金へ反映しない（`Timeout` と同じ形）
        let storage = match function {
            None => None,
            Some((id, resource)) => match project_ephemeral_storage(resource.properties.as_ref()) {
                Projected::Unreserved => None,
                Projected::Reserved(mb) => Some(mb),
                Projected::Unresolved(reason) => {
                    report.unresolved.push(UnresolvedReservation {
                        node: Some(node),
                        logical_id: (*id).clone(),
                        kind: ReservationKind::EphemeralStorage,
                        reason,
                    });
                    None
                }
            },
        };
        graph.set_ephemeral_storage_mb(node, storage);
    }
    report
}

/// `Timeout` を読む（docs/22 §4.1 の表そのまま）。
///
/// | 正本 | 結果 |
/// |---|---|
/// | キーが無い | `Unreserved`（＝呼び側が導出のときだけ既定3秒を当てる） |
/// | 整数 `1..=900` | `Reserved(n)` |
/// | 参照式・範囲外・小数・負 | `Unresolved`——推測しない |
fn project_timeout(properties: Option<&PropertyBag>) -> Projected {
    let Some(value) = properties.and_then(|p| p.get(TIMEOUT)) else {
        return Projected::Unreserved;
    };
    match value {
        CfnValue::Num(n) => match n.as_str().parse::<u32>() {
            Ok(sec) if (1..=MAX_TIMEOUT_SEC).contains(&sec) => Projected::Reserved(sec),
            // 範囲外は丸めない——実物が受け付けない値を勝手に有効化しない
            _ => Projected::Unresolved(UnresolvedReason::NotACount {
                raw: n.as_str().to_string(),
            }),
        },
        CfnValue::Expr(_) => Projected::Unresolved(UnresolvedReason::Expression),
        other => Projected::Unresolved(UnresolvedReason::NotANumber {
            raw: describe_kind(other),
        }),
    }
}

/// `EphemeralStorage.Size`（MB）を読む（docs/22 §2.3）。
///
/// `Timeout` と同じ形——読めない書き方を既定512MB扱いにすると「追加課金なし」として黙って通り、
/// 範囲外（`20480` など）をそのまま使うと実物では作れない値が課金対象になる。
/// 実物の範囲は 512〜10,240 MB の整数
/// （[EphemeralStorage](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-properties-lambda-function-ephemeralstorage.html)）。
/// `EphemeralStorage` のキー自体が無いときだけが既定512MB（追加課金なし）。
/// 入れ物が在って `Size`（必須）が無いのは壊れた書き方なので、`Unresolved` として報告する。
fn project_ephemeral_storage(properties: Option<&PropertyBag>) -> Projected {
    let Some(config) = properties.and_then(|p| p.get(EPHEMERAL_STORAGE)) else {
        return Projected::Unreserved;
    };
    // 入れ物そのものが読めない形（参照式など）
    let CfnValue::Map(config) = config else {
        return match config {
            CfnValue::Expr(_) => Projected::Unresolved(UnresolvedReason::Expression),
            other => Projected::Unresolved(UnresolvedReason::NotANumber {
                raw: describe_kind(other),
            }),
        };
    };
    // 入れ物が在るのに `Size` が無いのは「未指定」ではなく壊れた書き方
    let Some(value) = config.get("Size") else {
        return Projected::Unresolved(UnresolvedReason::MissingRequired {
            key: "Size".to_string(),
        });
    };
    match value {
        CfnValue::Num(n) => match n.as_str().parse::<u32>() {
            Ok(mb) if (MIN_EPHEMERAL_STORAGE_MB..=MAX_EPHEMERAL_STORAGE_MB).contains(&mb) => {
                Projected::Reserved(mb)
            }
            // 範囲外は丸めない——実物が受け付けない値を勝手に課金対象にしない
            _ => Projected::Unresolved(UnresolvedReason::NotACount {
                raw: n.as_str().to_string(),
            }),
        },
        CfnValue::Expr(_) => Projected::Unresolved(UnresolvedReason::Expression),
        other => Projected::Unresolved(UnresolvedReason::NotANumber {
            raw: describe_kind(other),
        }),
    }
}

// ============================================================================
// 台数の射影（docs/43 段2）
// ============================================================================

/// 正本から導いた台数が、どこから来たか（docs/43 §5.4）。
///
/// 2種だけ——「上書き」は入らない（`SimOverrides` は台数の数値を持たない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnitsSource {
    /// 正本の `MinSize` / `MaxSize` を使った
    Source,
    /// カタログの `Elastic` へ戻した——理由つき
    CatalogDefault(iac_core::elastic::RangeProblem),
}

/// 1つの ASG について、台数がどう決まったか（画面へ出すのは段3）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedUnits {
    pub node: NodeId,
    pub logical_id: LogicalId,
    pub range: UnitsSource,
    /// 実際に使う範囲（正本から採れたならその値、戻したならカタログ）。
    /// 報告だけで何が起きたか読めるように持つ——画面が導出をやり直さない
    pub min: u32,
    pub max: u32,
    /// 開始台数とその理由（`iac_core::elastic::start_units` の結果）
    pub start: iac_core::elastic::Start,
}

impl DerivedUnits {
    /// 範囲の1行（常時出す要約）。
    ///
    /// 由来を1つの札に潰さない——範囲・開始台数・方式は別の事実である。
    pub fn range_line(&self) -> String {
        let origin = match self.range {
            UnitsSource::Source => "設計図",
            UnitsSource::CatalogDefault(_) => "カタログ既定",
        };
        // `～` は全角チルダ U+FF5E——波ダッシュ `〜` U+301C は同梱フォントにも egui の
        // 既定フォントにも無く、□ になる
        format!("台数: {}～{} 台（{origin}）", self.min, self.max)
    }

    /// 開始台数の1行（常時出す要約）。
    ///
    /// 範囲が正本由来でも、`DesiredCapacity` が読めなければ開始台数は正本由来ではない。
    /// まとめて「正本由来」と言うと嘘になる。
    pub fn start_line(&self) -> String {
        use iac_core::elastic::{DesiredUnusable, StartReason};
        let why = match &self.start.why {
            StartReason::FromSource => "設計図の DesiredCapacity".to_string(),
            StartReason::NoDesired => "範囲の下限（DesiredCapacity は未指定）".to_string(),
            StartReason::MinBecause(DesiredUnusable::OutOfRange { declared, .. }) => {
                format!("範囲の下限（DesiredCapacity {declared} は範囲の外）")
            }
            StartReason::MinBecause(DesiredUnusable::Unreadable(_)) => {
                "範囲の下限（DesiredCapacity を読めません）".to_string()
            }
        };
        format!("開始: {} 台（{why}）", self.start.units)
    }

    /// 範囲を戻した理由（診断へ送る）。正本から採れていれば `None`。
    ///
    /// 常時の要約には出さない——読めなかったときだけの話である。
    pub fn fallback_line(&self) -> Option<String> {
        use iac_core::elastic::RangeProblem;
        let UnitsSource::CatalogDefault(problem) = &self.range else {
            return None;
        };
        let why = match problem {
            RangeProblem::Missing {
                property,
                other_present: true,
            } => format!("{property} が書かれていません（片方だけでは範囲を決められません）"),
            RangeProblem::Missing { .. } => "MinSize も MaxSize も書かれていません".to_string(),
            RangeProblem::Expression { property } => {
                format!("{property} が参照式です（値が決まりません）")
            }
            RangeProblem::NotACount { property, raw } => {
                format!("{property} を台数として読めません（{raw}）")
            }
            RangeProblem::Inverted { min, max } => {
                format!("MinSize({min}) が MaxSize({max}) より大きい範囲です")
            }
            RangeProblem::Unrepresentable { .. } => {
                "MinSize も MaxSize も 0 です（0台で回る建物は盤面に置けません）".to_string()
            }
        };
        Some(format!(
            "{}: {why} → 台数はカタログの既定（{}～{} 台）で動きます",
            self.logical_id.as_str(),
            self.min,
            self.max
        ))
    }
}

/// 方式と速さの1行（常時出す要約）。
///
/// 常にカタログ由来（docs/43 §5.2・§5.3）——
/// `TargetTrackingConfiguration.TargetValue` は読んでいないので、
/// 「AWS のポリシーを再現した」とは言わない。
/// `scale_per_min` に対応する CFn プロパティも無い（`Cooldown` の対応ではない）。
pub fn policy_line(elastic: &Elastic) -> String {
    format!(
        "方式: 使用率 {:.0}% を保つ・毎分 ±{} 台（ゲームのモデル・AWS のポリシー設定は読んでいません）",
        elastic.target_util * 100.0,
        elastic.scale_per_min
    )
}

/// 正本の台数を盤面へ当てる（docs/43 段2）。
///
/// 範囲が正本から採れなければ、範囲も開始台数もカタログの値で決まる（docs/43 §5.5）
/// ——片方だけ正本、という状態を作らない。
///
/// カタログに `Elastic` が無いノード（固定台数のサービス）は触らない——シムの他の段が
/// 想定していない。対応表の全ノードを毎回書き直す（前回の値が残ると、消えた設定が効き続ける）。
pub fn apply_elastic(
    document: &IaCDocument,
    bindings: &NodeBindings,
    graph: &mut Graph,
    catalog: &Catalog,
) -> Vec<DerivedUnits> {
    let mut out = Vec::new();
    for (node, resources) in bindings.nodes() {
        // カタログ側の範囲が要る——戻す先であり、`DesiredCapacity` の判定にも使う
        let catalog_elastic = graph
            .nodes()
            .iter()
            .find(|n| n.id == node)
            .and_then(|n| catalog.resolve(&n.service))
            .and_then(|(_, v)| v.elastic.clone());
        let Some(catalog_elastic) = catalog_elastic else {
            // 台数の概念が無いノード——毎回書き直す規則どおり、消してから次へ
            graph.set_elastic(node, None, None);
            continue;
        };

        let asg = resources
            .iter()
            .filter_map(|id| document.resources.get(id).map(|r| (id, r)))
            .find_map(|(id, r)| iac_core::elastic::derive(r).map(|d| (id, d)));
        let Some((logical_id, derived)) = asg else {
            // 結ばれた ASG が無い＝カタログのまま（報告することも無い）
            graph.set_elastic(node, None, None);
            continue;
        };

        let (elastic, range_source) = match &derived.range {
            iac_core::elastic::Range::FromSource { min, max } => (
                Elastic {
                    min_units: *min,
                    max_units: *max,
                    // 方式と速さはカタログのまま（docs/43 §5.2・§5.3）
                    target_util: catalog_elastic.target_util,
                    scale_per_min: catalog_elastic.scale_per_min,
                },
                UnitsSource::Source,
            ),
            iac_core::elastic::Range::UseCatalog(problem) => (
                catalog_elastic.clone(),
                UnitsSource::CatalogDefault(problem.clone()),
            ),
        };
        // 有効な範囲で開始台数を決める——正本から採れたならその範囲、
        // 戻したならカタログの範囲（docs/43 §5.5 の「導出した MinSize」）
        let start =
            iac_core::elastic::start_units(&derived.desired, elastic.min_units, elastic.max_units);
        let (min, max) = (elastic.min_units, elastic.max_units);
        graph.set_elastic(node, Some(elastic), Some(start.units));
        out.push(DerivedUnits {
            node,
            logical_id: (*logical_id).clone(),
            range: range_source,
            min,
            max,
            start,
        });
    }
    out
}
