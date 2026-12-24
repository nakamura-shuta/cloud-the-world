//! 手動配線の操作（docs/05 §3・06 §3・07 §5）。
//!
//! 繋げるかどうかの規則の正本は `board::wiring`（純関数）。ここは入力を `project::apply_connect`
//! ・`apply_disconnect` へ変換するだけで、当たり判定の幾何も純関数に切り出してある。
//!
//! 操作できるのは設計中と、実行中の一時停止時（警報停止を含む）だけ——時間が流れている間に
//! 繋ぎ替えると、いまの結果がどの構成のものか言えなくなる。

use bevy::prelude::*;
use sim_core::{Catalog, NodeId};

use crate::board::wiring;
use crate::content::CatalogRes;
use crate::play::Phase;
use crate::play::design::city::{CityGraph, cell_to_world, sync_sim_graph};
use crate::play::placement::cursor_world;
use crate::play::rendering::buildings::{SpriteAssets, appearance_size, node_at_world};
use crate::play::simulation::run::SimRes;

/// 接続ハンドル（建物の右肩に出る丸）の半径。クリック判定もこの距離で行う
const HANDLE_R: f32 = 6.0;
/// ハンドルを表示し始めるカーソル距離（建物とハンドルの隙間を跨げる程度に広く取る）
const HANDLE_REVEAL: f32 = 30.0;
/// 接続線をクリックしたとみなす距離
const LINE_HIT: f32 = 7.0;

/// 手動配線の進行状態 + 「このフレームのクリックを配線が消費したか」。
///
/// 消費フラグが要るのは、配置・撤去・移動と同じ左右のボタンを共有しているため——無いと、
/// ハンドルからのドラッグで建物の移動も始まる、取り消しの右クリックで建物が消える、が起きる。
#[derive(Resource, Default)]
pub struct LinkDrag {
    /// ドラッグ元のノード（ハンドルを掴んでいる間 Some）
    pub from: Option<NodeId>,
    /// 配線側がこのフレームの押下/離しを処理した
    pub consumed_click: bool,
}

impl LinkDrag {
    /// 配置・撤去・移動の各システムが「今フレームは手を出さない」を判断するための問い合わせ。
    pub fn blocks_pointer(&self) -> bool {
        self.from.is_some() || self.consumed_click
    }
}

/// 選択中の接続線。辺そのもの (from, to) で持つ——添字で持つと、撤去や切断で並びがずれて別の線を指す。
/// ノード撤去・ミッション再開始・切断後は `prune_selected_edge` / `enter_sandbox` が自動解除する。
#[derive(Resource, Default)]
pub struct SelectedEdge(pub Option<(NodeId, NodeId)>);

/// カーソル位置に重なる既存の接続線（最も近いもの）。
fn edge_at(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    world: Vec2,
) -> Option<(NodeId, NodeId)> {
    let mut best: Option<((NodeId, NodeId), f32)> = None;
    for (a, b) in city.graph.edges() {
        // 映していない線は掴めない。射影後の座標で測る（docs/28 §1）——`pos` を直に読むと、
        // 見えていない線を元の座標で掴める
        let (Some(pa), Some(pb)) = (
            proj.display_pos(city, *a).filter(|_| proj.is_shown(*a)),
            proj.display_pos(city, *b).filter(|_| proj.is_shown(*b)),
        ) else {
            continue;
        };
        let d = dist_to_segment(world, cell_to_world(pa), cell_to_world(pb));
        if d <= LINE_HIT && best.is_none_or(|(_, bd)| d < bd) {
            best = Some(((*a, *b), d));
        }
    }
    best.map(|(e, _)| e)
}

/// カーソル下にあるもの。判定順（[`pointer_target`]）が当たり判定の優先順位の正本（docs/05 §3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PointerTarget {
    /// 接続ハンドル（掴んで配線を始める）
    Handle(NodeId),
    /// 建物
    Building(NodeId),
    /// 既存の接続線（クリックで選択）
    Edge((NodeId, NodeId)),
    /// 地面（配置・選択解除）
    Ground,
}

/// 当たり判定を1か所に集約する。
///
/// 建物を線より先に見る——線は建物の下を通ることがあり、先に見ると建物のクリックを奪う。
/// ハンドルは配線できないフェーズでは無いので、`wiring` で落とす。
fn pointer_target(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &Catalog,
    assets: &SpriteAssets,
    world: Vec2,
    wiring: bool,
) -> PointerTarget {
    if wiring && let Some(id) = handle_at(city, proj, catalog, assets, world) {
        return PointerTarget::Handle(id);
    }
    if let Some(id) = node_at_world(city, proj, catalog, assets, world) {
        return PointerTarget::Building(id);
    }
    if let Some(e) = edge_at(city, proj, world) {
        return PointerTarget::Edge(e);
    }
    PointerTarget::Ground
}

/// 選択中の線を切る。`allowed` が false（時間が流れている間）なら何もせず、選択は保つ
/// ——実行中は「読めるが切れない」が仕様。戻り値は実際に切ったか（シムへの反映に使う）。
pub fn cut_selected(city: &mut CityGraph, selected: &mut SelectedEdge, allowed: bool) -> bool {
    if !allowed {
        return false;
    }
    let Some((from, to)) = selected.0 else {
        return false;
    };
    // 設計を書くのは `play::project` だけ（docs/59 §18.8）
    if crate::play::project::apply_disconnect(city, from, to) {
        selected.0 = None;
        true
    } else {
        // 既に消えている辺（撤去と競合した等）。選択だけ落とす
        selected.0 = None;
        false
    }
}

/// 配線操作が可能か（設計フェーズ、または実行中の一時停止かつ結果表示前）。
pub(crate) fn wiring_allowed(phase: &Phase, sim: Option<&SimRes>) -> bool {
    match phase {
        Phase::Design => true,
        Phase::Run => sim.is_some_and(|s| s.paused && s.outcome.is_none()),
    }
}

/// 接続ハンドルのワールド座標（建物の右肩）。
fn handle_pos(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &Catalog,
    assets: &SpriteAssets,
    id: NodeId,
) -> Option<Vec2> {
    let node = city.graph.node(id)?;
    // 映していないノードには出さず、射影後の座標で置く（docs/28 §1）——`node_at_world` と
    // 同じ答えを読む。`pos` を直に読むと、隠した建物や帯へ射影した Global の丸が元の座標に残る
    if !proj.is_shown(id) {
        return None;
    }
    let (base, _) = proj.drawn_at(city, id)?;
    let size = appearance_size(&node.service, catalog, assets);
    Some(Vec2::new(
        base.x + size.x / 2.0 + HANDLE_R * 0.5,
        base.y + size.y * 0.6,
    ))
}

/// カーソル位置にあるハンドル（重なったら最も近いもの）。
fn handle_at(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &Catalog,
    assets: &SpriteAssets,
    world: Vec2,
) -> Option<NodeId> {
    let mut best: Option<(NodeId, f32)> = None;
    for node in city.graph.nodes() {
        let Some(p) = handle_pos(city, proj, catalog, assets, node.id) else {
            continue;
        };
        let d = p.distance(world);
        if d <= HANDLE_R * 1.6 && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((node.id, d));
        }
    }
    best.map(|(id, _)| id)
}

/// 点と線分の距離（接続線のクリック判定用）。
fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= f32::EPSILON {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// ドラッグ先へ落としたときに何が起きるか。色分けと実処理で同じ判断を使う。
///
/// 既に繋がった相手へ落としても切断しない（2026-07-30 にトグルを廃止）——作る操作と壊す操作を
/// 分ける。トグルだと、狙いを外したとき保ちたかった線が黙って消える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAction {
    Connect,
    /// 発火の辺（docs/41 §5-4）。`Connect` と別の言葉にする——同じだと待たないことが伝わらない。
    /// 線も破線で描く（`rendering::traffic::edge_look`。色だけに頼らない・docs/28 §4.7）
    ConnectEvent,
    /// 既に繋がっている＝何もしない（冪等）
    AlreadyLinked,
    /// Roleの向きとして意味がない（LB→DB直結など）
    Invalid,
    /// 向きが逆——この向きは繋がらないが、逆向きなら繋がる（`Lambda → SNS`・`EC2 → ALB` など）。
    ///
    /// `Invalid` と分ける——直し方が違う（相手から引き直せば済む）。`Invalid` の文言だけでは
    /// 「組み合わせが悪い」としか読めない。
    WrongWay,
    /// 向きが逆で、引き直しても地域・VPC・輪のどれかで断られる
    WrongWayBlocked,
    /// リージョンを跨いでいる（docs/07 §10.2-1: v1では同一リージョン内のみ）。
    /// `Invalid` と分ける——「繋がらない組み合わせ」と「海を渡れない」は直し方が別
    CrossRegion,
    /// 別々の VPC に居る（docs/28 §4.3）。リージョン跨ぎと分ける——同じ VPC の Subnet へ移すと繋がる
    CrossVpc,
    /// 繋ぐと需要駆動の経路に循環ができる（docs/07 §11.2-3: v1では拒否）
    Cycle,
}

/// 落としたときに何が起こるか（`LinkAction::on_drop` の結果）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropResult {
    /// 繋ぐ
    Connect,
    /// 何も起きないのが正（冪等な操作を失敗のように見せない）
    Silent,
    /// 断った理由を報せに残す（文言は `hint()`）
    Say,
}

impl LinkAction {
    /// 全変種。試験がここから回すので、増やしたらここも増やす（`match` と違い、コンパイルは気付かせない）。
    pub const ALL: [LinkAction; 9] = [
        LinkAction::Connect,
        LinkAction::ConnectEvent,
        LinkAction::AlreadyLinked,
        LinkAction::CrossRegion,
        LinkAction::CrossVpc,
        LinkAction::Cycle,
        LinkAction::WrongWay,
        LinkAction::WrongWayBlocked,
        LinkAction::Invalid,
    ];

    /// この判定は実際に繋ぐか。`== LinkAction::Connect` と書かない——繋ぐ変種が増えたとき、
    /// 予告だけ出て繋がらない辺ができる（`ConnectEvent` で踏んだ）。
    pub fn connects(self) -> bool {
        matches!(self, LinkAction::Connect | LinkAction::ConnectEvent)
    }

    /// 色の意味を言葉でも出す（docs/14・2026-08-02 利用者承認）——色覚の差があり、
    /// 色だけでは「なぜ繋がらないか」が分からない。
    pub fn label(self) -> &'static str {
        match self {
            LinkAction::Connect => "つながります",
            LinkAction::ConnectEvent => "つながります（非同期）",
            LinkAction::AlreadyLinked => "もうつながっています",
            LinkAction::CrossRegion => "地域がちがいます",
            LinkAction::CrossVpc => "VPC がちがいます",
            LinkAction::Cycle => "輪になります",
            LinkAction::WrongWay => "向きが逆です",
            LinkAction::WrongWayBlocked => "向きを変えてもつながりません",
            LinkAction::Invalid => "この向きではつながりません",
        }
    }

    /// 離したときに何をするか（docs/50 §4.2 判断7）。列挙で返すので、呼び側の `match` の腕が
    /// そのまま報せの入口になる。
    pub fn on_drop(self) -> DropResult {
        match self {
            LinkAction::Connect | LinkAction::ConnectEvent => DropResult::Connect,
            LinkAction::AlreadyLinked => DropResult::Silent,
            // 掴んでいる間の札は離した瞬間に消えるので、理由は報せに残す
            LinkAction::Invalid
            | LinkAction::CrossRegion
            | LinkAction::CrossVpc
            | LinkAction::Cycle
            | LinkAction::WrongWay
            | LinkAction::WrongWayBlocked => DropResult::Say,
        }
    }

    /// 次の一手。理由だけ言われても直しようが無い。
    pub fn hint(self) -> &'static str {
        match self {
            LinkAction::Connect => "離すとつながります",
            LinkAction::ConnectEvent => "離すとつながります（非同期。置いた側は待ちません）",
            LinkAction::AlreadyLinked => "すでにつながっています（何も起きません）",
            LinkAction::CrossRegion => "同じリージョンへ引っ越すとつながります",
            LinkAction::CrossVpc => "同じ VPC の Subnet へ移すとつながります（枠へドラッグ）",
            LinkAction::Cycle => "この向きだと輪になります。逆向きか別の相手へ",
            LinkAction::WrongWay => "相手の建物から引くとつながります（上流→下流の向きで）",
            LinkAction::WrongWayBlocked => {
                "向きが逆です。向きを変えても、地域か VPC がちがうか、輪になるため断られます"
            }
            LinkAction::Invalid => "この役割どうしはつながりません（入口→終端の向きで）",
        }
    }

    /// 色。gizmo と egui が同じ値を使う（別々に持つと線と文言の色が食い違う）。
    pub fn rgb(self) -> [f32; 3] {
        match self {
            LinkAction::Connect => [0.4, 1.0, 0.5],
            // 繋がる仲間なので緑寄りだが、同じ色にはしない
            LinkAction::ConnectEvent => [0.55, 0.95, 0.75],
            LinkAction::AlreadyLinked => [0.45, 0.7, 1.0],
            LinkAction::CrossRegion => [0.85, 0.45, 1.0],
            // リージョン跨ぎと近い色にしない（理由が違う）
            LinkAction::CrossVpc => [0.4, 0.75, 0.95],
            LinkAction::Cycle => [1.0, 0.6, 0.2],
            // 引き直せば繋がるので、拒否の赤とも `Cycle` の橙とも分ける
            LinkAction::WrongWay => [1.0, 0.85, 0.35],
            LinkAction::WrongWayBlocked => [0.95, 0.5, 0.55],
            LinkAction::Invalid => [1.0, 0.35, 0.3],
        }
    }
}

/// ドラッグ中の判定。文言をカーソルの近くへ出すために持つ。
///
/// 線を描く側（`draw_wiring_overlay`）が入れ、`hud` が[取り出して消す](take_hint)——`Update` で
/// 入れて egui のパス（`PostUpdate`）で読むので同じフレーム。消すのは読む側: 描く側の先頭で
/// 消すと、早期 return が1つ増えただけで前フレームの判定が残る。
#[derive(Resource, Default)]
pub struct LinkHint(pub Option<LinkAction>);

/// 判定を取り出して消す。`hud` が毎フレーム呼ぶので、書かれなかったフレームには何も出ない。
pub fn take_hint(hint: &mut LinkHint) -> Option<LinkAction> {
    hint.0.take()
}

/// この2ノードは VPC の境界を越えていないか（docs/28 §4.3）。リージョン判定に足すもので、
/// 置き換えない（[`link_action`] が両方を通す）。
///
/// 拒否するのは「どちらの VPC も分かっていて、違う」ときだけ（2026-08-08 固定）。
/// `iac_core::vpc_reach` は分からないときも拒否する診断だが、配線は操作ポリシーなので同じにしない
/// ——正本を持たない建物があり、ALB は `Subnets`（配列）なので VPC が「不明」になる（§4.2.1）。
/// 「分からない＝繋げない」にすると、ALB → EC2 という最も普通の構成が繋げない。
fn vpc_allows_link(
    city: &CityGraph,
    iac: &crate::play::design::document::IaCState,
    from: NodeId,
    to: NodeId,
) -> bool {
    use iac_core::vpc_reach::NotReachable;
    let _ = city;
    let logical = |n: NodeId| iac.resources_of(n).first().cloned();
    let (Some(a), Some(b)) = (logical(from), logical(to)) else {
        // 正本を持たない建物——VPC の話に乗っていない
        return true;
    };
    match iac_core::vpc_reach::same_vpc(iac.resources(), &a, &b) {
        Ok(()) => true,
        Err(NotReachable::DifferentVpc { .. }) => false,
        // 分からないものは通す。`AmbiguousVpc`（複数の VPC に辿り着く）も分からない側
        // ——どれか1つを選んで拒否すると、実物と違う理由で止める
        Err(
            NotReachable::UnknownVpc { .. }
            | NotReachable::UnresolvedReference { .. }
            | NotReachable::AmbiguousVpc { .. },
        ) => true,
    }
}

pub fn link_action(
    city: &CityGraph,
    catalog: &Catalog,
    iac: &crate::play::design::document::IaCState,
    from: NodeId,
    to: NodeId,
) -> LinkAction {
    if from == to {
        return LinkAction::Invalid;
    }
    if city.graph.edges().contains(&(from, to)) {
        return LinkAction::AlreadyLinked;
    }
    // 判定はサービス単位（docs/46 §12）——`Role::Cache` は CDN とアプリ層の2つの位置に立つ
    let defs = (
        city.graph
            .node(from)
            .and_then(|n| catalog.resolve(&n.service)),
        city.graph
            .node(to)
            .and_then(|n| catalog.resolve(&n.service)),
    );
    match defs {
        // variant まで見る（docs/57 §4.3）——`can_connect` だけだと `FIFO Topic → Lambda` が引ける
        (Some(a), Some(b)) if wiring::can_connect_variant(a, b) => {
            let (a, b) = (a.0, b.0);
            if !regions_allow_link(city, catalog, from, to) {
                LinkAction::CrossRegion
            // リージョン判定の後に AND で足す（docs/28 §4.3）
            } else if !vpc_allows_link(city, iac, from, to) {
                LinkAction::CrossVpc
            } else if !link_keeps_graph_acyclic(city, from, to) {
                LinkAction::Cycle
            } else if wiring::is_event_edge(a.role, b.role) {
                LinkAction::ConnectEvent
            } else {
                LinkAction::Connect
            }
        }
        // 逆向きなら繋がるか。逆向きの判定をそのまま訊く（条件を写さない）——種類だけを見ると、
        // 引き直してから地域・VPC・輪で断られる。種類が逆なので、訊き返すのは1度で済む
        (Some(a), Some(b)) if wiring::can_connect_variant(b, a) => {
            match link_action(city, catalog, iac, to, from) {
                back if back.connects() => LinkAction::WrongWay,
                // 逆向きの線がもう在る
                LinkAction::AlreadyLinked => LinkAction::AlreadyLinked,
                _ => LinkAction::WrongWayBlocked,
            }
        }
        _ => LinkAction::Invalid,
    }
}

/// この接続が需要駆動の循環を作らないか（docs/07 §11.2-3）。
///
/// 判定は sim_core の `has_demand_cycle` の1本——RON の検証と別に書くと、繋いで循環を作る抜け道ができる。
pub(crate) fn link_keeps_graph_acyclic(city: &CityGraph, from: NodeId, to: NodeId) -> bool {
    // NodeId は歯抜けになりうるので、判定用に 0..n の添字へ詰め直す
    let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
    let index_of = |id: NodeId| ids.iter().position(|x| *x == id);
    let (Some(a), Some(b)) = (index_of(from), index_of(to)) else {
        return true; // 解決できないノードは他の検査が弾く
    };
    let mut edges: Vec<(usize, usize)> = city
        .graph
        .edges()
        .iter()
        .filter_map(|(f, t)| index_of(*f).zip(index_of(*t)))
        .collect();
    edges.push((a, b));
    sim_core::has_demand_cycle(ids.len(), &edges).is_none()
}

/// 2ノードが同じリージョンに居るか（Globalスコープは常に真＝どこへでも繋げる）。
///
/// 比較は有効リージョン（未指定はミッション既定へ解決）で行う。
pub(crate) fn regions_allow_link(
    city: &CityGraph,
    catalog: &Catalog,
    from: NodeId,
    to: NodeId,
) -> bool {
    // 判定の本体は [`crate::board::wiring::regions_allow_link`]（取り込みの配線と同じ1本）
    crate::board::wiring::regions_allow_link(
        catalog,
        &city.graph,
        city.default_region.as_deref(),
        from,
        to,
    )
}

/// 手動配線の入力処理。配置・撤去・移動より先に走り、扱ったクリックを消費済みとして印す。
///
/// 実行条件を付けず毎フレーム走らせる——走らないフレームがあると消費フラグが残り、配置が効かなくなる。
#[allow(clippy::too_many_arguments)]
pub fn link_input(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    phase: Res<State<Phase>>,
    assets: Res<SpriteAssets>,
    // 設計は束で受ける（docs/59 §18.12）——`ResMut<CityGraph>` を直に受けると `project` を迂回できる
    mut write: crate::play::project::ProjectWrite,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut drag: ResMut<LinkDrag>,
    mut selected_edge: ResMut<SelectedEdge>,
    mut selected_node: ResMut<crate::play::placement::SelectedNode>,
    egui_wants: Res<bevy_egui::input::EguiWantsInput>,
    mut sim: Option<ResMut<SimRes>>,
    mut notices: ResMut<crate::play::diagnostics::notice::Notices>,
) {
    let crate::play::project::ProjectWrite {
        city, iac, catalog, ..
    } = &mut write;
    // 入場の途中では盤面がまだ無い
    let Some(city) = city.as_mut() else {
        return;
    };
    let iac = &**iac;
    let catalog = &**catalog;
    // 前フレームの消費を落とす。ここは変更検知に載せたくないので直接触る
    let drag = drag.bypass_change_detection();
    drag.consumed_click = false;

    // egui のパネル・ボタン上のクリックは盤面へ通さない（run_if にすると消費フラグが落ちない）
    if egui_wants.wants_any_pointer_input() {
        drag.from = None;
        return;
    }
    let wiring = wiring_allowed(phase.get(), sim.as_deref());
    if !wiring {
        drag.from = None;
    }
    let Some(world) = cursor_world(&windows, &camera) else {
        // カーソルがウィンドウ外に出たらドラッグは取り消し（掴みっぱなしを残さない）
        drag.from = None;
        return;
    };

    // 右クリック: 配線ドラッグ中なら取り消しだけ行い、撤去へは通さない。線の切断には
    // 割り当てない——右クリックは撤去と取り消しの2役で、3つ目は誤爆が読めない（切断は選択+Delete）
    if buttons.just_pressed(MouseButton::Right) && drag.from.is_some() {
        drag.from = None;
        drag.consumed_click = true;
        return;
    }

    if buttons.just_pressed(MouseButton::Left) {
        match pointer_target(city, &proj, &catalog.0, &assets, world, wiring) {
            PointerTarget::Handle(id) => {
                drag.from = Some(id);
                drag.consumed_click = true;
                selected_edge.0 = None;
            }
            PointerTarget::Edge(e) => {
                // 線の選択は実行中も許可（読むだけ）。切るのは cut_selected 側で制限する
                selected_edge.0 = Some(e);
                selected_node.0 = None; // 建物と線の選択は排他
                drag.consumed_click = true;
            }
            // 建物と地面は消費しない（配置・撤去・移動・建物選択にそのまま通す）。
            // 線以外を押したら線の選択は解除する
            PointerTarget::Building(_) | PointerTarget::Ground => selected_edge.0 = None,
        }
        return;
    }

    if buttons.just_released(MouseButton::Left) {
        let Some(from) = drag.from.take() else { return };
        drag.consumed_click = true;
        // 落とし先は建物本体でもハンドルでも受ける（狙いを外しにくくする）
        let Some(to) = node_at_world(city, &proj, &catalog.0, &assets, world)
            .or_else(|| handle_at(city, &proj, &catalog.0, &assets, world))
        else {
            return;
        };
        let action = link_action(city, &catalog.0, iac, from, to);
        match action.on_drop() {
            DropResult::Connect => {
                if crate::play::project::apply_connect(&mut *city, from, to, &catalog.0) {
                    sync_sim_graph(city, sim.as_deref_mut());
                }
            }
            DropResult::Silent => {}
            DropResult::Say => {
                // 断った理由を報せに残す（docs/50 §4.2 判断7）。文言は次の一手を持つ `hint()`
                notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Failure,
                    action.hint().to_string(),
                );
            }
        }
    }
}

/// Delete / BackSpace で選択中の線を切る（時間が流れている間は無効）。
/// macOSのDeleteキーは BackSpace 相当なので両方を受ける。
pub fn cut_selected_edge(
    keys: Res<ButtonInput<KeyCode>>,
    phase: Res<State<Phase>>,
    mut write: crate::play::project::ProjectWrite,
    mut selected: ResMut<SelectedEdge>,
    mut sim: Option<ResMut<SimRes>>,
) {
    if selected.0.is_none()
        || !(keys.just_pressed(KeyCode::Delete) || keys.just_pressed(KeyCode::Backspace))
    {
        return;
    }
    let Some(city) = write.city.as_deref_mut() else {
        return;
    };
    let allowed = wiring_allowed(phase.get(), sim.as_deref());
    if cut_selected(city, &mut selected, allowed) {
        sync_sim_graph(city, sim.as_deref_mut());
    }
}

/// 選択中の線がもう無ければ解除する。解除したら true。
fn prune_selection(city: &CityGraph, selected: &mut SelectedEdge) -> bool {
    match selected.0 {
        Some(e) if !city.graph.edges().contains(&e) => {
            selected.0 = None;
            true
        }
        _ => false,
    }
}

/// 選択中の線が消えたら解除する（ノード撤去・ミッション再開始・他経路での切断に追従）。
pub(crate) fn prune_selected_edge(city: Res<CityGraph>, mut selected: ResMut<SelectedEdge>) {
    if !city.is_changed() || selected.0.is_none() {
        return;
    }
    prune_selection(&city, selected.bypass_change_detection());
}

/// ハンドル・ドラッグ中の線・線のホバーと選択の強調を描く（gizmo の即時描画）。
#[allow(clippy::too_many_arguments)] // Bevyのシステム引数はDIの列挙であり分割する意味がない
pub(crate) fn draw_wiring_overlay(
    mut gizmos: Gizmos,
    phase: Res<State<Phase>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    catalog: Res<CatalogRes>,
    assets: Res<SpriteAssets>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    drag: Res<LinkDrag>,
    selected_edge: Res<SelectedEdge>,
    iac: Res<crate::play::design::document::IaCState>,
    sim: Option<Res<SimRes>>,
    mut hint: ResMut<LinkHint>,
) {
    // `hint` はここでは消さない（読む側が消費する・`LinkHint`）
    let wiring = wiring_allowed(phase.get(), sim.as_deref());
    let cursor = cursor_world(&windows, &camera);
    let target = cursor.map(|w| pointer_target(&city, &proj, &catalog.0, &assets, w, wiring));

    // --- 線の強調（実行中も描く）。映していない端の線は描かず、射影後の座標で描く ---
    let edge_world = |a: &NodeId, b: &NodeId| {
        let (wa, _) = proj.drawn_at(&city, *a).filter(|_| proj.is_shown(*a))?;
        let (wb, _) = proj.drawn_at(&city, *b).filter(|_| proj.is_shown(*b))?;
        Some((wa, wb))
    };
    if let Some((a, b)) = selected_edge.0
        && let Some((wa, wb)) = edge_world(&a, &b)
    {
        thick_line(&mut gizmos, wa, wb, Color::srgb(1.0, 0.9, 0.3), 3);
    }
    if let Some(PointerTarget::Edge((a, b))) = target
        && selected_edge.0 != Some((a, b))
        && let Some((wa, wb)) = edge_world(&a, &b)
    {
        thick_line(&mut gizmos, wa, wb, Color::srgb(0.75, 0.85, 0.8), 2);
    }

    if !wiring {
        return;
    }

    // --- 接続ハンドル: カーソルが近い建物と、未接続の建物に出す ---
    // 全建物に常時出すと街のノイズになる（2026-07-30 利用者指摘）。建物の上だけで判定すると、
    // ハンドルへ動かす途中の隙間でちらつくので、ハンドルからの距離でも拾う。
    // 未接続の建物は常に出す（docs/50 §4.2 判断8）——自動配線が無いので、置いた直後の最初の1本を
    // 引く入口になる。繋げば消える。
    for node in city.graph.nodes() {
        let Some(p) = handle_pos(&city, &proj, &catalog.0, &assets, node.id) else {
            continue;
        };
        let active = drag.from == Some(node.id);
        let on_handle = matches!(target, Some(PointerTarget::Handle(h)) if h == node.id);
        let unconnected = crate::play::design::city::is_unconnected(&city, node.id);
        let near = active
            || on_handle
            || unconnected
            || matches!(target, Some(PointerTarget::Building(b)) if b == node.id)
            || cursor.is_some_and(|c| c.distance(p) <= HANDLE_REVEAL);
        if !near {
            continue;
        }
        let color = if active {
            Color::srgb(1.0, 0.95, 0.4)
        } else if on_handle {
            Color::srgb(0.75, 0.95, 1.0)
        } else {
            Color::srgba(0.7, 0.85, 0.8, 0.75)
        };
        gizmos.circle_2d(Isometry2d::from_translation(p), HANDLE_R, color);
    }

    // --- ドラッグ中の線: 緑=接続できる / 青=既に接続済み（何も起きない） / 赤=不可 ---
    if let Some(from) = drag.from
        && let Some(start) = handle_pos(&city, &proj, &catalog.0, &assets, from)
        && let Some(c) = cursor
    {
        let to = node_at_world(&city, &proj, &catalog.0, &assets, c)
            .or_else(|| handle_at(&city, &proj, &catalog.0, &assets, c));
        let end = drag_end(&city, &proj, to, c);
        let color = match to {
            Some(to) => {
                let action = link_action(&city, &catalog.0, &iac, from, to);
                // 文言も同じ判定から出す
                hint.0 = Some(action);
                let [r, g, b] = action.rgb();
                Color::srgb(r, g, b)
            }
            None => Color::srgba(0.9, 0.95, 0.9, 0.8),
        };
        gizmos.line_2d(start, end, color);
        if to.is_some() {
            gizmos.circle_2d(Isometry2d::from_translation(end), 9.0, color);
        }
    }
}

/// ドラッグ中の線の終点（丸印もここに描く）。接続先があればその建物の位置、無ければカーソル。
///
/// 射影後の座標を読む——接続先の判定（`node_at_world`・`handle_at`）と同じ答え（docs/28 §1）。
/// `pos` を直に読むと、帯へ射影した Global では丸が絵から外れた元の座標に出る。
fn drag_end(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    to: Option<NodeId>,
    cursor: Vec2,
) -> Vec2 {
    to.and_then(|to| proj.display_pos(city, to))
        .map(cell_to_world)
        .unwrap_or(cursor)
}

/// 太い線（gizmoは線幅を持てないので、垂直方向へずらした線を重ねて太く見せる）。
fn thick_line(gizmos: &mut Gizmos, a: Vec2, b: Vec2, color: Color, layers: i32) {
    let Some(dir) = (b - a).try_normalize() else {
        return;
    };
    let n = Vec2::new(-dir.y, dir.x);
    for i in -layers..=layers {
        let off = n * i as f32 * 1.2;
        gizmos.line_2d(a + off, b + off, color);
    }
}

/// 破線の刻みの長さ。囲いの枠（`rendering::enclosures`）も同じ値を読む（写すと線種が揃わない）。
pub const DASH: f32 = 7.0;

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::{Mission, ServiceRef};

    const M1: &str = include_str!("../../../../../assets/missions/mission01.ron");

    fn city_from(src: &str) -> (CityGraph, Catalog) {
        let mission = Mission::from_ron(src).expect("mission");
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: mission.initial.to_graph(),
            pos: default(),
            change_count: 0,
            default_region: mission.default_region().map(|s| s.to_owned()),
        };
        // 実際の配置は play::project::initial が決めるが、幾何のテストには一意なマスがあれば足りる
        let ids: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
        for (i, id) in ids.into_iter().enumerate() {
            city.pos.insert(id, (i as i32 * 3, 1));
        }
        (city, catalog)
    }

    /// 帯へ射影した Global へ線を引くと、終点と丸印は建物の絵（表示位置）に重なる（docs/28 §1.8）。
    ///
    /// 接続先の判定（`node_at_world`）は表示位置で当てるので、終点を盤面の座標から出すと、
    /// 緑の丸が絵から外れた元の座標に出る
    #[test]
    fn the_drag_line_ends_on_the_projected_global_building() {
        use crate::play::rendering::board_view::{
            BoardProjection, BoardView, global_strip, shown_nodes,
        };

        let catalog = Catalog::slice_default();
        let assets = SpriteAssets::default();
        let mut city = CityGraph::default();
        let edge = city
            .graph
            .add_node_in(ServiceRef::new("cloudfront", "basic"), None);
        let here = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        city.pos.insert(edge, (5, 5));
        city.pos.insert(here, (3, 4));
        let view = BoardView::Region("ap-northeast-1".into());
        let proj = BoardProjection {
            shown: shown_nodes(&view, &city, &catalog),
            display: global_strip(&view, &city, &catalog),
            ..Default::default()
        };
        let shown_at = cell_to_world(proj.display_pos(&city, edge).expect("Global の表示位置"));
        let source_at = cell_to_world(city.pos[&edge]);
        assert_ne!(
            shown_at, source_at,
            "前提: 帯へ射影した Global は、盤面の座標と表示位置が違う"
        );

        // 絵の上を指すと、接続先の判定はその建物を拾う
        let cursor = shown_at + Vec2::new(0.0, 1.0);
        let to = node_at_world(&city, &proj, &catalog, &assets, cursor);
        assert_eq!(to, Some(edge), "前提: 帯の絵の上で Global を拾う");

        assert_eq!(
            drag_end(&city, &proj, to, cursor),
            shown_at,
            "⚠️ **線の終点（と丸印）が、帯に描いた建物の絵から外れている**"
        );
        // 接続先が無ければカーソルまで
        assert_eq!(drag_end(&city, &proj, None, cursor), cursor);
    }

    /// 3ノードの鎖を持つ盤面を組む（役割検査を通さず、循環判定そのものを試すため）。
    fn chain_city(len: usize) -> CityGraph {
        let mut graph = sim_core::Graph::new();
        let ids: Vec<_> = (0..len)
            .map(|_| graph.add_node(ServiceRef::new("ec2", "t3.micro")))
            .collect();
        for w in ids.windows(2) {
            graph.connect(w[0], w[1]);
        }
        let mut city = CityGraph {
            graph,
            pos: default(),
            change_count: 0,
            default_region: None,
        };
        for (i, id) in ids.into_iter().enumerate() {
            city.pos.insert(id, (i as i32 * 3, 1));
        }
        city
    }

    #[test]
    fn a_link_that_would_close_a_loop_is_refused() {
        // 0→1→2 の鎖に 2→0 を足すと輪になる（docs/07 §11.2-3: v1では拒否）
        let city = chain_city(3);
        let ids: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
        assert!(
            !link_keeps_graph_acyclic(&city, ids[2], ids[0]),
            "末尾から先頭へ戻す辺は循環を作る"
        );
        assert!(
            !link_keeps_graph_acyclic(&city, ids[1], ids[0]),
            "1つ戻すだけでも循環"
        );
        // 合流（0→2）は循環ではない。ここを弾くとファンアウトが書けなくなる
        assert!(
            link_keeps_graph_acyclic(&city, ids[0], ids[2]),
            "既存の向きと同じ方向の追加辺は許す"
        );
    }

    /// 循環の判定を sim_core と共有している（別に書くと RON 検証と配線で通る道が食い違う・docs/07 §10.3）。
    #[test]
    fn the_cycle_check_agrees_with_the_ron_validation() {
        let city = chain_city(4);
        let ids: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
        let index_of = |id: NodeId| ids.iter().position(|x| *x == id).unwrap();
        for (a, b) in [(3usize, 0usize), (2, 1), (0, 3), (1, 3)] {
            let mut edges: Vec<(usize, usize)> = city
                .graph
                .edges()
                .iter()
                .map(|(f, t)| (index_of(*f), index_of(*t)))
                .collect();
            edges.push((a, b));
            let core_says_ok = sim_core::has_demand_cycle(ids.len(), &edges).is_none();
            assert_eq!(
                link_keeps_graph_acyclic(&city, ids[a], ids[b]),
                core_says_ok,
                "{a}->{b}: sim_core の判定と一致すること"
            );
        }
    }

    /// 実際に引ける辺の集合に輪が無い（docs/46 §12）。
    ///
    /// 頂点はカタログの全サービス——Role で畳むと、CDN とアプリ層の2つの位置に立つ `Role::Cache`
    /// の辺が同じ頂点に集まり、在りもしない輪が見える。
    ///
    /// 落ちたら「手で繋いで無限ループが作れる規則になった」という意味。`link_keeps_graph_acyclic`
    /// が最後に止めるが、直すのは規則の側。
    #[test]
    fn the_edges_that_can_actually_be_drawn_are_still_acyclic() {
        let catalog = Catalog::slice_default();
        let defs: Vec<&sim_core::ServiceDef> = catalog.services.iter().collect();
        // 自分自身への辺も見る（`a == b`）——同じサービスを2つ置いて
        // 繋げるなら、それは長さ1の輪である
        let edges: Vec<(usize, usize)> = (0..defs.len())
            .flat_map(|a| (0..defs.len()).map(move |b| (a, b)))
            .filter(|(a, b)| wiring::can_connect(defs[*a], defs[*b]))
            .collect();
        assert_eq!(
            sim_core::has_demand_cycle(defs.len(), &edges),
            None,
            "⚠️ **引ける辺に輪ができた**。手動配線で循環が作れるので \
             `can_connect` を見直すこと（docs/46 §12）。辺: {edges:?}"
        );
    }

    /// 当たり判定の優先順位はハンドル → 建物 → 線（docs/42 §3.1）。
    ///
    /// ハンドルの許容（`HANDLE_R * 1.6`）は建物の絵へ食い込むので、建物を先に見ると配線を始められない。
    /// 線は建物の下を通るので、線を先に見ると建物のクリックを奪う。
    #[test]
    fn the_pointer_priority_is_handle_then_building_then_edge() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, catalog) = city_from(M1);
        let assets = SpriteAssets::default();
        let id = city.graph.nodes()[0].id;
        let handle = handle_pos(&city, &proj, &catalog, &assets, id).expect("handle");

        // 配線できるときはハンドルが勝つ
        assert!(
            matches!(
                pointer_target(&city, &proj, &catalog, &assets, handle, true),
                PointerTarget::Handle(h) if h == id
            ),
            "⚠️ **ハンドルより建物が先に当たっている**——配線が始められない"
        );
        // 配線できない場面ではハンドルを返さない（実行中は握らせない）
        assert!(
            !matches!(
                pointer_target(&city, &proj, &catalog, &assets, handle, false),
                PointerTarget::Handle(_)
            ),
            "⚠️ **配線できない場面でハンドルを返している**"
        );

        // 建物は線より先——線の上を通る建物の中心で確かめる
        let (a, b) = *city.graph.edges().first().expect("辺が在る");
        let on_building = cell_to_world(*city.pos.get(&a).expect("位置"));
        assert!(
            edge_at(&city, &proj, on_building).is_some(),
            "前提が崩れた——建物の位置で線に当たらない"
        );
        assert!(
            matches!(
                pointer_target(&city, &proj, &catalog, &assets, on_building, false),
                PointerTarget::Building(x) if x == a
            ),
            "⚠️ **線が建物のクリックを奪っている**（選択も移動も撤去もできない）"
        );
        let _ = b;

        // どれにも当たらなければ地面
        let far = Vec2::new(-9_000.0, -9_000.0);
        assert!(matches!(
            pointer_target(&city, &proj, &catalog, &assets, far, true),
            PointerTarget::Ground
        ));
    }

    #[test]
    fn handles_are_grabbable_at_their_own_position_only() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, catalog) = city_from(M1);
        let assets = SpriteAssets::default();
        let id = city.graph.nodes()[0].id;
        let p = handle_pos(&city, &proj, &catalog, &assets, id).expect("handle");

        assert_eq!(handle_at(&city, &proj, &catalog, &assets, p), Some(id));
        // 少し外れても掴める（クリックの許容）
        assert_eq!(
            handle_at(
                &city,
                &proj,
                &catalog,
                &assets,
                p + Vec2::new(HANDLE_R, 0.0)
            ),
            Some(id)
        );
        // 大きく外れたら掴めない
        assert_eq!(
            handle_at(&city, &proj, &catalog, &assets, p + Vec2::new(60.0, 60.0)),
            None
        );
    }

    #[test]
    fn re_dragging_onto_an_already_linked_node_changes_nothing() {
        // 既に繋がった相手へ落としても何も起きない（2026-07-30 にトグルを廃止）
        let (mut city, catalog) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        assert!(
            city.graph.edges().contains(&(alb, ec2)),
            "前提: 繋がっている"
        );

        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, ec2),
            LinkAction::AlreadyLinked
        );
        let (edges, changes) = (city.graph.edges().to_vec(), city.change_count);
        assert!(!city.connect(alb, ec2, &catalog), "接続は成立しない");
        assert_eq!(city.graph.edges(), edges.as_slice(), "辺が消えないこと");
        assert_eq!(city.change_count, changes, "変更回数が増えないこと（冪等）");
    }

    #[test]
    fn cutting_a_link_counts_one_change() {
        let (mut city, catalog) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        let before = city.change_count;

        let mut selected = SelectedEdge(Some((alb, ec2)));
        assert!(
            cut_selected(&mut city, &mut selected, true),
            "切断が成立する"
        );
        assert!(!city.graph.edges().contains(&(alb, ec2)), "辺が消えること");
        assert_eq!(city.change_count, before + 1, "切断は変更回数+1");
        assert_eq!(selected.0, None, "切ったら選択は解除される");

        // 繋ぎ直すとさらに+1（＝誤って切ると往復で2回かかる。だから切りにくくしてある）
        assert!(city.connect(alb, ec2, &catalog));
        assert_eq!(city.change_count, before + 2);
    }

    /// 映していない建物には、ハンドルも線の当たり判定も出さない（docs/28 §1）——リージョンを
    /// 切り替えたとき、未接続の建物の ◯ だけが宙に残っていた。
    #[test]
    fn nothing_is_drawn_or_grabbed_for_a_building_that_is_not_shown() {
        let catalog = Catalog::slice_default();
        let assets = SpriteAssets::default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: Some("ap-northeast-1".into()),
        };
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let alb = city.graph.add_node(ServiceRef::new("alb", "default"));
        let rds = city.graph.add_node(ServiceRef::new("rds", "db.t3.small"));
        city.graph.connect(alb, rds);
        city.pos.insert(alb, (1, 1));
        city.pos.insert(rds, (9, 5));

        // 前提: 全部映しているときは、ハンドルも線の当たり判定も在る
        let handle =
            handle_pos(&city, &proj, &catalog, &assets, alb).expect("前提: ハンドルが在る");
        let (wa, wb) = (cell_to_world((1, 1)), cell_to_world((9, 5)));
        let on_line = wa + (wb - wa) * 0.5;
        assert_eq!(
            edge_at(&city, &proj, on_line),
            Some((alb, rds)),
            "前提: 線が在る"
        );

        // 片方だけを映す（リージョンの切り替えがやること）
        proj.shown = Some([rds].into_iter().collect());
        assert!(
            handle_pos(&city, &proj, &catalog, &assets, alb).is_none(),
            "⚠️ **映していない建物の ◯ が残っている**"
        );
        assert!(
            handle_at(&city, &proj, &catalog, &assets, handle).is_none(),
            "⚠️ **映していない建物のハンドルを掴める**"
        );
        assert_eq!(
            edge_at(&city, &proj, on_line),
            None,
            "⚠️ **映していない端へ向かう線を掴める**"
        );
        // 映しているほうは無事——「全部消す」で通してしまわない
        assert!(
            handle_pos(&city, &proj, &catalog, &assets, rds).is_some(),
            "映している建物のハンドルまで消えている"
        );
    }

    /// ハンドルは射影後の座標に出る（docs/28 §1.8）——帯へ射影した Global の建物で、絵と ◯ がずれない。
    #[test]
    fn the_handle_follows_the_projected_position() {
        let catalog = Catalog::slice_default();
        let assets = SpriteAssets::default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: Some("ap-northeast-1".into()),
        };
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let s3 = city.graph.add_node(ServiceRef::new("s3", "standard"));
        city.pos.insert(s3, (1, 1));
        let raw = handle_pos(&city, &proj, &catalog, &assets, s3).expect("ハンドルが在る");

        // 帯へ射影する（`board_view` がやること）
        proj.display.insert(s3, (7, 0));
        let projected = handle_pos(&city, &proj, &catalog, &assets, s3).expect("ハンドルが在る");
        assert_ne!(raw, projected, "⚠️ **射影しても ◯ が元の場所に出ている**");
        assert_eq!(
            projected.x - raw.x,
            cell_to_world((7, 0)).x - cell_to_world((1, 1)).x,
            "射影後の座標とずれている"
        );
    }

    /// 運んでいる間も、接続の丸は建物の肩に付いている（docs/72 順1）
    #[test]
    fn the_handle_travels_with_the_building_being_carried() {
        let catalog = Catalog::slice_default();
        let assets = SpriteAssets::default();
        let mut city = CityGraph::default();
        let ec2 = city.graph.add_node(ServiceRef::new("ec2", "t3.micro"));
        city.pos.insert(ec2, (4, 4));
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let resting = handle_pos(&city, &proj, &catalog, &assets, ec2).expect("ハンドルが在る");
        let by = Vec2::new(37.5, -12.0);
        use crate::play::placement::carry::{Carried, Load};
        proj.carried = Some(Carried {
            load: Load::building(ec2, (4, 4)),
            by,
        });
        let carried = handle_pos(&city, &proj, &catalog, &assets, ec2).expect("ハンドルが在る");
        assert!(
            (carried - resting - by).length() < 1e-3,
            "丸が {} 動いた（建物は {by}）",
            carried - resting
        );
    }

    #[test]
    fn a_building_wins_over_a_line_that_passes_under_it() {
        // 線は建物の下を通るので、建物が優先。盤面は自分で組む——`city_from` は全ノードを
        // 同じ行に置くので辺が共線になり、「線の上の点」がどの辺のものか決まらない
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: Some("ap-northeast-1".into()),
        };
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let alb = city.graph.add_node(ServiceRef::new("alb", "default"));
        let rds = city.graph.add_node(ServiceRef::new("rds", "db.t3.small"));
        city.graph.connect(alb, rds);
        city.pos.insert(alb, (1, 1));
        city.pos.insert(rds, (9, 5));
        // その線とは辺を持たない建物を、線の中点マスへ置く
        // （中点に置いた建物と線を繋いでしまうと、その辺が元の線と共線になって判定が曖昧になる）
        let ec2 = city.graph.add_node(ServiceRef::new("ec2", "t3.micro"));
        city.pos.insert(ec2, (5, 3));

        let assets = SpriteAssets::default();
        let on_building = cell_to_world((5, 3));
        assert!(
            edge_at(&city, &proj, on_building).is_some(),
            "前提: そこに線が通っている"
        );
        assert_eq!(
            pointer_target(&city, &proj, &catalog, &assets, on_building, true),
            PointerTarget::Building(ec2),
            "建物が線より優先されること"
        );

        // 建物から外れた線上の点では線が選べる
        let (wa, wb) = (cell_to_world((1, 1)), cell_to_world((9, 5)));
        let off_building = wa + (wb - wa) * 0.15;
        assert_eq!(
            pointer_target(&city, &proj, &catalog, &assets, off_building, true),
            PointerTarget::Edge((alb, rds)),
            "建物に重ならない線上では線が選べること"
        );
    }

    #[test]
    fn removing_an_endpoint_clears_the_line_selection() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        // 辺を (from, to) で持つので、端点のノードを撤去すれば prune で選択が解除される
        let (mut city, _) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        let cell = city.pos[&ec2];
        let mut selected = SelectedEdge(Some((alb, ec2)));
        assert!(
            !prune_selection(&city, &mut selected),
            "まだ生きている辺は残る"
        );

        city.remove(&proj, cell); // 端点を撤去 → 辺も一緒に落ちる
        assert!(
            !city.graph.edges().contains(&(alb, ec2)),
            "前提: 撤去で辺が落ちること"
        );
        assert!(
            prune_selection(&city, &mut selected),
            "解除されたことを報告する"
        );
        assert_eq!(selected.0, None, "選択が解除されること");
    }

    #[test]
    fn restarting_a_mission_clears_the_line_selection() {
        // ミッション再開始では都市ごと作り直す（NodeIdが振り直される）。
        // 入場の Reset が明示的に解除するが、prune 側でも落ちることを確かめておく
        let (city, _) = city_from(M1);
        let fresh = city_from(M1).0; // 別インスタンス＝別のグラフ
        let stale = (
            sim_core::NodeId(99),
            *city.graph.nodes().first().map(|n| &n.id).unwrap(),
        );
        let mut selected = SelectedEdge(Some(stale));
        assert!(prune_selection(&fresh, &mut selected));
        assert_eq!(selected.0, None);
    }

    #[test]
    fn while_time_is_running_a_link_can_be_read_but_not_cut() {
        // 「実行中は選択・情報表示だけ可・切断は無効」（2026-07-30ユーザー指定）。
        // 切れなかったときも選択は保つ——解除すると情報が見られなくなる
        let (mut city, _) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        let before = city.change_count;

        let mut selected = SelectedEdge(Some((alb, ec2)));
        assert!(
            !cut_selected(&mut city, &mut selected, false),
            "実行中は切れない"
        );
        assert!(city.graph.edges().contains(&(alb, ec2)), "辺は残ること");
        assert_eq!(city.change_count, before, "変更回数も増えない");
        assert_eq!(
            selected.0,
            Some((alb, ec2)),
            "選択は保たれること（読めるのが仕様）"
        );

        // 一時停止すれば切れる（機能自体は殺していない）
        assert!(cut_selected(&mut city, &mut selected, true));
    }

    /// 発火の辺は別の判定として出る（docs/41 §5-4）。
    ///
    /// `Connect` と同じにすると、待たないことが文言に出ない。
    #[test]
    fn a_fire_edge_gets_its_own_verdict() {
        const EVENT: &str = r#"(
            id: "e", title: "E", brief: "B", duration_min: 10, seed: 1,
            par_changes: 9, demand: [(t_min: 0, rps: 10.0)],
            initial: (nodes: [
                (service: "s3", variant: "standard"),
                (service: "sqs", variant: "standard"),
                (service: "lambda", variant: "mem-128"),
                (service: "rds", variant: "db.t3.small"),
            ], edges: []),
            clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
        )"#;
        let (city, catalog) = city_from(EVENT);
        let s3 = city.graph.nodes_of_service("s3").next().unwrap();
        let sqs = city.graph.nodes_of_service("sqs").next().unwrap();
        let lambda = city.graph.nodes_of_service("lambda").next().unwrap();
        let rds = city.graph.nodes_of_service("rds").next().unwrap();
        let at = |a, b| link_action(&city, &catalog, &Default::default(), a, b);

        assert_eq!(at(s3, sqs), LinkAction::ConnectEvent);
        assert_eq!(at(s3, lambda), LinkAction::ConnectEvent);
        // 繋がる仲間である——予告だけ出て繋がらない辺にしない
        assert!(at(s3, sqs).connects());
        // 発火でない辺は今までどおり
        assert_eq!(at(lambda, rds), LinkAction::Connect);
        // 逆向きは繋がらない（断り方は「向きが逆」）
        assert_eq!(at(sqs, s3), LinkAction::WrongWay);
        assert!(!at(sqs, s3).connects(), "⚠️ **逆向きで繋がってしまう**");
    }

    #[test]
    fn a_link_across_regions_is_rejected_with_its_own_reason() {
        // 配線は同一リージョン内のみ（docs/07 §10.2-1）。`Invalid` とは直し方が違うので分ける
        let (mut city, catalog) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        city.disconnect(alb, ec2);
        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, ec2),
            LinkAction::Connect
        );

        // ec2 だけ別リージョンへ移す → 跨げない
        city.graph.set_region(ec2, Some("us-east-1".into()));
        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, ec2),
            LinkAction::CrossRegion
        );
        let before = city.change_count;
        assert!(!city.connect(alb, ec2, &catalog), "接続が成立しないこと");
        assert_eq!(city.change_count, before, "変更回数も増えないこと");

        // 同じリージョンへ戻せば繋げる
        city.graph.set_region(ec2, None);
        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, ec2),
            LinkAction::Connect
        );
        assert!(city.connect(alb, ec2, &catalog));
    }

    #[test]
    fn an_unset_region_resolves_to_the_default_and_can_link_to_it() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        // 未指定（None＝既定の東京）と明示の東京（Some("ap-northeast-1")）は同じ場所として繋げる
        // ——シム側 resolve_nodes と同じ「有効リージョン」で比べる
        let (mut city, catalog) = city_from(M1);
        assert_eq!(
            city.default_region.as_deref(),
            Some("ap-northeast-1"),
            "前提: M1の既定リージョンは東京"
        );
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        assert_eq!(
            city.graph.node(alb).unwrap().region,
            None,
            "前提: 初期ノードはリージョン未指定"
        );
        assert_eq!(
            city.effective_region(&catalog, alb),
            Some("ap-northeast-1"),
            "未指定は既定リージョンへ解決されること"
        );

        // 東京を明示して新規配置 → 手で繋げる
        // 置いた時点では未接続（docs/47）——配線は利用者の手だけである
        let tokyo_node = city.place_in(
            ServiceRef::new("ec2", "t3.micro"),
            (6, 4),
            Some("ap-northeast-1".into()),
        );
        assert_eq!(
            proj.node_at(&city, (6, 4)),
            Some(tokyo_node),
            "置いた場所に居ること"
        );
        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, tokyo_node),
            LinkAction::Connect,
            "None(既定東京) と Some(東京) は跨いでいないと判定されること"
        );
        assert!(
            city.connect(alb, tokyo_node, &catalog),
            "None(既定東京) と Some(東京) は繋がること"
        );

        // バージニアを明示して新規配置 → 拒否
        let far_node = city.place_in(
            ServiceRef::new("ec2", "t3.micro"),
            (7, 4),
            Some("us-east-1".into()),
        );
        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, far_node),
            LinkAction::CrossRegion,
            "None(既定東京) と Some(バージニア) は拒否されること"
        );
        let before = city.change_count;
        assert!(!city.connect(alb, far_node, &catalog), "手動でも繋げない");
        assert_eq!(city.change_count, before, "変更回数も増えない");
    }

    #[test]
    fn a_mission_without_a_default_region_treats_everything_as_one_place() {
        // 既定リージョンが無い（regions未指定の旧RON・Scenario）場合は、
        // 未指定同士が等しいので繋げる＝単一リージョン扱い
        let (mut city, catalog) = city_from(M1);
        city.default_region = None;
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        city.disconnect(alb, ec2);
        assert_eq!(city.effective_region(&catalog, alb), None);
        assert_eq!(
            link_action(&city, &catalog, &Default::default(), alb, ec2),
            LinkAction::Connect
        );
        assert!(city.connect(alb, ec2, &catalog));
    }

    /// HUDの「配置されているリージョン」一覧が拾う集合を、表示ロジックと同じ式で確かめる。
    ///
    /// 一覧は `effective_region` を通さないと初期ノードの None（既定リージョン）が抜け落ち、
    /// 「どこに建っているのか」が画面から分からなくなる（2026-07-30レビュー指摘）。
    fn placed_regions(city: &CityGraph, catalog: &Catalog) -> Vec<String> {
        let mut v: Vec<String> = city
            .graph
            .nodes()
            .iter()
            .filter_map(|n| city.effective_region(catalog, n.id))
            .map(|s| s.to_owned())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    #[test]
    fn the_region_list_includes_nodes_that_never_declared_one() {
        let (mut city, catalog) = city_from(M1);
        // 初期ノードは全部リージョン未指定
        assert!(city.graph.nodes().iter().all(|n| n.region.is_none()));
        assert_eq!(
            placed_regions(&city, &catalog),
            vec!["ap-northeast-1".to_string()],
            "未指定ノードも既定リージョンとして一覧に出ること"
        );

        // 別リージョンへ1つ置くと両方並ぶ
        city.place_in(
            ServiceRef::new("ec2", "t3.micro"),
            (6, 4),
            Some("us-east-1".into()),
        );
        assert_eq!(
            placed_regions(&city, &catalog),
            vec!["ap-northeast-1".to_string(), "us-east-1".to_string()],
            "両方のリージョンが並ぶこと"
        );

        // Globalは一覧に混ざらない（別行で EDGE として出す）
        let cf = city.graph.add_node(ServiceRef::new("cloudfront", "basic"));
        city.graph.set_region(cf, Some("eu-central-1".into()));
        assert_eq!(
            placed_regions(&city, &catalog),
            vec!["ap-northeast-1".to_string(), "us-east-1".to_string()],
            "Globalは引っ越しても一覧に出ないこと"
        );
    }

    #[test]
    fn a_global_service_has_no_region_even_after_being_moved() {
        // HUDの配置リージョン一覧がGlobalを拾わないための性質（レビュー指摘の軽微点）。
        // サンドボックスで引っ越しても、Globalは「特定リージョンに属する」ようにならない
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: Some("ap-northeast-1".into()),
        };
        let cf = city.graph.add_node(ServiceRef::new("cloudfront", "basic"));
        city.graph.set_region(cf, Some("us-east-1".into()));
        assert!(city.is_global(&catalog, cf));
        assert_eq!(
            city.effective_region(&catalog, cf),
            None,
            "Globalは引っ越してもリージョンに属さない（エッジ網）"
        );
    }

    #[test]
    fn a_global_service_can_link_to_any_region() {
        // CloudFront（scope=Global）はエッジ網なので、どのリージョンのオリジンにも繋げる（§10.2-6）
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: Some("ap-northeast-1".into()),
        };
        let cf = city.graph.add_node(ServiceRef::new("cloudfront", "basic"));
        let s3 = city.graph.add_node(ServiceRef::new("s3", "standard"));
        city.pos.insert(cf, (1, 1));
        city.pos.insert(s3, (5, 1));
        city.graph.set_region(s3, Some("us-east-1".into()));

        assert_eq!(
            link_action(&city, &catalog, &Default::default(), cf, s3),
            LinkAction::Connect
        );
        assert!(city.connect(cf, s3, &catalog), "Globalは跨いでよい");
    }

    #[test]
    fn invalid_directions_are_still_rejected() {
        let (city, catalog) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let rds = city.graph.nodes_of_service("rds").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        let at = |a, b| link_action(&city, &catalog, &Default::default(), a, b);
        // 逆向きにしても繋がらない組——`Invalid` のまま
        assert_eq!(
            at(alb, rds),
            LinkAction::Invalid,
            "LB→DB は逆でも繋がらない"
        );
        assert_eq!(at(rds, alb), LinkAction::Invalid);
        // 自分自身——逆向きも自分自身なので `Invalid`
        assert_eq!(at(ec2, ec2), LinkAction::Invalid);
        // 逆向きの線がもう在る組は、引き直させない
        assert_eq!(at(rds, ec2), LinkAction::AlreadyLinked);
        assert_eq!(at(ec2, alb), LinkAction::AlreadyLinked);
        // どちらも繋がらないことは変わらない
        for a in [at(alb, rds), at(rds, ec2), at(ec2, ec2)] {
            assert!(!a.connects(), "⚠️ **断ったはずの辺が繋がる**: {a:?}");
        }
    }

    /// `WrongWay` は「逆向きなら繋がる」ときだけ（例: `Lambda → SNS`。判定から機械的に出す）。
    #[test]
    fn dragging_from_the_downstream_building_says_the_direction_is_reversed() {
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: None,
        };
        let sns = city
            .graph
            .add_node(sim_core::ServiceRef::new("sns", "standard"));
        let lambda = city
            .graph
            .add_node(sim_core::ServiceRef::new("lambda", "mem-128"));
        let db = city
            .graph
            .add_node(sim_core::ServiceRef::new("rds", "db.t3.small"));
        for (i, id) in [sns, lambda, db].into_iter().enumerate() {
            city.pos.insert(id, (i as i32 * 3, 1));
        }
        let at = |a, b| link_action(&city, &catalog, &Default::default(), a, b);
        // 配る側から引けば繋がる
        assert_eq!(at(sns, lambda), LinkAction::ConnectEvent);
        // 逆から引くと「向きが逆」——赤の「組み合わせが悪い」ではない
        assert_eq!(at(lambda, sns), LinkAction::WrongWay);
        assert!(
            at(lambda, sns).hint().contains("相手の建物"),
            "⚠️ **次の一手が出ていない**: {}",
            at(lambda, sns).hint()
        );
        // 逆にしても繋がらない組は `Invalid` のまま——対にする
        assert_eq!(at(sns, db), LinkAction::Invalid);
        assert_eq!(at(db, sns), LinkAction::Invalid);
    }

    /// 向きを変えても地域・VPC・輪で断られるなら、「相手から引けばつながる」と言わない
    /// （2026-12-24 UI チェック 11）——引き直してから別の理由で断られる。
    #[test]
    fn a_reversed_link_that_would_still_be_refused_is_not_recommended() {
        let (mut city, catalog) = city_from(M1);
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        let far = (city.graph).add_node(sim_core::ServiceRef::new("rds", "db.t3.small"));
        city.pos.insert(far, (0, 0));
        let at = |city: &CityGraph, a, b| link_action(city, &catalog, &Default::default(), a, b);
        assert_eq!(
            at(&city, far, ec2),
            LinkAction::WrongWay,
            "前提: 逆なら繋がる"
        );
        (city.graph).set_region(far, Some("us-east-1".into()));
        assert_eq!(
            at(&city, ec2, far),
            LinkAction::CrossRegion,
            "前提: 地域がちがう"
        );
        assert_eq!(at(&city, far, ec2), LinkAction::WrongWayBlocked);
        assert!(!at(&city, far, ec2).connects());
        assert!(
            !LinkAction::WrongWayBlocked
                .hint()
                .contains("引くとつながります")
        );
    }

    /// FIFO の Topic と関数は、どちらの向きでも繋がらないので `Invalid`（docs/57 §4.3）——
    /// `WrongWay` にすると「Lambda から引けば繋がる」と嘘の案内が出る。
    #[test]
    fn a_fifo_topic_and_a_function_are_invalid_in_both_directions() {
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: None,
        };
        let fifo = city
            .graph
            .add_node(sim_core::ServiceRef::new("sns", "fifo"));
        let lambda = city
            .graph
            .add_node(sim_core::ServiceRef::new("lambda", "mem-128"));
        let queue = city
            .graph
            .add_node(sim_core::ServiceRef::new("sqs", "standard"));
        for (i, id) in [fifo, lambda, queue].into_iter().enumerate() {
            city.pos.insert(id, (i as i32 * 3, 1));
        }
        let at = |a, b| link_action(&city, &catalog, &Default::default(), a, b);
        assert_eq!(
            at(fifo, lambda),
            LinkAction::Invalid,
            "⚠️ **嘘の案内が出る**"
        );
        assert_eq!(at(lambda, fifo), LinkAction::Invalid);
        // SQS へは繋がる——対にしないと「FIFO は何も繋がらない」でも通る
        assert_eq!(at(fifo, queue), LinkAction::ConnectEvent);
    }

    #[test]
    fn wiring_is_allowed_only_when_time_is_not_flowing() {
        assert!(wiring_allowed(&Phase::Design, None), "設計フェーズは常に可");
        // 実行中はシムの状態で決まる（SimResの構築はrun.rs側のテストに任せ、
        // ここでは「シムが無い＝実行中ではありえない」だけを固定する）
        assert!(!wiring_allowed(&Phase::Run, None));
    }
}
