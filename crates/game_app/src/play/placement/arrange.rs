//! 「この地域を整列」と「整列前に戻す」（docs/72 §11）。
//!
//! 利用者がボタンを押したときだけ、いま見ている地域の建物を並べ直す。置く・動かす操作からは呼ばない
//! （docs/14 §2.4a 契約1）。
//!
//! 動かすのは建物の位置（`CityGraph::pos`）と空の枠の席だけ。正本・配線・変更回数・シムは触らない。
//! 並べた結果は設計だけで決まり、いまの位置によらない——同じ設計なら、何度押しても同じ所に落ち着く。

use std::collections::BTreeMap;

use iac_core::LogicalId;
use sim_core::NodeId;
use sim_core::catalog::Catalog;

use crate::iac::build::{
    Layout, Membership, SeatGroup, ToSeat, free_cells, seat_each, seating_order,
};
use crate::play::design::city::{CityGraph, GRID_H, GRID_W};
use crate::play::design::document::IaCState;
use crate::play::diagnostics::notice::{NoticeStyle, Notices, Topic};
use crate::play::rendering::board_view::BoardProjection;
use crate::play::rendering::enclosures::{self, Seating};

type Cell = (i32, i32);

/// 上の帯で押された操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrange {
    Tidy,
    Restore,
}

/// 整列する前の姿。戻せるのは1回だけで、汎用の Undo ではない。
///
/// 持ち主は [`BoardProjection`]——盤面を差し替えたときに、ほかの持ち越しと一緒に忘れる。
#[derive(Debug, Clone, PartialEq)]
pub struct BeforeArrange {
    ground: String,
    /// 並べた地域の建物の全部: 並べる前のマスと、並べた後のマス
    cells: BTreeMap<NodeId, (Cell, Cell)>,
    /// 空の枠の席。座標だけを戻すと、空の枠が元と違う所に出る
    seats: Seating,
}

impl BeforeArrange {
    /// 並べた直後の配置から、何も動いていないか。1つでも動かした・足した・外した後に戻すと、
    /// 後から決めた位置を古い配置で上書きする
    fn untouched(&self, city: &CityGraph, proj: &BoardProjection, catalog: &Catalog) -> bool {
        let now = movable(city, proj, catalog);
        proj.empty_seats.ground() == Some(self.ground.as_str())
            && now.len() == self.cells.len()
            && now
                .iter()
                .all(|id| self.cells.get(id).map(|(_, after)| after) == city.pos.get(id))
    }
}

/// いま映している地域の建物。`GLOBAL` 帯に出ている建物は、どの地域にも属さないので入れない
fn movable(city: &CityGraph, proj: &BoardProjection, catalog: &Catalog) -> Vec<NodeId> {
    city.graph
        .nodes()
        .iter()
        .map(|n| n.id)
        .filter(|id| proj.is_shown(*id) && !city.is_global(catalog, *id))
        .collect()
}

/// いま出すボタン。`None` は整列を出さない（地域を映していない・並べる建物が無い）。
/// `Some(true)` は「戻す」も出す
pub(crate) fn offer(city: &CityGraph, proj: &BoardProjection, catalog: &Catalog) -> Option<bool> {
    proj.empty_seats.ground()?;
    if movable(city, proj, catalog).is_empty() {
        return None;
    }
    let back = proj.before_arrange.as_ref();
    Some(back.is_some_and(|b| b.untouched(city, proj, catalog)))
}

/// 並べた後のマス。建物は、線でつながる相手と同じ囲いの仲間の近くへ置く。
///
/// 順と席の条件は取り込みと同じ1本（`iac::build`）。違うのは、中央から詰めずに相手の近くから試すことと、
/// 建物の間を `gap` マス空けること。席が足りなければ `None`
///
/// `empties` の空の囲いにも席を取り、2つ目に返す——混んだ盤面では、建物だけ先に並べると
/// 空の枠の入る所が残らない。
fn plan(
    city: &CityGraph,
    iac: &IaCState,
    catalog: &Catalog,
    nodes: &[NodeId],
    empties: &[LogicalId],
    gap: i32,
) -> Option<(BTreeMap<NodeId, Cell>, Seating)> {
    let members = Membership::of(iac.resources());
    // 同じ順位は論理 ID で割る（取り込みと同じ）。`NodeId` は、論理 ID の無い建物のため
    let mut items: Vec<ToSeat<(Option<LogicalId>, Option<NodeId>)>> = nodes
        .iter()
        .map(|id| {
            let main = iac.bindings.resources_of(*id).first();
            let service = city.graph.node(*id).map(|n| &*n.service.service);
            ToSeat {
                key: (main.cloned(), Some(*id)),
                group: main.map_or(SeatGroup::Loose, |m| members.group_of(m)),
                rank: service
                    .and_then(|s| catalog.service(s))
                    .map_or(u8::MAX, crate::board::wiring::service_flow_rank),
            }
        })
        .collect();
    items.extend(empties.iter().map(|id| ToSeat {
        key: (Some(id.clone()), None),
        group: members.group_of_empty(id),
        rank: u8::MAX,
    }));
    let at: BTreeMap<NodeId, usize> = nodes.iter().enumerate().map(|(k, id)| (*id, k)).collect();
    let links: Vec<(usize, usize)> = city
        .graph
        .edges()
        .iter()
        .filter_map(|(a, b)| Some((*at.get(a)?, *at.get(b)?)))
        .collect();
    let order = seating_order(
        &items,
        links
            .iter()
            .map(|(a, b)| (items[*a].key.clone(), items[*b].key.clone())),
    );
    // 何番目に席を取るか
    let mut turn = vec![0; items.len()];
    for (t, k) in order.iter().enumerate() {
        turn[*k] = t;
    }
    let groups: Vec<SeatGroup> = order.iter().map(|k| items[*k].group.clone()).collect();
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    for (a, b) in links {
        near[turn[a]].push(turn[b]);
        near[turn[b]].push(turn[a]);
    }
    // 中央から近い順。相手の居ない建物はこのまま、居る建物は同点をこの順で割る
    let from_center = free_cells(
        Layout {
            width: GRID_W,
            height: GRID_H,
        },
        &Default::default(),
    );
    let seats = seat_each(&groups, gap, |me, taken| {
        let wired = near[me].iter().filter_map(|t| taken.get(*t));
        let mates = taken
            .iter()
            .zip(&groups)
            .filter(|(_, g)| groups[me] != SeatGroup::Loose && **g == groups[me])
            .map(|(c, _)| c);
        let pulls: Vec<Cell> = wired.chain(mates).copied().collect();
        let mut tries = from_center.clone();
        tries.sort_by_cached_key(|c| -> i32 {
            pulls
                .iter()
                .map(|p| (c.0 - p.0).pow(2) + (c.1 - p.1).pow(2))
                .sum()
        });
        tries
    })?;
    let (mut cells, mut kept) = (BTreeMap::new(), BTreeMap::new());
    for (k, cell) in order.into_iter().zip(seats) {
        match nodes.get(k) {
            Some(id) => _ = cells.insert(*id, cell),
            None => _ = kept.insert(empties[k - nodes.len()].clone(), cell),
        }
    }
    Some((cells, Seating::starting_at(kept)))
}

/// 押された操作を盤面へ当て、結果を報せる。当てられないときは何も動かさない。
pub(crate) fn settle(
    asked: Arrange,
    city: &mut CityGraph,
    iac: &IaCState,
    proj: &mut BoardProjection,
    catalog: &Catalog,
    notices: &mut Notices,
) {
    let (style, said) = match asked {
        Arrange::Tidy => tidy(city, iac, proj, catalog),
        Arrange::Restore => restore(city, proj, catalog),
    };
    notices.post(Topic::Board, style, said);
}

fn tidy(
    city: &mut CityGraph,
    iac: &IaCState,
    proj: &mut BoardProjection,
    catalog: &Catalog,
) -> (NoticeStyle, &'static str) {
    const REFUSED: (NoticeStyle, &str) = (
        NoticeStyle::Failure,
        "この地域の建物は、枠が重ならない形には並べられません。何も動かしていません",
    );
    let Some(ground) = proj.empty_seats.ground().map(str::to_string) else {
        return REFUSED;
    };
    let nodes = movable(city, proj, catalog);
    let empties: Vec<LogicalId> = proj.empty_seats.here().empties().cloned().collect();
    // 1マスあけて並べる。入らないか、空の枠まで入れると読み違えが出るなら、空の枠の場所も一緒に取り、
    // それでも駄目なら間隔を詰める。読み違えのいちばん少ないものを採る
    let mut best: Option<(usize, BTreeMap<NodeId, Cell>, Seating)> = None;
    for (gap, empties) in [(1, &[][..]), (1, &empties), (0, &[]), (0, &empties)] {
        let Some((cells, from)) = plan(city, iac, catalog, &nodes, empties, gap) else {
            continue;
        };
        let (seats, misread) = enclosures::if_moved(city, proj, iac, &cells, &from);
        if best.as_ref().is_none_or(|(least, ..)| misread < *least) {
            best = Some((misread, cells, seats));
        }
        if misread == 0 {
            break;
        }
    }
    let Some((misread, cells, seats)) = best else {
        return REFUSED;
    };

    let was_seats = proj.empty_seats.here().clone();
    let moves: BTreeMap<NodeId, (Cell, Cell)> = cells
        .into_iter()
        .filter_map(|(id, to)| Some((id, (*city.pos.get(&id)?, to))))
        .collect();
    // 何も変わらないなら控えも書かない——2度押しで、戻り先が並べた後の姿に変わってしまう
    if was_seats.same_seats(&seats) && moves.values().all(|(from, to)| from == to) {
        return (NoticeStyle::Success, "この地域は、もう整列しています");
    }
    // いまより読みにくくなるなら並べない
    if misread > enclosures::misread_now(city, proj, iac) {
        return REFUSED;
    }
    for (id, (from, to)) in &moves {
        if from != to {
            crate::play::project::apply_move(city, *id, *to);
        }
    }
    proj.empty_seats.put(seats);
    proj.before_arrange = Some(BeforeArrange {
        ground,
        cells: moves,
        seats: was_seats,
    });
    let said = if misread == 0 {
        "この地域を整列しました"
    } else {
        "この地域を整列しました。混んでいるため、枠の重なりが一部残っています"
    };
    (NoticeStyle::Success, said)
}

fn restore(
    city: &mut CityGraph,
    proj: &mut BoardProjection,
    catalog: &Catalog,
) -> (NoticeStyle, &'static str) {
    // ボタンを出してから当てるまでに動いたかもしれないので、もう一度見る
    let Some(before) = proj
        .before_arrange
        .take()
        .filter(|b| b.untouched(city, proj, catalog))
    else {
        return (
            NoticeStyle::Failure,
            "整列した後に盤面が変わったので、戻せません",
        );
    };
    for (id, (from, to)) in &before.cells {
        if from != to {
            crate::play::project::apply_move(city, *id, *from);
        }
    }
    proj.empty_seats.put(before.seats);
    (NoticeStyle::Success, "整列前の配置に戻しました")
}
