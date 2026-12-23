//! 盤面そのもの（純データ・docs/42 §4.4）。`Graph`・座標・対応表だけで、取り込みの都合ではなく
//! 盤面の形なのでここに置く（`iac::build` に置くと `iac ⇄ board` の輪ができる）。
//!
//! `iac::build` が組み立て（正本 → 盤面）、`board::ops::BoardWrite::apply_board` が受け、
//! `play::design::city::CityGraph` が当てる。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::NodeBindings;
use sim_core::{Graph, NodeId};

/// 盤面のうち取り込みが触る部分（`CityGraph` から切り出した純データ）。
#[derive(Debug, Clone, Default)]
pub struct Board {
    pub graph: Graph,
    /// ノードの置き場所。`CityGraph::pos` へそのまま写す
    pub positions: BTreeMap<NodeId, (i32, i32)>,
    /// ノード ⇔ 主リソース（docs/17 §9-1）
    pub bindings: NodeBindings,
}

impl Board {
    /// その地面で埋まっているマス（docs/28 §1.7）。取り込み先の既存ノードを踏まないために使う。
    ///
    /// どの地面かは引数で渡し、画面の見方（`BoardView`）を読まない——読むと、同じテンプレートの
    /// 取り込み結果が開いていた地面で変わる。リージョンは地面ごとに別の座標空間（§1.0）。
    pub(crate) fn occupied_in(
        &self,
        region: Option<&str>,
        default: Option<&str>,
    ) -> BTreeSet<(i32, i32)> {
        self.positions
            .iter()
            .filter(|(id, _)| self.region_of(**id, default) == region)
            .map(|(_, cell)| *cell)
            .collect()
    }

    /// このノードがどの地面に居るか。
    ///
    /// 既定リージョンを解決する——生の `node.region` で比べると、`None`（既定）と同じリージョンの
    /// `Some(...)` が別の地面に見えて重なる。`wiring::effective_region` と同じ規律。
    ///
    /// Global は分けていない（`scope` を見るには catalog が要る）。取り込みに Global を置く経路が
    /// 無いので実害は無いが、置けるようにするときはここも直す。
    fn region_of<'a>(&'a self, id: NodeId, default: Option<&'a str>) -> Option<&'a str> {
        self.graph
            .node(id)
            .and_then(|n| n.region.as_deref().or(default))
    }
}
