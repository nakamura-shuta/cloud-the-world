//! `iac` から見た盤面（docs/42 §4.3）。
//!
//! `iac::author` と `iac::sim_override` は、置く／消すことと正本へ書くことを1つの関数で確定する
//! （docs/20 §1.7「一括で確定する」。分けると片方だけ成功した状態が作れる）。そのため盤面を書くが、
//! `CityGraph` を直に受けると `iac` が `play` を読む（docs/42 §段4 に反する）。だから `iac` が
//! 盤面へ求めることだけを trait に並べた。実装は `play::design::city::CityGraph` の1つだけ。
//!
//! 万能インターフェースにしない（docs/42 §4）——`iac` が実際に呼ぶ操作だけを置き、
//! 増やすときは呼ぶ側が本当に要るかを先に問う。

use sim_core::{Graph, NodeId, ServiceRef};

/// `iac` が盤面へ求めること。
pub trait BoardWrite {
    /// 読み取り用のグラフ（置いたノードを引く）
    fn graph(&self) -> &Graph;
    /// 書き込み用のグラフ（射影が当てる）
    fn graph_mut(&mut self) -> &mut Graph;
    /// ノードの座標（正本の座標。射影後ではない）
    fn positions(&self) -> Vec<(NodeId, (i32, i32))>;
    /// このミッションの既定リージョン
    fn default_region(&self) -> Option<String>;
    /// 建物を置き、いま置いたノードを返す（docs/47 §3-B）——返さないと、呼び側が
    /// `nodes()` の並びから「直前の追加」を推測することになる。
    ///
    /// カタログは受け取らない（docs/47）——自動配線を消してから、置く操作はカタログを読まない。
    fn place_in(&mut self, service: ServiceRef, cell: (i32, i32), region: Option<String>)
    -> NodeId;
    /// 建物を消す（対応表の掃除は呼び側の責任）
    fn remove_node(&mut self, id: NodeId);
    /// 組み直した盤面を当て、新しい対応表を返す
    fn apply_board(&mut self, board: crate::board::Board) -> iac_core::NodeBindings;
}
