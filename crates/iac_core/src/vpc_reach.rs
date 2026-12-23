//! VPC の境界を越えられるか（docs/28 §4.3・段5）。
//!
//! 見るのは正本の `VpcId` 関係だけ。矩形・座標・いま映している地面は入力にしない
//! ——入れると、開いていた地面によって結果が変わる（§2.1.2 と同じ規律）。
//! `NodeId` も盤面の型も知らず、UI 側の配線判定がこの答えを足して使う。
//!
//! # 診断用の判定であって、操作の可否ではない（2026-08-08 固定）
//!
//! | | 役割 | 分からないとき |
//! |---|---|---|
//! | `iac_core::vpc_reach`（ここ） | 診断——正本から言えることを言う | 拒否して理由を返す |
//! | `play::input::wiring::vpc_allows_link` | 操作ポリシー——繋がせるか | `DifferentVpc` のときだけ拒否 |
//!
//! 同じにしない——診断を操作へ流すと正本を持たない建物（サンドボックスで置いただけ）が繋げなくなり、
//! 操作の甘さを診断へ持ち込むと言えるはずのことを言わなくなる。
//!
//! 診断では、VPC が分からない・参照が追えないときは保守的に拒否し理由を返す——「分からないから通す」
//! にすると、実物では繋がらない構成が画面では繋がる（北極星③）。
//!
//! # 既存の制約を置き換えない
//!
//! 判定は足し算で、リージョンの制約（`wiring::regions_allow_link`）を迂回しない
//! （同じ VPC でも別リージョンなら繋がらない）。呼び側が両方を通すこと。
//!
//! v1 では Security Group・ポート・配線の CFn への反映は扱わない（docs/28 §4.3）。
//! 「同じ VPC なら通る」は SG を見ていないので、実物より甘い。

use std::collections::BTreeMap;

/// 「どこへでも」の宛先（`Route.DestinationCidrBlock`）。
///
/// これ単体では何も言えない——行き先が IGW なら外へ出られる（public subnet）が、NAT なら
/// 外からは入れない（private の外向き）。`0.0.0.0/0` だけで判定すると private を public と
/// 読み違える（docs/35 §6.2）。IPv6（`::/0`）は v1 では見ない（盤面に IP の概念が無い）。
pub const ANYWHERE_IPV4: &str = "0.0.0.0/0";

use crate::IaCProperties;
use crate::cfn::LogicalId;
use crate::relation::{ReferenceTarget, derive_references};

/// 繋げない理由（画面に字で出す）。
///
/// 真偽値で返さない——「別の VPC」「VPC が分からない」「参照が追えない」はまったく違うのに、
/// 画面に同じ一言しか出せなくなる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReachable {
    /// 別々の VPC に居る。
    DifferentVpc {
        from: LogicalId,
        to: LogicalId,
        from_vpc: LogicalId,
        to_vpc: LogicalId,
    },
    /// どの VPC に居るか正本から決められない（`VpcId` も `SubnetId` も無い）。
    UnknownVpc { which: LogicalId },
    /// `VpcId` / `SubnetId` は在るが、参照の先が正本に無い
    /// （別スタック・パラメータ・`Fn::ImportValue`）。
    UnresolvedReference { which: LogicalId, property: String },
    /// 複数の VPC に辿り着いた（配列で別々の VPC の Subnet を並べている等）。
    /// どれか1つを選ばない——選ぶと、実物と違う VPC に居ることにされる。
    AmbiguousVpc { which: LogicalId },
}

impl NotReachable {
    /// 画面に出す一言。「繋げません」で終わらせず、理由を言う。
    pub fn message(&self) -> String {
        match self {
            Self::DifferentVpc {
                from_vpc, to_vpc, ..
            } => format!(
                "別々の VPC に居るので繋げません（{} と {}）",
                from_vpc.as_str(),
                to_vpc.as_str()
            ),
            Self::UnknownVpc { which } => format!(
                "{} がどの VPC に居るかテンプレートから決められません",
                which.as_str()
            ),
            Self::UnresolvedReference { which, property } => format!(
                "{} の {property} が指す先がテンプレートに無いので、VPC を追えません",
                which.as_str()
            ),
            Self::AmbiguousVpc { which } => format!(
                "{} が複数の VPC に辿り着くので、どこに居るか決められません",
                which.as_str()
            ),
        }
    }
}

/// このリソースが居る VPC（純関数）。追い方は2段で、1段目を先に見る:
///
/// 1. 自分が `VpcId` を持つ（Subnet・RouteTable・SecurityGroup など）→ その先（それが答え）
/// 2. Subnet らしき参照を持つ → その Subnet の `VpcId` の先
///
/// 型名で分岐せず、プロパティの形から追う（型名を並べると、足し忘れが黙って「VPC 不明」になる）。
/// 2段目の書き方は `SubnetId`・`Subnets[0]`・`VpcConfig.SubnetIds[0]`・`DBSubnetGroupName` →
/// `SubnetIds[0]` と形も深さもばらばらで、単一の `SubnetId` だけを見ると ALB も Lambda も RDS も
/// 「VPC 不明」になる。
///
/// §4.2.1「移せるのは単一の `SubnetId` だけ」とは矛盾しない——移すには書き戻す先が1つに
/// 決まる必要があるが、居場所を読むだけなら、複数の Subnet が同じ VPC なら答えは1つ。
/// 辿り着いた VPC が食い違ったら選ばない（`AmbiguousVpc`）。
pub fn vpc_of(props: &IaCProperties, id: &LogicalId) -> Result<LogicalId, NotReachable> {
    let refs = derive_references(props);
    resolve(&refs, props, id, &mut Vec::new())
}

/// その InternetGateway が付いている VPC（純関数・docs/37 段1）。
///
/// [`vpc_of`] では追えない——`InternetGateway` は `VpcId` を持たず、結び付きは
/// `VPCGatewayAttachment` が持つ。参照は Attachment → IGW の向きなので、指す向きにしか
/// 進まない `vpc_of` では辿り着けない（docs/35 §1）。
/// 1つに決まらなければ `None`（複数の Attachment が別々の VPC を指していても選ばない）。
pub(crate) fn attached_vpc(props: &IaCProperties, gateway: &LogicalId) -> Option<LogicalId> {
    let refs = derive_references(props);
    // その IGW を指している `VPCGatewayAttachment` を集める
    let attachments: Vec<LogicalId> = refs
        .iter()
        .filter(|r| r.property_path == "InternetGatewayId")
        .filter(|r| r.to == ReferenceTarget::Resource(gateway.clone()))
        .filter(|r| {
            props
                .get(&r.from_logical_id)
                .is_some_and(|res| res.cfn_type == "AWS::EC2::VPCGatewayAttachment")
        })
        .map(|r| r.from_logical_id.clone())
        .collect();
    let mut vpcs: Vec<LogicalId> = attachments
        .iter()
        .filter_map(|a| vpc_of(props, a).ok())
        .collect();
    vpcs.sort();
    vpcs.dedup();
    // 1つに決まるときだけ答える
    match vpcs.len() {
        1 => vpcs.pop(),
        _ => None,
    }
}

/// VPC ごとの「直下の中身」を1度に引く（純関数・docs/28 §4.8）。
///
/// Subnet に属さないが VPC には居るもの（ALB の `Subnets` 配列、Lambda の `VpcConfig.SubnetIds`
/// など）を集める。単一の `SubnetId` を持つものは [`crate::enclosure::subnet_members`] が持ち、
/// 囲いそのもの（VPC / Subnet）は数えない。
///
/// 1つずつ [`vpc_of`] を呼ぶと参照を導き直して O(n²) になるので、1度で引く。並びは `LogicalId` 順。
pub fn vpc_members(props: &IaCProperties) -> BTreeMap<LogicalId, Vec<LogicalId>> {
    let refs = derive_references(props);
    let mut out: BTreeMap<LogicalId, Vec<LogicalId>> = BTreeMap::new();
    for (id, res) in props.iter() {
        // 囲いそのものは中身ではない
        if matches!(res.cfn_type.as_str(), "AWS::EC2::VPC" | "AWS::EC2::Subnet") {
            continue;
        }
        // 盤面に描かれないもの（RouteTable・IGW・SG）は中身ではない——数えると VPC の枠が
        // どこにも出なくなる（理由は `enclosure::is_undrawn`・docs/35 §6.3）
        if crate::enclosure::is_undrawn(&res.cfn_type) {
            continue;
        }
        // 単一の `SubnetId` を持つものは Subnet 側が持つ（両方に入れると2つの囲いに数えられる）
        if crate::enclosure::subnet_of(props, id).is_some() {
            continue;
        }
        if let Ok(vpc) = resolve(&refs, props, id, &mut Vec::new()) {
            out.entry(vpc).or_default().push(id.clone());
        }
    }
    for v in out.values_mut() {
        v.sort();
    }
    out
}

/// VPC を決めようとして決められなかったもの（純関数・docs/28 §4.9）。
///
/// 「VPC に属さない」と「VPC が追えない」は別物。素の Lambda・S3・SNS は属さないのが正常で、
/// 報せると正常な構成に警告が出続けて本物の欠落が埋もれる。報せるのは「VPC 関連の書き方が
/// あるのに解決できない」ものだけ:
///
/// | 例 | 報せるか |
/// |---|---|
/// | 素の Lambda・S3（`SubnetId` も `VpcId` も無い） | 報せない（属さないのが正常） |
/// | 参照の先が正本に無い（`UnresolvedReference`） | 報せる |
/// | 複数の VPC へ辿り着く（`AmbiguousVpc`） | 報せる |
/// | Subnet は在るが `VpcId` が書かれていない（`UnknownVpc`） | 報せる（テンプレートが不完全） |
///
/// ⚠️ 理由の種類で絞らない——`UnknownVpc` を除くと、書いてあるのに追えない Subnet が黙って消える。
/// 絞りは「書いてあるか」の1本だけ。
pub fn unresolved(props: &IaCProperties) -> Vec<(LogicalId, NotReachable)> {
    let refs = derive_references(props);
    let mut out = Vec::new();
    for (id, res) in props.iter() {
        // 囲いそのものは対象外（VPC は自分が答え、Subnet は親を持つ）
        if res.cfn_type == "AWS::EC2::VPC" {
            continue;
        }
        // VPC 関連の書き方が1つも無いなら診断しない
        let has_hint = refs.iter().any(|r| {
            r.from_logical_id == *id
                && (r.property_path == "VpcId" || looks_like_subnet(&r.property_path))
        });
        if !has_hint {
            continue;
        }
        // 理由の種類で絞らない
        if let Err(e) = resolve(&refs, props, id, &mut Vec::new()) {
            out.push((id.clone(), e));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 参照を辿って VPC を1つに決める（深さ優先）。
///
/// いま辿っている道を持って回り、同じ ID を二度辿らない——相互参照のあるテンプレートで無限に潜らない。
fn resolve(
    refs: &[crate::relation::ResourceReference],
    props: &IaCProperties,
    id: &LogicalId,
    path: &mut Vec<LogicalId>,
) -> Result<LogicalId, NotReachable> {
    if path.contains(id) {
        return Err(NotReachable::UnknownVpc { which: id.clone() });
    }
    // 自分が VPC そのものなら、それが答え
    if props.get(id).is_some_and(|r| r.cfn_type == "AWS::EC2::VPC") {
        return Ok(id.clone());
    }
    let mine: Vec<&crate::relation::ResourceReference> =
        refs.iter().filter(|r| r.from_logical_id == *id).collect();

    // 1. 自分が `VpcId` を持つ——それが答え（辿らない）
    if let Some(r) = mine.iter().find(|r| r.property_path == "VpcId") {
        return match &r.to {
            ReferenceTarget::Resource(to) => Ok(to.clone()),
            // 追えないものを当てずっぽうで結ばない（§2.1 と同じ規律）
            ReferenceTarget::Unresolved(_) => Err(NotReachable::UnresolvedReference {
                which: id.clone(),
                property: "VpcId".into(),
            }),
        };
    }

    // 2. Subnet らしき参照を辿る（プロパティ名の形で選ぶ）
    path.push(id.clone());
    let mut found: Option<LogicalId> = None;
    let mut ambiguous = false;
    // 辿った先の理由を持ち上げる——握り潰すと「別スタックの Subnet」も「Subnet に `VpcId` が無い」も
    // 一律に「VPC 不明」になり、直しようが無くなる
    let mut why: Option<NotReachable> = None;
    for r in mine.iter().filter(|r| looks_like_subnet(&r.property_path)) {
        match &r.to {
            ReferenceTarget::Resource(to) => match resolve(refs, props, to, path) {
                Ok(vpc) => match &found {
                    None => found = Some(vpc),
                    Some(first) if *first != vpc => ambiguous = true,
                    Some(_) => {}
                },
                Err(e) => why = why.or(Some(e)),
            },
            ReferenceTarget::Unresolved(_) => {
                why = why.or(Some(NotReachable::UnresolvedReference {
                    which: id.clone(),
                    property: r.property_path.clone(),
                }))
            }
        }
    }
    path.pop();

    if ambiguous {
        return Err(NotReachable::AmbiguousVpc { which: id.clone() });
    }
    match found {
        Some(vpc) => Ok(vpc),
        None => Err(why.unwrap_or(NotReachable::UnknownVpc { which: id.clone() })),
    }
}

/// Subnet への所属を表すプロパティらしいか（形で判断）。
///
/// 型名で並べない——`Subnets` / `SubnetIds` / `VpcConfig.SubnetIds` / `DBSubnetGroupName` と
/// 書き方は増える一方で、型ごとの表にすると足し忘れが黙って「VPC 不明」になる。
fn looks_like_subnet(path: &str) -> bool {
    // 添字（`[0]`）を落とし、最後の階層だけ見る
    let last = path.rsplit('.').next().unwrap_or(path);
    let name = last.split('[').next().unwrap_or(last);
    name.contains("Subnet")
}

/// この2つは VPC の境界を越えずに繋がるか（純関数・docs/28 §4.3）。
///
/// これだけで「繋げる」と決めない。リージョンの制約・循環の禁止・カタログの接続規則は別の判定で、
/// 呼び側が全部通す。
pub fn same_vpc(
    props: &IaCProperties,
    from: &LogicalId,
    to: &LogicalId,
) -> Result<(), NotReachable> {
    let from_vpc = vpc_of(props, from)?;
    let to_vpc = vpc_of(props, to)?;
    if from_vpc == to_vpc {
        Ok(())
    } else {
        Err(NotReachable::DifferentVpc {
            from: from.clone(),
            to: to.clone(),
            from_vpc,
            to_vpc,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    /// VPC 2つ・それぞれに Subnet と EC2・どこにも属さない SNS。
    fn doc() -> IaCProperties {
        let mut p = IaCProperties::new();
        for (vpc, subnet, host) in [("VpcA", "SubnetA", "WebA"), ("VpcB", "SubnetB", "WebB")] {
            p.insert(id(vpc), IaCResource::new("AWS::EC2::VPC"))
                .unwrap();
            p.insert(id(subnet), res("AWS::EC2::Subnet", &[("VpcId", vpc)]))
                .unwrap();
            p.insert(id(host), res("AWS::EC2::Instance", &[("SubnetId", subnet)]))
                .unwrap();
        }
        p.insert(id("Topic"), IaCResource::new("AWS::SNS::Topic"))
            .unwrap();
        p
    }

    /// 同じ VPC なら通る。
    #[test]
    fn two_hosts_in_the_same_vpc_can_reach_each_other() {
        let mut p = doc();
        p.insert(
            id("AppA"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubnetA")]),
        )
        .unwrap();
        assert_eq!(same_vpc(&p, &id("WebA"), &id("AppA")), Ok(()));
    }

    /// 別々の VPC なら拒否——理由に両方の VPC 名が出る。
    #[test]
    fn two_hosts_in_different_vpcs_are_refused() {
        let err = same_vpc(&doc(), &id("WebA"), &id("WebB")).unwrap_err();
        let msg = err.message();
        assert!(
            msg.contains("VpcA") && msg.contains("VpcB"),
            "どの VPC どうしか分からない: {msg}"
        );
    }

    /// VPC が分からないものは拒否（保守的）——通すと、実物では繋がらない構成が画面では繋がる。
    #[test]
    fn a_resource_with_no_vpc_is_refused_not_allowed() {
        let err = same_vpc(&doc(), &id("WebA"), &id("Topic")).unwrap_err();
        assert_eq!(err, NotReachable::UnknownVpc { which: id("Topic") });
    }

    /// 追えない参照も拒否——別スタックの Subnet をパラメータで受ける形。
    #[test]
    fn an_unresolved_reference_is_refused() {
        let mut p = doc();
        p.insert(
            id("Orphan"),
            res("AWS::EC2::Instance", &[("SubnetId", "SomeParameter")]),
        )
        .unwrap();
        let err = same_vpc(&p, &id("WebA"), &id("Orphan")).unwrap_err();
        assert_eq!(
            err,
            NotReachable::UnresolvedReference {
                which: id("Orphan"),
                property: "SubnetId".into()
            }
        );
    }

    /// `VpcId` を直接持つものは、それが答え（Subnet を経由しない）。
    #[test]
    fn a_resource_that_names_its_vpc_directly_is_read_that_way() {
        let mut p = doc();
        p.insert(
            id("Sg"),
            res("AWS::EC2::SecurityGroup", &[("VpcId", "VpcB")]),
        )
        .unwrap();
        assert_eq!(vpc_of(&p, &id("Sg")), Ok(id("VpcB")));
    }

    /// Subnet は在るが `VpcId` が書かれていない——不完全なテンプレート。
    #[test]
    fn a_subnet_without_a_vpc_is_reported_as_unknown() {
        let mut p = IaCProperties::new();
        p.insert(id("Lonely"), IaCResource::new("AWS::EC2::Subnet"))
            .unwrap();
        p.insert(
            id("Host"),
            res("AWS::EC2::Instance", &[("SubnetId", "Lonely")]),
        )
        .unwrap();
        assert_eq!(
            vpc_of(&p, &id("Host")),
            Err(NotReachable::UnknownVpc {
                which: id("Lonely")
            })
        );
    }

    /// 向きを変えても同じ答え（拒否の理由の中身は向きで変わる）。
    #[test]
    fn the_verdict_does_not_depend_on_the_direction() {
        let p = doc();
        assert_eq!(
            same_vpc(&p, &id("WebA"), &id("WebB")).is_err(),
            same_vpc(&p, &id("WebB"), &id("WebA")).is_err()
        );
    }

    /// 配列で持つ所属も辿る（単一の `SubnetId` だけだと ALB も Lambda も RDS も「VPC 不明」になる）。
    #[test]
    fn membership_written_as_a_list_is_still_followed() {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        p.insert(id("Sub"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
            .unwrap();
        // ALB: `Subnets`（配列）
        let mut lb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".into(),
            CfnValue::List(vec![CfnValue::reference("Sub").unwrap()]),
        );
        lb.properties = Some(bag);
        p.insert(id("Lb"), lb).unwrap();
        assert_eq!(
            vpc_of(&p, &id("Lb")),
            Ok(id("Vpc")),
            "配列の所属を辿れていない"
        );
    }

    /// 複数の VPC に辿り着いたら選ばない——選ぶと実物と違う VPC にされる。
    #[test]
    fn a_resource_reaching_two_vpcs_is_not_assigned_to_one() {
        let mut p = IaCProperties::new();
        for (vpc, sub) in [("VpcA", "SubA"), ("VpcB", "SubB")] {
            p.insert(id(vpc), IaCResource::new("AWS::EC2::VPC"))
                .unwrap();
            p.insert(id(sub), res("AWS::EC2::Subnet", &[("VpcId", vpc)]))
                .unwrap();
        }
        let mut lb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".into(),
            CfnValue::List(vec![
                CfnValue::reference("SubA").unwrap(),
                CfnValue::reference("SubB").unwrap(),
            ]),
        );
        lb.properties = Some(bag);
        p.insert(id("Lb"), lb).unwrap();
        assert_eq!(
            vpc_of(&p, &id("Lb")),
            Err(NotReachable::AmbiguousVpc { which: id("Lb") })
        );
    }

    /// 相互参照で無限に潜らない。
    #[test]
    fn a_reference_loop_does_not_hang() {
        let mut p = IaCProperties::new();
        p.insert(id("SubA"), res("AWS::EC2::Subnet", &[("SubnetId", "SubB")]))
            .unwrap();
        p.insert(id("SubB"), res("AWS::EC2::Subnet", &[("SubnetId", "SubA")]))
            .unwrap();
        assert!(vpc_of(&p, &id("SubA")).is_err());
    }

    /// 複数の Subnet を辿っても、行き先が同じ VPC なら1つに決まる（§4.3）。
    /// 「配列で持つ＝不明」だと、AZ を分けた普通の ALB が全部不明になる。
    #[test]
    fn many_subnets_of_one_vpc_still_resolve_to_that_one_vpc() {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        for sub in ["SubA", "SubB", "SubC"] {
            p.insert(id(sub), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        let mut lb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".into(),
            CfnValue::List(
                ["SubA", "SubB", "SubC"]
                    .iter()
                    .map(|s| CfnValue::reference(s).unwrap())
                    .collect(),
            ),
        );
        lb.properties = Some(bag);
        p.insert(id("Lb"), lb).unwrap();
        assert_eq!(
            vpc_of(&p, &id("Lb")),
            Ok(id("Vpc")),
            "同じ VPC の Subnet を3つ並べただけで曖昧扱いになっている"
        );
    }

    /// VPC に属さないのが正常なものは報せない（§4.9）。
    #[test]
    fn a_resource_that_never_touches_a_vpc_is_not_reported() {
        let mut p = doc();
        p.insert(id("Bucket"), IaCResource::new("AWS::S3::Bucket"))
            .unwrap();
        p.insert(id("Plain"), IaCResource::new("AWS::Lambda::Function"))
            .unwrap();
        let got = unresolved(&p);
        for (which, _) in &got {
            assert!(
                *which != id("Bucket") && *which != id("Plain"),
                "VPC に属さないのが正常なものを報せている: {which:?}"
            );
        }
    }

    /// 書いてあるのに追えないものは報せる（§4.9）。
    #[test]
    fn a_resource_that_points_somewhere_unreachable_is_reported() {
        let mut p = doc();
        p.insert(
            id("Orphan"),
            res("AWS::EC2::Instance", &[("SubnetId", "SomeParameter")]),
        )
        .unwrap();
        let got = unresolved(&p);
        assert!(
            got.iter().any(|(which, why)| *which == id("Orphan")
                && matches!(why, NotReachable::UnresolvedReference { .. })),
            "追えない参照を報せていない: {got:?}"
        );
    }

    /// 複数の VPC へ辿り着くものも報せる（どれか1つを選ばない）。
    #[test]
    fn a_resource_reaching_two_vpcs_is_reported() {
        let mut p = doc();
        let mut lb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".into(),
            CfnValue::List(vec![
                CfnValue::reference("SubnetA").unwrap(),
                CfnValue::reference("SubnetB").unwrap(),
            ]),
        );
        lb.properties = Some(bag);
        p.insert(id("Lb"), lb).unwrap();
        assert!(
            unresolved(&p).iter().any(|(which, why)| *which == id("Lb")
                && matches!(why, NotReachable::AmbiguousVpc { .. })),
            "複数の VPC に辿り着くものを報せていない"
        );
    }

    /// 同じ正本からは同じ並び——毎回導出するので、順が揺れると画面が踊る。
    #[test]
    fn the_report_order_is_stable() {
        let p = doc();
        assert_eq!(unresolved(&p), unresolved(&p));
    }

    /// Subnet は在るが `VpcId` が書かれていないものも報せる——理由の種類で絞ると、ここが黙って消える。
    #[test]
    fn a_subnet_without_a_vpc_is_reported_too() {
        let mut p = IaCProperties::new();
        p.insert(id("Lonely"), IaCResource::new("AWS::EC2::Subnet"))
            .unwrap();
        p.insert(
            id("Host"),
            res("AWS::EC2::Instance", &[("SubnetId", "Lonely")]),
        )
        .unwrap();
        let got = unresolved(&p);
        assert!(
            got.iter().any(|(which, _)| *which == id("Host")),
            "VpcId の無い Subnet を指す建物が報せられていない: {got:?}"
        );
    }
}
