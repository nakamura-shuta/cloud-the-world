//! 運ぶもの（docs/72 §13）。
//!
//! 建物1棟のドラッグは「荷物が1つの移動」とみなす。掴む・見せる・判定する・書くのどれも、
//! 荷物がいくつでも同じ道を通す。
use std::collections::{BTreeMap, BTreeSet};

use bevy::math::Vec2;
use iac_core::cfn::LogicalId;
use sim_core::NodeId;

use crate::play::design::city::CityGraph;
use crate::play::rendering::board_view::BoardProjection;
use crate::play::rendering::enclosures::Seating;

type Cell = (i32, i32);

/// 掴んだ相手
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    Building(NodeId),
    /// 枠ごと（Subnet か VPC）
    Frame(LogicalId),
}

/// 一緒に動くもの
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Load {
    /// 建物と、掴んだときに見えていたマス
    pub nodes: BTreeMap<NodeId, Cell>,
    /// 空の枠と、その席
    pub seats: BTreeMap<LogicalId, Cell>,
    /// 並びごと動く枠。1棟だけ運ぶときは無い——属する枠は伸び縮みするだけで、付いては来ない
    pub frames: BTreeSet<LogicalId>,
}

impl Load {
    pub fn building(id: NodeId, cell: Cell) -> Self {
        Self {
            nodes: [(id, cell)].into(),
            ..Self::default()
        }
    }

    /// 並びを変えずに、`from` にあるものが `to` へ来るだけ動かした先
    pub(crate) fn moved(&self, from: Cell, to: Cell) -> Self {
        let by = (to.0 - from.0, to.1 - from.1);
        let there = |c: &Cell| (c.0 + by.0, c.1 + by.1);
        Self {
            nodes: self.nodes.iter().map(|(id, c)| (*id, there(c))).collect(),
            seats: (self.seats.iter())
                .map(|(id, c)| (id.clone(), there(c)))
                .collect(),
            frames: self.frames.clone(),
        }
    }

    /// 建物と空の枠のマスの全部
    pub(crate) fn cells(&self) -> impl Iterator<Item = Cell> {
        self.nodes.values().chain(self.seats.values()).copied()
    }
}

/// 運んでいる荷物と、元のマスからの絵のずれ
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    pub load: Load,
    pub by: Vec2,
}

/// 建物の位置と空の枠の席を、まとめて書く。
///
/// 可否はここで見ない——呼ぶ前に全部を判定しておくので、途中まで動いた盤面は生まれない。
pub(crate) fn relocate(
    city: &mut CityGraph,
    proj: &mut BoardProjection,
    to: impl IntoIterator<Item = (NodeId, Cell)>,
    seats: Seating,
) {
    for (id, cell) in to {
        crate::play::project::apply_move(city, id, cell);
    }
    proj.empty_seats.put(seats);
}
