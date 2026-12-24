//! 入力: サービス選択（パレット/1-3キー）・配置・撤去・ノード選択・ドラッグ移動。
//! 当たり判定は「建物スプライトの矩形（手前優先）→ 地面のマス」の順で解決する。
//! ミッションの placeable に無いサービス（固定インフラ）は追加・削除不可（移動は見た目のみなので可）。
//! 実行フェーズは建物を選ぶだけ（[`select_during_run`]）。

pub mod arrange;
pub mod carry;
pub mod name_window;
pub mod naming;
// 番人が `open` を直に叩く——窓の状態は egui を起こさないと試せないので、入口だけ公開する
pub mod place_into_window;
pub mod subnet_move_window;

use bevy::prelude::*;
use sim_core::{NodeId, ServiceRef};

use carry::{Carried, Held, Load};

use crate::content::{CatalogRes, MissionRes, PlaySource};
use crate::play::design::city::sync_sim_graph;
use crate::play::design::city::{CityGraph, cell_to_world, depth_z, world_to_cell};
use crate::play::input::wiring::LinkDrag;
use crate::play::rendering::buildings::{
    Ghost, SpriteAssets, appearance_size, node_at_world, service_color, sprite_handle,
};
use crate::play::simulation::run::SimRes;

/// パレットで選択中のサービス+バリアント（配置対象）。
/// None = 非選択。1個配置すると自動で None に戻る（連続配置しないワンショット方式）。
#[derive(Resource, Default)]
pub struct SelectedService(pub Option<ServiceRef>);

/// インスペクタ表示対象のノード。
#[derive(Resource, Default)]
pub struct SelectedNode(pub Option<NodeId>);

/// ドラッグ移動の進行状態（設計フェーズのみ）。描画側は読むだけで、建物の絵の位置を決めるのは
/// `rendering::buildings::refresh_node_appearance` の1か所（docs/71 R2-1）。
#[derive(Resource, Default)]
pub struct DragState(pub Option<DragInfo>);

/// いま離したら（押したら）どうなるか（docs/72 順2）。予告と確定が同じ答えを読む。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// 元の場所。何も起きない
    Home,
    /// そのまま決まる。`note` は、決まるけれど知っておくこと
    Allowed { note: Option<String> },
    /// 窓で訊いてから決まる
    Asks(&'static str),
    /// 何も起きない。理由つき
    Refused(String),
}

/// 予告1つ。`at` は見ているマスで、`None` は盤面の外
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forecast {
    pub at: Option<(i32, i32)>,
    pub verdict: Verdict,
}

/// いま出している予告（docs/72 順2）。書くのは [`forecast_drop`] だけ。
///
/// 見るのは指している1マスだけ（全マス走査の docs/39 §4 の B は見送り）。
#[derive(Resource, Default)]
pub struct DropForecast {
    pub now: Option<Forecast>,
    /// どこを指して出した答えか。同じなら判定し直さない。
    ///
    /// 盤面と設計の変化は変更検知で見る。映している地域は入れない——切り替えると、掴みも選択も落ちる
    /// （`board_view::drop_selection_on_change`）ので、予告ごと消える。
    aim: Option<Aim>,
}

impl DropForecast {
    /// 断られるか。描く側はこれで「置ける顔」をやめる
    pub fn is_refused(&self) -> bool {
        matches!(&self.now, Some(f) if matches!(f.verdict, Verdict::Refused(_)))
    }
}

/// 狙い
#[derive(Debug, Clone, PartialEq)]
enum Aim {
    /// 運んでいる
    Carry {
        held: Held,
        hover: Option<(i32, i32)>,
    },
    /// これから置く
    Place { service: ServiceRef, at: (i32, i32) },
}

/// 盤面の外（窓の外・パネルの上を含む）で離した
const OFF_THE_BOARD: &str = "盤面の外には置けません（離すと元の場所へ戻ります）";
/// `GLOBAL` 帯は映す場所で、置く場所ではない（docs/28 §1.8）
const NOT_ON_THE_STRIP: &str = "GLOBAL の帯には置けません（Global のサービスだけが並びます）";
/// 帯の並びは射影が決める。地面へ運べたように見せても、離すと帯へ戻る
const STAYS_ON_THE_STRIP: &str =
    "Global のサービスは GLOBAL の帯に並びます（地面へは動かせません）";
const TAKEN: &str = "建物があります。空いているマスを選んでください";
/// 空の枠の席は保存しない（docs/72 §8）——動かせても、開き直すと元の決め方に戻る
const NOTHING_INSIDE: &str = "中に建物が1つもありません（建物を置くと、枠ごと動かせます）";
const ASKS_TO_MOVE: &str = "離すと、Subnet を移すか確認します";
const ASKS_FOR_SUBNETS: &str = "離すと、入れる Subnet を選びます";
const ASKS_WHERE_TO_PLACE: &str = "置くときに、入れる Subnet を選びます";

/// ゴーストが出ているマス（docs/36 段2）。画面の一時状態で、正本にも盤面にも影響しない。
///
/// `update_ghost` の分岐からそのまま出す——出る条件（egui の入力・建物の重なり・置けるマスか・
/// ミッションの許可）を別に導き直すと、ゴーストが出ていないのに枠が光る（逆も起きる）。
#[derive(Resource, Default)]
pub struct GhostAim(pub Option<(i32, i32)>);

pub struct DragInfo {
    pub held: Held,
    /// 一緒に動くもの
    pub load: Load,
    /// 行き先を測る基準のマス。ここから `hover` までの差だけ、荷物の全部が動く
    pub home: (i32, i32),
    pub press_world: Vec2,
    /// 押したときに見えていた、`home` に居るものの足元
    pub foot: Vec2,
    /// いまのカーソル。画面の外へ出ている間は最後の位置
    pub pointer: Vec2,
    pub dragging: bool,
    /// いま指しているマス（docs/28 §4.2.2）。落とし先の枠を光らせるために描画側が読む
    /// ——光らせないと、どの Subnet に入るのかが落とすまで分からない。
    pub hover: Option<(i32, i32)>,
}

/// ドラッグ開始とみなすカーソル移動量（ワールド座標）
const DRAG_THRESHOLD: f32 = 6.0;

/// 運んでいる建物をふだんより浮かせる高さ。置いてある建物と見分けるため
/// （半透明と色は使えない・`rendering::buildings::UnconnectedBadge` の理由）。
pub(crate) const CARRY_LIFT: f32 = crate::play::design::city::TILE_H * 0.25;

impl DragInfo {
    /// `cell` の建物を、足元が `foot` に見えているときに `press_world` で押した
    pub fn building(id: NodeId, cell: (i32, i32), foot: Vec2, press_world: Vec2) -> Self {
        Self {
            held: Held::Building(id),
            load: Load::building(id, cell),
            home: cell,
            press_world,
            foot,
            pointer: press_world,
            dragging: false,
            hover: None,
        }
    }

    /// 枠 `id` を `press_world` で掴んだ（docs/72 §13）。いま見えていない枠は `None`。
    /// 動かしたと決まってから作る（`gesture` が決める）ので、はじめから運んでいる。
    ///
    /// 行き先を測る基準には中の建物を使う——枠の角を使うと、余白が盤面の縁で削れているだけで
    /// 「盤面の外」と答える。足元は、いちばんずれの小さい建物に合わせる——1棟だけ着地の途中のときに、
    /// 止まっている残りまで一緒にずれない。
    pub fn frame(
        city: &CityGraph,
        proj: &crate::play::rendering::board_view::BoardProjection,
        iac: &crate::play::design::document::IaCState,
        id: &iac_core::cfn::LogicalId,
        press_world: Vec2,
    ) -> Option<Self> {
        let load = crate::play::rendering::enclosures::load_of(city, proj, iac, id)?;
        let home = load.cells().next()?;
        let off = (load.nodes.iter())
            .filter_map(|(node, cell)| Some(proj.drawn_at(city, *node)?.0 - cell_to_world(*cell)))
            .min_by(|a, b| a.length().total_cmp(&b.length()));
        let foot = cell_to_world(home) + off.unwrap_or_default();
        Some(Self {
            held: Held::Frame(id.clone()),
            load,
            home,
            press_world,
            foot,
            pointer: press_world,
            dragging: true,
            hover: None,
        })
    }

    /// カーソルを追う（docs/72 順1）。`None` は窓の外。
    ///
    /// 指すのは足元のマスで、カーソルの下のマスではない——屋根を掴むと、カーソルは足元とは別の
    /// マスを指す。見えている場所・予告・置かれるマスを、ここで1つに揃える。
    fn follow(&mut self, pointer: Option<Vec2>) {
        if let Some(w) = pointer {
            self.pointer = w;
        }
        self.hover = pointer.and_then(|w| world_to_cell(self.foot + w - self.press_world));
    }
}

impl DragState {
    /// 運んでいる荷物と、絵のずれ（docs/72 順1）。押しただけでは出さない
    /// ——クリックのたびに建物が跳ねる。
    pub fn carried(&self) -> Option<Carried> {
        let info = self.0.as_ref().filter(|d| d.dragging)?;
        let at = info.foot + info.pointer - info.press_world + Vec2::Y * CARRY_LIFT;
        Some(Carried {
            load: info.load.clone(),
            by: at - cell_to_world(info.home),
        })
    }
}

/// 正本を作る操作と、その結果の報せ（docs/24 §4）。
///
/// 束ねてあるのは bevy のシステム引数の上限（`place_or_remove` が上限に当たった）のため。
/// 意味のうえでも「操作」と「その結果」で1つ。
#[derive(bevy::ecs::system::SystemParam)]
pub struct Authoring<'w> {
    pub notices: ResMut<'w, crate::play::diagnostics::notice::Notices>,
    /// VPC の中・Subnet の外に落ちたときだけ訊く（docs/36 §3.1）。
    ///
    /// 配置の入り先は `DropTarget` の1本だけを入力にする（docs/36 §5.0）——左パネルの選択を
    /// フォールバックとして混ぜると「盤面では Public を押したのに Private へ入る」が再発する。
    /// 配置と移動で1つの資源（2026-08-28 利用者指定・[`place_into_window::PendingSubnetWindow`]）。
    pub pending_window: ResMut<'w, crate::play::placement::place_into_window::PendingSubnetWindow>,
    /// 正本を持つ建物の撤去だけ訊く（docs/50 §4.2 判断6）。
    pub pending_remove: ResMut<'w, crate::play::ui::windows::confirm::PendingRemove>,
    /// 複数 Subnet を選ぶ途中の状態（docs/52 §3.2）。窓は状態を持たない。
    pub picked_subnets: ResMut<'w, PickedSubnets>,
    pub dialog: ResMut<'w, crate::dialogs::FrontDialog>,
    /// 置くときに論理IDを訊く窓（[`name_window`]）。意味も「置く操作の入力」なので束に入れた。
    pub pending_name: ResMut<'w, crate::play::placement::name_window::PendingName>,
}

/// 既定の論理ID——窓に入れて開く字。
///
/// 本番と同じ採番を写しに対して行う（`prepare` の規律）ので、番号は進まない。別に数えると、
/// 窓に出た名前と実際に付く名前が違う。`Into::Nowhere` で試算してよい——主リソースの採番は
/// 入り先に依らない（入り先が変えるのは付属リソースの有無だけ）。
pub fn default_name(
    state: &crate::play::design::document::IaCState,
    service: &ServiceRef,
) -> String {
    crate::iac::author::prepare(
        &state.document,
        &state.allocator,
        service,
        crate::iac::author::Into::Nowhere,
        &Default::default(),
    )
    .ok()
    .map(|p| p.logical_id.to_string())
    .unwrap_or_default()
}

/// 複数選ぶ途中の状態（docs/52 §3.2・docs/53）。egui の窓は毎フレーム作り直されるので、
/// 窓に状態を持たせない。中身は Subnet と Security Group の2本（Lambda が両方を選ぶ・docs/53 §3 決定1）。
#[derive(Resource, Default)]
pub struct PickedSubnets(pub crate::play::placement::place_into_window::Picks);

/// 1/2/3キー: カタログの明示既定バリアント（`ServiceDef::default_variant`）で alb/ec2/rds を選択
/// （パレットクリックのショートカット）。同じキーをもう一度押すと選択解除。
/// `variants[0]` ではない（docs/20 §2.6）——並べ替えても選ばれるものは変わらない。
pub fn select_kind(
    keys: Res<ButtonInput<KeyCode>>,
    catalog: Res<CatalogRes>,
    mission: Res<MissionRes>,
    mut selected: ResMut<SelectedService>,
) {
    let id = if keys.just_pressed(KeyCode::Digit1) {
        "alb"
    } else if keys.just_pressed(KeyCode::Digit2) {
        "ec2"
    } else if keys.just_pressed(KeyCode::Digit3) {
        "rds"
    } else {
        return;
    };
    if !mission.0.can_place(id) {
        return;
    }
    if selected.0.as_ref().is_some_and(|s| s.service == id) {
        selected.0 = None;
        return;
    }
    if let Some(def) = catalog.0.service(id) {
        selected.0 = Some(ServiceRef::new(&def.id, &def.default_variant().id));
    }
}

/// [`judge_move`] の答え
struct Judged {
    verdict: Verdict,
    /// 落ちた先の Subnet（建物1棟のとき）
    landed: Option<iac_core::cfn::LogicalId>,
    /// そのまま決まるときに書くもの。荷物の行き先と、空の枠の席
    goes: Option<(Load, crate::play::rendering::enclosures::Seating)>,
}

impl From<Verdict> for Judged {
    fn from(verdict: Verdict) -> Self {
        Self {
            verdict,
            landed: None,
            goes: None,
        }
    }
}

/// 運んでいる荷物を、いま指している所で離したらどうなるか（docs/72 順2）。
///
/// 予告（[`forecast_drop`]）と確定（[`drag_and_select`]）の両方がここを通る——別々に書くと、
/// 赤いのに置ける・何も出ていないのに断られる、が起きる。
///
/// 一緒に返す `landed` は、動かす「前」の枠から決める（docs/28 §4.2.2）——動かした後に
/// 引くと、掴んだ建物の枠が付いてきて「自分の Subnet の中」になり、確認が出ない。
///
/// 理由は、行き先に依らないものから順に見る——幾何（枠が重なる）を先に見ると、そもそも動かせない
/// ものの説明が行き先によって変わる。操作の規則は `subnet_move::decide` の答えを写すだけ。
fn judge_move(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    info: &DragInfo,
) -> Judged {
    use crate::play::design::city::{GRID_W, is_buildable};
    use crate::play::rendering::board_view::GLOBAL_ROW;
    use crate::play::rendering::enclosures::{Doing, Moved, breaks_the_frame, worsening_clash};
    use iac_core::subnet_move::DropOutcome;
    let refused = |why: &str| Verdict::Refused(why.to_owned()).into();

    if info.load.nodes.is_empty() {
        return refused(NOTHING_INSIDE);
    }
    let Some(at) = info.hover else {
        return refused(OFF_THE_BOARD);
    };
    if at == info.home {
        return Verdict::Home.into();
    }
    // 荷物の1つでも置けないなら、全部を断る
    let to = info.load.moved(info.home, at);
    if to.nodes.keys().any(|id| proj.display.contains_key(id)) {
        return refused(STAYS_ON_THE_STRIP);
    }
    if (to.cells()).any(|(x, y)| y == GLOBAL_ROW && (0..GRID_W).contains(&x)) {
        return refused(NOT_ON_THE_STRIP);
    }
    if !to.cells().all(is_buildable) {
        return refused(OFF_THE_BOARD);
    }
    let someone_else = |id: &NodeId| !to.nodes.contains_key(id);
    if (to.nodes.values()).any(|c| proj.node_at(city, *c).as_ref().is_some_and(someone_else)) {
        return refused(TAKEN);
    }

    let shown = crate::play::rendering::enclosures::current(city, proj, iac);
    // 所属が変わりうるのは、建物1棟のときだけ。枠ごとなら、どこへ落としても所属は変えない（docs/72 §13.1）
    let main = match &info.held {
        Held::Building(id) => iac.resources_of(*id).first(),
        Held::Frame(_) => None,
    };
    let landed = crate::play::rendering::enclosures::subnet_at(&shown, at).map(|p| p.id.clone());
    let outcome = main.map_or(DropOutcome::Nothing, |id| {
        iac_core::subnet_move::decide(iac.resources(), id, landed.as_ref())
    });
    if let DropOutcome::Refuse(why) = outcome {
        return Verdict::Refused(why).into();
    }
    // この落とし方は囲いを重ねるか（docs/28 §4.2.3）。別の Subnet の枠へ落とすのは意図した操作で、確認の
    // 窓が出るので止めない。所属も変わった状態で見る——座標だけ差し替えると、移った先以外との重なりを見落とす
    let into = match (&outcome, main, landed.as_ref()) {
        (DropOutcome::Confirm(_), Some(id), Some(subnet)) => Some((id, subnet)),
        _ => None,
    };
    let moved = Moved::of(city, proj, iac, &to, into);
    // 文言は `Clash::message` の1本（docs/32 §2.1）。囲いをまたぐ移動でも、確認を出す前に断る
    // ——「移す」を押させてから何も起きないほうが悪い
    let clash = worsening_clash(&moved).map(|c| c.message(Doing::Moving));
    if let Some(why) = clash.or_else(|| breaks_the_frame(&moved, &to)) {
        return Verdict::Refused(why).into();
    }
    let verdict = match outcome {
        DropOutcome::Confirm(_) => Verdict::Asks(ASKS_TO_MOVE),
        DropOutcome::NeedsSubnetSelection { .. } => Verdict::Asks(ASKS_FOR_SUBNETS),
        DropOutcome::Nothing | DropOutcome::Refuse(_) => Verdict::Allowed {
            note: main.and_then(|id| moving_into_a_vpc_does_nothing(&shown, iac, id, at)),
        },
    };
    let goes = matches!(verdict, Verdict::Allowed { .. }).then(|| (to, moved.seating()));
    Judged {
        verdict,
        landed,
        goes,
    }
}

/// VPC の枠の中へ動かしたが、所属は変わらないことの説明（docs/52 §3.4）。
///
/// 出すのは3つとも満たすときだけ: Group 経由で属す種類 ／ VPC の枠の中へ落ちた ／ まだどの VPC にも
/// 属していない。関係ない移動に毎回出すと、本物の拒否が埋もれる。
fn moving_into_a_vpc_does_nothing(
    shown: &[crate::board::enclosure_layout::PlacedEnclosure],
    iac: &crate::play::design::document::IaCState,
    logical: &iac_core::cfn::LogicalId,
    to: (i32, i32),
) -> Option<String> {
    let res = iac.resources().get(logical)?;
    // 複数の Subnet を選んで属す種類だけ（型名を並べない）——Group 経由（RDS）も入れ子（Lambda・docs/53）も、
    // 掴んで移す道は「単一の `SubnetId`」前提なので書かれない
    iac_core::subnet_move::many_subnets(&res.cfn_type)?;
    // もう属しているなら言うことは無い
    if iac_core::vpc_reach::vpc_of(iac.resources(), logical).is_ok() {
        return None;
    }
    // VPC の枠の中へ落ちたときだけ
    let enclosures = iac_core::enclosure::enclosures_of(iac.resources());
    match crate::play::rendering::enclosures::drop_target(shown, &enclosures, to) {
        crate::play::rendering::enclosures::DropTarget::Band { .. } => {
            Some("VPC には入っていません（置き直すと Subnet を選べます）".to_string())
        }
        _ => None,
    }
}

/// いまそのリソースに付いている Security Group（純関数）。同じ VPC の中で動かすとき、
/// そのまま残せるように選択済みにするために引く。参照の行き先の型で見る（型名を並べない）。
fn current_security_groups(
    props: &iac_core::IaCProperties,
    id: &iac_core::cfn::LogicalId,
) -> Vec<iac_core::cfn::LogicalId> {
    iac_core::relation::derive_references(props)
        .into_iter()
        .filter(|r| r.from_logical_id == *id)
        .filter_map(|r| match r.to {
            iac_core::relation::ReferenceTarget::Resource(to) => Some(to),
            iac_core::relation::ReferenceTarget::Unresolved(_) => None,
        })
        .filter(|to| {
            props.get(to).map(|r| r.cfn_type.as_str()) == Some(iac_core::enclosure::SECURITY_GROUP)
        })
        .collect()
}

/// その VPC に在る Security Group（純関数）。どの VPC のものか辿れないものは並べない。
fn security_groups_in(
    props: &iac_core::IaCProperties,
    vpc: &iac_core::cfn::LogicalId,
) -> Vec<iac_core::cfn::LogicalId> {
    props
        .iter()
        .filter(|(_, r)| r.cfn_type == iac_core::enclosure::SECURITY_GROUP)
        .map(|(id, _)| id.clone())
        .filter(|id| iac_core::vpc_reach::vpc_of(props, id).as_ref() == Ok(vpc))
        .collect()
}

/// 落とした先が別の囲いなら確認を出す（docs/28 §4.2.2）。
///
/// ここで正本を書かない（`edit::apply_action` の入口は `project::apply_edits` の1か所）。
/// 落とし先の Subnet は呼び手が「動かす前」の枠（`rendering::enclosures`）から決めて渡す
/// ——枠を光らせるのと同じ答えを読まないと、光った枠と違う所へ入る。
/// 呼ぶのは [`judge_move`] が「訊く」と答えたときだけで、呼び手は `pos` を書かない（docs/59 §18.6）。
#[allow(clippy::too_many_arguments)] // 盤面・見せ方・正本・2つの窓・掴んでいるもの
fn settle_subnet_move(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &mut crate::play::design::document::IaCState,
    notices: &mut crate::play::diagnostics::notice::Notices,
    dialog: &mut crate::dialogs::FrontDialog,
    pending: &mut crate::play::placement::subnet_move_window::PendingSubnetMove,
    // 窓の持ち主は1つ（配置と共有する）
    pending_window: &mut crate::play::placement::place_into_window::PendingSubnetWindow,
    picked: &mut crate::play::placement::place_into_window::Picks,
    node: NodeId,
    // 落とした先。確認の間だけ「仮位置」として持つ
    to_cell: (i32, i32),
    // 動かす「前」に決めた落とし先——動かした後に決め直すと、掴んだ建物の枠が一緒に動いて
    // 「自分の Subnet の中に居る」ことになり、確認が出ない
    to: Option<&iac_core::cfn::LogicalId>,
) {
    use iac_core::subnet_move::DropOutcome;

    // このノードが持つ主リソース（通常は0か1個）
    let Some(logical_id) = iac.resources_of(node).first().cloned() else {
        return;
    };
    match iac_core::subnet_move::decide(iac.resources(), &logical_id, to) {
        DropOutcome::Confirm(mv) => {
            crate::play::placement::subnet_move_window::open(
                dialog,
                pending,
                crate::play::placement::subnet_move_window::PendingMove { node, to_cell, mv },
            );
        }
        // 黙って何も起きないにはしない（§4.2.1）——既存の受け皿へ流す。
        // 断られたのは正本の `SubnetId` だけで、盤面の移動は成立する
        DropOutcome::Refuse(why) => notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            why,
        ),
        // 書き先が入れ子の型は、断らずに窓で訊く（2026-08-28 利用者判断）——置くときは窓が出るのに
        // 動かすと断られる、という食い違いを消す
        DropOutcome::NeedsSubnetSelection { target_vpc } => {
            // 窓は1つしか出せない（`drag_and_select` の入口で弾いているので、ここへは来ないはず）
            if dialog.any_open() {
                return;
            }
            let Some(to) = to else {
                return;
            };
            let shown = crate::play::rendering::enclosures::current(city, proj, iac);
            let enclosures = iac_core::enclosure::enclosures_of(iac.resources());
            let subnets = crate::play::rendering::enclosures::shown_subnets_of(
                &shown,
                &enclosures,
                &target_vpc,
            );
            // `ServiceRef` を経由しない——動かしているのは正本に居るリソースなので、その型から直に引く
            let cfn_type = iac
                .resources()
                .get(&logical_id)
                .map(|r| r.cfn_type.clone())
                .unwrap_or_default();
            let current = current_security_groups(iac.resources(), &logical_id);
            let crossing = iac_core::vpc_reach::vpc_of(iac.resources(), &logical_id)
                .is_ok_and(|from| from != target_vpc);
            crate::play::placement::place_into_window::open_move_into(
                dialog,
                pending_window,
                picked,
                crate::play::placement::place_into_window::MovingInto {
                    node,
                    logical_id: logical_id.clone(),
                    cell: to_cell,
                    dropped: to.clone(),
                    subnets,
                    // Group は出さない（ここへ来るのは `Nested` の型だけ）
                    groups: Vec::new(),
                    security_groups: security_groups_in(iac.resources(), &target_vpc),
                    shape: iac_core::subnet_move::many_subnets(&cfn_type),
                    vpc: target_vpc,
                    crossing,
                },
                &current,
            );
        }
        DropOutcome::Nothing => {}
    }
}

/// 設計フェーズ: 建物のドラッグ移動と、クリック（動かさず離す）でのインスペクタ選択。
/// 移動は位置の見た目だけでグラフに影響しないため、変更回数には数えない。固定インフラも移動可。
/// ここはドラッグの状態（[`DragState`]）を更新し、離したときに確定するだけで、運んでいる間の
/// 絵の位置は描画側（`rendering::buildings::refresh_node_appearance`）が決める（docs/71 R2-1）。
#[allow(clippy::too_many_arguments)]
pub fn drag_and_select(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    assets: Res<SpriteAssets>,
    // 設計は束で受ける（docs/59 §18.9）——`ResMut<CityGraph>` を直に受けると、Command を迂回する
    // 道が戻る。盤面・正本・部品表をここから取り、書くのは `project::` の入口だけ
    mut write: crate::play::project::ProjectWrite,
    // 書くのは、離して決まったときの空の枠の席だけ（`carry::relocate`）
    mut proj: ResMut<crate::play::rendering::board_view::BoardProjection>,
    mut drag: ResMut<DragState>,
    mut selected_node: ResMut<SelectedNode>,
    link: Res<LinkDrag>,
    grip: Res<crate::play::input::frame_grip::FrameGrip>,
    // 囲いをまたぐ移動（docs/28 §4.2.2）
    mut notices: ResMut<crate::play::diagnostics::notice::Notices>,
    mut dialog: ResMut<crate::dialogs::FrontDialog>,
    mut pending: ResMut<crate::play::placement::subnet_move_window::PendingSubnetMove>,
    // 窓の持ち主は1つ（書き込みだけが別）
    mut pending_window: ResMut<crate::play::placement::place_into_window::PendingSubnetWindow>,
    mut picked_subnets: ResMut<PickedSubnets>,
) {
    // 配線ハンドルを掴んでいる/掴んだフレームは、建物の移動・選択に手を出さない。
    // 進行中の移動ドラッグは触らない（配線ドラッグは押下時にしか始まらないので競合しない）
    if link.blocks_pointer() {
        return;
    }
    // 窓が出ている間は盤面を触らせない——モーダルの背後で建物が動く。
    // 掴みかけも落とす（窓を閉じた瞬間に、掴んだままだった建物が飛ばないように）
    if dialog.any_open() {
        drag.0 = None;
        return;
    }
    // 欄ごとに借りを割る（§18.9）——束のまま持つと、盤面と正本を同時に触れない
    let crate::play::project::ProjectWrite {
        city, iac, catalog, ..
    } = &mut write;
    // 入場の途中では盤面がまだ無い（`ProjectWrite` が `Option` で持つ理由）ので、無ければ何もしない
    let Some(city) = city.as_mut() else {
        return;
    };
    let catalog = &**catalog;
    let world = cursor_world(&windows, &camera);

    if buttons.just_pressed(MouseButton::Left) {
        if let Some(w) = world
            && let Some(id) = node_at_world(city, &proj, &catalog.0, &assets, w)
            && let Some(cell) = proj.display_pos(city, id)
            && let Some((foot, _)) = proj.drawn_at(city, id)
        {
            drag.0 = Some(DragInfo::building(id, cell, foot, w));
        }
        return;
    }

    // 名札で枠を持ち上げた（docs/72 §13.3）
    if let Some((id, press)) = &grip.lifted
        && let Some((cam, cam_tf)) = camera.iter().next()
        && let Ok(press) = cam.viewport_to_world_2d(cam_tf, *press)
    {
        drag.0 = DragInfo::frame(city, &proj, iac, id, press);
    }

    if buttons.pressed(MouseButton::Left) {
        if let Some(info) = drag.0.as_mut() {
            info.dragging |= world.is_some_and(|w| w.distance(info.press_world) > DRAG_THRESHOLD);
            if info.dragging {
                // 絵はここで動かさない（docs/71 R2-1）——`board_view::project` が映し方へ写し、
                // 位置を書くのは `buildings::refresh_node_appearance` だけ
                info.follow(world);
            }
        }
        return;
    }

    if buttons.just_released(MouseButton::Left)
        && let Some(mut info) = drag.0.take()
    {
        if info.dragging {
            info.follow(world);
            let topic = crate::play::diagnostics::notice::Topic::Board;
            let failure = crate::play::diagnostics::notice::NoticeStyle::Failure;
            // 判定は予告と同じ1本。ここで場合分けを足さない——予告と食い違う
            let judged = judge_move(city, &proj, iac, &info);
            match judged.verdict {
                // 黙って戻さない——出さないと、掴んで離しただけで元に戻る原因の分からない挙動になる
                Verdict::Refused(why) => notices.post(topic, failure, why),
                // 通ったら前の理由を消す（消さないと、直した後も古い赤字が出続ける）
                Verdict::Home => notices.clear(topic),
                Verdict::Allowed { note } => {
                    match note {
                        Some(why) => notices.post(topic, failure, why),
                        None => notices.clear(topic),
                    }
                    if let Some((to, seats)) = judged.goes {
                        carry::relocate(city, &mut proj, to.nodes, seats);
                    }
                }
                // 囲いをまたぐ（docs/28 §4.2.2）。ここで正本も `pos` も書かず、窓を出すだけ
                // （docs/59 §18.6）——答えを待たずに設計を書くと、断られたときに「戻す処理」が要る。
                // 仮位置は `BoardProjection::pending_move` が見せ方として持つ
                Verdict::Asks(_) => {
                    notices.clear(topic);
                    if let (Held::Building(node), Some(to)) = (&info.held, info.hover) {
                        settle_subnet_move(
                            city,
                            &proj,
                            &mut *iac,
                            &mut notices,
                            &mut dialog,
                            &mut pending,
                            &mut pending_window,
                            &mut picked_subnets.0,
                            *node,
                            to,
                            judged.landed.as_ref(),
                        );
                    }
                }
            }
        } else if let Held::Building(id) = info.held {
            selected_node.0 = Some(id);
        }
    }
}

/// [`drag_and_select`] が走らない間の掴みを片付ける（docs/72 順1・順2）。
///
/// あちらは、カーソルがパネルの上にある間も、設計フェーズ以外でも走らない。そこで離されると「離した」を
/// 見る人がおらず、建物が宙に浮いたまま残る。パネルの上にいる間は「盤面の外」を指していることにする
/// ——最後に指したマスの予告（置ける）を出し続けると、離したときに嘘になる。
/// 盤面の上で離したぶんは先に `drag_and_select` が片付けるので、ここには来ない。
pub fn drop_lost_grab(
    buttons: Res<ButtonInput<MouseButton>>,
    egui_wants: Res<bevy_egui::input::EguiWantsInput>,
    phase: Res<State<crate::play::Phase>>,
    mut drag: ResMut<DragState>,
    mut notices: ResMut<crate::play::diagnostics::notice::Notices>,
) {
    // 読むだけで変更の印を付けない
    let Some(info) = drag.0.as_ref() else { return };
    let (dragging, aiming) = (info.dragging, info.hover.is_some());
    if *phase.get() != crate::play::Phase::Design {
        // 走行中は動かせない
        drag.0 = None;
    } else if !buttons.pressed(MouseButton::Left) {
        drag.0 = None;
        if dragging {
            notices.post(
                crate::play::diagnostics::notice::Topic::Board,
                crate::play::diagnostics::notice::NoticeStyle::Failure,
                OFF_THE_BOARD,
            );
        }
    } else if aiming
        && egui_wants.wants_any_pointer_input()
        && let Some(info) = drag.0.as_mut()
    {
        info.hover = None;
    }
}

/// 設計フェーズ: 空セルへのワンショット配置と右クリック撤去。
/// 建物クリックの選択/移動は drag_and_select が担当する。
#[allow(clippy::too_many_arguments)]
pub fn place_or_remove(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    mut selected: ResMut<SelectedService>,
    assets: Res<SpriteAssets>,
    // 設計は束で受ける（docs/59 §18.9）。書くのは `project::` の関数だけ
    mut write: crate::play::project::ProjectWrite,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut selected_node: ResMut<SelectedNode>,
    link: Res<LinkDrag>,
    source: Res<PlaySource>,
    sandbox: Res<crate::play::SandboxSetup>,
    board_click: Res<crate::play::input::camera_pan::BoardClick>,
    // 正本もここで作る（docs/20 §1.3）。盤面と正本は一括で確定する
    mut authoring: Authoring,
) {
    if link.blocks_pointer() {
        return;
    }
    // 欄ごとに借りを割る（§18.9）——束のまま持つと、盤面と正本を同時に触れない
    let crate::play::project::ProjectWrite {
        city,
        // 束から取る——別に `Res<MissionRes>` を取ると、束の `ResMut` と同居して起動時に落ちる（B0002）
        mission,
        iac,
        overrides,
        catalog,
        ..
    } = &mut write;
    // 入場の途中では盤面がまだ無い——この系統は在るときだけ働く
    let Some(city) = city.as_mut() else {
        return;
    };
    let Some(mission) = mission.as_deref() else {
        return;
    };
    let catalog = &**catalog;
    // 左は「クリック確定」を見る。押した瞬間に置くと、空き地をドラッグしてカメラを動かしたときにも
    // 置かれる。動いたかどうかの見分けは `gesture` が1か所で持つ——ここでは訊くだけ
    let left = board_click.0.is_some();
    let right = buttons.just_pressed(MouseButton::Right);
    if !left && !right {
        return;
    }
    let Some(world) = cursor_world(&windows, &camera) else {
        return;
    };
    let (notices, pending_remove, dialog) = (
        &mut *authoring.notices,
        &mut *authoring.pending_remove,
        &mut *authoring.dialog,
    );
    let node_hit = node_at_world(city, &proj, &catalog.0, &assets, world);

    if left {
        if node_hit.is_some() {
            return; // 建物への左クリックは drag_and_select が処理
        }
        let Some(cell) = world_to_cell(world) else {
            return;
        };
        match proj.node_at(city, cell) {
            // 建物矩形は外れたが足元マスは占有 → 選択扱い
            Some(id) => selected_node.0 = Some(id),
            // `GLOBAL` 帯には建てられない（docs/28 §1.8）——帯は映す場所で、置く場所ではない
            None if !crate::play::design::city::is_buildable(cell) => {
                if selected.0.is_some() {
                    notices.post(
                        crate::play::diagnostics::notice::Topic::Board,
                        crate::play::diagnostics::notice::NoticeStyle::Failure,
                        NOT_ON_THE_STRIP,
                    );
                }
            }
            None => match selected.0.clone() {
                Some(sref) if mission.0.can_place(&sref.service) => {
                    // 断ると決まっているなら名前を訊かない（docs/72 順2）——打たせてから断ると無駄になる。
                    // 選択は残す（隣のマスを押し直せる）
                    if let Verdict::Refused(why) = judge_place(city, &proj, iac, &sref, cell) {
                        notices.post(
                            crate::play::diagnostics::notice::Topic::Board,
                            crate::play::diagnostics::notice::NoticeStyle::Failure,
                            why,
                        );
                        return;
                    }
                    // 入り先は落としたマスが決める（docs/36 段3）
                    let region = sandbox_region(&source, &sandbox);
                    // 正本を作る置き方なので、まず名前を訊く。ここでは盤面も正本も触らず、続きは
                    // `answer_name_place`（入り先の判断 `decide_into` → `author_place` もそちらの1か所。クリック側でも
                    // 進めると入口が2つになる）。ミッションでも訊く（docs/20 §1.8）——訊かずに置く道を残すと2本目の入口になる。
                    // 置いても線は張られない（docs/47）。サンドボックスでは「build in」で選んだリージョンに置く
                    let default = default_name(iac, &sref);
                    crate::play::placement::name_window::open(
                        &mut authoring.dialog,
                        &mut authoring.pending_name,
                        sref,
                        cell,
                        region,
                        default,
                    );
                    // 選択は外す（ワンショット配置）
                    selected.0 = None;
                }
                _ => selected_node.0 = None,
            },
        }
    } else if right {
        let target = node_hit.or_else(|| world_to_cell(world).and_then(|c| proj.node_at(city, c)));
        if let Some(id) = target
            && let Some(node) = city.graph.node(id)
            && mission.0.can_place(&node.service.service)
        {
            // 主リソースと対応表も消す（docs/20 §1.4）。他からの参照は掃除しない——宙に浮いた参照は
            // 書き出し前検査が報告する。掴んだ `NodeId` をそのまま渡す（座標へ戻すと、帯へ射影された
            // Global が引けない）。正本を持つ建物は訊いてから消す（docs/50 §4.2 判断6・undo は無い）——
            // 判断は `ui::windows::confirm::request_removal` の1本で、インスペクタのボタンと同じものを通る。
            // 名前が返るのは「訊かずに外した」とき
            if let Some(name) = crate::play::ui::windows::confirm::request_removal(
                id,
                &mut *city,
                iac,
                &mut *overrides,
                pending_remove,
                dialog,
            ) {
                // 手応えを残す（docs/50 §4.4 D-18）
                notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Success,
                    format!("{name} を取り外しました"),
                );
                if selected_node.0 == Some(id) {
                    selected_node.0 = None;
                }
            }
        }
    }
}

/// 実行フェーズ: 建物を選ぶだけ（2026-08-19 実機判断）。
///
/// 走らせたまま置けない——docs/02 §1.2 は「停止中も部品追加・スケール変更・SG開閉が可能→再開」
/// 「通常実行中は不可」と決めている。自動配線が無い（docs/47）ので、走行中に置いた建物は線が無く、
/// 動かないまま固定費だけ掛かる。「詰まったら自動で止まる → その場で足して再開」は変えていない
/// （止まっていれば `Phase::Design` と同じ道が使える）。
///
/// 空きマスを押しても黙らない——何も起きないと「壊れている」と読まれるので、止めれば置けることを言う。
#[allow(clippy::too_many_arguments)]
pub fn select_during_run(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    catalog: Res<CatalogRes>,
    assets: Res<SpriteAssets>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut selected_node: ResMut<SelectedNode>,
    selected: Res<SelectedService>,
    link: Res<LinkDrag>,
    board_click: Res<crate::play::input::camera_pan::BoardClick>,
    mut notices: ResMut<crate::play::diagnostics::notice::Notices>,
) {
    if link.blocks_pointer() {
        return;
    }
    let Some(world) = cursor_world(&windows, &camera) else {
        return;
    };
    // 建物の選択は押した瞬間を直に見る（`drag_and_select` と同じ）。`BoardClick` では選べない——
    // `gesture` は建物の上でジェスチャを始めない（`PressContext::starts_board_gesture` が `on_node` で
    // 断る）ので、建物を押しても `BoardClick` は `None` のまま
    if buttons.just_pressed(MouseButton::Left) {
        // 建物を押したら選ぶ——走らせているときこそ「どれが詰まっているか」を見たい
        if let Some(id) = node_at_world(&city, &proj, &catalog.0, &assets, world) {
            selected_node.0 = Some(id);
            return;
        }
        // 建物矩形は外れたが足元マスは占有 → 選択扱い
        if let Some(cell) = world_to_cell(world)
            && let Some(id) = proj.node_at(&city, cell)
        {
            selected_node.0 = Some(id);
            return;
        }
    }
    // 空きマスの報せは「クリック確定」を見る（押した瞬間で言うと、カメラを動かしただけでも出る）
    if board_click.0.is_none() {
        return;
    }
    let Some(cell) = world_to_cell(world) else {
        return;
    };
    if proj.node_at(&city, cell).is_some() {
        return;
    }
    // 空きマスを押した。選んでいるサービスが在るなら置けない理由を言い、無いなら黙る
    if selected.0.is_some() && crate::play::design::city::is_buildable(cell) {
        notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            RUNNING_CANNOT_PLACE,
        );
    }
    // 選択は外さない——押し損ねただけで右パネルが閉じると、走らせながら数字を追えない
}

/// 文言の作り手は1つ——番人がこの字を見る。
pub const RUNNING_CANNOT_PLACE: &str = "走らせている間は置けません（一時停止すると置けます）";

/// その配置が囲いの読み違えを増やすか（docs/36 §5.1・番人5）。
///
/// 「置いたらどうなるか」を推測で作らない——`author::prepare` が実際に次に確保する `LogicalId` と
/// 実際に書く `Properties` で「予定の正本」を組んで判定する。名前をでっち上げると、実在の
/// リソースとぶつかったときに別物の位置で判定する（静かに間違う）。
/// `prepare` は副作用が無いので、ここで断れば正本・盤面・対応表・`next_serial` のどれも動かない。
/// 正本に囲いが無ければ見ない。
#[allow(clippy::too_many_arguments)] // 幾何と正本の判定に要る列挙。束ねると本番と別の正本を見る道ができる
fn placing_clash(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    state: &crate::play::design::document::IaCState,
    service: &ServiceRef,
    cell: (i32, i32),
    into: crate::iac::author::Into<'_>,
    // 本番と同じ名前で見る——幾何の判定は名前に依らないが、同じ引数を渡さないと判定と本番が
    // 別の正本を見ることになる
    name: &iac_core::ChosenName,
) -> Option<String> {
    // 採番も Properties も本番と同じ1本から引く（写しなので進まない）。名前が使えないときは `None`
    // ——幾何の話ではないので、断るのは本番の `place`（理由つきで報せる）
    let prepared =
        crate::iac::author::prepare(&state.document, &state.allocator, service, into, name).ok()?;
    // 予定の正本——いまの正本に、これから作るリソースを1件足したもの
    let mut planned = state.resources().clone();
    planned
        .insert(prepared.logical_id.clone(), prepared.resource)
        .ok()?;

    let occupied: std::collections::BTreeSet<(i32, i32)> = city
        .graph
        .nodes()
        .iter()
        .filter(|n| proj.is_shown(n.id))
        .filter_map(|n| proj.display_pos(city, n.id))
        .collect();
    // 表示位置も本番と同じ引き方（`rendering::enclosures::current` と同じ）
    let cell_of = |id: &iac_core::cfn::LogicalId| {
        let node = state.bindings.owner_of(id)?;
        proj.is_shown(node).then(|| proj.display_pos(city, node))?
    };
    crate::play::rendering::enclosures::placing_worsens_clash(
        state.resources(),
        &planned,
        &occupied,
        cell_of,
        &prepared.logical_id,
        cell,
        proj.empty_seats.here(),
    )
    // これから置く——VPC の外へ置くという道がもう1つある（docs/36 §3.2）
    .map(|clash| clash.message(crate::play::rendering::enclosures::Doing::Placing))
}

/// `at` へ新しく置いたらどうなるか（docs/72 順2）。予告と、押した瞬間の両方がここを通る。
///
/// 名前はまだ訊いていないが、幾何の判定は名前に依らない。どの Subnet を選ぶかで変わる所は断らない
/// ——決まっていないことを赤で断言しない（選んだ後に `author_place` の門が見る）。
fn judge_place(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    service: &ServiceRef,
    at: (i32, i32),
) -> Verdict {
    use crate::play::BandAsk;
    use crate::play::rendering::enclosures::{DropTarget, drop_target};

    let shown = crate::play::rendering::enclosures::current(city, proj, iac);
    let enclosures = iac_core::enclosure::enclosures_of(iac.resources());
    let ask = crate::play::band_ask(Some(service));
    // 窓を開くかの分かれ目は `decide_into` と同じ（複数の Subnet を持つ種類は、枠へ落としても訊く）
    let into = match drop_target(&shown, &enclosures, at) {
        DropTarget::Subnet(_) if ask == BandAsk::Many => {
            return Verdict::Asks(ASKS_WHERE_TO_PLACE);
        }
        DropTarget::Band { .. } if ask != BandAsk::Nothing => {
            return Verdict::Asks(ASKS_WHERE_TO_PLACE);
        }
        DropTarget::Subnet(id) => Some(id),
        DropTarget::Band { .. } | DropTarget::Outside => None,
    };
    let into = into
        .as_ref()
        .map_or(crate::iac::author::Into::Nowhere, |id| {
            crate::iac::author::Into::Subnet(id)
        });
    match placing_clash(city, proj, iac, service, at, into, &Default::default()) {
        Some(why) => Verdict::Refused(why),
        None => Verdict::Allowed { note: None },
    }
}

/// 離す（押す）前に、どうなるかを見ておく（docs/72 順2）。
///
/// 判定は重い（100棟で1フレームぶん・docs/72 §2.1）ので、指すマスか盤面か設計が変わったときだけ
/// やり直す。
pub fn forecast_drop(
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    iac: Res<crate::play::design::document::IaCState>,
    drag: Res<DragState>,
    ghost: Res<GhostAim>,
    selected: Res<SelectedService>,
    mut forecast: ResMut<DropForecast>,
) {
    let carrying = drag.0.as_ref().filter(|d| d.dragging);
    let aim = match (carrying, ghost.0, selected.0.as_ref()) {
        (Some(d), _, _) => Aim::Carry {
            held: d.held.clone(),
            hover: d.hover,
        },
        (None, Some(at), Some(service)) => Aim::Place {
            service: service.clone(),
            at,
        },
        _ => {
            if forecast.now.is_some() {
                *forecast = DropForecast::default();
            }
            return;
        }
    };
    if !city.is_changed() && !iac.is_changed() && forecast.aim.as_ref() == Some(&aim) {
        return;
    }
    let now = match (&aim, carrying) {
        (Aim::Place { service, at }, _) => Forecast {
            at: Some(*at),
            verdict: judge_place(&city, &proj, &iac, service, *at),
        },
        (Aim::Carry { hover, .. }, Some(info)) => Forecast {
            at: *hover,
            verdict: judge_move(&city, &proj, &iac, info).verdict,
        },
        (Aim::Carry { .. }, None) => return,
    };
    *forecast = DropForecast {
        now: Some(now),
        aim: Some(aim),
    };
}

/// 窓に関わるものの束。引数を増やすより「窓の状態」という1つの意味にまとめる。
struct AskingWindow<'a> {
    dialog: &'a mut crate::dialogs::FrontDialog,
    pending: &'a mut crate::play::placement::place_into_window::PendingSubnetWindow,
    /// 開くたびに空にする——前の選択を持ち越さない
    picked: &'a mut crate::play::placement::place_into_window::Picks,
}

/// 落としたマスから入り先を決める（docs/36 §3.1）。
///
/// | 返り値 | 意味 |
/// |---|---|
/// | `Some(Some(id))` | その Subnet へ入れて置く |
/// | `Some(None)` | 置くが、何も書かない（`Loose`） |
/// | `None` | まだ置かない——Subnet の窓を開いた |
///
/// 左パネルの選択は読まない（docs/36 §5.0）——入力は
/// [`crate::play::rendering::enclosures::drop_target`] の1本だけ（フォールバックに混ぜると
/// 「盤面では Public を押したのに Private へ入る」が再発する）。何を訊くかは `play::band_ask` の1本。
#[allow(clippy::too_many_arguments)] // 盤面・見せ方・正本・置くものの列挙。束ねると入口が増える
fn decide_into(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    win: AskingWindow<'_>,
    service: &ServiceRef,
    cell: (i32, i32),
    region: Option<String>,
    // もう決まっている名前。Subnet の窓へ積んで持ち回す
    name: iac_core::ChosenName,
) -> Option<Option<iac_core::cfn::LogicalId>> {
    use crate::play::rendering::enclosures::{DropTarget, drop_target as target_of};

    let shown = crate::play::rendering::enclosures::current(city, proj, iac);
    let enclosures = iac_core::enclosure::enclosures_of(iac.resources());
    match target_of(&shown, &enclosures, cell) {
        DropTarget::Subnet(id) => {
            // 単一の `SubnetId` を持てない型（Fargate・Lambda・RDS）も、枠へ落とせる——書き先の形が
            // 違うだけ。`Into::Subnet` へ回すと `can_move` に弾かれる。直接書かずに窓を通す——awsvpc も
            // `VpcConfig` も Security Group が要る（`check_nested` が0件を断る）ので、訊かずに書くと
            // 成立しない構成になる
            if crate::play::band_ask(Some(service)) == crate::play::BandAsk::Many {
                // 親の VPC は正本から読む（矩形の入れ子で判定しない）
                let vpc = enclosures
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| e.parent.clone());
                if let Some(vpc) = vpc {
                    let subnets = crate::play::rendering::enclosures::shown_subnets_of(
                        &shown,
                        &enclosures,
                        &vpc,
                    );
                    open_choose_subnets(
                        win,
                        service,
                        cell,
                        region,
                        name,
                        iac,
                        vpc,
                        subnets,
                        // 落とした枠を選んだ状態にする（窓を開いた時点で分かっている）。`open` の「開くたびに
                        // 空にする」は守る（後から入れる）
                        Some(id),
                    );
                    return None;
                }
            }
            Some(Some(id))
        }
        // VPC の外は `Loose`（訊かない）——S3 等はここが正常
        DropTarget::Outside => Some(None),
        DropTarget::Band { vpc, subnets } => {
            // 何を訊くかは純関数の1本（`play::band_ask`・docs/52 §3.2）——ここで `if` を書くと、番人が
            // 「呼んでいるか」しか見られない
            let ask = crate::play::band_ask(Some(service));
            // 書ける形が無い種類（S3・ALB）には訊かず、VPC の外へ置く
            if ask == crate::play::BandAsk::Nothing {
                return Some(None);
            }
            open_choose_subnets(win, service, cell, region, name, iac, vpc, subnets, None);
            None
        }
    }
}

/// Subnet を選ぶ窓を開く（帯からも、枠からも通る1本）。
///
/// 2か所で組み立てない——片方だけ `groups` を渡し忘れると、「既存の DB サブネットグループを使う」が黙って消える。
/// `preselect` は落とした枠（枠へ落としたときだけ `Some`）。
#[allow(clippy::too_many_arguments)]
fn open_choose_subnets(
    win: AskingWindow<'_>,
    service: &ServiceRef,
    cell: (i32, i32),
    region: Option<String>,
    name: iac_core::ChosenName,
    iac: &crate::play::design::document::IaCState,
    vpc: iac_core::cfn::LogicalId,
    subnets: Vec<iac_core::cfn::LogicalId>,
    preselect: Option<iac_core::cfn::LogicalId>,
) {
    // 窓の形は書き先の形から引く（docs/53）——`bool` にしない
    let shape = crate::play::placement_shape(Some(service));
    // 同じ VPC の Group だけ出す（2026-08-16 利用者指定）
    let groups = crate::play::shareable_groups(iac.resources(), Some(service), &vpc);
    // 同じ VPC の Security Group だけ（docs/53 §3 決定1）
    let security_groups =
        crate::play::attachable_security_groups(iac.resources(), Some(service), &vpc);
    // 選ぶ余地が無いもの（SG が1つだけ）は選んでおく（2026-08-28 利用者判断）。窓に見えていて
    // 押す前に外せるので、黙って書くのとは違う。2つ以上あるときは選ばない（勝手に決めることになる）
    let only_sg = match security_groups.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    };
    crate::play::placement::place_into_window::open(
        win.dialog,
        win.pending,
        win.picked,
        crate::play::placement::place_into_window::PendingPlacement {
            service: service.clone(),
            cell,
            name,
            region,
            vpc,
            subnets,
            groups,
            security_groups,
            shape,
        },
    );
    // `open` が空にした後で入れる——順番を逆にすると消える
    if let Some(id) = preselect {
        win.picked.subnets.insert(id);
    }
    if let Some(sg) = only_sg {
        win.picked.security_groups.insert(sg);
    }
}

/// 配置プレビュー: ホバー中の空セルに選択サービスを半透明表示。
/// 建物の上（矩形ヒット）やドラッグ中は表示しない。
#[allow(clippy::too_many_arguments)]
pub fn update_ghost(
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    selected: Res<SelectedService>,
    mission: Res<MissionRes>,
    catalog: Res<CatalogRes>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    assets: Res<SpriteAssets>,
    drag: Res<DragState>,
    egui_wants: Res<bevy_egui::input::EguiWantsInput>,
    mut aim: ResMut<GhostAim>,
    mut ghost: Query<(&mut Sprite, &mut Transform, &mut Visibility), With<Ghost>>,
) {
    let Ok((mut sprite, mut transform, mut visibility)) = ghost.single_mut() else {
        return;
    };
    let armed = selected.0.as_ref();
    let blocked = egui_wants.wants_any_pointer_input() || drag.0.is_some() || armed.is_none();
    let world = if blocked {
        None
    } else {
        cursor_world(&windows, &camera)
    };
    let showable = armed.zip(world).and_then(|(sref, w)| {
        if node_at_world(&city, &proj, &catalog.0, &assets, w).is_some() {
            return None;
        }
        world_to_cell(w)
            // `GLOBAL` 帯には出さない（docs/28 §1.8）——置けない所に予告を出すと、押しても何も起きない
            .filter(|c| crate::play::design::city::is_buildable(*c))
            .filter(|c| proj.node_at(&city, *c).is_none())
            .filter(|_| mission.0.can_place(&sref.service))
            .map(|c| (sref, c))
    });
    // 同じ分岐から出す（docs/36 段2）——枠を光らせる側が「ゴーストが見えているか」を導き直すと、必ずずれる
    aim.0 = showable.map(|(_, cell)| cell);
    match showable {
        Some((sref, cell)) => {
            let size = Some(appearance_size(sref, &catalog.0, &assets));
            match sprite_handle(&assets, sref) {
                Some(handle) => {
                    sprite.image = handle.clone();
                    sprite.custom_size = size;
                    sprite.color = Color::srgba(1.0, 1.0, 1.0, 0.55);
                }
                None => {
                    sprite.image = Handle::default();
                    sprite.custom_size = size;
                    sprite.color = service_color(&sref.service).with_alpha(0.45);
                }
            }
            transform.translation = cell_to_world(cell).extend(depth_z(cell) + 0.001);
            *visibility = Visibility::Visible;
        }
        None => *visibility = Visibility::Hidden,
    }
}

/// 正本も作る配置の呼び出しをここ1か所に集める（docs/20 §1.3）。
///
/// 別々に書くと、片方だけ正本を作る状態になる。置けなかったときは盤面も正本も触らない（§1.7）。
/// 線は張らない（docs/47・配線は手動だけ）。
#[allow(clippy::too_many_arguments)]
fn author_place(
    city: &mut CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &mut crate::play::design::document::IaCState,
    // 操作の結果は `Notices` の1本へ（docs/24 §4）——盤面のそばに出る
    notices: &mut crate::play::diagnostics::notice::Notices,
    service: ServiceRef,
    cell: (i32, i32),
    region: Option<String>,
    // 決まった入り先（docs/36 §5.0）。`None` なら正本に何も書かない。入力は `DropTarget` の1本で、
    // 左パネルの選択を読み直さない（フォールバックを持たせると盤面の操作と食い違う）
    into: crate::iac::author::Into<'_>,
    // 人が決めた名前。空なら自動採番
    name: &iac_core::ChosenName,
) {
    // 幾何の門は「置く前」に通す（docs/36 §5.1・番人5）。帯の窓は VPC 内のどの Subnet でも選べるので、
    // その外接矩形が帯まで一気に伸びうる。断ったら何も起きない（`prepare` は副作用が無い）。
    // この門は Command に入れない——`BoardProjection`（画面の射影）を読むので、入れると設計の
    // Command が画面の状態を読む形になる
    if let Some(why) = placing_clash(city, proj, iac, &service, cell, into, name) {
        notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            why,
        );
        return;
    }
    // 設計を書くのは Command だけ（docs/59 §18.5）
    match crate::play::project::apply_place(
        city,
        iac,
        crate::play::project::Placing {
            service,
            cell,
            region,
            into,
            name,
        },
    ) {
        Ok(()) => {
            // 前回の理由を残さない——消さないと、置けた後も古い赤字が出続ける
            notices.clear(crate::play::diagnostics::notice::Topic::Board);
        }
        // 置けなかったことを黙らせない（ログだけだと押しても何も起きないように見える）。
        // 型のまま受けて、ここで文言にする——`String` へ潰すと、呼び手が理由で分岐できなくなる
        Err(e) => {
            warn!("建物を置けなかった（{e}）");
            notices.post(
                crate::play::diagnostics::notice::Topic::Board,
                crate::play::diagnostics::notice::NoticeStyle::Failure,
                e.to_string(),
            );
        }
    }
}

/// サンドボックスで選択中の配置リージョン（ミッションでは None＝既定リージョン）。
pub(crate) fn sandbox_region(
    source: &PlaySource,
    sandbox: &crate::play::SandboxSetup,
) -> Option<String> {
    source.is_sandbox().then(|| sandbox.place_region.clone())
}

pub(crate) fn cursor_world(
    windows: &Query<&Window>,
    camera: &Query<(&Camera, &GlobalTransform)>,
) -> Option<Vec2> {
    let window = windows.single().ok()?;
    let cursor = window.cursor_position()?;
    let (camera, cam_transform) = camera.single().ok()?;
    camera.viewport_to_world_2d(cam_transform, cursor).ok()
}

/// 名前の窓の答えを受けて、置く（[`name_window`]）。
///
/// 配置の判断はここ1本——クリック側は窓を開くだけで、`decide_into` を呼ぶのもここだけ。
/// 正本を作るのは [`author_place`] の1本のまま。
/// 重複はその場で言う（2026-08-19 利用者指定）——窓を閉じてから断ると、打った字が消えて最初からになる。
#[allow(clippy::too_many_arguments)]
pub(crate) fn answer_name_place(
    mut contexts: bevy_egui::EguiContexts,
    // 設計は束で受ける（docs/59 §18.9）
    mut write: crate::play::project::ProjectWrite,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut authoring: Authoring,
    mut sim: Option<ResMut<SimRes>>,
) -> Result {
    use crate::play::placement::name_window::Answer;

    let ctx = contexts.ctx_mut()?;
    // 欄ごとに借りを割る（§18.9）
    let crate::play::project::ProjectWrite { city, iac, .. } = &mut write;
    let Some(city) = city.as_mut() else {
        return Ok(());
    };
    if !authoring
        .dialog
        .is_open(crate::dialogs::FrontWindow::NameForPlacement)
    {
        return Ok(());
    }
    let mut answer = Answer::Waiting;
    bevy_egui::egui::Window::new("名前を決める")
        .collapsible(false)
        .resizable(false)
        .anchor(
            bevy_egui::egui::Align2::CENTER_CENTER,
            bevy_egui::egui::vec2(0.0, 0.0),
        )
        .title_bar(false)
        .show(ctx, |ui| {
            answer = crate::play::placement::name_window::ui(ui, &mut authoring.pending_name);
        });
    let name = match answer {
        Answer::Waiting => return Ok(()),
        Answer::Cancel => {
            // 取消では何も書かない・置かない（`place_into_window` と同じ規律）
            crate::play::placement::name_window::close(
                &mut authoring.dialog,
                &mut authoring.pending_name,
            );
            return Ok(());
        }
        Answer::Named(name) => name,
    };
    let Some(p) = authoring.pending_name.0.as_ref() else {
        return Ok(());
    };
    let (service, cell, region) = (p.service.clone(), p.cell, p.region.clone());
    // 重複はここで分かる（正本を持っているのはこちら）。窓を閉じずに理由だけ載せる
    if let Some(chosen) = &name.0
        && iac.resources().contains(chosen)
    {
        if let Some(p) = authoring.pending_name.0.as_mut() {
            p.problem = Some(iac_core::NameProblem::AlreadyTaken);
        }
        return Ok(());
    }
    // 訊いている間に他の建物が来ていれば置かない（`apply_placement_answer` と同じ規律）
    if proj.node_at(city, cell).is_some() {
        authoring.notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            "そのマスには別の建物が来ました",
        );
        crate::play::placement::name_window::close(
            &mut authoring.dialog,
            &mut authoring.pending_name,
        );
        return Ok(());
    }
    crate::play::placement::name_window::close(&mut authoring.dialog, &mut authoring.pending_name);

    // 入り先を決め、要るなら Subnet の窓を開く
    let into = decide_into(
        city,
        &proj,
        &*iac,
        AskingWindow {
            dialog: &mut authoring.dialog,
            pending: &mut authoring.pending_window,
            picked: &mut authoring.picked_subnets.0,
        },
        &service,
        cell,
        region.clone(),
        // 決まった名前を持ち回す（Subnet の窓の後で使う）
        name.clone(),
    );
    let Some(into) = into else {
        // Subnet の窓の答えを待つ——盤面も正本も触らない
        return Ok(());
    };
    let notices = &mut *authoring.notices;
    author_place(
        &mut *city,
        &proj,
        iac,
        notices,
        service,
        cell,
        region,
        into.as_ref()
            .map(crate::iac::author::Into::Subnet)
            .unwrap_or(crate::iac::author::Into::Nowhere),
        &name,
    );
    sync_sim_graph(city, sim.as_deref_mut());
    Ok(())
}

/// Subnet を選ぶ窓の答えを受ける、ただ1本の系統（2026-08-28 利用者指定・docs/59 §18.14）。
///
/// 持ち主は [`crate::play::placement::place_into_window::PendingSubnetWindow`] の1つで、読み手も
/// この1本。共有するのは窓と配送だけで、書き込みは腕ごとに別:
///
/// | 腕 | 書き込み |
/// |---|---|
/// | `Place` | `author_place`——`Properties` を作る |
/// | `Move` | `apply_multi_subnet_move`——既存の入れ子へ `Subnets` だけ差し替える |
///
/// egui のパスで描く。`ui::hud` から呼ばないのは、答えの適用に配置と同じ引数一式（盤面・
/// カタログ・リージョン）が要り、持ち込むと正本を作る操作が2か所に散るため。
#[allow(clippy::too_many_arguments)]
pub(crate) fn answer_subnet_window(
    mut contexts: bevy_egui::EguiContexts,
    // 設計は束で受ける（docs/59 §18.9）
    mut write: crate::play::project::ProjectWrite,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut authoring: Authoring,
    mut sim: Option<ResMut<SimRes>>,
) -> Result {
    use crate::play::placement::place_into_window::{Answer, PendingSubnetWindow, cancel, window};

    // 持ち主が居なければ窓も無い（型がそう言っている）
    if authoring.pending_window.is_closed() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    // 欄ごとに借りを割る（§18.9）
    let crate::play::project::ProjectWrite { city, iac, .. } = &mut write;
    let Some(city) = city.as_mut() else {
        return Ok(());
    };
    let Some(choice) = authoring.pending_window.choice() else {
        return Ok(());
    };
    let answer = window(
        ctx,
        &authoring.dialog,
        choice,
        &mut authoring.picked_subnets.0,
    );
    if matches!(answer, Answer::Waiting) {
        return Ok(());
    }
    // 答えが出たら窓を閉じ、いまの持ち主だけを降ろす（取消でも同じ）
    let owner = cancel(&mut authoring.dialog, &mut authoring.pending_window);
    // 選び途中は毎回捨てる——次に開いた窓へ前の選択が残らない
    authoring.picked_subnets.0.clear();
    // ここから先は腕ごとに別の入口。共有するのは上の窓まで
    match owner {
        PendingSubnetWindow::Place(p) => apply_placement_answer(
            p,
            answer,
            city,
            &proj,
            iac,
            &mut authoring.notices,
            sim.as_deref_mut(),
        ),
        PendingSubnetWindow::Move(p) => {
            apply_move_answer(p, answer, city, iac, &mut authoring.notices)
        }
        // 答えが出た以上、持ち主は居る（上で確かめた）
        PendingSubnetWindow::Closed => {}
    }
    Ok(())
}

/// 新しく置く答えを、盤面と正本へ（docs/36 §3.1）。移動と書き込みを共有しない（利用者指定）
/// ——こちらは `Properties` を作る。
#[allow(clippy::too_many_arguments)] // 荷物・答え・盤面・見せ方・正本・報せ・シム
fn apply_placement_answer(
    p: crate::play::placement::place_into_window::PendingPlacement,
    answer: crate::play::placement::place_into_window::Answer,
    city: &mut CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &mut crate::play::design::document::IaCState,
    notices: &mut crate::play::diagnostics::notice::Notices,
    sim: Option<&mut SimRes>,
) {
    use crate::play::placement::place_into_window::Answer;

    let chosen = match answer {
        Answer::Into(id) => Chosen::Subnet(id),
        // 選んだのだから契約に反しない——置くが何も書かない
        Answer::Nowhere => Chosen::Nowhere,
        Answer::NewGroup(subnets) => Chosen::NewGroup(subnets),
        Answer::ExistingGroup(g) => Chosen::ExistingGroup(g),
        Answer::Nested {
            subnets,
            security_groups,
        } => Chosen::Nested {
            subnets,
            security_groups,
        },
        // 取消では何も書かない・置かない（docs/36 §3.1）
        Answer::Cancel | Answer::Waiting => return,
    };
    // 押した時点でもう一度確かめる（`subnet_move_window` と同じ規律）——訊いている間に他の建物が
    // 来ていれば、重ねて置かない
    if proj.node_at(city, p.cell).is_some() {
        notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            "そのマスには別の建物が来ました",
        );
        return;
    }
    // 名前はもう決まっている（`p.name`）。Subnet の窓は名前の後に出るので、ここで訊き直さない
    let name = p.name.clone();
    author_place(
        city,
        proj,
        iac,
        notices,
        p.service,
        p.cell,
        p.region,
        chosen.as_into(),
        &name,
    );
    sync_sim_graph(city, sim);
}

/// 掴んで移した先の答えを、正本と座標へ（docs/62）。
///
/// 書き込みは新規配置と共有しない（利用者指定）——新規は `Into::Nested` で `Properties` を作るが、
/// 移動は既存の入れ子へ `Subnets` だけ差し替える（共有すると `AssignPublicIp` や既存 SG が消える）。
fn apply_move_answer(
    p: crate::play::placement::place_into_window::MovingInto,
    answer: crate::play::placement::place_into_window::Answer,
    city: &mut CityGraph,
    iac: &mut crate::play::design::document::IaCState,
    notices: &mut crate::play::diagnostics::notice::Notices,
) {
    use crate::play::placement::place_into_window::Answer;
    use crate::play::project::SecurityGroupUpdate;

    let (subnets, security_groups) = match answer {
        Answer::Nested {
            subnets,
            security_groups,
        } => (subnets, security_groups),
        // 取消・その他は盤面も正本も変えない
        _ => return,
    };
    // 窓の答えは、跨いでいなくてもそのまま当てる（`Preserve` を渡すと、窓で選び直した SG が確定時に
    // 無視される）。`open_move_into` がいまの SG を選択済みにするので、触らずに確定すれば同じ値が
    // 書かれる。`crossing` は窓を開くときの判断（既存 SG を選択済みにするか）にだけ使う
    let update = SecurityGroupUpdate::Replace(&security_groups);
    if let Err(e) = crate::play::project::apply_multi_subnet_move(
        city,
        iac,
        &p.logical_id,
        p.node,
        p.cell,
        &subnets,
        update,
    ) {
        // 断られたことを黙らせない（盤面は無傷なので遊びは続く）
        notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            e.to_string(),
        );
    }
}

/// 窓の答えを持ち歩く形（docs/52 §3.2）。`author::Into` は借りを持つので、答えを覚えておくには
/// 持ち主が要る。
enum Chosen {
    Nowhere,
    Subnet(iac_core::cfn::LogicalId),
    NewGroup(Vec<iac_core::cfn::LogicalId>),
    ExistingGroup(iac_core::cfn::LogicalId),
    /// 入れ子へ直接書く（Lambda・docs/53）
    Nested {
        subnets: Vec<iac_core::cfn::LogicalId>,
        security_groups: Vec<iac_core::cfn::LogicalId>,
    },
}

impl Chosen {
    fn as_into(&self) -> crate::iac::author::Into<'_> {
        match self {
            Chosen::Nowhere => crate::iac::author::Into::Nowhere,
            Chosen::Subnet(id) => crate::iac::author::Into::Subnet(id),
            Chosen::NewGroup(subnets) => crate::iac::author::Into::Group {
                existing: None,
                subnets,
            },
            Chosen::ExistingGroup(g) => crate::iac::author::Into::Group {
                existing: Some(g),
                subnets: &[],
            },
            Chosen::Nested {
                subnets,
                security_groups,
            } => crate::iac::author::Into::Nested {
                subnets,
                security_groups,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::design::city;

    /// この系統の引数が互いに衝突しないこと（B0002・docs/59 §18.9）。
    ///
    /// `cargo check` は通るのに起動した瞬間に落ちる種類の穴——同じリソースを可変で2度取ると、Bevy が
    /// `Schedule::initialize` で断る。世界へ組み込むだけで走らせない（衝突は初期化の時点で分かる）。
    ///
    /// `tests/system_params.rs` ではなくここに置くのは、`answer_name_place` / `answer_subnet_window` が
    /// `pub(crate)` で、番人のために可視性を広げるほうが悪いから。あちらに足すときは、ここの分を見てから。
    #[test]
    fn the_placement_systems_do_not_conflict() {
        let mut world = bevy::prelude::World::new();
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems((
            drag_and_select,
            place_or_remove,
            answer_name_place,
            // 配置と移動の答えを受ける1本——`ProjectWrite` と `Authoring` を両方取るので、引数を足した瞬間に衝突しうる
            answer_subnet_window,
            select_during_run,
            update_ghost,
            forecast_drop,
        ));
        schedule
            .initialize(&mut world)
            .expect("⚠️ **配置系のシステムの引数が衝突している**（B0002）");
    }

    /// 置けなかった理由が画面へ届き、次に置けたら消えること。
    ///
    /// ログだけだと押しても何も起きないように見え、消し忘れると置けた後も古い赤字が出続ける
    /// ——どちらも「黙って嘘をつく」形。
    #[test]
    fn a_failed_placement_is_reported_and_cleared_by_the_next_success() {
        let mut city = CityGraph::default();
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let mut iac = crate::play::design::document::IaCState::default();
        // 報せは `Notices` の1本へ（docs/24 §4）
        let mut notices = crate::play::diagnostics::notice::Notices::default();

        // 主リソースの決まっていないサービスは置けない
        author_place(
            &mut city,
            &proj,
            &mut iac,
            &mut notices,
            ServiceRef::new("nosuchservice", "x"),
            (1, 1),
            None,
            // 選ばない経路——正本には何も書かれないはず
            crate::iac::author::Into::Nowhere,
            &Default::default(),
        );
        let why = notices
            .get(crate::play::diagnostics::notice::Topic::Board)
            .map(|n| n.text.clone())
            .expect("置けなかったのに理由が画面へ出ていない");
        assert!(
            why.contains("nosuchservice"),
            "理由にサービス名が入っていない: {why}"
        );
        assert!(city.graph.nodes().is_empty(), "失敗したのに建物が残った");

        // 置けたら消える
        author_place(
            &mut city,
            &proj,
            &mut iac,
            &mut notices,
            ServiceRef::new("lambda", "mem-128"),
            (2, 2),
            None,
            crate::iac::author::Into::Nowhere,
            &Default::default(),
        );
        assert!(
            notices
                .get(crate::play::diagnostics::notice::Topic::Board)
                .is_none(),
            "置けたのに前回の理由が残っている（古い赤字が出続ける）"
        );
        assert_eq!(city.graph.nodes().len(), 1, "置けていない");
    }

    /// (3, 4) に置いた EC2 を `at` で離したときの答え。`others` には別の建物が居る
    fn carried_to(at: Option<(i32, i32)>, others: &[(i32, i32)]) -> Verdict {
        let mut city = CityGraph::default();
        let id = city.place(ServiceRef::new("ec2", "t3.micro"), (3, 4));
        for cell in others {
            city.place(ServiceRef::new("ec2", "t3.micro"), *cell);
        }
        let info = DragInfo {
            dragging: true,
            hover: at,
            ..DragInfo::building(id, (3, 4), Vec2::ZERO, Vec2::ZERO)
        };
        judge_move(&city, &Default::default(), &Default::default(), &info).verdict
    }

    const GOES: Verdict = Verdict::Allowed { note: None };

    /// `GLOBAL` 帯へ引きずり落とせない——置く経路だけ `is_buildable` で塞ぐと、帯へ落としたとき
    /// `pos` が `GLOBAL_ROW` になり、そのまま保存される。
    #[test]
    fn a_building_cannot_be_dragged_onto_the_global_strip() {
        let strip = (7, crate::play::rendering::board_view::GLOBAL_ROW);
        assert_eq!(
            carried_to(Some(strip), &[]),
            Verdict::Refused(NOT_ON_THE_STRIP.into()),
            "帯へ落ちている（盤面の外の座標が保存される）"
        );
    }

    /// 空きマスへは落とせる——塞ぎすぎて動かせなくなっていないこと。
    #[test]
    fn a_building_still_moves_to_an_empty_cell() {
        assert_eq!(carried_to(Some((5, 5)), &[]), GOES);
        // 盤面の外は、理由を言って元へ戻る（カーソルが盤面を外れた）
        assert_eq!(
            carried_to(None, &[]),
            Verdict::Refused(OFF_THE_BOARD.into())
        );
    }

    /// 建物の居るマスへは落とせない（元のマスは自分なので落とせる）。
    #[test]
    fn a_building_does_not_land_on_another_building() {
        assert_eq!(
            carried_to(Some((5, 5)), &[(5, 5)]),
            Verdict::Refused(TAKEN.into()),
            "他の建物の上に重なっている"
        );
        assert_eq!(
            carried_to(Some((3, 4)), &[(5, 5)]),
            Verdict::Home,
            "自分の居るマスへ戻せない"
        );
    }

    /// 置く判定と動かす判定が同じマスを許す——片方だけ直すと「クリックでは置けないのにドラッグでは
    /// 置ける」に戻るので、両者が一致することを番人にする。
    #[test]
    fn what_you_can_drop_onto_is_what_you_can_build_on() {
        for y in [
            crate::play::rendering::board_view::GLOBAL_ROW,
            0,
            3,
            city::GRID_H - 1,
        ] {
            for x in [0, 5, city::GRID_W - 1] {
                let cell = (x, y);
                let can_build = crate::play::design::city::is_buildable(cell);
                let can_drop = carried_to(Some(cell), &[]) == GOES;
                assert_eq!(
                    can_build, can_drop,
                    "{cell:?} で「置ける」と「落とせる」が食い違う"
                );
            }
        }
    }

    // =========================================================================
    // 番人5: どの経路でも囲いの読み違えを増やさない（docs/36 §5.1）
    // =========================================================================
    //
    // 本番と同じ順序で通す——`author_place` を直に呼び、入り先の決め方だけ3経路ぶん変える
    // （Subnet 内 / 帯で選ぶ / VPC の外）。本番と違う順序を試すと空振りする。

    /// VPC 2つ・それぞれに中身のある Subnet を取り込んだ状態を作る。
    fn two_vpcs_board() -> (CityGraph, crate::play::design::document::IaCState) {
        let json = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fixtures/two-vpcs-demo.json"
        ))
        .expect("フィクスチャが読めない");
        let built = crate::iac::import_pipeline::import_template(
            &json,
            &sim_core::Catalog::slice_default(),
            crate::iac::build::Layout {
                width: city::GRID_W,
                height: city::GRID_H,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &crate::sim_overrides::SimOverrides::default(),
        )
        .expect("取り込めない");
        let mut city = CityGraph::default();
        let _ = city.apply_board(built.board.clone());
        let iac = crate::play::design::document::IaCState {
            document: Some(built.document),
            bindings: built.board.bindings,
            ..Default::default()
        };
        (city, iac)
    }

    /// 拒否したときは何一つ動かない（正本・盤面・対応表・採番）。
    fn assert_untouched(
        before: &(usize, usize, usize),
        city: &CityGraph,
        iac: &crate::play::design::document::IaCState,
        what: &str,
    ) {
        let now = (
            city.graph.nodes().len(),
            iac.resources().iter().count(),
            iac.bindings.nodes().count(),
        );
        assert_eq!(now, *before, "{what}: 断ったのに何かが動いた");
    }

    fn snapshot(
        city: &CityGraph,
        iac: &crate::play::design::document::IaCState,
    ) -> (usize, usize, usize) {
        (
            city.graph.nodes().len(),
            iac.resources().iter().count(),
            iac.bindings.nodes().count(),
        )
    }

    /// 帯から遠い Subnet を選ぶと、その枠が帯まで伸びる（いちばん広い穴）。
    /// 断ったら `next_serial` も進まない——`prepare` は副作用が無い。
    #[test]
    fn placing_never_increases_frame_clashes_on_any_path() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let proj0 = crate::play::rendering::board_view::BoardProjection::default();
        use crate::play::rendering::enclosures::{DropTarget, current, drop_target};

        let (city0, iac0) = two_vpcs_board();
        let occ_of = |c: &CityGraph| -> std::collections::BTreeSet<(i32, i32)> {
            c.graph
                .nodes()
                .iter()
                .filter(|n| proj.is_shown(n.id))
                .filter_map(|n| proj.display_pos(c, n.id))
                .collect()
        };
        let count = |c: &CityGraph, st: &crate::play::design::document::IaCState| {
            crate::play::rendering::enclosures::clash_count(st.resources(), &occ_of(c), |id| {
                let node = st.bindings.owner_of(id)?;
                proj.is_shown(node).then(|| proj.display_pos(c, node))?
            })
        };
        let was = count(&city0, &iac0);
        let subnets: Vec<iac_core::cfn::LogicalId> = iac0
            .resources()
            .iter()
            .filter(|(_, r)| r.cfn_type == "AWS::EC2::Subnet")
            .map(|(i, _)| i.clone())
            .collect();
        assert!(subnets.len() >= 2, "フィクスチャに Subnet が2つ無い");

        let mut refused = 0usize;
        let mut placed = 0usize;
        // 盤面の全マス × 全 Subnet を、本番と同じ入口で試す
        for x in 0..city::GRID_W {
            for y in 0..city::GRID_H {
                let cell = (x, y);
                if !city::is_buildable(cell) {
                    continue;
                }
                if proj0.node_at(&city0, cell).is_some() {
                    continue;
                }
                let (mut city, mut iac) = two_vpcs_board();
                // 入り先は本番と同じ1本で決める
                let shown = current(&city, &proj, &iac);
                let enclosures = iac_core::enclosure::enclosures_of(iac.resources());
                let target = drop_target(&shown, &enclosures, cell);
                // 帯ならいちばん遠い Subnet を選ぶ（窓の答えの最悪ケース）
                let into = match &target {
                    DropTarget::Subnet(id) => Some(id.clone()),
                    DropTarget::Band { subnets: s, .. } => s.last().cloned(),
                    DropTarget::Outside => None,
                };
                let before = snapshot(&city, &iac);
                // 採番も進まないこと——`next_serial` は前へしか進まないので、断ったときに1つ食われると論理IDに穴が空く
                let serial_before = iac.allocator.clone();
                let mut notices = crate::play::diagnostics::notice::Notices::default();
                author_place(
                    &mut city,
                    &proj,
                    &mut iac,
                    &mut notices,
                    ServiceRef::new("ec2", "t3.micro"),
                    cell,
                    None,
                    into.as_ref()
                        .map(crate::iac::author::Into::Subnet)
                        .unwrap_or(crate::iac::author::Into::Nowhere),
                    &Default::default(),
                );
                let after = snapshot(&city, &iac);
                if after == before {
                    refused += 1;
                    assert_untouched(&before, &city, &iac, "拒否");
                    assert_eq!(
                        iac.allocator, serial_before,
                        "⚠️ {cell:?}: 断ったのに採番だけ進んだ（論理IDに穴が空く）"
                    );
                    // 理由が画面へ出ていること——黙って何も起きないにしない
                    assert!(
                        notices
                            .get(crate::play::diagnostics::notice::Topic::Board)
                            .is_some(),
                        "⚠️ {cell:?}: 断ったのに理由が出ていない"
                    );
                    continue;
                }
                placed += 1;
                // 置けたなら、枠の重なりが増えていないこと
                let now = count(&city, &iac);
                assert!(
                    now <= was,
                    "⚠️ {cell:?} へ {into:?} として置いたら枠の重なりが増えた（{was} → {now}）"
                );
            }
        }
        // 全部断る形になっていないこと——門が強すぎると遊べない
        assert!(placed > 0, "1マスも置けない（門が強すぎる）");
        // 1つも断らないなら門が効いていない疑いがあるので、数を残す（記録だけ）
        println!("置けた {placed} マス / 断った {refused} マス");
    }

    /// 断られるマスと文言を並べて見る（実機確認の下調べ）。番人ではなく、落ちる条件を持たない測定。
    /// `cargo test -p game_app --lib print_where_placing_is_refused -- --ignored --nocapture`
    ///
    /// サンドボックスの種まきでは0マス（枠が疎なので門に当たらない）。実機で拒否を見るにはフィクスチャが要る。
    #[test]
    #[ignore = "測定用（--ignored --nocapture で読む）"]
    fn print_where_placing_is_refused() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let proj0 = crate::play::rendering::board_view::BoardProjection::default();
        use crate::play::rendering::enclosures::{DropTarget, current, drop_target};

        type Board = (CityGraph, crate::play::design::document::IaCState);
        let seeded = || -> Board {
            (
                CityGraph::default(),
                crate::play::design::document::IaCState {
                    document: Some(crate::iac::author::sandbox_network()),
                    ..Default::default()
                },
            )
        };
        let demo = || -> Board { two_vpcs_board() };
        for (name, make) in [
            ("サンドボックス種まき", &seeded as &dyn Fn() -> Board),
            ("two-vpcs-demo", &demo as &dyn Fn() -> Board),
        ] {
            let (city0, _) = make();
            let mut refused: std::collections::BTreeMap<String, Vec<(i32, i32)>> =
                Default::default();
            for x in 0..city::GRID_W {
                for y in 0..city::GRID_H {
                    let cell = (x, y);
                    if !city::is_buildable(cell) || proj0.node_at(&city0, cell).is_some() {
                        continue;
                    }
                    let (mut city, mut iac) = make();
                    let shown = current(&city, &proj, &iac);
                    let enclosures = iac_core::enclosure::enclosures_of(iac.resources());
                    let into = match drop_target(&shown, &enclosures, cell) {
                        DropTarget::Subnet(id) => Some(id),
                        // 帯は最悪ケース（いちばん遠い Subnet を選ぶ）
                        DropTarget::Band { subnets: s, .. } => s.last().cloned(),
                        DropTarget::Outside => None,
                    };
                    let mut notices = crate::play::diagnostics::notice::Notices::default();
                    let before = city.graph.nodes().len();
                    author_place(
                        &mut city,
                        &proj,
                        &mut iac,
                        &mut notices,
                        ServiceRef::new("ec2", "t3.micro"),
                        cell,
                        None,
                        into.as_ref()
                            .map(crate::iac::author::Into::Subnet)
                            .unwrap_or(crate::iac::author::Into::Nowhere),
                        &Default::default(),
                    );
                    if city.graph.nodes().len() == before
                        && let Some(n) = notices.get(crate::play::diagnostics::notice::Topic::Board)
                    {
                        refused.entry(n.text.clone()).or_default().push(cell);
                    }
                }
            }
            let total: usize = refused.values().map(Vec::len).sum();
            println!("\n===== {name}: 断られた {total} マス =====");
            for (msg, cells) in &refused {
                println!("  「{msg}」\n     マス: {cells:?}");
            }
        }
    }
}

/// 窓を1フレーム走らせて確かめる（2026-08-28 利用者指定）。
///
/// 配置と移動が同じ窓を読んでいた回帰（「名前を決めた直後に建物が消えた」）は、字面の番人も
/// 自動テストも通ったまま起動して初めて出た——2つの系統が同じフレームで同じ窓を読む状況は、
/// 走らせないと生まれない。そこで `World` と `Schedule` を実際に回し、egui のパスも本物を使う
/// （`begin_pass` / `end_pass` と、`PointerButton` の押下・解放）。窓が本当に描かれたことを毎回
/// 字で確かめる（描けていなければ「何も起きない」だけの空振りになる）。
///
/// `tests/` ではなくここに置く（`mod tests` と同じ理由——`answer_subnet_window` が `pub(crate)`）。
#[cfg(test)]
mod subnet_window_runtime {
    use super::*;
    use crate::play::design::city;
    use crate::play::placement::place_into_window::{
        MovingInto, PendingPlacement, PendingSubnetWindow,
    };
    use crate::play::rendering::buildings;
    use bevy_egui::egui;
    use bevy_egui::{EguiContext, PrimaryEguiContext};

    fn id(s: &str) -> iac_core::cfn::LogicalId {
        iac_core::cfn::LogicalId::parse(s).unwrap()
    }

    const SCREEN: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(1280.0, 720.0),
    };

    /// 窓を答える系統だけを載せた世界。egui の文脈も本物を作る。
    fn a_world() -> (World, bevy::ecs::schedule::Schedule, egui::Context) {
        let mut world = World::new();
        // system の失敗を黙らせない——既定のエラー処理では `contexts.ctx_mut()?` が失敗しても warn が
        // 出るだけで、試験からは「何も描かれなかった」としか見えない
        world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::panic,
        ));
        world.insert_resource(bevy_egui::EguiUserTextures::default());
        world.insert_resource(CityGraph::default());
        world.insert_resource(crate::play::design::document::IaCState::default());
        world.insert_resource(crate::sim_overrides::SimOverrides::default());
        world.insert_resource(CatalogRes(sim_core::Catalog::slice_default()));
        world.insert_resource(crate::play::rendering::board_view::BoardProjection::default());
        world.insert_resource(crate::play::diagnostics::notice::Notices::default());
        world.insert_resource(crate::play::ui::windows::confirm::PendingRemove::default());
        world.insert_resource(PickedSubnets::default());
        world.insert_resource(crate::dialogs::FrontDialog::default());
        world.insert_resource(crate::play::placement::name_window::PendingName::default());
        world.insert_resource(PendingSubnetWindow::default());
        // Sandbox でないと正本を作らない（docs/20 §1.8）
        world.insert_resource(PlaySource::Sandbox);
        let entity = world
            .spawn((EguiContext::default(), PrimaryEguiContext))
            .id();
        let ctx = world
            .entity_mut(entity)
            .get_mut::<EguiContext>()
            .expect("egui の文脈")
            .get_mut()
            .clone();
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(answer_subnet_window);
        (world, schedule, ctx)
    }

    /// 1フレームぶん描く（要求があれば同じフレームで描き直す）。
    ///
    /// egui は1フレームに2度描くことがある——`request_discard` を出したパスは捨てられるので、本体
    /// （`Context::run_dyn`）と同じ形で回す。入力は `take()` で1度目にだけ渡す（同じクリックを二重に打たない）。
    fn passes(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut draw: impl FnMut(),
    ) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut last = None;
        // 上限を切る——収束しない書き方をしたときに固まらせない
        for _ in 0..4 {
            ctx.begin_pass(input.take());
            draw();
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            let again = out.platform_output.requested_discard();
            last = Some(out);
            if !again {
                break;
            }
        }
        last.expect("1回は回る")
    }

    /// 窓の大きさを決めさせる最初の1フレーム。
    ///
    /// 中央寄せの `Modal` は、置く場所を決めるのに自分の大きさが要る。egui は初回、
    /// `sizing_pass().invisible()` で組み立てて何も塗らず `request_repaint()` だけを出す
    /// （`egui::Area::show`）。これは「パス」ではなく「フレーム」なので `request_discard` の輪では拾えず、
    /// 背景だけの空の窓が返る。1フレーム捨ててから見る（実機でも窓は次のフレームから見えている）。
    fn settle(
        world: &mut World,
        schedule: &mut bevy::ecs::schedule::Schedule,
        ctx: &egui::Context,
    ) {
        frame(world, schedule, ctx, Vec::new());
    }

    /// 1フレーム進める。入力は呼び手が決める（押下・解放を分ける）。
    fn frame(
        world: &mut World,
        schedule: &mut bevy::ecs::schedule::Schedule,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        passes(ctx, events, || schedule.run(world))
    }

    /// その字が画面に出た場所（出ていなければ `None`）。入れ子で積まれるので `Shape::Vec` の中も見る。
    fn where_is(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text.contains(label) => {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|c| find(&c.shape, label))
    }

    /// 描かれた字を全部集める——落ちたときに「何が出ていたか」を言う。
    fn texts(out: &egui::FullOutput) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, &mut found);
        }
        found
    }

    /// 窓が描かれたことを確かめてから、押す場所を返す。
    fn must_show(out: &egui::FullOutput, label: &str) -> egui::Pos2 {
        where_is(out, label).unwrap_or_else(|| {
            panic!(
                "⚠️ **窓に「{label}」が出ていない**——この試験は何も見ていない\n\
                 図形 {} 個 / 出ていた字 {:?}",
                out.shapes.len(),
                texts(out)
            )
        })
    }

    /// Bevy を通さずに窓だけを描く（切り分けの錨）。これが落ちたら egui の使い方の問題、
    /// これが通って結合試験だけ落ちたら system の結線の問題。
    #[test]
    fn the_window_itself_draws_when_the_dialog_is_open() {
        use crate::play::placement::place_into_window::{Answer, Choice, Picks, window};

        let ctx = egui::Context::default();
        let mut dialog = crate::dialogs::FrontDialog::default();
        dialog.open(crate::dialogs::FrontWindow::ChooseSubnetForPlacement);
        let mut picked = Picks::default();
        let vpc = id("Vpc");
        let mut answer = Answer::Waiting;
        let mut draw = || {
            passes(&ctx, Vec::new(), || {
                answer = window(
                    &ctx,
                    &dialog,
                    Choice {
                        vpc: &vpc,
                        subnets: &[],
                        groups: &[],
                        security_groups: &[],
                        shape: None,
                        moving: false,
                    },
                    &mut picked,
                );
            })
        };
        // 1フレーム目は測るだけ（`settle` と同じ理由）
        draw();
        let out = draw();
        // `draw` はここが最後の出番なので、`answer` の借りはここで終わる
        assert_eq!(answer, Answer::Waiting, "⚠️ **押していないのに答えが出た**");
        must_show(&out, "配置をやめる");
    }

    fn press(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
        ]
    }

    fn release(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }]
    }

    fn open_for_placement(world: &mut World) {
        let mut pending = world.resource_mut::<PendingSubnetWindow>();
        *pending = PendingSubnetWindow::Place(PendingPlacement {
            service: ServiceRef::new("lambda", "mem-128"),
            cell: (2, 2),
            name: Default::default(),
            region: None,
            vpc: id("Vpc"),
            subnets: Vec::new(),
            groups: Vec::new(),
            security_groups: Vec::new(),
            shape: None,
        });
        world
            .resource_mut::<crate::dialogs::FrontDialog>()
            .open(crate::dialogs::FrontWindow::ChooseSubnetForPlacement);
    }

    fn open_for_move(world: &mut World) {
        let mut pending = world.resource_mut::<PendingSubnetWindow>();
        *pending = PendingSubnetWindow::Move(MovingInto {
            node: NodeId(1),
            logical_id: id("Task1"),
            cell: (3, 3),
            vpc: id("Vpc"),
            dropped: id("SubnetA"),
            subnets: Vec::new(),
            groups: Vec::new(),
            security_groups: Vec::new(),
            shape: None,
            crossing: false,
        });
        world
            .resource_mut::<crate::dialogs::FrontDialog>()
            .open(crate::dialogs::FrontWindow::ChooseSubnetForPlacement);
    }

    fn is_open(world: &World) -> bool {
        world
            .resource::<crate::dialogs::FrontDialog>()
            .is_open(crate::dialogs::FrontWindow::ChooseSubnetForPlacement)
    }

    /// 置く窓が、1フレーム回しただけで消えないこと。移動側の系統が、自分の荷物が空なのに同じ窓を読み、
    /// `Cancel` を受け取って閉じていた（名前を決めた直後に建物が消えた）。
    #[test]
    fn a_placement_window_survives_a_frame_of_the_answer_system() {
        let (mut world, mut schedule, ctx) = a_world();
        open_for_placement(&mut world);

        settle(&mut world, &mut schedule, &ctx);
        let out = frame(&mut world, &mut schedule, &ctx, Vec::new());

        // 空振りでないこと——窓が本当に描かれた
        must_show(&out, "配置をやめる");
        assert!(is_open(&world), "⚠️ **1フレームで窓が閉じた**");
        assert!(
            matches!(
                *world.resource::<PendingSubnetWindow>(),
                PendingSubnetWindow::Place(_)
            ),
            "⚠️ **置く荷物が降ろされた**——答えていないのに窓の持ち主が消えている"
        );
        assert!(
            world.resource::<CityGraph>().graph.nodes().is_empty(),
            "⚠️ **答える前に置かれた**"
        );
    }

    /// 掴んで移す窓も、同じように残ること（対称）。
    #[test]
    fn a_grabbed_move_window_survives_a_frame_of_the_answer_system() {
        let (mut world, mut schedule, ctx) = a_world();
        open_for_move(&mut world);

        settle(&mut world, &mut schedule, &ctx);
        let out = frame(&mut world, &mut schedule, &ctx, Vec::new());

        must_show(&out, "移動をやめる");
        // 移すときに「指定せず配置」は無い——押しても何も変わらない
        assert!(
            !texts(&out)
                .iter()
                .any(|t| t.contains("Subnet を指定せず配置")),
            "移す窓に、押しても効かないボタンが出ている"
        );
        assert!(is_open(&world), "⚠️ **1フレームで窓が閉じた**");
        assert!(
            matches!(
                *world.resource::<PendingSubnetWindow>(),
                PendingSubnetWindow::Move(_)
            ),
            "⚠️ **移す荷物が降ろされた**"
        );
    }

    /// 窓で決めたら、建物が盤面にも正本にも残ること（実機の症状そのもの）。
    ///
    /// 本物のボタンを押す（`Answer` を直に作らない）——窓・配送・書き込みの結線が1本でも切れていれば、ここで消える。
    #[test]
    fn confirming_a_placement_leaves_the_building_on_the_board_and_in_the_design() {
        let (mut world, mut schedule, ctx) = a_world();
        open_for_placement(&mut world);

        // ① 描く（押す場所を知るのに要る）——測りの1フレームを挟む
        settle(&mut world, &mut schedule, &ctx);
        let out = frame(&mut world, &mut schedule, &ctx, Vec::new());
        let at = must_show(&out, "Subnet を指定せず配置");
        // ② 押して、③ 離す（実機と同じ2フレーム）
        frame(&mut world, &mut schedule, &ctx, press(at));
        frame(&mut world, &mut schedule, &ctx, release(at));

        assert!(!is_open(&world), "⚠️ **決めたのに窓が残っている**");
        assert!(
            world.resource::<PendingSubnetWindow>().is_closed(),
            "⚠️ **荷物が降りていない**"
        );
        let city = world.resource::<CityGraph>();
        assert_eq!(
            city.graph.nodes().len(),
            1,
            "⚠️ **決めたのに建物が盤面に居ない**——実機で踏んだ「消える」形"
        );
        let iac = world.resource::<crate::play::design::document::IaCState>();
        assert_eq!(
            iac.resources().len(),
            1,
            "⚠️ **正本に書かれていない**: {:?}",
            iac.resources().ids()
        );
    }

    /// 同じ VPC でも、窓で選び直した Security Group が書かれること。
    ///
    /// 確定時に `SecurityGroupUpdate::Preserve` を渡すと、同じ VPC の中では選択が黙って捨てられる
    /// （画面が嘘をつく）。保持は「選択済み」で実現する——`open_move_into` がいまの SG を選択済みに
    /// するので、触らずに確定すれば同じ値が書かれる。
    #[test]
    fn a_security_group_chosen_in_the_window_is_written_even_inside_one_vpc() {
        use crate::play::placement::place_into_window::{Answer, MovingInto};

        let (mut world, _schedule, _ctx) = a_world();
        // 正本を組む——VPC・Subnet・SG 2つ・SG(A) を付けた Fargate
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::CfnTemplate);
        let mut props = iac_core::IaCProperties::new();
        props
            .insert(id("Vpc"), iac_core::IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        let with_vpc = |cfn: &str| {
            let mut r = iac_core::IaCResource::new(cfn);
            let mut bag = iac_core::cfn::PropertyBag::new();
            bag.insert(
                "VpcId".to_string(),
                iac_core::cfn::CfnValue::reference("Vpc").unwrap(),
            );
            r.properties = Some(bag);
            r
        };
        props
            .insert(id("Sub"), with_vpc("AWS::EC2::Subnet"))
            .unwrap();
        for sg in ["SgA", "SgB"] {
            props
                .insert(id(sg), with_vpc("AWS::EC2::SecurityGroup"))
                .unwrap();
        }
        // いまは SgA が付いている
        let mut awsvpc = iac_core::cfn::PropertyBag::new();
        awsvpc.insert(
            "Subnets".to_string(),
            iac_core::cfn::CfnValue::List(vec![iac_core::cfn::CfnValue::reference("Sub").unwrap()]),
        );
        awsvpc.insert(
            "SecurityGroups".to_string(),
            iac_core::cfn::CfnValue::List(vec![iac_core::cfn::CfnValue::reference("SgA").unwrap()]),
        );
        // 兄弟——消えてはいけない
        awsvpc.insert(
            "AssignPublicIp".to_string(),
            iac_core::cfn::CfnValue::Str("ENABLED".into()),
        );
        let mut net = iac_core::cfn::PropertyBag::new();
        net.insert(
            "AwsvpcConfiguration".to_string(),
            iac_core::cfn::CfnValue::Map(awsvpc),
        );
        let mut svc = iac_core::IaCResource::new("AWS::ECS::Service");
        let mut bag = iac_core::cfn::PropertyBag::new();
        bag.insert(
            "NetworkConfiguration".to_string(),
            iac_core::cfn::CfnValue::Map(net),
        );
        svc.properties = Some(bag);
        props.insert(id("Service1"), svc).unwrap();
        doc.resources = props;

        let node = {
            let mut city = world.resource_mut::<CityGraph>();
            let n = city
                .graph
                .add_node_in(ServiceRef::new("fargate", "cpu-256"), None);
            city.pos.insert(n, (3, 3));
            n
        };
        {
            let mut iac = world.resource_mut::<crate::play::design::document::IaCState>();
            iac.document = Some(doc);
            iac.bindings.bind(node, vec![id("Service1")]).unwrap();
        }

        // 同じ VPC の中の移動（`crossing: false`）で、SgB へ選び直した答え
        let moving = MovingInto {
            node,
            logical_id: id("Service1"),
            cell: (4, 4),
            vpc: id("Vpc"),
            dropped: id("Sub"),
            subnets: vec![id("Sub")],
            groups: Vec::new(),
            security_groups: vec![id("SgA"), id("SgB")],
            shape: None,
            crossing: false,
        };
        let answer = Answer::Nested {
            subnets: vec![id("Sub")],
            security_groups: vec![id("SgB")],
        };
        world.resource_scope(|world, mut city: Mut<CityGraph>| {
            world.resource_scope(
                |world, mut iac: Mut<crate::play::design::document::IaCState>| {
                    let mut notices =
                        world.resource_mut::<crate::play::diagnostics::notice::Notices>();
                    apply_move_answer(moving, answer, &mut city, &mut iac, &mut notices);
                },
            );
        });

        // 選び直した SG が書かれている
        let iac = world.resource::<crate::play::design::document::IaCState>();
        let res = iac.resources().get(&id("Service1")).expect("Service1");
        let bag = res.properties.as_ref().expect("Properties");
        let iac_core::cfn::CfnValue::Map(net) = bag
            .get("NetworkConfiguration")
            .expect("NetworkConfiguration")
        else {
            panic!("入れ子でない");
        };
        let iac_core::cfn::CfnValue::Map(awsvpc) =
            net.get("AwsvpcConfiguration").expect("AwsvpcConfiguration")
        else {
            panic!("入れ子でない");
        };
        let sgs = format!(
            "{:?}",
            awsvpc.get("SecurityGroups").expect("SecurityGroups")
        );
        assert!(
            sgs.contains("SgB"),
            "⚠️ **窓で選んだ SG が書かれていない**——同じ VPC だと捨てられている: {sgs}"
        );
        assert!(
            !sgs.contains("SgA"),
            "⚠️ **選び直したのに古い SG が残っている**: {sgs}"
        );
        // 兄弟は消えていない
        assert!(
            awsvpc.get("AssignPublicIp").is_some(),
            "⚠️ **`AssignPublicIp` が消えた**——移動が新規配置の書き込みを使っている"
        );
    }

    /// 窓が出ている間は、掴んでも盤面が動かないこと。
    ///
    /// 別の窓が開いている間もドラッグでき、`settle_subnet_move` が「窓を開けなかった」ときも `false`
    /// （確認は要らない）を返すと、呼び手が `apply_move` で座標だけ確定する——正本は変わらないのに
    /// 建物だけ動く。`drag_and_select` の入口で捨てるので、モーダルの背後で盤面を操作できる問題も塞がる。
    #[test]
    fn an_open_dialog_blocks_the_board_and_drops_the_grab() {
        let (mut world, _s, _c) = a_world();
        let node = {
            let mut city = world.resource_mut::<CityGraph>();
            let n = city
                .graph
                .add_node_in(ServiceRef::new("ec2", "t3.micro"), None);
            city.pos.insert(n, (3, 3));
            n
        };
        // 掴みかけの状態を作る
        world.insert_resource(DragState(Some(DragInfo {
            dragging: true,
            hover: Some((7, 7)),
            ..DragInfo::building(node, (3, 3), Vec2::ZERO, Vec2::ZERO)
        })));
        world.insert_resource(ButtonInput::<MouseButton>::default());
        world.insert_resource(SelectedNode::default());
        world.insert_resource(LinkDrag::default());
        world.insert_resource(crate::play::input::frame_grip::FrameGrip::default());
        world.insert_resource(SpriteAssets::default());
        world.insert_resource(
            crate::play::placement::subnet_move_window::PendingSubnetMove::default(),
        );
        // 窓が出ている
        world
            .resource_mut::<crate::dialogs::FrontDialog>()
            .open(crate::dialogs::FrontWindow::ConfirmRemove);

        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(drag_and_select);
        schedule.run(&mut world);

        // 座標が動いていない
        assert_eq!(
            world.resource::<CityGraph>().pos.get(&node),
            Some(&(3, 3)),
            "⚠️ **窓が出ているのに建物が動いた**——正本は変わらないのに座標だけ書かれる"
        );
        // 掴みかけも捨てている——窓を閉じた瞬間に飛ばない
        assert!(
            world.resource::<DragState>().0.is_none(),
            "⚠️ **掴んだままになっている**——窓を閉じた瞬間に建物が飛ぶ"
        );
    }

    /// 取消では、盤面も正本も動かないこと。
    ///
    /// 「もう一方の荷物を消さない」は型で保証される（持ち主は1つの enum なので、消せる相手が存在しない）。
    /// ここで見るのは「取消が書き込みへ落ちない」ほう。
    #[test]
    fn cancelling_touches_neither_the_board_nor_the_design() {
        let (mut world, mut schedule, ctx) = a_world();
        open_for_move(&mut world);

        settle(&mut world, &mut schedule, &ctx);
        let out = frame(&mut world, &mut schedule, &ctx, Vec::new());
        let at = must_show(&out, "移動をやめる");
        frame(&mut world, &mut schedule, &ctx, press(at));
        frame(&mut world, &mut schedule, &ctx, release(at));

        assert!(!is_open(&world), "⚠️ **取消したのに窓が残っている**");
        assert!(
            world.resource::<PendingSubnetWindow>().is_closed(),
            "⚠️ **取消したのに荷物が残っている**"
        );
        assert!(
            world.resource::<CityGraph>().graph.nodes().is_empty(),
            "⚠️ **取消で盤面が動いた**"
        );
        assert!(
            world
                .resource::<crate::play::design::document::IaCState>()
                .resources()
                .is_empty(),
            "⚠️ **取消で正本が動いた**"
        );
    }

    // --- 右クリックで外す（docs/71 R3-2） ---------------------------------------------

    /// 盤面を右クリックした建物を、本物の `place_or_remove` で外す。
    ///
    /// 正本を持つ建物（EC2 `Web1`）と、持たない建物（対応表の無い EC2）を置いた盤面。
    /// 試験からは同梱のサンドボックスが読めず、ミッション1で入る——置ける型は EC2 に揃える
    fn right_clicked(on_owned: bool) -> (World, NodeId) {
        let (mut world, _s, _c) = a_world();
        let catalog = sim_core::Catalog::slice_default();
        let out = crate::iac::import_pipeline::import_template(
            r#"{"Resources":{"Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}}}"#,
            &catalog,
            crate::iac::build::Layout {
                width: city::GRID_W,
                height: city::GRID_H,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");
        let (owned, bare) = {
            let mut city = world.resource_mut::<CityGraph>();
            let bindings = city.apply_board(out.board);
            let owned = bindings
                .owner_of(&iac_core::cfn::LogicalId::parse("Web1").unwrap())
                .expect("盤面に在る");
            let bare = city
                .graph
                .add_node_in(ServiceRef::new("ec2", "t3.micro"), None);
            // 画面（800×600）に映るマスに置く——遠いマスはカーソルが画面の外になる
            let (x, y) = city.pos[&owned];
            let beside = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]
                .into_iter()
                .find(|c| !city.pos.values().any(|p| p == c))
                .expect("隣が空いている");
            city.pos.insert(bare, beside);
            let mut iac = world.resource_mut::<crate::play::design::document::IaCState>();
            iac.document = Some(out.document);
            iac.bindings = bindings;
            (owned, bare)
        };
        let target = if on_owned { owned } else { bare };
        let cell = world.resource::<CityGraph>().pos[&target];
        point_at(&mut world, city::cell_to_world(cell));
        world.insert_resource(crate::content::MissionRes(crate::content::load_sandbox(
            &catalog,
        )));
        world.insert_resource(SpriteAssets::default());
        world.insert_resource(SelectedService::default());
        world.insert_resource(SelectedNode(Some(target)));
        world.insert_resource(LinkDrag::default());
        world.insert_resource(crate::play::SandboxSetup::default());
        world.insert_resource(crate::play::input::camera_pan::BoardClick::default());
        let mut buttons = ButtonInput::<MouseButton>::default();
        buttons.press(MouseButton::Right);
        world.insert_resource(buttons);
        let mut schedule = Schedule::default();
        schedule.add_systems(place_or_remove);
        schedule.run(&mut world);
        (world, target)
    }

    /// 正本を持つ建物は、右クリックでは消えず、確認の窓が開く
    #[test]
    fn a_right_click_asks_before_removing_a_building_with_a_resource() {
        let (world, node) = right_clicked(true);
        assert!(
            world.resource::<CityGraph>().graph.node(node).is_some(),
            "訊かずに消した"
        );
        assert!(
            world
                .resource::<crate::dialogs::FrontDialog>()
                .is_open(crate::dialogs::FrontWindow::ConfirmRemove),
            "確認の窓が開いていない"
        );
        assert_eq!(
            world
                .resource::<crate::play::ui::windows::confirm::PendingRemove>()
                .0
                .as_ref()
                .map(|p| p.node),
            Some(node),
            "訊いている建物が違う"
        );
    }

    /// 正本を持たない建物は、その場で外れ、手応えが残り、選択も外れる
    #[test]
    fn a_right_click_removes_a_building_without_a_resource_at_once() {
        let (world, node) = right_clicked(false);
        assert!(
            world.resource::<CityGraph>().graph.node(node).is_none(),
            "外れていない"
        );
        assert!(
            !world
                .resource::<crate::dialogs::FrontDialog>()
                .is_open(crate::dialogs::FrontWindow::ConfirmRemove),
            "訊かなくてよいのに訊いた"
        );
        assert!(
            world
                .resource::<crate::play::diagnostics::notice::Notices>()
                .get(crate::play::diagnostics::notice::Topic::Board)
                .is_some(),
            "手応えが無い"
        );
        assert_eq!(
            world.resource::<SelectedNode>().0,
            None,
            "外した建物を選んだまま"
        );
    }

    // --- ドラッグ中の表示（docs/71 R2-1） -------------------------------------------

    /// 画面とカメラを置き、カーソルをワールドの `at` に合わせる（800×600・等倍・カメラは原点）。
    fn point_at(world: &mut World, at: Vec2) {
        let mut window = Window::default();
        window.resolution = bevy::window::WindowResolution::new(800, 600);
        window.set_cursor_position(Some(Vec2::new(at.x + 400.0, 300.0 - at.y)));
        world.spawn(window);
        let mut camera = Camera::default();
        camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(800, 600),
            scale_factor: 1.0,
        });
        camera.computed.clip_from_view =
            bevy::math::proj::orthographic(-400.0, 400.0, -300.0, 300.0, -1000.0, 1000.0);
        world.spawn((camera, GlobalTransform::default()));
    }

    /// カーソルを `at` へ動かす
    fn move_pointer(world: &mut World, at: Vec2) {
        let mut q = world.query::<&mut Window>();
        let mut window = q.single_mut(world).expect("画面が1つ");
        window.set_cursor_position(Some(Vec2::new(at.x + 400.0, 300.0 - at.y)));
    }

    fn sprite_at(world: &mut World) -> Vec2 {
        let mut q = world.query::<(&buildings::NodeSprite, &Transform)>();
        q.single(world)
            .expect("建物の絵が1つ")
            .1
            .translation
            .truncate()
    }

    /// 掴む建物のマスと、運ぶ先のマス（屋根を掴んでも画面に収まる、盤面の中ほど）
    const HOME: (i32, i32) = (10, 6);
    const TO: (i32, i32) = (13, 9);

    /// 掴んで運ぶ世界（掴み → 映し方 → 建物の絵、を本番と同じ並びで回す）。
    ///
    /// 建物は [`HOME`] に1つ。掴むところから本物のマウス入力で動かす。
    struct Carrying {
        world: World,
        schedule: Schedule,
        node: NodeId,
        home: Vec2,
    }

    impl Carrying {
        /// 建物の足元から `grip` だけ離れた点を押したところまで
        fn pressed(grip: Vec2) -> Self {
            let (mut world, _s, _c) = a_world();
            let node = {
                let mut city = world.resource_mut::<CityGraph>();
                let n = city
                    .graph
                    .add_node_in(ServiceRef::new("ec2", "t3.micro"), None);
                city.pos.insert(n, HOME);
                n
            };
            let home = city::cell_to_world(HOME);
            world.spawn((
                buildings::NodeSprite(node),
                Sprite::default(),
                Transform::from_translation(home.extend(0.0)),
            ));
            point_at(&mut world, home + grip);
            world.insert_resource(SpriteAssets::default());
            world.insert_resource(SelectedNode::default());
            world.insert_resource(LinkDrag::default());
            world.insert_resource(crate::play::input::frame_grip::FrameGrip::default());
            world.insert_resource(crate::play::rendering::board_view::BoardView::default());
            world.insert_resource(
                crate::play::placement::subnet_move_window::PendingSubnetMove::default(),
            );
            world.init_resource::<DragState>();
            // 時計は手で進める（`after`）——何もしないフレームでは進まない
            world.init_resource::<Time>();
            let mut buttons = ButtonInput::<MouseButton>::default();
            buttons.press(MouseButton::Left);
            world.insert_resource(buttons);
            let mut schedule = Schedule::default();
            schedule.add_systems(
                (
                    drag_and_select,
                    crate::play::rendering::board_view::project,
                    buildings::refresh_node_appearance,
                )
                    .chain(),
            );
            let mut me = Self {
                world,
                schedule,
                node,
                home,
            };
            me.step();
            me.world
                .resource_mut::<ButtonInput<MouseButton>>()
                .clear_just_pressed(MouseButton::Left);
            assert!(
                me.world.resource::<DragState>().0.is_some(),
                "前提: 建物を掴めていない（掴んだ点 {grip}）"
            );
            me.step();
            assert!(
                (me.sprite() - home).length() < 1e-3,
                "押しただけで建物が動いた（{}）——ただのクリックで跳ねる",
                me.sprite()
            );
            me
        }

        fn step(&mut self) {
            self.after(0);
        }

        /// 前のフレームから `ms` ミリ秒たった1フレームを回す
        fn after(&mut self, ms: u64) {
            self.world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(ms));
            self.schedule.run(&mut self.world);
        }

        /// カーソルを `at` へ動かして1フレーム回す
        fn move_to(&mut self, at: Vec2) {
            move_pointer(&mut self.world, at);
            self.step();
        }

        fn release(&mut self) {
            self.world
                .resource_mut::<ButtonInput<MouseButton>>()
                .release(MouseButton::Left);
            self.step();
        }

        /// Subnet を移すかの確認を、`to` で待つ／終える
        fn wait_for_answer(&mut self, to: Option<(i32, i32)>) {
            use crate::play::placement::subnet_move_window::{PendingMove, PendingSubnetMove};
            let node = self.node;
            self.world.resource_mut::<PendingSubnetMove>().0 = to.map(|to_cell| PendingMove {
                node,
                to_cell,
                mv: iac_core::subnet_move::Move {
                    logical_id: id("Web1"),
                    from: None,
                    to: id("PublicA"),
                },
            });
        }

        fn sprite(&mut self) -> Vec2 {
            sprite_at(&mut self.world)
        }

        fn cell(&self) -> (i32, i32) {
            self.world.resource::<CityGraph>().pos[&self.node]
        }
    }

    /// 運んでいる建物が、ふだんの位置からどれだけ浮くか
    const LIFT: Vec2 = Vec2::new(0.0, city::TILE_H * 0.25);

    /// 運んでいる建物は、掴んだ点を保ったままカーソルへ即時に付いてくる（docs/72 順1）。
    ///
    /// 絵が動くだけで、設計（`city.pos`）は離すまで変わらない。掴んだ点へ足元が飛び移らないこと
    /// （屋根を掴んだら屋根のまま）も見る。
    #[test]
    fn a_carried_building_follows_the_point_it_was_grabbed_by() {
        for grip in [Vec2::ZERO, Vec2::new(5.0, 20.0)] {
            let mut c = Carrying::pressed(grip);
            // マスの中心ではない場所も通る——マス単位で飛ぶと、中心でしか合わない
            for by in [
                Vec2::new(40.5, -13.25),
                Vec2::new(97.0, 31.0),
                Vec2::new(-20.0, 8.5),
            ] {
                c.move_to(c.home + grip + by);
                let (at, want) = (c.sprite(), c.home + by + LIFT);
                assert!(
                    (at - want).length() < 1e-2,
                    "掴んだ点 {grip}・動かした量 {by}: 建物が {at} にある（期待 {want}）"
                );
                assert_eq!(c.cell(), HOME, "離していないのに設計の座標が変わった");
                // 止めている間に揺れない
                c.step();
                assert_eq!(c.sprite(), at, "カーソルを止めたのに建物が動いた");
            }
        }
    }

    /// 屋根を掴んで運んでも、見えている足元のマスへ置かれる（docs/72 順1）。
    ///
    /// カーソルの下のマスへ置くと、背の高い建物ほど、見えていた場所と違うマスへ下りる。
    /// 光らせるマス（`hover`）と置かれるマスも同じ答えになる。
    #[test]
    fn a_building_grabbed_by_its_roof_lands_under_its_feet() {
        let grip = Vec2::new(5.0, 20.0);
        let mut c = Carrying::pressed(grip);
        let to = city::cell_to_world(TO) + grip;
        assert_ne!(
            world_to_cell(to),
            Some(TO),
            "前提: カーソルは足元と別のマスを指している"
        );
        c.move_to(to);
        assert_eq!(
            c.world
                .resource::<DragState>()
                .0
                .as_ref()
                .and_then(|d| d.hover),
            Some(TO),
            "光らせるマスが足元ではない"
        );
        c.release();
        assert!(
            c.world.resource::<DragState>().0.is_none(),
            "離したのに掴んだまま"
        );
        assert_eq!(c.cell(), TO, "見えていた足元と違うマスへ置かれた");
        c.after(LANDS_IN);
        let at = c.sprite();
        assert!(
            (at - city::cell_to_world(TO)).length() < 1e-3,
            "離した建物が {at} にある——置いたマスの位置ではない"
        );
    }

    /// 窓が開いて掴みが捨てられたら、元のマスへ下りる（取消と同じ見え方）。
    #[test]
    fn a_dropped_grab_puts_the_building_back_down() {
        let mut c = Carrying::pressed(Vec2::ZERO);
        c.move_to(city::cell_to_world(TO));
        c.world
            .resource_mut::<crate::dialogs::FrontDialog>()
            .open(crate::dialogs::FrontWindow::ConfirmRemove);
        c.step();
        assert!(
            c.world.resource::<DragState>().0.is_none(),
            "掴みが残っている"
        );
        assert_eq!(c.cell(), HOME);
        c.after(RETURNS_IN);
        let at = c.sprite();
        assert!(
            (at - c.home).length() < 1e-3,
            "掴みを捨てたのに建物が {at} にある——元のマス {} に戻っていない",
            c.home
        );
    }

    /// カーソルが画面の外へ出ている間は最後の位置に留まり、そこで離すと元のマスへ戻る。
    #[test]
    fn letting_go_outside_the_window_puts_the_building_back() {
        let mut c = Carrying::pressed(Vec2::ZERO);
        c.move_to(city::cell_to_world(TO));
        let last = c.sprite();
        {
            let mut q = c.world.query::<&mut Window>();
            q.single_mut(&mut c.world)
                .expect("画面が1つ")
                .set_cursor_position(None);
        }
        c.step();
        assert_eq!(c.sprite(), last, "画面の外へ出たら建物が飛んだ");
        c.release();
        assert_eq!(c.cell(), HOME);
        c.after(RETURNS_IN);
        assert!((c.sprite() - c.home).length() < 1e-3);
    }

    // --- 着地の補間（docs/72 順4） --------------------------------------------------

    /// 置いたマスへ下りる時間と、元のマスへ戻る時間（ミリ秒）
    const LANDS_IN: u64 = 100;
    const RETURNS_IN: u64 = 150;

    /// `[離したフレーム, ちょうど半分, 着く1ミリ秒前, 着いたとき]` の建物の位置
    fn glide(c: &mut Carrying, ms: u64) -> [Vec2; 4] {
        let start = c.sprite();
        c.after(ms / 2);
        let half = c.sprite();
        c.after(ms / 2 - 1);
        let last = c.sprite();
        c.after(1);
        [start, half, last, c.sprite()]
    }

    /// `from` から `to` へ、飛ばずに近づき、`to` にちょうど着く
    fn assert_glides([start, half, last, end]: [Vec2; 4], from: Vec2, to: Vec2) {
        assert!(
            (start - from).length() < 1e-2,
            "離した瞬間に飛んだ: {from} → {start}"
        );
        let left = |at: Vec2| (at - to).length();
        assert!(
            left(start) > left(half) && left(half) > left(last) && left(last) > 0.0,
            "近づいていない・早く着いた: 残り {} → {} → {}",
            left(start),
            left(half),
            left(last)
        );
        assert_eq!(end, to, "着く場所がマスの位置と違う");
    }

    /// 置けるマスで離すと、見えていた所から 100ms で下りる。設計は離した瞬間に決まる
    /// ——絵が着くのを待たせると、その間の操作が古い盤面を読む。
    #[test]
    fn a_released_building_glides_down_to_its_cell() {
        let mut c = Carrying::pressed(Vec2::ZERO);
        c.move_to(city::cell_to_world(TO) + Vec2::new(9.0, 3.0));
        let from = c.sprite();
        c.release();
        assert_eq!(c.cell(), TO, "離した瞬間に設計が決まっていない");
        assert_glides(glide(&mut c, LANDS_IN), from, city::cell_to_world(TO));
    }

    /// 断られたら、離した所から 150ms で元のマスへ戻る
    #[test]
    fn a_refused_building_glides_back_home() {
        let mut c = Carrying::pressed(Vec2::ZERO);
        let other = {
            let mut city = c.world.resource_mut::<CityGraph>();
            let n = city
                .graph
                .add_node_in(ServiceRef::new("s3", "standard"), None);
            city.pos.insert(n, TO);
            n
        };
        c.move_to(city::cell_to_world(TO));
        let from = c.sprite();
        c.release();
        assert_eq!(c.cell(), HOME, "前提: 建物の居るマスには置けない");
        assert!(c.world.resource::<CityGraph>().pos.contains_key(&other));
        let home = c.home;
        assert_glides(glide(&mut c, RETURNS_IN), from, home);
    }

    /// 移動の確認を待つ間は落とした先に下り、取り消すと元のマスへ戻る。決めたら、そこから動かない
    #[test]
    fn a_pending_move_lands_then_returns_only_when_cancelled() {
        for agreed in [false, true] {
            let mut c = Carrying::pressed(Vec2::ZERO);
            c.move_to(city::cell_to_world(TO));
            let (from, home, to) = (c.sprite(), c.home, city::cell_to_world(TO));
            // 窓が開いた形——掴みは終わり、設計はまだ書かれていない
            c.world.resource_mut::<DragState>().0 = None;
            c.wait_for_answer(Some(TO));
            c.step();
            assert_eq!(c.cell(), HOME);
            assert_glides(glide(&mut c, LANDS_IN), from, to);

            c.wait_for_answer(None);
            if agreed {
                let node = c.node;
                c.world.resource_mut::<CityGraph>().pos.insert(node, TO);
                c.step();
                assert_eq!(c.sprite(), to, "決めたのに建物が動いた");
            } else {
                c.step();
                assert_glides(glide(&mut c, RETURNS_IN), to, home);
            }
        }
    }

    /// 着いた後は、何も書き換えない（印が付くと、触っていない間も枠と線を作り直す）
    #[test]
    fn nothing_is_written_after_the_landing() {
        let mut c = Carrying::pressed(Vec2::ZERO);
        c.move_to(city::cell_to_world(TO));
        c.release();
        c.after(LANDS_IN);
        c.step();
        let mark = |c: &Carrying| {
            c.world
                .get_resource_change_ticks::<crate::play::rendering::board_view::BoardProjection>()
                .expect("映し方")
                .changed
        };
        let before = mark(&c);
        for _ in 0..3 {
            c.after(16);
        }
        assert_eq!(mark(&c), before);
    }

    /// 下りる途中で掴み直したら、見えている所から運ぶ
    #[test]
    fn a_building_grabbed_while_landing_is_carried_from_where_it_is_seen() {
        let mut c = Carrying::pressed(Vec2::ZERO);
        c.move_to(city::cell_to_world(TO) + Vec2::new(12.0, 0.0));
        c.release();
        c.after(LANDS_IN / 2);
        let seen = c.sprite();
        assert_ne!(seen, city::cell_to_world(TO), "前提: まだ途中");
        let mut buttons = ButtonInput::<MouseButton>::default();
        buttons.press(MouseButton::Left);
        c.world.insert_resource(buttons);
        c.move_to(city::cell_to_world(TO));
        c.world
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear_just_pressed(MouseButton::Left);
        assert!(c.world.resource::<DragState>().0.is_some(), "前提: 掴めた");
        let by = Vec2::new(30.0, 0.0);
        c.move_to(city::cell_to_world(TO) + by);
        let at = c.sprite();
        assert!(
            (at - (seen + by + LIFT)).length() < 1e-2,
            "{seen} から運んだのに {at}"
        );
    }

    /// 盤面を差し替えたら、下りる途中のことは忘れる——番号は使い回されるので、
    /// 新しい盤面の別の建物が、前の建物の所から滑ってくる
    #[test]
    fn a_replaced_board_does_not_inherit_the_landing() {
        for when in ["運んでいる", "確認を待っている", "下りている"] {
            let mut c = Carrying::pressed(Vec2::ZERO);
            c.world.init_resource::<SelectedService>();
            c.world
                .init_resource::<crate::play::input::wiring::SelectedEdge>();
            c.world
                .init_resource::<crate::play::input::wiring::LinkHint>();
            c.world
                .init_resource::<crate::play::ui::sim_section::SimOverrideTarget>();
            c.world
                .init_resource::<crate::play::ui::sim_section::TrafficInput>();
            c.world
                .init_resource::<crate::play::ui::sim_section::TokenInput>();
            c.move_to(city::cell_to_world(TO));
            match when {
                "下りている" => c.release(),
                "確認を待っている" => {
                    c.world.resource_mut::<DragState>().0 = None;
                    c.wait_for_answer(Some(TO));
                    c.step();
                    c.after(LANDS_IN);
                    c.wait_for_answer(None);
                }
                _ => {}
            }
            bevy::ecs::system::RunSystemOnce::run_system_once(
                &mut c.world,
                |mut board: crate::play::BoardReplaced| board.clear(),
            )
            .expect("差し替え");
            c.step();
            assert_eq!(c.sprite(), city::cell_to_world(c.cell()), "{when}間");
        }
    }
}
