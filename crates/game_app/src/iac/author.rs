//! 盤面の操作に合わせて正本のリソースを作る・消す（docs/20）。
//!
//! 正本を作る／消すのはこのモジュールだけ（docs/20 §1.3）——入口が分かれると、
//! どれか1つだけ規則が抜ける。`iac_core::alloc` をあちこちから直に呼ばない。
//! - [`place`]（設計・実行どちらの配置も同じ関数を通る）と [`seed_initial`]（ミッションの初期ノード）
//! - [`remove`]
//! - [`apply_network`]（ネットワーク部品の作成・削除）
//! - [`sandbox_network`]（建物ではなく環境を作る種まき・docs/33 段1）。[`place`] とは
//!   書いてよいものが違う（docs/20 §1.2 の例外・docs/33 §2.2）
//!
//! 一括で確定する（§1.7）: 配置の成功単位は 盤面ノード ＋ 主リソース ＋ `NodeBinding` ＋
//! `next_serial`。失敗しうる仕事を先に全部済ませてから触るので、「建物だけ在る」
//! 「ID だけ進んだ」が残らない。
//!
//! 誰も選んでいないものは書かない（§1.2・§2.1）: 新規配置は、人が選んだ置き先以外の
//! プロパティを書かない。線引きは「人が選んだか」であって「必須かどうか」ではない
//! （Lambda の `Code` / `Role` も書かない）。バリアントも人が選ばない（2026-08-05・§2）ので
//! `InstanceType` / `MemorySize` も書かず、シムは
//! [`sim_core::ServiceDef::default_variant`] から導出する——書き出したテンプレートが実物に
//! 近づく（docs/17 §3「未指定の既定値を書き足さない」）。既に在る値は消さない（§2.7）。
//!
//! バリアントの対応表はここに持たない（§1.6）。正本は `iac_core::plan` の `VARIANT_RULES` で、
//! 正本 → `variant` とその逆（[`iac_core::plan::variant_properties`]）を同じ定義から導く。

use std::collections::BTreeSet;

use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::{AllocError, IaCDocument, IaCResource, LogicalIdAllocator, NodeBindings};
use sim_core::NodeId;
use sim_core::catalog::ServiceRef;

use crate::board::ops::BoardWrite;

/// 置けなかった理由。盤面も正本も触っていない（docs/20 §1.7）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorError {
    /// このサービスの主リソースが分からない（`iac_core::relation` に無い）
    NoPrimaryResource { service: String },
    /// 論理 ID を自動採番できない（尽きた等。人にできることが無い）
    Alloc(AllocError),
    /// 人が決めた名前が使えない。`Alloc` と違い、打ち直せば直る
    NameNotUsable { problem: iac_core::NameProblem },
    /// `Into::Nested` の構成が成立しない（docs/53 §3.1・§3.4）。
    ///
    /// 「`VpcConfig` を書かずに置く」で済ませない——利用者は「VPC の中へ入れる」を選んでいるのに、
    /// 黙って VPC の外の Lambda に化ける。断っても盤面も正本も無傷（`prepare` は副作用を持たない）。
    NestedNotPossible {
        problem: iac_core::subnet_move::NestedProblem,
    },
    /// `Into::Group` の構成が成立しない（docs/53 §3.6）。窓から届かない形でも、API の境界で断る。
    /// 書き先の形が違うので、理由は `NestedProblem` に混ぜない
    GroupNotPossible {
        problem: iac_core::subnet_move::GroupProblem,
    },
}

impl std::fmt::Display for AuthorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthorError::NoPrimaryResource { service } => {
                write!(f, "{service} の主リソースが決まっていません")
            }
            AuthorError::Alloc(e) => write!(f, "{e}"),
            // 理由の文言は `iac_core` の1本から出す（字を2箇所に持たない）
            AuthorError::NestedNotPossible { problem } => write!(f, "{problem}"),
            AuthorError::GroupNotPossible { problem } => write!(f, "{problem}"),
            AuthorError::NameNotUsable { problem } => write!(f, "{problem}"),
        }
    }
}

impl std::error::Error for AuthorError {}

/// どこへ置くか（docs/33 段3・docs/52 §3.2）。単一の Subnet だけでなく、RDS のように
/// 「複数の Subnet を選んで、別リソース経由で属す」形も表す。
#[derive(Debug, Clone, Copy)]
pub enum Into<'a> {
    /// どこにも入れない（VPC の外・S3 など）
    Nowhere,
    /// 単一の `SubnetId` を書く
    Subnet(&'a LogicalId),
    /// 複数の Subnet から Group を作り、その名前を参照する（RDS）。
    /// `existing` を渡したときは作らず、同じ VPC の Group を共有する。
    Group {
        existing: Option<&'a LogicalId>,
        subnets: &'a [LogicalId],
    },
    /// 自分の入れ子へ直接書く（Lambda の `VpcConfig`・docs/53）。付属リソースは作らない。
    ///
    /// Security Group も一緒に受けるのはアプリの方針——暗黙の default security group に頼らず、
    /// 書き出しを自己完結させる（docs/53 §3.1）。AWS の制約ではない（API 定義では最小0件）。
    Nested {
        subnets: &'a [LogicalId],
        security_groups: &'a [LogicalId],
    },
}

/// 置いた結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub node: NodeId,
    /// 作った主リソース。必ず在る——ミッションも正本へ通す（docs/20 §1.8 の改訂）ので、
    /// 「置いたのに論理 ID が無い」は型として作れない。
    pub logical_id: LogicalId,
}

/// 建物を置く（docs/20 §1.3・§1.7）。
///
/// 盤面ノードと同時に主リソース・`NodeBinding`・`next_serial` を確定する。
/// 失敗しうる仕事（採番・主リソースの解決・置き先の検め）は盤面を触る前に済ませる。
///
/// `service.variant` は盤面のノードにそのまま載り、正本には書かれない（§2.1）。呼ぶ側は
/// 正本が未指定のときシムが導く値（[`sim_core::ServiceDef::default_variant`]）を渡すこと
/// ——パレット（`play::ui::palette`）と 1/2/3 キー（`play::placement::select_kind`）は既定を渡す。
/// ここで渡された値を黙って既定へ差し替えない（同じ引数の意味を呼び方で変えると、
/// どちらが効いているのか読めなくなる）。
#[allow(clippy::too_many_arguments)] // 一括で確定する4つ＋置くものの列挙であり、束ねると入口が増える
pub fn place(
    city: &mut impl BoardWrite,
    document: &mut Option<IaCDocument>,
    bindings: &mut NodeBindings,
    allocator: &mut LogicalIdAllocator,
    service: ServiceRef,
    cell: (i32, i32),
    region: Option<String>,
    // 人が選んだ置き先（docs/33 段3・docs/52 §3.2）。`Into::Nowhere` なら何も書かない
    into: Into<'_>,
    // 人が決めた名前。空なら自動採番
    name: &iac_core::ChosenName,
) -> Result<Placed, AuthorError> {
    // --- ここから下は盤面も正本も触らない（§1.7）---
    // 正本は常に作る（docs/20 §1.8 の改訂）。「正本を作らない置き方」は型として無い
    let prepared = prepare(document, allocator, &service, into, name)?;

    // --- ここから確定 ---
    // 置いたノードは戻り値で受け取る（docs/47 §3-B）——「最後の要素が、いま置いたもの」は
    // `Graph` の保証ではない
    let node_id = city.place_in(service, cell, region);
    let logical_id = commit(prepared, node_id, document, bindings, allocator);
    Ok(Placed {
        node: node_id,
        logical_id,
    })
}

/// [`prepare`] の結果を、正本・対応表・採番へ確定する（確定はここだけ）。
///
/// [`place`] と [`seed_initial`] が共有する（docs/20 §1.8 の改訂）——2箇所に書くと、
/// 片方だけ付属リソースを入れ忘れる。`prepare` を通った後なので失敗しない。
pub(crate) fn commit(
    prepared: Prepared,
    node_id: sim_core::NodeId,
    document: &mut Option<IaCDocument>,
    bindings: &mut NodeBindings,
    allocator: &mut LogicalIdAllocator,
) -> LogicalId {
    let doc = document.get_or_insert_with(|| IaCDocument::new(iac_core::ImportSource::InGame));
    // 付属リソースを先に入れる（docs/52 §3.1）——参照される側が無い状態を作らない。
    // `bindings` には結ばない——Group は複数の RDS が共有できるので、1ノードの持ち物にすると
    // 2台目が置けず、1台目の撤去で共有中の Group まで消える
    if let Some((gid, group)) = prepared.companion {
        doc.resources
            .insert(gid, group)
            .expect("採番したIDは正本に無い（`taken` に入れてある）");
    }
    doc.resources
        .insert(prepared.logical_id.clone(), prepared.resource)
        .expect("採番したIDは正本に無い（`taken` に入れてある）");
    bindings
        .bind(node_id, vec![prepared.logical_id.clone()])
        .expect("新しいノードなので重複しない");
    *allocator = prepared.allocator;
    prepared.logical_id
}

/// 確定前に組み立てておくもの。ここで失敗すれば盤面は無傷。
///
/// 幾何の門もこれを読む（docs/36 §5.1）——「置いたらどうなるか」を推測で作らず、
/// 実際に次に確保する `LogicalId` と、実際に書く `Properties` を使う。
pub(crate) struct Prepared {
    pub logical_id: LogicalId,
    pub resource: IaCResource,
    /// 一緒に作る付属リソース（`DBSubnetGroup`・docs/52 §3.1）。どのノードにも結ばない。
    /// 既存を選んだときは `None`（作らずに参照するだけ）
    pub companion: Option<(LogicalId, IaCResource)>,
    /// 採番を進めた写し。確定のときに書き戻す——捨てれば `next_serial` は進まない
    /// （幾何の門が断ったときに採番だけ進む穴を防ぐ）
    pub allocator: LogicalIdAllocator,
}

/// 確定前の組み立て（副作用なし）。
///
/// 正本・盤面・対応表・採番のどれも触らない——戻り値を捨てれば何も起きなかったことになる。
/// 幾何の門（docs/36 §5.1）はこの性質に依っている。
pub(crate) fn prepare(
    document: &Option<IaCDocument>,
    allocator: &LogicalIdAllocator,
    service: &ServiceRef,
    into: Into<'_>,
    // 人が決めた名前。空なら自動採番
    name: &iac_core::ChosenName,
) -> Result<Prepared, AuthorError> {
    // 主リソースは1件だけ（§1.1）。`Listener` / `TargetGroup` は作らない。
    // 表は `iac_core::relation` に在るので別表を作らない
    let cfn_type =
        iac_core::relation::placeable_primary_of(iac_core::plan::PROVIDER, &service.service)
            .ok_or_else(|| AuthorError::NoPrimaryResource {
                service: service.service.clone(),
            })?;
    // 入れ子の構成は採番より前に検める（docs/53 §3.5）——`place_properties` で `None` に
    // 落とすと、`VpcConfig` の無い普通の Lambda が黙って建つ。ここで返せば何も動かない
    if let Into::Nested {
        subnets,
        security_groups,
    } = into
    {
        // 書き先の形が無い型に `Nested` で来たら呼び違い——`NotNested` で断る
        let problem = match iac_core::subnet_move::many_subnets(cfn_type) {
            Some(shape) => shape.check_nested(subnets.len(), security_groups.len()),
            None => Err(iac_core::subnet_move::NestedProblem::NotNested),
        };
        problem.map_err(|problem| AuthorError::NestedNotPossible { problem })?;
    }
    // Group 経由も同じ入口で検める（docs/53 §3.6）——落とすと「Group に入れる」と選んだのに
    // VPC の外の建物が黙って建つ。`existing` を指したときは Subnet 0件でも正当（共有するだけ）
    if let Into::Group { existing, subnets } = into {
        iac_core::subnet_move::check_group(
            cfn_type,
            document.as_ref().map(|d| &d.resources),
            existing,
            subnets.len(),
        )
        .map_err(|problem| AuthorError::GroupNotPossible { problem })?;
    }
    // 採番は写しに対して行う——ここで失敗しても `next_serial` は進まない
    let mut next = allocator.clone();
    let taken: BTreeSet<LogicalId> = document
        .as_ref()
        .map(|d| d.resources.iter().map(|(id, _)| id.clone()).collect())
        .unwrap_or_default();
    // 付属リソースも同じ採番で取る（docs/52 §3.1）——別々に取ると、片方だけ進んだ
    // `next_serial` が残る
    let group = match (into, iac_core::subnet_move::many_subnets(cfn_type)) {
        (
            Into::Group {
                existing: None,
                subnets,
            },
            Some(iac_core::subnet_move::ManySubnets::ViaGroup { group_type, .. }),
        ) if !subnets.is_empty() => Some(group_type),
        _ => None,
    };
    // 人が名前を決めたら主リソースの採番は頼まない——頼むと、使わなかった番号が1つ飛ぶ
    // （`Instance1` を作らずに `Instance2` へ）。付属リソースは自動のままなので頼む
    let chosen = name.0.is_some();
    let want: Vec<&str> = match (chosen, group) {
        (true, Some(g)) => vec![g],
        (true, None) => vec![],
        (false, Some(g)) => vec![cfn_type, g],
        (false, None) => vec![cfn_type],
    };
    let ids = next.allocate(&want, &taken).map_err(AuthorError::Alloc)?;
    let mut ids = ids.into_iter();
    // 頼んだ順に取る——人が名前を決めたときは主リソースを頼んでいないので、先頭が付属リソース
    let (auto_id, group_id) = if chosen {
        (None, ids.next())
    } else {
        (Some(ids.next().expect("1件は頼んだ")), ids.next())
    };
    // 人が決めた名前は主リソースにだけ効く。付属リソース（`DBSubnetGroup` 等）は自動のまま
    // ——1回の配置で2つ名前を決めさせるのは重く、共有される Group は「この建物の名前」と意味が違う
    let logical_id = match &name.0 {
        Some(chosen) => {
            // 衝突は自動採番と同じ集合で見る（別の判定だと、人が決めたときだけ通る抜け道になる）。
            // 同じ回の付属リソースの採番結果とも突き合わせる
            if taken.contains(chosen) || group_id.as_ref() == Some(chosen) {
                return Err(AuthorError::NameNotUsable {
                    problem: iac_core::NameProblem::AlreadyTaken,
                });
            }
            chosen.clone()
        }
        None => auto_id.expect("名前を決めていなければ採番している"),
    };

    // 参照する名前を先に決める——作るなら採番した ID、選んだならその ID
    let group_ref = match into {
        Into::Group {
            existing: Some(e), ..
        } => Some(e.clone()),
        Into::Group { existing: None, .. } => group_id.clone(),
        _ => None,
    };
    let companion = match (group_id, into) {
        (Some(gid), Into::Group { subnets, .. }) => Some((
            gid,
            IaCResource {
                cfn_type: match iac_core::subnet_move::many_subnets(cfn_type) {
                    Some(iac_core::subnet_move::ManySubnets::ViaGroup { group_type, .. }) => {
                        group_type.to_string()
                    }
                    // `Nested` はここへ来ない——採番を頼むのは `ViaGroup` のときだけ
                    Some(iac_core::subnet_move::ManySubnets::Nested { .. }) | None => {
                        unreachable!("group を作ると決めたなら書き先が在る")
                    }
                },
                properties: Some(group_properties(cfn_type, subnets)),
                depends_on: Default::default(),
                other_attributes: Default::default(),
            },
        )),
        _ => None,
    };

    Ok(Prepared {
        companion,
        logical_id,
        // 人が選んだものだけ書く（§1.2・§2.1・docs/33 段3）。`Into::Nowhere` なら
        // `Properties` キーごと持たない（シムは既定バリアントから導出する）。
        // 「既定を書き足す」処理を戻さないこと——書き出したテンプレートが人の意図していない
        // 指定を含み、取り込み直すと「明示された値」に化ける（docs/17 §3）
        resource: IaCResource {
            cfn_type: cfn_type.to_string(),
            properties: place_properties(cfn_type, into, group_ref.as_ref()),
            depends_on: Default::default(),
            other_attributes: Default::default(),
        },
        allocator: next,
    })
}

/// 選んだ置き先を書く（docs/33 段3・docs/52 §3.2）。選んでいなければ `None`。
///
/// - 書けるかどうかは型名で決めず、[`iac_core::subnet_move`] の1本から引く
///   （型名を並べると、サービスを足すたびに表が伸び、足し忘れが黙って通る・docs/28 §4.2.1）。
/// - 生の文字列にせず `Ref` で結ぶ——`enclosure::subnet_of` も `vpc_reach::vpc_of` も
///   参照しか追わないので、文字列だと囲いの親子が切れる。
/// - `VpcId` は書かない——所属は Subnet 参照から導く（docs/28 §4.2.3）。書くと
///   「別の VPC の Subnet を指す」嘘の構成を画面だけで作れてしまう。
fn place_properties(
    cfn_type: &str,
    into: Into<'_>,
    group_ref: Option<&LogicalId>,
) -> Option<iac_core::cfn::PropertyBag> {
    match into {
        Into::Nowhere => None,
        Into::Subnet(subnet) => {
            // 単一の `SubnetId` を持てない型には書かない（ALB の `Subnets` 配列など）
            iac_core::subnet_move::can_move(cfn_type).ok()?;
            let mut bag = iac_core::cfn::PropertyBag::new();
            bag.insert(
                iac_core::subnet_move::SUBNET_PROPERTY.to_string(),
                CfnValue::reference(subnet.as_str()).ok()?,
            );
            Some(bag)
        }
        Into::Group { .. } => {
            // 成立するかは `prepare` で検め済み（docs/53 §3.6）
            let iac_core::subnet_move::ManySubnets::ViaGroup { name_property, .. } =
                iac_core::subnet_move::many_subnets(cfn_type)?
            else {
                // `unreachable!` にしない——検め漏れで製品版が落ちる。試験では鳴り、
                // 製品版では書かずに済ませる（`Nested` 側と同じ形）
                debug_assert!(false, "検めずに `place_properties` へ来た");
                return None;
            };
            let mut bag = iac_core::cfn::PropertyBag::new();
            bag.insert(
                name_property.to_string(),
                CfnValue::reference(group_ref?.as_str()).ok()?,
            );
            Some(bag)
        }
        // 入れ子をそのまま組む（Lambda の `VpcConfig`・docs/53）——`Ref` の配列を2本
        Into::Nested {
            subnets,
            security_groups,
        } => {
            let shape = iac_core::subnet_move::many_subnets(cfn_type)?;
            let iac_core::subnet_move::ManySubnets::Nested {
                container_path,
                subnets_property,
                security_groups_property,
                ..
            } = shape
            else {
                return None;
            };
            // 成立するかは `prepare` で検め済み（docs/53 §3.5）。判断は `check_nested` の1本
            debug_assert!(
                shape
                    .check_nested(subnets.len(), security_groups.len())
                    .is_ok(),
                "検めずに `place_properties` へ来た"
            );
            let mut inner = iac_core::cfn::PropertyBag::new();
            inner.insert(subnets_property.to_string(), refs_to_list(subnets)?);
            inner.insert(
                security_groups_property.to_string(),
                refs_to_list(security_groups)?,
            );
            // 経路の深さぶんだけ器を重ねる——1段と決め打つと、Fargate の
            // `NetworkConfiguration.AwsvpcConfiguration` が `NetworkConfiguration` 直下に潰れる
            // （実物では通らない）。内側から外側へ包むので、経路は逆から辿る
            let mut value = CfnValue::Map(inner);
            let (outermost, rest) = container_path.split_first()?;
            for key in rest.iter().rev() {
                let mut wrap = iac_core::cfn::PropertyBag::new();
                wrap.insert((*key).to_string(), value);
                value = CfnValue::Map(wrap);
            }
            let mut bag = iac_core::cfn::PropertyBag::new();
            bag.insert((*outermost).to_string(), value);
            Some(bag)
        }
    }
}

/// 論理 ID の並びを `Ref` の配列にする。1つでも `Ref` にできなければ全体を捨てる
/// ——一部だけ書くと、選んだつもりの Subnet が黙って落ちる。
fn refs_to_list(ids: &[LogicalId]) -> Option<CfnValue> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        out.push(CfnValue::reference(id.as_str()).ok()?);
    }
    Some(CfnValue::List(out))
}

/// 作る Group の中身（docs/52 §3.1）。
///
/// AZ は見ていない——実物では異なる AZ の Subnet が2つ以上要るが、
/// このゲームは AZ を持たないので判定できない（docs/52 §3.3）。
fn group_properties(cfn_type: &str, subnets: &[LogicalId]) -> iac_core::cfn::PropertyBag {
    let mut bag = iac_core::cfn::PropertyBag::new();
    if let Some(iac_core::subnet_move::ManySubnets::ViaGroup {
        subnets_property, ..
    }) = iac_core::subnet_move::many_subnets(cfn_type)
    {
        bag.insert(
            subnets_property.to_string(),
            CfnValue::List(
                subnets
                    .iter()
                    .filter_map(|s| CfnValue::reference(s.as_str()).ok())
                    .collect(),
            ),
        );
    }
    bag.insert(
        GROUP_DESCRIPTION_PROPERTY.to_string(),
        CfnValue::Str(GROUP_DESCRIPTION.to_string()),
    );
    bag
}

/// Group の説明文（固定・docs/52 §3.3.1）。必須なのに意味を持たない欄なので、
/// 利用者に文言を考えさせず、事実だけを書く。
pub const GROUP_DESCRIPTION: &str = "Created by game_app";
const GROUP_DESCRIPTION_PROPERTY: &str = "DBSubnetGroupDescription";

// =============================================================================
// サンドボックスの初期ネットワーク（docs/33 段1）
// =============================================================================

/// サンドボックスの初期ネットワークの論理 ID。
///
/// `default` を名乗らない（docs/33 §2.1）——実 AWS の default VPC はアカウントに最初から
/// 在るもので、CloudFormation が作るものではない。
pub const SANDBOX_VPC: &str = "SandboxVpc";
pub const SANDBOX_PUBLIC_SUBNET: &str = "SandboxPublicSubnet";
pub const SANDBOX_PRIVATE_SUBNET: &str = "SandboxPrivateSubnet";

/// Public 側を本当に外へ出す5つ（docs/35 §6.1）。
///
/// 実 AWS で public subnet を決めるのは名前ではなく `0.0.0.0/0` → IGW の `Route` で、
/// 経路が無い枠を `Public` と呼ぶのは嘘になる（docs/35 §1）。
pub const SANDBOX_IGW: &str = "SandboxInternetGateway";
const SANDBOX_ATTACHMENT: &str = "SandboxGatewayAttachment";
pub const SANDBOX_PUBLIC_ROUTE_TABLE: &str = "SandboxPublicRouteTable";
pub const SANDBOX_DEFAULT_ROUTE: &str = "SandboxDefaultRoute";
pub const SANDBOX_PUBLIC_ASSOCIATION: &str = "SandboxPublicAssociation";

/// VPC の中の建物に付ける Security Group（docs/53 §3 決定1）。
///
/// ゲームは Security Group を作れない（`network_ops::NetworkOp` に無い）ので、1つも無いと
/// Lambda を VPC に入れる窓が必ず「選べません」で終わる。だから種まきで1つ置く。
pub const SANDBOX_LAMBDA_SECURITY_GROUP: &str = "SandboxLambdaSecurityGroup";

/// Security Group の説明文（固定。[`GROUP_DESCRIPTION`] と同じ扱い）。
const SECURITY_GROUP_DESCRIPTION: &str = "Created by game_app";

/// ミッションの初期ノードを、プレイヤーの配置と同じ道で正本へ通す（docs/20 §1.8 の改訂）。
///
/// [`place`] は使わない——盤面ノードも新規に作るので、添字から決まる初期ノードの ID
/// （`sim_core::InitialGraph::node_id(i)`）が変わり、作者が書いた辺が壊れる。盤面は
/// `to_graph()` のまま、正本側だけを `prepare` → `commit` で作る（確定の道は共有）。
///
/// 値を組むだけで、生きた `IaCState` は触らない（差すのは `ProjectCommand::Reset`・
/// `play/project/initial.rs`・docs/59 §16 手順4'）。
///
/// `Into::Nowhere` で作る（2026-09-01 決定）——ミッションに既定ネットワークは足さない
/// （盤面の見た目と遊びを変えない）。RDS は `DBSubnetGroupName` を持たない形になるが、
/// CFn の必須項目ではない（省略すると AWS 側の既定 DB subnet group が使われる）。
///
/// 通せなかったノードを返す（黙って飛ばさない）。出荷ミッションでは空になることを
/// `tests/content.rs` が見ている。
pub fn seed_initial<'a>(
    nodes: impl IntoIterator<Item = (sim_core::NodeId, &'a ServiceRef)>,
    document: &mut Option<IaCDocument>,
    bindings: &mut NodeBindings,
    allocator: &mut LogicalIdAllocator,
) -> Vec<(sim_core::NodeId, AuthorError)> {
    let mut failed = Vec::new();
    for (node_id, service) in nodes {
        // 名前は自動採番（プレイヤーの配置と同じ規則）
        match prepare(
            document,
            allocator,
            service,
            Into::Nowhere,
            &iac_core::ChosenName(None),
        ) {
            Ok(prepared) => {
                commit(prepared, node_id, document, bindings, allocator);
            }
            Err(e) => failed.push((node_id, e)),
        }
    }
    failed
}

/// サンドボックスの初期ネットワークを作る（純関数・docs/33 段1）。
///
/// 「置く」操作ではなく遊べる状態を用意する操作なので、成立に必要なプロパティは書いてよい
/// （docs/20 §1.2 の例外）。線引きは「人が選んだか」のままで、種まきは設計が選んで作る環境
/// だから書ける。逆に「必須なら書いてよい」を [`place`] へ持ち込むと、通常配置が嘘の値を持ち始める。
///
/// 出どころは `InGame`——`CfnTemplate` にすると、書き出しの往復契約「取り込んだ字面を保つ」が
/// 言えなくなる（種まきに元の字面は無い）。
pub fn sandbox_network() -> IaCDocument {
    let mut doc = IaCDocument::new(iac_core::ImportSource::InGame);
    doc.resources
        .insert(
            id(SANDBOX_VPC),
            resource("AWS::EC2::VPC", &[("CidrBlock", text(VPC_CIDR))]),
        )
        .expect("空の文書なので重複しない");
    for (name, cidr) in [
        (SANDBOX_PUBLIC_SUBNET, PUBLIC_CIDR),
        (SANDBOX_PRIVATE_SUBNET, PRIVATE_CIDR),
    ] {
        doc.resources
            .insert(
                id(name),
                resource(
                    "AWS::EC2::Subnet",
                    &[
                        // `Ref` で結ぶ——囲いの親子は参照からしか導かれない（`enclosure::enclosures_of`）
                        (
                            "VpcId",
                            CfnValue::reference(SANDBOX_VPC).expect("有効な論理ID"),
                        ),
                        ("CidrBlock", text(cidr)),
                    ],
                ),
            )
            .expect("採番済みの名前なので重複しない");
    }
    // Public 側だけ外へ出す（docs/35 §6.1）。Private 側は RouteTable も Association も作らない
    // ——実 AWS では VPC の main route table に付くが、正本に現れない暗黙物なので書かない（docs/35 §7）
    for (name, cfn_type, props) in [
        // IGW はプロパティを持たない。どの VPC に付くかは次の `Attachment` だけが持つ（docs/35 §1）
        (SANDBOX_IGW, "AWS::EC2::InternetGateway", Vec::new()),
        (
            SANDBOX_ATTACHMENT,
            "AWS::EC2::VPCGatewayAttachment",
            vec![
                ("VpcId", refer(SANDBOX_VPC)),
                ("InternetGatewayId", refer(SANDBOX_IGW)),
            ],
        ),
        (
            SANDBOX_PUBLIC_ROUTE_TABLE,
            "AWS::EC2::RouteTable",
            // RouteTable は VPC に属する（Subnet ではない・docs/28 §2.3）
            vec![("VpcId", refer(SANDBOX_VPC))],
        ),
        (
            SANDBOX_DEFAULT_ROUTE,
            "AWS::EC2::Route",
            vec![
                ("RouteTableId", refer(SANDBOX_PUBLIC_ROUTE_TABLE)),
                // この2つで「外向き」が決まる（docs/35 §6.2）
                (
                    "DestinationCidrBlock",
                    text(iac_core::vpc_reach::ANYWHERE_IPV4),
                ),
                ("GatewayId", refer(SANDBOX_IGW)),
            ],
        ),
        (
            SANDBOX_PUBLIC_ASSOCIATION,
            "AWS::EC2::SubnetRouteTableAssociation",
            // RouteTable ↔ Subnet の結び付きはこの型だけが持つ
            vec![
                ("SubnetId", refer(SANDBOX_PUBLIC_SUBNET)),
                ("RouteTableId", refer(SANDBOX_PUBLIC_ROUTE_TABLE)),
            ],
        ),
        (
            // VPC の中へ入れる建物に付ける Security Group（理由は定数の説明）。
            // 実 AWS の「default security group」（VPC を作れば在る暗黙物）ではなく、
            // 明示的に宣言する1つ（docs/35 §7 と同じ線引き）
            SANDBOX_LAMBDA_SECURITY_GROUP,
            "AWS::EC2::SecurityGroup",
            vec![
                // 必須（無いとテンプレートが通らない）
                ("GroupDescription", text(SECURITY_GROUP_DESCRIPTION)),
                // VPC に結ぶ——結ばないと「同じ VPC のものだけ」で絞れない
                ("VpcId", refer(SANDBOX_VPC)),
            ],
        ),
    ] {
        doc.resources
            .insert(id(name), resource(cfn_type, &props))
            .expect("採番済みの名前なので重複しない");
    }
    doc
}

/// 種まきの中で使う `Ref`。生の文字列にしない——
/// 囲いの親子も「外向き」の判定も参照からしか導かれない。
fn refer(logical_id: &str) -> CfnValue {
    CfnValue::reference(logical_id).expect("有効な論理ID")
}

/// AZ は再現しない（docs/33 §4）——盤面に AZ の概念が無いので、Public / Private の2つだけ。
const VPC_CIDR: &str = "10.0.0.0/16";
const PUBLIC_CIDR: &str = "10.0.1.0/24";
const PRIVATE_CIDR: &str = "10.0.2.0/24";

fn id(name: &str) -> LogicalId {
    LogicalId::parse(name).expect("定数なので有効")
}

fn text(v: &str) -> CfnValue {
    CfnValue::Str(v.to_string())
}

fn resource(cfn_type: &str, props: &[(&str, CfnValue)]) -> IaCResource {
    let mut bag = iac_core::cfn::PropertyBag::new();
    for (k, v) in props {
        bag.insert((*k).to_string(), v.clone());
    }
    IaCResource {
        cfn_type: cfn_type.to_string(),
        properties: Some(bag),
        depends_on: Default::default(),
        other_attributes: Default::default(),
    }
}

/// 建物を撤去する（docs/20 §1.4）。戻り値は消した主リソース（無ければ `None`）。
///
/// 主リソースと `NodeBinding` だけ消す。他からの参照は掃除しない——取り込んだテンプレートの
/// 中身を盤面の操作で黙って書き換えない。宙に浮いた参照は書き出し前検査が報告する（§1.5）。
///
/// シムの上書きも一緒に消す（docs/25 §3）——残すと、同じ名前で作り直した別のリソースに
/// 古い宣言が黙って効く。引数で受けるので、消し忘れる呼び出しはコンパイルが通らない。
///
/// 受けるのは `NodeId` でマスではない——マスから引き直すと、帯へ射影された Global
/// （CloudFront など）が引けない。`id → 座標 → id` の往復を作らない。
pub fn remove(
    city: &mut impl BoardWrite,
    document: &mut Option<IaCDocument>,
    bindings: &mut NodeBindings,
    overrides: &mut crate::sim_overrides::SimOverrides,
    node: NodeId,
) -> Option<LogicalId> {
    city.graph().node(node)?;
    // 対応表から先に外す——盤面から消した後だと、どのリソースだったか引けない
    let owned = bindings.unbind(node).unwrap_or_default();
    city.remove_node(node);
    let mut removed = None;
    for id in &owned {
        // 正本に無くても消す——上書きは正本とは別の層なので、「正本から消えたときだけ」に
        // すると、正本に無いリソースの宣言が永遠に残る
        overrides.clear_variant(id);
    }
    if let Some(doc) = document.as_mut() {
        for id in owned {
            if doc.resources.remove(&id).is_some() {
                removed = Some(id);
            }
        }
    }
    removed
}

// =============================================================================
// ネットワーク部品の作成・削除（docs/37 段2）
// =============================================================================

/// これから採番される名前（副作用なし・docs/37 §4.3）。確認の窓で、どの論理 ID で作るかを
/// 押す前に見せる（docs/37 §2.2）。`apply_network` と同じ引き方をする——別に数えると、
/// 窓に出した名前と実際に採番される名前が食い違う。
pub(crate) fn peek_names(
    document: &IaCDocument,
    allocator: &LogicalIdAllocator,
    plan: &iac_core::network_ops::Plan,
) -> Vec<LogicalId> {
    let taken: BTreeSet<LogicalId> = document
        .resources
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    let types: Vec<&str> = plan.creates.iter().map(|c| c.cfn_type).collect();
    if types.is_empty() {
        return Vec::new();
    }
    // 写しに対して採番する——覗いただけで `next_serial` が進んではいけない
    allocator
        .clone()
        .allocate(&types, &taken)
        .unwrap_or_default()
}

/// ネットワーク部品の操作を正本へ当てる（docs/37 §4.2）。正本を書く入口はこれで打ち止め
/// （配線の CFn 反映もこの形に載る・docs/37 §3.1）。
///
/// - 検証はここに書かない——何が書かれるかは [`iac_core::network_ops::plan`] が決めるので、
///   確認の窓に出した内容と実際に書かれる内容が同じ1本から出る。
/// - 一括で確定する（docs/20 §1.7）——採番は写しに対して行い、途中で失敗しても進まない。
/// - `NodeBinding` は作らない——ネットワーク部品は盤面に描かれない（docs/37 §1.2）ので、
///   作ると `check_integrity` が「ノードの無い対応」で止まる。
pub fn apply_network(
    document: &mut IaCDocument,
    allocator: &mut LogicalIdAllocator,
    plan: &iac_core::network_ops::Plan,
) -> Result<Vec<LogicalId>, AuthorError> {
    // --- ここから下は正本を触らない ---
    let taken: BTreeSet<LogicalId> = document
        .resources
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    let mut next = allocator.clone();
    let types: Vec<&str> = plan.creates.iter().map(|c| c.cfn_type).collect();
    // 1操作ぶんを原子的に採番する
    let ids = if types.is_empty() {
        Vec::new()
    } else {
        next.allocate(&types, &taken).map_err(AuthorError::Alloc)?
    };
    // `realize` は採番済みの ID を見て `Ref` を組む（前の1件を指せる）
    let made: Vec<(LogicalId, IaCResource)> = plan
        .creates
        .iter()
        .enumerate()
        .map(|(i, c)| (ids[i].clone(), c.realize(&ids)))
        .collect();

    // --- ここから確定 ---
    for (id, res) in made {
        document
            .resources
            .insert(id, res)
            .expect("採番したIDは正本に無い（`taken` に入れてある）");
    }
    // 消すのは指名されたものだけ——参照は掃除しない（docs/37 §2.3・docs/20 §1.4 と同じ規律）
    for id in &plan.deletes {
        document.resources.remove(id);
    }
    *allocator = next;
    Ok(ids)
}

/// 既定ネットワークの復元計画（純関数・docs/63 §2）。
///
/// 一覧を別表に持たない——[`sandbox_network`] の戻り値がそのまま正本（写すと、種まきを
/// 変えた日に復元だけ古くなる）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestorePlan {
    /// 既に一式在る——押しても何も起きない（重複作成しない）
    AlreadyComplete,
    /// 欠けているものだけ（論理 ID 順）。既存には触れない
    Restorable(Vec<(LogicalId, IaCResource)>),
    /// 復元できない——全体を変更しない
    Conflict(RestoreConflict),
}

/// 復元を断る理由（docs/63 §2）——「できません」だけにしない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreConflict {
    /// 同じ論理 ID が別の型で在る——踏み潰さない
    TypeMismatch {
        id: LogicalId,
        existing: String,
        expected: String,
    },
    /// `SandboxVpc` 以外の VPC が在る（2026-08-31 利用者判断）。
    ///
    /// 足すと複数 VPC になり、docs/63 §1 が「全体で1組」と決めた形が壊れる。
    /// 「VPC が1つでも在れば断る」ではない——それだと「`SandboxVpc` は在るが Subnet が
    /// 消えた」を直せない。
    ForeignVpc(LogicalId),
}

/// 何が足りないかを数える（純関数・docs/63 §2.1）。結果は [`RestorePlan`] の3つ（利用者指定）。
/// 一括適用のため、ここで全部決める——適用側は判断しない。
pub fn plan_restore(props: &iac_core::IaCProperties) -> RestorePlan {
    let seed = sandbox_network();
    // 独自の VPC が在るなら足さない——複数 VPC にしない（docs/63 §1）
    if let Some(foreign) = props
        .iter()
        .find(|(id, r)| r.cfn_type == "AWS::EC2::VPC" && id.as_str() != SANDBOX_VPC)
        .map(|(id, _)| id.clone())
    {
        return RestorePlan::Conflict(RestoreConflict::ForeignVpc(foreign));
    }
    let mut missing: Vec<(LogicalId, IaCResource)> = Vec::new();
    for (id, want) in seed.resources.iter() {
        match props.get(id) {
            // 在るなら値が違っても上書きしない（利用者指定）。型が違うのは別物なので断る
            Some(have) if have.cfn_type != want.cfn_type => {
                return RestorePlan::Conflict(RestoreConflict::TypeMismatch {
                    id: id.clone(),
                    existing: have.cfn_type.clone(),
                    expected: want.cfn_type.clone(),
                });
            }
            Some(_) => {}
            None => missing.push((id.clone(), want.clone())),
        }
    }
    if missing.is_empty() {
        return RestorePlan::AlreadyComplete;
    }
    // 並びは論理 ID 順（`IaCProperties::iter` が安定）——窓に出す順も同じ
    RestorePlan::Restorable(missing)
}

impl std::fmt::Display for RestoreConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TypeMismatch {
                id,
                existing,
                expected,
            } => write!(
                f,
                "{id} は {existing} として在ります（既定では {expected}）。復元しません"
            ),
            Self::ForeignVpc(id) => write!(
                f,
                "この盤面には別の VPC（{id}）が在ります。既定ネットワークを足すと VPC が2つになるため、復元しません"
            ),
        }
    }
}

#[cfg(test)]
mod seed_inventory {
    use super::*;

    /// 種まきが作るものを、関数を呼んで数える（docs/63 段0）。
    ///
    /// 復元は `sandbox_network()` の戻り値をそのまま正本とする（別表を持たない）。
    /// この試験は「何が入っているか」を人が読めるように固定するだけで、判断には使わない。
    #[test]
    fn the_seed_is_the_only_inventory_of_the_default_network() {
        let doc = sandbox_network();
        let mut got: Vec<(String, String)> = doc
            .resources
            .iter()
            .map(|(id, r)| (id.to_string(), r.cfn_type.clone()))
            .collect();
        got.sort();
        // 数と顔ぶれを固定する——増減したら鳴る（復元の範囲が変わる）
        assert_eq!(
            got,
            vec![
                ("SandboxDefaultRoute".into(), "AWS::EC2::Route".into()),
                (
                    "SandboxGatewayAttachment".into(),
                    "AWS::EC2::VPCGatewayAttachment".into()
                ),
                (
                    "SandboxInternetGateway".into(),
                    "AWS::EC2::InternetGateway".into()
                ),
                (
                    "SandboxLambdaSecurityGroup".into(),
                    "AWS::EC2::SecurityGroup".into()
                ),
                ("SandboxPrivateSubnet".into(), "AWS::EC2::Subnet".into()),
                (
                    "SandboxPublicAssociation".into(),
                    "AWS::EC2::SubnetRouteTableAssociation".into()
                ),
                (
                    "SandboxPublicRouteTable".into(),
                    "AWS::EC2::RouteTable".into()
                ),
                ("SandboxPublicSubnet".into(), "AWS::EC2::Subnet".into()),
                ("SandboxVpc".into(), "AWS::EC2::VPC".into()),
            ],
            "⚠️ **種まきの中身が変わった**——**復元の範囲も変わる**（docs/63 §2.1）"
        );
    }
}

#[cfg(test)]
mod restore_plan_tests {
    use super::*;

    fn seeded() -> iac_core::IaCProperties {
        sandbox_network().resources
    }

    /// 種まき直後は「既に正常」——押しても何も起きない（重複作成しない）。
    #[test]
    fn a_freshly_seeded_board_needs_no_restore() {
        assert_eq!(plan_restore(&seeded()), RestorePlan::AlreadyComplete);
    }

    /// 何も無いところには一式全部（取り込みで一式が消えた形）。
    #[test]
    fn an_empty_document_gets_the_whole_set() {
        let RestorePlan::Restorable(missing) = plan_restore(&iac_core::IaCProperties::new()) else {
            panic!("⚠️ **空なのに復元できないと言っている**");
        };
        assert_eq!(
            missing.len(),
            sandbox_network().resources.len(),
            "⚠️ **一式の数が合わない**——**種まきと復元がずれている**"
        );
    }

    /// 欠けたものだけ足す——既存には触れない（利用者指定）。
    #[test]
    fn only_what_is_missing_is_planned() {
        let mut props = seeded();
        props.remove(&id(SANDBOX_PRIVATE_SUBNET));
        props.remove(&id(SANDBOX_LAMBDA_SECURITY_GROUP));
        let RestorePlan::Restorable(missing) = plan_restore(&props) else {
            panic!("⚠️ **2つ欠けているのに復元できないと言っている**");
        };
        let names: Vec<String> = missing.iter().map(|(i, _)| i.to_string()).collect();
        assert_eq!(
            names,
            vec![
                SANDBOX_LAMBDA_SECURITY_GROUP.to_string(),
                SANDBOX_PRIVATE_SUBNET.to_string()
            ],
            "⚠️ **欠けたものだけになっていない**"
        );
    }

    /// 値が違っても上書きしない（利用者指定）——「在る」なら触らない。
    #[test]
    fn an_existing_resource_with_a_different_value_is_left_alone() {
        let mut props = seeded();
        // CIDR を人が書き換えた状態
        let vpc = props.get_mut(&id(SANDBOX_VPC)).expect("VPC");
        vpc.properties
            .get_or_insert_with(Default::default)
            .insert("CidrBlock".into(), text("192.168.0.0/16"));
        assert_eq!(
            plan_restore(&props),
            RestorePlan::AlreadyComplete,
            "⚠️ **値が違うだけで復元しようとしている**——**上書きしない契約**である"
        );
    }

    /// 同じ論理 ID が別の型なら、全体を拒否する（利用者指定）。
    #[test]
    fn a_type_mismatch_refuses_the_whole_restore() {
        let mut props = seeded();
        props.remove(&id(SANDBOX_PRIVATE_SUBNET));
        // VPC の名前で、別の型が在る
        props.remove(&id(SANDBOX_VPC));
        props
            .insert(id(SANDBOX_VPC), IaCResource::new("AWS::S3::Bucket"))
            .unwrap();
        let RestorePlan::Conflict(RestoreConflict::TypeMismatch { id: got, .. }) =
            plan_restore(&props)
        else {
            panic!("⚠️ **型が違うのに踏み潰そうとしている**");
        };
        assert_eq!(got.as_str(), SANDBOX_VPC);
    }

    /// 独自の VPC が在るなら足さない——複数 VPC にしない（docs/63 §1）。
    #[test]
    fn a_foreign_vpc_stops_the_restore() {
        let mut props = iac_core::IaCProperties::new();
        props
            .insert(id("MyOwnVpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        let RestorePlan::Conflict(RestoreConflict::ForeignVpc(got)) = plan_restore(&props) else {
            panic!("⚠️ **独自 VPC が在るのに `SandboxVpc` を足そうとしている**");
        };
        assert_eq!(got.as_str(), "MyOwnVpc");
    }

    /// 陰性対照——`SandboxVpc` は「独自の VPC」ではない（数えると、Subnet が消えた盤面を直せない）。
    #[test]
    fn the_sandbox_vpc_itself_does_not_count_as_foreign() {
        let mut props = seeded();
        props.remove(&id(SANDBOX_PRIVATE_SUBNET));
        assert!(
            matches!(plan_restore(&props), RestorePlan::Restorable(_)),
            "⚠️ **`SandboxVpc` を「独自の VPC」と数えている**——Subnet を戻せない"
        );
    }

    /// 断り文に理由が入っていること——「できません」だけにしない。
    #[test]
    fn every_refusal_explains_itself() {
        let foreign = RestoreConflict::ForeignVpc(id("MyOwnVpc")).to_string();
        assert!(
            foreign.contains("MyOwnVpc") && foreign.contains("2つ"),
            "⚠️ **なぜ断ったかが読めない**: {foreign}"
        );
        let mismatch = RestoreConflict::TypeMismatch {
            id: id(SANDBOX_VPC),
            existing: "AWS::S3::Bucket".into(),
            expected: "AWS::EC2::VPC".into(),
        }
        .to_string();
        assert!(
            mismatch.contains("AWS::S3::Bucket") && mismatch.contains("AWS::EC2::VPC"),
            "⚠️ **何と何が食い違ったかが読めない**: {mismatch}"
        );
    }
}
