//! 入場時の初期設計を「作る」ところ（docs/59 §16）。
//!
//! ここが値を作り、差すのは [`ProjectCommand::Reset`](crate::play::project::ProjectCommand::Reset)
//! ——作る側と差す側を分けるので、設計全体を1つの値で置き換えられる（docs/59 §16.3）。
//!
//! I/O と純関数を分けてある（docs/59 §7.3）:
//!
//! | [`InitialDesign::resolve`] | どのミッションを読むかを決めて読む——ファイル I/O と非常口（`assets/` が無い環境） |
//! |---|---|
//! | [`InitialDesign::build`] | ✅ 純関数——読み込み済みの [`Mission`] から初期の盤面を組む（列の配置はここ） |
//!
//!
//! サンドボックスの既定ネットワークの種まきもここが持つ（docs/33 段2）——初期設計の一部なので、
//! まく順序という約束が要らない。ミッションにはネットワークをまかない（docs/20 §1.8）。
//!
//! UI 状態と Simulation は持たない——落とすのは [`enter_sandbox`](crate::play::enter_sandbox)
//! （docs/59 §15.1）。

use bevy::platform::collections::HashMap;
use sim_core::{Catalog, Mission, Role};

use iac_core::{IaCDocument, LogicalIdAllocator, NodeBindings};

use crate::content::{MissionIndex, PlaySource, load_mission, load_sandbox};
use crate::play::design::city::{CityGraph, GRID_H};

/// Role ごとの列（左端 Cache … 右端 Database）。
///
/// `Role` の網羅ではない——`EventRouter`・`Inference`・`Observability` に列が無い
/// （どのミッションも初期構成に置いていない）。置くと座標を持たず描かれない——
/// `tests/content.rs::every_shipped_mission_gives_each_node_a_cell` が出荷ミッション全部で見る。
/// 網羅 `match` にはしない——列を増やすかは、Role を足すたびの判断である。
const COLUMNS: [(Role, i32); 7] = [
    (Role::Cache, 1),
    (Role::LoadBalancer, 3),
    (Role::Compute, 6),
    (Role::Queue, 9),
    (Role::Serverless, 11),
    (Role::Storage, 12),
    (Role::Database, 13),
];

/// 入場したときの設計の初期値（まだ盤面には差していない値）。
///
/// `Mission` を一緒に持つのは、`CityGraph` の `default_region` がミッション由来だから
/// （docs/59 §17.4。別々に作ると、別のミッションの既定リージョンを持った盤面が組める）。
pub struct InitialDesign {
    pub mission: Mission,
    pub city: CityGraph,
    /// 初期の正本——サンドボックスの既定ネットワーク＋初期ノードの主リソース。
    ///
    /// `Option` なのは「未取り込み」と「空の正本」を混ぜないため（docs/59 §4.3）。
    /// 初期ノードが1件も無いミッションは `None` のまま。
    pub document: Option<IaCDocument>,
    /// 初期ノードと主リソースの対応表（docs/20 §1.8）。
    ///
    /// `Reset` で既定へ落とすと、初期ノードが正本と結ばれないまま始まる。
    pub bindings: NodeBindings,
    /// 初期ノードの採番を進めた状態。
    ///
    /// 既定へ落とすと、最初に置いた建物が初期ノードと同じ論理IDを取りにいく。
    pub allocator: LogicalIdAllocator,
    /// 時刻駆動のジョブの正本（docs/66 の決めること3）。RON の添字はここで捨て、宛先は `LogicalId` で持つ。
    pub jobs: Vec<crate::play::design::jobs::ProjectJob>,
}

impl InitialDesign {
    /// どのミッションを読むかを決めて読む（I/O はここ・docs/59 §7.3）。
    ///
    /// `selected` は丸めた後の添字を受ける（`MissionSlot` は設計ではないので、ここから書き換えない）。
    /// サンドボックスもミッションと同じ `Mission` 型を制約なしで読む（docs/02 §1.3）。
    pub fn resolve(
        catalog: &Catalog,
        index: &MissionIndex,
        selected: usize,
        source: PlaySource,
    ) -> Self {
        let mission = if source.is_sandbox() {
            load_sandbox(catalog)
        } else {
            match index.0.get(selected) {
                // 選択のたびにファイルから読み直す（RONを編集しながら遊べる）
                Some(entry) => load_mission(entry, catalog),
                None => {
                    // ここで諦めない——`MissionRes` が無いと、同じ画面のシステムが
                    // 「Resource does not exist」でパニックする。落ちるより非常口（埋め込み版）で立つ
                    bevy::log::error!(
                        "遊べるミッションが1本も見つからない（assets/missions/ を確認）。埋め込み版で起動する"
                    );
                    crate::content::embedded_fallback_mission()
                }
            }
        };
        Self::build(mission, catalog, source)
    }

    /// 読み込み済みの [`Mission`] から初期の設計を組む（純関数）。
    ///
    /// `change_count` は 0——作者が書いた初期 edges は「触った回数」に数えない
    /// （docs/07 §5）。
    ///
    /// `source` は種まきの有無だけを決める——盤面は `Mission` が決める。
    pub fn build(mission: Mission, catalog: &Catalog, source: PlaySource) -> Self {
        let mut city = CityGraph {
            graph: mission.initial.to_graph(),
            pos: HashMap::default(),
            change_count: 0,
            // 既定リージョン。リージョン未指定のノードはここに居る扱い（docs/07 §10.1）
            default_region: mission.default_region().map(|s| s.to_owned()),
        };
        layout_by_role(&mut city, catalog);

        // 初期ネットワークはサンドボックスだけ（docs/33 段2）。取り込むと消えてよい
        // （docs/33 §1.3。取り込みの既定は置き換え）——種まきを「守るべきもの」にしない。
        let mut document = source
            .is_sandbox()
            .then(crate::iac::author::sandbox_network);
        let mut bindings = NodeBindings::default();
        let mut allocator = LogicalIdAllocator::default();

        // 初期ノードも同じ CFn 正本へ通す（docs/20 §1.8）——同じ盤面に「正本を持つ建物」と
        // 「持たない建物」を並べない。囲い（VPC・Subnet）は盤面ノードを持たないので来ない
        // （docs/28 §2.1）。種まきした囲いの論理IDは `iac::author::prepare` が避ける。
        let nodes: Vec<(sim_core::NodeId, sim_core::ServiceRef)> = city
            .graph
            .nodes()
            .iter()
            .map(|n| (n.id, n.service.clone()))
            .collect();
        let failed = crate::iac::author::seed_initial(
            nodes.iter().map(|(id, s)| (*id, s)),
            &mut document,
            &mut bindings,
            &mut allocator,
        );
        for (node, why) in &failed {
            // 落ちるより非常口——盤面は出す（出荷ミッションで0件を試験が見る）
            bevy::log::error!("初期ノード {node:?} を正本へ通せなかった: {why:?}");
        }

        // 添字 → `NodeId` → `LogicalId` はここで1度だけ（docs/66 の決めること3）
        let (jobs, lost) = crate::play::design::jobs::from_mission(&mission, &bindings);
        for id in &lost {
            // 黙って消さない——正本に結ばれていないノードは指せない
            bevy::log::error!("ジョブ {id} の宛先が正本と結ばれていないため落とした");
        }
        Self {
            mission,
            city,
            document,
            bindings,
            allocator,
            jobs,
        }
    }
}

/// Role ごとの列に、上下の中央から等間隔で並べる。
///
/// 並び順は `Graph::nodes()` の順——同じミッションからは毎回同じ盤面が出る。
fn layout_by_role(city: &mut CityGraph, catalog: &Catalog) {
    for (role, col) in COLUMNS {
        let ids: Vec<_> = city
            .graph
            .nodes()
            .iter()
            .filter(|n| catalog.role_of(&n.service) == Some(role))
            .map(|n| n.id)
            .collect();
        let n = ids.len() as i32;
        for (i, id) in ids.into_iter().enumerate() {
            let y = GRID_H / 2 - n + 1 + 2 * i as i32;
            city.pos.insert(id, (col, y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::embedded_fallback_mission;
    use sim_core::NodeId;

    /// 埋め込みのミッションから組んだ初期設計。
    fn built() -> InitialDesign {
        InitialDesign::build(
            embedded_fallback_mission(),
            &Catalog::slice_default(),
            PlaySource::Mission,
        )
    }

    /// 初期構成のノードは、1つ残らず座標を持つ。
    ///
    /// `Role` を足して [`COLUMNS`] に列を足し忘れると、そのノードは座標無しで残る
    /// ——盤面には居るのに描かれない。数ではなく「全員に在るか」を見る。
    ///
    /// 既存の列を「消す」ほうは型が止める（`[(Role, i32); 7]` の長さ）。
    #[test]
    fn every_node_of_the_initial_graph_gets_a_cell() {
        let design = built();
        let missing: Vec<_> = design
            .city
            .graph
            .nodes()
            .iter()
            .filter(|n| !design.city.pos.contains_key(&n.id))
            .map(|n| n.service.service.clone())
            .collect();
        assert!(
            missing.is_empty(),
            "⚠️ **座標を持たないノードが在る**（`COLUMNS` にその Role の列が無い）: {missing:?}"
        );
    }

    /// Role ごとに列が決まっている（左端 Cache … 右端 Database）。
    #[test]
    fn each_role_sits_in_its_own_column() {
        let design = built();
        let catalog = Catalog::slice_default();
        for node in design.city.graph.nodes() {
            let role = catalog.role_of(&node.service).expect("カタログに在る");
            let expected = COLUMNS
                .iter()
                .find(|(r, _)| *r == role)
                .map(|(_, col)| *col)
                .expect("この盤面の Role には列が在る");
            let (col, _) = design.city.pos[&node.id];
            assert_eq!(
                col, expected,
                "⚠️ **{role:?} の列が違う**（{}）",
                node.service.service
            );
        }
    }

    /// 同じ列に複数居るときは、上下の中央を挟んで等間隔。
    ///
    /// 重なりを許さない——同じマスに2台置くと、片方が完全に隠れる。
    #[test]
    fn nodes_sharing_a_column_do_not_share_a_cell() {
        let design = built();
        let mut cells: Vec<_> = design.city.pos.values().copied().collect();
        cells.sort_unstable();
        let before = cells.len();
        cells.dedup();
        assert_eq!(
            before,
            cells.len(),
            "⚠️ **同じマスに2つ置いている**: {cells:?}"
        );
        // mission01 は EC2 が2台（Compute）——中央 9 を挟んで 8 と 10
        let mut computes: Vec<_> = design
            .city
            .pos
            .values()
            .filter(|(col, _)| *col == 6)
            .map(|(_, y)| *y)
            .collect();
        computes.sort_unstable();
        assert_eq!(
            computes,
            vec![8, 10],
            "⚠️ **中央を挟んだ等間隔になっていない**"
        );
    }

    /// `change_count` は 0 から始まる——作者が書いた初期 edges は「触った回数」ではない
    /// （docs/07 §5）。1 から始まると★の判定が全ミッションでずれる。
    #[test]
    fn the_initial_design_counts_no_changes_yet() {
        assert_eq!(built().city.change_count, 0);
    }

    /// 既定リージョンはミッション由来（docs/59 §17.4 の Scenario Context）。
    ///
    /// `None` にすると、リージョン未指定のノードの配線判定がシムとずれる
    /// （docs/07 §10.1）。
    #[test]
    fn the_default_region_comes_from_the_mission() {
        let mission = embedded_fallback_mission();
        let expected = mission.default_region().map(str::to_owned);
        assert!(
            expected.is_some(),
            "前提: このミッションは既定リージョンを持つ"
        );
        let design = InitialDesign::build(mission, &Catalog::slice_default(), PlaySource::Mission);
        assert_eq!(design.city.default_region, expected);
    }

    /// 同じミッションからは毎回同じ盤面が出る——`HashMap` の走査順に依存しない。
    ///
    /// 「どのマスが埋まったか」ではなく「どのノードがどのマスか」を見る——座標の集合だけだと、
    /// 同じ Role の中で2台が入れ替わっても通る（入れ替わりこそが走査順に依存した形）。
    #[test]
    fn building_the_same_mission_twice_gives_the_same_board() {
        fn placed(design: &InitialDesign) -> Vec<(NodeId, (i32, i32))> {
            let mut v: Vec<_> = design.city.pos.iter().map(|(id, p)| (*id, *p)).collect();
            v.sort_unstable();
            v
        }
        let a = built();
        let b = built();
        assert!(!placed(&a).is_empty(), "前提: 何か置かれている");
        assert_eq!(placed(&a), placed(&b));
    }

    /// サンドボックスだけ初期ネットワークを持つ（docs/33 段2）。
    ///
    /// 初期設計の一部なので、まく順序という約束が要らない（docs/59 §16.5）。
    #[test]
    fn only_the_sandbox_starts_with_a_network() {
        let catalog = Catalog::slice_default();
        let sandbox =
            InitialDesign::build(embedded_fallback_mission(), &catalog, PlaySource::Sandbox);
        let doc = sandbox
            .document
            .as_ref()
            .expect("⚠️ **サンドボックスに初期ネットワークが無い**");
        for name in [
            crate::iac::author::SANDBOX_VPC,
            crate::iac::author::SANDBOX_PUBLIC_SUBNET,
            crate::iac::author::SANDBOX_PRIVATE_SUBNET,
        ] {
            let id = iac_core::cfn::LogicalId::parse(name).expect("論理ID");
            assert!(
                doc.resources.get(&id).is_some(),
                "⚠️ **{name} が種まきされていない**"
            );
        }
        // ミッションも正本は持つ（docs/20 §1.8）——持たないのは「ネットワーク」だけ
        let mission =
            InitialDesign::build(embedded_fallback_mission(), &catalog, PlaySource::Mission);
        let doc = mission
            .document
            .as_ref()
            .expect("⚠️ **ミッションの初期ノードが正本になっていない**（docs/20 §1.8 の改訂）");
        for name in [
            crate::iac::author::SANDBOX_VPC,
            crate::iac::author::SANDBOX_PUBLIC_SUBNET,
            crate::iac::author::SANDBOX_PRIVATE_SUBNET,
        ] {
            let id = iac_core::cfn::LogicalId::parse(name).expect("論理ID");
            assert!(
                doc.resources.get(&id).is_none(),
                "⚠️ **ミッションに既定ネットワークが入っている**（{name}）——\
                 **盤面の見た目と遊びを変えないため、ミッションには足さないと決めた**\
                 （2026-09-01）"
            );
        }
        // 囲いが1つも無いこと——名前だけを見ると、別IDで種まきされても通る
        let enclosures = doc
            .resources
            .iter()
            .filter(|(_, r)| iac_core::enclosure::is_enclosure_type(&r.cfn_type))
            .count();
        assert_eq!(
            enclosures, 0,
            "⚠️ **ミッションの正本に囲いが在る**——**ネットワークは足さないと決めた**"
        );
    }

    /// 並び順はミッションが宣言した順（上の同一性を falsifiable にする片割れ）。
    ///
    /// 2度組んで比べるだけでは、決定的なコードなら何でも通る——入れ替わりを落とせるのは、
    /// 対応そのものを固定するここだけ。`enumerate` の向きを反転する変異で鳴る。
    #[test]
    fn the_row_order_follows_the_order_the_mission_declares_them() {
        let design = built();
        let catalog = Catalog::slice_default();
        for (role, col) in COLUMNS {
            // 宣言順の、その Role のノード
            let declared: Vec<NodeId> = design
                .city
                .graph
                .nodes()
                .iter()
                .filter(|n| catalog.role_of(&n.service) == Some(role))
                .map(|n| n.id)
                .collect();
            if declared.len() < 2 {
                continue;
            }
            let rows: Vec<i32> = declared
                .iter()
                .map(|id| {
                    let (c, y) = design.city.pos[id];
                    assert_eq!(c, col, "⚠️ **{role:?} が列から外れている**");
                    y
                })
                .collect();
            let mut ascending = rows.clone();
            ascending.sort_unstable();
            assert_eq!(
                rows, ascending,
                "⚠️ **{role:?}: 宣言順が上から下の順になっていない**——\
                 **同じ盤面でも `NodeId` とマスの対応が入れ替わっている**: {rows:?}"
            );
        }
    }
}
