//! 選んだ建物から読むネットワーク（docs/34 段3）。
//!
//! - 選択のモデルを広げない。「囲いを選べるようにして配下を出す」案（docs/34 §3 の A）は
//!   採らなかった——`SelectedNode(Option<NodeId>)` の読み手の大半が「囲いなら何もしない」
//!   枝を持つことになる。代わりに選んだ建物の文脈で読ませる（案 C'）。
//! - 2つの節を混ぜない。「属するネットワーク」は建物 → Subnet → VPC に属する
//!   `RouteTable` / `InternetGateway`、「Security Groups」はその建物自身が参照するものだけ
//!   ——混ぜると「付いている SG」と「同じ VPC に在るだけの SG」が区別できない。
//! - 出すのは名前と種類だけ。中身は既存のプロパティ編集で見る（docs/34 §2.1）。

use iac_core::IaCProperties;
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::vpc_reach::ANYWHERE_IPV4;

/// 画面に出す1行。名前と種類だけ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPart {
    pub logical_id: LogicalId,
    /// `AWS::EC2::RouteTable` の `RouteTable` の部分
    pub kind: String,
}

/// その Subnet から外へ出られるか（docs/35 §6.2）。
///
/// 「経路が無い」と「Subnet が分からない」は別物で、後者を `なし` と書くと嘘になる。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Outbound {
    /// 属する Subnet が追えない——何も言わない
    #[default]
    Unknown,
    /// Subnet は分かるが、`0.0.0.0/0` → IGW の経路が無い
    No,
    /// 外へ出られる。経由する IGW を持つ
    Yes(LogicalId),
}

/// どの VPC に属しているか（docs/36 §3.2）。
///
/// 「属していない」と「追えない」を混ぜない——VPC の外に置いた EC2 は属していないのが
/// 正常で、「追跡に失敗した」と読ませない（docs/28 §4.9）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Belonging {
    /// この VPC に属している
    In(LogicalId),
    /// どこにも属していない（`SubnetId` も `VpcId` も無い）。S3・CloudFront・素の Lambda・
    /// VPC の外へ置いた EC2 はこれが正常。
    #[default]
    Nowhere,
    /// 属しているはずだが追えない（参照の先が正本に無い・複数の VPC に届く）。
    /// テンプレートが不完全という報せ。
    Unreadable(String),
}

/// 選んだ建物から読めるネットワーク（docs/34 段3）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkView {
    /// 属している VPC。「属していない」と「追えない」を分ける（docs/36 §3.2）
    pub vpc: Belonging,
    /// 名前ではなく経路で決めた「外向き」（docs/35 §6.2）
    pub outbound: Outbound,
    /// 属している Subnet。「この Subnet をこの RouteTable に関連付ける」操作の主語（docs/37 §4.4）
    pub subnet: Option<LogicalId>,
    /// 盤面が答えられない指定先（docs/62）。複数の Subnet を指す型（Fargate・Lambda・RDS）は
    /// VPC 直下に描かれ、盤面から指定先が分からないので字で出す。空なら出さない。
    ///
    /// [`subnet`](Self::subnet) と分けてある——あちらは操作の主語で、1つを代表に選ぶと
    /// 選ばなかったほうへ黙って操作が当たる。
    pub across_subnets: Vec<LogicalId>,
    /// その VPC に属するネットワーク部品（`RouteTable` / `InternetGateway` …）
    pub parts: Vec<NetworkPart>,
    /// その建物自身が参照する Security Group だけ
    pub security_groups: Vec<NetworkPart>,
}

impl NetworkView {
    /// 空を隠さない——「無い」と「追えない」を字で分けるために使う。
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.security_groups.is_empty()
    }
}

/// VPC に属するネットワーク部品として出す型（docs/28 §2.3 の表）。
///
/// 囲い（VPC / Subnet）と NAT は入れない——枠・建物としてもう画面に在る。
///
/// 一覧は `iac_core` の1本を読む——囲いの中身を数える側（`enclosure::subnet_members` /
/// `vpc_reach::vpc_members`）と別々に持つと、片方だけ増えて枠が消える（docs/35 §6.3）。
use iac_core::enclosure::NETWORK_PARTS as VPC_PARTS;

/// 選んだ建物のネットワークを読む（純関数）。
///
/// 所属は正本から辿る（`vpc_reach::vpc_of`）。矩形からは決めない（docs/28 §2.1.2）。
/// VPC が追えなければ部品も出さない（誤った所有関係になる）。
pub fn network_of(props: &IaCProperties, building: &LogicalId) -> NetworkView {
    let vpc = belonging_of(props, building);
    let parts = match &vpc {
        Belonging::In(vpc) => parts_of_vpc(props, vpc),
        Belonging::Nowhere | Belonging::Unreadable(_) => Vec::new(),
    };
    let subnet = iac_core::enclosure::subnet_of(props, building);
    // 描き方を決めているのと同じ `subnet_membership` を読む——別に導くと、
    // 描き方を変えた日に「枠にも居ないし字にも出ない」建物が生まれる。
    let across_subnets = match iac_core::enclosure::subnet_membership(props, building) {
        iac_core::enclosure::SubnetMembership::Multi(ids) => ids,
        // 枠が答えているので、字では繰り返さない
        iac_core::enclosure::SubnetMembership::Single(_)
        | iac_core::enclosure::SubnetMembership::None => Vec::new(),
    };
    NetworkView {
        vpc,
        outbound: match &subnet {
            Some(subnet) => outbound_of(props, subnet),
            None => Outbound::Unknown,
        },
        subnet,
        across_subnets,
        parts,
        security_groups: security_groups_of(props, building),
    }
}

/// どの VPC に属しているか（純関数・docs/36 §3.2）。
///
/// `UnknownVpc { which }`（`VpcId` も `SubnetId` も無い）の `which` で分ける——
/// 選んだ建物そのものなら属していない（正常）、辿った先の別のリソースなら途中で切れた。
fn belonging_of(props: &IaCProperties, building: &LogicalId) -> Belonging {
    use iac_core::vpc_reach::NotReachable;
    match iac_core::vpc_reach::vpc_of(props, building) {
        Ok(vpc) => Belonging::In(vpc),
        // 書かれていないだけ——S3 も、VPC の外へ置いた EC2 もここ
        Err(NotReachable::UnknownVpc { which }) if which == *building => Belonging::Nowhere,
        Err(why) => Belonging::Unreadable(why.message()),
    }
}

/// その Subnet から外へ出られるか（純関数・docs/35 §6.2）。
///
/// 名前で判定しない——実 AWS で public/private を決めるのは経路だけである。
///
/// 4つ全部が揃ったときだけ [`Outbound::Yes`]:
///
/// 1. `SubnetRouteTableAssociation` がその Subnet を指している
/// 2. その `RouteTableId` の RouteTable を指す `Route` がある
/// 3. その `Route` の `DestinationCidrBlock` が [`ANYWHERE_IPV4`]
/// 4. その `GatewayId` が指す先の型が `InternetGateway`
///
/// 4 を省くと、NAT を指していても「外向き」と出る（NAT は外から入れない）。
///
/// 関連付けが無ければ [`Outbound::No`]。実 AWS では VPC の main route table に付くが、
/// 正本に現れない暗黙物なので「書かれていない」を「無い」として読む（docs/35 §7）。
pub fn outbound_of(props: &IaCProperties, subnet: &LogicalId) -> Outbound {
    let refs = iac_core::derive_references(props);
    let is_type = |id: &LogicalId, ty: &str| props.get(id).is_some_and(|r| r.cfn_type == ty);
    // ① その Subnet を指している Association → ② その RouteTable
    let tables: Vec<LogicalId> = refs
        .iter()
        .filter(|r| r.property_path == "SubnetId")
        .filter(|r| r.to == iac_core::ReferenceTarget::Resource(subnet.clone()))
        .filter(|r| is_type(&r.from_logical_id, "AWS::EC2::SubnetRouteTableAssociation"))
        .flat_map(|assoc| {
            refs.iter()
                .filter(|r| r.from_logical_id == assoc.from_logical_id)
                .filter(|r| r.property_path == "RouteTableId")
                .filter_map(|r| match &r.to {
                    iac_core::ReferenceTarget::Resource(to) => Some(to.clone()),
                    _ => None,
                })
        })
        .collect();
    for table in tables {
        for route in routes_of(&refs, &table, props) {
            // ③ 宛先が「どこへでも」か
            let anywhere = props
                .get(&route)
                .and_then(|r| r.props())
                .and_then(|b| b.get("DestinationCidrBlock"))
                .is_some_and(|v| matches!(v, CfnValue::Str(s) if s == ANYWHERE_IPV4));
            if !anywhere {
                continue;
            }
            // ④ 行き先が IGW か——NAT なら「外向き」ではない
            for r in refs.iter().filter(|r| r.from_logical_id == route) {
                if r.property_path != "GatewayId" {
                    continue;
                }
                let iac_core::ReferenceTarget::Resource(to) = &r.to else {
                    continue;
                };
                if is_type(to, "AWS::EC2::InternetGateway") {
                    return Outbound::Yes(to.clone());
                }
            }
        }
    }
    Outbound::No
}

/// その RouteTable に属する `Route`。
fn routes_of(
    refs: &[iac_core::ResourceReference],
    table: &LogicalId,
    props: &IaCProperties,
) -> Vec<LogicalId> {
    refs.iter()
        .filter(|r| r.property_path == "RouteTableId")
        .filter(|r| r.to == iac_core::ReferenceTarget::Resource(table.clone()))
        .filter(|r| {
            props
                .get(&r.from_logical_id)
                .is_some_and(|res| res.cfn_type == "AWS::EC2::Route")
        })
        .map(|r| r.from_logical_id.clone())
        .collect()
}

/// その VPC に属するネットワーク部品（純関数）。
///
/// `vpc_of` で判定する——`VpcId` を直に読むと、`Route` のように RouteTable 経由でしか
/// 辿れないものを落とす。
///
/// `InternetGateway` は `VpcId` を持たず、`VPCGatewayAttachment` から指される側なので
/// `vpc_of` では落ちる。そこで、その VPC の部品が指す部品もその VPC のものとする。
/// 1ホップだけ——無制限に辿ると「同じ VPC の全資源が出る」（docs/34 段1）が再発する。
fn parts_of_vpc(props: &IaCProperties, vpc: &LogicalId) -> Vec<NetworkPart> {
    let is_part = |id: &LogicalId| {
        props
            .get(id)
            .is_some_and(|r| VPC_PARTS.contains(&r.cfn_type.as_str()))
    };
    // ① VPC まで辿れる部品
    let mut ids: Vec<LogicalId> = props
        .iter()
        .filter(|(id, _)| is_part(id))
        .filter(|(id, _)| iac_core::vpc_reach::vpc_of(props, id).as_ref() == Ok(vpc))
        .map(|(id, _)| id.clone())
        .collect();
    // ② ①が指しているネットワーク部品（`Attachment` → `InternetGateway`）
    for r in iac_core::derive_references(props) {
        if !ids.contains(&r.from_logical_id) {
            continue;
        }
        let iac_core::ReferenceTarget::Resource(to) = r.to else {
            continue;
        };
        if is_part(&to) && !ids.contains(&to) {
            ids.push(to);
        }
    }
    ids.sort();
    ids.into_iter()
        .filter_map(|id| {
            let kind = short_kind(&props.get(&id)?.cfn_type);
            Some(NetworkPart {
                logical_id: id,
                kind,
            })
        })
        .collect()
}

/// その建物自身が参照する Security Group（純関数）。
///
/// VPC 内の全 SG は出さない（「付いている」と「同じ VPC に在る」は違う）。
///
/// プロパティ名を並べず、参照の行き先の型で見る——並べると `SecurityGroupIds` /
/// `VPCSecurityGroups` / `VpcConfig.SecurityGroupIds` … と増え続け、足し忘れが黙って通る
/// （docs/28 §4.2.1）。
fn security_groups_of(props: &IaCProperties, building: &LogicalId) -> Vec<NetworkPart> {
    let mut out: Vec<NetworkPart> = Vec::new();
    for r in iac_core::derive_references(props) {
        if r.from_logical_id != *building {
            continue;
        }
        let iac_core::ReferenceTarget::Resource(to) = r.to else {
            continue;
        };
        let Some(res) = props.get(&to) else { continue };
        if res.cfn_type != "AWS::EC2::SecurityGroup" {
            continue;
        }
        if out.iter().any(|p| p.logical_id == to) {
            continue;
        }
        out.push(NetworkPart {
            logical_id: to,
            kind: short_kind(&res.cfn_type),
        });
    }
    out
}

/// `AWS::EC2::RouteTable` → `RouteTable`。画面に出すのは短い名前。
pub(crate) fn short_kind(cfn_type: &str) -> String {
    cfn_type.rsplit("::").next().unwrap_or(cfn_type).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(s: &str) -> String {
        short_kind(s)
    }

    #[test]
    fn the_kind_is_the_last_segment() {
        assert_eq!(short("AWS::EC2::RouteTable"), "RouteTable");
        assert_eq!(short("AWS::EC2::InternetGateway"), "InternetGateway");
        // 区切りが無くても落ちない
        assert_eq!(short("Weird"), "Weird");
    }

    /// 囲いと NAT は部品に入れない——もう画面に在る。
    #[test]
    fn the_parts_list_excludes_what_is_already_drawn() {
        for already in ["AWS::EC2::VPC", "AWS::EC2::Subnet", "AWS::EC2::NatGateway"] {
            assert!(
                !VPC_PARTS.contains(&already),
                "{already} は既に画面に在るのに部品として二重に出している"
            );
        }
    }
}
