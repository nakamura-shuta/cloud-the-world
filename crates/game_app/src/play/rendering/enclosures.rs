//! 囲いを盤面に描く（docs/28 §2.1）。
//!
//! 正本（`iac_core::enclosure`）と矩形（[`crate::board::enclosure_layout`]）は座標も画面も知らない。
//! ここが両者を繋いで線を引く。向きは常に「正本 → 表示」で、矩形から所属を決めない（§2.1.2）。
//!
//! 囲いはリージョンを持たない（`AWS::EC2::VPC` に地域の欄が無い・docs/28 §1）ので、
//! いまの地面に出すかは中身の建物がどこに映っているかで決める:
//!
//! | 囲い | いまの地面に出すか |
//! |---|---|
//! | 中身がこの地面に映っている | 出す |
//! | 中身は在るが、どれもこの地面に映っていない | 出さない（別の地面に在る） |
//! | 中身がどこにも無い（空） | 出す（§2.1.3・「作ったのに画面に無い」を防ぐ。どの地面に属すかは未決・docs/28 §8） |

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::IaCProperties;
use iac_core::cfn::LogicalId;
use iac_core::enclosure::{Enclosure, EnclosureKind, enclosures_of, subnet_members};

use crate::board::enclosure_layout::{
    CellRect, PlacedEnclosure, SUBNET_GAP, VPC_GAP, bounding_box, empty_slot_order, layout,
};
use crate::play::design::city::{GRID_H, GRID_W, cell_corner_to_world};
use crate::play::placement::carry::{Held, Load};

/// いまの地面に出す囲いと、その矩形（純関数）。
///
/// `shown_cell` は「その論理IDの建物が、いま映っているならどのマスか」。映っていないものは
/// `None` を返すこと——返すと、別の地面の建物まで外接矩形に入る。
/// `occupied` は建物の居るマス（空の囲いを建物に重ねないために使う）。
pub fn visible(
    props: &IaCProperties,
    shown_cell: impl Fn(&LogicalId) -> Option<(i32, i32)>,
    occupied: &BTreeSet<(i32, i32)>,
) -> Vec<PlacedEnclosure> {
    visible_with(props, shown_cell, occupied, None)
}

/// 所属を1つだけ仮に差し替えて矩形を出す（純関数・docs/28 §4.2.3）。差し替えはこの導出の中だけで、
/// `props` には触れない。
///
/// Subnet を移すと、元の Subnet・親の VPC・兄弟の Subnet の矩形も変わる——移した先だけ見ても足りない。
pub fn visible_with(
    props: &IaCProperties,
    shown_cell: impl Fn(&LogicalId) -> Option<(i32, i32)>,
    occupied: &BTreeSet<(i32, i32)>,
    // `(建物, 移した先の Subnet)`
    moved: Option<(&LogicalId, &LogicalId)>,
) -> Vec<PlacedEnclosure> {
    shown_of(props, shown_cell, occupied, moved, &Seating::default()).rects
}

/// 空の囲いの席。
type Seats = BTreeMap<LogicalId, (i32, i32)>;

/// 空の囲いの席と、それを決めたときの盤面（docs/72 順3）。
///
/// 見せ方だけの一時の状態で、持ち主は
/// [`BoardProjection`](crate::play::rendering::board_view::BoardProjection)。設計にも保存にも入れない。
///
/// 盤面が決めたときと同じなら、席を探し直さずそのまま使う——触っていない間に枠が動くことは無い。
/// 盤面が変わったら、前の席を起点に選び直す（[`empty_seats`]）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seating {
    seats: Seats,
    of: Option<Contents>,
    /// 選び直さずに使う席。運んでいる空の枠だけが入り、決めた後は空に戻る（[`Moved::of`]）
    carried: BTreeSet<LogicalId>,
}

impl Seating {
    /// まだ何も覚えていない
    pub(crate) const NONE: Self = Self {
        seats: Seats::new(),
        of: None,
        carried: BTreeSet::new(),
    };

    /// この席から始める（盤面と突き合わせるのは次に決めるとき）
    pub(crate) fn starting_at(seats: BTreeMap<LogicalId, (i32, i32)>) -> Self {
        Self {
            seats,
            ..Self::NONE
        }
    }

    /// 席を持っている空の囲い
    pub(crate) fn empties(&self) -> impl Iterator<Item = &LogicalId> {
        self.seats.keys()
    }

    /// 席が同じか。決めたときの盤面は比べない
    pub(crate) fn same_seats(&self, other: &Self) -> bool {
        self.seats == other.seats
    }
}

/// 席を決める材料——いまの地面に出す囲いと、建物の居るマス。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Contents {
    here: Vec<Enclosure>,
    occupied: BTreeSet<(i32, i32)>,
    /// Subnet → 映っている中身
    cells: BTreeMap<LogicalId, Vec<(i32, i32)>>,
    /// VPC → Subnet に属さないが VPC には居るもの（§4.8）
    vpc_cells: BTreeMap<LogicalId, Vec<(i32, i32)>>,
}

/// 矩形と、読み違えを数えるのに要る文脈（docs/32 §3）。
///
/// 「自分のもの」は囲いの種類と親子関係で決まる（[`own_cells`]）ので、矩形と一緒に持ち回る
/// ——別々に導くと、ドラッグの可否と席決めが違う規則で育つ。
struct Shown {
    rects: Vec<PlacedEnclosure>,
    /// `Subnet` → 親 VPC
    parents: BTreeMap<LogicalId, LogicalId>,
    /// 囲い → その囲いに属する建物のマス
    own: BTreeMap<LogicalId, BTreeSet<(i32, i32)>>,
    seating: Seating,
}

impl Shown {
    /// 判定は [`misreadings`] の1本——ここで数え方を書かない。
    fn misreadings(&self, occupied: &BTreeSet<(i32, i32)>, reading: Reading) -> usize {
        misreadings(&self.rects, &self.parents, occupied, &self.own, reading)
    }
}

/// 何を読み違えに数えるか（docs/32 §3）。
///
/// 数え方は [`misreadings`] の1本で、見る範囲だけが場面で変わる。どちらを使うかはこの列挙で明示する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// 枠どうしのぶつかりだけ（手で動かすとき・新しく置くとき）。
    ///
    /// 囲ってしまう嘘は数えない——建物を動かせば属する枠は必ず伸びるので、数えると
    /// どこへも動かせなくなる。実測（docs/32 §3）:
    ///
    /// | | `Frames` | `FramesAndStrangers` |
    /// |---|---|---|
    /// | `enclosure-demo` の `WebA` | 170/573 が拒否 | 573/573（動かせない） |
    /// | `two-vpcs-demo` の `Alb` | 413/573 | 573/573 |
    ///
    /// 囲ってしまう嘘は、空の枠の席を決める側（[`empty_seats`]）で止める——あちらは置き場所を選べる。
    Frames,
    /// 枠のぶつかり＋囲ってしまう嘘（空の囲いの席を決めるとき）。
    FramesAndStrangers,
}

fn shown_of(
    props: &IaCProperties,
    shown_cell: impl Fn(&LogicalId) -> Option<(i32, i32)>,
    occupied: &BTreeSet<(i32, i32)>,
    moved: Option<(&LogicalId, &LogicalId)>,
    was: &Seating,
) -> Shown {
    let all = enclosures_of(props);
    let mut members = subnet_members(props);
    if let Some((who, to)) = moved {
        // 元の所属から抜く
        for ids in members.values_mut() {
            ids.retain(|id| id != who);
        }
        // 空になった項目は消す——残すと「中身が在る Subnet」と数えられ、最後の1台を移した瞬間に
        // 元の Subnet が画面から消える（空の囲いとして出す）
        members.retain(|_, ids| !ids.is_empty());
        // 移した先へ入れる。並びは `LogicalId` 順のまま（同じ入力で同じ出力）
        let into = members.entry(to.clone()).or_default();
        into.push(who.clone());
        into.sort();
    }
    // Subnet に属さないが VPC には居るもの（ALB の `Subnets` 配列など・§4.8）。
    // 囲わないと「この VPC に居ない」と読める
    let vpc_members = iac_core::vpc_reach::vpc_members(props);
    let mut vpc_cells: BTreeMap<LogicalId, Vec<(i32, i32)>> = BTreeMap::new();
    for (vpc, ids) in &vpc_members {
        let here: Vec<(i32, i32)> = ids.iter().filter_map(&shown_cell).collect();
        if !here.is_empty() {
            vpc_cells.insert(vpc.clone(), here);
        }
    }

    // --- Subnet ごとに「映っている中身」を集める ---
    let mut cells: BTreeMap<LogicalId, Vec<(i32, i32)>> = BTreeMap::new();
    for (subnet, ids) in &members {
        let here: Vec<(i32, i32)> = ids.iter().filter_map(&shown_cell).collect();
        if !here.is_empty() {
            cells.insert(subnet.clone(), here);
        }
    }

    // --- この地面に出すものを選ぶ ---
    //
    // Subnet を先に決め、VPC はそれに従う（docs/28 §2.1.4）——「出す Subnet」を1つでも持つ VPC を出す。
    // 空の Subnet は出すが `cells` には載らないので、`cells` で見ると親の VPC だけ消える
    // （親無しの Subnet は実物では作れない階層）。子を隠す方向では直さない（2026-08-31 利用者判断）
    // ——空の Subnet を隠すと、そこへ最初の1台を置く入口まで消える
    let subnet_shown = |e: &Enclosure| {
        // 中身がここに映っている／中身がどこにも無い（§2.1.4 の表）
        cells.contains_key(&e.id) || !members.contains_key(&e.id)
    };
    let children_of = |vpc: &LogicalId| -> Vec<&Enclosure> {
        all.iter()
            .filter(|c| c.kind == EnclosureKind::Subnet && c.parent.as_ref() == Some(vpc))
            .collect()
    };
    let keep: BTreeSet<LogicalId> = all
        .iter()
        .filter(|e| match e.kind {
            EnclosureKind::Subnet => subnet_shown(e),
            EnclosureKind::Vpc => {
                let children = children_of(&e.id);
                // VPC 直下の中身がここに映っていれば出す（§4.8）
                vpc_cells.contains_key(&e.id)
                    // 「出す Subnet」を1つでも持つ（§2.1.4）——`cells` ではなく `subnet_shown` を読む
                    || children.iter().any(|c| subnet_shown(c))
                    // 子が1つも無い VPC——中身をどこにも持たなければ出す
                    || (children.is_empty() && !vpc_members.contains_key(&e.id))
            }
        })
        .map(|e| e.id.clone())
        .collect();

    let here: Vec<Enclosure> = all.into_iter().filter(|e| keep.contains(&e.id)).collect();

    // --- 空の囲いの席を決める（docs/72 §7） ---
    let now = Contents {
        here,
        occupied: occupied.clone(),
        cells,
        vpc_cells,
    };
    let seats = if was.of.as_ref() == Some(&now) {
        was.seats.clone()
    } else {
        empty_seats(&now, was)
    };
    let rects = on_board(layout(&now.here, &now.cells, &now.vpc_cells, |e| {
        seat_of(&seats, e)
    }));
    Shown {
        rects,
        parents: parent_links(&now.here),
        own: own_cells(&now.here, &now.cells, &now.vpc_cells),
        seating: Seating {
            seats,
            of: Some(now),
            carried: BTreeSet::new(),
        },
    }
}

/// どこにも置けなかったときの席。盤面が埋まっても panic しない（描画の途中で落ちると画面ごと消える）。
const FALLBACK_SEAT: (i32, i32) = (1, 1);

fn seat_of(seats: &BTreeMap<LogicalId, (i32, i32)>, e: &Enclosure) -> (i32, i32) {
    seats.get(&e.id).copied().unwrap_or(FALLBACK_SEAT)
}

/// 空の囲いの席を決める（純関数・docs/72 §7・docs/28 §4.5）。
///
/// - 前の席（`was`）で読み違えが増えないなら、動かさない。増えるなら、前の席からいちばん近い所へずらす。
/// - 前の席が無ければ、同じ VPC の建物の近くに、空の枠どうしは寄せて取る（[`seat_order`]）。
/// - 前の席がある囲いから先に決める——後から空になった囲いに、前から居る囲いを押しのけさせない。
/// - 運んでいる枠の席は、どれよりも先に、選び直さずそのまま使う——ずらすと、断る本当の理由（隣の枠と
///   重なる・よその建物を囲む）が隠れる。可否は [`Moved`] を読む側が決める。
/// - 候補の矩形をここで組み立てない。候補を [`layout`] へ渡し、出てきた矩形で判定する
///   ——空の Subnet の親 VPC はさらに広がるので、最終レイアウトを見ないと親どうしの重なりが
///   分からない。余白の取り方は `layout` の1か所だけ。
/// - 読み違えが「増えるか」で見る（[`worsening_clash`] と同じ規律）——取り込んだ時点で既に
///   読み違えている構成もあり、零を求めるとどの候補も落ちて隅へ落ちる。
/// - 見る範囲は [`Reading::FramesAndStrangers`]（囲ってしまう嘘は重ならなくても起きる・§4.5）。
/// - どこに置いても増えるなら、増え方がいちばん少ない所へ置く。
/// - 同じ盤面と同じ前の席からは、同じ答えになる。
fn empty_seats(now: &Contents, was: &Seating) -> Seats {
    let Contents {
        here,
        occupied,
        cells,
        vpc_cells,
    } = now;
    let mut order: Vec<LogicalId> = empty_slot_order(here, cells, vpc_cells)
        .iter()
        .map(|e| e.id.clone())
        .collect();
    order.sort_by_key(|id| (!was.carried.contains(id), !was.seats.contains_key(id)));
    let parents = parent_links(here);
    let own = own_cells(here, cells, vpc_cells);
    let mut seats = Seats::new();
    for (i, who) in order.iter().enumerate() {
        if let Some(at) = was.seats.get(who).filter(|_| was.carried.contains(who)) {
            seats.insert(who.clone(), *at);
            continue;
        }
        // まだ席の決まっていない囲いは判定から外す——仮の席と重なるだけで候補が落ちる
        let pending = &order[i + 1..];
        let with_me = settled(here, &order, pending, vpc_cells);
        let without_me = settled(here, &order, &order[i..], vpc_cells);
        // いま在るぶんの読み違え——これを増やさない候補を採る
        let base = misreadings(
            &placed(&without_me, cells, vpc_cells, &seats, who, FALLBACK_SEAT),
            &parents,
            occupied,
            &own,
            Reading::FramesAndStrangers,
        );
        // いま在るぶんの「削れ」——これも増やさない（`misreadings` と同じ規律）
        let base_clipped = clipped_count(&raw_placed(
            &without_me,
            cells,
            vpc_cells,
            &seats,
            who,
            FALLBACK_SEAT,
        ));
        // その席に座ると、読み違えと削れがいくつ増えるか。読み違えのほうが重い
        // ——隣の枠に重なる席を選ぶと、その盤面への移動そのものを断ることになる
        let harm = |at: (i32, i32)| {
            let raw = raw_placed(&with_me, cells, vpc_cells, &seats, who, at);
            // 盤面の縁で削れる席も採らない（[`clipped_count`]）
            let clipped = clipped_count(&raw).saturating_sub(base_clipped);
            let shown = on_board(raw);
            let misread = misreadings(
                &shown,
                &parents,
                occupied,
                &own,
                Reading::FramesAndStrangers,
            );
            (misread.saturating_sub(base), clipped)
        };
        let before = was.seats.get(who).copied();
        let near = || seat_order(before, &around(who, now, &parents, &seats));
        let tries = before
            .into_iter()
            .chain(std::iter::once_with(near).flatten());
        let mut best: Option<((usize, usize), (i32, i32))> = None;
        // 建物のマスそのものは早く弾く（`layout` を回すまでもない）
        for at in tries.filter(|at| !occupied.contains(at)) {
            let worse = harm(at);
            if best.is_none_or(|(least, _)| worse < least) {
                best = Some((worse, at));
            }
            if worse == (0, 0) {
                break;
            }
        }
        seats.insert(who.clone(), best.map_or(FALLBACK_SEAT, |(_, at)| at));
    }
    seats
}

/// 席を試す順（純関数・docs/72 §7・§8）。
///
/// | | 順 |
/// |---|---|
/// | 前の席がある | そこから近い順——押しのけられても、少しずれるだけで済む |
/// | 前の席が無い | 空の兄弟に近い順 → 親の VPC の枠があまり広がらない順 → 中身の真ん中に近い順 |
/// | 同じ VPC に何も無い | 左上から |
///
/// - VPC の枠を広げないのは、広い枠ほど関係の無い建物を囲いやすく、そのたびに席を移すことになるから。
/// - 空の枠どうしを寄せるのは、建物を挟んで両側に置くと、建物をどちらへ動かしても押しのけるから。
fn seat_order(before: Option<(i32, i32)>, mates: &Mates) -> Vec<(i32, i32)> {
    let far = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2);
    let mut all: Vec<(i32, i32)> = (0..GRID_H)
        .flat_map(|y| (0..GRID_W).map(move |x| (x, y)))
        .collect();
    // 並べ替えは安定なので、同じ遠さなら左上が先
    if let Some(p) = before {
        all.sort_by_key(|c| far(*c, p));
    } else if let Some(r) = bounding_box(&mates.all) {
        all.sort_by_key(|c| {
            let empty = mates.empty.iter().map(|e| far(*c, *e)).min().unwrap_or(0);
            let w = r.max.0.max(c.0) - r.min.0.min(c.0) + 1;
            let h = r.max.1.max(c.1) - r.min.1.min(c.1) + 1;
            // 真ん中からの遠さ（2倍して整数のまま比べる）
            let mid = (r.min.0 + r.max.0, r.min.1 + r.max.1);
            (empty, w * h, far((2 * c.0, 2 * c.1), mid))
        });
    }
    all
}

/// 同じ VPC に居るもののマス。
#[derive(Default)]
struct Mates {
    /// もう席の決まった、空の兄弟
    empty: Vec<(i32, i32)>,
    /// 建物と、空の兄弟
    all: Vec<(i32, i32)>,
}

/// 同じ VPC に居るもののマス（純関数）。
fn around(
    who: &LogicalId,
    now: &Contents,
    parents: &BTreeMap<LogicalId, LogicalId>,
    seats: &Seats,
) -> Mates {
    let Some(vpc) = parents.get(who) else {
        return Mates::default();
    };
    let sibling = |id: &LogicalId| parents.get(id) == Some(vpc);
    let used = now
        .cells
        .iter()
        .filter(|(s, _)| sibling(s))
        .flat_map(|(_, c)| c);
    let loose = now.vpc_cells.get(vpc).into_iter().flatten();
    let empty: Vec<_> = seats
        .iter()
        .filter(|(s, _)| sibling(s))
        .map(|(_, c)| *c)
        .collect();
    let all = used.chain(loose).chain(&empty).copied().collect();
    Mates { empty, all }
}

/// その配置が画面にもたらす読み違えの数（純関数）。
///
/// 幾何の判定はこの1本だけ。ドラッグ・配置の可否（[`worsening_clash`] /
/// [`placing_worsens_clash`]）も空の囲いの席決め（[`empty_seats`]）もここを通る
/// ——別々に持つと、片方だけ直したときに答えが食い違う（docs/32 §3）。
///
/// | 見るもの | 何が嘘になるか | `Frames` | `FramesAndStrangers` |
/// |---|---|---|---|
/// | [`clashes`] | 枠が重なる／隣接する ＝ どちらの中か読めない | ✅ | ✅ |
/// | [`strangers`] | 囲ってしまう ＝ 属していないものが属して見える | — | ✅ |
fn misreadings(
    shown: &[PlacedEnclosure],
    parents: &BTreeMap<LogicalId, LogicalId>,
    occupied: &BTreeSet<(i32, i32)>,
    own: &BTreeMap<LogicalId, BTreeSet<(i32, i32)>>,
    reading: Reading,
) -> usize {
    let framing = clashes(shown, parents);
    match reading {
        Reading::Frames => framing,
        Reading::FramesAndStrangers => framing + strangers(shown, occupied, own),
    }
}

/// 囲いが「自分のものでない建物」を囲っている数（純関数）。
///
/// 重なっていなくても、囲えば所属を嘘表示する（「この建物はこの VPC の中に居る」と読める）。
/// 空の Subnet が建物を避けても、親の VPC はさらに広がるので両方を見る。
fn strangers(
    shown: &[PlacedEnclosure],
    occupied: &BTreeSet<(i32, i32)>,
    own: &BTreeMap<LogicalId, BTreeSet<(i32, i32)>>,
) -> usize {
    shown
        .iter()
        .map(|p| {
            let mine = own.get(&p.id);
            occupied
                .iter()
                .filter(|c| p.rect.contains(**c))
                .filter(|c| !mine.is_some_and(|m| m.contains(*c)))
                .count()
        })
        .sum()
}

/// その囲いに属する建物のマス（純関数）。「自分のもの」は囲いの種類ごとに違う:
///
/// | 囲い | 自分のもの |
/// |---|---|
/// | Subnet | その単一 Subnet に属する建物だけ（`SubnetId` が指すもの） |
/// | VPC | 配下 Subnet 所属の建物 ＋ VpcOnly 建物（`Subnets` 配列で持つもの・§4.8） |
///
/// Subnet に VPC の見方を使わない——使うと、同じ VPC の ALB を空の Subnet が囲ってよいことになる。
///
/// VPC の側は [`misreadings`] の増減に現れない（[`layout`] が自分のものを全部含むように作る）ので、
/// 席決めの試験では守れない。この表は `tests::the_table_of_what_each_enclosure_owns` が直接見る。
fn own_cells(
    here: &[Enclosure],
    cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
) -> BTreeMap<LogicalId, BTreeSet<(i32, i32)>> {
    here.iter()
        .map(|e| {
            let mut mine: BTreeSet<(i32, i32)> = match e.kind {
                EnclosureKind::Subnet => cells.get(&e.id).into_iter().flatten().copied().collect(),
                // `Subnets` 配列で持つもの（ALB 等・§4.8）も VPC のもの
                EnclosureKind::Vpc => vpc_cells
                    .get(&e.id)
                    .into_iter()
                    .flatten()
                    .copied()
                    .collect(),
            };
            if e.kind == EnclosureKind::Vpc {
                for child in here.iter().filter(|c| c.parent.as_ref() == Some(&e.id)) {
                    mine.extend(cells.get(&child.id).into_iter().flatten().copied());
                }
            }
            (e.id.clone(), mine)
        })
        .collect()
}

/// 候補を1つ入れた矩形一式（`layout` を通し、盤面へ丸めたもの）。
///
/// 描くのと同じ丸め（[`clamped`]）を通す——丸めない矩形で判定すると、盤面の縁で
/// 「試験は通ったのに画面では重なる」になる。
fn placed(
    subset: &[Enclosure],
    cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    seats: &BTreeMap<LogicalId, (i32, i32)>,
    trying: &LogicalId,
    at: (i32, i32),
) -> Vec<PlacedEnclosure> {
    on_board(raw_placed(subset, cells, vpc_cells, seats, trying, at))
}

/// 盤面へ丸めた矩形一式。
fn on_board(raw: Vec<PlacedEnclosure>) -> Vec<PlacedEnclosure> {
    raw.into_iter()
        .map(|p| PlacedEnclosure {
            rect: clamped(p.rect),
            ..p
        })
        .collect()
}

/// 丸める前の矩形一式。削れたかどうかを見るために要る（[`clipped_count`]）。
fn raw_placed(
    subset: &[Enclosure],
    cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    seats: &BTreeMap<LogicalId, (i32, i32)>,
    trying: &LogicalId,
    at: (i32, i32),
) -> Vec<PlacedEnclosure> {
    layout(subset, cells, vpc_cells, |e| {
        if e.id == *trying {
            at
        } else {
            seat_of(seats, e)
        }
    })
}

/// 盤面の縁で削れる枠の数（純関数）。
///
/// 削れると入れ子が読めない——親の VPC と子の Subnet が角や辺を共有し、囲っているように
/// 見えない（docs/28 §2.1.4）。縁から何マス空けるかを足し算で書かず（余白の取り方が2か所になる）、
/// 丸めで矩形が変わるかだけを見る。
///
/// 呼び側は「増やさないこと」だけを止める（`clashes` / `strangers` と同じ規律）——親が削れるかは
/// 無関係な兄弟の席にも依るので、絶対条件にすると全候補が落ち、Subnet 間の移動まで断られる。
fn clipped_count(raw: &[PlacedEnclosure]) -> usize {
    raw.iter().filter(|p| clamped(p.rect) != p.rect).count()
}

/// 席の決まっている囲いだけを選ぶ（`pending` を外す）。
///
/// 子を全部外した VPC も外す——残すと、その VPC 自身が席を訊く側に化けて、決めた席と食い違う。
fn settled(
    here: &[Enclosure],
    order: &[LogicalId],
    pending: &[LogicalId],
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
) -> Vec<Enclosure> {
    let kept: Vec<&Enclosure> = here
        .iter()
        .filter(|e| e.kind == EnclosureKind::Subnet && !pending.contains(&e.id))
        .collect();
    here.iter()
        .filter(|e| match e.kind {
            EnclosureKind::Subnet => !pending.contains(&e.id),
            EnclosureKind::Vpc => {
                !pending.contains(&e.id)
                    // 自分で席を訊く VPC（子が居ない）／中身のある VPC／席の決まった子を持つ VPC
                    && (order.contains(&e.id)
                        || vpc_cells.contains_key(&e.id)
                        || kept.iter().any(|c| c.parent.as_ref() == Some(&e.id)))
            }
        })
        .cloned()
        .collect()
}

/// `Subnet` → 親 VPC（`here` の並びから引く）。
fn parent_links(here: &[Enclosure]) -> BTreeMap<LogicalId, LogicalId> {
    here.iter()
        .filter_map(|e| Some((e.id.clone(), e.parent.clone()?)))
        .collect()
}

/// 囲いどうしのぶつかりの数（純関数・§4.5）。
///
/// | 組 | ぶつかり |
/// |---|---|
/// | VPC × VPC | `VPC_GAP` ぶん離れていない——隣接すると破線が交差して見える |
/// | Subnet × Subnet | `SUBNET_GAP` ぶん離れていない——辺を共有すると「1つの枠の仕切り」に見える |
/// | VPC × Subnet | その VPC の子でない Subnet と重なる（親子は数えない） |
fn clashes(shown: &[PlacedEnclosure], parents: &BTreeMap<LogicalId, LogicalId>) -> usize {
    clashing_pairs(shown, parents).len()
}

/// ぶつかっている囲いの組（純関数・§4.5）。
///
/// 数える側（[`clashes`]）と理由を出す側（[`worsening_clash`]）が同じ1本を読む——別々だと、
/// 断った理由と実際の相手がずれる。組は `LogicalId` 順に正規化する（文言が呼ぶたびに変わらない）。
fn clashing_pairs(
    shown: &[PlacedEnclosure],
    parents: &BTreeMap<LogicalId, LogicalId>,
) -> BTreeSet<(LogicalId, LogicalId)> {
    let child_of = |subnet: &LogicalId, vpc: &LogicalId| parents.get(subnet) == Some(vpc);
    let mut out = BTreeSet::new();
    for (i, a) in shown.iter().enumerate() {
        for b in &shown[i + 1..] {
            let hit = match (a.kind, b.kind) {
                (EnclosureKind::Vpc, EnclosureKind::Vpc) => overlaps(a.rect.grown(VPC_GAP), b.rect),
                // 辺・角を共有させない——隣り合うと1つの枠を2分割したように見える
                (EnclosureKind::Subnet, EnclosureKind::Subnet) => {
                    overlaps(a.rect.grown(SUBNET_GAP), b.rect)
                }
                (EnclosureKind::Vpc, EnclosureKind::Subnet) => {
                    !child_of(&b.id, &a.id) && overlaps(a.rect, b.rect)
                }
                (EnclosureKind::Subnet, EnclosureKind::Vpc) => {
                    !child_of(&a.id, &b.id) && overlaps(a.rect, b.rect)
                }
            };
            if hit {
                let (x, y) = (a.id.clone(), b.id.clone());
                out.insert(if x <= y { (x, y) } else { (y, x) });
            }
        }
    }
    out
}

/// 2つの矩形が重なるか（両端を含む）。
fn overlaps(a: CellRect, b: CellRect) -> bool {
    a.min.0 <= b.max.0 && b.min.0 <= a.max.0 && a.min.1 <= b.max.1 && b.min.1 <= a.max.1
}

/// 矩形を盤面の中へ収める。
///
/// `GLOBAL` 帯（地面の外の行）へはみ出させない——帯は別の意味の区画で、枠が乗ると読み違える。
/// 建物は必ず盤面の中に居る（`city::is_buildable`）ので、丸めても削れるのは余白だけ。
fn clamped(r: CellRect) -> CellRect {
    CellRect {
        min: (r.min.0.max(0), r.min.1.max(0)),
        max: (r.max.0.min(GRID_W - 1), r.max.1.min(GRID_H - 1)),
    }
}

/// 荷物を動かす前と、動かした後の囲い（docs/72 §13）。
pub struct Moved {
    now: (Shown, BTreeSet<(i32, i32)>),
    then: (Shown, BTreeSet<(i32, i32)>),
}

impl Moved {
    /// `to` は動かした先の荷物。
    ///
    /// `into` は `(建物, 移した先の Subnet)`。所属も変わる移動（囲いをまたぐ）で渡す——渡さないと、
    /// 親の VPC・兄弟の Subnet との重なりを見落とす。
    pub fn of(
        city: &crate::play::design::city::CityGraph,
        proj: &crate::play::rendering::board_view::BoardProjection,
        iac: &crate::play::design::document::IaCState,
        to: &Load,
        into: Option<(&LogicalId, &LogicalId)>,
    ) -> Self {
        let mut from = proj.empty_seats.here().clone();
        from.seats
            .extend(to.seats.iter().map(|(id, at)| (id.clone(), *at)));
        from.carried = to.seats.keys().cloned().collect();
        Self {
            now: now_shown(city, proj, iac),
            then: shown_with(city, proj, iac, &to.nodes, into, &from),
        }
    }

    /// 動かした後の、空の囲いの席
    pub(crate) fn seating(self) -> Seating {
        self.then.0.seating
    }
}

/// 動かすと読み違えが増えるなら、その代表を1件返す（docs/28 §4.2.3・docs/32）。
///
/// 取り込みの席配りは重ならないよう保証するが、手で動かすとその保証が消えるので、ここで止める。
///
/// 断るのは `misreadings`（見る範囲は `Reading::Frames`）の件数が増えたときだけ——取り込んだ時点で
/// 既に読み違えている構成もあり、ぶつかる相手が入れ替わっただけの移動まで止めると、直せない盤面に
/// 閉じ込める。この「入れ替わり」の枝は、同梱フィクスチャに実例が無く試験で固定できていない。
pub fn worsening_clash(moved: &Moved) -> Option<Clash> {
    let count = |(shown, occupied): &(Shown, _)| shown.misreadings(occupied, Reading::Frames);
    // 断るかどうかは件数で決める（組の差だけで判断しない・docs/28 §4.2.3）
    if count(&moved.then) <= count(&moved.now) {
        return None;
    }
    new_clash(&moved.now.0, &moved.then.0)
}

/// 枠ごと運ぶときだけの、断る理由（docs/72 §13.4）。荷物に枠が無ければ、いつも `None`。
///
/// 1棟のときは、よその建物を囲んでも断らない（[`Reading::Frames`]）——属する枠は必ず伸びるから。
/// 枠ごとなら大きさが変わらないので、避けられる。
pub(crate) fn breaks_the_frame(moved: &Moved, to: &Load) -> Option<String> {
    let enclosed = |(shown, occupied): &(Shown, BTreeSet<(i32, i32)>), id: &LogicalId| {
        let this: Vec<_> = (shown.rects.iter())
            .filter(|p| p.id == *id)
            .cloned()
            .collect();
        strangers(&this, occupied, &shown.own)
    };
    let worse = |id: &&LogicalId| enclosed(&moved.then, id) > enclosed(&moved.now, id);
    let id = to.frames.iter().find(worse)?;
    Some(format!(
        "ここへ動かすと、{id} の枠がよその建物を囲みます。別の位置へ落としてください"
    ))
}

/// 増えたぶんの組を1つ取って、理由に相手の名前を出す（docs/32 §2.1）。増加を説明する代表で、
/// 増えた組の全部でも唯一の原因でもない。
///
/// 増えた以上新しい組は在るはずで、`?` は「断らない」側へ倒す保険。
fn new_clash(now: &Shown, then: &Shown) -> Option<Clash> {
    let was = clashing_pairs(&now.rects, &now.parents);
    let (a, b) = clashing_pairs(&then.rects, &then.parents)
        .into_iter()
        .find(|pair| !was.contains(pair))?;
    let vpc_of = |id: &LogicalId| -> Option<LogicalId> {
        then.rects
            .iter()
            .find(|p| p.id == *id)
            .and_then(|p| match p.kind {
                EnclosureKind::Vpc => Some(p.id.clone()),
                EnclosureKind::Subnet => then.parents.get(id).cloned(),
            })
    };
    // 両方の VPC が分かって、かつ違うときだけ「別のネットワーク」と言う（docs/28 §4.9）
    let across_vpcs = match (vpc_of(&a), vpc_of(&b)) {
        (Some(x), Some(y)) => x != y,
        _ => false,
    };
    Some(Clash {
        between: (a, b),
        across_vpcs,
    })
}

/// 増えた読み違えを説明する代表1件（docs/32 §2.1）。どの枠と重なるかが分からないと、
/// どこへ寄せればよいか決められない。断る判断は `misreadings` の件数で、これは説明用の1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
    /// ぶつかっている2つの囲い（`LogicalId` 順）。
    pub between: (LogicalId, LogicalId),
    /// 別のネットワーク（VPC）をまたぐか。両方の VPC が分かって、かつ違うときだけ `true`。
    pub across_vpcs: bool,
}

impl Clash {
    /// 画面に出す一言（純関数）。`placement` 側で組み立てない——2か所で作ると、同じ拒否に別の説明が出る。
    ///
    /// 移動と新規配置で言い分ける（docs/39 §4 の A）。「枠の内側へ落としてください」とは言わない
    /// ——内側が全部埋まっていると嘘になる。
    pub fn message(&self, doing: Doing) -> String {
        let (a, b) = (&self.between.0, &self.between.1);
        let what = if self.across_vpcs {
            format!(
                "別のネットワークの枠と重なります（{} と {}）",
                a.as_str(),
                b.as_str()
            )
        } else {
            format!("{} の枠と {} の枠が重なります", a.as_str(), b.as_str())
        };
        match doing {
            Doing::Moving => format!("ここへ動かすと、{what}。別の位置へ落としてください"),
            // 新規配置には逃げ道がもう1つある——VPC の外なら何も書かれず、枠は伸びない（docs/36 §3.2）
            Doing::Placing => {
                format!("ここに置くと、{what}。別の位置か、VPC の外へ置いてください")
            }
        }
    }
}

/// いま何をしているか（docs/39 §4）。拒否の理由は同じでも、次にできることが違う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// 置いてある建物を掴んで動かしている
    Moving,
    /// これから置く
    Placing,
}

/// このマスへ落としたとき、どの Subnet に入るか（純関数・docs/28 §4.2.2）。
///
/// 矩形は重なりうるので、「いちばん内側」ではなく次の順で決める:
///
/// 1. その地点を含む Subnet に絞る（VPC は候補に入れない——所属は常に Subnet）
/// 2. 矩形の面積が最小のもの
/// 3. 同面積なら `LogicalId` 順——省くと、同点の扱いが実装依存になり、フレームごとに違う枠が光る
pub fn subnet_at(shown: &[PlacedEnclosure], at: (i32, i32)) -> Option<&PlacedEnclosure> {
    shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Subnet && p.rect.contains(at))
        .min_by_key(|p| (area(p.rect), p.id.as_str()))
}

/// 矩形の面積（マス数）。両端を含むので `+1`。
fn area(r: CellRect) -> i64 {
    (r.max.0 - r.min.0 + 1) as i64 * (r.max.1 - r.min.1 + 1) as i64
}

/// 落としたマスが、どの入り先を意味するか（docs/36）。
///
/// 「矩形から所属を導出」ではない（docs/28 §2.1.2 と矛盾しない）——人が1回落としたという明示の入力を、
/// 正本の編集へ翻訳するもの（docs/28 §4.2.2 のドラッグ＋確認と同じ形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    /// Subnet の枠の中——その Subnet だけを書く
    Subnet(LogicalId),
    /// VPC の中だが Subnet の外（docs/36 §2.3 の帯）。窓で訊くまで何も書かない。
    /// `subnets` はその VPC の Subnet で、いまこの地面に出ているもの。
    Band {
        vpc: LogicalId,
        subnets: Vec<LogicalId>,
    },
    /// どの囲いの外——何も書かない（`Loose`）。S3・CloudFront・素の Lambda はここが正常（docs/36 §2.2）。
    Outside,
}

/// 落としたマスの入り先を決める（純関数・docs/36）。
///
/// - どの枠かは [`subnet_at`] の1本で決める——写すと、強調する枠と書き込む先が食い違う。
/// - VPC の親子は正本（`enclosures`）から読む——矩形は縁で切り詰められ、親が子を含まないことがある。
/// - `subnets` が空でも [`DropTarget::Band`] を返す——「入れる Subnet がありません」と言えるように。
///   `Outside` に倒すと、VPC の中に見えるのに外扱いになる。
pub fn drop_target(
    shown: &[PlacedEnclosure],
    enclosures: &[Enclosure],
    at: (i32, i32),
) -> DropTarget {
    if let Some(p) = subnet_at(shown, at) {
        return DropTarget::Subnet(p.id.clone());
    }
    // 同じ決め方（面積が最小 → `LogicalId` 順）——VPC が入れ子になっても揺れない
    let Some(vpc) = shown
        .iter()
        .filter(|p| p.kind == EnclosureKind::Vpc && p.rect.contains(at))
        .min_by_key(|p| (area(p.rect), p.id.as_str()))
    else {
        return DropTarget::Outside;
    };
    DropTarget::Band {
        subnets: shown_subnets_of(shown, enclosures, &vpc.id),
        vpc: vpc.id.clone(),
    }
}

/// その VPC の Subnet で、いまこの地面に出ているもの（純関数）。
///
/// 出ていない Subnet は選ばせない——選んでも枠が見えず、どこへ入ったか読めない。
/// [`drop_target`] と、Subnet の枠へ落ちたときの窓が同じ答えを使う（写すと選べる Subnet が食い違う）。
pub(crate) fn shown_subnets_of(
    shown: &[PlacedEnclosure],
    enclosures: &[Enclosure],
    vpc: &LogicalId,
) -> Vec<LogicalId> {
    let mut subnets: Vec<LogicalId> = enclosures
        .iter()
        .filter(|e| e.kind == EnclosureKind::Subnet && e.parent.as_ref() == Some(vpc))
        .filter(|e| shown.iter().any(|p| p.id == e.id))
        .map(|e| e.id.clone())
        .collect();
    subnets.sort();
    subnets
}

/// いまの盤面で、枠がいくつぶつかっているか（試験専用）。数え方は [`clashes`] の1本。
#[cfg(test)]
pub(crate) fn clash_count(
    props: &IaCProperties,
    occupied: &BTreeSet<(i32, i32)>,
    cell_of: impl Fn(&LogicalId) -> Option<(i32, i32)>,
) -> usize {
    let s = shown_of(props, &cell_of, occupied, None, &Seating::default());
    clashes(&s.rects, &s.parents)
}

/// これから置く建物が、囲いの読み違えを増やすか（純関数・docs/36 §5.1）。
///
/// [`worsening_clash`] は動かす建物が正本に在る前提なので、新規配置には使えない。
/// `now` はいまの正本、`planned` は `author::prepare` が実際に確保する `LogicalId` と `Properties` で
/// 組んだ予定の正本——合成した名前を使うと、実在のリソースとぶつかったとき別物の位置で判定する。
/// `prepare` は副作用が無いので、断れば何も起きなかったことになる。
///
/// 見るのは [`Reading::Frames`]（移動と同じ）——枠の中に置くこと自体が自分の枠を伸ばすので、
/// 囲ってしまう嘘を数えるとどこへも置けない。
pub(crate) fn placing_worsens_clash(
    now: &IaCProperties,
    planned: &IaCProperties,
    occupied: &BTreeSet<(i32, i32)>,
    cell_of: impl Fn(&LogicalId) -> Option<(i32, i32)>,
    new_id: &LogicalId,
    at: (i32, i32),
    seating: &Seating,
) -> Option<Clash> {
    let before = shown_of(now, &cell_of, occupied, None, seating);
    // 置いた後は、そのマスも埋まっている（前後で同じ盤面を見る）
    let mut after_occupied = occupied.clone();
    after_occupied.insert(at);
    let after = shown_of(
        planned,
        |id| {
            if id == new_id { Some(at) } else { cell_of(id) }
        },
        &after_occupied,
        None,
        seating,
    );
    // 増やさないことだけ止める（docs/28 §4.2.3）
    if after.misreadings(&after_occupied, Reading::Frames)
        <= before.misreadings(occupied, Reading::Frames)
    {
        return None;
    }
    new_clash(&before, &after)
}

/// これから置く建物の入り先（ゴーストが出ている間だけ・docs/36）。
///
/// 枠を光らせる側と名前に字を足す側が同じ答えを読む（別々に引くと、光った枠と違う名前に字が付く）。
/// ドラッグ移動とは別——移動の落とし先は [`subnet_at`] が決め、帯へ落としても移動では何も起きない
/// （`DropOutcome::Nothing`）。
fn placing_into(
    shown: &[PlacedEnclosure],
    enclosures: &[Enclosure],
    aim: &crate::play::placement::GhostAim,
) -> Option<DropTarget> {
    Some(drop_target(shown, enclosures, aim.0?))
}

/// 断られるマスでは、置ける顔をさせない（純関数・docs/39 §4 の C）——白い強調も `・ここに配置` も出さない。
///
/// 描く側で `if` を書かない——2か所に書くと、枠だけ光って字が出ない（逆も）が起きる。
pub fn allowed<T>(refused: bool, aim: Option<T>) -> Option<T> {
    if refused { None } else { aim }
}

/// 狙っている枠に足す字（純関数・docs/36）。`None` なら足さない。
fn aim_suffix(target: &DropTarget, id: &LogicalId) -> Option<&'static str> {
    match target {
        // 「ここに入る」と言い切ってよい（落とせば `SubnetId` が書かれる）
        DropTarget::Subnet(s) if s == id => Some("・ここに配置"),
        // まだ決まっていない（docs/36 §3.1）——帯は窓で訊いてから書く
        DropTarget::Band { vpc, .. } if vpc == id => Some("・Subnet を選びます"),
        _ => None,
    }
}

/// ラベルの頭に付ける字。試験と描画が同じ言葉を読む。
pub fn kind_word(kind: EnclosureKind) -> &'static str {
    match kind {
        EnclosureKind::Vpc => "VPC",
        EnclosureKind::Subnet => "Subnet",
    }
}

/// 囲いの色（VPC は外・Subnet は内）。
fn color_of(kind: EnclosureKind) -> Color {
    match kind {
        EnclosureKind::Vpc => Color::srgba(0.45, 0.70, 1.00, 0.85),
        EnclosureKind::Subnet => Color::srgba(0.40, 0.90, 0.75, 0.75),
    }
}

/// 矩形の4隅（マスの外側の角）をワールド座標で。中心どうしを結ぶと、線が縁の建物の上に乗る。
fn corners(rect: CellRect) -> [Vec2; 4] {
    let (lo, hi) = (rect.min, rect.max);
    let (l, t) = (lo.0 as f32 - 0.5, lo.1 as f32 - 0.5);
    let (r, b) = (hi.0 as f32 + 0.5, hi.1 as f32 + 0.5);
    [
        cell_corner_to_world(l, t),
        cell_corner_to_world(r, t),
        cell_corner_to_world(r, b),
        cell_corner_to_world(l, b),
    ]
}

/// 囲いの枠のスプライト（毎フレーム作り直す）。
#[derive(Component)]
pub struct EnclosureSprite;

/// 囲いの枠を描く（毎フレーム作り直す・保存しない）。
///
/// `Gizmos` では描けない——Bevy の 2D ギズモは `sort_key: FloatOrd(f32::INFINITY)` で必ず最前面に来て、
/// z も `depth_bias` も効かず枠が建物の上に乗る。辺の線（`rendering::traffic::rebuild_edges`）と同じく
/// スプライトで描き、z は地面と建物の間に置く（`ENCLOSURE_Z`）。
///
/// 概要では描かない——島は縮小して並べており、マス座標がそのままでは当たらない（docs/28 §8 の未決）。
// Bevy のシステム引数——束ねると読みにくくなるだけなので数を許す
#[allow(clippy::too_many_arguments)]
pub fn draw_enclosures(
    mut commands: Commands,
    existing: Query<Entity, With<EnclosureSprite>>,
    view: Res<super::board_view::BoardView>,
    city: Res<crate::play::design::city::CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    iac: Res<crate::play::design::document::IaCState>,
    drag: Res<crate::play::placement::DragState>,
    aim: Res<crate::play::placement::GhostAim>,
    forecast: Res<crate::play::placement::DropForecast>,
) {
    for e in &existing {
        commands.entity(e).despawn();
    }
    if !matches!(*view, super::board_view::BoardView::Region(_)) {
        return;
    }
    let shown = current(&city, &proj, &iac);
    // 断られるマスでは、落とし先の強調を出さない（docs/39 §4 の C）
    let is_refused = forecast.is_refused();
    // 落ちる先の枠を光らせる（docs/28 §4.2.2）——落とし先の判定と同じ `subnet_at` から引く
    let held = drag.0.as_ref().filter(|d| d.dragging);
    let target = allowed(is_refused, {
        // 枠ごと運ぶときは、どこへ下ろしても所属が変わらない（docs/72 §13.1）
        held.filter(|d| matches!(d.held, Held::Building(_)))
            .and_then(|d| d.hover)
            .and_then(|at| subnet_at(&shown, at))
            .map(|p| p.id.clone())
            // これから置く先も同じ白で光らせる（docs/36）。帯は窓で訊くまで決まらないので光らせない
            .or_else(
                || match placing_into(&shown, &enclosures_of(iac.resources()), &aim)? {
                    DropTarget::Subnet(id) => Some(id),
                    DropTarget::Band { .. } | DropTarget::Outside => None,
                },
            )
    });

    // 下りるマス（枠ごと運ぶときは、枠の大きさ）を縁取る——断られるなら赤（docs/39 §4 の C）、それ以外は落とし先の白（docs/72 順2）。
    // これから置くときの白は要らない（ゴーストがそのマスに出ている）
    let landing = |at| match held.map(|d| (&d.held, d.home)) {
        Some((Held::Frame(id), home)) => {
            let frame = shown.iter().find(|p| p.id == *id)?;
            Some(clamped(frame.rect.moved(home, at)))
        }
        _ => Some(CellRect::cell(at)),
    };
    if let Some(at) = forecast.now.as_ref().and_then(|f| f.at)
        && (is_refused || held.is_some())
        && let Some(rect) = landing(at)
    {
        let color = if is_refused { REFUSED } else { HIGHLIGHT };
        let c = corners(rect);
        for i in 0..4 {
            commands.spawn(line_sprite(c[i], c[(i + 1) % 4], color));
        }
    }

    for p in &shown {
        let c = corners(p.rect).map(|at| at + proj.frame_off(&p.id));
        let lit = target.as_ref() == Some(&p.id);
        let color = if lit { HIGHLIGHT } else { color_of(p.kind) };
        for i in 0..4 {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            // 線種で見分ける（docs/28 §4.7）——VPC は破線・Subnet は実線
            match p.kind {
                EnclosureKind::Vpc => dashed_segments(&mut commands, a, b, color),
                EnclosureKind::Subnet => {
                    commands.spawn(line_sprite(a, b, color));
                }
            }
        }
    }
}

/// 囲いの枠の z。地面（0.0）より上・辺（0.5）と建物（1.0+）より下——枠は地の模様である。
const ENCLOSURE_Z: f32 = 0.3;

/// 線の太さ。辺（`rendering::traffic`）より細くする。
const ENCLOSURE_WIDTH: f32 = 2.0;

/// 2点を結ぶ線1本ぶんのスプライト。
fn line_sprite(a: Vec2, b: Vec2, color: Color) -> impl Bundle {
    let delta = b - a;
    (
        crate::play::PlayScene,
        EnclosureSprite,
        Sprite {
            color,
            custom_size: Some(Vec2::new(delta.length(), ENCLOSURE_WIDTH)),
            ..default()
        },
        Transform::from_translation(((a + b) / 2.0).extend(ENCLOSURE_Z))
            .with_rotation(Quat::from_rotation_z(delta.y.atan2(delta.x))),
    )
}

/// 破線（VPC 用）。刻みは `input::wiring::DASH` を読む（写すと線種が揃わない）。
fn dashed_segments(commands: &mut Commands, a: Vec2, b: Vec2, color: Color) {
    let len = a.distance(b);
    if len <= f32::EPSILON {
        return;
    }
    let dir = (b - a) / len;
    let mut t = 0.0;
    while t < len {
        let e = (t + crate::play::input::wiring::DASH).min(len);
        commands.spawn(line_sprite(a + dir * t, a + dir * e, color));
        t = e + crate::play::input::wiring::DASH;
    }
}

/// 落ちる先の枠の色（§4.2.2）。白——黄（選択線）・緑・水色（ハンドル）と混同しない。
const HIGHLIGHT: Color = Color::srgb(1.0, 1.0, 1.0);

/// 断られるマスの色（docs/39 §4 の C）。既存の線の色と重ならない赤で、報せの失敗色
/// （`diagnostics::notice`）と揃えてある——同じ「駄目」を別の色で言わない。
const REFUSED: Color = Color::srgb(0.90, 0.47, 0.43);

/// いま描く囲い——枠・見出し・落とし先の判定が同じ答えを読むための1本
/// （別々に導くと、枠と名前がずれた場所に出る）。
///
/// 空の囲いの席は、`proj` が覚えているものから始める（docs/72 §7）。
pub fn current(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
) -> Vec<PlacedEnclosure> {
    now_shown(city, proj, iac).0.rects
}

/// 建物を `cells` へ動かしたときの、空の囲いの席と読み違えの数（docs/72 §11）。
///
/// 席は `from` から選び直す。覚えているものは渡さない——整列の結果を、それまでの動かし方で変えない。
pub(crate) fn if_moved(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    cells: &BTreeMap<sim_core::NodeId, (i32, i32)>,
    from: &Seating,
) -> (Seating, usize) {
    let (shown, occupied) = shown_with(city, proj, iac, cells, None, from);
    let misread = shown.misreadings(&occupied, Reading::FramesAndStrangers);
    (shown.seating, misread)
}

/// いまの盤面の読み違えの数（[`if_moved`] と同じ数え方）
pub(crate) fn misread_now(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
) -> usize {
    let (shown, occupied) = now_shown(city, proj, iac);
    shown.misreadings(&occupied, Reading::FramesAndStrangers)
}

/// いまの盤面で空の囲いが座る席。覚えるのは
/// [`board_view::project`](crate::play::rendering::board_view::project) と、整列
/// （`placement::arrange`）だけ。
pub(crate) fn seating_now(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
) -> Seating {
    now_shown(city, proj, iac).0.seating
}

/// 枠 `id` と一緒に動くもの（docs/72 §13）。いま見えていない枠は `None`。
///
/// 「この枠のもの」は、枠を描くのと同じ [`own_cells`] から取る——別に数えると、枠の中に見えるのに
/// 付いてこない建物が出る。
pub(crate) fn load_of(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    id: &LogicalId,
) -> Option<Load> {
    let (shown, _) = now_shown(city, proj, iac);
    let own = shown.own.get(id)?;
    let inside = shown.parents.iter().filter(|(_, vpc)| *vpc == id);
    let frames: BTreeSet<LogicalId> = inside.map(|(c, _)| c).chain([id]).cloned().collect();
    let nodes = (city.graph.nodes().iter())
        .filter(|n| proj.is_shown(n.id))
        .filter_map(|n| Some((n.id, proj.enclosure_cell(city, n.id)?)))
        .filter(|(_, cell)| own.contains(cell))
        .collect();
    let seats = (shown.seating.seats.into_iter())
        .filter(|(empty, _)| frames.contains(empty))
        .collect();
    Some(Load {
        nodes,
        seats,
        frames,
    })
}

fn now_shown(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
) -> (Shown, BTreeSet<(i32, i32)>) {
    let seats = proj.empty_seats.here();
    shown_with(city, proj, iac, &BTreeMap::new(), None, seats)
}

/// `moved` の建物がそのマスに居て、`into` の所属に変わったとして、`was` を前の席に描く囲いと、
/// 建物の居るマス
fn shown_with(
    city: &crate::play::design::city::CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    moved: &BTreeMap<sim_core::NodeId, (i32, i32)>,
    into: Option<(&LogicalId, &LogicalId)>,
    was: &Seating,
) -> (Shown, BTreeSet<(i32, i32)>) {
    // 仮位置は混ぜない（`enclosure_cell`・docs/59 §18.6）
    let cell_of = |id| {
        moved
            .get(&id)
            .copied()
            .or_else(|| proj.enclosure_cell(city, id))
    };
    let occupied: BTreeSet<(i32, i32)> = city
        .graph
        .nodes()
        .iter()
        .filter(|n| proj.is_shown(n.id))
        .filter_map(|n| cell_of(n.id))
        .collect();
    let shown = shown_of(
        iac.resources(),
        |id| {
            let node = iac.bindings.owner_of(id)?;
            proj.is_shown(node).then(|| cell_of(node))?
        },
        &occupied,
        into,
        was,
    );
    (shown, occupied)
}

/// 囲いの名前を出す（§2.1）。枠だけだと「どのVPCか」が読めない。
/// `draw_crossing_labels` と同じくカメラで画面座標へ落として egui で重ねる。
#[allow(clippy::too_many_arguments)]
pub fn draw_enclosure_labels(
    mut contexts: bevy_egui::EguiContexts,
    view: Res<super::board_view::BoardView>,
    city: Res<crate::play::design::city::CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    iac: Res<crate::play::design::document::IaCState>,
    aim: Res<crate::play::placement::GhostAim>,
    forecast: Res<crate::play::placement::DropForecast>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    panels: Res<crate::play::input::gesture::UiPanels>,
    mut labels: ResMut<crate::play::input::frame_grip::FrameLabels>,
) -> Result {
    // 描かないフレームに残すと、見えない名札を掴める
    labels.0.clear();
    if !matches!(*view, super::board_view::BoardView::Region(_)) {
        return Ok(());
    }
    let Ok((cam, cam_tf)) = camera.single() else {
        return Ok(());
    };
    let shown = current(&city, &proj, &iac);
    if shown.is_empty() {
        return Ok(());
    }
    // 枠を光らせる側と同じ1本を読み、断られるマスでは「・ここに配置」を出さない（docs/39 §4 の C）
    let placing = allowed(
        forecast.is_refused(),
        placing_into(&shown, &enclosures_of(iac.resources()), &aim),
    );
    // ワールドでのずれを、画面でのずれに直す
    let on_screen = |off: Vec2| {
        let to = |at: Vec2| cam.world_to_viewport(cam_tf, at.extend(0.0)).ok();
        (to(off).zip(to(Vec2::ZERO))).map_or(Vec2::ZERO, |(a, b)| a - b)
    };
    // 置き場所は `enclosure_labels::place` が決める——ここで重なりを計算すると、判定が2か所になる
    let mut wanted: Vec<super::enclosure_labels::Label> = Vec::with_capacity(shown.len());
    for p in &shown {
        let c = corners(p.rect);
        // 上辺の中央（角0と角1の間）／下辺の中央（角2と角3の間）
        let mid = |a: Vec2, b: Vec2| (a + b) / 2.0;
        let (Ok(top), Ok(bottom)) = (
            cam.world_to_viewport(cam_tf, mid(c[0], c[1]).extend(0.0)),
            cam.world_to_viewport(cam_tf, mid(c[2], c[3]).extend(0.0)),
        ) else {
            continue;
        };
        wanted.push(super::enclosure_labels::Label {
            id: p.id.clone(),
            kind: p.kind,
            top: (top.x, top.y),
            bottom: (bottom.x, bottom.y),
            // 狙っている枠にだけ字を足す（`aim_suffix`）
            text: format!(
                "{} {}{}",
                kind_word(p.kind),
                p.id.as_str(),
                placing
                    .as_ref()
                    .and_then(|t| aim_suffix(t, &p.id))
                    .unwrap_or("")
            ),
        });
    }

    let ctx = contexts.ctx_mut()?;
    // UI に隠れずに描ける領域（`gesture::board_area` の1本）
    let vp = ctx.viewport_rect();
    let board = crate::play::input::gesture::board_area(
        &panels.0,
        bevy::math::Rect::new(vp.min.x, vp.min.y, vp.max.x, vp.max.y),
    );
    let font = egui::FontId::proportional(11.0);
    let color_of = |id: &iac_core::cfn::LogicalId| {
        shown
            .iter()
            .find(|p| p.id == *id)
            .map(|p| match p.kind {
                EnclosureKind::Vpc => egui::Color32::from_rgb(150, 190, 255),
                EnclosureKind::Subnet => egui::Color32::from_rgb(120, 225, 195),
            })
            .unwrap_or(egui::Color32::GRAY)
    };
    egui::Area::new("enclosure_labels".into())
        .order(egui::Order::Middle)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            // パネルの前へ出さない（`board_view::draw_crossing_labels` と同じ）——動かさず切る
            ui.set_clip_rect(egui::Rect::from_min_max(
                egui::pos2(board.min.x, board.min.y),
                egui::pos2(board.max.x, board.max.y),
            ));
            // 幅は egui の実測を渡す（見積りだと字によってずれる）。`Painter` 越しにしか測れないのでここで測る
            let measure = |text: &str| {
                ui.painter()
                    .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
                    .size()
                    .x
            };
            let placed = super::enclosure_labels::place(&wanted, measure)
                .into_iter()
                .map(|p| {
                    let off = on_screen(proj.frame_off(&p.id));
                    p.moved((off.x, off.y))
                })
                .collect::<Vec<_>>();
            let plate = |r: super::enclosure_labels::ScreenRect| {
                egui::Rect::from_min_max(egui::pos2(r.min.0, r.min.1), egui::pos2(r.max.0, r.max.1))
                    .expand2(egui::vec2(3.0, 1.0))
            };
            for p in &placed {
                // 字の下に背板を敷く——Subnet のラベルは手前の背高の建物と重なり、字と絵が混ざる。
                // 建物を避けて動かすと自分の枠から離れるので、逃がさず敷く。
                // 矩形は `place` が決めたものを使う（重なり判定と描く場所を揃える）
                ui.painter()
                    .rect_filled(plate(p.rect), 2.0, egui::Color32::from_black_alpha(190));
                // 掴めるのは見えている背板だけ（docs/72 §13.3）
                let seen = plate(p.rect).intersect(ui.clip_rect());
                if seen.is_positive() {
                    let (min, max) = (seen.min, seen.max);
                    let rect = bevy::math::Rect::new(min.x, min.y, max.x, max.y);
                    labels.0.push((p.id.clone(), rect));
                }
                ui.painter().text(
                    egui::pos2(p.at.0, p.at.1),
                    egui::Align2::LEFT_BOTTOM,
                    &p.text,
                    font.clone(),
                    color_of(&p.id),
                );
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::design::city::CityGraph;
    use crate::play::design::document::IaCState;
    use crate::play::rendering::board_view::{BoardProjection, EmptySeats};
    use iac_core::cfn::{CfnValue, PropertyBag};
    use iac_core::{IaCProperties, IaCResource};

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

    // =========================================================================
    // 空の Subnet へ置けるか（docs/62「枠が狭くて弾かれる」）
    //
    // 陰性対照を必ず添える（利用者指定）——「全部通る」に倒しても気付けない検査にしない
    // =========================================================================

    /// VPC 1つ・Subnet 2つ（`Empty` は中身なし、`Used` に `Web1`）。
    fn one_vpc_two_subnets() -> (IaCProperties, BTreeMap<LogicalId, (i32, i32)>) {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
        for s in ["Empty", "Used"] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        p.insert(
            id("Web1"),
            res("AWS::EC2::Instance", &[("SubnetId", "Used")]),
        )
        .unwrap();
        let mut at = BTreeMap::new();
        at.insert(id("Web1"), (10, 10));
        (p, at)
    }

    /// これから置く建物の名前。素材の建物（`Web1`・`Web2`）と別の名前にする。
    const NEW_ONE: &str = "NewOne";

    /// 指定の Subnet へ [`NEW_ONE`] を1件足した正本。
    fn plus_instance(now: &IaCProperties, into: &str) -> IaCProperties {
        let mut planned = now.clone();
        planned
            .insert(
                id(NEW_ONE),
                res("AWS::EC2::Instance", &[("SubnetId", into)]),
            )
            .unwrap();
        planned
    }

    fn try_placing(
        now: &IaCProperties,
        planned: &IaCProperties,
        at: &BTreeMap<LogicalId, (i32, i32)>,
        cell: (i32, i32),
    ) -> Option<Clash> {
        let occupied: BTreeSet<(i32, i32)> = at.values().copied().collect();
        placing_worsens_clash(
            now,
            planned,
            &occupied,
            |i| at.get(i).copied(),
            &id(NEW_ONE),
            cell,
            &Seating::default(),
        )
    }

    /// VPC 1つ・Subnet 3つ（`EmptyA`/`EmptyB` は空、`Busy` に2つ）。
    /// サンドボックスでは「枠が狭い」状況が作れないので、空を2つ隣り合わせる。
    fn one_vpc_three_subnets() -> (IaCProperties, BTreeMap<LogicalId, (i32, i32)>) {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
        for s in ["EmptyA", "EmptyB", "Busy"] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        let mut at = BTreeMap::new();
        for (n, cell) in [("Web1", (10, 10)), ("Web2", (11, 10))] {
            p.insert(id(n), res("AWS::EC2::Instance", &[("SubnetId", "Busy")]))
                .unwrap();
            at.insert(id(n), cell);
        }
        (p, at)
    }

    /// EC2 を2つ持つ Subnet と、空の Subnet（同じ VPC）。建物を離すほど、空の席が取りにくくなる
    fn a_stretched_subnet(far: (i32, i32)) -> (IaCProperties, BTreeMap<LogicalId, (i32, i32)>) {
        let (mut p, mut at) = one_vpc_two_subnets();
        p.insert(
            id("Web2"),
            res("AWS::EC2::Instance", &[("SubnetId", "Used")]),
        )
        .unwrap();
        at.insert(id("Web1"), (6, 2));
        at.insert(id("Web2"), far);
        (p, at)
    }

    /// `at` のマスに EC2 が居る盤面と、論理 ID ごとの建物
    fn a_board(
        props: &IaCProperties,
        at: &BTreeMap<LogicalId, (i32, i32)>,
    ) -> (CityGraph, IaCState, BTreeMap<LogicalId, sim_core::NodeId>) {
        let (mut city, mut iac) = (CityGraph::default(), IaCState::default());
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::CfnTemplate);
        doc.resources = props.clone();
        iac.document = Some(doc);
        let nodes = at
            .iter()
            .map(|(id, cell)| {
                let node = city.place(sim_core::ServiceRef::new("ec2", "t3.micro"), *cell);
                iac.bindings.bind(node, vec![id.clone()]).unwrap();
                (id.clone(), node)
            })
            .collect();
        (city, iac, nodes)
    }

    /// 動かす前の可否は、動かした後の盤面で数えたのと同じになる。
    /// 元のマスを他人の建物と数えたままだと、そこを避けて席を選び、動かせるマスを断る
    #[test]
    fn the_judgement_sees_the_board_as_it_will_be_after_the_drop() {
        // 3つとも同じ Subnet で、`Web2` を隅から隅へ動かした後——席は動かす前に選んだもの
        let (mut crowded, mut start) = a_stretched_subnet((5, 16));
        crowded
            .insert(
                id("Web3"),
                res("AWS::EC2::Instance", &[("SubnetId", "Used")]),
            )
            .unwrap();
        start.insert(id("Web1"), (16, 12));
        start.insert(id("Web3"), (24, 17));
        let mut later = start.clone();
        later.insert(id("Web3"), (1, 1));

        let still = |(props, at): (IaCProperties, BTreeMap<_, _>)| (props, at.clone(), at);
        for (props, start, at) in [
            still(one_vpc_two_subnets()),
            still(one_vpc_three_subnets()),
            still(a_stretched_subnet((20, 12))),
            (crowded, start, later),
        ] {
            // 席は `start` で選び、そこから `at` へ動かした後まで持ち越す
            let seated = |at: &BTreeMap<_, _>, was: Seating| {
                let (city, iac, nodes) = a_board(&props, at);
                let mut proj = BoardProjection::default();
                proj.empty_seats = EmptySeats::remembering(was);
                proj.empty_seats = EmptySeats::remembering(seating_now(&city, &proj, &iac));
                (city, iac, nodes, proj)
            };
            let (.., first) = seated(&start, Seating::NONE);
            let (city, iac, nodes, proj) = seated(&at, first.empty_seats.here().clone());
            let count = |city: &CityGraph| {
                let (shown, occupied) = now_shown(city, &proj, &iac);
                shown.misreadings(&occupied, Reading::Frames)
            };
            let now = count(&city);
            for (who, node) in &nodes {
                for cell in (0..GRID_W).flat_map(|x| (0..GRID_H).map(move |y| (x, y))) {
                    if at.values().any(|c| *c == cell) {
                        continue;
                    }
                    let said = worsening_clash(&Moved::of(
                        &city,
                        &proj,
                        &iac,
                        &Load::building(*node, cell),
                        None,
                    ));
                    let (mut moved, ..) = a_board(&props, &at);
                    moved.pos.insert(*node, cell);
                    let then = count(&moved);
                    assert_eq!(
                        said.is_some(),
                        then > now,
                        "{who} を {cell:?} へ: 動かす前の答え {said:?}・後の読み違え {now} → {then}"
                    );
                }
            }
        }
    }

    /// きれいに座れる所が無いときは、隣の枠に重なるより、盤面の縁で削れるほうを選ぶ
    /// ——重なると、そこへ動かすこと自体を断ることになる
    #[test]
    fn with_no_clean_seat_a_frame_is_clipped_rather_than_overlapping() {
        for far in [(29, 12), (28, 15), (25, 14)] {
            let (props, at) = a_stretched_subnet(far);
            let occupied: BTreeSet<(i32, i32)> = at.values().copied().collect();
            let s = shown_of(
                &props,
                |i| at.get(i).copied(),
                &occupied,
                None,
                &Seating::NONE,
            );
            assert_eq!(
                clashing_pairs(&s.rects, &s.parents),
                BTreeSet::new(),
                "{far:?}: 空の枠が隣と重なっている"
            );
        }
    }

    /// 空の Subnet が隣り合っていても置ける（docs/62 の再現を狙う）。
    /// 隣り合う空の枠は席が近く、置くともう一方とぶつかりうる——そこが「狭い」の正体かを見る。
    #[test]
    fn an_empty_subnet_next_to_another_empty_one_still_accepts_a_building() {
        let (now, at) = one_vpc_three_subnets();
        let planned = plus_instance(&now, "EmptyA");
        let occupied: BTreeSet<(i32, i32)> = at.values().copied().collect();
        let shown = shown_of(
            &now,
            |i| at.get(i).copied(),
            &occupied,
            None,
            &Seating::default(),
        );
        // 前提: 空が2つとも出ている
        for who in ["EmptyA", "EmptyB"] {
            assert!(
                shown.rects.iter().any(|r| r.id == id(who)),
                "前提: {who} が盤面に出ていない"
            );
        }
        let seat = shown
            .rects
            .iter()
            .find(|r| r.id == id("EmptyA"))
            .expect("EmptyA が出ていない")
            .rect;
        for (what, cell) in [
            ("中央", (seat.min.0 + 1, seat.min.1 + 1)),
            ("縁", (seat.min.0, seat.min.1)),
        ] {
            let verdict = try_placing(&now, &planned, &at, cell);
            assert!(
                verdict.is_none(),
                "⚠️ **隣り合う空の Subnet の{what}へ置けない**（docs/62 の再現）: {verdict:?}"
            );
        }
    }

    /// 中身のある Subnet の隣へ置くのは通る（陰性対照①——門が「全部拒否」に倒れていない）。
    #[test]
    fn placing_next_to_an_existing_building_is_allowed() {
        let (now, at) = one_vpc_two_subnets();
        let planned = plus_instance(&now, "Used");
        assert_eq!(
            try_placing(&now, &planned, &at, (11, 10)),
            None,
            "⚠️ **同じ Subnet の隣に置けない**——この門は置くこと自体を塞いでいる"
        );
    }

    /// 空の Subnet へ置くことを、枠の拡張だけを理由に拒否しない（契約）。
    ///
    /// 空の Subnet の枠は席から、中身が入ると中身から導かれるので、置けば枠は必ず動く。
    /// 断ってよいのは読み違いが増えるときだけ（陰性対照②）——動いただけで断ると、空の Subnet は
    /// 永久に空のまま。docs/62 の「枠が狭くて弾かれる」はこの門では起きていない（2026-08-28 調査）。
    #[test]
    fn an_empty_subnet_is_not_refused_just_because_its_frame_grows() {
        let (now, at) = one_vpc_two_subnets();
        let planned = plus_instance(&now, "Empty");
        // 空の Subnet の席は `empty_seats` が決めるので、席を引いてからその枠の中を狙う
        let occupied: BTreeSet<(i32, i32)> = at.values().copied().collect();
        let shown = shown_of(
            &now,
            |i| at.get(i).copied(),
            &occupied,
            None,
            &Seating::default(),
        );
        let seat = shown
            .rects
            .iter()
            .find(|r| r.id == id("Empty"))
            .expect("空の Subnet が出ていない")
            .rect;
        let inside = (seat.min.0 + 1, seat.min.1 + 1);
        let verdict = try_placing(&now, &planned, &at, inside);
        assert!(
            verdict.is_none(),
            "⚠️ **枠が動いたことだけを理由に断っている**——\
             **空の Subnet が永久に空のままになる**: {verdict:?}"
        );
    }

    /// 兄弟 Subnet の枠へ食い込む配置は、引き続き断る（陰性対照②——門を緩めすぎていない）。
    #[test]
    fn placing_that_really_collides_with_a_sibling_is_still_refused() {
        let (now, mut at) = one_vpc_two_subnets();
        // 兄弟の中身と同じマス——`Empty` の中身にすると、2つの Subnet の枠が同じマスを取り合う
        let planned = plus_instance(&now, "Empty");
        at.insert(id(NEW_ONE), (10, 10));
        let verdict = try_placing(&now, &planned, &at, (10, 10));
        assert!(
            verdict.is_some(),
            "⚠️ **兄弟と同じマスを取り合う配置が通っている**——囲いの読み違いが増える"
        );
    }

    /// 親 VPC の中で枠が伸びるだけなら、断らない（陰性対照③。`Reading::Frames` の理由）。
    #[test]
    fn growing_a_frame_inside_its_parent_is_not_refused() {
        let (now, at) = one_vpc_two_subnets();
        let planned = plus_instance(&now, "Used");
        // 既存の中身から2マス離す——枠は伸びるが、兄弟とは重ならない
        assert_eq!(
            try_placing(&now, &planned, &at, (12, 10)),
            None,
            "⚠️ **枠が伸びるだけで断っている**——置ける場所が無くなる"
        );
    }

    // =========================================================================
    // 「自分のもの」の表そのもの（`own_cells` を直に見る）
    // =========================================================================

    /// 「自分のもの」の表を直接固定する。`misreadings` は差で判定し、VPC の矩形は自分のものを
    /// 常に含むので、VPC 側を空にしても増減に現れない（`own_cells` の VPC 側を潰す変異が
    /// 席決めの試験を素通りした）。
    #[test]
    fn the_table_of_what_each_enclosure_owns() {
        let vpc = |name: &str| Enclosure {
            id: id(name),
            kind: EnclosureKind::Vpc,
            parent: None,
        };
        let subnet = |name: &str, parent: &str| Enclosure {
            id: id(name),
            kind: EnclosureKind::Subnet,
            parent: Some(id(parent)),
        };
        let here = [
            vpc("VpcA"),
            vpc("VpcB"),
            subnet("SubnetA", "VpcA"),
            subnet("SubnetB", "VpcB"),
        ];
        // `SubnetA` に1台・`SubnetB`（別の VPC）に1台
        let cells: BTreeMap<LogicalId, Vec<(i32, i32)>> =
            [(id("SubnetA"), vec![WEB_A]), (id("SubnetB"), vec![WEB_B])]
                .into_iter()
                .collect();
        // `VpcA` 直下の VpcOnly 建物（ALB の `Subnets` 配列・§4.8）
        let vpc_cells: BTreeMap<LogicalId, Vec<(i32, i32)>> =
            [(id("VpcA"), vec![ALB_A])].into_iter().collect();

        let own = own_cells(&here, &cells, &vpc_cells);
        let mine = |name: &str| own.get(&id(name)).expect("表に無い").clone();

        // ① VPC は配下 Subnet 所属の建物を自分のものにする
        assert!(
            mine("VpcA").contains(&WEB_A),
            "VpcA が配下 SubnetA の建物 {WEB_A:?} を自分のものにしていない"
        );
        // ② VPC は同一 VPC の VpcOnly 建物を自分のものにする（§4.8）
        assert!(
            mine("VpcA").contains(&ALB_A),
            "VpcA が VpcOnly の建物 {ALB_A:?} を自分のものにしていない"
        );
        // ③ Subnet は VpcOnly 建物を自分のものにしない——`Subnets`（配列）は単一の Subnet 所属ではない（docs/28 §4.2.4）
        assert!(
            !mine("SubnetA").contains(&ALB_A),
            "SubnetA が VpcOnly の建物 {ALB_A:?} を自分のものにしている"
        );
        // ④ VPC の外・Loose の建物は自分のものではない
        assert!(
            !mine("VpcA").contains(&WEB_B),
            "VpcA が別の VPC の建物 {WEB_B:?} を自分のものにしている"
        );
        assert!(
            !mine("VpcA").contains(&LOOSE),
            "VpcA がどこにも属さない建物 {LOOSE:?} を自分のものにしている"
        );
        assert!(
            !mine("SubnetA").contains(&LOOSE),
            "SubnetA がどこにも属さない建物 {LOOSE:?} を自分のものにしている"
        );

        // Subnet はその単一 Subnet の中身だけ（過不足なく）
        assert_eq!(mine("SubnetA"), [WEB_A].into_iter().collect());
        assert_eq!(mine("SubnetB"), [WEB_B].into_iter().collect());
        // VPC はその2つだけ（別 VPC の中身を吸い上げない）
        assert_eq!(mine("VpcA"), [WEB_A, ALB_A].into_iter().collect());
        assert_eq!(mine("VpcB"), [WEB_B].into_iter().collect());
    }

    /// `SubnetA` の中身／`VpcA` 直下の VpcOnly 建物／別 VPC の中身／どこにも属さない建物。
    const WEB_A: (i32, i32) = (1, 1);
    const ALB_A: (i32, i32) = (2, 2);
    const WEB_B: (i32, i32) = (9, 9);
    const LOOSE: (i32, i32) = (5, 5);

    /// VPC 1つ・Subnet 2つ（A に EC2 が1台・B は空）。
    fn doc() -> IaCProperties {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        for s in ["SubnetA", "SubnetB"] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubnetA")]),
        )
        .unwrap();
        p
    }

    fn rect_of(got: &[PlacedEnclosure], name: &str) -> Option<CellRect> {
        got.iter().find(|p| p.id == id(name)).map(|p| p.rect)
    }

    /// 中身がこの地面に映っていれば出す。
    #[test]
    fn an_enclosure_whose_contents_are_here_is_drawn() {
        let got = visible(
            &doc(),
            |i| (*i == id("Web")).then_some((4, 4)),
            &[(4, 4)].into(),
        );
        assert_eq!(
            rect_of(&got, "SubnetA"),
            Some(CellRect {
                min: (3, 3),
                max: (5, 5)
            }),
        );
        // VPC も一緒に出る（子だけ出ると入れ子が読めない）
        assert!(rect_of(&got, "Vpc").is_some());
    }

    /// 中身が別の地面に在るなら出さない（docs/28 §1）——出すと、東京の VPC がバージニアにも描かれる。
    #[test]
    fn an_enclosure_whose_contents_live_elsewhere_is_not_drawn() {
        // 「どれも映っていない」＝ `shown_cell` が常に `None`
        let got = visible(&doc(), |_| None, &BTreeSet::new());
        assert_eq!(
            rect_of(&got, "SubnetA"),
            None,
            "別の地面の Subnet が出ている"
        );
        // 空の Subnet は出る（どの地面にも属さないため・§2.1.4「消すより出す」）
        assert!(rect_of(&got, "SubnetB").is_some());
        // 出す Subnet（空の `SubnetB`）を持つので VPC も出る（§2.1.4・2026-08-31 利用者判断）
        // ——出さないと、空の Subnet が親無しで浮く
        assert!(
            rect_of(&got, "Vpc").is_some(),
            "⚠️ **出す Subnet を持つのに VPC が出ていない**——\
             空の Subnet が親無しで浮く（docs/28 §2.1.4・docs/62）"
        );
    }

    /// 空の囲いを建物に重ねない——重ねると所属を誤って読ませる。
    #[test]
    fn an_empty_enclosure_does_not_sit_on_a_building() {
        let occupied: BTreeSet<(i32, i32)> =
            (1..4).flat_map(|x| (1..4).map(move |y| (x, y))).collect();
        let got = visible(&doc(), |i| (*i == id("Web")).then_some((8, 4)), &occupied);
        let empty = rect_of(&got, "SubnetB").unwrap();
        for at in &occupied {
            assert!(
                !empty.contains(*at),
                "空の Subnet が建物のマス {at:?} に重なっている"
            );
        }
    }

    /// 枠はマスの外側の角を通る（中心どうしを結ぶと縁の建物の上に線が乗る）。
    /// 投影は `cell_corner_to_world` の1本なので、中心が4隅の真ん中に来ることで確かめる。
    #[test]
    fn the_outline_runs_outside_the_cells_not_through_their_centres() {
        let one = CellRect::cell((3, 5));
        let c = corners(one);
        let mid = (c[0] + c[1] + c[2] + c[3]) / 4.0;
        let centre = crate::play::design::city::cell_to_world((3, 5));
        assert!(
            mid.distance(centre) < 0.001,
            "枠の中心がマスの中心とずれている: {mid:?} vs {centre:?}"
        );
        // 4隅が潰れていない（半マス外へ出ている）
        assert!(c[0].distance(c[2]) > 1.0 && c[1].distance(c[3]) > 1.0);
    }

    /// 重なった Subnet は面積が最小のものを採る（docs/28 §4.2.2）。
    #[test]
    fn the_smallest_subnet_wins_where_rects_overlap() {
        let big = PlacedEnclosure {
            id: id("Big"),
            kind: EnclosureKind::Subnet,
            rect: CellRect {
                min: (0, 0),
                max: (9, 9),
            },
        };
        let small = PlacedEnclosure {
            id: id("Small"),
            kind: EnclosureKind::Subnet,
            rect: CellRect {
                min: (2, 2),
                max: (4, 4),
            },
        };
        let shown = [big.clone(), small.clone()];
        assert_eq!(subnet_at(&shown, (3, 3)).unwrap().id, id("Small"));
        // 小さい方の外なら大きい方
        assert_eq!(subnet_at(&shown, (8, 8)).unwrap().id, id("Big"));
        // どれにも入っていない
        assert_eq!(subnet_at(&shown, (20, 20)), None);
    }

    /// 同面積なら `LogicalId` 順——省くと、同点のときにフレームごとに違う枠が光る。
    #[test]
    fn a_tie_is_broken_by_logical_id() {
        let mk = |name: &str, x: i32| PlacedEnclosure {
            id: id(name),
            kind: EnclosureKind::Subnet,
            rect: CellRect {
                min: (x, 0),
                max: (x + 3, 3),
            },
        };
        // 重なる同面積の2つ（B が先に並んでいても A が選ばれる）
        let shown = [mk("Bee", 0), mk("Ant", 0)];
        assert_eq!(subnet_at(&shown, (1, 1)).unwrap().id, id("Ant"));
        // 並びを入れ替えても同じ答え
        let flipped = [mk("Ant", 0), mk("Bee", 0)];
        assert_eq!(subnet_at(&flipped, (1, 1)).unwrap().id, id("Ant"));
    }

    /// VPC には落とせない——所属は常に Subnet。
    #[test]
    fn a_vpc_is_never_a_drop_target() {
        let vpc = PlacedEnclosure {
            id: id("Vpc"),
            kind: EnclosureKind::Vpc,
            rect: CellRect {
                min: (0, 0),
                max: (9, 9),
            },
        };
        assert_eq!(
            subnet_at(&[vpc], (3, 3)),
            None,
            "VPC が落とし先になっている"
        );
    }

    /// 矩形が盤面の外（`GLOBAL` 帯）へはみ出さない（`clamped` の理由）。
    #[test]
    fn no_rect_reaches_outside_the_board() {
        // 原点の建物（余白を足すと負へはみ出す位置）
        let got = visible(
            &doc(),
            |i| (*i == id("Web")).then_some((0, 0)),
            &[(0, 0)].into(),
        );
        for p in &got {
            assert!(
                p.rect.min.0 >= 0 && p.rect.min.1 >= 0,
                "{:?} が盤面の外（GLOBAL 帯側）へ出ている: {:?}",
                p.id,
                p.rect
            );
            assert!(
                p.rect.max.0 < GRID_W && p.rect.max.1 < GRID_H,
                "{:?} が盤面の外（右下）へ出ている: {:?}",
                p.id,
                p.rect
            );
        }
    }

    /// 盤面へ切り詰めても、建物が囲いの外へ出ない——削れてよいのは余白だけ。
    /// 中身が外に出ると、正本では属しているのに画面では外に居る嘘になる。
    #[test]
    fn clamping_never_pushes_a_building_out_of_its_enclosure() {
        // 四隅——切り詰めが効く場所すべてで確かめる
        for at in [
            (0, 0),
            (GRID_W - 1, 0),
            (0, GRID_H - 1),
            (GRID_W - 1, GRID_H - 1),
        ] {
            let got = visible(&doc(), |i| (*i == id("Web")).then_some(at), &[at].into());
            let subnet = got
                .iter()
                .find(|p| p.id == id("SubnetA"))
                .unwrap_or_else(|| panic!("{at:?} で Subnet の矩形が消えた"));
            assert!(
                subnet.rect.contains(at),
                "{at:?} の建物が Subnet の外へ出た: {:?}",
                subnet.rect
            );
            let vpc = got
                .iter()
                .find(|p| p.id == id("Vpc"))
                .expect("VPC が消えた");
            assert!(
                vpc.rect.contains(at),
                "{at:?} の建物が VPC の外へ出た: {:?}",
                vpc.rect
            );
        }
    }

    /// 空の囲いが、他の Subnet の矩形に食い込まない——食い込むと、入れ子に見えて誰かの中に在るように読める。
    #[test]
    fn an_empty_enclosure_does_not_overlap_another_enclosure() {
        let got = visible(
            &doc(),
            |i| (*i == id("Web")).then_some((3, 3)),
            &[(3, 3)].into(),
        );
        let empty = got.iter().find(|p| p.id == id("SubnetB")).unwrap().rect;
        // 親の VPC が含むのは正しい。見るのは他の Subnet と重なっていないかだけ
        for other in got
            .iter()
            .filter(|p| p.kind == EnclosureKind::Subnet && p.id != id("SubnetB"))
        {
            for y in empty.min.1..=empty.max.1 {
                for x in empty.min.0..=empty.max.0 {
                    assert!(
                        !other.rect.contains((x, y)),
                        "空の Subnet が {:?} の矩形 {:?} に食い込んでいる（{:?}）",
                        other.id,
                        other.rect,
                        empty
                    );
                }
            }
        }
    }

    /// VPC 2つ・それぞれに Subnet 1つ（どちらも空）。盤面の建物を全部消したときの形。
    fn two_empty_vpcs() -> IaCProperties {
        let mut p = IaCProperties::new();
        for v in ["VpcA", "VpcB"] {
            p.insert(id(v), IaCResource::new("AWS::EC2::VPC")).unwrap();
        }
        for (s, v) in [("SubnetA", "VpcA"), ("SubnetB", "VpcB")] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", v)]))
                .unwrap();
        }
        p
    }

    /// 空の Subnet の席は、親の VPC まで含めて重ならない（`empty_seats` が最終レイアウトで判定する理由）。
    #[test]
    fn the_vpcs_of_two_empty_subnets_do_not_overlap() {
        let got = visible(&two_empty_vpcs(), |_| None, &BTreeSet::new());
        let a = rect_of(&got, "VpcA").expect("VpcA の矩形が無い");
        let b = rect_of(&got, "VpcB").expect("VpcB の矩形が無い");
        assert!(
            !overlaps(a, b),
            "空の Subnet しか無いのに VpcA {a:?} と VpcB {b:?} の枠が重なっている"
        );
        // 隣り合うだけでも破線が交差して見える（§4.5）——`VPC_GAP` ぶん離す
        assert!(
            !overlaps(a.grown(VPC_GAP), b),
            "VpcA {a:?} と VpcB {b:?} が隣接している（破線が交差して見える）"
        );
    }

    /// 空の Subnet を持つ VPC は、自分の席を訊かない——席は子の矩形から決まる。
    /// 訊く側と使う側の並びが1つずれると、VPC が別の VPC のために選ばれた席に座る。
    #[test]
    fn a_vpc_that_wraps_an_empty_subnet_does_not_take_a_seat_of_its_own() {
        let mut p = two_empty_vpcs();
        // VpcB から Subnet を外す——VpcB だけが自分で席を訊く形にする
        p.remove(&id("SubnetB"));
        let got = visible(&p, |_| None, &BTreeSet::new());
        let a = rect_of(&got, "VpcA").expect("VpcA の矩形が無い");
        let b = rect_of(&got, "VpcB").expect("VpcB の矩形が無い");
        assert!(
            !overlaps(a.grown(VPC_GAP), b),
            "空の Subnet を持つ VpcA {a:?} と、Subnet の無い VpcB {b:?} が重なっている"
        );
    }

    /// 同じ VPC の中に、空の `SubnetA` と、兄弟の `SubnetSib`（`WebSib` が居る）と、
    /// `Subnets` 配列で持つ `AlbA`（VpcOnly・§4.8）。
    fn one_vpc_with_an_empty_subnet() -> IaCProperties {
        let mut p = IaCProperties::new();
        p.insert(id("VpcA"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        for s in ["SubnetA", "SubnetSib"] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", "VpcA")]))
                .unwrap();
        }
        p.insert(
            id("WebSib"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubnetSib")]),
        )
        .unwrap();
        let mut alb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".to_string(),
            CfnValue::List(vec![CfnValue::reference("SubnetSib").unwrap()]),
        );
        alb.properties = Some(bag);
        p.insert(id("AlbA"), alb).unwrap();
        p
    }

    /// 「他人」は囲いの種類ごとに違う（`own_cells` の表）。空の Subnet は同じ VPC の ALB も兄弟の EC2 も
    /// 囲わないが、その VPC の枠は両方を囲ってよい。`AlbA` は Subnet の矩形を持たない（VpcOnly）ので、
    /// 重なりの判定では捕まらず、`strangers` でしか止められない。
    #[test]
    fn an_empty_subnet_excludes_its_own_vpcs_buildings_but_the_vpc_keeps_them() {
        // 走査は左上から——`AlbA` を左上に置き、そこが選ばれないことを見る
        let cells: BTreeMap<&str, (i32, i32)> = [("AlbA", (1, 1)), ("WebSib", (10, 10))]
            .into_iter()
            .collect();
        let occupied: BTreeSet<(i32, i32)> = cells.values().copied().collect();
        let got = visible(
            &one_vpc_with_an_empty_subnet(),
            |i| cells.get(i.as_str()).copied(),
            &occupied,
        );

        // 空の Subnet は、同じ VPC の建物であっても囲わない
        let s = rect_of(&got, "SubnetA").expect("SubnetA の矩形が無い");
        for (who, at) in &cells {
            assert!(
                !s.contains(*at),
                "空の SubnetA {s:?} が {who} {at:?} を囲っている（属していないのに属して見える）"
            );
        }
        // 兄弟の Subnet も、自分の中身以外を囲わない
        let sib = rect_of(&got, "SubnetSib").expect("SubnetSib の矩形が無い");
        assert!(
            !sib.contains(cells["AlbA"]),
            "SubnetSib {sib:?} が VpcOnly の AlbA を囲っている（Subnets 配列は Subnet 所属ではない）"
        );

        // VPC の枠は両方を囲ってよい——「建物をすべて避ける」と直し過ぎると、自分の子から離れた VPC になる
        let v = rect_of(&got, "VpcA").expect("VpcA の矩形が無い");
        for (who, at) in &cells {
            assert!(
                v.contains(*at),
                "VpcA {v:?} が自分のもの {who} {at:?} を囲っていない"
            );
        }
    }

    /// VpcA（空の SubnetA だけ）と VpcB（中身あり）と、他人の建物3種。
    ///
    /// | 建物 | どういう他人か |
    /// |---|---|
    /// | `WebB` | 別の VPC の Subnet の中身 |
    /// | `AlbB` | `Subnets` 配列で持つ（VpcOnly・§4.8） |
    /// | `Loose` | どの囲いにも属さない |
    fn strangers_doc() -> IaCProperties {
        let mut p = IaCProperties::new();
        for v in ["VpcA", "VpcB"] {
            p.insert(id(v), IaCResource::new("AWS::EC2::VPC")).unwrap();
        }
        for (s, v) in [("SubnetA", "VpcA"), ("SubnetB", "VpcB")] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", v)]))
                .unwrap();
        }
        p.insert(
            id("WebB"),
            res("AWS::EC2::Instance", &[("SubnetId", "SubnetB")]),
        )
        .unwrap();
        // `Subnets` は配列——どの Subnet の中身でもないが VpcB には居る
        let mut alb = IaCResource::new("AWS::ElasticLoadBalancingV2::LoadBalancer");
        let mut bag = PropertyBag::new();
        bag.insert(
            "Subnets".to_string(),
            CfnValue::List(vec![CfnValue::reference("SubnetB").unwrap()]),
        );
        alb.properties = Some(bag);
        p.insert(id("AlbB"), alb).unwrap();
        // どの囲いにも属さない（パレットで置いたばかりの建物と同じ形）
        p.insert(id("Loose"), IaCResource::new("AWS::EC2::Instance"))
            .unwrap();
        p
    }

    /// 空の Subnet の親 VPC が、他人の建物を囲わない（`strangers` の理由）。
    #[test]
    fn the_vpc_of_an_empty_subnet_does_not_swallow_strangers() {
        let cells: BTreeMap<&str, (i32, i32)> = [
            // 走査は左上からなので、他人を左上へ置く（避けるしかない配置）
            ("Loose", (2, 2)),
            ("WebB", (6, 2)),
            ("AlbB", (8, 2)),
        ]
        .into_iter()
        .collect();
        let occupied: BTreeSet<(i32, i32)> = cells.values().copied().collect();
        let got = visible(
            &strangers_doc(),
            |i| cells.get(i.as_str()).copied(),
            &occupied,
        );

        let a = rect_of(&got, "VpcA").expect("VpcA の矩形が無い");
        for (who, at) in &cells {
            assert!(
                !a.contains(*at),
                "VpcA {a:?} が他人の建物 {who} {at:?} を囲っている（所属の嘘表示）"
            );
        }
        // 空の Subnet 自身も囲わない
        let s = rect_of(&got, "SubnetA").expect("SubnetA の矩形が無い");
        for (who, at) in &cells {
            assert!(
                !s.contains(*at),
                "SubnetA {s:?} が他人の建物 {who} {at:?} を囲っている"
            );
        }
    }

    /// 空の囲いでも、親の VPC が子を四方から囲って見える（docs/28 §2.1.4。`clipped_count` の理由）。
    #[test]
    fn the_vpc_of_an_empty_subnet_visibly_surrounds_it() {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        p.insert(id("Empty"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
            .unwrap();
        let got = visible(&p, |_| None, &BTreeSet::new());
        let v = rect_of(&got, "Vpc").expect("VPC の矩形が無い");
        let s = rect_of(&got, "Empty").expect("Subnet の矩形が無い");
        assert!(
            v.min.0 < s.min.0 && v.min.1 < s.min.1 && v.max.0 > s.max.0 && v.max.1 > s.max.1,
            "VPC {v:?} が Subnet {s:?} を囲っているように見えない（辺か角を共有している）"
        );
    }

    /// 同じ盤面からは同じ矩形——毎フレーム導出しても画面が踊らない。
    #[test]
    fn the_same_board_gives_the_same_rects() {
        let cell = |i: &LogicalId| (*i == id("Web")).then_some((4, 4));
        let occ: BTreeSet<(i32, i32)> = [(4, 4)].into();
        assert_eq!(visible(&doc(), cell, &occ), visible(&doc(), cell, &occ));
    }

    /// 盤面が埋まっていても落ちない（空きマスが1つも無い）。
    #[test]
    fn a_full_board_still_draws_without_panicking() {
        let occupied: BTreeSet<(i32, i32)> = (0..GRID_W)
            .flat_map(|x| (0..GRID_H).map(move |y| (x, y)))
            .collect();
        let got = visible(&doc(), |_| None, &occupied);
        assert!(!got.is_empty());
    }

    // =========================================================================
    // 確認の最中に枠が動かない（docs/62）。字面の番人（`current` が `enclosure_cell` を使う）とは別に、
    // 実際に枠が動かないことを振る舞いで見る（docs/59 §18.14）
    // =========================================================================

    /// 枠外の EC2（`SubnetId` を書いていない）と、VPC 1つ・Subnet 1つ（docs/62 の状況）。
    fn an_ec2_outside_a_vpc() -> (
        crate::play::design::city::CityGraph,
        crate::play::design::document::IaCState,
        sim_core::NodeId,
    ) {
        use crate::play::design::city::CityGraph;
        use sim_core::ServiceRef;

        let mut props = IaCProperties::new();
        props.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
        props
            .insert(id("Sub"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
            .unwrap();
        // VPC の中に1つ建物を置く——でないと、この地面に枠が出ない
        props
            .insert(
                id("Inside"),
                res("AWS::EC2::Instance", &[("SubnetId", "Sub")]),
            )
            .unwrap();
        // 動かすほうは、どこにも属していない
        props
            .insert(id("Outside"), res("AWS::EC2::Instance", &[]))
            .unwrap();

        let mut city = CityGraph::default();
        let region = Some("ap-northeast-1".to_string());
        let inside = city
            .graph
            .add_node_in(ServiceRef::new("ec2", "t3.micro"), region.clone());
        let outside = city
            .graph
            .add_node_in(ServiceRef::new("ec2", "t3.micro"), region);
        city.pos.insert(inside, (3, 3));
        // 枠から離れたところ——混ざれば外接矩形が伸びるので、動けば分かる
        city.pos.insert(outside, (12, 12));

        let mut iac = crate::play::design::document::IaCState::default();
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::CfnTemplate);
        doc.resources = props;
        iac.document = Some(doc);
        iac.bindings.bind(inside, vec![id("Inside")]).unwrap();
        iac.bindings.bind(outside, vec![id("Outside")]).unwrap();
        (city, iac, outside)
    }

    /// 全部映す射影（`shown = None` が既定。絞り込みはこの試験の主題ではない）。
    fn projection_showing_everything() -> crate::play::rendering::board_view::BoardProjection {
        crate::play::rendering::board_view::BoardProjection::default()
    }

    fn rects(shown: &[PlacedEnclosure]) -> Vec<(String, CellRect)> {
        let mut v: Vec<(String, CellRect)> =
            shown.iter().map(|p| (p.id.to_string(), p.rect)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// `SubnetId` を訊いている最中に、囲いの枠が動かない（docs/62）——動くと何を承認するのか読めない。
    /// 建物のほうは落とした先に見えてよい（docs/59 §18.6）。
    #[test]
    fn the_frames_do_not_move_while_the_confirmation_is_open() {
        let (city, iac, outside) = an_ec2_outside_a_vpc();
        let mut proj = projection_showing_everything();
        let before = rects(&current(&city, &proj, &iac));
        assert!(
            !before.is_empty(),
            "⚠️ **枠が1つも出ていない**——この試験は何も見ていない"
        );

        // 確認を開いた状態——仮位置だけが Subnet の中を指す
        proj.pending_move = Some((outside, (3, 4)));

        assert_eq!(
            rects(&current(&city, &proj, &iac)),
            before,
            "⚠️ **確認の最中に囲いの枠が動いた**——\
             キャンセルするつもりの人が、もう変わった画面を見ている"
        );
    }

    /// 囲いの中の建物を動かす確認でも、枠は確定した位置で描く（docs/71 R3-2）。
    /// 上の試験は属していない建物を動かすので、仮位置を混ぜる変異で鳴らない。枠の中身を遠くへ落とす
    #[test]
    fn the_frame_of_the_moving_building_stays_too() {
        let (city, iac, _outside) = an_ec2_outside_a_vpc();
        let inside = iac
            .bindings
            .owner_of(&id("Inside"))
            .expect("Inside が盤面に在る");
        let mut proj = projection_showing_everything();
        let before = rects(&current(&city, &proj, &iac));

        proj.pending_move = Some((inside, (13, 3)));

        assert_eq!(
            rects(&current(&city, &proj, &iac)),
            before,
            "⚠️ **確認の最中に、動かしている建物の枠が仮位置へ伸びた**"
        );
    }

    /// 空の Subnet の枠も、確認の最中に逃げない——空の枠は建物の居るマスを避けるので、
    /// 仮位置を「居るマス」に数えると落とした先から枠が逃げる
    #[test]
    fn an_empty_frame_does_not_dodge_the_provisional_drop() {
        let (city, mut iac, outside) = an_ec2_outside_a_vpc();
        iac.document
            .as_mut()
            .unwrap()
            .resources
            .insert(id("EmptySub"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
            .unwrap();
        let mut proj = projection_showing_everything();
        let before = rects(&current(&city, &proj, &iac));
        let empty = before
            .iter()
            .find(|(name, _)| name == "EmptySub")
            .map(|(_, r)| *r)
            .expect("前提: 空の Subnet の枠が出ている");

        // 空の枠の上へ落として、確認を開いた状態
        proj.pending_move = Some((outside, empty.min));

        assert_eq!(
            rects(&current(&city, &proj, &iac)),
            before,
            "⚠️ **確認の最中に、空の Subnet の枠が仮位置から逃げた**"
        );
    }

    /// 建物のほうは、落とした先に見える（docs/59 §18.6）。陰性対照——「枠が動かない」を
    /// `pending_move` を無視して実現していない。
    #[test]
    fn the_building_itself_does_follow_the_drop_while_the_frames_stay() {
        let (city, _iac, outside) = an_ec2_outside_a_vpc();
        let mut proj = projection_showing_everything();
        assert_eq!(proj.display_pos(&city, outside), Some((12, 12)));

        proj.pending_move = Some((outside, (3, 4)));
        assert_eq!(
            proj.display_pos(&city, outside),
            Some((3, 4)),
            "⚠️ **掴んだ建物が落とした先に見えない**——`pending_move` を捨てている"
        );
        // 正本は動いていない
        assert_eq!(
            city.pos[&outside],
            (12, 12),
            "⚠️ **答える前に正本が動いた**"
        );
    }

    /// 確定したら枠が追いつく（陰性対照2——「枠が動かない」を、枠を凍らせて実現していない）。
    #[test]
    fn the_frames_do_move_once_the_answer_is_written() {
        let (mut city, mut iac, outside) = an_ec2_outside_a_vpc();
        let proj = projection_showing_everything();
        let before = rects(&current(&city, &proj, &iac));

        // 確定した状態——正本に `SubnetId` を書き、座標も動かす
        let doc = iac.document.as_mut().expect("正本");
        let r = doc.resources.get_mut(&id("Outside")).expect("Outside");
        r.properties
            .get_or_insert_with(PropertyBag::new)
            .insert("SubnetId".to_string(), CfnValue::reference("Sub").unwrap());
        city.pos.insert(outside, (3, 4));

        assert_ne!(
            rects(&current(&city, &proj, &iac)),
            before,
            "⚠️ **確定したのに枠が追いついていない**——枠を凍らせて逃げている"
        );
    }

    // =========================================================================
    // 枠は親子で一組（docs/62）。正本にリージョンの概念は無いので、囲いの居場所は
    // 中身がどこに映っているかで決まる。建物の無い地面でも、空の Subnet と親の VPC は一緒に出す
    // =========================================================================

    /// VPC 1つ・Subnet 2つ（`Used` に建物・`Spare` はまだ何も置いていない Subnet）。
    fn a_vpc_with_a_used_and_a_spare_subnet() -> IaCProperties {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
        for s in ["Used", "Spare"] {
            p.insert(id(s), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
                .unwrap();
        }
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "Used")]),
        )
        .unwrap();
        p
    }

    /// Subnet が親無しで浮かない（docs/62）——実物では作れない階層を見せる。
    /// 直すのは VPC の表示判定で、子を隠す方向では直さない（2026-08-31 利用者判断・§2.1.4）。
    #[test]
    fn a_subnet_never_floats_without_its_vpc() {
        let props = a_vpc_with_a_used_and_a_spare_subnet();
        // 別のリージョンを見ている——この地面には建物が1つも映っていない
        let shown = visible(&props, |_| None, &BTreeSet::new());
        let names: Vec<String> = shown.iter().map(|p| p.id.to_string()).collect();
        // 空の Subnet は出る（§2.1.4）——そのぶん親も出す
        assert!(
            names.contains(&"Spare".to_string()),
            "⚠️ **空の Subnet が消えた**: {names:?}——最初の1台を置く入口が無くなる"
        );
        assert!(
            names.contains(&"Vpc".to_string()),
            "⚠️ **Subnet を出しているのに VPC が出ていない**: {names:?}——\
             親無しの Subnet は、実物では作れない階層を見せる"
        );
        // 中身が別の地面に在る Subnet は出さない（§2.1.4 の表）
        assert!(
            !names.contains(&"Used".to_string()),
            "⚠️ **中身が別の地面に在る Subnet が出ている**: {names:?}"
        );
    }

    /// 全部の建物が別の地面なら、親子とも出さない（利用者指定の契約。陰性対照——「とにかく親を出す」ではない）。
    #[test]
    fn a_vpc_whose_every_building_lives_elsewhere_is_not_drawn_either() {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
        // 空の Subnet は無い——中身の在る Subnet だけ
        p.insert(id("Used"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
            .unwrap();
        p.insert(
            id("Web"),
            res("AWS::EC2::Instance", &[("SubnetId", "Used")]),
        )
        .unwrap();
        let shown = visible(&p, |_| None, &BTreeSet::new());
        let names: Vec<String> = shown.iter().map(|p| p.id.to_string()).collect();
        assert!(
            names.is_empty(),
            "⚠️ **中身が別の地面に在るのに枠が出ている**: {names:?}——\
             東京の VPC がバージニアの地面に描かれる"
        );
    }

    /// 陰性対照——中身の在る地面では出る（「全部消す」で上の試験を通していない）。
    #[test]
    fn the_frames_still_appear_where_the_contents_are() {
        let props = a_vpc_with_a_used_and_a_spare_subnet();
        // `Web` が映っている地面
        let shown = visible(
            &props,
            |id| (id.as_str() == "Web").then_some((3, 3)),
            &BTreeSet::from([(3, 3)]),
        );
        let names: Vec<String> = shown.iter().map(|p| p.id.to_string()).collect();
        for want in ["Vpc", "Used"] {
            assert!(
                names.contains(&want.to_string()),
                "⚠️ **{want} の枠が出ていない**: {names:?}"
            );
        }
    }

    /// 陰性対照2——空の Subnet は、親が出ている地面では出る（消すと、まだ何も置いていない
    /// Subnet へ落とす道が塞がる・docs/36）。
    #[test]
    fn an_empty_subnet_still_shows_next_to_its_shown_vpc() {
        let props = a_vpc_with_a_used_and_a_spare_subnet();
        let shown = visible(
            &props,
            |id| (id.as_str() == "Web").then_some((3, 3)),
            &BTreeSet::from([(3, 3)]),
        );
        let names: Vec<String> = shown.iter().map(|p| p.id.to_string()).collect();
        assert!(
            names.contains(&"Spare".to_string()),
            "⚠️ **空の Subnet が消えた**: {names:?}——落とし先が無くなる"
        );
    }

    /// 何も置いていない盤面（サンドボックスの初手）では、VPC も Subnet も出る（陰性対照3）。
    #[test]
    fn a_board_with_no_buildings_at_all_still_shows_the_frames() {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), res("AWS::EC2::VPC", &[])).unwrap();
        p.insert(id("Spare"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
            .unwrap();
        let shown = visible(&p, |_| None, &BTreeSet::new());
        let names: Vec<String> = shown.iter().map(|p| p.id.to_string()).collect();
        for want in ["Vpc", "Spare"] {
            assert!(
                names.contains(&want.to_string()),
                "⚠️ **{want} の枠が出ていない**: {names:?}——空の盤面に置き場所が見えない"
            );
        }
    }
}
