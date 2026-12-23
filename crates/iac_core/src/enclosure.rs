//! 正本から囲いを導く（docs/28 §2.1）。
//!
//! # 向きは常に「正本 → 表示」
//!
//! 矩形の中に居るかどうかで所属を決めない（§2.1.2）。決めると:
//!
//! - 囲いを動かすだけで正本が黙って書き換わる（範囲を広げたら別の建物が入る）
//! - 保存される座標が変わり、未保存の印が点き続ける
//! - `SubnetId` を持たない建物（Lambda の `VpcConfig.SubnetIds` 等）が、矩形に入っただけで
//!   所属したことになる（実物では別のプロパティ）
//!
//! ここが返すのは正本に書いてある関係だけで、座標は一切知らない（矩形は `game_app` が決める）。
//! `NodeId` も持ち込まない——正本の上の関係であって盤面の話ではなく（docs/28 §3.1）、
//! 持ち込むと `plan_import` が純関数でいられなくなる。

use std::collections::BTreeMap;

use crate::IaCProperties;
use crate::cfn::LogicalId;
use crate::relation::{ReferenceTarget, derive_references};

/// 囲いの種類（docs/28 §2.1）。入れ子は VPC ⊃ Subnet の2段だけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EnclosureKind {
    Vpc,
    Subnet,
}

/// 正本に在る囲い1つ。矩形は持たない（形は表示側が決める・§2.1.2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enclosure {
    pub id: LogicalId,
    pub kind: EnclosureKind,
    /// どの VPC の中か（`Subnet` のときだけ）。
    ///
    /// `None` は「VPC が正本に無い」——`VpcId` は必須だが、別スタックの VPC をパラメータで
    /// 受ける等でテンプレートが不完全なこともある。その場合も囲いとしては出す
    /// （消すと「Subnet が在るのに画面に出ない」になる）
    pub parent: Option<LogicalId>,
}

/// `AWS::EC2::VPC` / `AWS::EC2::Subnet` の型名。
const VPC: &str = "AWS::EC2::VPC";
const SUBNET: &str = "AWS::EC2::Subnet";

/// 囲いでも建物でもない型——盤面のどこにも描かれない（docs/35 §6.3）。
///
/// 「中身」に数えてはいけない（理由は [`is_undrawn`]）。
/// `NatGateway` は課金される実体なので入れず、建物として描く（docs/28 §2.3.1）。
/// ここに在るのは関係そのものだけ。
pub const NETWORK_PARTS: [&str; 5] = [
    "AWS::EC2::RouteTable",
    "AWS::EC2::Route",
    "AWS::EC2::SubnetRouteTableAssociation",
    "AWS::EC2::InternetGateway",
    "AWS::EC2::VPCGatewayAttachment",
];

/// [`NETWORK_PARTS`] のいずれかか。
///
/// 囲いの中身に数えるかの判定には使わない（そちらは [`is_undrawn`]）——この一覧は画面の
/// NETWORK 節に出す型でもあり、2つの意味を兼ねさせると片方の都合で他方が壊れる。
pub fn is_network_part(cfn_type: &str) -> bool {
    NETWORK_PARTS.contains(&cfn_type)
}

/// `SecurityGroup` は建物の設定（docs/28 §2.3）。盤面に描かれないが、[`NETWORK_PARTS`] には
/// 入れない——入れると「この建物が属するネットワーク」と「この建物の Security Groups」の
/// 節の分離が壊れる（docs/34 段3）。公開しているのは、SG を選ばせる側が型名を写さずに済むように（docs/53）。
pub const SECURITY_GROUP: &str = "AWS::EC2::SecurityGroup";

/// 囲いの型か（`VPC` / `Subnet`）。型名は非公開のまま、判定だけを出す（docs/64）。
///
/// [`enclosures_of`] とは目的が違う——あちらは正本から実際に囲いを導き、こちらは型を見るだけ。
/// 導出に失敗した VPC も真になるのが、消させない判定には正しい。
pub fn is_enclosure_type(cfn_type: &str) -> bool {
    cfn_type == VPC || cfn_type == SUBNET
}

/// 盤面に描かれない型か——囲いの「中身」に数えてよいかの判定。
///
/// [`is_network_part`] と別にしてある——`SecurityGroup` は描かれないが NETWORK 節には出さない
/// （SECURITY 節が持つ・docs/34 段3）。
///
/// 描かれない型はマスを持たないので、中身に数えると「中身は在るのに1つも映っていない ⇒ 別の地面」
/// と読まれ、枠がどの地面にも出なくなる:
///
/// | 正本 | 数えたときに出た枠 |
/// |---|---|
/// | VPC だけ | `VPC` |
/// | VPC ＋ SG | 無し |
/// | VPC ＋ SG ＋ 空 Subnet | `Subnet` だけ（入れ子が読めない） |
pub fn is_undrawn(cfn_type: &str) -> bool {
    is_network_part(cfn_type) || cfn_type == SECURITY_GROUP
}

/// 正本に在る囲いを全部返す（純関数）。
///
/// 並びは `(kind, id)` で安定させる——導出のたびに順が変わると画面が踊る（`derive_references` と同じ規律）。
pub fn enclosures_of(props: &IaCProperties) -> Vec<Enclosure> {
    // 参照は1度だけ導く（`Subnet` ごとに引き直すと O(n²)）
    let parents = parent_links(props);
    let mut out: Vec<Enclosure> = props
        .iter()
        .filter_map(|(id, res)| {
            let kind = match res.cfn_type.as_str() {
                VPC => EnclosureKind::Vpc,
                SUBNET => EnclosureKind::Subnet,
                _ => return None,
            };
            Some(Enclosure {
                id: id.clone(),
                kind,
                // VPC に親は無い（入れ子は2段だけ・§2.1）
                parent: (kind == EnclosureKind::Subnet)
                    .then(|| parents.get(id).cloned())
                    .flatten(),
            })
        })
        .collect();
    out.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    out
}

/// この建物はどの Subnet に属するか（純関数・docs/28 §2.1.2）。正本の `SubnetId` だけを見る。
///
/// `SubnetId` を持たないリソースは `None`——Lambda の `VpcConfig.SubnetIds`・ALB の `Subnets`・
/// RDS の `DBSubnetGroupName` は形が違う（docs/28 §4.2.1）。`None` は「属していない」ではなく
/// 「単一の `SubnetId` では表せない」。
///
/// 判定はプロパティの形で決め、リソース型の名前で並べない——並べると、足し忘れが黙って `None` になる。
pub fn subnet_of(props: &IaCProperties, id: &LogicalId) -> Option<LogicalId> {
    derive_references(props)
        .into_iter()
        .find(|r| r.from_logical_id == *id && r.property_path == "SubnetId")
        .and_then(|r| match r.to {
            ReferenceTarget::Resource(to) => Some(to),
            // Parameter や別スタックの Subnet は追えない。当てずっぽうで結ばない
            ReferenceTarget::Unresolved(_) => None,
        })
}

/// その資源が Subnet にどう属しているか（純関数・docs/28 §4.2.4）。
///
/// [`subnet_of`] の契約（単一値を返せるときだけ返す）は広げない。配列の先頭を代表に選ばない
/// ——複数の Subnet に属する ALB を「SubnetA だけの建物」と描くのは正本の単純化しすぎ。
///
/// 1つに絞れるかは値の個数ではなく形で決める。`Subnets: [SubnetA]` は要素が1つでも配列なので
/// [`Multi`](Self::Multi)——たまたま1件のときだけ移せる、という規則にはしない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubnetMembership {
    /// どの Subnet も指していない（VPC 直下、あるいは VPC の外）
    None,
    /// 単一の `SubnetId`——掴んで別の Subnet へ移せる形
    Single(LogicalId),
    /// 1つに絞れない形（ALB の `Subnets` / Lambda の `VpcConfig.SubnetIds` 等）。
    /// 表示上は VpcOnly として扱い、Subnet の枠には入れない。
    ///
    /// この腕だけは VPC 直下に描かれるので、盤面から指定先が分からない。字で補うのはここだけでよく、
    /// 補う側はこの関数の答えをそのまま読む（別に導くと、描き方を変えた日に「枠にも居ないし
    /// 字にも出ない」建物が生まれる）。
    Multi(Vec<LogicalId>),
}

/// [`SubnetMembership`] を引く（純関数）。
///
/// リソース型の名前で並べず、参照の行き先が Subnet かどうかで見る（足し忘れが黙って `None` にならない）。
pub fn subnet_membership(props: &IaCProperties, id: &LogicalId) -> SubnetMembership {
    let mut single = None;
    let mut all: Vec<LogicalId> = Vec::new();
    for r in derive_references(props) {
        if r.from_logical_id != *id {
            continue;
        }
        // 追えない参照（Parameter・別スタック）は数えない——居ない Subnet に属したことになる
        let ReferenceTarget::Resource(to) = r.to else {
            continue;
        };
        if props.get(&to).map(|res| res.cfn_type.as_str()) != Some(SUBNET) {
            continue;
        }
        if r.property_path == "SubnetId" {
            single = Some(to.clone());
        }
        if !all.contains(&to) {
            all.push(to);
        }
    }
    match (single, all.len()) {
        (Some(one), 1) => SubnetMembership::Single(one),
        (_, 0) => SubnetMembership::None,
        // `SubnetId` を持ちつつ配列でも指しているなら、1つには絞れない
        _ => SubnetMembership::Multi(all),
    }
}

/// Subnet ごとの中身を1度に引く（純関数・docs/28 §2.1.2）。
///
/// 中身ごとに [`subnet_of`] を呼ぶと参照を導き直して O(n²) になり、描画は毎フレーム走る。
/// 判断は [`subnet_of`] と同じ `property_path == "SubnetId"`（写して2か所にすると表と中身がずれる）。
/// 並びは `LogicalId` 順で安定させる。
pub fn subnet_members(props: &IaCProperties) -> BTreeMap<LogicalId, Vec<LogicalId>> {
    let mut out: BTreeMap<LogicalId, Vec<LogicalId>> = BTreeMap::new();
    for r in derive_references(props) {
        if r.property_path != "SubnetId" {
            continue;
        }
        // 描かれない型は中身に数えない（`SubnetRouteTableAssociation` は `SubnetId` を持つ。
        // 数えると枠がどの地面にも出なくなる・docs/35 §6.3）
        if props
            .get(&r.from_logical_id)
            .is_some_and(|res| is_undrawn(&res.cfn_type))
        {
            continue;
        }
        if let ReferenceTarget::Resource(to) = r.to {
            out.entry(to).or_default().push(r.from_logical_id);
        }
    }
    for v in out.values_mut() {
        v.sort();
    }
    out
}

/// `Subnet` → その `VpcId` が指す VPC。
fn parent_links(props: &IaCProperties) -> BTreeMap<LogicalId, LogicalId> {
    derive_references(props)
        .into_iter()
        .filter(|r| r.property_path == "VpcId")
        .filter_map(|r| match r.to {
            ReferenceTarget::Resource(to) => Some((r.from_logical_id, to)),
            ReferenceTarget::Unresolved(_) => None,
        })
        .collect()
}
