//! [`ImportPlan`] → 盤面（docs/17 §9.1 の段階C2b）。
//!
//! 一括で確定する——取り込み先を複製して組み上げ、全部通ったときだけ返す。1つずつ足して
//! 途中で失敗すると、盤面には在るのに実体が無いノードが残る。
//!
//! 入口で全部確かめる（docs/17 §9.1）——`plan` / `doc` / `into` は別々に運ばれてくるし、
//! `ImportPlan` は手でも組めるので、「生成経路が正しいから起こらない」では済まない:
//!
//! | 何を | なぜ |
//! |---|---|
//! | 計画と正本が過不足なく1対1（`check_plan_covers_document`） | 崩れるとどの区分にも入らないリソースが生まれる。契約は「全リソースを3区分へ必ず分類する」 |
//! | 取り込み先の [`check_integrity`] | 盤面が指すリソースが正本に無い（壊れたセーブ／併合前の正本を渡した）。嘘の上に積まない |
//! | 対応表を全部走査（`check_board_bindings`） | ノードの実在／結ばれているのが主リソースか／1ノードに主リソースは1つか。計画の側から辿ると `Placeable` の行しか通らないので、`Listener1` のような結び付きが素通りする |
//! | 既存ノードの中身が計画と同じ | `LogicalId` だけで使い回すと、`t3.micro` の盤面に `t3.small` の正本が乗る。`check_integrity` は `LogicalId` しか見ないのでそこでは捕まらない |
//! | 既存ノードのリージョン（実アカウント由来のみ） | 東京で取り込んだ盤面へフランクフルトの実状態を重ねると、盤面は東京のまま成功する。テンプレート由来はリージョンを持たないので照合しない |
//!
//! 組み上げた後の検査は置かない——入口で1対1を確かめた以上、結ぶ `LogicalId` は
//! 「既存（検査済み）」か「計画のもの（正本と一致）」しかない。
//!
//! 線はテンプレートが書いているものだけ引く——参照を辿って出た経路
//! （[`derive_traffic_paths`]）を辺にし、ゲームの Role 規則では弾かない（実物がそうなっている
//! 以上、映さないほうが嘘）。ただしリージョンの判定は手動配線と同じ
//! `crate::board::wiring::regions_allow_link` を通す——海を渡る線を引くとレイテンシも料金も
//! 嘘になる（`scope=Global` の CloudFront はそちらが例外として通す）。引けなかったぶんは
//! 理由つきで [`BuildReport::not_wired`] に残す。
//!
//! [`crate::iac::export`] は盤面を見ない。ここで作った [`Board::bindings`] は書き出しのときに
//! `ExportSource::GameState` として渡され、そこでもう一度整合が見られる（docs/17 §9.1）。
//!
//! Bevy を使わない——返すのは純データの [`Board`] で、`CityGraph` への写しは呼び側
//! （`play/design/city.rs`）が行う。分けないと、盤面の組み立てを試すのにゲームを起動する羽目になる。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::cfn::LogicalId;
use iac_core::{
    IaCDocument, ImportPlan, ImportSource, IntegrityProblem, MismatchedProtocol, TrafficPath,
    UnexpectedTarget, UnplacedReason, check_integrity, derive_traffic_paths,
};
use sim_core::NodeId;
use sim_core::catalog::{Catalog, Role, ServiceRef};

use crate::board::Board;
use crate::iac::projection::{EffectivePlacement, effective_variant};
use crate::sim_overrides::SimOverrides;

/// 盤面の広さ。`GRID_W` / `GRID_H` をそのまま渡す。
///
/// 定数を直に読まない——小さい盤面で「入りきらないテンプレート」を再現できるように
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
}

impl Layout {
    pub fn capacity(&self) -> usize {
        (self.width.max(0) as usize) * (self.height.max(0) as usize)
    }
}

/// ノードの中身のうち、計画と照合する部分。
///
/// `LogicalId` が同じでも中身が違えば別のもの——`t3.micro` として置いてある
/// ノードに `t3.small` の計画が来たら、片方を黙って採ってはいけない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeShape {
    pub provider: String,
    pub service: String,
    pub variant: String,
}

impl std::fmt::Display for NodeShape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.provider, self.service, self.variant)
    }
}

impl From<&ServiceRef> for NodeShape {
    fn from(s: &ServiceRef) -> Self {
        Self {
            provider: s.provider.clone(),
            service: s.service.clone(),
            variant: s.variant.clone(),
        }
    }
}

/// 盤面に在るノードと、計画が言っている姿の食い違い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeMismatch {
    pub id: LogicalId,
    pub node: NodeId,
    /// 盤面にいまある姿
    pub on_board: NodeShape,
    /// 計画が言っている姿
    pub in_plan: NodeShape,
}

/// 組み上げられなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// 計画と正本が1対1でない。
    ///
    /// 契約「全リソースをどれかの区分へ必ず分類する」は、1対1でなければ成り立たない。
    /// `only_in_document` を見ないと、計画から落ちたリソースがどの区分にも入らないまま通る
    PlanDoesNotMatchDocument {
        /// 計画にあるが正本に無い
        only_in_plan: Vec<LogicalId>,
        /// 正本にあるが計画に無い
        only_in_document: Vec<LogicalId>,
        /// 計画に2度以上出てきた
        duplicated: Vec<LogicalId>,
    },
    /// 置ける候補なのにサービスIDが無い計画。
    ///
    /// `iac_core::plan` の出力では起こらないが、手で組んだ計画では作れる。
    /// `expect` で落とすと、どの行が悪いのかが呼び側に伝わらない
    PlaceableWithoutService { id: LogicalId },
    /// 取り込み先の盤面のノードが指すリソースが、渡された正本に無い。
    ///
    /// 原因は、盤面が壊れている（壊れたセーブなど）か、既存の盤面を含まない正本を渡した
    /// （足すときは先に正本へ併合してから来る）か。どちらも積んではいけない
    BoardDoesNotMatchDocument { problems: Vec<IntegrityProblem> },
    /// 対応表が指す `NodeId` が盤面のグラフに無い。
    ///
    /// [`check_integrity`] は正本と対応表しか見ないので、こちらは素通りする
    BindingWithoutNode { id: LogicalId, node: NodeId },
    /// 主リソースでないものがノードに結ばれている。
    ///
    /// ノードが所有するのは主リソースだけ（docs/17 §9-1）——`Listener` や `TargetGroup` は
    /// 共有されうるので、結ぶと「1リソース1ノード」が成り立たない
    BindingToUnplaceableResource {
        id: LogicalId,
        node: NodeId,
        reason: UnplacedReason,
    },
    /// 1つのノードに主リソースが2つ以上結ばれている（docs/17 §9-1 は1つ）。
    ///
    /// `NodeBindings` は `Vec<LogicalId>` を持てるので入れられてしまう。中身がたまたま
    /// 同じだと、どちらも `already_placed` になり、1ノードしか無いのに「2つ置いてある」と報告する
    NodeOwnsMultiplePrimaryResources { node: NodeId, ids: Vec<LogicalId> },
    /// 実アカウント由来の再取り込みで、リージョンが違う。
    ///
    /// 見ないと、東京で取り込んだ盤面へフランクフルトの実状態を重ねたとき、盤面は東京のまま
    /// 成功する。テンプレート由来では見ない——CFn テンプレートはリージョンを持たないので、
    /// `Option` の単純一致にすると再取り込みが必ず失敗する
    ExistingBindingInAnotherRegion {
        id: LogicalId,
        node: NodeId,
        /// 盤面にいまあるリージョン（未指定はミッション既定の意味）
        on_board: Option<String>,
        expected: String,
    },
    /// すでに置いてあるノードの中身が、計画と違う。
    ///
    /// 例: `Instance1: t3.micro` の後に `t3.small` へ変えたテンプレートを取り込む。`LogicalId`
    /// だけで使い回すと、盤面は micro・正本は small になる（[`check_integrity`] では捕まらない）。
    /// 自動更新しない——盤面の値を書き換えるのは「取り込んだものを置く」とは別の判断。
    ///
    /// 箱に入れてあるのは、`NodeShape` を2つ直に持つと `Result` 全体が太るため（clippy）
    ExistingBindingDiffersFromPlan(Box<ShapeMismatch>),
    /// 盤面に入りきらない。1つも置かずに止める——「入るぶんだけ置く」と、
    /// どれが落ちたか分からない盤面ができる。余白を詰めて無理に入れもしない
    /// （詰めると囲いの枠が重なり、どこに属するかが読めない・docs/28 §4.10）。
    BoardTooSmall {
        needed: usize,
        capacity: usize,
        /// どの地面か。言わないと、複数リージョンのときどこを広げるかが分からない
        region: Option<String>,
        reason: TooSmallReason,
    },
}

/// なぜ入らなかったか（docs/28 §4.10）。
///
/// 「空きマスが足りない」と「囲いが並べられない」を分ける——後者で数字だけ見せると、
/// `needed` より `capacity` が大きいのに入らないので嘘に見える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooSmallReason {
    /// 空きマスそのものが足りない。
    NotEnoughCells,
    /// 空きマスは足りているが、VPC と Subnet の枠を重ねずに並べられない。
    EnclosuresDoNotFit,
}

impl TooSmallReason {
    /// 文言の続き。1箇所——画面ごとに言い換えない。
    pub fn line(self) -> &'static str {
        match self {
            Self::NotEnoughCells => "",
            Self::EnclosuresDoNotFit => {
                "空きはありますが、VPC と Subnet の枠を重ねずに並べられません。"
            }
        }
    }
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildError::PlanDoesNotMatchDocument {
                only_in_plan,
                only_in_document,
                duplicated,
            } => write!(
                f,
                "計画と設計図が一致しません（計画のみ{}件 / 設計図のみ{}件 / 重複{}件）",
                only_in_plan.len(),
                only_in_document.len(),
                duplicated.len()
            ),
            BuildError::PlaceableWithoutService { id } => {
                write!(f, "{id} は置ける候補なのにサービスIDがありません")
            }
            BuildError::BoardDoesNotMatchDocument { problems } => write!(
                f,
                "取り込み先の盤面が指しているリソースが設計図にありません（{}件）",
                problems.len()
            ),
            BuildError::BindingWithoutNode { id, node } => {
                write!(f, "{id} が指す建物 {}番 が盤面にありません", node.0)
            }
            BuildError::BindingToUnplaceableResource { id, node, reason } => write!(
                f,
                "建物 {}番 に主リソースでない {id} が結ばれています（{reason}）",
                node.0
            ),
            BuildError::NodeOwnsMultiplePrimaryResources { node, ids } => write!(
                f,
                "建物 {}番 に主リソースが{}つ結ばれています（{}）。1つの建物に1つです",
                node.0,
                ids.len(),
                ids.iter()
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            BuildError::ExistingBindingInAnotherRegion {
                id,
                node,
                on_board,
                expected,
            } => write!(
                f,
                "{id} は盤面（建物 {}番）で {} ですが、取り込み元は {expected} です",
                node.0,
                on_board.as_deref().unwrap_or("リージョン未指定")
            ),
            BuildError::ExistingBindingDiffersFromPlan(m) => write!(
                f,
                "{} は盤面（建物 {}番）に {} として在りますが、計画は {} です",
                m.id, m.node.0, m.on_board, m.in_plan
            ),
            BuildError::BoardTooSmall {
                needed,
                capacity,
                region,
                reason,
            } => {
                let ground = match region {
                    Some(r) => format!("{r} の地面"),
                    None => "この地面".to_string(),
                };
                write!(
                    f,
                    "{ground}に入りません（{needed}個 / 空き{capacity}マス）。{}\
                     地面を広げると、同じテンプレートをもう一度取り込めます",
                    reason.line()
                )
            }
        }
    }
}

impl std::error::Error for BuildError {}

/// 組み上げた結果。
///
/// `PartialEq` を付けない——`Graph` が持っていないので、派生させるには `sim_core` 側に
/// 等値の意味を決めさせることになる。比べたいのは対応表と置き場所で、個別に比べられる
#[derive(Debug, Clone)]
pub struct Built {
    pub board: Board,
    pub report: BuildReport,
    /// シムへ射影できなかった設定（docs/19 §7）。落とすと「設定したのに効かない」が
    /// 画面へ届かないので、盤面と一緒に運ぶ
    pub reservations: crate::iac::projection::ReservationReport,
}

/// 盤面に出なかったもの（docs/17 §9-1）。
///
/// 異常ではない（Listener も TargetGroup も盤面に置かない）。黙って消えたのではないことを出すために持つ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildReport {
    /// 新しく置いたノード（`LogicalId` の昇順）
    pub placed: Vec<(NodeId, LogicalId)>,
    /// 参照から辿って引いた辺（docs/17 §9.3）。経由したリソースも残す
    pub wired: Vec<WiredEdge>,
    /// すでに引かれていた辺（再取り込み）
    pub already_wired: Vec<WiredEdge>,
    /// 経路は在るが引けなかったもの。黙って線を落とさない
    pub not_wired: Vec<UnwiredPath>,
    /// 正本から消えたので撤去したイベント辺（docs/56 §4.3）。「線が減った」ことは画面に出す
    /// （`play::ui::windows::import::summarize`）。手で引いた辺はここに来ない。
    pub unwired_stale: Vec<RetiredEdge>,
    /// 経路の規則が期待した型と違うものを指していた参照（[`derive_traffic_paths`]）
    pub unexpected_targets: Vec<UnexpectedTarget>,
    /// `Protocol` を見て線にしなかった購読（docs/57 §4.1）。黙って落とさない。
    ///
    /// [`Self::unexpected_targets`]（表に無い型）と混ぜない——こちらは「型は表に在るが、
    /// `Protocol` と食い違う」で、直し方（指し先を変える／`Protocol` を変える）が違う。
    pub mismatched_protocols: Vec<MismatchedProtocol>,
    /// すでに盤面に居たもの。同じテンプレートを2度取り込んだときと、併合してから足すときの
    /// 既存ぶんがここに来る。失敗にしない——併合後の正本には既存も入っているので、
    /// 失敗にすると「既存の盤面へ足す」が原理的にできなくなる
    pub already_placed: Vec<(NodeId, LogicalId)>,
    /// 置かなかった主リソース以外・未対応のもの。理由も一緒に持つ
    pub not_placed: Vec<UnplacedResource>,
    /// 囲いとして描くもの（docs/28 §2.1）。4つ目の区分。
    ///
    /// `not_placed`（画面に出ていない）へは入れず、黙って消しもしない（消すと分類の契約が崩れる）。
    /// 入れる条件は「実際に囲いになった論理 ID」で、型名ではない——導出に失敗して
    /// 描けなかったものは `not_placed` に残す
    pub enclosures: Vec<LogicalId>,
}

/// 接続の判断に要るもの。`build_board` を純関数に保ったまま、手動配線と同じ判定
/// （[`crate::board::wiring`] の1本）を通すために受け取る。
#[derive(Debug, Clone, Copy)]
pub struct WiringPolicy<'a> {
    pub catalog: &'a Catalog,
    /// ミッションの既定リージョン。未指定のノードはここに居るものとして扱う
    /// （`CityGraph::default_region` をそのまま渡す）
    pub default_region: Option<&'a str>,
}

/// 盤面に出なかったリソースと、その理由。
///
/// 理由が無いと、部品なので正常なのか、未対応で落ちたのか（カタログか値を直す話）を
/// 人が区別できない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnplacedResource {
    pub logical_id: LogicalId,
    pub reason: UnplacedReason,
}

/// 正本から消えたので撤去した辺（docs/56 §4.3）。画面に名前で出すため、論理 ID まで持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredEdge {
    pub from: NodeId,
    pub to: NodeId,
    /// 対応表から引いた主リソース（引けたときだけ）
    pub from_logical: Option<LogicalId>,
    pub to_logical: Option<LogicalId>,
}

impl RetiredEdge {
    /// 画面に出す1行。名前が引けなければ番号で言う——黙らない。
    pub fn label(&self) -> String {
        let name = |logical: &Option<LogicalId>, node: NodeId| {
            logical
                .as_ref()
                .map_or_else(|| format!("建物#{}", node.0), |l| l.to_string())
        };
        format!(
            "{} → {}",
            name(&self.from_logical, self.from),
            name(&self.to_logical, self.to)
        )
    }
}

/// 引けなかった経路と、その理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnwiredPath {
    pub path: TrafficPath,
    pub reason: UnwiredReason,
}

/// なぜ引けなかったか。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnwiredReason {
    /// 端が盤面に無い（`InstanceType` がカタログに無いなど）。
    /// 置けるようになれば引ける
    EndpointNotOnBoard { id: LogicalId },
    /// リージョンを跨ぐ（docs/07 §10.2-1）。盤面のノードが別リージョンへ移動済み。
    /// `scope=Global`（CloudFront）は例外で、ここには来ない
    CrossRegion {
        from: Option<String>,
        to: Option<String>,
    },
}

impl std::fmt::Display for UnwiredReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UnwiredReason::EndpointNotOnBoard { id } => {
                write!(f, "{id} が盤面にありません")
            }
            UnwiredReason::CrossRegion { from, to } => write!(
                f,
                "リージョンを跨ぎます（{} → {}）",
                from.as_deref().unwrap_or("未指定"),
                to.as_deref().unwrap_or("未指定")
            ),
        }
    }
}

/// 引いた辺と、なぜ引いたか（docs/17 §9.3）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WiredEdge {
    pub from: NodeId,
    pub to: NodeId,
    /// どの参照を辿って出た経路か。画面で「なぜ繋がっているか」を出す
    pub path: TrafficPath,
}

impl BuildReport {
    /// ノードの4区分の合計。計画の件数と一致する——どこにも入らない行を作らない。
    pub fn accounted(&self) -> usize {
        self.placed.len()
            + self.already_placed.len()
            + self.not_placed.len()
            + self.enclosures.len()
    }

    /// 辺の3区分の合計。導出した経路の本数と一致する（同じ理由）。
    pub fn accounted_edges(&self) -> usize {
        self.wired.len() + self.already_wired.len() + self.not_wired.len()
    }
}

/// 計画から盤面を組み上げる。取り込み先は書き換えない（複製して返す）。
///
/// `into` に空の [`Board`] を渡せば新規、既存の盤面を渡せばそこへ足す——道を分けると、
/// 追加の側だけ整合検査が抜けるような差が生まれる。
///
/// 置けるかどうかは上書きも見る（docs/25 §2）——`InstanceType: p4d.24xlarge` は導出では
/// `Unplaced` なので、上書きは「置けるようになる」ことまで含む。判断は [`effective_variant`] の
/// 1本で、当て直し（`projection::apply_variants`）と共有する。
pub fn build_board(
    plan: &ImportPlan,
    doc: &IaCDocument,
    into: &Board,
    layout: Layout,
    wiring: WiringPolicy<'_>,
    overrides: &SimOverrides,
) -> Result<Built, BuildError> {
    // 関数の境界で1対1を確かめる（計画と正本は別々に運ばれてくる）
    check_plan_covers_document(plan, doc)?;

    // 嘘の上に積まない。未配置（`UnboundResource`）は正常なので見ない
    let before = check_integrity(&doc.resources, &into.bindings, false);
    if !before.is_empty() {
        return Err(BuildError::BoardDoesNotMatchDocument { problems: before });
    }

    // 対応表を全部走査する（計画を辿る側だと主リソースでない結び付きが素通りする）
    check_board_bindings(plan, into, overrides, wiring.catalog)?;

    // 実アカウント由来は取り込み元のリージョンが分かっている
    let expected_region = match &doc.source {
        ImportSource::LiveAccount { region } => Some(region.as_str()),
        // テンプレートはリージョンを持たない。「未指定だから違う」と言えない
        ImportSource::CfnTemplate | ImportSource::InGame => None,
    };

    // 置くものを先に確定させてから触る。数え上げの途中で盤面を変えると、
    // 入りきらないと分かった時点で半分置かれた状態になる

    // 囲いになる論理ID（docs/28 §2.1）。正本から導く——
    // ここで型名を並べると、`enclosures_of` の判断と2箇所になる
    let enclosure_ids: BTreeSet<LogicalId> = iac_core::enclosure::enclosures_of(&doc.resources)
        .into_iter()
        .map(|e| e.id)
        .collect();

    let mut to_place: Vec<(&LogicalId, &str, Role, String)> = Vec::new();
    let mut report = BuildReport::default();
    for entry in &plan.entries {
        // 囲いは建物として置かない（docs/28 §2.1）。条件は「実際に囲いになった論理 ID」で、
        // 型名ではない（描けなかった VPC/Subnet は `not_placed` に残す）
        if is_drawn_as_enclosure(&enclosure_ids, &entry.logical_id) {
            report.enclosures.push(entry.logical_id.clone());
            continue;
        }

        // 置けるかどうかは [`effective_variant`] が決める（docs/25 §2）——`entry.placement` を
        // 直に読むと、上書きで置けるようになる（`p4d.24xlarge`）がこの経路にだけ届かない
        let (role, variant) = match effective_variant(entry, overrides, wiring.catalog).placement {
            EffectivePlacement::Placeable { role, variant, .. } => (role, variant),
            // 理由をここで拾う——計画は捨てられるので、後から引けない
            EffectivePlacement::Unplaced { reason } => {
                report.not_placed.push(UnplacedResource {
                    logical_id: entry.logical_id.clone(),
                    reason,
                });
                continue;
            }
        };
        let Some(service) = entry.service.as_deref() else {
            return Err(BuildError::PlaceableWithoutService {
                id: entry.logical_id.clone(),
            });
        };
        let in_plan = NodeShape {
            provider: iac_core::plan::PROVIDER.to_string(),
            service: service.to_string(),
            variant: variant.clone(),
        };
        // すでに居るなら置き直さない。2つ目のテンプレートを足すときは
        // 正本へ併合してから来るので、既存ぶんは必ずここを通る
        if let Some(node) = into.bindings.owner_of(&entry.logical_id) {
            // ノードが実在することは `check_board_bindings` が確かめている
            let existing = into
                .graph
                .node(node)
                .expect("対応表の指す先は入口で検査済み");
            // `LogicalId` だけで使い回さない——中身が違えば止める（`ExistingBindingDiffersFromPlan`）
            let on_board = NodeShape::from(&existing.service);
            if on_board != in_plan {
                return Err(BuildError::ExistingBindingDiffersFromPlan(Box::new(
                    ShapeMismatch {
                        id: entry.logical_id.clone(),
                        node,
                        on_board,
                        in_plan,
                    },
                )));
            }
            // 実アカウント由来ならリージョンを厳密に照合する（`ExistingBindingInAnotherRegion`）
            if let Some(expected) = expected_region
                && existing.region.as_deref() != Some(expected)
            {
                return Err(BuildError::ExistingBindingInAnotherRegion {
                    id: entry.logical_id.clone(),
                    node,
                    on_board: existing.region.clone(),
                    expected: expected.to_string(),
                });
            }
            report.already_placed.push((node, entry.logical_id.clone()));
            continue;
        }
        to_place.push((&entry.logical_id, service, role, variant));
    }

    // どの地面へ置くか。占有を数える前に決める（docs/28 §1.7）——
    // 地面ごとに座標空間が別なので、置き先が決まらないと空きマスが数えられない
    let region = match &doc.source {
        // 実アカウントから取り込んだものは、そのリージョンに置く
        ImportSource::LiveAccount { region } => Some(region.clone()),
        ImportSource::CfnTemplate | ImportSource::InGame => None,
    };

    // 置く先の地面だけを見る（docs/28 §1.7）——地面はリージョンごとに分かれている
    let free = free_cells(
        layout,
        &into.occupied_in(
            region.as_deref().or(wiring.default_region),
            wiring.default_region,
        ),
    );
    if to_place.len() > free.len() {
        return Err(BuildError::BoardTooSmall {
            needed: to_place.len(),
            capacity: free.len(),
            region: region
                .clone()
                .or_else(|| wiring.default_region.map(str::to_string)),
            reason: TooSmallReason::NotEnoughCells,
        });
    }

    // 参照から辿って線を引く（docs/17 §9.3）。配置より前に出す——
    // 繋がっている集合を知らないと、繋がったものを近くへ置けない（docs/14 §2.4a 契約2）
    let derived = derive_traffic_paths(&doc.resources, iac_core::plan::PROVIDER);
    // イベント辺も正本から作り直す（docs/56 §4.3）——編集で消えれば辺も消える。
    // `derive_traffic_paths` と別に呼ぶのは意味が違うから（通り道と生まれる負荷）——
    // 同じ表に混ぜると、片方の規律（経由してよい／両端とも主）が緩む。
    let events = iac_core::derive_event_paths(&doc.resources, iac_core::plan::PROVIDER);
    // 並べるときは両方を1つの集合として見る——規則とその配り先が
    // 盤面の反対側に置かれると、取り込んだ直後の画面が読めない（契約2）
    let event_as_paths: Vec<iac_core::TrafficPath> = events
        .paths
        .iter()
        .map(|e| iac_core::TrafficPath {
            from: e.from.clone(),
            to: e.to.clone(),
            // 経由は無い——イベント辺は両端とも主リソースである
            via: Vec::new(),
        })
        .collect();

    // 並べ方（docs/14 §2.4a 契約2・3、docs/28 §4.4）。決めるのは取り込み時の表示位置だけで、
    // 正本の所属（`SubnetId`）も手で置いた建物も動かさない。
    // 順は [`seating_order`]、所属は [`Membership`]——盤面の整列（`play::placement::arrange`）と同じ1本。
    // 流れの左右方向は決めない（契約2）——どちらへ伸びるかは [`free_cells`] の順に従う。
    let members = Membership::of(&doc.resources);
    // 席の順はサービスで決める（docs/46 §12）——`Role::Cache` が2つの位置に立つので、
    // CDN は最前段・アプリ層のキャッシュは DB の手前。カタログに無いサービスは来ないはずだが、
    // 万一来たら Role の席へ落とす（取り込み全体は止めない）
    let to_seat: Vec<ToSeat<LogicalId>> = to_place
        .iter()
        .map(|(id, service, role, _)| ToSeat {
            key: (*id).clone(),
            group: members.group_of(id),
            rank: wiring.catalog.service(service).map_or(
                crate::board::wiring::role_flow_rank(*role)
                    * crate::board::wiring::ROLE_SEAT_STRIDE,
                crate::board::wiring::service_flow_rank,
            ),
        })
        .collect();
    let links = derived
        .paths
        .iter()
        .chain(&event_as_paths)
        .map(|p| (p.from.clone(), p.to.clone()));
    let order = seating_order(&to_seat, links);

    // 席は塊ごとの矩形を見て配る（[`seat_groups`]・docs/28 §4.4・§4.5）
    let groups: Vec<SeatGroup> = order.iter().map(|k| to_seat[*k].group.clone()).collect();
    // ここは「空きは足りているのに座らせられない」——数字だけ見せると
    // `capacity` のほうが大きいので嘘に見える。理由を分けて言う
    let seats = seat_groups(&free, &groups).ok_or_else(|| BuildError::BoardTooSmall {
        needed: to_place.len(),
        capacity: free.len(),
        region: region
            .clone()
            .or_else(|| wiring.default_region.map(str::to_string)),
        reason: TooSmallReason::EnclosuresDoNotFit,
    })?;

    // ここから複製に対して積む。失敗しても呼び側の盤面は無傷
    let mut board = into.clone();
    for (k, cell) in order.into_iter().zip(seats) {
        let (id, service, _, variant) = &to_place[k];
        let sref = ServiceRef::with_provider(iac_core::plan::PROVIDER, service, variant);
        let node = board.graph.add_node_in(sref, region.clone());
        board.positions.insert(node, cell);
        board
            .bindings
            .bind(node, vec![(*id).clone()])
            .expect("新しいノードで、重複は上で弾いてある");
        report.placed.push((node, (*id).clone()));
    }
    report.placed.sort_by(|a, b| a.1.cmp(&b.1));
    report.already_placed.sort_by(|a, b| a.1.cmp(&b.1));
    report
        .not_placed
        .sort_by(|a, b| a.logical_id.cmp(&b.logical_id));

    // 線を引くのはノードを置き終わってから。経路は上で導出済みのものを使う
    report.unexpected_targets = derived.unexpected;
    // イベント辺の「違う型を指していた」も同じ欄へ——黙って飛ばさない
    report
        .unexpected_targets
        .extend(events.unexpected.iter().cloned());
    report.unexpected_targets.sort();
    report.unexpected_targets.dedup();
    report.mismatched_protocols = events.mismatched.clone();
    // 通常の経路とイベント辺をまとめて引く（docs/56 §2「共通の器」）——
    // リージョン跨ぎの判定も、引けなかった報告も、同じ1本の道を通す。
    // 違うのは `calls_per_request` だけ（同じ相手を2度指せば2倍発火する）。
    let to_wire: Vec<(iac_core::TrafficPath, f64)> = derived
        .paths
        .into_iter()
        .map(|p| (p, 1.0))
        .chain(
            event_as_paths
                .into_iter()
                .zip(events.paths.iter().map(|e| e.calls_per_request())),
        )
        .collect();
    // 今回引けた辺——下でこれに無い導出辺を撤去する
    let mut wired_now: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    for (path, calls) in to_wire {
        let ends = (
            board.bindings.owner_of(&path.from),
            board.bindings.owner_of(&path.to),
        );
        let (Some(from), Some(to)) = ends else {
            // 片方が未配置（カタログに無いタイプなど）。黙って落とさない
            let missing = if board.bindings.owner_of(&path.from).is_none() {
                path.from.clone()
            } else {
                path.to.clone()
            };
            report.not_wired.push(UnwiredPath {
                path,
                reason: UnwiredReason::EndpointNotOnBoard { id: missing },
            });
            continue;
        };
        // 手動配線と同じリージョン判定を通す（Global の CloudFront は判定側が通す）
        if !crate::board::wiring::regions_allow_link(
            wiring.catalog,
            &board.graph,
            wiring.default_region,
            from,
            to,
        ) {
            let region_of = |n: NodeId| {
                crate::board::wiring::effective_region(
                    wiring.catalog,
                    &board.graph,
                    wiring.default_region,
                    n,
                )
                .map(str::to_string)
            };
            report.not_wired.push(UnwiredPath {
                reason: UnwiredReason::CrossRegion {
                    from: region_of(from),
                    to: region_of(to),
                },
                path,
            });
            continue;
        }
        let edge = WiredEdge { from, to, path };
        // `connect` は重複と自己ループを弾くので、再取り込みで二重にならない
        if board.graph.connect(from, to) {
            report.wired.push(edge);
        } else {
            report.already_wired.push(edge);
        }
        // 畳んだ数をここで載せる（docs/56 §4.3）——`connect` が既存を弾いても当てる
        // （線は同じでも発火の数は変わりうる）。前回が 1.0 以外なら 1.0 でも書く——
        // 書かないと古い倍率が残る
        if calls != 1.0 || board.graph.edge_spec(from, to).calls_per_request != 1.0 {
            let mut spec = board.graph.edge_spec(from, to);
            spec.calls_per_request = calls;
            board.graph.set_edge_spec(from, to, spec);
        }
        // 正本から導いた辺だと印を付ける——手で引いた辺と区別が付かないと、撤去で巻き添えにする。
        // `already_wired` にも付ける（今回正本からも導けたなら、それは正本の辺）
        board.graph.mark_derived(from, to);
        wired_now.insert((from, to));
    }

    // 正本から消えたイベント辺を撤去する（docs/56 §4.3）——`EventBinding` は派生値なので、
    // 足すだけだと「`Targets` を消して取り込み直したのに線が残る」。
    // 印の付いた辺だけを見る（手で引いた線は巻き添えにしない）。イベント辺だけに絞る
    // （同期の経路は積み残し・docs/56 §10）——広げるなら、ALB → EC2 が消える形まで通しで確かめること。
    let stale: Vec<(NodeId, NodeId)> = board
        .graph
        .derived_edges()
        .filter(|e| !wired_now.contains(e))
        .filter(|(a, b)| {
            let role_of = |n: NodeId| {
                board
                    .graph
                    .node(n)
                    .and_then(|n| wiring.catalog.role_of(&n.service))
            };
            match (role_of(*a), role_of(*b)) {
                (Some(f), Some(t)) => sim_core::is_event_edge(f, t),
                _ => false,
            }
        })
        .collect();
    for (from, to) in stale {
        board.graph.disconnect(from, to);
        // 名前は消す前に引く——対応表は残るが、読むなら先に読んでおく
        let logical_of = |n: NodeId| board.bindings.resources_of(n).first().cloned();
        report.unwired_stale.push(RetiredEdge {
            from,
            to,
            from_logical: logical_of(from),
            to_logical: logical_of(to),
        });
    }

    // 台帳の値 → `Node` の上限（docs/19 §7 の射影）。既存ノードも含めて丸ごと当て直す
    // ——足した側だけだと、既存ノードの上限が古いままになる。
    //
    // `variant` はここでは当て直さない（docs/22 §4.2）。置いたノードには計画の `variant` が
    // 載り、既存ノードは [`BuildError::ExistingBindingDiffersFromPlan`] で食い違いを止めてある。
    // 正本から射影し直すと渡された計画を無視し、その検査が意味を失う
    let mut reservations =
        crate::iac::projection::apply_reserved_concurrency(doc, &board.bindings, &mut board.graph);

    // 台数もここで当てる（docs/43 段2）——この経路は `apply_document_to_board` を通らないので、
    // 足し忘れると「取り込んだ直後だけ台数が効かない」形で出る
    reservations.derived_units = crate::iac::projection::apply_elastic(
        doc,
        &board.bindings,
        &mut board.graph,
        wiring.catalog,
    );
    // スケジュールもここで当てる（docs/56 §5）——編集の側（`apply_document_to_board`）と
    // 同じ関数を、両方の入口から呼ぶ
    reservations.schedules = crate::iac::projection::apply_event_entry(
        doc,
        &board.bindings,
        &mut board.graph,
        wiring.catalog,
    );

    // 建物にならなかったぶんの報告だけ足す（docs/24 段3）。この事実の持ち主は射影の側
    // （`ReservationReport`）——`not_placed` は保存されないので、出入りすると消える。
    // 作り手を射影と1本にしてある（`apply_variants` も同じ関数を呼ぶ）ので、取り込み直後と
    // 編集後で同じ字面が出る（docs/24 §5）。`graph` を渡さないので `variant` は動かない。
    // [`BuildReport`] には足さない（[`BuildReport::accounted`] は計画の件数と一致する契約）
    crate::iac::projection::report_variants_without_a_building(
        plan,
        wiring.catalog,
        &board.bindings,
        overrides,
        &mut reservations,
    );

    // 使えなかった上書きも取り込み直後から言う（docs/25 §8.2）——呼ばないと、
    // 手で書いたセーブを読み込んだ直後だけ黙る。盤面は触らない
    crate::iac::projection::report_rejected_overrides(
        plan,
        wiring.catalog,
        &board.bindings,
        overrides,
        &mut reservations,
    );

    // 組み上げた後の `check_integrity` は置かない（理由はモジュールの説明）
    Ok(Built {
        board,
        report,
        reservations,
    })
}

/// 取り込み先の対応表を全部見る。
///
/// 計画の側から辿ると `Placeable` の行しか通らないので、主リソースでない結び付き
/// （`Listener1` → `NodeId(42)` など）が素通りする。[`check_integrity`] も「正本に在るか」
/// しか見ない。[`check_plan_covers_document`] と [`check_integrity`] の後に呼ぶ——
/// 通っていれば、結ばれている `LogicalId` は必ず計画に在る。
fn check_board_bindings(
    plan: &ImportPlan,
    into: &Board,
    overrides: &SimOverrides,
    catalog: &Catalog,
) -> Result<(), BuildError> {
    for (node, ids) in into.bindings.nodes() {
        for id in ids {
            if into.graph.node(node).is_none() {
                return Err(BuildError::BindingWithoutNode {
                    id: id.clone(),
                    node,
                });
            }
            let entry = plan
                .get(id)
                .expect("対応表のIDは正本に在り、正本と計画は1対1（入口で検査済み）");
            // ここも実効の配置で見る（docs/25 §2）——導出だけで見ると、
            // 上書きで置いた建物が次の取り込みで「主リソースでない」と拒まれる
            if let EffectivePlacement::Unplaced { reason } =
                effective_variant(entry, overrides, catalog).placement
            {
                return Err(BuildError::BindingToUnplaceableResource {
                    id: id.clone(),
                    node,
                    reason,
                });
            }
        }
        // 1ノードが所有する主リソースは1つ（docs/17 §9-1）。ここまでで全部 `Placeable` と
        // 分かっているので、2つ以上あれば違反
        if ids.len() > 1 {
            return Err(BuildError::NodeOwnsMultiplePrimaryResources {
                node,
                ids: ids.to_vec(),
            });
        }
    }
    Ok(())
}

/// 計画が正本を過不足なく1対1で覆っているか。
///
/// 崩れると、どの区分にも入らないリソースが黙って生まれる。生成経路（`plan_import`）が
/// 正しいことに寄りかからない——計画と正本は別々に運ばれてくるし、手でも組める。
fn check_plan_covers_document(plan: &ImportPlan, doc: &IaCDocument) -> Result<(), BuildError> {
    let mut seen = BTreeSet::new();
    let mut duplicated = BTreeSet::new();
    let mut only_in_plan = Vec::new();
    for entry in &plan.entries {
        if !seen.insert(&entry.logical_id) {
            duplicated.insert(entry.logical_id.clone());
        }
        if !doc.resources.contains(&entry.logical_id) {
            only_in_plan.push(entry.logical_id.clone());
        }
    }
    let only_in_document: Vec<LogicalId> = doc
        .resources
        .iter()
        .map(|(id, _)| id)
        .filter(|id| !seen.contains(id))
        .cloned()
        .collect();

    if only_in_plan.is_empty() && only_in_document.is_empty() && duplicated.is_empty() {
        return Ok(());
    }
    only_in_plan.sort();
    only_in_plan.dedup();
    Err(BuildError::PlanDoesNotMatchDocument {
        only_in_plan,
        only_in_document,
        duplicated: duplicated.into_iter().collect(),
    })
}

/// 線で繋がっている集合を出す（docs/14 §2.4a 契約2・3）。
///
/// 返すのは `鍵 → その集合の代表`。代表は集合で最小の鍵——入力の順に
/// 依らない（「最初に見つけたもの」だと、テンプレートのキー順だけで盤面の並びが変わる）。
/// 向きは見ない（無向として辿る）。繋がりの無い鍵は入らず、呼び側が自分を代表とする。
fn components<K: Ord + Clone>(links: impl IntoIterator<Item = (K, K)>) -> BTreeMap<K, K> {
    let mut adjacent: BTreeMap<K, BTreeSet<K>> = BTreeMap::new();
    for (from, to) in links {
        adjacent.entry(from.clone()).or_default().insert(to.clone());
        adjacent.entry(to).or_default().insert(from);
    }
    let mut out = BTreeMap::new();
    for start in adjacent.keys() {
        if out.contains_key(start) {
            continue;
        }
        let mut seen: BTreeSet<&K> = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(here) = stack.pop() {
            if !seen.insert(here) {
                continue;
            }
            stack.extend(adjacent.get(here).into_iter().flatten());
        }
        // 最小を代表にする（上の理由）。`BTreeSet` なので先頭が最小
        let rep = (*seen.iter().next().expect("空の集合は作られない")).clone();
        for id in seen {
            out.insert(id.clone(), rep.clone());
        }
    }
    out
}

/// 正本から引く、建物の所属（docs/28 §4.5・§4.8）。矩形から逆算しない。
pub(crate) struct Membership {
    subnet_of: BTreeMap<LogicalId, LogicalId>,
    /// VPC には居るが単一 Subnet に割り当てられないもの（§4.8）も入る——ALB の `Subnets`（配列）など
    vpc_of: BTreeMap<LogicalId, LogicalId>,
    subnets: BTreeSet<LogicalId>,
    /// Subnet → 親の VPC
    parent_of: BTreeMap<LogicalId, LogicalId>,
}

impl Membership {
    pub(crate) fn of(props: &iac_core::IaCProperties) -> Self {
        let by_member = |frames: BTreeMap<LogicalId, Vec<LogicalId>>| {
            frames
                .into_iter()
                .flat_map(|(frame, ids)| ids.into_iter().map(move |id| (id, frame.clone())))
                .collect()
        };
        let frames = iac_core::enclosure::enclosures_of(props);
        Self {
            subnet_of: by_member(iac_core::enclosure::subnet_members(props)),
            vpc_of: by_member(iac_core::vpc_reach::vpc_members(props)),
            subnets: frames
                .iter()
                .filter(|e| e.kind == iac_core::enclosure::EnclosureKind::Subnet)
                .map(|e| e.id.clone())
                .collect(),
            parent_of: frames
                .into_iter()
                .filter_map(|e| e.parent.map(|p| (e.id, p)))
                .collect(),
        }
    }

    pub(crate) fn group_of(&self, id: &LogicalId) -> SeatGroup {
        match (self.subnet_of.get(id), self.vpc_of.get(id)) {
            (Some(s), _) => SeatGroup::Subnet {
                vpc: self.parent_of.get(s).cloned(),
                subnet: s.clone(),
            },
            (None, Some(v)) => SeatGroup::VpcOnly(v.clone()),
            (None, None) => SeatGroup::Loose,
        }
    }

    /// 中身の無い囲い（Subnet か VPC）そのものに席を取るときの所属
    pub(crate) fn group_of_empty(&self, frame: &LogicalId) -> SeatGroup {
        if self.subnets.contains(frame) {
            SeatGroup::Subnet {
                vpc: self.parent_of.get(frame).cloned(),
                subnet: frame.clone(),
            }
        } else {
            SeatGroup::VpcOnly(frame.clone())
        }
    }
}

/// 並べるもの1つぶん（[`seating_order`]）。
pub(crate) struct ToSeat<K> {
    pub(crate) key: K,
    pub(crate) group: SeatGroup,
    /// 入口から終端への席（`board::wiring::service_flow_rank`）
    pub(crate) rank: u8,
}

/// 席を取る順（純関数・docs/14 §2.4a 契約2・3、docs/28 §4.4）。返すのは `items` の添字。
///
/// - 第一の鍵は所属。Subnet に属するものから先に席を取る（docs/28 §4.8）——属さないもの（ALB など）が
///   先に真ん中を取ると、後から来た Subnet の矩形がその建物を飲み込む。同じ Subnet は一塊にする
///   ——散らばると囲いの矩形が食い込み、どこに属するかが読めない。
/// - その内側で、線で繋がったものを一続きにする（役割だけで並べると、全部の LB が先頭に固まり、
///   その先の EC2 が盤面の反対側になる）。
/// - 集合の順位はその集合で最も入口寄りの席、同じなら代表の鍵で割る（代表を先頭の鍵にすると、
///   線が無い盤面で入口→終端の並びが壊れる）。集合の中も入口から終端へ、同じ席の中は鍵の順
///   （並びが揺れると毎回違う盤面になる・契約3）。
pub(crate) fn seating_order<K: Ord + Clone>(
    items: &[ToSeat<K>],
    links: impl IntoIterator<Item = (K, K)>,
) -> Vec<usize> {
    let component = components(links);
    let rep_of = |key: &K| component.get(key).unwrap_or(key).clone();
    let mut best: BTreeMap<K, u8> = BTreeMap::new();
    for item in items {
        best.entry(rep_of(&item.key))
            .and_modify(|b| *b = (*b).min(item.rank))
            .or_insert(item.rank);
    }
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_cached_key(|k| {
        let item = &items[*k];
        let (class, subnet) = match &item.group {
            SeatGroup::Subnet { subnet, .. } => (0u8, Some(subnet.clone())),
            SeatGroup::VpcOnly(_) => (1, None),
            SeatGroup::Loose => (2, None),
        };
        let rep = rep_of(&item.key);
        (class, subnet, best[&rep], rep, item.rank, item.key.clone())
    });
    order
}

/// この論理IDは囲いとして描かれるか（純関数・docs/28 §2.1）。
///
/// 判定は「実際に囲いになった集合に居るか」だけ。型名で決めると、導出が失敗しても
/// 「囲いになった」ことにされ、画面に何も出ていないのに報告も消える。
pub fn is_drawn_as_enclosure(enclosures: &BTreeSet<LogicalId>, id: &LogicalId) -> bool {
    enclosures.contains(id)
}

/// どの囲いに属するか（席を配るときの鍵・docs/28 §4.5）。
///
/// VPC と Subnet の2段で持つ——`Subnet` だけだと、別々の VPC の Subnet が隣り合ったときに
/// VPC の矩形（Subnet の外へさらに1マス）が食い込む。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeatGroup {
    /// どの囲いにも属さない（VPC すら正本から決められない）。
    /// どの囲いの枠にも入れない——入ると、属していないのに属して見える
    Loose,
    /// VPC には居るが、単一の Subnet には割り当てられない（§4.8）。
    /// ALB の `Subnets`（配列）・Lambda の `VpcConfig.SubnetIds` など。
    /// その VPC の中・どの Subnet の外へ置く
    VpcOnly(LogicalId),
    /// Subnet に属する（単一の `SubnetId`）。
    Subnet {
        vpc: Option<LogicalId>,
        subnet: LogicalId,
    },
}

/// 同じ囲いを一塊にして席を配る（純関数・docs/28 §4.4）。
///
/// `groups[i]` は `free` へ配る順に並んだ所属。返すのは同じ並びのマス。足りなければ `None`
/// ——半分だけ置いた盤面を返さない。
///
/// 並べ替えだけでは足りない——順に詰めると隣の塊の建物が1マス隣になり、矩形が食い込む。
/// そこで置くたびに、その塊の矩形（外接矩形＋余白）が他の矩形と重ならないかを見る。
/// マスどうしの距離で近似すると、細長い塊が別の塊をまたいで囲う形を見逃す。
/// 余白は `enclosure_layout` の定数を読む（写すと、変えたときここだけ古くなる）。
///
/// 守る不変条件（docs/28 §4.5・試験で見る）:
///
/// | | |
/// |---|---|
/// | 異なる VPC の矩形 | 重ならない |
/// | 同じ VPC の中の Subnet どうし | 重ならない |
/// | Subnet の矩形 | 所属する VPC の矩形の中に収まる（外接矩形なので自然に成り立つ） |
///
/// 矩形から所属を逆算しない——所属は正本が決めたものを引数で受けている。
///
/// 公開しているのは、順に依らないことを試験から直に試せるようにするため。
pub fn seat_groups(free: &[(i32, i32)], groups: &[SeatGroup]) -> Option<Vec<(i32, i32)>> {
    seat_each(groups, 0, |_, _| free.to_vec())
}

/// [`seat_groups`] の本体。条件は同じで、試すマスの順と建物の間隔を呼び手が決める。
///
/// `wanted(i, これまでの席)` は `groups[i]` に試すマスを、よい順に返す。`gap` は建物どうしの間に
/// 必ず空けるマスの数。
pub(crate) fn seat_each(
    groups: &[SeatGroup],
    gap: i32,
    mut wanted: impl FnMut(usize, &[(i32, i32)]) -> Vec<(i32, i32)>,
) -> Option<Vec<(i32, i32)>> {
    // 違う VPC どうしを離す幅（`VPC_GAP`）も同じ1箇所から読む
    use crate::board::enclosure_layout::{CellRect, SUBNET_GAP, SUBNET_PAD, VPC_GAP, VPC_PAD};

    // Subnet ごとの外接矩形と、VPC ごとの外接矩形を別々に積む
    let mut subnet_box: BTreeMap<LogicalId, CellRect> = BTreeMap::new();
    let mut vpc_box: BTreeMap<LogicalId, CellRect> = BTreeMap::new();
    let mut out: Vec<(i32, i32)> = Vec::with_capacity(groups.len());
    // Subnet の外に置いた建物のマス（`Loose` / `VpcOnly`）。後から来た Subnet の矩形が
    // これを飲み込まないようにする（順序だけに頼らない）
    let mut outsiders: Vec<(i32, i32)> = Vec::new();

    for (i, group) in groups.iter().enumerate() {
        let mut chosen = None;
        for cell in &wanted(i, &out) {
            let near = |c: &(i32, i32)| (c.0 - cell.0).abs().max((c.1 - cell.1).abs()) <= gap;
            if out.iter().any(near) {
                continue;
            }
            let grow = |b: &BTreeMap<LogicalId, CellRect>, k: &LogicalId, pad: i32| {
                let mut r = b.get(k).copied().unwrap_or(CellRect::cell(*cell));
                r.include(*cell);
                r.grown(pad)
            };
            // どの Subnet の枠にも入らない（docs/28 §4.8）——属していない建物が枠の中に
            // 見えると、画面が嘘をつく
            let outside_all_subnets = |mine: CellRect, skip: Option<&LogicalId>| {
                subnet_box
                    .iter()
                    .all(|(id, r)| Some(id) == skip || !overlaps(mine, r.grown(SUBNET_PAD)))
            };
            let ok = match group {
                // どの囲いの枠にも入らない
                SeatGroup::Loose => {
                    let mine = CellRect::cell(*cell);
                    outside_all_subnets(mine, None)
                        && vpc_box
                            .values()
                            .all(|r| !overlaps(mine, r.grown(SUBNET_PAD + VPC_PAD)))
                }
                // その VPC の中・どの Subnet の外
                SeatGroup::VpcOnly(v) => {
                    let mine = grow(&vpc_box, v, SUBNET_PAD + VPC_PAD);
                    outside_all_subnets(CellRect::cell(*cell), None)
                        && vpc_box.iter().all(|(other, r)| {
                            other == v
                                || !overlaps(mine.grown(VPC_GAP), r.grown(SUBNET_PAD + VPC_PAD))
                        })
                }
                SeatGroup::Subnet { vpc, subnet } => {
                    // 1. 同じ VPC の中の別 Subnet と重ならない。辺・角も共有しない（`SUBNET_GAP`）
                    // ——隣り合うと1つの枠を2分割したように見える
                    let mine = grow(&subnet_box, subnet, SUBNET_PAD);
                    let siblings_ok = outside_all_subnets(mine.grown(SUBNET_GAP), Some(subnet))
                        // 外に置いた建物を飲み込まない
                        && !outsiders.iter().any(|c| mine.contains(*c));
                    // 2. 別の VPC の矩形と重ならない（Subnet より1マス外）
                    let vpcs_ok = match vpc {
                        Some(v) => {
                            let mine = grow(&vpc_box, v, SUBNET_PAD + VPC_PAD);
                            vpc_box.iter().all(|(other, r)| {
                                other == v
                                    || !overlaps(mine.grown(VPC_GAP), r.grown(SUBNET_PAD + VPC_PAD))
                            })
                        }
                        // VPC の分からない Subnet（親が正本に無い）は
                        // 他の VPC の中へ入れない——`vpc_box` 全部を避ける
                        None => {
                            let mine = grow(&subnet_box, subnet, SUBNET_PAD + VPC_PAD);
                            vpc_box
                                .values()
                                .all(|r| !overlaps(mine, r.grown(SUBNET_PAD + VPC_PAD)))
                        }
                    };
                    siblings_ok && vpcs_ok
                }
            };
            if ok {
                chosen = Some(*cell);
                break;
            }
        }
        // 置ける席が無い——盤面が足りないのと同じ扱いにする
        let cell = chosen?;
        let note = |b: &mut BTreeMap<LogicalId, CellRect>, k: &LogicalId| {
            b.entry(k.clone())
                .and_modify(|r| r.include(cell))
                .or_insert_with(|| CellRect::cell(cell));
        };
        match group {
            SeatGroup::Loose => outsiders.push(cell),
            SeatGroup::VpcOnly(v) => {
                note(&mut vpc_box, v);
                outsiders.push(cell);
            }
            SeatGroup::Subnet { vpc, subnet } => {
                note(&mut subnet_box, subnet);
                if let Some(v) = vpc {
                    note(&mut vpc_box, v);
                }
            }
        }
        out.push(cell);
    }
    Some(out)
}

/// 2つの矩形が重なるか（両端を含む）。
fn overlaps(
    a: crate::board::enclosure_layout::CellRect,
    b: crate::board::enclosure_layout::CellRect,
) -> bool {
    a.min.0 <= b.max.0 && b.min.0 <= a.max.0 && a.min.1 <= b.max.1 && b.min.1 <= a.max.1
}

/// 取り込んだものを置ける席（純関数・docs/28 §4.5）。
///
/// 中央寄りから配る——アイソ投影では `(0,0)` は菱形の一番上の角で、隅から配ると囲いの
/// 矩形が盤面へ丸められて余白が消え、ラベルが重なる（docs/28 §2.1.4）。
/// 並びは中心からの距離、同じなら `(x, y)` 順（同点の扱いを実装依存にしない）。
///
/// 公開しているのは、試験が同じ順を読むため——「席の順」をマス座標の順で代用すると、
/// 配り方を変えた瞬間に嘘になる。
///
/// 渡された `layout` の中だけを配る——`GLOBAL` 帯（`GLOBAL_ROW`）はこの範囲に入らない。
/// 既存の建物と囲いは `occupied` が持つ。
pub fn free_cells(layout: Layout, occupied: &BTreeSet<(i32, i32)>) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    for x in 0..layout.width {
        for y in 0..layout.height {
            if !occupied.contains(&(x, y)) {
                out.push((x, y));
            }
        }
    }
    // 中心からの距離（2倍して整数のまま比べる——偶数幅で中心がマスの間に来る）
    let (cx, cy) = (layout.width - 1, layout.height - 1);
    let dist2 = |c: &(i32, i32)| {
        let (dx, dy) = (2 * c.0 - cx, 2 * c.1 - cy);
        dx * dx + dy * dy
    };
    out.sort_by_key(|c| (dist2(c), c.0, c.1));
    out
}
