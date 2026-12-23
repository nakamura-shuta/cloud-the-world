//! 囲いをまたいで移せるか（docs/28 §4.2.1・段4）。
//!
//! # 「別の囲いへ移す ＝ `SubnetId` を書く」は一般化できない
//!
//! 所属の書き方はリソースごとに違う（§4.2.1 の表）:
//!
//! | | 所属の書き方 | 移せるか |
//! |---|---|---|
//! | `AWS::EC2::Instance` | `SubnetId`（単一の string） | ✅ |
//! | `AWS::Lambda::Function` | `VpcConfig.SubnetIds`（入れ子の配列） | ❌ |
//! | `AWS::ElasticLoadBalancingV2::LoadBalancer` | `Subnets`（配列） | ❌ |
//! | `AWS::RDS::DBInstance` | `DBSubnetGroupName`（別リソース経由） | ❌ |
//!
//! 判定は台帳に載っているプロパティの形から決め、リソース型の名前で並べない——並べると
//! サービスを足すたびに表が伸び、足し忘れが黙って「移せない」になる。
//!
//! 盤面も矩形も受け取らない（[`crate::enclosure`] と同じ）。「どこへ落ちたか」は表示側が決める（§2.1.2）。

use std::collections::BTreeSet;

use crate::IaCProperties;
use crate::cfn::LogicalId;
use crate::ledger::{self, PropType, ScalarType};

/// 所属を書くプロパティの名前。[`crate::enclosure::subnet_of`] が読む名前と同じ
/// ——別々に書くと、移せると言った先が所属として読まれない。
pub const SUBNET_PROPERTY: &str = "SubnetId";

/// 移せない理由（画面に字で出す・§4.2.1）。
///
/// 真偽値で返さない——「配列だから」「別リソース経由だから」「台帳に無い」で意味がまったく違う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotMovable {
    /// 台帳にこの型の `SubnetId` が無い（`Subnets` などの別の形で持っている）。
    NoSingleSubnetId {
        /// 代わりに持っている所属らしきプロパティ（見つかれば）。字で出すために持つ
        instead: Option<&'static str>,
    },
    /// `SubnetId` は在るが単一の文字列ではない（配列など）。
    NotAScalar { found: String },
    /// 台帳にこの型そのものが無い（まだ取り込んでいない型）。
    TypeNotInLedger,
}

impl NotMovable {
    /// 画面に出す一言。「移せません」で終わらせず、理由を言う。
    pub fn message(&self) -> String {
        match self {
            Self::NoSingleSubnetId { instead: Some(p) } => {
                format!("{p} は複数のサブネットを持つので、掴んで移せません")
            }
            Self::NoSingleSubnetId { instead: None } => {
                "このリソースはサブネットに直接属さないので、掴んで移せません".into()
            }
            Self::NotAScalar { found } => {
                format!("SubnetId が {found} なので、掴んで移せません")
            }
            Self::TypeNotInLedger => {
                "この型はまだ台帳に無いので、移せるかどうか分かりません".into()
            }
        }
    }

    /// これから置くときの一言（docs/33 §2.5）。
    ///
    /// [`message`](Self::message)（掴んで移せない）と場面が違う——こちらは「入り先を選べない」。
    /// 置こうとしているだけなのに「移せません」と出すと嘘になる。判断は同じ [`can_move`] の1本。
    pub fn when_placing(&self) -> String {
        match self {
            Self::NoSingleSubnetId { instead: Some(p) } => {
                format!("{p} は複数のサブネットを持つので、入り先は選べません")
            }
            Self::NoSingleSubnetId { instead: None } => {
                "この種類はサブネットに直接属さないので、入り先はありません".into()
            }
            Self::NotAScalar { found } => {
                format!("SubnetId が {found} なので、入り先は選べません")
            }
            Self::TypeNotInLedger => "この型はまだ台帳に無いので、入り先が決められません".into(),
        }
    }
}

/// 所属を別の形で持っているプロパティの名前（理由を字で出すためだけに使う）。
///
/// この表で「移せるか」は決めていない（決めるのは [`can_move`] の台帳引き）。ここに無い形が
/// 現れても判定は正しいまま。
const OTHER_SHAPES: [&str; 6] = [
    "Subnets",
    "SubnetIds",
    "SubnetMappings",
    "DBSubnetGroupName",
    "VpcConfig",
    // 2段の入れ子（Fargate の `NetworkConfiguration.AwsvpcConfiguration`）——
    // 台帳はネスト型を1行で持つので、ここに在るのは外側の名前だけ
    "NetworkConfiguration",
];

/// この型は囲いをまたいで移せるか（純関数・§4.2.1）。
///
/// 判定は台帳のプロパティの形だけ。いま値が入っているかは見ない——見ると、
/// まだどの Subnet にも属していない建物を入れられなくなる。
pub fn can_move(cfn_type: &str) -> Result<(), NotMovable> {
    let defs = ledger::for_type(cfn_type);
    if defs.is_empty() {
        return Err(NotMovable::TypeNotInLedger);
    }
    match ledger::find(cfn_type, SUBNET_PROPERTY) {
        Some(def) => match &def.ty {
            // 単一の文字列だけが移せる
            PropType::Scalar(ScalarType::Str) => Ok(()),
            other => Err(NotMovable::NotAScalar {
                found: other.to_ledger_type(),
            }),
        },
        None => Err(NotMovable::NoSingleSubnetId {
            instead: OTHER_SHAPES
                .into_iter()
                .find(|p| ledger::find(cfn_type, p).is_some()),
        }),
    }
}

/// 複数の Subnet を選んで置く型の、書き先（純関数・docs/52 §3.2）。
///
/// `SubnetId: string` を持たない型でも VPC の中には置ける——書き先の形が違うだけ。
///
/// | 型 | 書き先 |
/// |---|---|
/// | `AWS::RDS::DBInstance` | 別リソース（`DBSubnetGroup`）を作り、名前で参照する（間接） |
/// | `AWS::Lambda::Function` | `VpcConfig.SubnetIds` へ直接（[docs/53](../../../docs/history/53-lambda-in-vpc.md)） |
///
/// RDS 専用の名前にしない——Lambda が同じ契約に乗る（2026-08-16 決定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManySubnets {
    /// 別リソースを作り、その名前を参照する（RDS）。
    ///
    /// Group は誰のものでもない——複数の RDS が同じ Group を参照できるので、盤面のノードには結ばない（docs/52 §3.1）。
    ViaGroup {
        /// 作る型（`AWS::RDS::DBSubnetGroup`）
        group_type: &'static str,
        /// Subnet の一覧を書くプロパティ（`SubnetIds`）
        subnets_property: &'static str,
        /// 参照する側が持つプロパティ（`DBSubnetGroupName`）
        name_property: &'static str,
    },
    /// 自分のプロパティの入れ子へ直接書く（Lambda・Fargate・docs/53）。
    ///
    /// 別リソースを作らない——`VpcConfig` は入れ子の器で、誰かと共有できるものではない。
    ///
    /// Security Group も一緒に書くのはアプリの方針であって AWS の制約ではない（docs/53 §3.1。
    /// API 定義では `SecurityGroupIds` は `Required: No`・最小0件）。
    Nested {
        /// 入れ子の親までの経路（外側から順に）。深さは型ごとに違い、表に書く固定の経路。
        ///
        /// | Lambda | `["VpcConfig"]`（1段） |
        /// |---|---|
        /// | Fargate | `["NetworkConfiguration", "AwsvpcConfiguration"]`（2段） |
        container_path: &'static [&'static str],
        /// Subnet の一覧（`SubnetIds`）
        subnets_property: &'static str,
        /// Security Group の一覧（`SecurityGroupIds`）
        security_groups_property: &'static str,
        /// 書ける Subnet の上限（[AWS Lambda VpcConfig]: 16）
        ///
        /// [AWS Lambda VpcConfig]: https://docs.aws.amazon.com/lambda/latest/api/API_VpcConfig.html
        max_subnets: usize,
        /// 書ける Security Group の上限（同上: 5）
        max_security_groups: usize,
    },
}

impl ManySubnets {
    /// 選べる Subnet の上限（純関数）。`None` は固定上限なし。
    ///
    /// `ViaGroup` は `None`——RDS の `CreateDBSubnetGroup` に配列長の上限は無く、超過は
    /// `DBSubnetQuotaExceededFault`（アカウントのクォータ）。クォータは正本から分からないので、ここで数を課さない。
    pub fn max_subnets(&self) -> Option<usize> {
        match self {
            ManySubnets::ViaGroup { .. } => None,
            ManySubnets::Nested { max_subnets, .. } => Some(*max_subnets),
        }
    }

    /// 選べる Security Group の上限（純関数）。`ViaGroup` は Security Group を持たないので `None`。
    pub fn max_security_groups(&self) -> Option<usize> {
        match self {
            ManySubnets::ViaGroup { .. } => None,
            ManySubnets::Nested {
                max_security_groups,
                ..
            } => Some(*max_security_groups),
        }
    }

    /// この選択で入れ子を書けるか（純関数・docs/53 §3.1・§3.4）。
    ///
    /// `bool` を返さない——呼び側が理由を作り直すと、画面の字と判断がずれる（`play::band_ask` と同じ規律）。
    /// 窓が止めるのが本筋だが書く側でも見る——`Into::Nested` は誰でも呼べるので、不成立の構成が
    /// テンプレートになる道を残さない。
    pub fn check_nested(
        &self,
        subnets: usize,
        security_groups: usize,
    ) -> Result<(), NestedProblem> {
        let (Some(max_subnets), Some(max_sgs)) = (self.max_subnets(), self.max_security_groups())
        else {
            // 入れ子で書く形ではない（`ViaGroup`）——黙って書かず、呼び違いとして断る
            return Err(NestedProblem::NotNested);
        };
        // 空を先に見る——「0個なのに上限超過」とは言わない
        if subnets == 0 {
            return Err(NestedProblem::NoSubnet);
        }
        if security_groups == 0 {
            return Err(NestedProblem::NoSecurityGroup);
        }
        if subnets > max_subnets {
            return Err(NestedProblem::TooManySubnets {
                picked: subnets,
                max: max_subnets,
            });
        }
        if security_groups > max_sgs {
            return Err(NestedProblem::TooManySecurityGroups {
                picked: security_groups,
                max: max_sgs,
            });
        }
        Ok(())
    }
}

/// Group 経由の構成が成立するか（純関数・docs/53 §3.6）。
///
/// `Nested` と同じ API 境界の穴を塞ぐ——窓から届かないことは、防御しない理由にならない。
///
/// `existing` を指したときは Subnet 0件でも正当——既に在る Group を共有するだけで、新しく作らない（docs/52 §3.1）。
/// `resources` は正本。まだ無いなら空として渡してよい（「既存を指した」は必ず不在になる）。
pub fn check_group(
    cfn_type: &str,
    resources: Option<&IaCProperties>,
    existing: Option<&LogicalId>,
    subnets: usize,
) -> Result<(), GroupProblem> {
    // Group 経由で書く形か——違えば呼び違いとして断る
    let Some(ManySubnets::ViaGroup { group_type, .. }) = many_subnets(cfn_type) else {
        return Err(GroupProblem::NotViaGroup);
    };
    match existing {
        // 既存を共有する——作らないので Subnet は要らない
        Some(id) => {
            let found = resources.and_then(|r| r.get(id));
            let Some(res) = found else {
                return Err(GroupProblem::ExistingMissing { id: id.clone() });
            };
            if res.cfn_type != group_type {
                return Err(GroupProblem::ExistingWrongType {
                    id: id.clone(),
                    got: res.cfn_type.clone(),
                });
            }
            Ok(())
        }
        // 新しく作る——Subnet が要る（`SubnetIds` が空の Group は作らない）
        None if subnets == 0 => Err(GroupProblem::NoSubnet),
        None => Ok(()),
    }
}

/// Group 経由で作られる型を、台帳から集める（純関数・docs/64 段A）。
///
/// 正本に居る型からは集められない——RDS を撤去した後こそ孤立した Group が残るのに、その正本には
/// もう RDS が居ない。台帳の全型に [`many_subnets`] を問い、表を書き写さない。
fn group_types() -> BTreeSet<&'static str> {
    ledger::all_types()
        .filter_map(|t| match many_subnets(t) {
            Some(ManySubnets::ViaGroup { group_type, .. }) => Some(group_type),
            _ => None,
        })
        .collect()
}

/// どこからも参照されていない Group を集める（純関数・docs/64 段A）。
///
/// Group は盤面のノードに結ばない——複数の RDS が同じものを参照できるので、1台の持ち物にすると
/// 2台目が置けず、1台目の撤去で共有中の Group まで消える（docs/52 §3.1）。その副作用として、
/// 参照が全部消えた Group を消す手段が無くなる（RDS を撤去すると Group が正本と書き出しに残る）。
///
/// 「孤立」は参照の有無だけで決める。参照されているものは1つも返さない——「使っているのに消せる」と
/// 読める行を画面に出さない（docs/64 §4）。Group はどのノードにも結ばれていないので、盤面や対応表は見ない。
/// 並びは `LogicalId` 順。
pub fn orphan_groups(props: &IaCProperties) -> Vec<LogicalId> {
    let group_types = group_types();
    if group_types.is_empty() {
        return Vec::new();
    }
    // 参照されている先——`Ref` でも名前でも、導出の1本から引く
    let referenced: BTreeSet<LogicalId> = crate::relation::derive_references(props)
        .into_iter()
        .filter_map(|r| match r.to {
            crate::relation::ReferenceTarget::Resource(to) => Some(to),
            // 追えない参照はこの正本の中の話ではないので、「参照されている」と数えない
            crate::relation::ReferenceTarget::Unresolved(_) => None,
        })
        .collect();
    let mut out: Vec<LogicalId> = props
        .iter()
        .filter(|(id, res)| group_types.contains(res.cfn_type.as_str()) && !referenced.contains(id))
        .map(|(id, _)| id.clone())
        .collect();
    out.sort();
    out
}

/// Group を持てるのに、どこも指していないリソース（純関数）。
///
/// 「必須が欠けている」ではない——`DBSubnetGroupName` は CloudFormation の必須項目ではなく、
/// 省略すると AWS 側の既定 DB subnet group が使われる。テンプレートとしては正しく、書き出しも止まらない。
/// 報せるのは「AWS 環境の既定設定に依存し、それが無い環境ではデプロイに失敗する」という事実だけ
/// （2026-09-01 利用者指摘）。
///
/// 型名を並べず、[`many_subnets`] が `ViaGroup` と答える型だけを見る。並びは `LogicalId` 順。
pub fn defaulted_groups(props: &IaCProperties) -> Vec<LogicalId> {
    let mut out: Vec<LogicalId> = props
        .iter()
        .filter_map(|(id, res)| {
            // どのプロパティに書くかは表が知っている——ここで綴らない
            let ManySubnets::ViaGroup { name_property, .. } = many_subnets(res.cfn_type.as_str())?
            else {
                return None;
            };
            // `Properties` ごと無いのも、その欄だけ無いのも「未指定」
            let written = res
                .properties
                .as_ref()
                .is_some_and(|bag| bag.get(name_property).is_some());
            (!written).then(|| id.clone())
        })
        .collect();
    out.sort();
    out
}

/// Group 経由の構成が成立しない理由（docs/53 §3.6）。
///
/// [`NestedProblem`] に混ぜない——書き先の形が違うので、言うことも次にすることも違う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupProblem {
    /// この型は Group 経由で書く形ではない（呼び違い）
    NotViaGroup,
    /// 新しく作るのに Subnet が0個
    NoSubnet,
    /// 指した既存の Group が正本に無い
    ExistingMissing { id: LogicalId },
    /// 指した先が Group ではない——別の型を名前で参照させない
    ExistingWrongType { id: LogicalId, got: String },
}

impl std::fmt::Display for GroupProblem {
    /// そのまま画面に出る（`AuthorError` が委譲する）。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GroupProblem::NotViaGroup => {
                write!(f, "この種類は Group を介しては入れられません")
            }
            GroupProblem::NoSubnet => write!(f, "Subnet を1つ以上選んでください"),
            GroupProblem::ExistingMissing { id } => {
                write!(f, "選んだ Group（{id}）が見つかりません")
            }
            GroupProblem::ExistingWrongType { id, got } => {
                write!(f, "{id} は Group ではありません（{got}）")
            }
        }
    }
}

/// 入れ子の構成が成立しない理由（docs/53 §3.1・§3.4）。
///
/// 「書かないだけ」で済ませない——利用者は「VPC の中へ入れる」を選んでいるので、
/// 黙って VPC の外の建物に化けさせない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NestedProblem {
    /// この型は入れ子で書く形ではない（呼び違い）
    NotNested,
    /// Subnet が0個——アプリの方針（§3.1）
    NoSubnet,
    /// Security Group が0個——アプリの方針（§3.1）。AWS の制約ではない
    NoSecurityGroup,
    /// Subnet が多すぎる——AWS の制約（§3.4）
    TooManySubnets { picked: usize, max: usize },
    /// Security Group が多すぎる——AWS の制約（§3.4）
    TooManySecurityGroups { picked: usize, max: usize },
}

impl std::fmt::Display for NestedProblem {
    /// そのまま画面に出る（`AuthorError` が委譲する）——何をすれば進めるかまで書く。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NestedProblem::NotNested => {
                write!(f, "この種類は VPC の中へ直接は入れられません")
            }
            NestedProblem::NoSubnet => write!(f, "Subnet を1つ以上選んでください"),
            NestedProblem::NoSecurityGroup => {
                write!(f, "Security Group を1つ以上選んでください")
            }
            NestedProblem::TooManySubnets { picked, max } => {
                write!(f, "Subnet が多すぎます（{picked} 個・最大 {max} 個まで）")
            }
            NestedProblem::TooManySecurityGroups { picked, max } => write!(
                f,
                "Security Group が多すぎます（{picked} 個・最大 {max} 個まで）"
            ),
        }
    }
}

/// この型は「複数の Subnet を選んで置く」か（純関数）。
///
/// [`can_move`] が `NoSingleSubnetId` を返した型のうち、書き先が分かっているものだけが `Some`。
/// 判定の入口は台帳（`instead` に出た形）で、書き方は形の名前で分ける（型名ではない——
/// `DBSubnetGroupName` を持つ型が増えても同じ扱いになる）。
pub fn many_subnets(cfn_type: &str) -> Option<ManySubnets> {
    let Err(NotMovable::NoSingleSubnetId { instead: Some(p) }) = can_move(cfn_type) else {
        return None;
    };
    match p {
        "DBSubnetGroupName" => Some(ManySubnets::ViaGroup {
            group_type: "AWS::RDS::DBSubnetGroup",
            subnets_property: "SubnetIds",
            name_property: "DBSubnetGroupName",
        }),
        // 入れ子へ直接書く（Lambda・docs/53）
        "VpcConfig" => Some(ManySubnets::Nested {
            container_path: &["VpcConfig"],
            subnets_property: "SubnetIds",
            security_groups_property: "SecurityGroupIds",
            // API 定義の値（docs/53 §3.4）——「普通は増えない」を制約の代わりにしない
            max_subnets: 16,
            max_security_groups: 5,
        }),
        // 2段の入れ子へ直接書く（Fargate・docs/62）。CFn のキーは `AwsvpcConfiguration`（`v` が小文字）で、
        // スキーマの定義名 `AwsVpcConfiguration` とは綴りが違う（`.schemas/AWS--ECS--Service.json`）。
        "NetworkConfiguration" => Some(ManySubnets::Nested {
            container_path: &["NetworkConfiguration", "AwsvpcConfiguration"],
            subnets_property: "Subnets",
            security_groups_property: "SecurityGroups",
            // スキーマの説明文から: `There's a limit of 16 subnets` / `a limit of 5 security groups`
            max_subnets: 16,
            max_security_groups: 5,
        }),
        // `Subnets` / `SubnetIds` はまだ書けない（ALB は取り込みでしか通らない）。
        // 黙って「置ける」ことにしない——書き先が無いのに置くと正本が空になる
        _ => None,
    }
}

/// 移す前と後の所属（確認の文言に要る・§4.2.2）。
///
/// `from` が `None` は「まだどこにも属していない」——正常な入力で、移せない理由ではない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub logical_id: LogicalId,
    pub from: Option<LogicalId>,
    pub to: LogicalId,
}

/// この移動は正本を変えるか（純関数）。
///
/// 同じ Subnet へ落としたときは `None`——確認を出すと、囲いの中で少し動かしただけで毎回窓が開く。
/// 対象が正本に居ないときも `None`——確認中に消えた建物へ `SubnetId` を書くと、
/// 存在しない論理IDの編集が積まれる（§4.2.2）。
pub fn plan(props: &IaCProperties, logical_id: &LogicalId, to: &LogicalId) -> Option<Move> {
    let res = props.get(logical_id)?;
    can_move(&res.cfn_type).ok()?;
    // 移す先が正本に無いなら何も起きない（消えた Subnet へは移せない）
    props.get(to)?;
    let from = crate::enclosure::subnet_of(props, logical_id);
    if from.as_ref() == Some(to) {
        return None;
    }
    // 同じ VPC の中だけ（docs/28 §4.2.3）。`SubnetId` を書き換えるだけでは VPC は移らず、別の VPC の
    // Subnet を指すテンプレートは CloudFormation が拒否する。v1 では `VpcId` の変更を扱わない
    // （§4.2 の「v1でやらないこと」）ので、ここで止めないと画面だけで作れる嘘の構成ができる。
    if !same_vpc_as(props, &from, to) {
        return None;
    }
    Some(Move {
        logical_id: logical_id.clone(),
        from,
        to: to.clone(),
    })
}

/// 移す前と後の Subnet が同じ VPC に属するか（純関数）。
///
/// 矩形から推測せず、正本の `VpcId` を辿る（[`crate::vpc_reach::vpc_of`]）。
/// `from` が `None`（まだどこにも属していない）なら通す——別の VPC へ移そうとしているわけではない。
fn same_vpc_as(props: &IaCProperties, from: &Option<LogicalId>, to: &LogicalId) -> bool {
    let Some(from) = from else {
        return true;
    };
    match (
        crate::vpc_reach::vpc_of(props, from),
        crate::vpc_reach::vpc_of(props, to),
    ) {
        (Ok(a), Ok(b)) => a == b,
        // どちらかの VPC が決まらないなら止める——通すと別の VPC へ移せてしまう。
        // 操作を作る側なので、診断とは逆に保守的でよい
        _ => false,
    }
}

/// 落とした結果どうなるか（docs/28 §4.2.2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropOutcome {
    /// 何も起きない（同じ Subnet の中／どの Subnet でもない場所）。
    /// 見た目の移動はそのまま有効——正本だけが変わらない
    Nothing,
    /// 確認を出す。押されたら初めて正本が変わる
    Confirm(Move),
    /// 移せないので理由を出す。黙って何もしないにはしない（§4.2.1）
    Refuse(String),
    /// 窓で Subnet を選ばせる（docs/62「置けるのに動かせない」）。
    ///
    /// `Refuse` を流用すると「断る」と「訊く」が同じ型になり、呼び側が分岐できない。
    /// 対象は `ManySubnets::Nested` だけ——`ViaGroup`（RDS）は置くときの経路で扱う
    /// （Group を作る／共有するという別の判断が要る）。
    NeedsSubnetSelection {
        /// 落ちた先の Subnet が属する VPC——窓に並べる候補の絞り込みに使う
        target_vpc: LogicalId,
    },
}

/// 建物を落としたときの判断（純関数・§4.2.2）。
///
/// `to` は「落ちた地点を含む Subnet」——決めるのは表示側
/// （矩形が重なったときの規則は `play::rendering::enclosures::subnet_at`）。
///
/// 移せない型でも「掴めない」にはしない——掴めなくすると見た目の移動まで奪う（Lambda を並べ替え
/// られなくなる）。別の Subnet へ落としたときだけ理由を出す（同じ場所での並べ替えは黙って通す）。
pub fn decide(
    props: &IaCProperties,
    logical_id: &LogicalId,
    to: Option<&LogicalId>,
) -> DropOutcome {
    let Some(to) = to else {
        return DropOutcome::Nothing;
    };
    let Some(res) = props.get(logical_id) else {
        return DropOutcome::Nothing;
    };
    if let Err(why) = can_move(&res.cfn_type) {
        // 複数の Subnet に属するものは、行き先を見ずに同じ理由で断る（行き先で理由が変わらないように）。
        // 表示上は VpcOnly として扱うので、Subnet の枠の外への移動は上で `Nothing` を返している。
        //
        // 書き先が入れ子で分かる型（`many_subnets` が `Nested`）は、断らずに訊く——置くときは窓が
        // 出るのに動かすと断られる、という食い違いを消す。`Multi` だから一律に許すのではない。
        if let Some(ManySubnets::Nested { .. }) = many_subnets(&res.cfn_type)
            && let Some(vpc) = crate::vpc_reach::vpc_of(props, to).ok()
        {
            return DropOutcome::NeedsSubnetSelection { target_vpc: vpc };
        }
        if let crate::enclosure::SubnetMembership::Multi(_) =
            crate::enclosure::subnet_membership(props, logical_id)
        {
            // 持っているプロパティ名を落とさない（§4.2.1 の契約）——「移せません」だけでは理由が分からない
            let what = match &why {
                NotMovable::NoSingleSubnetId { instead: Some(p) } => format!("{p} は"),
                _ => String::new(),
            };
            return DropOutcome::Refuse(format!(
                "{what}複数の Subnet に属するため、1つの Subnet へは移せません"
            ));
        }
        // 同じ囲いの中の並べ替えでは黙る——毎回赤字が出ると読み流される
        let here = crate::enclosure::subnet_of(props, logical_id);
        return if here.as_ref() == Some(to) {
            DropOutcome::Nothing
        } else {
            DropOutcome::Refuse(why.message())
        };
    }
    match plan(props, logical_id, to) {
        Some(mv) => DropOutcome::Confirm(mv),
        None => {
            // 「同じ VPC の中ではない」なら黙らない（§4.2.3）——掴んで離しただけで何も起きないように見える。
            // 移す先が正本に無いなら黙る——消えた Subnet へのドロップは「別の VPC だから」ではない
            let here = crate::enclosure::subnet_of(props, logical_id);
            if props.get(to).is_some()
                && here.as_ref() != Some(to)
                && !same_vpc_as(props, &here, to)
            {
                return DropOutcome::Refuse(
                    "別の VPC の Subnet へは移せません（VpcId は変えられません）".into(),
                );
            }
            DropOutcome::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ec2_instance_can_move() {
        assert_eq!(can_move("AWS::EC2::Instance"), Ok(()));
    }

    /// 配列で持つものは移せない——理由も一緒に出る。
    #[test]
    fn a_load_balancer_cannot_move_and_says_why() {
        let err = can_move("AWS::ElasticLoadBalancingV2::LoadBalancer").unwrap_err();
        assert!(
            err.message().contains("Subnets"),
            "理由に持っているプロパティ名が出ていない: {}",
            err.message()
        );
    }

    /// 台帳に無い型は「移せない」と断言しない——分からない、と言う。
    #[test]
    fn an_unknown_type_is_reported_as_unknown() {
        assert_eq!(
            can_move("AWS::Nonexistent::Thing"),
            Err(NotMovable::TypeNotInLedger)
        );
    }

    /// 判定は型名の表ではなく台帳の形から出ている——「移せる」と答えた型はすべて台帳に
    /// 単一文字列の `SubnetId` を持つ。
    #[test]
    fn every_movable_type_really_has_a_scalar_subnet_id() {
        let mut movable = 0;
        for def in ledger::all() {
            if can_move(def.cfn_type).is_ok() {
                movable += 1;
                let found = ledger::find(def.cfn_type, SUBNET_PROPERTY)
                    .unwrap_or_else(|| panic!("{} が SubnetId を持たない", def.cfn_type));
                assert_eq!(
                    found.ty,
                    PropType::Scalar(ScalarType::Str),
                    "{} の SubnetId が単一の文字列ではない",
                    def.cfn_type
                );
            }
        }
        assert!(
            movable > 0,
            "移せる型が1つも無い（台帳の引き方が壊れている）"
        );
    }

    use crate::cfn::{CfnValue, PropertyBag};
    use crate::{IaCProperties, IaCResource};

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn res(cfn_type: &str, props: &[(&str, &str)]) -> IaCResource {
        let mut r = IaCResource::new(cfn_type);
        let mut bag = PropertyBag::new();
        for (k, v) in props {
            bag.insert((*k).to_string(), CfnValue::reference(v).unwrap());
        }
        r.properties = Some(bag);
        r
    }

    /// VPC・Subnet 2つ・EC2（A に居る）・ALB（配列で持つ）。
    fn doc() -> IaCProperties {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        for s in ["SubnetA", "SubnetB"] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubnetA")]),
        )
        .unwrap();
        // ALB は配列で持つ（実物と同じ形・`assets/fixtures/two-vpcs-demo.json`）
        // ——要素が1つでも配列であることが要点
        let mut alb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".to_string(),
            CfnValue::List(vec![CfnValue::reference("SubnetA").unwrap()]),
        );
        alb.properties = Some(bag);
        p.insert(id("Alb"), alb).unwrap();
        p
    }

    /// 要素が1つでも「配列」は1つに絞れない（docs/28 §4.2.4）。
    ///
    /// `Subnets: [SubnetA]` を「SubnetA の建物」と読むと、いつでも2つ目を足せる形なのに
    /// たまたま1件のときだけ移せる、という気まぐれな規則になる。
    #[test]
    fn a_single_element_array_is_still_not_a_single_subnet() {
        use crate::enclosure::{SubnetMembership, subnet_membership};
        assert_eq!(
            subnet_membership(&doc(), &id("Alb")),
            SubnetMembership::Multi(vec![id("SubnetA")])
        );
        // `subnet_of` の契約は広げていない——単一値を返せるときだけ返す
        assert_eq!(crate::enclosure::subnet_of(&doc(), &id("Alb")), None);
        assert_eq!(
            crate::enclosure::subnet_of(&doc(), &id("Web")),
            Some(id("SubnetA"))
        );
    }

    /// 行き先で理由が変わらない——自分が居る SubnetA へ落としても、別 VPC の SubnetB へ落としても、
    /// 同じ不可能な操作には同じ説明を出す。
    #[test]
    fn a_multi_subnet_member_is_refused_for_the_same_reason_everywhere() {
        let d = doc();
        let a = decide(&d, &id("Alb"), Some(&id("SubnetA")));
        let b = decide(&d, &id("Alb"), Some(&id("SubnetB")));
        assert_eq!(a, b, "行き先で理由が変わっている: {a:?} / {b:?}");
        match a {
            DropOutcome::Refuse(why) => assert!(
                why.contains("複数の Subnet"),
                "理由が「1つに絞れない形だから」になっていない: {why}"
            ),
            other => panic!("断っていない: {other:?}"),
        }
    }

    /// Subnet の枠の外なら黙って動かせる（VpcOnly として扱う）。
    /// 「移せない型でも、見た目の並べ替えはできる」を複数所属のものでも守る。
    #[test]
    fn a_multi_subnet_member_still_moves_freely_outside_any_subnet() {
        assert_eq!(decide(&doc(), &id("Alb"), None), DropOutcome::Nothing);
    }

    /// 別の Subnet へ落とすと確認。
    #[test]
    fn dropping_into_another_subnet_asks_first() {
        let got = decide(&doc(), &id("Web"), Some(&id("SubnetB")));
        assert_eq!(
            got,
            DropOutcome::Confirm(Move {
                logical_id: id("Web"),
                from: Some(id("SubnetA")),
                to: id("SubnetB"),
            })
        );
    }

    /// 同じ Subnet の中の並べ替えでは確認を出さない——出すと、囲いの中で少し動かすたびに窓が開く。
    #[test]
    fn moving_inside_the_same_subnet_asks_nothing() {
        assert_eq!(
            decide(&doc(), &id("Web"), Some(&id("SubnetA"))),
            DropOutcome::Nothing
        );
        // どの Subnet でもない場所も同じ
        assert_eq!(decide(&doc(), &id("Web"), None), DropOutcome::Nothing);
    }

    /// 移せない型は理由を出す——黙って何も起きないにはしない。
    #[test]
    fn a_resource_that_cannot_move_says_why() {
        let DropOutcome::Refuse(why) = decide(&doc(), &id("Alb"), Some(&id("SubnetB"))) else {
            panic!("理由が出ていない（黙って何も起きない）");
        };
        assert!(why.contains("Subnets"), "理由が具体的でない: {why}");
    }

    /// 移せない型でも、同じ場所の並べ替えでは黙る——毎回赤字が出ると読み流される。
    #[test]
    fn a_resource_that_cannot_move_is_silent_when_it_did_not_move() {
        let mut p = doc();
        // どの Subnet にも属していない RDS を「どの Subnet でもない場所」へ落とす
        p.insert(id("Loose"), IaCResource::new("AWS::RDS::DBInstance"))
            .unwrap();
        assert_eq!(decide(&p, &id("Loose"), None), DropOutcome::Nothing);
    }

    /// 正本に居ないものへは何も積まない——確認中に消えた建物へ `SubnetId` を書くと、
    /// 存在しない論理IDの編集になる。
    #[test]
    fn a_resource_that_vanished_produces_nothing() {
        assert_eq!(
            decide(&doc(), &id("Gone"), Some(&id("SubnetB"))),
            DropOutcome::Nothing
        );
        // 移す先が消えていても同じ
        assert_eq!(
            decide(&doc(), &id("Web"), Some(&id("GoneSubnet"))),
            DropOutcome::Nothing
        );
    }

    /// 別の VPC の Subnet へは移せない（docs/28 §4.2.3）——ここで止めないと画面だけで嘘の構成ができる。
    #[test]
    fn a_subnet_in_another_vpc_is_refused() {
        let mut p = IaCProperties::new();
        for (vpc, sub) in [("VpcA", "SubA"), ("VpcB", "SubB")] {
            p.insert(id(vpc), IaCResource::new("AWS::EC2::VPC"))
                .unwrap();
            p.insert(id(sub), res("AWS::EC2::Subnet", &[("VpcId", vpc)]))
                .unwrap();
        }
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubA")]),
        )
        .unwrap();

        // 確認を出さない（出すと、押した瞬間に嘘の構成ができる）
        assert_eq!(plan(&p, &id("Web"), &id("SubB")), None);
        // 黙らない——理由を出す
        let DropOutcome::Refuse(why) = decide(&p, &id("Web"), Some(&id("SubB"))) else {
            panic!("別の VPC なのに理由が出ていない");
        };
        assert!(why.contains("VPC"), "理由が具体的でない: {why}");
    }

    /// 同じ VPC の中なら、これまでどおり確認が出る。
    #[test]
    fn a_subnet_in_the_same_vpc_is_still_allowed() {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        for sub in ["SubA", "SubB"] {
            p.insert(id(sub), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubA")]),
        )
        .unwrap();
        assert!(matches!(
            decide(&p, &id("Web"), Some(&id("SubB"))),
            DropOutcome::Confirm(_)
        ));
    }

    /// VPC が決まらないときは止める（操作を作る側は保守的に）。
    /// 診断（`vpc_reach`）は「分からない」を報せるだけだが、ここで通すと別の VPC へ移せてしまう。
    #[test]
    fn an_undecidable_vpc_stops_the_move() {
        let mut p = IaCProperties::new();
        // `VpcId` を書いていない Subnet が2つ——どちらの VPC かは決まらない
        p.insert(id("SubA"), IaCResource::new("AWS::EC2::Subnet"))
            .unwrap();
        p.insert(id("SubB"), IaCResource::new("AWS::EC2::Subnet"))
            .unwrap();
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubA")]),
        )
        .unwrap();
        assert_eq!(plan(&p, &id("Web"), &id("SubB")), None);
    }

    // =========================================================================
    // 孤立した Group（docs/64 段A）
    //
    // 陰性対照を必ず添える——「全部孤立」に倒しても気付けない検査にしない。
    // =========================================================================

    /// VPC・Subnet 2つ・Group 1つ（`with_rds` が RDS を足すかを決める）。
    fn a_group(with_rds: bool) -> IaCProperties {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        for sub in ["SubA", "SubB"] {
            p.insert(id(sub), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        let mut group = IaCResource::new("AWS::RDS::DBSubnetGroup");
        let mut bag = PropertyBag::new();
        bag.insert(
            "SubnetIds".to_string(),
            CfnValue::List(vec![
                CfnValue::reference("SubA").unwrap(),
                CfnValue::reference("SubB").unwrap(),
            ]),
        );
        group.properties = Some(bag);
        p.insert(id("SharedDbSubnets"), group).unwrap();
        if with_rds {
            p.insert(
                id("Db1"),
                res(
                    "AWS::RDS::DBInstance",
                    &[("DBSubnetGroupName", "SharedDbSubnets")],
                ),
            )
            .unwrap();
        }
        p
    }

    /// RDS を撤去した後の Group が「孤立」として出ること（docs/64 段A）。
    /// ゲーム内だけで作れて、二度と消せなかった形。
    #[test]
    fn a_group_no_one_references_is_reported_as_orphan() {
        assert_eq!(
            orphan_groups(&a_group(false)),
            vec![id("SharedDbSubnets")],
            "⚠️ **参照されていない Group が出ていない**——消す手がかりが無い"
        );
    }

    /// 陰性対照——使われている Group は出さない（出すと「使っているのに消せる」と読める・docs/64 §4）。
    #[test]
    fn a_group_a_database_still_uses_is_not_an_orphan() {
        assert!(
            orphan_groups(&a_group(true)).is_empty(),
            "⚠️ **使用中の Group を孤立として出している**——消させてはいけない"
        );
    }

    /// 陰性対照2——Group でないものを孤立に数えない（どこからも参照されない空の Subnet は
    /// サンドボックスの初期状態そのもの）。
    #[test]
    fn unreferenced_things_that_are_not_groups_are_left_alone() {
        let p = a_group(false);
        let found = orphan_groups(&p);
        for not_a_group in ["Vpc", "SubA", "SubB"] {
            assert!(
                !found.contains(&id(not_a_group)),
                "⚠️ **{not_a_group} を孤立した Group として出している**: {found:?}"
            );
        }
    }

    /// 陰性対照3——Group が1つも無ければ空。
    #[test]
    fn a_document_without_any_group_reports_nothing() {
        assert!(
            orphan_groups(&doc()).is_empty(),
            "⚠️ **Group の無い正本から孤立が出た**"
        );
    }

    /// Group 型は台帳から引く——正本に RDS が居なくても分かること。
    /// 正本に居る型から集めると、RDS を撤去した後（＝まさに直したい状況）に孤立が出ない。
    #[test]
    fn the_group_type_is_known_even_when_no_database_remains() {
        let mut p = IaCProperties::new();
        // Group だけが在り、それを作る型（RDS）が1件も無い
        p.insert(
            id("SharedDbSubnets"),
            IaCResource::new("AWS::RDS::DBSubnetGroup"),
        )
        .unwrap();
        assert_eq!(
            orphan_groups(&p),
            vec![id("SharedDbSubnets")],
            "⚠️ **正本に居る型から Group 型を集めている**——撤去した後に孤立が出ない"
        );
    }
}
