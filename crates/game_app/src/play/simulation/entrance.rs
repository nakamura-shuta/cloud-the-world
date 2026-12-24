//! 盤面の外から、どの建物へ、どれだけ入るか（docs/61 §3.4）。
//!
//! どこへ入るかはシムの答え（[`sim_core::demand_entrances`]・[`sim_core::injected_traffic`]・
//! [`sim_core::event_inflow`]）をそのまま使う——ここで決め直すと、何も来ない建物を入口と言う。

use std::collections::BTreeMap;

use sim_core::{Catalog, Graph, LoadScale, Mission, NodeId, Role, TickReport};

use super::observed::quantity;
use crate::play::ui::sim_section::inflow_unit;

/// シナリオの需要のうち `node` に入るぶんの、いちばん多いとき（毎秒・倍率を掛ける前）。
/// 需要が入らない建物なら `None`。
pub fn demand_peak_at(
    graph: &Graph,
    catalog: &Catalog,
    mission: &Mission,
    node: NodeId,
) -> Option<f64> {
    let takers = sim_core::demand_entrances(graph, catalog);
    let peak = mission.demand.iter().map(|d| d.rps).fold(0.0, f64::max);
    (peak > 0.0 && takers.contains(&node)).then(|| peak / takers.len() as f64)
}

/// 入口の建物と、盤面に出す字（盤面の順）。
///
/// 走っていれば、倍率を掛けた、いま入っている量。走る前は設定した量で、需要は時刻で変わるので
/// いちばん多いときを言う。`scale` は走る前に「倍率を掛ける前」と断るかを決めるだけ。
pub fn entrances(
    graph: &Graph,
    catalog: &Catalog,
    mission: &Mission,
    scale: &LoadScale,
    now: Option<&TickReport>,
) -> Vec<(NodeId, String)> {
    let takers = sim_core::demand_entrances(graph, catalog).len() as f64;
    // 走行中の量は、直近の計算の需要と倍率を、いまの盤面に当てる。止めている間に入口を変えても古くならない
    let factor = now.map_or(1.0, |r| r.load_factor);
    let by_hand: BTreeMap<NodeId, f64> = sim_core::injected_traffic(graph, catalog)
        .into_iter()
        .collect();
    let events: BTreeMap<NodeId, f64> =
        sim_core::event_inflow(graph, catalog).into_iter().collect();
    let mut out = Vec::new();
    for n in graph.nodes() {
        let Some(role) = catalog.role_of(&n.service) else {
            continue;
        };
        // 出来事に倍率は掛からない（シムも掛けない）
        if let Some(amount) = events.get(&n.id) {
            out.push((n.id, words(role, *amount, "", "")));
            continue;
        }
        let peak = demand_peak_at(graph, catalog, mission, n.id);
        let hand = by_hand.get(&n.id).copied();
        if peak.is_none() && hand.is_none() {
            continue;
        }
        let demand = match now {
            Some(r) => peak.map(|_| r.demand_rps / takers),
            None => peak,
        };
        let amount = demand.unwrap_or(0.0) + hand.unwrap_or(0.0) * factor;
        let most = if now.is_none() && peak.is_some() {
            "最大 "
        } else {
            ""
        };
        let note = if now.is_none() && !scale.is_identity() {
            "（倍率を掛ける前）"
        } else {
            ""
        };
        out.push((n.id, words(role, amount, most, note)));
    }
    out
}

fn words(role: Role, amount: f64, most: &str, note: &str) -> String {
    format!("入口 {most}{}{}{note}", quantity(amount), inflow_unit(role))
}
