//! 保持するものの本体（docs/18 §3.4・§5.2・§5.3）。
//!
//! 正本は `LogicalId → PropertyBag`（[`IaCProperties`]）で、ゲームノードとの対応は
//! [`NodeBinding`] という別の表。`Node` に持たせない理由は docs/18 §3.4
//! （ALB に Listener が2つあると `"Listener.Port"` のようなキーが衝突する）。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sim_core::NodeId;

use crate::cfn::{CfnValue, LogicalId, PropertyBag};

// =============================================================================
// 正本
// =============================================================================

/// 1リソースぶん（docs/17 §5.1）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IaCResource {
    /// `"AWS::SQS::Queue"`
    pub cfn_type: String,
    /// `Properties` が書かれていなければ `None`。
    ///
    /// `{"Type": "AWS::SQS::Queue"}` と `{"Type": ..., "Properties": {}}` は別のテンプレート。
    /// 同一視すると元に無かった `Properties: {}` を書き足し、docs/17 §3「未指定の既定値を
    /// 書き足さない」が破れる。`bool` のフラグにしないのは「false なのに中身が在る」を作らせないため。
    pub properties: Option<PropertyBag>,
    /// `DependsOn`。未指定・文字列1つ・配列を区別する（同）
    #[serde(default, skip_serializing_if = "DependsOn::is_unset")]
    pub depends_on: DependsOn,
    /// `Type` / `Properties` / `DependsOn` 以外のリソース属性すべて（docs/17 §5.1）。
    ///
    /// `Condition` / `Metadata` / `CreationPolicy` / `UpdatePolicy` / `DeletionPolicy` /
    /// `UpdateReplacePolicy` / 将来増える未知の属性。列挙しない——数え上げると必ず漏れる。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub other_attributes: BTreeMap<String, CfnValue>,
}

impl IaCResource {
    /// 型だけのリソース（`Properties` 無し）。
    pub fn new(cfn_type: impl Into<String>) -> Self {
        Self {
            cfn_type: cfn_type.into(),
            properties: None,
            depends_on: DependsOn::Unset,
            other_attributes: BTreeMap::new(),
        }
    }

    /// プロパティ付き。
    pub fn with_properties(cfn_type: impl Into<String>, properties: PropertyBag) -> Self {
        Self {
            properties: Some(properties),
            ..Self::new(cfn_type)
        }
    }

    /// 読むだけの経路。未指定と空を同じに扱ってよい場面で使う。
    pub fn props(&self) -> Option<&PropertyBag> {
        self.properties.as_ref()
    }
}

/// `DependsOn` の3つの形（docs/17 §5.1）。
///
/// CFn は `"A"` とも `["A","B"]` とも書ける。片方に正規化すると、往復で元と違うテンプレートになる。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependsOn {
    /// 書かれていない
    #[default]
    Unset,
    /// `"DependsOn": "Queue1"`
    One(String),
    /// `"DependsOn": ["Queue1", "Bucket2"]`
    Many(Vec<String>),
    /// 想定外の形（参照式など）。落とさずそのまま持つ（docs/17 §4）
    Other(CfnValue),
}

impl DependsOn {
    pub fn is_unset(&self) -> bool {
        matches!(self, DependsOn::Unset)
    }

    /// 依存先の名前（順序を保つ）。`Other` は名前として読めないので空。
    pub fn names(&self) -> Vec<&str> {
        match self {
            DependsOn::Unset | DependsOn::Other(_) => Vec::new(),
            DependsOn::One(s) => vec![s.as_str()],
            DependsOn::Many(v) => v.iter().map(|s| s.as_str()).collect(),
        }
    }
}

/// プロパティの正本（docs/18 §3.4）。`LogicalId` で引く。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IaCProperties {
    resources: BTreeMap<LogicalId, IaCResource>,
}

impl IaCProperties {
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加する。同じ ID が既に在れば追加せず `Err` で返す——`LogicalId` は安定キーなので、
    /// 知らずに上書きするのは別のリソースを消したのと同じ。
    pub fn insert(&mut self, id: LogicalId, resource: IaCResource) -> Result<(), LogicalId> {
        if self.resources.contains_key(&id) {
            return Err(id);
        }
        self.resources.insert(id, resource);
        Ok(())
    }

    pub fn get(&self, id: &LogicalId) -> Option<&IaCResource> {
        self.resources.get(id)
    }

    pub fn get_mut(&mut self, id: &LogicalId) -> Option<&mut IaCResource> {
        self.resources.get_mut(id)
    }

    pub fn remove(&mut self, id: &LogicalId) -> Option<IaCResource> {
        self.resources.remove(id)
    }

    pub fn contains(&self, id: &LogicalId) -> bool {
        self.resources.contains_key(id)
    }

    pub fn len(&self) -> usize {
        self.resources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.resources.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&LogicalId, &IaCResource)> {
        self.resources.iter()
    }

    /// 採番のときに「すでに使われているID」として渡す集合（docs/17 §9.2）。
    pub fn ids(&self) -> BTreeSet<LogicalId> {
        self.resources.keys().cloned().collect()
    }
}

// =============================================================================
// テンプレート全体
// =============================================================================

/// どこから取り込んだか（docs/17 §2）。混ぜない——
/// `writeOnly` が読めるかどうか、参照が式のままかどうかが違う。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportSource {
    /// CFnテンプレートから。参照は式のまま・`writeOnly` も在る
    CfnTemplate,
    /// 実AWS状態（Describe/List）から。往復は保証しない（docs/17 §3.2 T2）
    LiveAccount { region: String },
    /// ゲーム内で作った（取り込んでいない）
    InGame,
}

/// テンプレート1つぶん（docs/17 §5.1）。
///
/// `Resources` 以外も捨てない——`Ref` の参照先が `Parameters` に在ると、持っていない限り
/// export で未解決になる。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IaCDocument {
    pub source: ImportSource,
    pub resources: IaCProperties,
    /// `Resources` 以外のトップレベルキーすべて（`AWSTemplateFormatVersion` / `Description` /
    /// `Metadata` / `Parameters` / `Mappings` / `Conditions` / `Transform` / `Rules` / `Outputs` /
    /// 将来増える未知のキー）。列挙で定義しない——数え上げると必ず漏れる。
    pub other_sections: BTreeMap<String, CfnValue>,
}

impl IaCDocument {
    pub fn new(source: ImportSource) -> Self {
        Self {
            source,
            resources: IaCProperties::new(),
            other_sections: BTreeMap::new(),
        }
    }
}

// =============================================================================
// ノードとの対応
// =============================================================================

/// 1ノードぶんの対応（docs/17 §5・§9-1）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeBinding {
    pub node: NodeId,
    /// そのノードが所有する主リソース（docs/17 §9-1）。
    ///
    /// ALB の関連リソースを詰め込む場所ではない——Listener / TargetGroup / Cluster は共有されうるので
    /// 「1リソース1ノード」に載らず、参照から辿る（`relation::derive_references`）。
    /// 通常は1つ。`Vec` なのは、主リソースが複数になる構成が出ても形を変えずに済むため。
    pub resources: Vec<LogicalId>,
}

/// ノード ⇔ 主リソースの対応表（docs/17 §5・§9-1）。
///
/// 主リソースだけを結ぶ——関連・共有リソースまで入れると、同じ TargetGroup を2つの ALB が持つ
/// 構成で「1リソース1ノード」と衝突する。キーは共有させない（`LogicalId` は IaC 側、
/// `NodeId` は盤面側のキーで、対応はこの表が持つ）。
///
/// 保存は [`NodeBinding`] の列——列なら読み込みで [`NodeBindings::bind`] を通せるので、
/// 壊れたセーブから重複した対応表ができない。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<NodeBinding>", into = "Vec<NodeBinding>")]
pub struct NodeBindings {
    /// ノード → そのノードを構成するリソース（割り当てた順）
    by_node: BTreeMap<NodeId, Vec<LogicalId>>,
}

impl TryFrom<Vec<NodeBinding>> for NodeBindings {
    type Error = BindError;
    /// 読み込みでも `bind` と同じ検査を通す（重複したノード・2つのノードに使われたリソースを弾く）。
    fn try_from(list: Vec<NodeBinding>) -> Result<Self, Self::Error> {
        let mut out = Self::new();
        for b in list {
            out.bind(b.node, b.resources)?;
        }
        Ok(out)
    }
}

impl From<NodeBindings> for Vec<NodeBinding> {
    fn from(v: NodeBindings) -> Self {
        v.by_node
            .into_iter()
            .map(|(node, resources)| NodeBinding { node, resources })
            .collect()
    }
}

/// [`NodeBindings::bind`] が拒否した理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindError {
    /// そのノードには既に対応表がある
    NodeAlreadyBound { node: NodeId },
    /// そのリソースは既に別のノードに使われている
    ResourceAlreadyBound { id: LogicalId, node: NodeId },
    /// 同じリソースIDが1回の割り当てに2度出てきた
    DuplicateInSameNode { id: LogicalId },
}

impl std::fmt::Display for BindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BindError::NodeAlreadyBound { node } => {
                write!(
                    f,
                    "建物 {}番 には、対応するリソースがすでにあります",
                    node.0
                )
            }
            BindError::ResourceAlreadyBound { id, node } => {
                write!(f, "{id} は、すでに建物 {}番 に使われています", node.0)
            }
            BindError::DuplicateInSameNode { id } => {
                write!(f, "{id} が、同じ建物に2度出てきました")
            }
        }
    }
}

impl std::error::Error for BindError {}

impl NodeBindings {
    pub fn new() -> Self {
        Self::default()
    }

    /// ノードとリソース群を結ぶ。全部通るか、1つも入らないか（docs/17 §9.2）——
    /// 半分だけ結ぶと、盤面には在るのに IaC 側が欠けたノードができる。
    pub fn bind(&mut self, node: NodeId, resources: Vec<LogicalId>) -> Result<(), BindError> {
        if self.by_node.contains_key(&node) {
            return Err(BindError::NodeAlreadyBound { node });
        }
        let mut seen = BTreeSet::new();
        for id in &resources {
            if !seen.insert(id.clone()) {
                return Err(BindError::DuplicateInSameNode { id: id.clone() });
            }
            if let Some(owner) = self.owner_of(id) {
                return Err(BindError::ResourceAlreadyBound {
                    id: id.clone(),
                    node: owner,
                });
            }
        }
        self.by_node.insert(node, resources);
        Ok(())
    }

    /// ノードを取り除く。リソース ID は返すが、再利用してはいけない（docs/17 §9.2）。
    pub fn unbind(&mut self, node: NodeId) -> Option<Vec<LogicalId>> {
        self.by_node.remove(&node)
    }

    pub fn resources_of(&self, node: NodeId) -> &[LogicalId] {
        self.by_node.get(&node).map_or(&[], |v| v.as_slice())
    }

    /// このリソースを所有しているノード。無いのが普通——主リソース以外・取り込んだ直後・
    /// SNS のように盤面に無いサービスのリソースは出ない（docs/17 §9-1・docs/18 §5.3）。
    pub fn owner_of(&self, id: &LogicalId) -> Option<NodeId> {
        self.by_node
            .iter()
            .find(|(_, ids)| ids.contains(id))
            .map(|(node, _)| *node)
    }

    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &[LogicalId])> {
        self.by_node.iter().map(|(n, ids)| (*n, ids.as_slice()))
    }

    pub fn is_empty(&self) -> bool {
        self.by_node.is_empty()
    }
}

// =============================================================================
// 正本と対応表の整合
// =============================================================================

/// [`check_integrity`] が見つけた食い違い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrityProblem {
    /// 対応表が指しているリソースが正本に無い
    DanglingBinding { node: NodeId, id: LogicalId },
    /// 正本に在るが、どのノードにも属していない＝未配置。
    ///
    /// 消失ではない（docs/17 §9-1）——値は保持され export にも出る。主リソース以外・import 直後・
    /// 盤面に無いサービス（SNS 等）はこれが正常な状態。
    UnboundResource { id: LogicalId },
}

impl std::fmt::Display for IntegrityProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IntegrityProblem::DanglingBinding { node, id } => {
                write!(
                    f,
                    "建物 {}番 が指している {id} が、設計図にありません",
                    node.0
                )
            }
            IntegrityProblem::UnboundResource { id } => {
                write!(f, "{id} は未配置（値は保持され、書き出しにも出ます）")
            }
        }
    }
}

/// 正本と対応表がずれていないかを見る。
///
/// [`NodeBindings::bind`] は正本を知らない（import の途中では正本と対応表が別々に組み上がる）。
/// ずれたまま確定させないために、読み込み・保存・ノード作成のたびにここを通す（docs/18 §5.5）。
///
/// dangling は必ず直すべき問題（盤面に在るのに実体が無い）。unbound はそうとは限らないので、
/// [`IntegrityProblem::UnboundResource`] を出すかは呼び出し側が `report_unbound` で選ぶ。
pub fn check_integrity(
    props: &IaCProperties,
    bindings: &NodeBindings,
    report_unbound: bool,
) -> Vec<IntegrityProblem> {
    let mut out = Vec::new();
    let mut bound = BTreeSet::new();
    for (node, ids) in bindings.nodes() {
        for id in ids {
            bound.insert(id.clone());
            if !props.contains(id) {
                out.push(IntegrityProblem::DanglingBinding {
                    node,
                    id: id.clone(),
                });
            }
        }
    }
    if report_unbound {
        for (id, _) in props.iter() {
            if !bound.contains(id) {
                out.push(IntegrityProblem::UnboundResource { id: id.clone() });
            }
        }
    }
    out
}

// =============================================================================
// イベント辺
// =============================================================================

/// イベントの宛先（docs/18 §5.3）。`NodeId` にはできない——
/// SNS/EventBridge は盤面に無いことがあり、import 直後は `NodeBinding` がまだ無い。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventTarget {
    /// IaC上に在る（盤面ノードが在るかは [`NodeBindings`] 次第）
    Resource(LogicalId),
    /// 参照式やARN文字列のまま（スタック外・未解決）
    Unresolved(CfnValue),
}

/// `NotificationConfiguration` のようなイベント駆動の辺（docs/18 §5.3）。
///
/// 需要駆動の辺へ畳まない——畳むと送信先・イベント種別・filter・非同期性が消える。
/// 非同期なので呼び出し元は待たない（レイテンシに乗らない）が、下流の負荷にはなる。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventBinding {
    pub from: LogicalId,
    pub to: EventTarget,
    /// `"s3:ObjectCreated:*"` など
    pub event_types: Vec<String>,
    /// プレフィックス・サフィックスなどの絞り込み
    pub filter: Option<CfnValue>,
}
