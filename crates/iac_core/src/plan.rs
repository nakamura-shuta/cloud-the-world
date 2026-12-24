//! 取り込んだ正本から盤面へ置く候補を作る（docs/17 §9.1 C2a）。
//!
//! # 盤面には触らない
//!
//! 作るのは純粋なデータで、`NodeId` も `Graph` も出てこない。`NodeId` は実在するノードの鍵なので、
//! ノードが無い段階で仮に振ると実体のない対応表ができる。
//! ノードを作って [`NodeBindings`](crate::model::NodeBindings) を結ぶのは C2b。
//!
//! # 置けないものを落とさない
//!
//! 未対応の型も、カタログに無いインスタンスタイプも失敗にしない。正本には残り、export にも出る
//! （docs/17 §9-1 の「未配置」）。落とす代わりに理由を持たせる——`Option<Role>` の `None` だけでは
//! 「カタログに無い」「Role へ写せない」「参照式で確定しない」を区別できず、直せる食い違いが
//! 直せないものに紛れる。
//!
//! # 全リソースぶん作る
//!
//! [`ImportPlan::entries`] は正本の1リソースにつき1件。置けるものだけ集めると未配置一覧が落ちる
//! ——「取り込んだが置けなかったもの」を画面に出すのが C2a の目的の半分。

use sim_core::catalog::{Catalog, Role};

use crate::cfn::{CfnValue, LogicalId};
use crate::ledger::{self, PropType, ScalarType};
use crate::model::{IaCProperties, IaCResource};
use crate::relation;

/// 取り込み1回ぶんの計画（docs/17 §9.1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    /// 正本の全リソースぶん。`LogicalId` の昇順で、1リソース1件。
    ///
    /// 1対1は作り方で保証している——正本の `BTreeMap` をそのまま辿るので、落ちも重複もしない。
    pub entries: Vec<PlannedResource>,
}

impl ImportPlan {
    /// 盤面に置ける候補。`Placeable` の `logical_id` がそのノードの主リソース。
    pub fn placeable(&self) -> impl Iterator<Item = &PlannedResource> {
        self.entries
            .iter()
            .filter(|e| matches!(e.placement, Placement::Placeable { .. }))
    }

    /// 未配置一覧。異常ではない——Listener や TargetGroup はこちらが正常。
    pub fn unplaced(&self) -> impl Iterator<Item = &PlannedResource> {
        self.entries
            .iter()
            .filter(|e| matches!(e.placement, Placement::Unplaced { .. }))
    }

    pub fn get(&self, id: &LogicalId) -> Option<&PlannedResource> {
        self.entries.iter().find(|e| &e.logical_id == id)
    }
}

/// 1リソースぶんの「盤面へどう置くか」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedResource {
    /// [`Placement::Placeable`] のときは、これがそのノードの主リソース（docs/17 §9-1）。
    ///
    /// 未配置のぶんも同じ器に入るので `primary_logical_id` とは呼ばない（Listener の行で誤解される）。
    pub logical_id: LogicalId,
    /// `"AWS::SQS::Queue"`
    pub cfn_type: String,
    /// ゲーム内サービスID。主リソースでなくても分かることがある——`AWS::…::Listener` は
    /// `alb` の部品なので `Some("alb")`。主リソース表と台帳の一致は `tests/relation.rs` が固定する。
    pub service: Option<String>,
    pub placement: Placement,
}

/// 置けるか、置けないか（docs/17 §9.1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    Placeable {
        role: Role,
        /// カタログのバリアントID（`"t3.micro"`）
        variant: String,
        /// どこから決めたか。画面で「なぜこの型になったか」を出すために持つ
        origin: VariantOrigin,
    },
    Unplaced {
        reason: UnplacedReason,
    },
}

/// バリアントの出どころ（docs/17 §9.1）。
/// 「既定を使った」を1つにまとめない——「書いていないので実物と同じ既定」（書けば直る）と
/// 「そもそもテンプレートから決まらない」（書いても直らない）は、人がすべきことが違う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariantOrigin {
    /// テンプレートの設定から決まった。パーツごとに1件ずつ並べる（docs/22 §4.2）。
    ///
    /// 1プロパティに畳まない——`mem-128-arm64` は `MemorySize` と `Architectures` の両方で決まり、
    /// 幹だけでは「なぜ arm64 なのか」も「`Architectures` を書けば変えられる」も出せない。
    /// 「`MemorySize` は書いてあり `Architectures` は未指定」を表すためにも、パーツごとに持つ。
    FromProperties(Vec<PropertyOrigin>),
    /// CFn に対応する設定そのものが無いので既定。何を書いても直らない
    /// （ALB の容量の型・CloudFront の `basic`/`tuned` など）
    NoSuchSettingInCfn { why: &'static str },
    /// 関連リソースには在りうるが、ここでは参照を辿らないので既定
    /// （ASG の `LaunchTemplate`・Fargate の `TaskDefinition`）。
    ///
    /// `NoSuchSettingInCfn` と混ぜない——こちらはテンプレートに書いてあるかもしれず、
    /// 「無いので直せません」と案内すると在る値を無いと言うことになる（docs/17 §5 で読まないだけ）
    NotFollowedFromReferences { why: &'static str },
}

/// バリアントを決める1パーツぶんの出どころ。「書いてあった」（値を直せばよい）と
/// 「書かれていない」（書けば変えられる）を分ける。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyOrigin {
    /// テンプレートのこのプロパティに書いてあった値から決まった
    Written { property: &'static str },
    /// そのプロパティが書かれていないので既定。実物でも既定値が使われる
    Unset { property: &'static str },
}

impl std::fmt::Display for PropertyOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PropertyOrigin::Written { property } => write!(f, "{property} から"),
            PropertyOrigin::Unset { property } => write!(f, "{property} が未指定のため既定"),
        }
    }
}

impl std::fmt::Display for VariantOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // 全パーツを並べる（1パーツなら区切りは出ない）
            VariantOrigin::FromProperties(parts) => {
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        f.write_str("・")?;
                    }
                    write!(f, "{part}")?;
                }
                Ok(())
            }
            VariantOrigin::NoSuchSettingInCfn { why } => {
                write!(f, "対応するCFnの設定が無いため既定（{why}）")
            }
            VariantOrigin::NotFollowedFromReferences { why } => {
                write!(f, "関連リソースを辿らないため既定（{why}）")
            }
        }
    }
}

/// なぜ置けなかったか。理由ごとに人がすべきことが違うので、混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnplacedReason {
    /// 主リソースではない（Listener・TargetGroup・Cluster…）。これが正常——参照から辿って
    /// 詳細に出す（docs/17 §9-1）
    NotPrimary,
    /// 台帳にも主リソース表にも無い型。捨てていない——値は正本に在り、export にも出る
    UnknownType,
    /// 主リソースなのにカタログにサービスが無い＝Role へ写せない。
    ///
    /// これだけはこちらの食い違い（主リソース表とカタログのずれ）。`tests/plan.rs` が全サービスを
    /// 機械照合しているので、出たらカタログ側が壊れている
    ServiceNotInCatalog { service: String },
    /// `InstanceType: p4d.24xlarge` のように、カタログに無いバリアント。
    /// 実物としては正しいテンプレートなので、未対応と出す
    VariantNotInCatalog {
        property: &'static str,
        value: String,
    },
    /// バリアントを決める値が参照式（`{"Ref": …}` / `Fn::If` など）。参照は解決しない（docs/17 §5）
    VariantIsExpression { property: &'static str },
    /// バリアントを決める値が文字列でも数値でもない（リスト・マップ・真偽値）。
    /// テンプレートが壊れている場合で、`VariantIsExpression` とは原因が違う
    VariantNotScalar { property: &'static str },
}

impl UnplacedReason {
    /// 決め手のプロパティ名（無い理由もある）。
    ///
    /// 呼び側が [`Display`](std::fmt::Display) の字面から名前を拾い直さないために持つ。
    pub fn property(&self) -> Option<&'static str> {
        match self {
            UnplacedReason::VariantNotInCatalog { property, .. }
            | UnplacedReason::VariantIsExpression { property }
            | UnplacedReason::VariantNotScalar { property } => Some(property),
            // バリアントの話ですらない——盤面に出ないのが正常な理由たち
            UnplacedReason::NotPrimary
            | UnplacedReason::UnknownType
            | UnplacedReason::ServiceNotInCatalog { .. } => None,
        }
    }
}

impl std::fmt::Display for UnplacedReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UnplacedReason::NotPrimary => {
                write!(f, "主リソースではありません（部品として詳細に出ます）")
            }
            UnplacedReason::UnknownType => {
                write!(f, "未対応の型です（値は保持され、書き出しにも出ます）")
            }
            UnplacedReason::ServiceNotInCatalog { service } => {
                write!(f, "サービス {service} がカタログにありません")
            }
            UnplacedReason::VariantNotInCatalog { property, value } => {
                write!(f, "{property} の {value} は未対応です")
            }
            UnplacedReason::VariantIsExpression { property } => {
                write!(f, "{property} が参照式なので確定できません")
            }
            UnplacedReason::VariantNotScalar { property } => {
                write!(f, "{property} の値が文字列でも数値でもありません")
            }
        }
    }
}

// =============================================================================
// バリアントの決め方
// =============================================================================

/// サービスごとに、バリアントをどう決めるか（docs/17 §9.1）。
///
/// 主リソース表の置けるサービスをちょうど1度ずつ並べる。「無ければ既定」にしないのは、
/// 足し忘れが既定に化けて黙るため——`tests/plan.rs` が過不足を機械照合する。
struct VariantRule {
    service: &'static str,
    from: VariantSource,
}

enum VariantSource {
    /// テンプレートのこのパーツ列から決まる。未指定なら既定（実物でも既定値が使われる）。
    ///
    /// 1プロパティに固定しないのは、`MemorySize` × `Architectures` のように複数の設定から
    /// 1つのバリアントが決まることがあるため（docs/22 §4.2 決定2）
    Properties(&'static [VariantPart]),
    /// CFn に対応する設定そのものが無いので、カタログの既定を使う
    NoSuchSetting { why: &'static str },
    /// 関連リソースには在りうるが、ここでは参照を辿らないので既定を使う
    NotFollowed { why: &'static str },
}

/// バリアントIDを組み立てる1パーツ（docs/22 §4.2 決定2）。
///
/// | 並びの位置 | 役割 |
/// |---|---|
/// | 先頭 | 幹。バリアントIDの残り全部を占める（`mem-128`） |
/// | 2つ目以降 | 接尾辞。宣言された字面を末尾へ足す（`mem-128` ＋ `-arm64`） |
struct VariantPart {
    /// CFn プロパティ名。こちらが正本で、バリアントIDのほうが導出値（docs/20 §1.6）
    name: &'static str,
    shape: VariantShape,
    /// 未指定のときの既定と、配置のとき正本へ書かない値（docs/22 §4.2 決定6）
    default: PartDefault,
}

/// 未指定時の既定と配置時に正本へ書かない値を、1つの宣言で表す（docs/22 §4.2 決定6）。
/// 別々のフィールドにすると、取り込みと配置で別判断になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartDefault {
    /// 未指定 → カタログの既定バリアントへ倒す（`MemorySize` / `InstanceType`）。配置 → 常に書く
    UseCatalogDefault,
    /// 未指定 → 導出の上でだけこの字面として扱う（正本へ書き足さない）。
    /// 配置 → この値のときは正本へ書かない（`Architectures` の `x86_64`）
    Implicit(&'static str),
}

impl PartDefault {
    /// 未指定のときに当てる字面（`Implicit` のときだけ在る）。
    ///
    /// 同じ字面が前向き（[`VariantPart::contribution`]）と逆向き（[`VariantPart::take_from_end`]）の
    /// 両方を決める——片方だけ直すことが型の上でできないのが決定6の要点。
    fn implicit(self) -> Option<&'static str> {
        match self {
            PartDefault::UseCatalogDefault => None,
            PartDefault::Implicit(text) => Some(text),
        }
    }
}

/// テンプレートの値からバリアントIDへの写し方。
enum VariantShape {
    /// 値がそのままバリアントID（`t3.micro` / `db.t3.small`）
    AsIs,
    /// `MemorySize: 128` → `mem-128`
    Prefixed(&'static str),
    /// 接尾辞（`Architectures: ["arm64"]` → `mem-128` ＋ `-arm64`）。
    ///
    /// ここに宣言した字面だけが接尾辞になる（`["mips"]` は未対応）。[`PartDefault::Implicit`] の
    /// 字面は ID へ寄与しないので、ここには書かない（docs/22 §4.2 決定1: x86_64 は無印）
    Suffix(&'static [&'static str]),
    /// 正本の字面とバリアントIDを、対応表で結ぶ（docs/51 §4.1）。
    ///
    /// `AsIs` では足りない場合に使う——DynamoDB の `BillingMode` は `PAY_PER_REQUEST` /
    /// `PROVISIONED` という大文字の列挙で、そのままバリアントIDにすると画面で浮く。
    ///
    /// `(正本の字面, バリアントID)` の並び。どちらの向きもこの1つの表から引くので、片方だけ
    /// 直せない（[`VariantShape::to_variant`] と [`VariantShape::take_from_end`]）。
    /// 表に無い字面は `None`——推測で ID を作らない。
    Lookup(&'static [(&'static str, &'static str)]),
    /// 多対一（docs/60 §3.2）——`Lookup` と違い、逆向きが一意に決まらない。
    ///
    /// Bedrock は36のモデルIDが4つの価格帯へ落ちるので、価格帯ごとの「代表」を宣言して
    /// そちらへ戻す（[`crate::model_tier::REPRESENTATIVES`]）。これは正本を書き換える道ではない
    /// ——`variant_properties` は本番では通らず、往復の番人と表示のためだけに使う
    /// （docs/40 §4.4.2・人が打った ARN は残る）。
    ///
    /// 表に無いモデルは `None`——既定へ落とすと「値段が出ているのに実は当てずっぽう」になる。
    ModelTier,
}

impl VariantShape {
    /// 形の上での寄与。`None` は宣言していない字面（[`VariantShape::Suffix`] のみ）。
    fn to_variant(&self, text: &str) -> Option<String> {
        match self {
            VariantShape::AsIs => Some(text.to_string()),
            VariantShape::Prefixed(p) => Some(format!("{p}{text}")),
            VariantShape::Suffix(values) => values.contains(&text).then(|| format!("-{text}")),
            // 表に在る字面だけ。無い値は「未対応」として `None`
            VariantShape::Lookup(table) => table
                .iter()
                .find(|(cfn, _)| *cfn == text)
                .map(|(_, id)| (*id).to_string()),
            // ARN からモデルIDを取り、価格帯を引く。表に無ければ `None`
            VariantShape::ModelTier => crate::model_tier::model_id_of_arn(text)
                .and_then(crate::model_tier::variant_of_model)
                .map(str::to_string),
        }
    }

    /// 逆向き（docs/20 §1.6）——バリアントIDの末尾からこのパーツぶんを剥がし、
    /// `(残り, 正本へ書く値の字面)` を返す。
    ///
    /// [`VariantShape::to_variant`] と必ず隣に置く。離すと片方だけ直って取り込みと配置で対応が食い違う。
    ///
    /// `-` で割らない（docs/22 §4.2 決定2）——割ると `mem-128` が `mem` と `128` になる。接尾辞パーツは
    /// 宣言された字面と完全一致したときだけ剥がれ、幹のパーツは残り全部を取る（残りは常に空）。
    ///
    /// 形が合わなければ `None`（`mem-` が付いていない Lambda のバリアントなど）——推測で値を作らない。
    fn take_from_end<'a>(&self, id: &'a str) -> Option<(&'a str, String)> {
        match self {
            VariantShape::AsIs => Some(("", id.to_string())),
            VariantShape::Prefixed(p) => id.strip_prefix(p).map(|text| ("", text.to_string())),
            VariantShape::Suffix(values) => values.iter().find_map(|v| {
                id.strip_suffix(&format!("-{v}"))
                    .map(|rest| (rest, (*v).to_string()))
            }),
            // 幹のパーツなので残りは空（`AsIs` と同じ）。`Lookup` を接尾辞に使うと「残り」の扱いが2通りになる
            VariantShape::Lookup(table) => table
                .iter()
                .find(|(_, v)| *v == id)
                .map(|(cfn, _)| ("", (*cfn).to_string())),
            // 代表モデルの ARN へ戻す（幹なので残りは空）。多対一なので元の ARN には戻らない
            VariantShape::ModelTier => crate::model_tier::arn_for_variant(id).map(|arn| ("", arn)),
        }
    }
}

impl VariantPart {
    /// 前向き——正本の値の字面から、バリアントIDへの寄与を返す。
    ///
    /// `None` は規則が宣言していない字面（`Architectures: ["mips"]`）。推測しない——`-mips` を作って
    /// カタログを引きに行くと、「未対応の値」と「カタログに無い組み合わせ」が同じ顔になる。
    fn contribution(&self, text: &str) -> Option<String> {
        // `Implicit` に宣言した字面は ID へ寄与しない（決定1: x86_64 は無印）。
        // 逆向きで「正本へ書かない」を決めるのと同じ字面
        if self.default.implicit() == Some(text) {
            return Some(String::new());
        }
        self.shape.to_variant(text)
    }

    /// 逆向き——バリアントIDの末尾からこのパーツぶんを剥がし、`(残り, 正本へ書く字面)` を返す。
    /// 字面が `None` なら「正本へ書かない」。[`VariantPart::contribution`] と必ず隣に置く。
    fn take_from_end<'a>(&self, id: &'a str) -> Option<(&'a str, Option<String>)> {
        match self.shape.take_from_end(id) {
            Some((rest, text)) => Some((rest, Some(text))),
            // 剥がせない＝この設定の接尾辞が付いていない。`Implicit` なら「書かない」が正解
            // （決定3: `mem-128` に `Architectures` は書かない）。そうでなければ形が合っていないので、
            // 推測で値を作らずに全部やめる
            None => self.default.implicit().map(|_| (id, None)),
        }
    }

    /// 未指定のとき、バリアントIDへ何を足すか（決定6の前半）。
    fn unset_contribution(&self, catalog_default: &str) -> String {
        match self.default {
            // 幹が未指定——カタログの既定バリアントへ倒す（実物でも既定が使われる）
            PartDefault::UseCatalogDefault => catalog_default.to_string(),
            // 書いてあったのと同じ道を通す（`contribution` は `Implicit` の字面に必ず「寄与なし」と答える）
            PartDefault::Implicit(text) => self.contribution(text).unwrap_or_default(),
        }
    }
}

static VARIANT_RULES: [VariantRule; 16] = [
    // CFn に対応する設定が無いもの——何を書いても決まらない
    r(
        "alb",
        VariantSource::NoSuchSetting {
            why: "ALBに容量の型は無い（LCUで従量課金）",
        },
    ),
    // プロトコルが variant を決める（docs/54 §2.2）——同じ `Api` 型が2つの別物を作る
    // （`HTTP` / `WEBSOCKET`）。シムは WebSocket を表せないが、正本の設定が盤面から読めることに
    // 意味がある（利用者判断）。台帳の `sim_effect` は 🔨（選べるが予測は変わらない）。
    r(
        "apigateway",
        VariantSource::Properties(&[VariantPart {
            name: "ProtocolType",
            shape: VariantShape::Lookup(&[("HTTP", "http"), ("WEBSOCKET", "websocket")]),
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    r(
        "cloudfront",
        VariantSource::NoSuchSetting {
            why: "basic/tuned はゲーム側の刻みで、対応するCFnの設定が無い",
        },
    ),
    // EventBridge に容量の型は無い（docs/56）——受けた出来事の従量だけ。
    //
    // `EventBusName` を variant にしない——料金を分けているのは「誰が publish したか」であってバスでは
    // ない（カスタムバスに AWS のサービスの出来事は届かないので相関はする）。相関を根拠に割ると
    // 「バスを変えたら値段が変わる」という別の嘘になる。
    r(
        "eventbridge",
        VariantSource::NoSuchSetting {
            why: "EventBridgeに容量の型は無い（受けた出来事の従量課金だけ）",
        },
    ),
    // FIFO かどうかで別物（docs/57 §4.3）——`createOnly` なので後から変えられない。
    // 見た目だけではなく、FIFO が盤面で配れるのは SQS だけ（`board::wiring::can_connect_variant` が絞る）。
    r(
        "sns",
        VariantSource::Properties(&[VariantPart {
            name: "FifoTopic",
            shape: VariantShape::Lookup(&[("true", "fifo"), ("false", "standard")]),
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    // どのモデルを呼ぶかで値段が変わる（docs/60 §3.2）——36のモデルIDが4つの価格帯へ落ちる
    // （多対一なので `Lookup` では書けない）。入れ子のプロパティ `ModelSource.CopyFrom` を見る。
    // 親が `createOnly` なので、変えると作り直しになる。表に無いモデルは既定へ落とさず
    // `VariantNotInCatalog` で報せる
    r(
        "bedrock",
        VariantSource::Properties(&[VariantPart {
            name: "ModelSource.CopyFrom",
            shape: VariantShape::ModelTier,
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    r(
        "s3",
        VariantSource::NoSuchSetting {
            why: "S3に容量の型は無い",
        },
    ),
    r(
        "sqs",
        VariantSource::NoSuchSetting {
            why: "SQSに容量の型は無い",
        },
    ),
    // 関連リソースには在るが、ここでは辿らないもの——書いてあっても読まない
    r(
        "asg",
        VariantSource::NotFollowed {
            why: "台数の型は LaunchTemplate 側にあり、参照を解決しないと読めない（docs/17 §5）",
        },
    ),
    r(
        "fargate",
        VariantSource::NotFollowed {
            why: "vCPU/メモリは TaskDefinition 側にあり、参照を解決しないと読めない",
        },
    ),
    // テンプレートから決まるもの
    r(
        "ec2",
        VariantSource::Properties(&[VariantPart {
            name: "InstanceType",
            shape: VariantShape::AsIs,
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    // `CacheNodeType` はそのまま variant（`cache.t3.micro`）。`CacheCluster` と `ReplicationGroup` の
    // 両方に同じ名前で在るので、どちらから来ても同じ規則で読める（docs/46 段3）。
    // `Engine` は混ぜない——Redis と Memcached で単価はほぼ同じで、混ぜると variant が倍に増える（docs/20 §2）
    r(
        "elasticache",
        VariantSource::Properties(&[VariantPart {
            name: "CacheNodeType",
            shape: VariantShape::AsIs,
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    r(
        "lambda",
        VariantSource::Properties(&[
            VariantPart {
                name: "MemorySize",
                shape: VariantShape::Prefixed("mem-"),
                default: PartDefault::UseCatalogDefault,
            },
            // x86_64 は無印（docs/22 §4.2 決定1）——明示すると既存カタログIDとセーブデータを全部
            // 書き換えることになる。実物の既定も x86_64 なので、無印＝既定で一致する。
            // `Implicit("x86_64")` が両方向を決める（決定6）: 未指定は x86_64 として導出し、
            // 配置では `["x86_64"]` を正本へ書かない
            VariantPart {
                name: "Architectures",
                shape: VariantShape::Suffix(&["arm64"]),
                default: PartDefault::Implicit("x86_64"),
            },
        ]),
    ),
    r(
        "rds",
        VariantSource::Properties(&[VariantPart {
            name: "DBInstanceClass",
            shape: VariantShape::AsIs,
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    // 課金方式が variant を決める（docs/51 §4.1）——DynamoDB にインスタンス型は無い。
    // `AsIs` にしないのは `PAY_PER_REQUEST` がそのまま ID になると画面で浮くため。
    // 確保容量（RCU/WCU）では切らない（docs/51 §4.1 案C）——実テンプレートの RCU は任意の数なので、
    // 宣言した字面以外が来ると variant が決まらない。
    r(
        "dynamodb",
        VariantSource::Properties(&[VariantPart {
            name: "BillingMode",
            shape: VariantShape::Lookup(&[
                ("PAY_PER_REQUEST", "on-demand"),
                ("PROVISIONED", "provisioned"),
            ]),
            default: PartDefault::UseCatalogDefault,
        }]),
    ),
    // 見張るものに容量の型は無い（docs/68 §2 ①）——1台＝1つの警報原因で、大きさを選ぶ設定が無い。
    // `ComparisonOperator` や `Threshold` は「何をどう見張るか」で、シムの挙動の型（variant）ではない
    // （正本の値としては台帳が持つ）。
    r(
        "cloudwatch",
        VariantSource::NoSuchSetting {
            why: "見張るものに容量の型は無い（1台が1つの警報原因を見る）",
        },
    ),
];

const fn r(service: &'static str, from: VariantSource) -> VariantRule {
    VariantRule { service, from }
}

fn rule_for(service: &str) -> Option<&'static VariantRule> {
    VARIANT_RULES.iter().find(|r| r.service == service)
}

/// 選んだバリアント → 正本へ書くプロパティ（docs/20 §1.6）。
///
/// 取り込みの正本 → `variant`（`place`）と同じ `VARIANT_RULES` から導く——配置側に別表を作ると、
/// 同じ対応が2か所にあって片方が古くなる。パーツ列を後ろから剥がす（docs/22 §4.2 決定2）。
///
/// 空を返すのは:
///
/// | | |
/// |---|---|
/// | `NoSuchSetting` | CFn に対応する設定が無い（ALB / CloudFront / S3 / SQS など） |
/// | `NotFollowed` | 関連リソース側に在る（ASG / Fargate）。docs/20 §1.1 で作らないと決めた |
/// | 形が合わない | `mem-` の付かない Lambda バリアントなど。推測で値を作らない |
/// | 型が引けない | 台帳に無いプロパティ（起こらない想定） |
///
/// どれか1つでも形が合わなければ全部やめる——半端に書いた正本からは元のバリアントへ戻れない。
/// 値の型は台帳から引く（ここで決め打つと、台帳と食い違ったときに気付けない）。
pub fn variant_properties(service: &str, variant: &str) -> Vec<(&'static str, CfnValue)> {
    let Some(rule) = rule_for(service) else {
        return Vec::new();
    };
    let VariantSource::Properties(parts) = &rule.from else {
        return Vec::new();
    };
    let Some(cfn_type) = crate::relation::placeable_primary_of(PROVIDER, service) else {
        return Vec::new();
    };
    let Some(spellings) = written_spellings(parts, variant) else {
        return Vec::new();
    };
    let mut written = Vec::with_capacity(parts.len());
    for (name, text) in spellings {
        // 字面が無い＝正本へ書かない（決定3・決定6）。「形が合わなかった」（[`written_spellings`] の
        // `None`）とは別の正常な結果——`mem-128` を置いたら `Architectures` は書かない
        let Some(text) = text else { continue };
        let Some(value) = value_for(cfn_type, name, text) else {
            return Vec::new();
        };
        written.push((name, value));
    }
    written
}

/// バリアントIDを、パーツごとの「正本へ書く字面」へ割り戻す（docs/20 §1.6）。
///
/// 返るのは宣言順の `(プロパティ名, 字面)`。字面が `None` は正本へ書かない（決定3・決定6）。
/// 全体が `None` なのは形が合わないとき——推測で値を作らない。
///
/// [`variant_properties`]（正本へ書く値）と [`variant_spellings`]（シムが再現できる字面）が
/// 同じここを通る。2か所に書くと、書ける値と見せる値がずれる。
fn written_spellings(
    parts: &'static [VariantPart],
    variant: &str,
) -> Option<Vec<(&'static str, Option<String>)>> {
    let mut rest = variant;
    let mut written = Vec::with_capacity(parts.len());
    // 後ろのパーツから剥がす。先頭（幹）が最後に残りを引き取る
    for part in parts.iter().rev() {
        let (remaining, text) = part.take_from_end(rest)?;
        written.push((part.name, text));
        rest = remaining;
    }
    // 剥がした順は宣言と逆なので戻す
    written.reverse();
    Some(written)
}

/// 正本へ書く値を台帳の型で作る。台帳に無いプロパティなら `None`。
fn value_for(cfn_type: &str, name: &str, text: String) -> Option<CfnValue> {
    let def = crate::ledger::find(cfn_type, name)?;
    match def.ty {
        // `array<T>` は要素1のリストで書く（docs/22 §4.2 決定4の裏返し）。
        // 読むときも要素1のリストだけ読む——同じ台帳の型が両方向を決める
        PropType::List(inner) => Some(CfnValue::List(vec![scalar_for(*inner, text)?])),
        ty => scalar_for(ty, text),
    }
}

/// スカラ1つを台帳の型で作る。
fn scalar_for(ty: PropType, text: String) -> Option<CfnValue> {
    Some(match ty {
        // 整数は数として書く。文字列で書くと台帳の型と食い違う
        PropType::Scalar(ScalarType::Int) | PropType::Scalar(ScalarType::Num) => {
            CfnValue::num(&text).ok()?
        }
        // 真偽値は真偽値で書く（docs/57 §4.3）——`read_scalar` が `Bool` を字面にした対。
        // 文字列で書くと `true` が `"true"` に化け、往復で元と違うテンプレートになる。
        // 表に無い字面は作らない
        PropType::Scalar(ScalarType::Bool) => match text.as_str() {
            "true" => CfnValue::Bool(true),
            "false" => CfnValue::Bool(false),
            _ => return None,
        },
        _ => CfnValue::Str(text),
    })
}

/// シムが再現できる字面。無ければ `None`。
///
/// 「実 AWS に書ける値」ではない（docs/22 §4.2）。カタログに在るのはシムが再現できる型で、
/// `p4d.24xlarge` は実 AWS で有効なのにここには出てこない。この一覧で欄を閉じてはいけない
/// ——閉じると実 AWS の値を正本へ書けなくなり、CDK 用のテンプレートが作れなくなる。
/// 欄を閉じてよいものは [`field_choices`] が別に答える。
///
/// 使い道は文言——欄のヒント（`edit::reproducible_note`）と射影の報告（`iac::projection`）に出す。
/// 出どころはここ1本。
///
/// | パーツの形 | 字面 | どこから |
/// |---|---|---|
/// | `Suffix` | `x86_64` / `arm64` | 規則が宣言した字面と `Implicit` の既定 |
/// | `AsIs` | `t3.micro` … `m5.large` / `db.t3.small` | カタログのバリアントIDを割り戻す |
/// | `Prefixed` | `128` / `1024` | 同上（`mem-128` から `mem-` を剥がす） |
/// | `Lookup` | 表の正本側の字面 | 表がそのまま値域 |
/// | `ModelTier` | 値段を出せるモデルの ARN | `model_tier::MODEL_TIERS` |
///
/// `Suffix` が台帳を見ないのは、台帳が `Architectures` を `array<string>` にしか持っていない
/// （要素側の候補が生成で落ちている）ため。カタログも見ない——既定の字面（`x86_64`）はどの
/// バリアントIDにも現れない。幹が見るのはカタログで、シムが動かせるのはカタログに在る型だけだから。
/// ID から字面へ戻すのは `written_spellings`——逆変換を書き写さない。
///
/// variant を決めるプロパティに限る。ID や ARN の並び（`SecurityGroupIds`）には関係しない。
pub fn variant_spellings(service: &str, property: &str, catalog: &Catalog) -> Option<Vec<String>> {
    // 別世界のカタログでは何も答えない（[`PlanError::CatalogProviderMismatch`] と同じ理由）——
    // `VARIANT_RULES` も台帳も AWS の型しか知らないので、AWS の字面を他所の字面として出してしまう
    if catalog.provider != PROVIDER {
        return None;
    }
    let (parts, part) = variant_part(service, property)?;
    let out: Vec<String> = match &part.shape {
        VariantShape::Suffix(values) => {
            // 既定の字面も入れる——`x86_64` は接尾辞を持たないので `Suffix` には無い
            let mut out: Vec<String> = part
                .default
                .implicit()
                .map(str::to_owned)
                .into_iter()
                .collect();
            out.extend(values.iter().map(|v| (*v).to_string()));
            out
        }
        // `Lookup` は表がそのまま値域。カタログを見ないのは、表に在ってカタログに無い字面も
        // 正本に書ける値だから（バリアントが未定義でも取り込みは通る）
        VariantShape::Lookup(table) => table.iter().map(|(cfn, _)| (*cfn).to_string()).collect(),
        // 値段を出せるモデルの ARN 全部（docs/60 §3.2。variant は4つだが字面は36ある）
        VariantShape::ModelTier => crate::model_tier::MODEL_TIERS
            .iter()
            .map(|t| {
                format!(
                    "arn:aws:bedrock:{}::foundation-model/{}",
                    crate::model_tier::TIER_ARN_REGION,
                    t.model_id
                )
            })
            .collect(),
        // 幹はカタログのバリアントIDを割り戻す（剥がし方の違いは [`written_spellings`] に任せる）
        VariantShape::AsIs | VariantShape::Prefixed(_) => {
            let def = catalog.service(service)?;
            let mut out: Vec<String> = Vec::new();
            for variant in &def.variants {
                // 形が合わない ID は飛ばす（パーツが増えたときに黙って壊れない）
                let Some(text) = spelling_of(parts, property, &variant.id) else {
                    continue;
                };
                // 接尾辞違いの ID は同じ幹を指す（`mem-128` と `mem-128-arm64`）。宣言順のまま重複だけ落とす
                if !out.contains(&text) {
                    out.push(text);
                }
            }
            out
        }
    };
    (!out.is_empty()).then_some(out)
}

/// 候補が多いときは畳んで見せる。
///
/// Bedrock の 36本の ARN（1本 70字）を1行に並べると読めない。数を減らすのではなく、共通の頭
/// （`arn:aws:bedrock:<リージョン>::foundation-model/`）を1度だけ出し、後ろを並べる。それでも多ければ
/// 先頭だけ出して「ほか何件」と言う。
///
/// 候補を「選ばせる」形にはしない（docs/22 §4.2）——正本は実 AWS で有効な値を何でも持てなければ
/// ならない。ここは案内であって制限ではない。
pub fn summarize_spellings(spellings: &[String]) -> String {
    const SHOWN: usize = 5;
    if spellings.len() <= SHOWN {
        return spellings.join(" / ");
    }
    let prefix = common_prefix_up_to_slash(spellings);
    let tail: Vec<&str> = spellings
        .iter()
        .map(|s| s.strip_prefix(&prefix).unwrap_or(s))
        .take(SHOWN)
        .collect();
    let rest = spellings.len() - SHOWN;
    if prefix.is_empty() {
        format!("{} ほか{rest}件", tail.join(" / "))
    } else {
        format!("{prefix}… の {} ほか{rest}件", tail.join(" / "))
    }
}

/// `/` までで揃っている共通の頭（無ければ空）。
///
/// `/` で切るのは、途中で切ると読めない字面になるから（`…foundation-model/qwen.qwen3-` のように切らない）。
fn common_prefix_up_to_slash(items: &[String]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let mut end = 0;
    for (i, _) in first.match_indices('/') {
        let cut = i + 1;
        if items.iter().all(|s| s.starts_with(&first[..cut])) {
            end = cut;
        } else {
            break;
        }
    }
    first[..end].to_string()
}

/// 欄を候補に閉じてよいプロパティ。閉じてよくなければ `None`。
///
/// [`variant_spellings`] と同じ字面を返すが、問いが違う——あちらは「シムが再現できるのは何か」、
/// こちらは「実 AWS に書けるのがこれで全部か」。混ぜると、正本が実 AWS の値を持てなくなる
/// （正本は CDK 書き出しと実システムの取り込みのためにあるので、実 AWS で有効な値を何でも持てなければならない）。
///
/// | パーツの形 | 閉じるか | なぜ |
/// |---|---|---|
/// | `Suffix` | 閉じる | `Architectures` は実 AWS でも `x86_64` / `arm64` の2つだけ。宣言した字面が値域そのもの |
/// | `Lookup` | 閉じる | 表そのものが宣言した値域。表に無い字面はバリアントを決められない |
/// | `AsIs` | 閉じない | `InstanceType` / `DBInstanceClass` は実 AWS にもっと在る（`p4d.24xlarge`） |
/// | `Prefixed` | 閉じない | `MemorySize` は 128〜10240 の整数。数なので、候補の欄にすると `edit::round_trips` の文字列の腕に当たらず全部 JSON 欄へ落ちる |
/// | `ModelTier` | 閉じない | 表の36件は「シムが値段を出せる範囲」。東京だけで48モデル在り、`inference-profile/` の ARN も書ける |
///
/// `Suffix` のパーツを足すときはここを読む——閉じてよいのは宣言した字面が実 AWS の値域と一致するときだけ。
///
/// 候補の外の値を弾く仕組みはここに作らない——閉じた欄に候補外の値が来ても
/// `edit::edit_widget` が生の JSON 欄へ落とす（`round_trips`）ので、値は失われない。
pub fn field_choices(service: &str, property: &str, catalog: &Catalog) -> Option<Vec<String>> {
    let (_, part) = variant_part(service, property)?;
    match &part.shape {
        VariantShape::Suffix(_) => variant_spellings(service, property, catalog),
        // 表そのものが値域（候補外の値が来ても `edit::edit_widget` が生の JSON 欄へ落とす）
        VariantShape::Lookup(_) => variant_spellings(service, property, catalog),
        // 実 AWS に書ける範囲ではない。閉じず、表に無い値は失われずに `VariantNotInCatalog` で報せる
        VariantShape::ModelTier => None,
        VariantShape::AsIs | VariantShape::Prefixed(_) => None,
    }
}

/// このプロパティを決めているパーツと、そのパーツ列（割り戻しに要る）。
fn variant_part(
    service: &str,
    property: &str,
) -> Option<(&'static [VariantPart], &'static VariantPart)> {
    let rule = rule_for(service)?;
    let VariantSource::Properties(parts) = &rule.from else {
        return None;
    };
    parts
        .iter()
        .find(|p| p.name == property)
        .map(|p| (*parts, p))
}

/// バリアントIDのうち、このプロパティへ書かれる字面（無ければ `None`）。
fn spelling_of(parts: &'static [VariantPart], property: &str, variant: &str) -> Option<String> {
    written_spellings(parts, variant)?
        .into_iter()
        .find(|(name, _)| *name == property)?
        .1
}

/// 機械照合のために表を外へ見せる。`(サービス, 決め手のプロパティ列)`——列が空＝カタログの既定を使う。
///
/// `VariantShape` のような中の都合まで公開の約束にしないため、照合に要るこの2列だけにしてある。
/// プロパティを1つに絞らない——複数の設定から決まるとき（docs/22 §4.2）、残りが照合から抜けて黙る。
pub fn variant_rules() -> Vec<(&'static str, Vec<&'static str>)> {
    VARIANT_RULES
        .iter()
        .map(|r| {
            (
                r.service,
                match &r.from {
                    VariantSource::Properties(parts) => parts.iter().map(|p| p.name).collect(),
                    VariantSource::NoSuchSetting { .. } | VariantSource::NotFollowed { .. } => {
                        Vec::new()
                    }
                },
            )
        })
        .collect()
}

// =============================================================================
// 計画を作る
// =============================================================================

/// この計画が読める正本のプロバイダ。
///
/// CFn テンプレートも `Describe`/`List` も定義上 AWS で、[`crate::ledger`] も `PRIMARY_RESOURCES` も
/// AWS の型しか知らない。別世界（Google Cloud / Azure）を足すときは、そちらの台帳と主リソース表を
/// 用意して別の入口を作る（docs/03 §6）——この定数を書き換えるのではない。
pub const PROVIDER: &str = "aws";

/// 計画を作れなかった理由。個々のリソースが置けないこととは別で、そもそも読み合わせが成立しない状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// 別プロバイダのカタログを渡された。
    ///
    /// 未配置として黙って返さない。台帳は AWS の型しか知らないので、GCP のカタログで読むと
    /// `AWS::…::Listener` が「主リソースではない」というもっともらしい嘘になり、サービスIDが
    /// たまたま一致すれば誤って置けてしまう
    CatalogProviderMismatch {
        expected: &'static str,
        actual: String,
    },
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::CatalogProviderMismatch { expected, actual } => write!(
                f,
                "カタログのプロバイダが {actual} です（{expected} のカタログが要ります）"
            ),
        }
    }
}

impl std::error::Error for PlanError {}

/// 正本から計画を作る。純関数——盤面もカタログも書き換えない。
///
/// プロバイダは引数で受け取らない——呼び側に渡させると、カタログ側のプロバイダと食い違ったまま
/// 通り、誤って `Placeable` になるか、すべてが「主リソースではない」になる。どちらも静かに嘘をつく。
pub fn plan_import(props: &IaCProperties, catalog: &Catalog) -> Result<ImportPlan, PlanError> {
    if catalog.provider != PROVIDER {
        return Err(PlanError::CatalogProviderMismatch {
            expected: PROVIDER,
            actual: catalog.provider.clone(),
        });
    }
    Ok(ImportPlan {
        // 正本をそのまま辿る。件数も順序もここで決まるので、取りこぼし・二重数えが構造として起こらない
        entries: props
            .iter()
            .map(|(id, res)| plan_resource(id, res, catalog))
            .collect(),
    })
}

/// 1つのリソースの計画。選んだ建物だけを毎フレーム引く呼び手のためのもので、中身は [`plan_import`] と同じ。
///
/// カタログのプロバイダは見ない（食い違いを止めるのは [`plan_import`]）。
pub fn plan_resource(id: &LogicalId, res: &IaCResource, catalog: &Catalog) -> PlannedResource {
    // 自前で `PRIMARY_RESOURCES` を走査しない。`PROVIDER` が定数なので、ここでプロバイダ鍵を
    // 落としても試せない。引き方は `relation` の1か所に置き、あちらで検証する
    let primary = relation::primary_service_of(PROVIDER, &res.cfn_type);
    let service = primary.or_else(|| ledger::service_of(&res.cfn_type));
    let placement = match (primary, service) {
        (Some(p), _) => place(p, res, catalog),
        // 型は知っているが、そのサービスを代表する型ではない
        (None, Some(_)) => unplaced(UnplacedReason::NotPrimary),
        (None, None) => unplaced(UnplacedReason::UnknownType),
    };
    PlannedResource {
        logical_id: id.clone(),
        cfn_type: res.cfn_type.clone(),
        service: service.map(str::to_string),
        placement,
    }
}

fn unplaced(reason: UnplacedReason) -> Placement {
    Placement::Unplaced { reason }
}

fn place(service: &str, res: &IaCResource, catalog: &Catalog) -> Placement {
    let Some(def) = catalog.service(service) else {
        return unplaced(UnplacedReason::ServiceNotInCatalog {
            service: service.to_string(),
        });
    };
    // どちらも同じバイナリの中の表なので、噛み合わないのはビルド時の間違い。
    // 「決め方が無ければ既定」に逃がすと、足し忘れが黙って既定に化ける
    let rule = rule_for(service)
        .expect("主リソースの全サービスを VARIANT_RULES が持つ（tests/plan.rs が固定）");
    // 既定はカタログが宣言した `default_variant`（docs/20 §2.6）で、`variants` の先頭ではない
    // ——並べ替えで盤面のバリアントが変わらない。宣言値の実在は `Catalog::from_ron`（`validate`）が止める

    let (variant, origin, from_property) = match &rule.from {
        VariantSource::NoSuchSetting { why } => (
            def.default_variant().id.clone(),
            VariantOrigin::NoSuchSettingInCfn { why },
            None,
        ),
        VariantSource::NotFollowed { why } => (
            def.default_variant().id.clone(),
            VariantOrigin::NotFollowedFromReferences { why },
            None,
        ),
        VariantSource::Properties(parts) => {
            match read_parts(parts, service, res, &def.default_variant().id) {
                Ok(read) => read,
                Err(reason) => return unplaced(reason),
            }
        }
    };

    if def.variant(&variant).is_none() {
        // 既定は必ずカタログに在るので、ここへ来るのはプロパティ由来のときだけ。どのパーツを直せば
        // よいかは一意に決まらない（`mem-999-arm64`）ので、テンプレートに書いてあった最初のパーツを出す
        // ——幹が先頭なので、ID の大部分を決めている側を指す
        let (property, value) = from_property.expect("既定のバリアントはカタログに在る");
        return unplaced(UnplacedReason::VariantNotInCatalog { property, value });
    }
    Placement::Placeable {
        role: def.role,
        variant,
        origin,
    }
}

/// パーツ列を宣言順に読んでバリアントIDを組み立てる（docs/22 §4.2 決定2）。
/// 1パーツでも複数でも同じ道を通る（逆変換の [`variant_properties`] と同じ）。
///
/// 戻り値の3つ目はテンプレートに書いてあった最初のパーツ（`(名前, 字面)`）。カタログに無い
/// バリアントになったとき、何を直せばよいかを出すために持つ。
#[allow(clippy::type_complexity)]
fn read_parts(
    parts: &'static [VariantPart],
    service: &str,
    res: &IaCResource,
    catalog_default: &str,
) -> Result<(String, VariantOrigin, Option<(&'static str, String)>), UnplacedReason> {
    let cfn_type = relation::placeable_primary_of(PROVIDER, service);
    let mut variant = String::new();
    let mut origins = Vec::with_capacity(parts.len());
    let mut from_property: Option<(&'static str, String)> = None;
    for part in parts {
        let name = part.name;
        // 経路で読む（docs/60。`ModelSource.CopyFrom`）。`.` を含まない名前も同じ道を通る
        // （`value_at` の1段目が `bag.get`）
        match res.props().and_then(|b| crate::cfn::value_at(b, name)) {
            // 未指定は既定。実物でも既定値が使われるので、失敗にしない
            None => {
                variant.push_str(&part.unset_contribution(catalog_default));
                origins.push(PropertyOrigin::Unset { property: name });
            }
            Some(v) => match read_value(v, is_list(cfn_type, name), is_bool(cfn_type, name)) {
                Read::Expression => {
                    return Err(UnplacedReason::VariantIsExpression { property: name });
                }
                Read::NotScalar => {
                    return Err(UnplacedReason::VariantNotScalar { property: name });
                }
                Read::Text(text) => {
                    let Some(part_id) = part.contribution(&text) else {
                        // 規則が宣言していない字面（`Architectures: ["mips"]`）。
                        // 値は出す——「未対応です」だけでは何を直せばよいか分からない
                        return Err(UnplacedReason::VariantNotInCatalog {
                            property: name,
                            value: text,
                        });
                    };
                    variant.push_str(&part_id);
                    origins.push(PropertyOrigin::Written { property: name });
                    from_property.get_or_insert((name, text));
                }
            },
        }
    }
    Ok((
        variant,
        VariantOrigin::FromProperties(origins),
        from_property,
    ))
}

/// 台帳の型が `array<T>` か。型は台帳が正（[`value_for`] と同じ）。
fn is_list(cfn_type: Option<&'static str>, name: &str) -> bool {
    matches!(
        cfn_type
            .and_then(|t| crate::ledger::find(t, name))
            .map(|d| d.ty),
        Some(PropType::List(_))
    )
}

/// 台帳の型が `boolean` か（docs/57 §4.3）。
///
/// 真偽値を無条件に字面へ変えない——`InstanceType: true` は「変な値」ではなく「型が違う」で、
/// `VariantNotScalar`（直せるテンプレートの誤り）として言う。台帳が `boolean` と言う欄だけ `true` を字面として読む。
fn is_bool(cfn_type: Option<&'static str>, name: &str) -> bool {
    matches!(
        cfn_type
            .and_then(|t| crate::ledger::find(t, name))
            .map(|d| d.ty),
        Some(PropType::Scalar(ScalarType::Bool))
    )
}

/// バリアントを決めるのに使える形か。`Scalar` と呼ばない——`NotScalar` が型名の繰り返しになり、
/// 意味を取り違える。
enum Read {
    Text(String),
    /// `{"Ref": …}` や未対応の組み込み関数。解決しない（docs/17 §5）
    Expression,
    /// リスト・マップ・真偽値・`null`、および台帳の型と食い違う形
    NotScalar,
}

/// `listed` は台帳の型が `array<T>` か（docs/22 §4.2 決定4）。
///
/// | 台帳の型 | 値 | 読み |
/// |---|---|---|
/// | `array<T>` | ちょうど1要素のリスト | 中身を読む（`["arm64"]` → `arm64`） |
/// | `array<T>` | 0個・2個以上 | `NotScalar`——先頭だけ読んで通さない |
/// | `array<T>` | リストでないスカラ | `NotScalar`（`Architectures: "arm64"` は壊れた形） |
/// | スカラ | リスト | `NotScalar`（`InstanceType: ["t3.micro"]` は壊れた形） |
///
/// リストそのものも要素も、参照式なら `Expression`（解決しない・docs/17 §5）。
fn read_value(v: &CfnValue, listed: bool, boolean: bool) -> Read {
    match v {
        CfnValue::List(items) if listed => match items.as_slice() {
            [only] => read_scalar(only, boolean),
            _ => Read::NotScalar,
        },
        // 台帳が `array<T>` なのに裸のスカラ——壊れたテンプレートを黙って通さない
        CfnValue::Str(_) | CfnValue::Num(_) if listed => Read::NotScalar,
        other => read_scalar(other, boolean),
    }
}

fn read_scalar(v: &CfnValue, boolean: bool) -> Read {
    match v {
        CfnValue::Str(s) => Read::Text(s.clone()),
        // 字面のまま使う（docs/18 §3.7）。`128` を数として読み直すと `mem-128.0` になる
        CfnValue::Num(n) => Read::Text(n.as_str().to_string()),
        CfnValue::Expr(_) => Read::Expression,
        // 台帳が `boolean` と言う欄だけ字面にする（docs/57 §4.3。`FifoTopic`）。CFn は `true` とも
        // `"true"` とも書けるので同じ字面に揃える。書き戻しは [`scalar_for`] が台帳の型で真偽値へ
        // 戻す——片方だけ直すと `true` が `"true"` に化けて往復が壊れる
        CfnValue::Bool(b) if boolean => Read::Text(if *b { "true" } else { "false" }.to_string()),
        CfnValue::Null | CfnValue::Bool(_) | CfnValue::List(_) | CfnValue::Map(_) => {
            Read::NotScalar
        }
    }
}
