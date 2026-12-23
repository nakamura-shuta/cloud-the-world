//! ネットワーク部品を作る・消す操作の意図と検証（docs/37 段1）。
//!
//! - ここは正本を書かない。[`plan`] は何が書かれるかを返すだけで、書くのは
//!   `game_app::iac::author::apply_network` の1本（docs/37 §4.2）。分けてあるのは、確認の窓に
//!   出す内容と押した後に書かれる内容を同じ1本から出すため（別々に組むと食い違う）。
//! - 操作は「関係を1本ずつ」。複合操作（「この Subnet を外向きにする」1発）は入れない
//!   （docs/37 §2.1）——実 AWS のコンソールと同じ粒度にしないと、実物で同じ操作ができない。
//! - 盤面を知らない。`NodeId` も座標も入力にしない（入れると画面の見方で正本の書き換わり方が
//!   変わる・docs/28 §2.1.2）。

use std::collections::BTreeMap;

use crate::cfn::{CfnValue, LogicalId, PropertyBag};
use crate::model::{IaCProperties, IaCResource};

/// 人の操作1回ぶんの意図（docs/37 §2.1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkOp {
    /// この VPC に RouteTable を作る
    CreateRouteTable { vpc: LogicalId },
    /// この RouteTable にルートを1本足す。
    ///
    /// 行き先は v1 では IGW だけ（docs/37 §2.1）。`NatGatewayId` 等は NAT を作れる段と一緒に
    /// 設計する——先に経路だけ作れると、置けないものへの経路ができる。
    AddRoute {
        table: LogicalId,
        /// 人が確定した値（フォームは `0.0.0.0/0` を提示する）
        destination: String,
        gateway: LogicalId,
    },
    /// この Subnet をこの RouteTable に関連付ける
    Associate { subnet: LogicalId, table: LogicalId },
    /// この VPC に IGW を作って付ける（作成は一組・docs/37 §2.4）
    AttachInternetGateway { vpc: LogicalId },
    /// この部品を消す。`NETWORK_PARTS` の型だけ
    Delete { id: LogicalId },
}

/// これから作られるリソース1件。
///
/// 論理 ID はまだ決まっていない（採番は `author`・docs/37 §4.2）。持つのは型と中身で、
/// 同じ操作で作るものへの参照は「何番目に作るものか」で表す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewResource {
    pub cfn_type: &'static str,
    /// 正本に既に在るものへの参照（`VpcId: Ref(SandboxVpc)` など）
    pub refs: BTreeMap<&'static str, LogicalId>,
    /// 同じ操作で先に作るものへの参照（`Attachment` の `InternetGatewayId` など、
    /// 採番してからでないと書けないもの）。値は [`Plan::creates`] の添字
    pub pending_refs: BTreeMap<&'static str, usize>,
    /// 生の値（`DestinationCidrBlock` など）。人が確定したものだけ
    pub literals: BTreeMap<&'static str, String>,
}

impl NewResource {
    fn of(cfn_type: &'static str) -> Self {
        Self {
            cfn_type,
            refs: BTreeMap::new(),
            pending_refs: BTreeMap::new(),
            literals: BTreeMap::new(),
        }
    }

    fn with_ref(mut self, key: &'static str, to: LogicalId) -> Self {
        self.refs.insert(key, to);
        self
    }

    /// 採番済みの論理 ID を当てて、実際のリソースにする。
    /// `created` は同じ操作で先に採番したもの（[`Self::pending_refs`] の添字で引く）。
    pub fn realize(&self, created: &[LogicalId]) -> IaCResource {
        let mut bag = PropertyBag::new();
        for (k, to) in &self.refs {
            bag.insert((*k).to_string(), reference(to));
        }
        for (k, at) in &self.pending_refs {
            // 添字は `plan` が作ったので必ず在るが、落とさない（正本を書く途中の panic は中途半端に残る）
            if let Some(to) = created.get(*at) {
                bag.insert((*k).to_string(), reference(to));
            }
        }
        for (k, v) in &self.literals {
            bag.insert((*k).to_string(), CfnValue::Str(v.clone()));
        }
        IaCResource {
            cfn_type: self.cfn_type.to_string(),
            properties: (!bag.is_empty()).then_some(bag),
            depends_on: Default::default(),
            other_attributes: Default::default(),
        }
    }
}

/// その操作で何が起きるか（純関数の答え）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// 作られるもの（この順に採番する）
    pub creates: Vec<NewResource>,
    /// 消されるもの。指名した1件だけ（docs/37 §2.3）
    pub deletes: Vec<LogicalId>,
    /// 消すものを指している参照。いまの [`plan`] は埋めない——指されているものは
    /// [`OpError::StillReferenced`] で断る
    pub dangling: Vec<LogicalId>,
    /// 止めないが言うこと（docs/37 §2.2）。
    pub warnings: Vec<String>,
}

/// 操作を断る理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// 指した論理IDが正本に無い
    NotInDocument { which: LogicalId },
    /// 型が合わない（`vpc` が VPC でない等）
    WrongType {
        which: LogicalId,
        want: &'static str,
        got: String,
    },
    /// 同じ VPC の中でない——実物では作れない構成になる
    DifferentVpc { a: LogicalId, b: LogicalId },
    /// VPC が追えない——どちらの VPC か言えないものは繋がない
    UnknownVpc { which: LogicalId },
    /// この経路で消してよい型ではない（建物・囲いは別の入口）
    NotDeletable { which: LogicalId, got: String },
    /// 宛先が空
    EmptyDestination,
    /// 他から指されているものは消せない（2026-08-12 決定）。
    ///
    /// 宙に浮いた参照を作らず、掃除もしない代わりに「先に参照元を消してください」と言う。
    /// 参照元も同じ操作で消せるので行き止まりにはならない。
    StillReferenced {
        which: LogicalId,
        by: Vec<LogicalId>,
    },
    /// その VPC には既に IGW が付いている（2026-08-12 決定）。
    /// 実 AWS では VPC に付けられる IGW は1つで、2つ目は作成に失敗する。作らせてから失敗させない。
    GatewayAlreadyAttached { vpc: LogicalId, gateway: LogicalId },
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInDocument { which } => {
                write!(f, "{} がテンプレートにありません", which.as_str())
            }
            Self::WrongType { which, want, got } => write!(
                f,
                "{} は {got} なので、{want} として使えません",
                which.as_str()
            ),
            Self::DifferentVpc { a, b } => write!(
                f,
                "{} と {} は別の VPC にあります（同じ VPC の中でしか繋げません）",
                a.as_str(),
                b.as_str()
            ),
            Self::UnknownVpc { which } => write!(
                f,
                "{} がどの VPC にあるか、テンプレートから決められません",
                which.as_str()
            ),
            Self::NotDeletable { which, got } => write!(
                f,
                "{} は {got} です。ここから消せるのはネットワーク部品だけです",
                which.as_str()
            ),
            Self::EmptyDestination => write!(f, "宛先を入れてください"),
            Self::StillReferenced { which, by } => write!(
                f,
                "{} は {} から参照されています。先にそちらを消してください",
                which.as_str(),
                by.iter().map(|i| i.as_str()).collect::<Vec<_>>().join(", ")
            ),
            Self::GatewayAlreadyAttached { vpc, gateway } => write!(
                f,
                "{} には既に {} が付いています（VPC に付けられる Internet Gateway は1つです）",
                vpc.as_str(),
                gateway.as_str()
            ),
        }
    }
}

impl std::error::Error for OpError {}

const VPC: &str = "AWS::EC2::VPC";
const SUBNET: &str = "AWS::EC2::Subnet";
const ROUTE_TABLE: &str = "AWS::EC2::RouteTable";
const ROUTE: &str = "AWS::EC2::Route";
const ASSOCIATION: &str = "AWS::EC2::SubnetRouteTableAssociation";
const IGW: &str = "AWS::EC2::InternetGateway";
const ATTACHMENT: &str = "AWS::EC2::VPCGatewayAttachment";

/// 操作を検証して、何が書かれるかを返す（純関数・docs/37 §4.1）。
/// 正本は触らない——返り値を捨てれば何も起きなかったことになる。
pub fn plan(props: &IaCProperties, op: &NetworkOp) -> Result<Plan, OpError> {
    match op {
        NetworkOp::CreateRouteTable { vpc } => {
            expect_type(props, vpc, VPC)?;
            Ok(Plan {
                creates: vec![NewResource::of(ROUTE_TABLE).with_ref("VpcId", vpc.clone())],
                ..Default::default()
            })
        }
        NetworkOp::AddRoute {
            table,
            destination,
            gateway,
        } => {
            expect_type(props, table, ROUTE_TABLE)?;
            expect_type(props, gateway, IGW)?;
            if destination.trim().is_empty() {
                return Err(OpError::EmptyDestination);
            }
            // 別 VPC の IGW へ向けたルートは実物では作れない（docs/28 §4.2.3）
            same_vpc(props, table, gateway)?;
            let mut route = NewResource::of(ROUTE)
                .with_ref("RouteTableId", table.clone())
                .with_ref("GatewayId", gateway.clone());
            route
                .literals
                .insert("DestinationCidrBlock", destination.trim().to_string());
            Ok(Plan {
                creates: vec![route],
                ..Default::default()
            })
        }
        NetworkOp::Associate { subnet, table } => {
            expect_type(props, subnet, SUBNET)?;
            expect_type(props, table, ROUTE_TABLE)?;
            same_vpc(props, subnet, table)?;
            // 2本目は止めないが言う（docs/37 §2.2）——実 AWS の明示関連は Subnet につき1本で、
            // 2本目はデプロイで失敗する。黙って作ると、壊れる理由をこちらが隠したことになる
            let mut warnings = Vec::new();
            let already = existing_associations(props, subnet);
            if !already.is_empty() {
                warnings.push(format!(
                    "{} には既に関連付けがあります（{}）。\
                     実際の AWS では Subnet ごとに1本までなので、このままでは作成に失敗します",
                    subnet.as_str(),
                    already
                        .iter()
                        .map(|i| i.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            Ok(Plan {
                creates: vec![
                    NewResource::of(ASSOCIATION)
                        .with_ref("SubnetId", subnet.clone())
                        .with_ref("RouteTableId", table.clone()),
                ],
                warnings,
                ..Default::default()
            })
        }
        NetworkOp::AttachInternetGateway { vpc } => {
            expect_type(props, vpc, VPC)?;
            // 既に付いている VPC には作らせない（2026-08-12 決定。理由は `GatewayAlreadyAttached`）。
            // 2本目の Association（警告だけ）と扱いが違うのは、こちらは構成として書けても
            // 実物の制約そのものに反するから
            if let Some(already) = attached_gateway(props, vpc) {
                return Err(OpError::GatewayAlreadyAttached {
                    vpc: vpc.clone(),
                    gateway: already,
                });
            }
            // 作成は一組（docs/37 §2.4）——IGW は `VpcId` を持たないので、単独ではどの VPC の物か
            // 言えない（docs/35 §1）
            let mut attach = NewResource::of(ATTACHMENT).with_ref("VpcId", vpc.clone());
            attach.pending_refs.insert("InternetGatewayId", 0);
            Ok(Plan {
                creates: vec![NewResource::of(IGW), attach],
                ..Default::default()
            })
        }
        NetworkOp::Delete { id } => {
            let res = props
                .get(id)
                .ok_or_else(|| OpError::NotInDocument { which: id.clone() })?;
            // 建物や囲いはこの経路で消させない（入口が2つになると片方だけ規則が変わる）
            if !crate::enclosure::is_network_part(&res.cfn_type) {
                return Err(OpError::NotDeletable {
                    which: id.clone(),
                    got: res.cfn_type.clone(),
                });
            }
            // 指されているなら消さない（2026-08-12 決定・docs/37 §2.3 を改めた）。
            // 「消したら壊れる」を押す前に言う。参照元から順に消せば必ず消せる
            let by = pointing_at(props, id);
            if !by.is_empty() {
                return Err(OpError::StillReferenced {
                    which: id.clone(),
                    by,
                });
            }
            Ok(Plan {
                deletes: vec![id.clone()],
                ..Default::default()
            })
        }
    }
}

/// 正本に在って、型が合っていること。
fn expect_type(props: &IaCProperties, id: &LogicalId, want: &'static str) -> Result<(), OpError> {
    let res = props
        .get(id)
        .ok_or_else(|| OpError::NotInDocument { which: id.clone() })?;
    if res.cfn_type != want {
        return Err(OpError::WrongType {
            which: id.clone(),
            want,
            got: res.cfn_type.clone(),
        });
    }
    Ok(())
}

/// 同じ VPC の中か。判定は [`crate::vpc_reach::vpc_of`] の1本——ここに別の辿り方を書くと、
/// 画面の「属する VPC」と操作の可否が食い違う。
fn same_vpc(props: &IaCProperties, a: &LogicalId, b: &LogicalId) -> Result<(), OpError> {
    let va = vpc_containing(props, a).ok_or_else(|| OpError::UnknownVpc { which: a.clone() })?;
    let vb = vpc_containing(props, b).ok_or_else(|| OpError::UnknownVpc { which: b.clone() })?;
    if va != vb {
        return Err(OpError::DifferentVpc {
            a: a.clone(),
            b: b.clone(),
        });
    }
    Ok(())
}

/// どの VPC のものか（純関数）。
///
/// `InternetGateway` だけ別の辿り方が要る——`VpcId` を持たず、結び付きは
/// `VPCGatewayAttachment` が持つ（docs/35 §1）。その規則は `vpc_reach::attached_vpc` の1本を読む。
fn vpc_containing(props: &IaCProperties, id: &LogicalId) -> Option<LogicalId> {
    if props.get(id).is_some_and(|r| r.cfn_type == IGW) {
        return crate::vpc_reach::attached_vpc(props, id);
    }
    crate::vpc_reach::vpc_of(props, id).ok()
}

/// その VPC に既に付いている IGW（`VPCGatewayAttachment` を辿る）。
fn attached_gateway(props: &IaCProperties, vpc: &LogicalId) -> Option<LogicalId> {
    let refs = crate::relation::derive_references(props);
    // その VPC を指す Attachment
    let attachments: Vec<LogicalId> = refs
        .iter()
        .filter(|r| r.property_path == "VpcId")
        .filter(|r| r.to == crate::relation::ReferenceTarget::Resource(vpc.clone()))
        .filter(|r| {
            props
                .get(&r.from_logical_id)
                .is_some_and(|res| res.cfn_type == ATTACHMENT)
        })
        .map(|r| r.from_logical_id.clone())
        .collect();
    // その Attachment が指す IGW
    refs.iter()
        .filter(|r| r.property_path == "InternetGatewayId")
        .filter(|r| attachments.contains(&r.from_logical_id))
        .find_map(|r| match &r.to {
            crate::relation::ReferenceTarget::Resource(to) => Some(to.clone()),
            _ => None,
        })
}

/// その Subnet を指している `SubnetRouteTableAssociation`。
fn existing_associations(props: &IaCProperties, subnet: &LogicalId) -> Vec<LogicalId> {
    crate::relation::derive_references(props)
        .into_iter()
        .filter(|r| r.property_path == "SubnetId")
        .filter(|r| r.to == crate::relation::ReferenceTarget::Resource(subnet.clone()))
        .filter(|r| {
            props
                .get(&r.from_logical_id)
                .is_some_and(|res| res.cfn_type == ASSOCIATION)
        })
        .map(|r| r.from_logical_id)
        .collect()
}

/// それを指しているリソース（消したときに宙に浮くもの）。
fn pointing_at(props: &IaCProperties, id: &LogicalId) -> Vec<LogicalId> {
    let mut out: Vec<LogicalId> = crate::relation::derive_references(props)
        .into_iter()
        .filter(|r| r.to == crate::relation::ReferenceTarget::Resource(id.clone()))
        .map(|r| r.from_logical_id)
        .filter(|from| from != id)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn reference(to: &LogicalId) -> CfnValue {
    // 生の文字列にしない——`Ref` でないと囲いの親子も到達も辿れない
    CfnValue::reference(to.as_str()).expect("正本に在る論理IDなので Ref にできる")
}
