//! サンドボックスの作業状態（docs/17 §9.6・2026-08-02決定）。
//!
//! - 保存するのはサンドボックスだけ（ミッションは作者定義の初期構成から始まるので★だけでよい）。
//!   ★の進行とは別ファイル——作業状態が壊れても★を失わない。
//! - `NodeId` を保存せず、並びの添字で持つ（`NodeId` は撤去で歯抜けになり、組み直すと採番がずれる）。
//!   読むときに範囲を検査すれば、存在しないノードを指す対応表を作れない。
//! - 盤面は公開 API（`add_node_in` / `connect`）で組み直す。`Graph` に `Deserialize` を
//!   生やすと、壊れたセーブから不正なグラフがそのまま出来上がる。
//! - 秘密は入れない。`may-secret` の値は [`iac_core::redact_for_save`] で省き、省いたことを
//!   [`OmittedForSave`] として保存して、在る間は export を止める（§6.1）。
//! - 読み書きは押されたときだけ（2026-08-06決定）。ここはいつ走るかを持たない
//!   （[`crate::play::ui::windows::save`]）——黙って保存すると失敗が見えず、黙って復元すると
//!   入るたびの状態が読めない。

use std::collections::BTreeMap;
use std::path::PathBuf;

use iac_core::LogicalIdAllocator;
use iac_core::cfn::LogicalId;
use iac_core::{
    IaCDocument, IaCProperties, IntegrityProblem, NodeBindings, OmittedForSave, check_integrity,
    redact_for_save,
};
use serde::{Deserialize, Serialize};
use sim_core::mission::{EdgeSpec, Workload};
use sim_core::{Graph, LoadScale, NodeId, ServiceRef, TokenUsage, TrafficSource};

use crate::iac::import::ImportReport;
use crate::play::design::city::CityGraph;
use crate::sim_overrides::SimOverrides;

/// セーブ形式のバージョン。互換性を壊す変更をしたら上げる。
///
/// 版が違えばどちらの向きでも読まない（2026-08-06・docs/25 §3）。判定は等号1つ——不等号に
/// すると、将来の版を古いコードが部分的に読んで知らないフィールドを捨てる。未リリースなので
/// 旧形式も救わない（docs/23 §4.2.1）。
///
/// 新しいフィールドに `#[serde(default)]` を付けない——付けると古い保存も読めてしまい、
/// その欄を持たない保存が黙って混ざる。
///
/// | 版 | 何が入ったか |
/// |---|---|
/// | 1 | 盤面・正本・対応表・採番・取り込み履歴 |
/// | 2 | シムの入力（`SimOverrides` と `SavedNode::traffic`。docs/25） |
///
/// 例外: 版を上げずに `#[serde(default)]` で足した欄（[`SavedNode::tokens`]・[`SandboxSave::scale`]・
/// [`SandboxSave::demand`]）。「無い＝既定」が、その欄が無かった頃の意味と一致するものだけに使う。
pub const SANDBOX_SAVE_VERSION: u32 = 2;

/// この入力をどう当てたか（docs/17 §9.6）。`merged: bool` だと「併合された側か、
/// 併合として当てたか」が読めない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppliedAs {
    /// それまでの正本を捨てて置き換えた
    Replace,
    /// 既存の正本へ足した（§9.5）
    Merge,
}

/// どのファイルから取り込んだか。`may-secret` を戻す唯一の道（v1）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedFrom {
    pub path: String,
    /// 取り込んだ時点の中身。変わっていたら黙って復元しない——
    /// 中身が違うのに「復元しました」と出すのが最悪の結果になる
    pub sha256: String,
    pub applied_as: AppliedAs,
}

/// ノード1つ。`NodeId` は持たない（並びが同一性）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedNode {
    pub service: String,
    pub variant: String,
    pub cell: (i32, i32),
    #[serde(default = "yes")]
    pub gate_open: bool,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub workload: Option<Workload>,
    /// このノードへの外部リクエスト（docs/25 §4）。`workload` と同じく、保存されるが CFn には
    /// 書かれない純シム入力。
    ///
    /// `#[serde(default)]` を付けないが、それだけでは必須にならない（RON は欠けた `Option` を
    /// `None` と読む）。古い保存を弾くのは[版の検査](SANDBOX_SAVE_VERSION)
    pub traffic: Option<TrafficSource>,
    /// 1呼び出しあたりのトークン量（docs/60 §3.1）。`traffic` と同じ純シム入力。
    ///
    /// `#[serde(default)]` を付ける——この欄が無い保存が既に在るので、版を上げずに読む
    /// （`None` = 既定のトークン量）。
    #[serde(default)]
    pub tokens: Option<TokenUsage>,
}

fn yes() -> bool {
    true
}

/// 辺1つ。両端は[ノードの添字](SavedNode)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedEdge {
    pub from: usize,
    pub to: usize,
    #[serde(default)]
    pub spec: Option<EdgeSpec>,
    /// 正本から導いて引いた辺か（docs/56 §4.3）。載せないと、復元した盤面へ取り込み直したときに
    /// 撤去できない（正本から消したのに線が残る）。
    /// 古いセーブは全部「手で引いた」扱いになる——消し過ぎるより残し過ぎるほうが安全。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub derived: bool,
}

/// 対応表1行。`node` は[ノードの添字](SavedNode)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBinding {
    pub node: usize,
    pub resources: Vec<LogicalId>,
}

/// ディスク上の表現。内部表現とは分けてある——
/// 保存形式は互換性を守る対象で、内部の都合で勝手に変えない。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxSave {
    pub version: u32,
    pub nodes: Vec<SavedNode>,
    pub edges: Vec<SavedEdge>,
    #[serde(default)]
    pub change_count: u32,
    #[serde(default)]
    pub default_region: Option<String>,
    /// 取り込んだ正本。`may-secret` の値は入っていない
    #[serde(default)]
    pub document: Option<IaCDocument>,
    #[serde(default)]
    pub bindings: Vec<SavedBinding>,
    /// 次に採番する連番（docs/17 §9.2）。削除したIDを再利用しない
    #[serde(default)]
    pub next_serial: u32,
    /// 併合の履歴（順序つき）。復元にはこれ全部が要る——
    /// A→B→C と足した正本は、Aだけ読み直しても戻らない
    #[serde(default)]
    pub imported_from: Vec<ImportedFrom>,
    /// 取り込みで失った秘密。在る間は export を止める
    #[serde(default)]
    pub losses: ImportReport,
    /// セーブに入れなかった値。在る間は export を止める（§6.1）
    #[serde(default)]
    pub omitted: Vec<OmittedForSave>,
    /// シムの能力上書き（docs/25 §3）。この層自身が正本なので、導出（`variant`）と違い
    /// 復元で作り直せない。`#[serde(default)]` を付けない（版2から必須・[`SANDBOX_SAVE_VERSION`]）
    pub overrides: SimOverrides,
    /// 盤面へ掛かっている倍率（docs/66 の決めること9）。`overrides` と同じく復元で作り直せない。
    /// `#[serde(default)]`: 無い＝ずっと ×1.0 で、欄が無かった頃の意味と一致する（版は上げない）。
    ///
    /// 値としての検査は [`restore`] が行う——serde は [`sim_core::LoadScale::new`] を通らないので、
    /// 手で書き換えた負の倍率が入りうる。
    #[serde(default)]
    pub scale: LoadScale,
    /// シナリオの需要カーブ（docs/61 §5.2a）。`None` は「触っていない」（`sandbox.ron` のまま）で、
    /// 空の `Vec`（需要ゼロという宣言）とは意味が違う。
    /// `#[serde(default)]`——この欄が無い保存が既に在る（[`SANDBOX_SAVE_VERSION`]）。
    #[serde(default)]
    pub demand: Option<Vec<sim_core::mission::DemandPoint>>,
}

/// 保存できなかった理由。黙って落として保存すると、「保存した」と言いながら中身が違う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    /// 対応表が盤面に居ないノードを指している
    BindingToMissingNode { node: NodeId },
    /// 対応表と正本がずれている（`DanglingBinding`）
    NotIntegral { problems: Vec<IntegrityProblem> },
    /// 盤面に居るのに位置を持たないノードが在る（docs/14 §2.4a 契約4）。
    ///
    /// 原点で埋めて成功にしない——読み直したときに全部が同じマスに重なる。位置は置いた時点で
    /// 必ず入るので、無いこと自体が内部の食い違い。
    NodeWithoutPosition { node: NodeId },
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::BindingToMissingNode { node } => {
                write!(f, "対応表が、盤面に無い建物（{}番）を指しています", node.0)
            }
            CaptureError::NotIntegral { problems } => {
                write!(f, "対応表と設計図がずれています（{}件）", problems.len())
            }
            CaptureError::NodeWithoutPosition { node } => write!(
                f,
                "盤面の建物（{}）が位置を持っていません（保存すると重なります）",
                node.0
            ),
        }
    }
}

impl std::error::Error for CaptureError {}

/// 読み込めなかった理由。壊れたセーブから不正な状態を作らない。
///
/// `Eq` は付けない——`BadTokenUsage` が `f64` を持つ（壊れた値をそのまま見せるのが目的）。
#[derive(Debug, Clone, PartialEq)]
pub enum RestoreError {
    /// 版が違う（新しくても古くても。[`SANDBOX_SAVE_VERSION`]）
    VersionMismatch { found: u32 },
    /// 辺・対応表が居ないノードを指している
    NodeIndexOutOfRange { at: &'static str, index: usize },
    /// 対応表が `NodeBindings` の検査を通らない（同じリソースが2ノードに等）
    BindingRejected { detail: String },
    /// 辺が壊れている。黙って落とすと、壊れたセーブを成功として読み、元と違う盤面になる
    BadEdge {
        from: usize,
        to: usize,
        why: BadEdge,
    },
    /// 対応表と正本がずれている（`DanglingBinding`）
    NotIntegral { problems: Vec<IntegrityProblem> },
    /// トークン量が値として壊れている（docs/60 §3.1）。負・NaN・∞ は「未設定」とは意味が違う
    /// （`TokenUsage::is_valid`）——既定へ倒すと打った覚えのない値で動き、0 へ倒すと無料になる。
    BadTokenUsage {
        node: usize,
        input_per_request: f64,
        output_per_request: f64,
    },
    /// 倍率が値として壊れている（docs/66 の決めること9）。`BadTokenUsage` と同じく既定へ倒さない。
    BadLoadScale { at_min: u32, factor: f64 },
}

/// 辺の何が壊れているか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadEdge {
    /// 自分自身へ繋がっている
    SelfLoop,
    /// 同じ辺が2度ある
    Duplicate,
    /// `Graph::connect` が拒んだ。
    ///
    /// いまは到達しない——`connect` の拒否理由（自己ループ・両端の不在・重複）は事前に検査してある。
    /// 残すのは、理由が増えたときに黙って辺が消えるのを防ぐため。増えたことは
    /// `tests/architecture/project.rs` の `the_connect_rejections_are_all_pre_checked` が気付かせる
    Rejected,
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // どちらの向きに違うかが読める文言にする——「版が違う」だけだと、
            // ゲームを更新すれば読めるのか、もう読めないのかが分からない
            RestoreError::VersionMismatch { found } => {
                let direction = if *found > SANDBOX_SAVE_VERSION {
                    "新しい"
                } else {
                    "古い"
                };
                write!(
                    f,
                    "{direction}版のセーブです（保存={found} / いま={SANDBOX_SAVE_VERSION}）"
                )
            }
            RestoreError::NodeIndexOutOfRange { at, index } => {
                write!(f, "{at} が、盤面に無い建物（{index}番）を指しています")
            }
            RestoreError::BadTokenUsage {
                node,
                input_per_request,
                output_per_request,
            } => write!(
                f,
                "建物（{node}番）のトークン量が壊れています（入力 {input_per_request} / 出力 {output_per_request}）"
            ),
            RestoreError::BadLoadScale { at_min, factor } => {
                write!(
                    f,
                    "負荷の倍率が壊れています（{at_min}分の時点で ×{factor}）"
                )
            }
            RestoreError::BindingRejected { detail } => {
                write!(f, "対応表が壊れています: {detail}")
            }
            RestoreError::BadEdge { from, to, why } => {
                let why = match why {
                    BadEdge::SelfLoop => "自分自身へつながっています",
                    BadEdge::Duplicate => "同じ辺が2度あります",
                    BadEdge::Rejected => "この辺は引けません",
                };
                write!(f, "{from}番→{to}番の線が壊れています: {why}")
            }
            RestoreError::NotIntegral { problems } => {
                write!(f, "対応表と設計図がずれています（{}件）", problems.len())
            }
        }
    }
}

impl std::error::Error for RestoreError {}

/// 組み直した作業状態。
///
/// `Debug` は手で書いてある——`CityGraph` は `Debug` を持たず、
/// 盤面ぜんぶを出しても読めない（ノードと辺の数が分かればよい）。
pub struct Restored {
    pub city: CityGraph,
    pub document: Option<IaCDocument>,
    pub bindings: NodeBindings,
    pub losses: ImportReport,
    pub omitted: Vec<OmittedForSave>,
    pub imported_from: Vec<ImportedFrom>,
    /// シムの能力上書き（docs/25 §3）。導出ではなく宣言なので、戻したものをそのまま使う
    pub overrides: SimOverrides,
    /// 盤面へ掛かっている倍率（docs/66 の決めること9）。並びは昇順へ直してある（[`restore`]）
    pub scale: LoadScale,
    /// シナリオの需要カーブ（docs/61 §5.2a）。`None` は「触っていない」（呼び手は `sandbox.ron` のまま）
    pub demand: Option<Vec<sim_core::mission::DemandPoint>>,
    /// 採番の状態（docs/17 §9.2）。旧セーブ（`next_serial` を持たない）からは在るIDの末尾数字から移行する
    pub allocator: LogicalIdAllocator,
    /// 旧セーブから移行したか。真のときだけ
    /// [`iac_core::LogicalIdAllocator::migration_warning`] を出す——
    /// 削除したIDが再利用されうることを黙らせない
    pub allocator_migrated: bool,
}

impl std::fmt::Debug for Restored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Restored")
            .field("nodes", &self.city.graph.nodes().len())
            .field("edges", &self.city.graph.edges().len())
            .field("document", &self.document.is_some())
            .field("omitted", &self.omitted.len())
            .field("next_serial", &self.allocator.next_serial())
            .finish()
    }
}

/// いまの作業状態を保存できる形にする（純関数）。
///
/// `may-secret` の値はここで省き、省いた一覧も一緒に返す（省いたことを知らずに保存する経路が無い）。
#[allow(clippy::too_many_arguments)] // 保存する中身の列挙であり、分ける意味がない
pub fn capture(
    city: &CityGraph,
    document: Option<&IaCDocument>,
    bindings: &NodeBindings,
    losses: &ImportReport,
    // これまでに省いた値。引数から外さない——復元した正本はすでに値が抜けていて、
    // `redact_for_save` を通しても見つからない。渡さないと、2回目の保存で export の
    // 止めが外れ、欠けたテンプレートを書き出せるようになる
    omitted_before: &[OmittedForSave],
    imported_from: &[ImportedFrom],
    next_serial: u32,
    // シムの上書き（docs/25 §3）。引数で受けるので、保存し忘れる呼び出しはコンパイルが通らない
    // ——復元で作り直せない層である
    overrides: &SimOverrides,
    // 倍率も同じ理由で引数（docs/66 の決めること9）
    scale: &LoadScale,
    // シナリオの需要も同じ理由で引数（docs/61 §5.2a）。`None` は「触っていない」
    demand: Option<&[sim_core::mission::DemandPoint]>,
) -> Result<SandboxSave, CaptureError> {
    // 並びが同一性。`NodeId` → 添字の対応をここで作る
    let index_of: BTreeMap<NodeId, usize> = city
        .graph
        .nodes()
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();

    // 保存する前に検査する（盤面に居ないノードの対応表を黙って落とさない）
    for (node, _) in bindings.nodes() {
        if !index_of.contains_key(&node) {
            return Err(CaptureError::BindingToMissingNode { node });
        }
    }
    // 正本とのずれも見る。`document` が無いのに対応表が在れば全部 dangling——
    // 空の正本で同じ検査を通す（`None` を別扱いにすると検査が2通りになる）
    let empty = IaCProperties::new();
    let props = document.map_or(&empty, |d| &d.resources);
    let problems = check_integrity(props, bindings, false);
    if !problems.is_empty() {
        return Err(CaptureError::NotIntegral { problems });
    }

    // 位置が無いノードを原点で埋めない（docs/14 §2.4a 契約4・`NodeWithoutPosition`）
    let nodes: Vec<SavedNode> = city
        .graph
        .nodes()
        .iter()
        .map(|n| {
            let cell = city
                .pos
                .get(&n.id)
                .copied()
                .ok_or(CaptureError::NodeWithoutPosition { node: n.id })?;
            Ok(SavedNode {
                service: n.service.service.clone(),
                variant: n.service.variant.clone(),
                cell,
                gate_open: n.gate_open,
                region: n.region.clone(),
                workload: n.workload,
                traffic: n.traffic,
                tokens: n.tokens,
            })
        })
        .collect::<Result<_, CaptureError>>()?;

    let edges = city
        .graph
        .edges()
        .iter()
        .filter_map(|(a, b)| {
            let (from, to) = (*index_of.get(a)?, *index_of.get(b)?);
            let spec = city.graph.edge_spec(*a, *b);
            Some(SavedEdge {
                from,
                to,
                // 既定は書かない（`Graph` と同じ規律——載っている＝既定と違う）
                spec: (spec != EdgeSpec::default()).then_some(spec),
                derived: city.graph.is_derived(*a, *b),
            })
        })
        .collect();

    let (document, mut omitted) = match document {
        Some(doc) => {
            let (redacted, omitted) = redact_for_save(doc);
            (Some(redacted), omitted)
        }
        None => (None, Vec::new()),
    };
    // 前回のぶんと足す（`omitted_before` の説明を参照）
    omitted.extend_from_slice(omitted_before);
    omitted.sort_by(|a, b| location(a).cmp(&location(b)));
    // 同じ場所は1件に（`location` が鍵）
    omitted.dedup_by(|a, b| location(a) == location(b));

    // 上で全ノードの実在を確かめてあるので、ここで落ちるものは無い
    let saved_bindings = bindings
        .nodes()
        .map(|(node, resources)| SavedBinding {
            node: index_of[&node],
            resources: resources.to_vec(),
        })
        .collect();

    Ok(SandboxSave {
        version: SANDBOX_SAVE_VERSION,
        nodes,
        edges,
        change_count: city.change_count,
        default_region: city.default_region.clone(),
        document,
        bindings: saved_bindings,
        next_serial,
        imported_from: imported_from.to_vec(),
        losses: losses.clone(),
        omitted,
        overrides: overrides.clone(),
        scale: scale.clone(),
        demand: demand.map(<[sim_core::mission::DemandPoint]>::to_vec),
    })
}

/// 省いた値の場所。重複排除の鍵（`why` は含めない——同じ場所に違う感度は付かない）。
fn location(o: &OmittedForSave) -> (&LogicalId, &String, &Option<String>) {
    (&o.logical_id, &o.property, &o.path)
}

/// 保存した形から組み直す（純関数）。盤面は公開 API で組むので、返った時点で整合している。
pub fn restore(save: &SandboxSave) -> Result<Restored, RestoreError> {
    // 等号1つ（[`SANDBOX_SAVE_VERSION`]）
    if save.version != SANDBOX_SAVE_VERSION {
        return Err(RestoreError::VersionMismatch {
            found: save.version,
        });
    }
    // 指し先を先に全部検査する。組みながら弾くと、半分だけ組んだ盤面が残る
    for edge in &save.edges {
        for index in [edge.from, edge.to] {
            if index >= save.nodes.len() {
                return Err(RestoreError::NodeIndexOutOfRange { at: "辺", index });
            }
        }
    }
    for binding in &save.bindings {
        if binding.node >= save.nodes.len() {
            return Err(RestoreError::NodeIndexOutOfRange {
                at: "対応表",
                index: binding.node,
            });
        }
    }
    // 壊れた辺を黙って落とさない
    let mut seen = std::collections::BTreeSet::new();
    for edge in &save.edges {
        let why = if edge.from == edge.to {
            Some(BadEdge::SelfLoop)
        } else if !seen.insert((edge.from, edge.to)) {
            Some(BadEdge::Duplicate)
        } else {
            None
        };
        if let Some(why) = why {
            return Err(RestoreError::BadEdge {
                from: edge.from,
                to: edge.to,
                why,
            });
        }
    }

    // 倍率も組む前に検査する。serde は [`sim_core::LoadScale::new`] を通らないので、
    // `new` へ通し直して検査と並べ替えを1本で済ませる（判定の条件は `bad_point` の1つだけ。写さない）
    let scale = LoadScale::new(save.scale.points().to_vec()).map_err(|_| {
        let (at_min, factor) = save.scale.bad_point().expect("拒む理由はこれだけ");
        RestoreError::BadLoadScale { at_min, factor }
    })?;

    let mut graph = Graph::new();
    let mut pos = bevy::platform::collections::HashMap::default();
    let mut ids = Vec::with_capacity(save.nodes.len());
    for (index, node) in save.nodes.iter().enumerate() {
        let id = graph.add_node_in(
            ServiceRef::new(&node.service, &node.variant),
            node.region.clone(),
        );
        graph.set_gate(id, node.gate_open);
        if let Some(workload) = node.workload {
            graph.set_workload(id, workload);
        }
        // 入口も公開 API で戻す。`None` は「入口ではない」（`set_traffic` は付けると外すを1本で受ける）
        graph.set_traffic(id, node.traffic);
        // 値として壊れていたら読まない（既定へ倒さない・`BadTokenUsage`）
        if let Some(t) = node.tokens
            && !t.is_valid()
        {
            return Err(RestoreError::BadTokenUsage {
                node: index,
                input_per_request: t.input_per_request,
                output_per_request: t.output_per_request,
            });
        }
        graph.set_tokens(id, node.tokens);
        pos.insert(id, node.cell);
        ids.push(id);
    }
    for edge in &save.edges {
        let (from, to) = (ids[edge.from], ids[edge.to]);
        // 拒まれたら止める（想定外だが、黙って落とすと元と違う盤面になる・`BadEdge::Rejected`）
        if !graph.connect(from, to) {
            return Err(RestoreError::BadEdge {
                from: edge.from,
                to: edge.to,
                why: BadEdge::Rejected,
            });
        }
        if let Some(spec) = edge.spec {
            graph.set_edge_spec(from, to, spec);
        }
        if edge.derived {
            graph.mark_derived(from, to);
        }
    }

    let mut bindings = NodeBindings::new();
    for binding in &save.bindings {
        bindings
            .bind(ids[binding.node], binding.resources.clone())
            .map_err(|e| RestoreError::BindingRejected {
                detail: format!("{e:?}"),
            })?;
    }

    // 正本とのずれを読み込みでも見る（通さないと、正本に無いリソースを指した対応表が復元される）
    let empty = IaCProperties::new();
    let props = save.document.as_ref().map_or(&empty, |d| &d.resources);
    let problems = check_integrity(props, &bindings, false);
    if !problems.is_empty() {
        return Err(RestoreError::NotIntegral { problems });
    }

    // 採番の復元。`next_serial` を持たない旧セーブは在るIDから移行する
    let allocator = LogicalIdAllocator::resume(
        save.next_serial,
        save.document
            .iter()
            .flat_map(|d| d.resources.iter().map(|(id, _)| id)),
    );
    Ok(Restored {
        city: CityGraph {
            graph,
            pos,
            change_count: save.change_count,
            default_region: save.default_region.clone(),
        },
        document: save.document.clone(),
        bindings,
        losses: save.losses.clone(),
        omitted: save.omitted.clone(),
        imported_from: save.imported_from.clone(),
        overrides: save.overrides.clone(),
        // 上で検査し、昇順へ直したもの——`save.scale` をそのまま渡さない
        scale,
        demand: save.demand.clone(),
        // 旧セーブからの移行はここ1か所（`resume` が判断を持つ）
        allocator: allocator.0,
        allocator_migrated: allocator.1,
    })
}

/// 書けなかった理由。押した人に見せるので、理由ごとに分ける。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// 保存場所（OSのデータディレクトリ）を解決できない
    NoPlace,
    /// 保存先のディレクトリを作れない
    CreateDir { dir: String, detail: String },
    /// RONにできない
    Serialize { detail: String },
    /// 書けない（権限が無い・ディスクが一杯）
    Write { path: String, detail: String },
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::NoPlace => write!(f, "保存場所を解決できません"),
            WriteError::CreateDir { dir, detail } => write!(f, "{dir} を作れません: {detail}"),
            WriteError::Serialize { detail } => write!(f, "保存の形にできません: {detail}"),
            WriteError::Write { path, detail } => write!(f, "{path} へ書けません: {detail}"),
        }
    }
}

impl std::error::Error for WriteError {}

/// 読めなかった理由。「まだ無い」と「壊れている」を混ぜない——前者は先に SAVE を押す話で、
/// 後者は退避した原本を見に行く話。`Eq` は付けない（[`RestoreError`] が `f64` を持つ）。
#[derive(Debug, Clone, PartialEq)]
pub enum LoadError {
    /// 保存場所を解決できない
    NoPlace,
    /// まだ一度も保存していない（ファイルが無い）
    NoSaveYet,
    /// 版が違うので、このビルドでは読めない。「壊れている」とは人がすべきことが違うので混ぜない
    /// （形が変わると RON として読めないので、中身を組む前に版を見る）
    WrongVersion { found: u32 },
    /// ファイルは在るが読めない・RONとして壊れている
    Unreadable { detail: String },
    /// 組み直せない（版・指し先・整合）
    Broken(RestoreError),
    /// 読めなかった原本をどうしたか（[`load_from_path`] が付ける・docs/71 R1-3）。
    /// 実際に起きたことを書く——退避できなかったのに「退避しました」と言わない。
    SetAside {
        reason: Box<LoadError>,
        /// 退避した先。`Err` は退避できなかった理由（原本は元の場所に残っている）
        moved_to: Result<String, String>,
    },
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::NoPlace => write!(f, "保存場所を解決できません"),
            // 次にすることを書く——「ありません」だけだと壊れたのかと読める
            LoadError::NoSaveYet => write!(f, "まだ保存がありません（先に SAVE を押してください）"),
            LoadError::WrongVersion { found } => write!(
                f,
                "このセーブは版が違います（保存={found} / いま={SANDBOX_SAVE_VERSION}）。\
                 このビルドでは読めません"
            ),
            LoadError::Unreadable { detail } => write!(f, "保存を読めません（{detail}）"),
            LoadError::Broken(e) => write!(f, "保存が壊れています（{e}）"),
            LoadError::SetAside { reason, moved_to } => match moved_to {
                Ok(path) => write!(f, "{reason}。原本は {path} へ退避しました"),
                Err(e) => write!(
                    f,
                    "{reason}。原本を退避できませんでした（{e}）。元の場所にそのまま残っています"
                ),
            },
        }
    }
}

impl std::error::Error for LoadError {}

/// 保存に書いてある版だけを読む（中身は組まない）。
///
/// 版だけの器で読む——`SandboxSave` として読むと、形の違う保存が「壊れている」になり
/// 版違いだと言えない。版すら読めないなら `None`（破損として扱う）。
fn saved_version(text: &str) -> Option<u32> {
    /// 他のフィールドは無視される（serde の既定）
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    ron::from_str::<Header>(text).ok().map(|h| h.version)
}

/// 作業状態の置き場。★の進行とは別ファイル。
fn sandbox_save_path() -> Option<PathBuf> {
    crate::persistence::progress::save_dir().map(|dir| dir.join("sandbox.ron"))
}

// =============================================================================
// ファイルとのやりとり
// =============================================================================

/// 取り込み元の中身の指紋（SHA-256・16進）。
///
/// 暗号としてではなく「変わったか」を見るためだけに使う（docs/17 §9.6）。
pub fn digest_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 保存された作業状態を読む。
///
/// 読めなくてもゲームを止めない（`persistence/progress.rs` と同じ規律）——いまの盤面はそのままで、
/// 原本は `.bak` へ退避する（黙って消さない）。版違い・破損・不整合のどれでも同じ扱い。
///
/// `SandboxSave` も一緒に返す——読み込んだ地点が
/// [未保存の判定](crate::play::ui::windows::save::is_unsaved)の起点になる。
pub fn load_from_disk(file: &SandboxSaveFile) -> Result<(SandboxSave, Restored), LoadError> {
    let path = file.0.as_deref().ok_or(LoadError::NoPlace)?;
    load_from_path(path)
}

/// サンドボックスの作業状態の置き場（docs/71 R3-2）。
///
/// 場所をリソースにしてあるのは、押してから書く・読むまでを本物のセーブ場所に
/// 触らずに試すため（進行セーブの [`crate::persistence::progress::SaveFile`] と同じ理由）。
/// `None` は置き場を解決できない環境（保存・読み込みは理由を出して止まる）
#[derive(bevy::prelude::Resource, Debug, Clone)]
pub struct SandboxSaveFile(pub Option<PathBuf>);

impl Default for SandboxSaveFile {
    /// 本番の置き場（データディレクトリの `sandbox.ron`）
    fn default() -> Self {
        Self(sandbox_save_path())
    }
}

/// [`load_from_disk`] の本体。読む先を引数で受ける——試験が本物のセーブ場所を触らないため。
pub fn load_from_path(path: &std::path::Path) -> Result<(SandboxSave, Restored), LoadError> {
    let path = path.to_path_buf();
    let text = std::fs::read_to_string(&path).map_err(|e| {
        // 「まだ無い」と「読めない」を分ける——前者は退避するものが無い
        if e.kind() == std::io::ErrorKind::NotFound {
            LoadError::NoSaveYet
        } else {
            set_aside(
                &path,
                LoadError::Unreadable {
                    detail: e.to_string(),
                },
            )
        }
    })?;
    read_save(&text).map_err(|e| {
        // どの理由でも原本は残す（黙って消さない）——`.bak` が1つ増えるほうがよい
        bevy::log::warn!("サンドボックスの作業状態を読めない（{e}）");
        set_aside(&path, e)
    })
}

/// 読めなかった原本を退避し、その結果を理由に添える（docs/71 R1-3）
fn set_aside(path: &std::path::Path, reason: LoadError) -> LoadError {
    let moved_to = crate::persistence::progress::backup(path)
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string());
    LoadError::SetAside {
        reason: Box::new(reason),
        moved_to,
    }
}

/// 読んだ中身から組み直す（純関数）。ファイルには触らない（読み出しと `.bak` への退避は
/// [`load_from_disk`] の仕事）——版違い・破損・不整合の言い分けを起動せずに試せる。
pub fn read_save(text: &str) -> Result<(SandboxSave, Restored), LoadError> {
    // 中身を組む前に版を見る（`saved_version`）。版すら読めないものは下の枝が扱う
    if let Some(found) = saved_version(text)
        && found != SANDBOX_SAVE_VERSION
    {
        return Err(LoadError::WrongVersion { found });
    }
    let save = ron::from_str::<SandboxSave>(text).map_err(|e| LoadError::Unreadable {
        detail: e.to_string(),
    })?;
    // 壊れたものを組み直さない（半端な盤面で遊ばせるより、原本を残すほうがよい）
    let restored = restore(&save).map_err(LoadError::Broken)?;
    Ok((save, restored))
}

/// 作業状態を書く。失敗を握り潰さない——書けなかった理由は返して画面に出す。
///
/// 返すのは書いた先。「保存しました」だけだと、どこに在るのか分からない。
pub fn write_to_disk(save: &SandboxSave, file: &SandboxSaveFile) -> Result<PathBuf, WriteError> {
    let path = file.0.clone().ok_or(WriteError::NoPlace)?;
    write_to_path(save, path)
}

/// [`write_to_disk`] の本体。書く先を引数で受ける——試験が本物のセーブ場所を触らないため。
pub fn write_to_path(save: &SandboxSave, path: PathBuf) -> Result<PathBuf, WriteError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| WriteError::CreateDir {
            dir: dir.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    let text =
        ron::ser::to_string_pretty(save, ron::ser::PrettyConfig::default()).map_err(|e| {
            WriteError::Serialize {
                detail: e.to_string(),
            }
        })?;
    // 原本をその場で書き換えない（docs/71 R1-2）
    crate::persistence::file::write_atomic(&path, text.as_bytes()).map_err(|e| {
        WriteError::Write {
            path: path.display().to_string(),
            detail: e.to_string(),
        }
    })?;
    Ok(path)
}
