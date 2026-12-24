//! 盤面がいま何を映しているか（docs/28 §1）。
//!
//! リージョンは `Node.region` という属性でしかないので、1面に混在させると
//! 「どこに何が居るか」が読めない。概要（リージョンを並べる）と詳細（1つを映す）の2層に分ける。
//!
//! 契約: 描画・当たり判定・マス判定は、すべて [`BoardProjection::is_shown`] と
//! [`BoardProjection::display_pos`] の同じ答えを読む（docs/28 §1）。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::LogicalId;
use sim_core::NodeId;

use crate::play::design::city::CityGraph;
use crate::play::placement::carry::{Carried, Load};
use crate::play::rendering::enclosures::Seating;

/// 盤面がいま何を映しているか。
///
/// `RegionId` 型は作らない（docs/28 §1.1）——検証つきの型は構築のたびにカタログを引く。
/// `Node.region` や `SandboxSetup.place_region` と同じ素の文字列で揃え、正しさは導出
/// （[`effective`]）で守る。
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub enum BoardView {
    /// 概要——リージョンを小さく並べ、リージョン間の線を見せる。
    /// 見ることと入ることだけ（配置・撤去・配線・選択はできない）
    Overview,
    /// 詳細——1つのリージョンだけを映す。既定はこちら（§1.2.1）
    Region(String),
    /// まだどのリージョンを映すか決まっていない（起動直後の1フレームだけ。[`effective`] が落ち着かせる）。
    /// `Region(String::new())` を既定にしない——空文字は「名前の無いリージョン」であって「未定」ではない
    #[default]
    Unset,
}

/// いま映しているものと、その置き場所（docs/28 §1・§1.8）。
///
/// 見せ方なので保存しない。`CityGraph` から分けてあるのは、設計状態を丸ごと置き換える
/// Reset に UI 状態を巻き込まないため（docs/59 §16.3・§17.4）。中身は [`project`] が毎フレーム作り直す
/// ——前の状態を起点にするのは [`Self::empty_seats`] だけ。
#[derive(Resource, Default)]
pub struct BoardProjection {
    /// いま映しているノード（docs/28 §1）。`None` は全部映す。
    ///
    /// リージョン名ではなく `NodeId` の集合で持つ——有効リージョンの解決にはカタログが要るが、
    /// 当たり判定（[`BoardProjection::node_at`] など）はカタログを受け取らない。集合にするのは [`project`]。
    pub shown: Option<BTreeSet<NodeId>>,
    /// 表示だけの置き場所（docs/28 §1.8）。Global は各詳細の外側の帯へ射影して出す。
    ///
    /// 正本の座標（`pos`）は書き換えない——書き換えると、別の地面へ入るたびに保存される座標が
    /// 動き、未保存の印が点き続ける。
    pub display: HashMap<NodeId, (i32, i32)>,
    /// 確認待ちの移動の仮位置（docs/59 §18.6）。
    ///
    /// `SubnetId` を変えてよいかを訊いている最中なので設計は書かず、何を承認するかが見えるよう
    /// 見せ方だけ持つ。設計を書いていないので、取消・失効で戻す処理は要らない。
    ///
    /// `display` と混ぜない——あちらは囲いの枠も読むので、混ぜると確認中に枠が動く
    /// （[`Self::enclosure_cell`]）。
    pub pending_move: Option<(NodeId, (i32, i32))>,
    /// 運んでいる荷物と、絵のずれ（docs/72 順1）。元は
    /// [`DragState::carried`](crate::play::placement::DragState::carried)。
    ///
    /// 絵を描く位置（[`Self::drawn_at`]）だけに効く。マスの答え（[`Self::display_pos`]）と
    /// 囲いの枠には混ぜない——設計は離すまで変わらず、落とし先は動かす前の枠から決める。
    pub carried: Option<Carried>,
    /// マスへ下りる途中の建物（docs/72 順4）。`carried` と同じく、絵を描く位置だけに効く。
    pub landing: Option<Landing>,
    /// 空の Subnet と VPC の枠の席（docs/72 §7）。
    pub empty_seats: EmptySeats,
    /// 「整列前に戻す」の戻り先（docs/72 §11）
    pub before_arrange: Option<crate::play::placement::arrange::BeforeArrange>,
}

/// 離した荷物が、見えていた所からマスまで滑る動き（docs/72 順4）。
///
/// 見せ方だけで、設計は離した瞬間に決まっている。行き先は持たない——いまのマス
/// （[`BoardProjection::display_pos`]）へ向かうので、途中で行き先が変わっても正しい所に着く。
#[derive(Debug, Clone, PartialEq)]
pub struct Landing {
    what: Load,
    /// 離したときに見えていた所の、行き先からのずれ
    off: Vec2,
    gone: Duration,
    takes: Duration,
}

/// 置いたマスへ下りる時間
const LANDS_IN: Duration = Duration::from_millis(100);
/// 断られた・取り消したときに、元のマスへ戻る時間。距離があるぶん長くする
const RETURNS_IN: Duration = Duration::from_millis(150);

impl Landing {
    /// 行き先からのずれの残り。はじめ速く、着くところで緩める
    fn by(&self) -> Vec2 {
        let left = 1.0 - self.gone.div_duration_f32(self.takes).min(1.0);
        self.off * left.powi(3)
    }
}

/// 空の囲いの席の記憶（docs/72 §7）。地面ごとに持つ——別の地域を見て戻っても、元の所に居る。
///
/// 覚えるのは [`project`] と、整列（`placement::arrange`）だけ。保存しないので、盤面を差し替えたら
/// [`crate::play::BoardReplaced`] が忘れさせる（残すと、開いた盤面の見え方が前の盤面で変わる）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmptySeats {
    /// いま映している地面。概要では `None`（枠を描かない）
    ground: Option<String>,
    by_ground: BTreeMap<String, Seating>,
}

impl EmptySeats {
    /// いま映している地面の席。まだ決めていなければ空
    pub fn here(&self) -> &Seating {
        static NONE: Seating = Seating::NONE;
        self.ground
            .as_ref()
            .and_then(|g| self.by_ground.get(g))
            .unwrap_or(&NONE)
    }

    /// いま映している地面。概要では `None`
    pub(crate) fn ground(&self) -> Option<&str> {
        self.ground.as_deref()
    }

    /// この席を覚えている状態（試験用）
    #[cfg(test)]
    pub(crate) fn remembering(seats: Seating) -> Self {
        let ground = String::from("ap-northeast-1");
        Self {
            ground: Some(ground.clone()),
            by_ground: [(ground, seats)].into(),
        }
    }

    /// いま映している地面の席を入れ替える
    pub(crate) fn put(&mut self, seats: Seating) {
        if let Some(ground) = self.ground.clone() {
            self.by_ground.insert(ground, seats);
        }
    }
}

impl BoardProjection {
    /// 画面に出す位置（docs/28 §1.8）。仮位置 → 射影 → 正本の座標の順に強い。
    ///
    /// 描画も当たり判定もここを通す——片方だけだと「見えている場所を押しても掴めない」になる。
    ///
    /// `pos` に居ないノードは `None`。撤去は `pos` から落とすが、別 Resource の `display` は
    /// 次のフレームまで残るので、その1フレームの隙間をここで塞ぐ（docs/59 §17.4）。
    pub fn display_pos(&self, city: &CityGraph, id: NodeId) -> Option<(i32, i32)> {
        let base = self.enclosure_cell(city, id)?;
        // 仮位置がいちばん強い（docs/59 §18.6）——落とした先に見せる
        match self.pending_move {
            Some((node, cell)) if node == id => Some(cell),
            _ => Some(base),
        }
    }

    /// 建物の絵の足元と、奥行きの z（docs/72 順1）。運んでいる間はカーソルに付いて動き、
    /// 離したらマスまで滑る（順4）。
    ///
    /// 建物・それに付く印と門・配線の端・接続の丸は、全部ここを読む——別々に求めると、
    /// 運んでいる間に印や線だけが元のマスに残る。
    pub fn drawn_at(&self, city: &CityGraph, id: NodeId) -> Option<(Vec2, f32)> {
        use crate::play::design::city::{GRID_H, GRID_W, cell_to_world, depth_z};
        let cell = self.display_pos(city, id)?;
        // どのマスの建物よりも手前——奥から手前へ運ぶと、他の建物の後ろへ隠れてしまう
        let front = depth_z((GRID_W, GRID_H));
        // 掴んだときのマスから測る——離して設計が変わった後も、見えていた所を答える
        if let Some(c) = &self.carried
            && let Some(home) = c.load.nodes.get(&id)
        {
            // 荷物どうしの前後は、置いてあるときと同じにする
            return Some((cell_to_world(*home) + c.by, front + depth_z(*home)));
        }
        let base = cell_to_world(cell);
        Some(match &self.landing {
            Some(l) if l.what.nodes.contains_key(&id) => (base + l.by(), front + depth_z(cell)),
            _ => (base, depth_z(cell)),
        })
    }

    /// 枠 `id` の絵の、いまの席からのずれ（docs/72 §13.1）。中の建物（[`Self::drawn_at`]）と同じ
    pub fn frame_off(&self, id: &LogicalId) -> Vec2 {
        match (&self.carried, &self.landing) {
            (Some(c), _) if c.load.frames.contains(id) => c.by,
            (_, Some(l)) if l.what.frames.contains(id) => l.by(),
            _ => Vec2::ZERO,
        }
    }

    /// 荷物が見えている所。並びは変わらないので、1つ見れば全部のずれが分かる。
    /// 建物の無い枠は動かせないので（docs/72 §13.4）、席は掴んだときのまま
    fn seen_at(&self, city: &CityGraph, load: &Load) -> Option<Vec2> {
        match load.nodes.keys().next() {
            Some(id) => Some(self.drawn_at(city, *id)?.0),
            None => {
                let seat = crate::play::design::city::cell_to_world(*load.seats.values().next()?);
                Some(seat + self.carried.as_ref()?.by)
            }
        }
    }

    /// 前の盤面のことを忘れる（[`crate::play::BoardReplaced`]）。番号は使い回されるので、残すと
    /// 新しい盤面の別の建物が、前の建物の所から滑ってくる。
    pub fn forget_the_board(&mut self) {
        self.empty_seats = EmptySeats::default();
        self.pending_move = None;
        self.carried = None;
        self.landing = None;
        self.before_arrange = None;
    }

    /// 囲いの枠を描くための位置。仮位置は混ぜない（docs/59 §18.6）——確認の最中に枠が動くと、
    /// どこへ入れようとしているかが読めない。枠は正本が変わってから動く。
    /// Global の帯への射影（`display`）は確定した見せ方なので混ぜる。
    pub fn enclosure_cell(&self, city: &CityGraph, id: NodeId) -> Option<(i32, i32)> {
        let base = city.pos.get(&id).copied()?;
        Some(self.display.get(&id).copied().unwrap_or(base))
    }

    /// このノードをいま映しているか（docs/28 §1）。当たり判定と描画の両方がここを通る
    /// ——片方だけだと「見えないのに掴める」か「見えるのに掴めない」になる。
    pub fn is_shown(&self, id: NodeId) -> bool {
        self.shown.as_ref().is_none_or(|s| s.contains(&id))
    }

    /// そのマスに居るノード（docs/28 §1.7）。掴む・選ぶ用で、置けるかどうかには使わない
    /// ——置く先は `place_region` が決める（`Board::occupied_in`）。
    ///
    /// 射影を通す（docs/28 §1.8）——`pos` を直に読むと、帯へ射影した Global を元の座標で拾い、
    /// 見えていない場所を押して選択・撤去できる。
    pub fn node_at(&self, city: &CityGraph, cell: (i32, i32)) -> Option<NodeId> {
        city.graph
            .nodes()
            .iter()
            .map(|n| n.id)
            .find(|id| self.is_shown(*id) && self.display_pos(city, *id) == Some(cell))
    }
}

/// いま盤面に関わっているリージョンの一覧（純関数・docs/28 §1.2）。
///
/// 一覧＝ノードのリージョン ∪ これから置くリージョン。ノードだけだと、空の盤面
/// （初期盤面は空・2026-08-05 決定）で映すリージョンが決まらない。
///
/// Global は入らない（`effective_region` が `None`）——どのリージョンにも属さない。
pub(crate) fn regions_in_play<'a>(
    node_regions: impl IntoIterator<Item = Option<&'a str>>,
    place_region: &str,
) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = node_regions
        .into_iter()
        .flatten()
        .map(|s| s.to_string())
        .collect();
    // これから置く先も入れる（空の盤面でも1件になる）
    if !place_region.is_empty() {
        out.insert(place_region.to_string());
    }
    out
}

/// この一覧のもとで実際に映す層（純関数・docs/28 §1.2.1）。
///
/// 状態を持たせず毎フレーム通す——一覧から消えたリージョンを映したままにしない。
///
/// | 入っている状態 | 一覧 | 返す |
/// |---|---|---|
/// | 何でも | 空 | `Unset`（映すものが無い） |
/// | `Overview` | 1件 | `Region` へ降りる——「入れない概要」に取り残さない |
/// | `Overview` | 2件以上 | `Overview` |
/// | `Region(r)` | `r` を含む | そのまま |
/// | `Region(r)` | `r` が無い | 一覧の先頭へ（消えたリージョンを映さない） |
/// | `Unset` | 1件以上 | 一覧の先頭（起動直後） |
pub fn effective(view: &BoardView, regions: &BTreeSet<String>) -> BoardView {
    let Some(first) = regions.iter().next() else {
        // 一覧が空。`place_region` が空文字のときだけ起きる
        return BoardView::Unset;
    };
    match view {
        // 1件しか無いなら概要へ行かせない（§1.2.1）——二層は複数リージョンを扱う人のためのもの。
        // ここで降ろすので、一覧が減っても取り残されない
        BoardView::Overview if regions.len() >= 2 => BoardView::Overview,
        BoardView::Overview => BoardView::Region(first.clone()),
        BoardView::Region(r) if regions.contains(r) => BoardView::Region(r.clone()),
        BoardView::Region(_) | BoardView::Unset => BoardView::Region(first.clone()),
    }
}

/// 概要へ行く入口を出してよいか（純関数・§1.2.1）。1件のときは出さない（押せないボタンは置かない）。
pub(crate) fn can_open_overview(regions: &BTreeSet<String>) -> bool {
    regions.len() >= 2
}

/// いま概要を映しているか。ワールド側の入力を止める `run_if` に使う（docs/28 §1.3）
/// ——概要ではキーもドラッグも効かない。入力システムにこの条件を付け忘れると、
/// 番人（`tests/architecture/ui.rs`）が落ちる。
pub fn is_overview(view: Res<BoardView>) -> bool {
    matches!(*view, BoardView::Overview)
}

/// リージョンごとのカメラ位置（§1.6）。概要から入り直したとき、前に見ていた場所へ戻す。
///
/// 保存しない（`SandboxSave` の形は変えない）——足すと保存形式の版が上がる。セッション内で覚えるだけ。
#[derive(Resource, Debug, Clone, Default)]
pub struct CameraByRegion(pub std::collections::BTreeMap<String, Vec2>);

/// 画面がいま何を映しているかをまとめた束。
///
/// 束ねてあるのは Bevy のシステム引数が16までだから（`hud::ui` は上限に近い）。
/// 意味のうえでも、前面の窓と盤面の層はどちらも「見えているものの選択」である。
#[derive(bevy::ecs::system::SystemParam)]
pub struct ScreenState<'w> {
    /// 前面に出ている窓（設定・FILE）。高々1つ
    pub dialog: ResMut<'w, crate::dialogs::FrontDialog>,
    /// 概要か、どのリージョンの詳細か
    pub view: ResMut<'w, BoardView>,
    /// リージョンごとのカメラ位置（セッション内だけ・§1.6）
    pub camera: ResMut<'w, CameraByRegion>,
    /// 撤去の確認待ち（docs/50 §4.2 判断6）
    pub pending_remove: ResMut<'w, crate::play::ui::windows::confirm::PendingRemove>,
    /// 離脱の確認待ち（同上）
    pub pending_leave: ResMut<'w, crate::play::ui::windows::confirm::PendingLeave>,
    /// 盤面を丸ごと置き換える確認待ち（同上）
    pub pending_replace: ResMut<'w, crate::play::ui::windows::confirm::PendingReplace>,
    /// いま映しているものと、その置き場所（docs/59 §17.4）。`BoardView` が「どこを映すか」で、
    /// これはその結果。書くのは整列の操作を当てるときだけ（`placement::arrange`）
    pub projection: ResMut<'w, BoardProjection>,
}

/// 映す層を毎フレーム導出して落ち着かせる（docs/28 §1.2.1）。
///
/// 一覧は覚えない——ノードと `place_region` から毎フレーム作れるし、覚えると
/// 一覧から消えたリージョンを映したまま残る。
pub fn settle(
    mut view: ResMut<BoardView>,
    // 読むだけ——射影を当てるのは [`project`]（配置の後）
    city: Res<crate::play::design::city::CityGraph>,
    catalog: Res<crate::content::CatalogRes>,
    mut sandbox: ResMut<crate::play::SandboxSetup>,
) {
    let regions = regions_in_play(
        city.graph
            .nodes()
            .iter()
            .map(|n| city.effective_region(&catalog.0, n.id)),
        &sandbox.place_region,
    );
    let next = effective(&view, &regions);
    // 同じなら書かない——毎フレーム書き戻すと `is_changed()` が常に真になる
    if *view != next {
        *view = next;
    }

    // 入った地面に「次に置く地面」を合わせる（docs/28 §1.7a）——飛ばすと、東京を見ながら
    // バージニアに置けて、置いた建物が目の前から消える。規則は `synced` の1か所
    // （置き先の側から動いた場合は `ui::panels::top_bar` が呼ぶ）
    let (synced_view, synced_place) = synced(&view, &sandbox.place_region, false);
    if *view != synced_view {
        *view = synced_view;
    }
    if sandbox.place_region != synced_place {
        sandbox.place_region = synced_place;
    }
}

/// 映す集合と射影を盤面へ当てる（docs/28 §1・§1.8）。
///
/// 配置の後に走らせる。[`settle`] は入力より前に走る（`is_overview` が入力を止める）ので、
/// そこで射影すると置いたフレームの新しいノードを知らず、1フレームだけ元のマスに出てから
/// 帯へ飛ぶ。規則は純関数（[`shown_nodes`] / [`global_strip`]）のままで、当てる時機だけ分けた。
#[allow(clippy::too_many_arguments)]
pub fn project(
    view: Res<BoardView>,
    city: Res<CityGraph>,
    iac: Res<crate::play::design::document::IaCState>,
    mut proj: ResMut<BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    // 確認待ちの仮位置（docs/59 §18.6）——UI 状態から UI 状態へ
    pending_move: Res<crate::play::placement::subnet_move_window::PendingSubnetMove>,
    // 運んでいる建物（docs/72 順1）
    drag: Res<crate::play::placement::DragState>,
    time: Res<Time>,
) {
    // 詳細は「その地域だけ」を映す（docs/28 §1）。`NodeId` の集合にするのは、
    // 当たり判定がカタログを受け取っていないため
    let shown = shown_nodes(&view, &city, &catalog.0);
    if proj.shown != shown {
        proj.shown = shown;
    }

    // Global は地面の外の帯へ射影する（docs/28 §1.8）——`shown` に入れるだけだと地域の建物と混ざる
    let display = global_strip(&view, &city, &catalog.0);
    if proj.display != display {
        proj.display = display;
    }

    // 空の枠の席を覚える（docs/72 §7）。設計は読むだけ——席は正本にも保存にも入れない。
    // 下の仮位置とずれより先に決める——どちらも枠を動かさないのに、運ぶ間じゅう決め直すことになる
    let ground = match &*view {
        BoardView::Region(r) => Some(r.clone()),
        BoardView::Overview | BoardView::Unset => None,
    };
    if proj.empty_seats.ground != ground {
        proj.empty_seats.ground = ground.clone();
    }
    if let Some(ground) = ground
        && (proj.is_changed() || city.is_changed() || iac.is_changed())
    {
        let next = crate::play::rendering::enclosures::seating_now(&city, &proj, &iac);
        proj.empty_seats.by_ground.insert(ground, next);
    }

    // 確認待ちの仮位置（docs/59 §18.6）。設計（`pos`）はまだ書いていないので、見せ方だけ映す
    let pending = pending_move.0.as_ref().map(|p| (p.node, p.to_cell));
    let carried = drag.carried();
    // 手を離れたもの——運び終わった・確認が終わった。書き換える前に、見えていた位置を控える
    let let_go = match (&proj.carried, proj.pending_move) {
        (Some(c), _) if carried.is_none() => Some(c.load.clone()),
        (_, Some((id, cell))) if pending.is_none() => Some(Load::building(id, cell)),
        _ => None,
    };
    let seen = let_go.and_then(|load| Some((proj.seen_at(&city, &load)?, load)));

    if proj.pending_move != pending {
        proj.pending_move = pending;
    }
    if proj.carried != carried {
        proj.carried = carried;
    }
    let landing = match (&proj.carried, seen) {
        (Some(_), _) => None,
        (None, Some((from, what))) => landing_of(&city, &proj, what, from),
        (None, None) => proj.landing.clone().and_then(|l| {
            let gone = l.gone + time.delta();
            (gone < l.takes).then_some(Landing { gone, ..l })
        }),
    };
    if proj.landing != landing {
        proj.landing = landing;
    }
}

/// `from` に見えていた荷物が、いまのマスまで滑る動き（純関数）。
fn landing_of(city: &CityGraph, proj: &BoardProjection, what: Load, from: Vec2) -> Option<Landing> {
    let cell = match what.nodes.keys().next() {
        Some(id) => proj.display_pos(city, *id)?,
        None => *what.seats.values().next()?,
    };
    // 見えていた足元のマスへ下りるか、別のマス（元の場所）へ戻るか。浮かせたぶんは引く
    let under = crate::play::design::city::world_to_cell(
        from - Vec2::Y * crate::play::placement::CARRY_LIFT,
    );
    Some(Landing {
        what,
        off: from - crate::play::design::city::cell_to_world(cell),
        gone: Duration::ZERO,
        takes: if under == Some(cell) {
            LANDS_IN
        } else {
            RETURNS_IN
        },
    })
}

/// Global を地面の外の帯へ射影する（docs/28 §1.8）。返すのは見せ方だけで、正本の座標は
/// 書き換えない（[`BoardProjection::display`] の理由）。
///
/// 帯は盤面の上の、地面のマスと重ならない行（`GLOBAL_ROW`）に置く——重ねると、
/// 帯の建物と地面の建物が同じマスを指す。
///
/// 概要では射影しない（島の外に数だけ出す・`ui::panels::overview`）。
pub fn global_strip(
    view: &BoardView,
    city: &crate::play::design::city::CityGraph,
    catalog: &sim_core::catalog::Catalog,
) -> std::collections::HashMap<sim_core::NodeId, (i32, i32)> {
    let BoardView::Region(_) = view else {
        return Default::default();
    };
    // 並びは `NodeId` 順——`nodes()` の順に依らず、毎フレーム同じ場所に出す
    let mut globals: Vec<sim_core::NodeId> = city
        .graph
        .nodes()
        .iter()
        .filter(|n| city.is_global(catalog, n.id))
        .map(|n| n.id)
        .collect();
    globals.sort();
    globals
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, (i as i32, GLOBAL_ROW)))
        .collect()
}

/// `GLOBAL` 帯の行（docs/28 §1.8）。地面（`0..GRID_H`）の外。
pub(crate) const GLOBAL_ROW: i32 = -2;

/// いま映すノードの集合（純関数・docs/28 §1）。`None` は全部映す。
///
/// | 層 | 映すもの |
/// |---|---|
/// | `Region(r)` | `r` に居るノードと Global（Global は帯へ射影する・§1.8） |
/// | `Overview` | 全部（覆いで隠すので絞る意味が無い） |
/// | `Unset` | 全部（映すリージョンが決まっていない） |
///
/// リージョンが1つしか無くても集合を作る（`None` にすると別リージョンの建物も映る）。
pub fn shown_nodes(
    view: &BoardView,
    city: &crate::play::design::city::CityGraph,
    catalog: &sim_core::catalog::Catalog,
) -> Option<std::collections::BTreeSet<sim_core::NodeId>> {
    let BoardView::Region(r) = view else {
        return None;
    };
    Some(
        city.graph
            .nodes()
            .iter()
            .filter(|n| {
                // Global はどの詳細からも見える（docs/28 §1.8）——出さないと、詳細で置いた
                // 直後に消える。実物のエッジ網もどのリージョンからも同じものを使う
                city.is_global(catalog, n.id)
                    || city.effective_region(catalog, n.id) == Some(r.as_str())
            })
            .map(|n| n.id)
            .collect(),
    )
}

/// 「見ている地面」と「次に置く地面」を合わせる（純関数・docs/28 §1.7a）。
///
/// 同期の規則はここ1か所——散らすと、片方だけ直したとき「置いた建物が見えない」が戻る。
///
/// | 何が起きた | どうする |
/// |---|---|
/// | `Region(r)` へ入った（`place` と違う） | `place` を `r` に合わせる |
/// | `＋ 地面を追加` で選んだ | `Region(選んだ先)` へ移る（docs/28 §1.2a） |
/// | 概要に居る | 何もしない（地面を選ぶ入口は島だけ） |
///
/// どちらが動いたかは呼び側が `place_changed` で渡す——差だけからはどちらを直すか決まらない。
pub fn synced(view: &BoardView, place: &str, place_changed: bool) -> (BoardView, String) {
    match view {
        // 概要では地面を選ぶ入口が島だけ（`＋ 地面を追加` も詳細にしか出ない）
        BoardView::Overview | BoardView::Unset => (view.clone(), place.to_string()),
        // `＋ 地面を追加` で選んだ——その地面へ移る
        BoardView::Region(_) if place_changed => {
            (BoardView::Region(place.to_string()), place.to_string())
        }
        // 入った地面に「次に置く地面」を合わせる
        BoardView::Region(r) => (view.clone(), r.clone()),
    }
}

/// 層が変わったら選択と編集を落とす（docs/28 §1.4）。
///
/// `NodeId` を持つ状態を層をまたいで残さない——残すとインスペクタがいま映っていない建物を出し、
/// 打ちかけの編集が別のリージョンのリソースへ入る。
/// シム（全リージョンで1本）とカメラ（[`CameraByRegion`]）には触らない。
pub(crate) fn drop_selection_on_change(
    view: Res<BoardView>,
    mut last: Local<Option<BoardView>>,
    mut selection: crate::play::BoardSelection,
    mut editing: ResMut<crate::play::project::edit::EditTarget>,
) {
    // `is_changed()` ではなく、前に映していたものと中身で比べる——書き戻し方しだいで
    // 毎フレーム「変わった」になり、何も選べなくなる
    if last.as_ref() == Some(&*view) {
        return;
    }
    let first = last.is_none();
    *last = Some(view.clone());
    // 起動直後は落とさない（入場時の初期化と二重になる）
    if first {
        return;
    }
    selection.clear();
    *editing = crate::play::project::edit::EditTarget::default();
}

/// リージョンごとのカメラ位置を覚えて戻す（docs/28 §1.6。保存しない理由は [`CameraByRegion`]）。
///
/// 概要では覚えない——混ぜると、概要で寄せた位置が詳細へ持ち込まれる。
pub(crate) fn remember_camera_per_region(
    view: Res<BoardView>,
    mut memory: ResMut<CameraByRegion>,
    mut last: Local<Option<String>>,
    mut camera: Query<&mut Transform, With<Camera2d>>,
) {
    let Ok(mut camera) = camera.single_mut() else {
        return;
    };
    let now = match &*view {
        BoardView::Region(r) => Some(r.clone()),
        BoardView::Overview | BoardView::Unset => None,
    };
    if *last == now {
        // 同じリージョンを見続けている間は覚え続ける（動かした先が最後の位置）
        if let Some(r) = &now {
            memory.0.insert(r.clone(), camera.translation.truncate());
        }
        return;
    }
    // 離れる前に覚える
    if let Some(before) = last.take() {
        memory.0.insert(before, camera.translation.truncate());
    }
    // 入ったら戻す。初めてのリージョンは触らない（いまの位置のまま）
    if let Some(r) = &now
        && let Some(at) = memory.0.get(r)
    {
        camera.translation.x = at.x;
        camera.translation.y = at.y;
    }
    *last = now;
}

/// 地面の外へ出る線の「端」（純関数・docs/28 §1.5）。
///
/// 線（`rendering::traffic::rebuild_edges`）とラベル（[`draw_crossing_labels`]）が同じ値を読む
/// ——別々に計算すると、線の端と地名の位置がずれる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stub {
    /// 見えている側の建物の位置（ワールド座標）
    pub from: Vec2,
    /// 線を止める端。ここに地名を添える
    pub tip: Vec2,
}

/// リージョンをまたぐ線を、どこまで伸ばすか（docs/28 §1.5）。
///
/// 短すぎると建物の影に隠れ、長いと相手が盤面に居るように見える。1マスぶんにする。
const STUB_LEN: f32 = crate::play::design::city::TILE_W;

impl Stub {
    /// 見えている側から、相手の方向へ `STUB_LEN` だけ伸ばした端を作る。
    pub fn new(from: Vec2, toward: Vec2) -> Self {
        Self {
            from,
            tip: from + (toward - from).normalize_or_zero() * STUB_LEN,
        }
    }
}

/// この辺は地面の外へ出るか（純関数）。出るなら端と相手リージョンを返す。
///
/// 相手が Global なら出ない——Global は帯に出ている（§1.8）ので、`→ 地名` を付けると嘘になる。
pub(crate) fn crossing_stub(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &sim_core::catalog::Catalog,
    a: sim_core::NodeId,
    b: sim_core::NodeId,
) -> Option<(Stub, Option<String>)> {
    let (shown_a, shown_b) = (proj.is_shown(a), proj.is_shown(b));
    if shown_a == shown_b {
        return None; // どちらも見えている（地面の中）か、どちらも見えていない
    }
    let (near, far) = if shown_a { (a, b) } else { (b, a) };
    let (Some((near_at, _)), Some((far_at, _))) =
        (proj.drawn_at(city, near), proj.drawn_at(city, far))
    else {
        return None;
    };
    let stub = Stub::new(near_at, far_at);
    // 相手のリージョン。Global なら `None`（地名を出さない）
    Some((
        stub,
        city.effective_region(catalog, far).map(str::to_string),
    ))
}

/// 跨ぐ線の端に行き先の名前を出す（docs/28 §1.5）——線だけでは、どこへ行くかが詳細から読めない。
///
/// 世界座標のテキスト（`Text2d`）は使わず、カメラで画面座標へ落として egui で描く
/// ——フォントは egui 側に在るので、日本語もそのまま出る。
pub(crate) fn draw_crossing_labels(
    mut contexts: bevy_egui::EguiContexts,
    view: Res<BoardView>,
    city: Res<crate::play::design::city::CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    panels: Res<crate::play::input::gesture::UiPanels>,
) -> Result {
    let BoardView::Region(here) = &*view else {
        return Ok(()); // 概要では島どうしの線そのものを描く（`ui::panels::overview`）
    };
    let Ok((cam, cam_tf)) = camera.single() else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    // UI に隠れずに描ける領域（`gesture::board_area` の1本）
    let vp = ctx.viewport_rect();
    let board = crate::play::input::gesture::board_area(
        &panels.0,
        bevy::math::Rect::new(vp.min.x, vp.min.y, vp.max.x, vp.max.y),
    );
    // 同じ行き先は1つにまとめる——3本繋がっていても地名は1つでよい
    let mut labels: std::collections::BTreeMap<String, Vec<Vec2>> = Default::default();
    for (a, b) in city.graph.edges() {
        // 端の位置は描画と同じ関数から取る
        let Some((stub, Some(to))) = crossing_stub(&city, &proj, &catalog.0, *a, *b) else {
            continue;
        };
        if to == *here {
            continue;
        }
        labels.entry(to).or_default().push(stub.tip);
    }
    // 帯に見出しを出す（docs/28 §1.8）——色の違う地面だけでは「盤面の続き」に見える
    let strip_label = proj
        .display
        .values()
        .next()
        .map(|_| crate::play::design::city::cell_to_world((0, GLOBAL_ROW)));

    if labels.is_empty() && strip_label.is_none() {
        return Ok(());
    }
    egui::Area::new("crossing_labels".into())
        .order(egui::Order::Middle)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            // パネルの前へ出さない——パネルは背景レイヤなので、`Order::Middle` の `Area` は必ず上に来る。
            // 動かすのではなく切る——押し込むと、字が指している場所とずれる
            ui.set_clip_rect(egui::Rect::from_min_max(
                egui::pos2(board.min.x, board.min.y),
                egui::pos2(board.max.x, board.max.y),
            ));
            if let Some(at) = strip_label
                && let Ok(screen) = cam.world_to_viewport(cam_tf, at.extend(0.0))
            {
                ui.painter().text(
                    egui::pos2(screen.x - 40.0, screen.y),
                    egui::Align2::RIGHT_CENTER,
                    "GLOBAL",
                    egui::FontId::proportional(13.0),
                    egui::Color32::from_rgb(150, 160, 210),
                );
            }
            for (to, points) in &labels {
                // 線の端（`Stub::tip`）に出す。複数あるときは平均
                let at = points.iter().copied().sum::<Vec2>() / points.len() as f32;
                let Ok(screen) = cam.world_to_viewport(cam_tf, at.extend(0.0)) else {
                    continue;
                };
                ui.painter().text(
                    egui::pos2(screen.x, screen.y - 34.0),
                    egui::Align2::CENTER_BOTTOM,
                    format!("→ {to}"),
                    egui::FontId::proportional(12.0),
                    egui::Color32::from_rgb(210, 190, 120),
                );
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    /// 空の盤面でも一覧は空にならない（§1.2）——`place_region` が居る。
    #[test]
    fn an_empty_board_still_has_the_region_you_are_about_to_build_in() {
        let regions = regions_in_play(std::iter::empty(), "ap-northeast-1");
        assert_eq!(regions, set(&["ap-northeast-1"]));
        // 1件なので詳細を映す（概要は通さない）
        assert_eq!(
            effective(&BoardView::Unset, &regions),
            BoardView::Region("ap-northeast-1".into())
        );
        assert!(!can_open_overview(&regions));
    }

    /// Global はリージョンではないので一覧に入らない（§1.2）。
    #[test]
    fn a_global_service_is_not_a_region() {
        // `None` は Global（`effective_region` が返す形）
        let regions = regions_in_play([None, None], "ap-northeast-1");
        assert_eq!(regions, set(&["ap-northeast-1"]));
    }

    /// 2件目は `place_region` を変えるだけで生まれる（§1.2・新しい入口を作らない）。
    #[test]
    fn changing_where_you_build_next_is_what_creates_the_second_region() {
        let placed = [Some("ap-northeast-1")];
        assert!(!can_open_overview(&regions_in_play(
            placed,
            "ap-northeast-1"
        )));
        // 置き先を変えた瞬間に2件になる
        let two = regions_in_play(placed, "us-east-1");
        assert_eq!(two, set(&["ap-northeast-1", "us-east-1"]));
        assert!(can_open_overview(&two));
    }

    /// 一覧が1件へ減ったら概要から降りる（§1.2.1）。
    #[test]
    fn you_are_never_left_in_an_overview_you_cannot_enter() {
        let two = set(&["ap-northeast-1", "us-east-1"]);
        assert_eq!(effective(&BoardView::Overview, &two), BoardView::Overview);
        // `place_region` を戻して1件になった
        let one = set(&["ap-northeast-1"]);
        assert_eq!(
            effective(&BoardView::Overview, &one),
            BoardView::Region("ap-northeast-1".into())
        );
    }

    /// 映しているリージョンが消えたら、居座らない（§1.1「導出で守る」）。
    #[test]
    fn a_region_that_disappeared_is_not_shown_any_more() {
        let regions = set(&["ap-northeast-1", "us-east-1"]);
        assert_eq!(
            effective(&BoardView::Region("eu-west-1".into()), &regions),
            BoardView::Region("ap-northeast-1".into()),
            "一覧に無いリージョンを映したままにしている"
        );
        // 在るものはそのまま
        assert_eq!(
            effective(&BoardView::Region("us-east-1".into()), &regions),
            BoardView::Region("us-east-1".into())
        );
    }

    /// 複数リージョンでは概要へ入れる。
    #[test]
    fn more_than_one_region_opens_the_overview() {
        let regions = regions_in_play(
            [Some("ap-northeast-1"), Some("us-east-1"), Some("eu-west-1")],
            "ap-northeast-1",
        );
        assert_eq!(regions.len(), 3);
        assert!(can_open_overview(&regions));
        assert_eq!(
            effective(&BoardView::Overview, &regions),
            BoardView::Overview
        );
    }

    /// 詳細は「そのリージョンだけ」と Global を映し、映していないものは掴めない（§1・§1.8）。
    #[test]
    fn the_detail_shows_only_that_region() {
        use crate::play::design::city::CityGraph;
        use sim_core::{NodeId, ServiceRef};

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let tokyo = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        let virginia = city
            .graph
            .add_node_in(ServiceRef::new("ec2", "t3.micro"), Some("us-east-1".into()));
        // Global（CloudFront）は `effective_region` が `None` を返す
        let edge = city
            .graph
            .add_node_in(ServiceRef::new("cloudfront", "basic"), None);

        let only_tokyo = shown_nodes(&BoardView::Region("ap-northeast-1".into()), &city, &catalog)
            .expect("詳細なら集合が在る");
        assert!(
            only_tokyo.contains(&tokyo),
            "自分のリージョンが映っていない"
        );
        assert!(
            !only_tokyo.contains(&virginia),
            "別のリージョンの建物が映っている（詳細が絞れていない）"
        );
        // Global は詳細にも出す（docs/28 §1.8）
        assert!(
            only_tokyo.contains(&edge),
            "Global が詳細から消えている（置いた直後に見えなくなる）"
        );

        // 概要と未定は絞らない
        assert!(shown_nodes(&BoardView::Overview, &city, &catalog).is_none());
        assert!(shown_nodes(&BoardView::Unset, &city, &catalog).is_none());

        // 掴めないことまで見る——隠すだけだと「見えないのに掴める」が残る
        proj.shown = shown_nodes(&BoardView::Region("ap-northeast-1".into()), &city, &catalog);
        assert!(proj.is_shown(tokyo));
        assert!(!proj.is_shown(virginia), "別リージョンの建物を掴める");
        let _ = NodeId(0);
    }

    /// 概要では実行の操作も出さない（docs/28 §1.3）——上部バーのボタンは egui なので、
    /// キーを止める `run_if` を通らない。
    #[test]
    fn the_overview_offers_no_run_controls() {
        use crate::play::input::controls::{Controls, RunState, controls};

        let running = controls(
            crate::play::Phase::Run,
            Some(RunState {
                paused: false,
                fast: true,
                finished: false,
                t_min: Some(10),
            }),
            0,
        );
        // 詳細では出ている
        assert!(running.primary.is_some());
        assert!(running.speed.is_some());
        assert!(running.abort);

        let overview: Controls = running.clone().without_commands();
        assert!(overview.primary.is_none(), "概要で実行ボタンが出ている");
        assert!(overview.speed.is_none(), "概要で速度を変えられる");
        assert!(!overview.abort, "概要で中断できる");
        // 見るものは残す——消すとシムが止まったように読める
        assert_eq!(overview.clock, running.clock);
        assert_eq!(overview.hint, running.hint);
    }

    /// 同じ地面では同じマスに重ならない（docs/28 §1.7・対の1本目）。
    #[test]
    fn two_buildings_on_the_same_ground_cannot_share_a_cell() {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let a = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        city.pos.insert(a, (3, 4));

        assert_eq!(
            city.node_at_in(&catalog, (3, 4), Some("ap-northeast-1")),
            Some(a),
            "同じ地域の同じマスが空きに見えている"
        );
    }

    /// 別の地面なら同じマスを使える（docs/28 §1.7・対の2本目）——同じ構成を2つの地面に置いて比べられる。
    #[test]
    fn two_grounds_can_use_the_same_cell() {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let tokyo = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        city.pos.insert(tokyo, (3, 4));

        // バージニアの (3,4) は空いている
        assert_eq!(
            city.node_at_in(&catalog, (3, 4), Some("us-east-1")),
            None,
            "別の地域の同じマスが埋まって見えている（座標が地域ごとになっていない）"
        );

        let virginia = city
            .graph
            .add_node_in(ServiceRef::new("ec2", "t3.micro"), Some("us-east-1".into()));
        city.pos.insert(virginia, (3, 4));
        // 両方が同じマスに居られる
        assert_eq!(
            city.node_at_in(&catalog, (3, 4), Some("ap-northeast-1")),
            Some(tokyo)
        );
        assert_eq!(
            city.node_at_in(&catalog, (3, 4), Some("us-east-1")),
            Some(virginia)
        );
    }

    /// Global はどの詳細からも見える（docs/28 §1.8。出さないと置いた直後に消える）。
    #[test]
    fn a_global_service_stays_visible_from_every_ground() {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let edge = city
            .graph
            .add_node_in(ServiceRef::new("cloudfront", "basic"), None);
        for r in ["ap-northeast-1", "us-east-1"] {
            let shown = shown_nodes(&BoardView::Region(r.into()), &city, &catalog).expect("詳細");
            assert!(
                shown.contains(&edge),
                "{r} の詳細から Global が消えている（置いた直後に消える）"
            );
        }
    }

    /// Global は地面の外の帯へ射影し、正本の座標は書き換えない（docs/28 §1.8）。
    #[test]
    fn a_global_service_is_drawn_outside_the_ground_without_moving_it() {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let edge = city
            .graph
            .add_node_in(ServiceRef::new("cloudfront", "basic"), None);
        let here = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        city.pos.insert(edge, (5, 5));
        city.pos.insert(here, (5, 5)); // わざと同じマス（地面が違うので在りうる）

        let view = BoardView::Region("ap-northeast-1".into());
        proj.display = global_strip(&view, &city, &catalog);

        // 帯へ射影されている（地面の外の行）
        let at = proj.display_pos(&city, edge).expect("Global の表示位置");
        assert_eq!(at.1, GLOBAL_ROW, "Global が地域の中に描かれている");
        // 正本は動いていない
        assert_eq!(city.pos[&edge], (5, 5), "射影が正本の座標を書き換えた");
        // 地面の建物は射影されない
        assert_eq!(proj.display_pos(&city, here), Some((5, 5)));

        // 概要では射影しない（島の外に数だけ出す）
        assert!(global_strip(&BoardView::Overview, &city, &catalog).is_empty());
    }

    /// 帯の Global を元の座標で掴めない（マス判定も射影を通す）——掴めると、見えていない
    /// 位置を押して選択・撤去できる。
    #[test]
    fn a_projected_global_cannot_be_grabbed_at_its_source_cell() {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let edge = city
            .graph
            .add_node_in(ServiceRef::new("cloudfront", "basic"), None);
        city.pos.insert(edge, (5, 5));

        let view = BoardView::Region("ap-northeast-1".into());
        proj.shown = shown_nodes(&view, &city, &catalog);
        proj.display = global_strip(&view, &city, &catalog);

        // 元の座標では掴めない（そこには何も見えていない）
        assert_eq!(
            proj.node_at(&city, (5, 5)),
            None,
            "見えていない元の位置で掴める（選択・撤去できてしまう）"
        );
        // 帯の位置では掴める
        let at = proj.display_pos(&city, edge).expect("射影");
        assert_eq!(
            proj.node_at(&city, at),
            Some(edge),
            "帯に見えているのに掴めない"
        );
    }

    /// 線の端とラベルの位置が同じ（同じ純関数から取る）。
    #[test]
    fn the_line_and_its_label_end_at_the_same_point() {
        use crate::play::design::city::{CityGraph, cell_to_world};
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let here = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        let there = city
            .graph
            .add_node_in(ServiceRef::new("ec2", "t3.micro"), Some("us-east-1".into()));
        city.pos.insert(here, (2, 2));
        city.pos.insert(there, (9, 2));

        let view = BoardView::Region("ap-northeast-1".into());
        proj.shown = shown_nodes(&view, &city, &catalog);

        let (stub, to) = crossing_stub(&city, &proj, &catalog, here, there).expect("外へ出る線");
        assert_eq!(to.as_deref(), Some("us-east-1"), "行き先の地名が違う");
        // 始点は見えている側の建物
        assert_eq!(stub.from, cell_to_world((2, 2)));
        // 端は始点から `STUB_LEN` だけ——相手の位置ではない
        assert!(
            (stub.tip - stub.from).length() - STUB_LEN < 0.01,
            "端が STUB_LEN で止まっていない"
        );
        assert_ne!(
            stub.tip, stub.from,
            "端が始点と同じ（地名が建物の上に出る）"
        );

        // どちらの向きから訊いても同じ端（見えている側が始点）
        let (flipped, _) = crossing_stub(&city, &proj, &catalog, there, here).expect("外へ出る線");
        assert_eq!(flipped, stub, "辺の向きで端が変わる");

        // 運んでいる間は、始点が建物に付いて動く（docs/72 順1）
        let by = Vec2::new(40.0, -7.5);
        use crate::play::placement::carry::Load;
        proj.carried = Some(Carried {
            load: Load::building(here, city.pos[&here]),
            by,
        });
        let (carried, _) = crossing_stub(&city, &proj, &catalog, here, there).expect("外へ出る線");
        assert_eq!(carried.from, stub.from + by, "線の始点が建物に付いてこない");
    }

    /// Global へ向かう線は「外へ出る線」ではない（docs/28 §1.8。帯に出ている）。
    #[test]
    fn a_line_to_a_global_service_gets_no_destination_name() {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let catalog = sim_core::catalog::Catalog::slice_default();
        let mut city = CityGraph::default();
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let here = city.graph.add_node_in(
            ServiceRef::new("ec2", "t3.micro"),
            Some("ap-northeast-1".into()),
        );
        let edge = city
            .graph
            .add_node_in(ServiceRef::new("cloudfront", "basic"), None);
        city.pos.insert(here, (2, 2));
        city.pos.insert(edge, (9, 2));

        let view = BoardView::Region("ap-northeast-1".into());
        proj.shown = shown_nodes(&view, &city, &catalog);
        // どちらも映っている（Global は帯に出る）ので、外へ出る線ではない
        assert!(crossing_stub(&city, &proj, &catalog, here, edge).is_none());
    }

    /// 地域を選んだらそこへ移り、次に置く先もそこになる（docs/28 §1.7a。ずれると置いた建物が消える）。
    #[test]
    fn picking_a_region_takes_you_there() {
        let (view, place) = synced(
            &BoardView::Region("ap-northeast-1".into()),
            "us-east-1",
            true,
        );
        assert_eq!(view, BoardView::Region("us-east-1".into()));
        assert_eq!(place, "us-east-1");

        // 入った地面に「次に置く地面」が揃う（追加でないとき）
        let (view, place) = synced(
            &BoardView::Region("eu-central-1".into()),
            "us-east-1",
            false,
        );
        assert_eq!(view, BoardView::Region("eu-central-1".into()));
        assert_eq!(
            place, "eu-central-1",
            "見ている地域と次に置く地域がずれている"
        );

        // 概要では何もしない（地面を選ぶ入口は島だけ）
        let (view, place) = synced(&BoardView::Overview, "us-east-1", true);
        assert_eq!(view, BoardView::Overview);
        assert_eq!(place, "us-east-1");
    }

    /// 一覧が空なら `Unset`——映すものが無い状態を `Region("")` にしない。
    #[test]
    fn nothing_to_show_is_its_own_state() {
        assert_eq!(
            effective(&BoardView::Region("x".into()), &BTreeSet::new()),
            BoardView::Unset
        );
    }
}
