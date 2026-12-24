//! 盤面のノードをシムが読む形（`NodeInfo`）にしたものと、その状態の出し入れ。
//! 入口・伸縮・「捌ける上限」など、画面も読む規則の正本もここに置く。
//!
//! 有効リージョンの規則は `play` 側の表示と同じ（docs/28 §1.0）。`Scope::Global` はどこにも属さない。

use crate::catalog::{
    Axis, AxisValues, Catalog, Elastic, PricingComponent, Role, ServiceDef, Variant,
};
use crate::concurrency::ConcurrencyLimit;
use crate::graph::{Graph, NodeId};

/// 走らせる前に読める「捌ける上限」（docs/43 段2・docs/66 受入4）。
///
/// 画面がこの上限を出すには台数が要る。画面側で台数の規則を綴り直すと画面とシムが
/// 別々の上限を言い始めるので、`Simulation` が t=0 で使う値と同じ規則からここで出す。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignCapacity {
    /// 走り始めの台数。伸縮しないものは 1
    pub units_now: u32,
    /// 増えきったときの台数。伸縮しないものは `units_now` と同じ
    pub units_max: u32,
    /// 1台が捌ける上限（件/秒）
    pub per_unit: f64,
    /// 最も余裕の無い軸。台数では変わらない（全軸が同じ倍率で増える）
    pub axis: Option<Axis>,
}

impl DesignCapacity {
    /// 走り始めに捌ける上限（件/秒）。
    pub fn now(&self) -> f64 {
        f64::from(self.units_now) * self.per_unit
    }

    /// 増えきったときに捌ける上限（件/秒）。
    pub fn scaled(&self) -> f64 {
        f64::from(self.units_max) * self.per_unit
    }

    /// 台数が増えるか。画面が「いま」と「最大」を出し分けるのに読む。
    pub fn grows(&self) -> bool {
        self.units_max > self.units_now
    }
}

/// そのノードに効く伸縮設定（docs/43 段2）。
///
/// 正本から導けていればノードの値、無ければカタログ。この選び方はここ1本
/// （[`crate::SimulationPlan`] もこれを通る）。2つを混ぜない——`iac_core::elastic` が範囲を一組で決めている。
pub fn effective_elastic(node: &crate::graph::Node, variant: &Variant) -> Option<Elastic> {
    node.elastic.clone().or_else(|| variant.elastic.clone())
}

/// 走らせる前の上限（台数こみ）。
///
/// `units_now` は `Simulation` が t=0 に使う台数と同じ——開始台数が読めていればその値、
/// 無ければ範囲の下限（`Simulation::with_inputs` と `units_for` の規則）。
pub fn design_capacity(node: &crate::graph::Node, variant: &Variant) -> DesignCapacity {
    // 1件あたりの重さの既定もここから（画面が `unwrap_or_default` を綴らない）
    let per_request = node.workload.unwrap_or_default().per_request();
    let (per_unit, axis) = variant.effective_resources().tightest(&per_request);
    match effective_elastic(node, variant) {
        // 伸縮しないものは1台。`Option` で「台数が無い」を表さない（画面が2通りの書き方を持つ）
        None => DesignCapacity {
            units_now: 1,
            units_max: 1,
            per_unit,
            axis,
        },
        Some(e) => DesignCapacity {
            units_now: node.start_units.unwrap_or(e.min_units),
            units_max: e.max_units,
            per_unit,
            axis,
        },
    }
}

/// tick 計算用に事前解決したノード情報（カタログ参照を借用せず持ち回るためのコピー）。
pub(super) struct NodeInfo {
    pub(super) id: NodeId,
    pub(super) role: Role,
    /// 1ユニットあたりの4軸容量（省略時は4軸すべて capacity_rps）
    pub(super) resources: AxisValues,
    /// 1リクエストあたりの4軸消費（省略時は4軸すべて 1.0）
    pub(super) workload: AxisValues,
    pub(super) base_latency: f64,
    pub(super) gate_open: bool,
    /// 配置リージョン（docs/07 §10）。`scope=Global` のサービスは None（リージョンに属さない）
    pub(super) region: Option<String>,
    /// このノードの料金係数。Global は適用外で常に 1.0（docs/07 §10.2-6）
    pub(super) price_factor: f64,
    /// 需要の発生リージョンからこのノードまでの片道距離（ms）。Global は 0（エッジ＝ユーザー近傍）
    pub(super) region_distance: f64,
    /// 解決済みの課金明細（docs/06 課金明細）。コストの計算元はここ1本
    pub(super) pricing: Vec<PricingComponent>,
    pub(super) hit_ratio: f64,
    pub(super) elastic: Option<Elastic>,
    /// 需要を LB の前で受けるか（docs/46 §10）——サービスが宣言する。
    /// `Role::Cache` では決めない（アプリ層のキャッシュは需要を横取りしない）
    pub(super) edge_cache: bool,
    /// 並行実行の上限（docs/19 §2）。`Node::reserved_concurrency` を写しただけで、
    /// どこから来た数かは知らない（台帳→`Node` の射影は `game_app` の仕事）。
    /// Role で絞らずに全ノードぶん持つ——絞る判断は使う側（`admit_serverless`）の1か所
    pub(super) concurrency: ConcurrencyLimit,
    /// 常時ウォームな実行環境の数（docs/21）。`None` = 設定なし。
    /// `Some(0)` は設定として不正（実物の最小は1）で、`validate_provisioned` が止める
    pub(super) provisioned: Option<u32>,
    /// コールドスタートの追加レイテンシ（ms・variant から引く）。
    /// `duration` には足さない（docs/21 §2.2）——足すとスロット需要まで太る
    pub(super) cold_start_ms: f64,
    /// 実行時間の上限（秒・docs/22 §4.1）。`None` = 上限なし
    pub(super) timeout_sec: Option<f64>,
    /// `/tmp` の容量（MB）。`None` = 既定 512MB（無料ぶんだけ）
    pub(super) ephemeral_storage_mb: Option<u32>,
    /// 1呼び出しあたりのトークン量（docs/60 §3.1）。効くのは `Role::Inference` だけ。
    ///
    /// `Node::tokens` を写しただけで、どこから来た数かは知らない。`None` のときは
    /// `TokenUsage::GAME_DEFAULT` へ倒す（0 にすると無料のサービスに見える）。
    /// 倒し方は `Simulation::resolve_nodes` にある。
    pub(super) tokens: crate::graph::TokenUsage,
}
/// このサービスに外部からの入口を付けられるか（docs/25 §4）。
///
/// 決めるのはシムの側——「受けられる段が在るか」の話なので、画面（`game_app` の
/// `play/ui/sim_section.rs` の `traffic_support`）はここを写すだけにする。
/// 一致は `game_app` の `tests/sim_inputs.rs` が全 Role について見る。
pub fn accepts_traffic(def: &ServiceDef) -> bool {
    // サービスが宣言する（docs/46 §10）。Role では決められない——`Cache` には CloudFront
    // （外から叩ける）と ElastiCache（VPC の中からしか叩けない）が同居する。
    //
    // 受けられるものの理由: Cache＝ノード別の到着が既に在る／Storage＝直配信／LB＝段への注入。
    // Compute / Serverless は docs/19 §10 の①収集（到着元キーの拡張）が要り、
    // Queue への外部投入はイベント駆動の段、Database は終端であって入口ではない。
    def.accepts_traffic
}
/// 盤面に宣言された入口（ノード別・rps。docs/25 §4）。
///
/// 要求量を作るのはここ1本（docs/25 §5）——tick の `requested_rps` も、各段への注入も、
/// 画面の需要カーブも同じこれを読む。`node_stats` / `edge_flows` など盤面の遍歴からは
/// 作らない: `ALB → Lambda → DB` と流れた1リクエストを各ノードで足せば三重に数える。
///
/// 載らないもの:
///
/// | 落とすもの | なぜ |
/// |---|---|
/// | カタログで解決できないノード | シムに参加していない（`resolve_nodes` と同じ線） |
/// | 受けられない Role（[`accepts_traffic`]） | 注入する段が無い。数えると要求だけ増えて必ず落ちる |
/// | 使えない rps（[`TrafficSource::is_valid`](crate::graph::TrafficSource::is_valid)） | 0・負・NaN。画面は `parse_rps` で止めるが、手で書いたセーブでは入りうる |
/// | 配るもの（`Role::EventRouter`） | 要求ではなく出来事なので [`event_inflow`] が持つ |
pub fn injected_traffic(graph: &Graph, catalog: &Catalog) -> Vec<(NodeId, f64)> {
    graph
        .nodes()
        .iter()
        .filter_map(|n| {
            let source = n.traffic?;
            if !source.is_valid() {
                return None;
            }
            let (def, _) = catalog.resolve(&n.service)?;
            // 配るものはここに載せない（docs/56 §5.1）。入口は2種類ある:
            //
            // | 要求の入口 | ALB・API Gateway・CDN・S3。待つ人が居るので `requested` に載る |
            // |---|---|
            // | 出来事の入口 | スケジュール規則。待つ人が居ないので載らない |
            //
            // 発火は `served` に入らない（docs/41 §4.3）ので、ここへ載せると `requested` にだけ乗って
            // 必ず落ちる（配れているのに「落ちた」と出る）
            if def.role == Role::EventRouter {
                return None;
            }
            accepts_traffic(def).then_some((n.id, source.rps))
        })
        .collect()
}

/// シナリオの需要が入る建物（盤面の順・docs/61 §3.4）。等分で入る。
///
/// エッジのキャッシュが在ればそれだけ、無ければ全部の LB。どちらも無ければ、需要は行き先が無く落ちる。
/// 実際に配るのは `serve_caches` と `collect_arrivals` で、同じ答えになることは `tests/traffic.rs` が見る。
///
/// 手で置いた入口（[`injected_traffic`]）は入らない——そちらは需要に足される別の量。
pub fn demand_entrances(graph: &Graph, catalog: &Catalog) -> Vec<NodeId> {
    let of = |is: fn(&ServiceDef) -> bool| -> Vec<NodeId> {
        let here = graph.nodes().iter();
        here.filter(|n| catalog.resolve(&n.service).is_some_and(|(def, _)| is(def)))
            .map(|n| n.id)
            .collect()
    };
    let edges = of(|def| def.edge_cache);
    if edges.is_empty() {
        of(|def| def.role == Role::LoadBalancer)
    } else {
        edges
    }
}

/// 配るものへ外から届く出来事の量（rps・docs/56 §5.1）。
///
/// [`injected_traffic`] と混ぜない——あちらは要求で、こちらは出来事
/// （待つ人が居ないので、可用性にもレイテンシにも載らない）。
///
/// 次の2つを足す（docs/56 §5.1「両方あるなら加算」）——実物でも `EventPattern` と
/// `ScheduleExpression` は独立に発火する:
///
/// | `Node::traffic` | 人が打った量——上流が publish する量は人しか知らない |
/// |---|---|
/// | `Node::schedule_rps` | `rate(...)` から導いた量——手入力させない（式が正本） |
pub fn event_inflow(graph: &Graph, catalog: &Catalog) -> Vec<(NodeId, f64)> {
    graph
        .nodes()
        .iter()
        .filter_map(|n| {
            let (def, _) = catalog.resolve(&n.service)?;
            if def.role != Role::EventRouter {
                return None;
            }
            // 手入力は効かないとき足さない——`traffic` の値は残すが、正本が「何にも反応しない」
            // と言っているなら発火しない（画面が「入口ではない」と言うのとそろえる）
            let by_hand = n
                .traffic
                .filter(|t| t.is_valid() && n.hand_events_enabled)
                .map_or(0.0, |t| t.rps);
            let by_schedule = n.schedule_rps.unwrap_or(0.0);
            let total = by_hand + by_schedule;
            (total > 0.0).then_some((n.id, total))
        })
        .collect()
}
/// 盤面に宣言された入口の合計（rps）。画面の需要カーブが読む。
///
/// 合計だけを別に組み立てない——[`injected_traffic`] を畳むだけにしてある。
pub fn injected_total(graph: &Graph, catalog: &Catalog) -> f64 {
    injected_traffic(graph, catalog)
        .iter()
        .map(|(_, rps)| *rps)
        .sum()
}

/// DB へ到達しない処理経路（docs/49 §4）——入口配下のワーカーのうち、Database へ
/// 届かないものを盤面の順で返す。
///
/// 達成条件（`clear.require_db_path`）が未達になる理由の在り処であって、判定そのものではない。
/// 判定は [`SimSummary::served_without_db_path`](crate::SimSummary::served_without_db_path)
/// （シムの物理が作った数）が持つ。ここは走らせる前に画面へ出すための読み方で、
/// 2つの数え方を持たないために「どのワーカーか」だけを返し、量は返さない。
///
/// `can_connect` は見ない——「引いてよい辺か」ではなく「いま張ってある辺か」（docs/49 §5.1）。
///
/// | 数える範囲 | |
/// |---|---|
/// | LB 配下の Compute / Serverless | 同期の要求を捌くのはここだけ（`tick` の段3） |
/// | キュー消費側は数えない | `served` に入るのは投入の成功（202）で、消費の成否ではない（docs/19 §10） |
/// | キャッシュの向こうの DB は到達に数える | `worker → cache → db` は繋がっている（シムの `db_targets` と同じ規則） |
/// | 門は見ない | 閉じているのは「繋がっているが今は通れない」で、そちらは `blocked` が語る |
pub fn workers_without_db_path(graph: &Graph, catalog: &Catalog) -> Vec<NodeId> {
    // カタログで解決できないノードは Role を持たない（`resolve_nodes` と同じ線）——
    // シムに参加していないものを数えない
    let role_of =
        |id: NodeId| -> Option<Role> { graph.node(id).and_then(|n| catalog.role_of(&n.service)) };
    let reaches_db = |id: NodeId| -> bool {
        graph.targets_of(id).any(|t| match role_of(t) {
            Some(Role::Database) => true,
            // キャッシュは中継——向こう側に DB が在って初めて経路になる（docs/49 §3 受入2）
            Some(Role::Cache) => graph
                .targets_of(t)
                .any(|d| role_of(d) == Some(Role::Database)),
            _ => false,
        })
    };
    let mut out: Vec<NodeId> = Vec::new();
    for lb in graph
        .nodes()
        .iter()
        .filter(|n| role_of(n.id) == Some(Role::LoadBalancer))
    {
        for w in graph.targets_of(lb.id) {
            if !matches!(role_of(w), Some(Role::Compute) | Some(Role::Serverless)) {
                continue;
            }
            // 複数の LB にぶら下がっていても1件（`workers` の集め方と同じ）
            if !out.contains(&w) && !reaches_db(w) {
                out.push(w);
            }
        }
    }
    out
}

pub(super) fn state_of(list: &[(NodeId, f64)], id: NodeId) -> Option<f64> {
    list.iter().find(|(n, _)| *n == id).map(|(_, v)| *v)
}

pub(super) fn set_state(list: &mut Vec<(NodeId, f64)>, id: NodeId, value: f64) {
    match list.iter_mut().find(|(n, _)| *n == id) {
        Some((_, v)) => *v = value,
        None => list.push((id, value)),
    }
}

pub(super) fn set_state_add(list: &mut Vec<(NodeId, f64)>, id: NodeId, add: f64) {
    match list.iter_mut().find(|(n, _)| *n == id) {
        Some((_, v)) => *v += add,
        None => list.push((id, add)),
    }
}

/// 同じワーカーの利用率は足す（docs/41 §5-5）。
///
/// 別々に積むと、表示側の `max` が片方を捨てる——同期入力と発火が各 50% なら、
/// 実際は 100% なのに 50% と出る（受付 `admit` は合算している）。
/// LB と DB には使わない——あちらは段全体の1つの値を台数ぶん積んでおり、足すと台数倍になる。
pub(super) fn add_util(utils: &mut Vec<(NodeId, f64)>, id: NodeId, util: f64) {
    match utils.iter_mut().find(|(i, _)| *i == id) {
        Some((_, u)) => *u += util,
        None => utils.push((id, util)),
    }
}

/// 混雑によるレイテンシ倍率。利用率が 1.0 に近づくほど急増する（明示的なキューは持たない混雑モデル近似）。
pub(super) fn congestion_factor(utilization: f64) -> f64 {
    1.0 / (1.0 - utilization.min(0.95))
}

/// 1ユニットあたりの実効スループット容量（rps）とボトルネック軸。
///
/// docs/07 §9.2 の互換規則により、`resources` も `workload` も省略なら4軸すべて
/// `capacity_rps / 1.0` になり、`capacity_rps` と厳密に同じ値・ボトルネック軸は `None`（Generic）。
pub(super) fn unit_capacity(info: &NodeInfo) -> (f64, Option<Axis>) {
    info.resources.tightest(&info.workload)
}

pub(super) fn units_for(list: &[(NodeId, f64)], info: &NodeInfo) -> f64 {
    match &info.elastic {
        None => 1.0,
        Some(e) => state_of(list, info.id).unwrap_or(e.min_units as f64),
    }
}

#[cfg(test)]
mod design_capacity_tests {
    use super::*;
    use crate::ServiceRef;
    use crate::catalog::Catalog;
    use crate::graph::{Graph, Node};

    fn variant_with(elastic: Option<Elastic>) -> Variant {
        let catalog = Catalog::slice_default();
        let (_, v) = catalog
            .resolve(&ServiceRef::new("ec2", "t3.medium"))
            .expect("カタログに在る");
        let mut v = v.clone();
        v.elastic = elastic;
        v
    }

    fn a_node() -> Node {
        let mut g = Graph::new();
        let id = g.add_node(ServiceRef::new("ec2", "t3.medium"));
        g.node(id).expect("いま置いた").clone()
    }

    fn range(min: u32, max: u32) -> Elastic {
        Elastic {
            min_units: min,
            max_units: max,
            target_util: 0.6,
            scale_per_min: 1,
        }
    }

    #[test]
    fn a_fixed_service_is_one_unit() {
        // 「台数が無い」を `Option` で表さない（画面が2通りの書き方を持つ）
        let cap = design_capacity(&a_node(), &variant_with(None));
        assert_eq!((cap.units_now, cap.units_max), (1, 1));
        assert!(!cap.grows(), "⚠️ **伸びないものが伸びることになっている**");
        assert_eq!(cap.now().to_bits(), cap.scaled().to_bits());
    }

    #[test]
    fn an_elastic_service_starts_at_the_floor_and_grows_to_the_ceiling() {
        let cap = design_capacity(&a_node(), &variant_with(Some(range(2, 10))));
        // 開始台数が読めていなければ範囲の下限（`units_for` と同じ規則）
        assert_eq!((cap.units_now, cap.units_max), (2, 10));
        assert!(cap.grows());
        assert_eq!(cap.now(), 2.0 * cap.per_unit);
        assert_eq!(cap.scaled(), 10.0 * cap.per_unit);
    }

    #[test]
    fn the_start_from_the_source_wins_over_the_floor() {
        let mut node = a_node();
        // 正本の `DesiredCapacity` が読めたとき（docs/43 段2）
        node.start_units = Some(4);
        let cap = design_capacity(&node, &variant_with(Some(range(2, 10))));
        assert_eq!(cap.units_now, 4);
    }

    #[test]
    fn the_node_overrides_the_catalog() {
        // 混ぜない——正本から導けていればノードの値、無ければカタログ
        let mut node = a_node();
        node.elastic = Some(range(3, 12));
        let cap = design_capacity(&node, &variant_with(Some(range(1, 4))));
        assert_eq!((cap.units_now, cap.units_max), (3, 12));
    }

    #[test]
    fn the_axis_does_not_move_with_the_units() {
        // 全軸が同じ倍率で増えるので、詰まる軸は台数に依らない
        let node = a_node();
        let fixed = design_capacity(&node, &variant_with(None));
        let grows = design_capacity(&node, &variant_with(Some(range(1, 8))));
        assert_eq!(fixed.axis, grows.axis);
        assert_eq!(fixed.per_unit.to_bits(), grows.per_unit.to_bits());
    }
}
