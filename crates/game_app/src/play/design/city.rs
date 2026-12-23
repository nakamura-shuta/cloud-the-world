//! 都市グリッドと配置状態。sim_core::Graph と画面座標の対応を持つ。
//! 投影はアイソメトリック（2:1、斜め見下ろし）。絵を差し替えても崩れないよう、寸法を固定している。

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use sim_core::{Catalog, Graph, NodeId, ServiceRef};

use crate::board::wiring;

use crate::play::simulation::run::SimRes;

/// アイソタイルの寸法（2:1）。アセット差し替え時もこの寸法を基準にする
pub const TILE_W: f32 = 64.0;
pub const TILE_H: f32 = 32.0;
/// 地面の広さ（docs/29）。囲い（VPC/Subnet）は建物1つあたり実質 4×4 マス相当を要求する。
///
/// 広げると既存の建物が画面上で動く（`iso_center()` が盤面の対角の中点・docs/29 §2.3）が、
/// 打ち消さない——保存された `cell` を書き換えることになる。広げるだけなら既存の座標は
/// 収まるので保存の版は上げない。縮めるときは版を上げる。
///
/// リージョンごとに変えない・可変にしない（docs/29 §5）。
pub const GRID_W: i32 = 32;
pub const GRID_H: i32 = 18;

/// 配置グラフ + 各ノードのグリッド座標 + 変更回数。
/// 変更回数 = 構成変更の合計（ノード追加・削除・タイプ変更・SG開閉
/// ＋プレイヤーが手動で行った接続・切断）— docs/07 §5 の定義に一致。
/// 数えないもの: 作者定義の初期edges / ドラッグ移動（見た目のみ）
#[derive(Resource, Default)]
pub struct CityGraph {
    pub graph: Graph,
    pub pos: HashMap<NodeId, (i32, i32)>,
    pub change_count: u32,
    /// このミッションの既定リージョン（`Mission::default_region`）。
    ///
    /// リージョン未指定のノードはここに居るものとして扱う——シムの `resolve_nodes` と
    /// 同じ規則で解決しないと配線判定がずれる。
    pub default_region: Option<String>,
}

impl crate::board::ops::BoardWrite for CityGraph {
    fn graph(&self) -> &Graph {
        &self.graph
    }
    fn graph_mut(&mut self) -> &mut Graph {
        &mut self.graph
    }
    fn positions(&self) -> Vec<(NodeId, (i32, i32))> {
        self.pos.iter().map(|(k, v)| (*k, *v)).collect()
    }
    fn default_region(&self) -> Option<String> {
        self.default_region.clone()
    }
    fn place_in(
        &mut self,
        service: ServiceRef,
        cell: (i32, i32),
        region: Option<String>,
    ) -> NodeId {
        CityGraph::place_in(self, service, cell, region)
    }
    fn remove_node(&mut self, id: NodeId) {
        CityGraph::remove_node(self, id);
    }
    fn apply_board(&mut self, board: crate::board::Board) -> iac_core::NodeBindings {
        CityGraph::apply_board(self, board)
    }
}

impl CityGraph {
    /// その地面のそのマスに居るノード（docs/28 §1.7）。どの地面かは引数で受け、画面の見方を
    /// 読まない（`Board::occupied_in` と同じ理由）。
    #[cfg(test)]
    pub(crate) fn node_at_in(
        &self,
        catalog: &Catalog,
        cell: (i32, i32),
        region: Option<&str>,
    ) -> Option<NodeId> {
        self.pos
            .iter()
            .find(|(id, p)| **p == cell && self.effective_region(catalog, **id) == region)
            .map(|(id, _)| *id)
    }

    /// このノードの有効リージョン。規則の本体は [`wiring::effective_region`]——手動配線と
    /// 取り込みの配線が同じ判定を通る。
    pub(crate) fn effective_region<'a>(&'a self, catalog: &Catalog, id: NodeId) -> Option<&'a str> {
        wiring::effective_region(catalog, &self.graph, self.default_region.as_deref(), id)
    }

    /// このノードが `scope=Global`（リージョンに属さないエッジ網）か。
    pub(crate) fn is_global(&self, catalog: &Catalog, id: NodeId) -> bool {
        wiring::is_global(catalog, &self.graph, id)
    }

    /// 部品を置き、いま置いたノードを返す。辺は張らない（docs/47）——繋ぐ判断そのものが
    /// パズルなので、配線は利用者の手だけ。
    pub fn place(&mut self, service: ServiceRef, cell: (i32, i32)) -> NodeId {
        self.place_in(service, cell, None)
    }

    /// リージョンを指定して置く（サンドボックスの「build in」用）。
    /// `region: None` は既定リージョン扱い＝ミッションでの従来の挙動。
    ///
    /// 置いた直後の建物は必ず未接続（docs/47 §3-C）。それを報せるのは未接続バッジ
    /// （[`sync_unconnected_badges`](crate::play::rendering::buildings::sync_unconnected_badges)）と
    /// 左パネルの `{n} unconnected building(s)` だけ。
    ///
    /// カタログは受け取らない——置く操作はカタログを読まない（`BoardWrite::place_in` と同じ）。
    pub fn place_in(
        &mut self,
        service: ServiceRef,
        cell: (i32, i32),
        region: Option<String>,
    ) -> NodeId {
        let id = self.graph.add_node(service);
        if region.is_some() {
            self.graph.set_region(id, region);
        }
        self.pos.insert(id, cell);
        self.change_count += 1;
        id
    }

    /// 取り込みで組み上げた盤面を受け取る（docs/17 §9.1 C2b）。
    ///
    /// 対応表を返すのは、呼び側に置き場所を用意させるため。`self` に取り込むと
    /// `CityGraph` が IaC 側の正本を持ち、docs/18 §3.4 で分けた境界が消える。
    /// `#[must_use]`——捨てると、盤面のノードがどのリソースのものか分からなくなる。
    ///
    /// `change_count` を増やさない（取り込みはプレイヤーの構成変更ではない・docs/07 §5）。
    #[must_use]
    pub fn apply_board(&mut self, board: crate::board::Board) -> iac_core::NodeBindings {
        self.graph = board.graph;
        self.pos = board.positions.into_iter().collect();
        board.bindings
    }

    /// 部品を撤去する。残ったノードの接続は張り直さない——
    /// 張り直すと、プレイヤーや作者が意図して作った構成が撤去のたびに書き換わってしまう。
    pub fn remove(
        &mut self,
        proj: &crate::play::rendering::board_view::BoardProjection,
        cell: (i32, i32),
    ) {
        if let Some(id) = proj.node_at(self, cell) {
            self.remove_node(id);
        }
    }

    /// そのノードを消す（マスを経由しない）。`NodeId` を持っているならこちらを使う。
    ///
    /// `id → 座標 → id` の往復を作らないための関数——`pos` の座標を [`remove`](Self::remove) へ
    /// 渡すと、帯へ射影された Global は引けず（`node_at` は `display_pos` で探す）、その座標に
    /// 別の建物が射影されていればそちらが消える。
    pub fn remove_node(&mut self, id: NodeId) {
        if self.graph.node(id).is_none() {
            return;
        }
        self.graph.remove_node(id); // この節点に繋がる辺も一緒に落ちる
        self.pos.remove(&id);
        // 射影はここでは落とせない（`BoardProjection` は別 Resource）。代わりに
        // `BoardProjection::display_pos` が `pos` に居ないノードを `None` にする（docs/59 §17.4）
        self.change_count += 1;
    }

    /// 手動接続。意味を持たない向きは拒否する。
    /// 成立したら変更回数1（プレイヤーの操作なので数える。docs/07 §5）。
    /// 判定はサービス単位（docs/46 §12。`Role` だけでは CDN とアプリ層のキャッシュを見分けられない）。
    pub fn connect(&mut self, from: NodeId, to: NodeId, catalog: &Catalog) -> bool {
        let defs = (
            self.graph
                .node(from)
                .and_then(|n| catalog.resolve(&n.service)),
            self.graph
                .node(to)
                .and_then(|n| catalog.resolve(&n.service)),
        );
        let (Some(from_pair), Some(to_pair)) = defs else {
            return false;
        };
        // variant まで見る（docs/57 §4.3）——`link_action` と同じ答えでなければ、
        // 押せるのに繋がらない
        if !wiring::can_connect_variant(from_pair, to_pair)
            || !crate::play::input::wiring::regions_allow_link(self, catalog, from, to)
            // 需要駆動の循環はv1では拒否（docs/07 §11.2-3）。RONの検証と同じ関数を使う
            || !crate::play::input::wiring::link_keeps_graph_acyclic(self, from, to)
            || !self.graph.connect(from, to)
        {
            return false;
        }
        self.change_count += 1;
        true
    }

    /// 手動切断。実際に辺があったときだけ変更回数1。
    pub fn disconnect(&mut self, from: NodeId, to: NodeId) -> bool {
        if !self.graph.edges().contains(&(from, to)) {
            return false;
        }
        self.graph.disconnect(from, to);
        self.change_count += 1;
        true
    }

    // バリアントを直接変える入口はここに置かない（docs/22 §4.2）。`variant` は正本からの
    // 導出値で、変えるのは Properties の編集 → `edit::apply_action`（正本）→
    // `iac::projection::apply_document_to_board`（盤面）の1本だけ——近道を作ると、
    // 正本を通さずに建物とシムだけ動く経路が戻る。

    /// 門（SG簡易表現）の開閉トグル。SG設定の変更も変更回数に数える。
    pub fn toggle_gate(&mut self, id: NodeId) {
        let open = self.graph.node(id).map(|n| n.gate_open).unwrap_or(true);
        if self.graph.set_gate(id, !open) {
            self.change_count += 1;
        }
    }
}

/// 走行中のシムへ編集後のグラフを渡す（実行中の増設・スケール変更・配線の反映）。
/// シムを走らせていなければ何もしない。
///
/// 編集のたびに丸ごと差し替えるのは、シム側に「差分を適用する」APIを持たせないため
/// （持たせると編集の種類ごとに適用漏れが起きうる）。グラフは小さいのでコストも問題にならない。
pub fn sync_sim_graph(city: &CityGraph, sim: Option<&mut SimRes>) {
    if let Some(s) = sim {
        *s.sim.graph_mut() = city.graph.clone();
    }
}

/// アイソ投影。
fn iso_raw(cell: (i32, i32)) -> Vec2 {
    iso_raw_f(cell.0 as f32, cell.1 as f32)
}

/// マスの途中も指せるアイソ投影。囲いの枠線はタイルの境目（`x.5`）を通るので要る。
/// 整数側もここを通す——式を写すと、枠線だけが半タイルずれる。
fn iso_raw_f(x: f32, y: f32) -> Vec2 {
    Vec2::new((x - y) * TILE_W / 2.0, -(x + y) * TILE_H / 2.0)
}

fn iso_center() -> Vec2 {
    (iso_raw((0, 0)) + iso_raw((GRID_W - 1, GRID_H - 1))) / 2.0
}

/// タイルの中心（菱形の中心）のワールド座標。
pub fn cell_to_world(cell: (i32, i32)) -> Vec2 {
    iso_raw(cell) - iso_center()
}

/// マスの角のワールド座標（`(0.5, 0.5)` はマス `(0,0)` の右下の角）。
/// 囲いの枠は、中心どうしで結ぶと建物の上に線が乗るので、半マス外の角を結ぶ。
pub fn cell_corner_to_world(x: f32, y: f32) -> Vec2 {
    iso_raw_f(x, y) - iso_center()
}

pub(crate) fn world_to_cell(world: Vec2) -> Option<(i32, i32)> {
    let p = world + iso_center();
    let xp = p.x / (TILE_W / 2.0);
    let yp = -p.y / (TILE_H / 2.0);
    let gx = ((xp + yp) / 2.0).round() as i32;
    let gy = ((yp - xp) / 2.0).round() as i32;
    // `GLOBAL` 帯も盤面の一部として拾う（docs/28 §1.8）——弾くと帯の CloudFront を掴めない
    (0..GRID_W).contains(&gx).then_some(())?;
    // 地面（`0..GRID_H`）か、`GLOBAL` 帯（`GLOBAL_ROW`）
    ((0..GRID_H).contains(&gy) || gy == crate::play::rendering::board_view::GLOBAL_ROW)
        .then_some((gx, gy))
}

/// 建てられるマスか（docs/28 §1.8）。
///
/// `GLOBAL` 帯には建てられない——帯はどの地面にも属さないものを映す場所で、Global も
/// 通常の地面に置いて射影が帯へ移す。開けると、どのリージョンにも属さない建物が残る。
pub fn is_buildable(cell: (i32, i32)) -> bool {
    (0..GRID_W).contains(&cell.0) && (0..GRID_H).contains(&cell.1)
}

/// 奥行きソート用のZ値。画面手前（gx+gy が大きい）ほど手前に描く。
pub(crate) fn depth_z(cell: (i32, i32)) -> f32 {
    1.0 + (cell.0 + cell.1) as f32 * 0.02
}

/// 未接続かどうか。判定はここ1か所——バッジ（`rendering::buildings`）と配線ハンドル
/// （`input::wiring`）の両方が読む（docs/50 §4.2 判断8）。
pub(crate) fn is_unconnected(city: &CityGraph, id: NodeId) -> bool {
    !city.graph.edges().iter().any(|(a, b)| *a == id || *b == id)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// 建てられるマスと、画面の点から引くマスは、盤面の大きさ（`GRID_W`×`GRID_H`）で終わる
    /// （docs/29 §4.2・docs/71 R3-2 まとまり H）。定数で書く
    #[test]
    fn the_ground_ends_where_the_board_size_says() {
        for corner in [
            (0, 0),
            (GRID_W - 1, 0),
            (0, GRID_H - 1),
            (GRID_W - 1, GRID_H - 1),
        ] {
            assert!(is_buildable(corner), "{corner:?} に建てられない");
            assert_eq!(
                world_to_cell(cell_to_world(corner)),
                Some(corner),
                "{corner:?} を引けない"
            );
        }
        for outside in [(GRID_W, 0), (0, GRID_H), (-1, 0)] {
            assert!(!is_buildable(outside), "盤面の外 {outside:?} に建てられる");
            assert_eq!(
                world_to_cell(cell_to_world(outside)),
                None,
                "盤面の外 {outside:?} を引いた"
            );
        }
    }

    use sim_core::Mission;

    const M1: &str = include_str!("../../../../../assets/missions/mission01.ron");
    const M4: &str = include_str!("../../../../../assets/missions/mission04.ron");

    fn city_from(mission_src: &str) -> (CityGraph, Catalog, Mission) {
        let mission = Mission::from_ron(mission_src).expect("mission");
        let catalog = Catalog::slice_default();
        let city = CityGraph {
            graph: mission.initial.to_graph(),
            pos: default(),
            change_count: 0,
            default_region: mission.default_region().map(|s| s.to_owned()),
        };
        (city, catalog, mission)
    }

    // =========================================================================
    // 配置と配線（docs/47 §5）
    // =========================================================================

    /// 全サービスが1台ずつ居る盤面（docs/47 §5.1）。
    ///
    /// 土台を貧しくすると下の試験は鳴らない——繋がりうる相手が居ないと変異が素通りする（docs/46 §12.8）。
    /// 辺は張らない（張ると「置いても増えない」の基準が動く）。作者定義の辺を見る試験は自分で張る。
    pub(crate) fn every_service_once(catalog: &Catalog) -> CityGraph {
        let mut city = CityGraph::default();
        for (i, def) in catalog.services.iter().enumerate() {
            let id = city
                .graph
                .add_node(ServiceRef::new(&def.id, &def.default_variant().id));
            city.pos.insert(id, (i as i32 * 2, 0));
        }
        city
    }

    /// 置いても辺が1本も増えない（docs/47 §5）。
    ///
    /// サービスの一覧はカタログから導く（直書きすると、足したサービスが試験に入らない）。
    /// 土台も [`every_service_once`]——繋ぎ先が居ないと、繋ごうとする実装を戻しても何も起きない。
    #[test]
    fn placing_any_service_in_the_catalog_adds_no_edge() {
        let catalog = Catalog::slice_default();
        let base = every_service_once(&catalog);
        assert!(
            base.graph.edges().is_empty(),
            "前提: 土台に辺は無い（基準が動く）"
        );
        for def in &catalog.services {
            let mut city = every_service_once(&catalog);
            let proj = crate::play::rendering::board_view::BoardProjection::default();
            let placed = city.place(
                ServiceRef::new(&def.id, &def.default_variant().id),
                (99, 99),
            );
            assert!(
                city.graph.edges().is_empty(),
                "⚠️ **{} を置いたら辺が生えた**（配線は利用者の手だけ・docs/47）: {:?}",
                def.id,
                city.graph.edges()
            );
            assert_eq!(
                proj.node_at(&city, (99, 99)),
                Some(placed),
                "{}: 置いたノードを返していない",
                def.id
            );
        }
    }

    /// 作者定義の初期配線は残る（docs/47 §5・`initial.edges`）。
    ///
    /// 土台は全サービスが1つずつ（docs/47 §5.1）——M1 だけだと、
    /// 「Cache に触る腕だけが辺を消す」変異が素通りする。
    #[test]
    fn placing_never_removes_an_author_defined_edge() {
        let catalog = Catalog::slice_default();
        // 作者が引いた辺のつもりで、繋げる組を全部張っておく
        let mut base = every_service_once(&catalog);
        let ids: Vec<NodeId> = base.graph.nodes().iter().map(|n| n.id).collect();
        for a in &ids {
            for b in &ids {
                base.connect(*a, *b, &catalog);
            }
        }
        let authored = base.graph.edges().to_vec();
        assert!(!authored.is_empty(), "前提: 作者定義の辺が在る");

        for def in &catalog.services {
            let mut city = CityGraph {
                graph: base.graph.clone(),
                pos: base.pos.clone(),
                ..Default::default()
            };
            city.place(
                ServiceRef::new(&def.id, &def.default_variant().id),
                (99, 99),
            );
            assert_eq!(
                city.graph.edges(),
                authored.as_slice(),
                "⚠️ **{} を置いたら作者定義の辺が変わった**",
                def.id
            );
        }

        // ミッションの実物でも見る（M1 / M4 の初期構成）
        for src in [M1, M4] {
            let (mut city, _catalog, _) = city_from(src);
            let before = city.graph.edges().to_vec();
            city.place(ServiceRef::new("ec2", "t3.micro"), (6, 4));
            assert_eq!(city.graph.edges(), before.as_slice());
        }
    }

    /// M1 の想定解（EC2増設）・M4 の想定解（Lambda追加）が手で組める（docs/47 §5）。
    /// ゴールデンはグラフを直接組むのでこの経路を通らず、ここでしか守れない。
    #[test]
    fn the_intended_solution_can_still_be_wired_by_hand() {
        // M1: 増やした EC2 を LB と DB の間へ入れる
        let (mut city, catalog, _) = city_from(M1);
        let new = city.place(ServiceRef::new("ec2", "t3.micro"), (6, 4));
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let rds = city.graph.nodes_of_service("rds").next().unwrap();
        assert!(city.connect(alb, new, &catalog), "LBから流量を引ける");
        assert!(city.connect(new, rds, &catalog), "DBへ書ける");

        // M4: 増やした Lambda をキュー消費側に付ける
        let (mut city, catalog, _) = city_from(M4);
        let new = city.place(ServiceRef::new("lambda", "mem-128"), (11, 4));
        let sqs = city.graph.nodes_of_service("sqs").next().unwrap();
        let rds = city.graph.nodes_of_service("rds").next().unwrap();
        assert!(city.connect(sqs, new, &catalog), "キューから受けられる");
        assert!(city.connect(new, rds, &catalog), "DBへ書ける");
    }

    /// 手で繋ぐときの条件は1つも緩んでいない（docs/47 §5）。手動が唯一の道なので、緩むと
    /// 引けてはいけない辺が引ける。
    ///
    /// | 条件 | ここで見る | 他で見る |
    /// |---|---|---|
    /// | `can_connect`（向き） | ✅ | `board::wiring` の試験 |
    /// | リージョン | ✅ | `input::wiring` の `a_link_across_regions_is_rejected_with_its_own_reason` |
    /// | VPC | — （判定は `link_action` 側） | `tests/subnet_move.rs` |
    /// | 非巡回 | 下の注記 | `input::wiring` の `a_link_that_would_close_a_loop_is_refused` |
    ///
    /// 非巡回だけは「わざと壊して落ちる」形にできない——`can_connect` が許す辺の集合が
    /// サービス単位で非巡回（`input::wiring::the_edges_that_can_actually_be_drawn_are_still_acyclic`）
    /// なので、ノード側にも輪は作れず、`connect` の非巡回検査はいま到達しない安全網である。
    /// 消してよいわけではない——`can_connect` に辺を1組足すと到達しうる。
    #[test]
    fn a_hand_drawn_link_still_needs_every_condition() {
        let (mut city, catalog, _) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let rds = city.graph.nodes_of_service("rds").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();

        // 1) 向き（`can_connect`）——逆向きも輪になる向きも、ここで断たれる
        assert!(!city.connect(alb, rds, &catalog), "LB→DB直結が通った");
        assert!(!city.connect(rds, alb, &catalog), "DB→LBの逆流が通った");

        // 2) リージョン
        let far = city.place_in(
            ServiceRef::new("rds", "db.t3.small"),
            (9, 9),
            Some("us-east-1".into()),
        );
        assert!(!city.connect(ec2, far, &catalog), "海を渡る線が引けた");

        // 輪でない追加は通る——固めないと「全部断る」でも通ってしまう
        let extra = city.place(ServiceRef::new("ec2", "t3.micro"), (7, 7));
        assert!(city.connect(alb, extra, &catalog), "普通の追加まで断った");
    }

    /// 置いた直後の建物に未接続の印が出る（docs/47 §3-C・C2）。報せるのはこの印だけなので、
    /// 効かないと「押しても何も起きない」ように見える。
    #[test]
    fn a_freshly_placed_building_is_marked_unconnected() {
        let (mut city, catalog, _) = city_from(M1);
        let new = city.place(ServiceRef::new("ec2", "t3.micro"), (6, 4));
        assert!(
            is_unconnected(&city, new),
            "⚠️ **置いた直後の建物に未接続の印が付かない**"
        );
        // 繋いだら消える（印が出っぱなしにならない）
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        assert!(city.connect(alb, new, &catalog));
        assert!(!is_unconnected(&city, new), "繋いだのに印が残っている");
        // 切ったらまた出る
        assert!(city.disconnect(alb, new));
        assert!(is_unconnected(&city, new), "切ったのに印が出ない");
    }

    #[test]
    fn removing_does_not_rewire_the_rest() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        // 撤去のたびに張り直すと、プレイヤーが組んだ構成が勝手に書き換わる
        let (mut city, _catalog, _) = city_from(M1);
        city.place(ServiceRef::new("ec2", "t3.micro"), (6, 4));
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let first_ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        // 手で1本切ってから撤去する
        city.disconnect(alb, first_ec2);

        city.remove(&proj, (6, 4));

        assert!(
            !city.graph.edges().contains(&(alb, first_ec2)),
            "撤去をきっかけに切った辺が復活しないこと"
        );
    }

    #[test]
    fn manual_connect_rejects_invalid_direction_and_counts_changes() {
        let (mut city, catalog, _) = city_from(M1);
        let alb = city.graph.nodes_of_service("alb").next().unwrap();
        let rds = city.graph.nodes_of_service("rds").next().unwrap();
        let ec2 = city.graph.nodes_of_service("ec2").next().unwrap();
        let base = city.change_count;

        assert!(!city.connect(alb, rds, &catalog), "LB→DB直結は拒否");
        assert_eq!(city.change_count, base, "拒否された操作は数えない");

        assert!(city.disconnect(alb, ec2), "既存の辺は切れる");
        assert_eq!(city.change_count, base + 1, "手動切断は変更1");
        assert!(city.connect(alb, ec2, &catalog), "繋ぎ直せる");
        assert_eq!(city.change_count, base + 2, "手動接続も変更1");
        assert!(!city.disconnect(alb, rds), "無い辺の切断は何もしない");
        assert_eq!(city.change_count, base + 2, "空振りは数えない");
    }
}
