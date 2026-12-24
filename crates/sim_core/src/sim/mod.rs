//! シミュレーション本体（`Simulation`）と、1 tick の段が共有する型。
//!
//! 1 tick = 1分。段の順は `tick.rs` が持ち、各段は別ファイル
//! （`cache.rs`・`storage.rs`・`routing.rs`・`admission.rs`・`workers.rs`・`database.rs`・
//! `scaling.rs`・`queue.rs`・`events.rs`・`cost.rs`）に置く（docs/71 R5-9）。

use std::collections::BTreeMap;

use rand::{SeedableRng, rngs::StdRng};

use crate::catalog::{Axis, AxisValues, Catalog, Role, Scope};
use crate::concurrency::{self, ConcurrencyLimit};
use crate::graph::{Graph, NodeId};
use crate::mission::{EdgeSpec, Mission};

mod admission;
mod cache;
mod cost;
mod database;
mod events;
mod nodes;
mod queue;
mod report;
mod routing;
mod scaling;
mod storage;
mod tick;
mod workers;

use admission::LambdaTimes;
use cost::CostAccum;
use nodes::NodeInfo;
pub use nodes::{
    DesignCapacity, accepts_traffic, demand_entrances, design_capacity, effective_elastic,
    event_inflow, injected_total, injected_traffic, workers_without_db_path,
};
use report::weighted_p95;
pub use report::{
    CostLine, EntryFlow, NodeStat, RegionConcurrency, ReservationProblem, SimSummary, TickReport,
};

/// 「件/分」で書かれた量を内部の流量（rps）へ換算する係数。
/// 値は `MINUTES_PER_HOUR` と同じ 60 だが意味が違うので定数を分ける
/// （時間→分 と 分→秒 を同じ名前で兼用すると、単位の間違いに気づけなくなる）。
const SECONDS_PER_MINUTE: f64 = 60.0;

/// Queue ドレインの計画（docs/19 §10 ①収集）。
///
/// 候補量は backlog とコンシューマの容量だけで決める——DB の残容量を見ない。
/// 見ると `Queue候補 ← DB残容量 ← LB段の受付 ← 全Lambdaの到着（Queue候補を含む）`
/// という輪になり、固定点反復を入れない方針（§5）と衝突する。
/// DB 側の不足は実行はしたが後段で失敗した量（`dropped`）として後で扱う。
///
/// 段の本体はこの計画を読むだけ——候補を本体で組み直すと、片方だけ直して食い違う。
struct DrainPlan<'a> {
    queue: NodeId,
    /// tick 開始時点の滞留（＝候補を決めた元の値）。本体の引き算もこの値から行う
    backlog: f64,
    consumers: Vec<&'a NodeInfo>,
    /// コンシューマ1つあたりの候補量（rps）
    per_consumer: f64,
    /// コンシューマが DB へ書くか。`served` の判定にだけ使う（候補には効かせない）
    needs_db: bool,
}

/// 同じ辺への流量は1本にまとめる（docs/48 §9）。
///
/// キャッシュ越しの `cache → db` はワーカーの数だけ書き手が居る。生 `push` だと同じ辺が
/// 何本も並び、`find` で最初の1本しか読まない辺インスペクタに「流量: 1台ぶん」と出る。
///
/// 既存の `push` を一斉にこれへ変えない——同じ辺を複数回押している他の段（キュー消費など）の
/// 並びまで動く。必要な所だけをこの関数に通す。
fn add_flow(flows: &mut Vec<(NodeId, NodeId, f64)>, from: NodeId, to: NodeId, rps: f64) {
    match flows
        .iter_mut()
        .find(|(f, t, _)| *f == from && *t == to)
        .map(|(_, _, v)| v)
    {
        Some(v) => *v += rps,
        None => flows.push((from, to, rps)),
    }
}

/// ワーカーから見た DB 1台ぶんの呼び先（docs/46 段4）。
///
/// `via_cache` は描画のためだけに持つ——負荷の計算はどちらでも変わらない。持たないと、
/// キャッシュ越しの DB への流量を盤面に無い `worker → db` に積み、キャッシュの線に
/// 1つも流れない（docs/48 §9。計算は合っていて絵だけが嘘になる）。
#[derive(Clone, Copy)]
struct DbTarget {
    id: NodeId,
    /// 呼び出し倍率などの辺の定義。その DB へ実際に入る辺のもの——
    /// キャッシュ越しなら `cache → db` の辺、直結なら `worker → db` の辺
    spec: EdgeSpec,
    /// どの辺を通って届くか——`Some(cache)` なら `worker → cache` と `cache → db` の2本、
    /// `None` なら `worker → db` の1本。直結の辺が在れば直結が勝つ（収集側の規則）
    via_cache: Option<NodeId>,
}

/// 走行の入力のうち、呼び側が用意するもの（docs/66 の決めること9）。
///
/// `Mission` にも `Graph` にも属さないものを束ねる——引数を増やし続けない。
/// 盤面の状態は入れない（`Graph` が持つ）。
#[derive(Debug, Clone, Default)]
pub struct SimInputs {
    /// 解決済みのジョブ——RON の添字ではない（2026-09-03）
    pub jobs: Vec<crate::mission::ResolvedJob>,
    /// 盤面へ入ってくる量に掛ける倍率。既定は ×1.0
    pub scale: crate::LoadScale,
}

/// 設計から確定した、実行専用の入力（docs/59 §8・§16 手順2）。
///
/// | Plan（これ） | 設計から作る入力——ミッション・カタログ・盤面・`SimInputs`。時刻を持たない |
/// |---|---|
/// | Session（[`Simulation`]） | 実行中の履歴——時刻・滞留・累計・RNG |
///
/// - 開始・再開始だけが Plan から Session を作る（[`SimulationPlan::start`]）——設計を変える
///   たびに作り直さない。一時停止中の編集は Session の盤面へ同期する（`sync_sim_graph`・
///   docs/02 §1.2 の製品仕様）。
/// - いまは詰め替えだけ（docs/59 §11）。Command 境界と将来の compile（overrides の畳み込み）が
///   ここに乗る。転送しかしないまま残ったら消す（docs/59 §14）。
/// - 本番の生成はこの型を通る（`game_app` の `start_sim` が唯一の入口）——番人が
///   `Simulation::new` の直呼びを止めている。試験は [`Simulation::new`] を直接使ってよい
///   （番人の牙を保つため・docs/59 §15.5）。
pub struct SimulationPlan {
    mission: Mission,
    catalog: Catalog,
    graph: Graph,
    inputs: SimInputs,
}

impl SimulationPlan {
    /// 設計状態から実行入力を確定する。
    ///
    /// overrides や導出スケジュールは、呼び側が既に `Graph` のノードへ焼き込んでいる
    /// （`apply_event_entry` 等。ここへ移すのが将来の compile・docs/59 §8.1）。
    /// ジョブは呼び側が解いて渡す（docs/66 の決めること3）——`mission.jobs` の添字は
    /// `initial.nodes` の並びに紐づくので、撤去・追加した後の盤面では別の建物を指す。
    /// `game_app` は `LogicalId` から解く。`sim_core` の試験は [`Mission::jobs_by_index`] を使ってよい。
    pub fn new(mission: Mission, catalog: Catalog, graph: Graph, inputs: SimInputs) -> Self {
        Self {
            mission,
            catalog,
            graph,
            inputs,
        }
    }

    /// Plan から Session を作る——ライフサイクル上の唯一の入口（docs/59 §8.1）。
    pub fn start(self) -> Simulation {
        Simulation::with_inputs(self.mission, self.catalog, self.graph, self.inputs)
    }
}

/// 決定的シミュレーション本体。1 tick = 1分。
/// 経路: [Cache?] → [LB] → [Compute/Serverless] → [DB | Queue]、Queue → [ワーカー] → [DB]。
/// enqueue 成功=202 Accepted として同期 served に数え、非同期処理は backlog のドレインで表現する。
///
/// docs/59 の語彙では、これが `SimulationSession`（時刻・滞留・累計・RNG を持つ実行中の履歴）。
/// 改名はしない——試験と番人を一斉に書き換えると、鳴らなくなった番人に気付けない（docs/59 §15.5）。
pub struct Simulation {
    mission: Mission,
    catalog: Catalog,
    graph: Graph,
    /// 呼び側が用意した入力（ジョブと倍率）。`mission.jobs`（RON の添字）を直に読まない
    inputs: SimInputs,
    /// 走行中に外から届いた出来事（宛先ノード, 件数/秒）。
    ///
    /// 次の [`Simulation::tick`] 1回だけ有効な一時入力（[`Simulation::deliver_arrivals`] で入れ、
    /// `tick` が消費する）。設計状態ではないので、保存にも書き出しにも出ない。
    delivered: Vec<(NodeId, f64)>,
    t_min: u32,
    total_requests: f64,
    served_requests: f64,
    /// DB を1度も経由せずに捌いた累計（リクエスト数・docs/49 §4）。
    /// `served_requests` の部分集合であって差分ではない。達成条件 `clear.require_db_path` だけが見る
    served_without_db_requests: f64,
    blocked_requests: f64,
    /// 並行実行の枠で弾かれた累計（リクエスト数）。独立に積む（引き算で作らない）
    throttled_requests: f64,
    cost_usd: f64,
    /// 明細別の累計。総額 cost_usd とは別に積む（総額の加算順を変えないため）
    cost_lines: CostAccum,
    /// ノード別の累計（リザルトの内訳用）
    node_cost_total: Vec<(NodeId, f64)>,
    /// Queue ノードごとの滞留リクエスト数
    backlogs: Vec<(NodeId, f64)>,
    /// 直近 tick に投入され、まだ取り出す機会が無かった量（リクエスト数）。
    ///
    /// 投入はドレインの後に積むので（docs/19 §10「2つ目の循環」）、このぶんは掃けずに
    /// 残っているわけではない。滞留として数えると、流入が続く限りキューを空にできない
    fresh_enqueued: f64,
    /// elastic ノードごとの現在ユニット数
    elastic_units: Vec<(NodeId, f64)>,
    /// (レイテンシms, リクエスト数) の重み付きサンプル。P95 算出用
    latency_samples: Vec<(f64, f64)>,
    rng: StdRng,
}

/// 1 tick の入力（docs/71 R5-1）——tick の頭で決まり、段はここを読むだけ。
struct TickInputs {
    t: u32,
    demand: f64,
    /// 入口ごとの量（倍率を掛けた後）
    injected: Vec<(NodeId, f64)>,
    injected_total: f64,
    requested: f64,
    infos: Vec<NodeInfo>,
    /// この tick 中の容量は tick 開始時点のユニット数で決まる（スケールは次 tick から効く）
    unit_state: Vec<(NodeId, f64)>,
    job_cons: Vec<(NodeId, AxisValues)>,
}

impl TickInputs {
    fn info_of(&self, id: NodeId) -> Option<&NodeInfo> {
        self.infos.iter().find(|i| i.id == id)
    }

    fn injected_of(&self, id: NodeId) -> f64 {
        nodes::state_of(&self.injected, id).unwrap_or(0.0)
    }

    /// 実効容量 = ユニット数 × 1ユニットあたりの実効容量（＝最も余裕の無い軸で決まる）
    fn raw_cap(&self, i: &NodeInfo) -> f64 {
        nodes::units_for(&self.unit_state, i) * nodes::unit_capacity(i).0
    }

    /// ジョブが食った後のユーザー向け実効容量（rps）。
    ///
    /// DB 段と同じ意味論（docs/07 §11.2-1b）——軸ごとに「残容量 ÷ ユーザー1リクエストの消費」を
    /// 出し、その最小を取る。`raw × (1 − max_axis(ジョブ負荷/容量))` のように占有率1つへ潰すと、
    /// どの軸を食ったかが消え、CPU を食うジョブがメモリ律速のユーザー処理の容量まで減らしてしまう。
    fn eff_cap(&self, i: &NodeInfo) -> f64 {
        let raw = self.raw_cap(i);
        let Some((_, job)) = self.job_cons.iter().find(|(id, _)| *id == i.id) else {
            // ジョブ無しはここで返す。式の形を変えないことがビット互換の条件で、
            // `min_axis((units×r)/w)` は `units × min_axis(r/w)` と丸めが一致しない
            return raw;
        };
        let units = nodes::units_for(&self.unit_state, i);
        let mut best = f64::INFINITY;
        for axis in Axis::ALL {
            let w = i.workload.get(axis);
            if w == 0.0 {
                continue; // 消費0の軸は制約にならない（`AxisValues::tightest` と同じ扱い）
            }
            let left = (units * i.resources.get(axis) - job.get(axis)).max(0.0);
            best = best.min(left / w);
        }
        // 全軸の消費が0なら容量は無限（tightest と同じ帰結）
        if best.is_finite() { best } else { raw }
    }
}

/// 0) ジョブの段が渡すもの（7) 集計が読む）
struct JobStage {
    /// ジョブが何件走ったか（rps 相当）
    flows: Vec<(NodeId, f64)>,
    /// ジョブだけで容量を超えた分（軸別）
    overflow: Vec<(NodeId, AxisValues)>,
}

/// 1) Cache 層・1b) 注入の段が渡すもの
struct CacheStage {
    /// LB 段へ入る量（Cache のミス＋需要＋LB への注入）
    lb_inflow: f64,
    lat_cache: f64,
    /// Regional なキャッシュが入口なら距離は既に払っている（下流は同一リージョン＝docs/07 §10.2-1）
    region_hop_paid: bool,
    /// (storage, load, 経由レイテンシ)
    storage_loads: Vec<(NodeId, f64, f64)>,
    /// 発火で生まれた量（発火元, 配り先, 量。docs/56 段4）
    fired_edges: Vec<(NodeId, NodeId, f64)>,
}

/// ① 収集が渡すもの（LB 段・Queue ドレイン・受付が読む）
struct ArrivalStage<'a> {
    lbs: Vec<&'a NodeInfo>,
    open_lbs: Vec<&'a NodeInfo>,
    lb_active: bool,
    per_lb: f64,
    workers: Vec<&'a NodeInfo>,
    worker_arrivals: Vec<f64>,
    worker_sources: Vec<Vec<NodeId>>,
    lb_util: f64,
    drain_plans: Vec<DrainPlan<'a>>,
    /// Serverless への到着（辺ごと）。②③④ の受付が読む
    arrival_edges: Vec<((NodeId, NodeId), f64)>,
}

/// 推論の結果からワーカーの (通す割合, 足すレイテンシ) を引く（docs/71 R5-6）。
/// 表に無いワーカーは (1.0, 0.0)——モデルを呼んでいないので減らさない
fn inference_of(result: &[(NodeId, f64, f64)], id: NodeId) -> (f64, f64) {
    result
        .iter()
        .find(|(w, _, _)| *w == id)
        .map_or((1.0, 0.0), |(_, r, l)| (*r, *l))
}

/// 3) の DB 段が読むもの
struct DbStageInput<'a> {
    /// (ワーカー, DB ターゲット全部, そのワーカーの処理量, キャッシュを抜けて DB に届く割合)
    db_flows: &'a [(NodeId, Vec<DbTarget>, f64, f64)],
    /// DB ごとの軸別消費（docs/07 §11.2-1b）
    db_consumption: &'a [(NodeId, AxisValues)],
    inference_result: &'a [(NodeId, f64, f64)],
    lat_cache: f64,
    lat_lb: f64,
    lat_worker: f64,
}

/// 1 tick で積み上げる値（docs/71 R5-1）——段が足していき、最後の 7) 集計が読む。
#[derive(Default)]
struct TickAcc {
    /// 注入した量を段が数え戻す。定義（`injected_total`）と一致しなければ、受けられる Role を
    /// 増やしたのに注入する段を書き忘れている（「付けられるのに効かない」）
    injected_used: f64,
    served: f64,
    blocked: f64,
    /// DB を1度も経由せずに捌いた量（rps・docs/49 §4）。
    /// `served` から引き算して作らない——捌けた理由が読めなくなる。達成条件
    /// （`clear.require_db_path`）が見る数で、物理は変えない（同じ `out` を `served` にも足す）
    served_without_db: f64,
    /// この tick の従量課金（USD）
    req_cost: f64,
    /// この tick のメーター別内訳。総額とは別に持つ（総額の加算順を変えないため）
    meters: CostAccum,
    /// ノード別のコスト（docs/05 §4: リザルトの内訳・コイン演出の発生源）。
    /// 総額とは別に積む。明細（component_id 別）は同じ `uptime` に ec2/rds/alb が
    /// 合算されるので、「どの建物にいくら」には答えられない
    node_costs: Vec<(NodeId, f64)>,
    edge_flows: Vec<(NodeId, NodeId, f64)>,
    blocked_flows: Vec<(NodeId, NodeId, f64)>,
    utils: Vec<(NodeId, f64)>,
    /// (latency_ms, rps)
    samples: Vec<(f64, f64)>,
    /// elastic: この tick に観測した需要 share（スケール判断用）
    elastic_demand: Vec<(NodeId, f64)>,
    /// enqueue 量（queue id, rps）
    enqueued: Vec<(NodeId, f64)>,
    /// 同期経路で DB に載った負荷（非同期ドレインの残容量計算用）
    db_sync_load: Vec<(NodeId, f64)>,
    /// タイムアウトして失敗した量（ノード別・rps。docs/22 §4.1）。
    /// `throttled` とも `dropped` とも別の箱——原因が違う
    timed_out: Vec<(NodeId, f64)>,
}

impl Simulation {
    /// ジョブを `mission` の添字から解く、盤面を触らない試験のための入口。
    /// 本番はここを通らない（番人が `SimulationPlan::new(..).start()` を強制している）。
    /// 本番の宛先は `LogicalId` から解かれ、[`SimulationPlan`] 経由で渡る。
    pub fn new(mission: Mission, catalog: Catalog, graph: Graph) -> Self {
        let inputs = SimInputs {
            jobs: mission.jobs_by_index(),
            ..SimInputs::default()
        };
        Self::with_inputs(mission, catalog, graph, inputs)
    }

    /// 呼び側が用意した入力を受け取る入口。
    pub(crate) fn with_inputs(
        mission: Mission,
        catalog: Catalog,
        graph: Graph,
        inputs: SimInputs,
    ) -> Self {
        let rng = StdRng::seed_from_u64(mission.seed);
        // 開始台数はここで蒔く（docs/43 段2）——`units_for` の既定は範囲の下限だが、
        // 正本の `DesiredCapacity` が読めたノードはその値から始める。
        // 生成の1か所に置く——呼び側に「蒔いてください」を課すと必ず忘れる
        let elastic_units: Vec<(NodeId, f64)> = graph
            .nodes()
            .iter()
            .filter_map(|n| n.start_units.map(|u| (n.id, f64::from(u))))
            .collect();
        Self {
            mission,
            catalog,
            graph,
            inputs,
            delivered: Vec::new(),
            t_min: 0,
            fresh_enqueued: 0.0,
            total_requests: 0.0,
            served_requests: 0.0,
            served_without_db_requests: 0.0,
            blocked_requests: 0.0,
            throttled_requests: 0.0,
            cost_usd: 0.0,
            cost_lines: CostAccum::default(),
            node_cost_total: Vec::new(),
            backlogs: Vec::new(),
            elastic_units,
            latency_samples: Vec::new(),
            rng,
        }
    }

    pub fn mission(&self) -> &Mission {
        &self.mission
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    pub fn graph_mut(&mut self) -> &mut Graph {
        &mut self.graph
    }

    /// 走行中のシムの需要発生リージョンを差し替える（サンドボックスのリージョン切替）。
    ///
    /// `Simulation` は生成時に `Mission` を clone して持つので、外側の `MissionRes` を書き換えても
    /// 走行中のシムには届かない。`graph_mut` と対になる明示 API——「どこを触れば走行中の挙動が
    /// 変わるか」を型で見せる。
    pub fn set_demand_region(&mut self, region: Option<String>) {
        self.mission.demand_region = region;
    }

    pub fn t_min(&self) -> u32 {
        self.t_min
    }

    /// 予約合計（と Provisioned）がアカウント枠を超えているリージョン（docs/19 §2・docs/21 §2.4）。
    ///
    /// 実物では作れない構成なので、tick で丸めずに構成エラーとして扱う——呼び側はこれが
    /// 空でないあいだ `tick` を回さない（`game_app` の `play/simulation/run.rs`）。`tick` 側にも
    /// 同じ検査があり、通さずに回すと `panic` で止まる。
    ///
    /// リージョンごとに独立して見る——東京の超過が大阪の判定に影響しては、枠が
    /// リージョンごとの資源でなくなる。数えるのは Serverless だけ（枠を食うのが Serverless だけ）。
    pub fn reservation_problems(&self) -> Vec<ReservationProblem> {
        let mut by_region: BTreeMap<Option<&str>, Vec<(NodeId, concurrency::Allocation)>> =
            BTreeMap::new();
        let infos = self.resolve_nodes();
        for i in infos.iter().filter(|i| i.role == Role::Serverless) {
            by_region.entry(i.region.as_deref()).or_default().push((
                i.id,
                concurrency::Allocation {
                    limit: i.concurrency,
                    provisioned: i.provisioned,
                },
            ));
        }
        by_region
            .into_iter()
            .filter_map(|(region, allocations)| {
                let account = self.mission.account_concurrency(region);
                // 予約の合計（docs/19 §2）と Provisioned の構成（docs/21 §2.4）を
                // 同じ入口で見る——止める判断を2か所に分けない
                concurrency::validate_reservations(
                    allocations.iter().map(|(_, a)| a.limit),
                    account,
                )
                .and_then(|()| concurrency::validate_provisioned(allocations, account))
                .err()
                .map(|error| ReservationProblem {
                    region: region.map(|r| r.to_owned()),
                    error,
                })
            })
            .collect()
    }

    pub fn is_finished(&self) -> bool {
        self.t_min >= self.mission.duration_min
    }

    /// グラフの全ノードをカタログで解決する（未解決ノードは除外）。
    fn resolve_nodes(&self) -> Vec<NodeInfo> {
        self.graph
            .nodes()
            .iter()
            .filter_map(|n| {
                self.catalog.resolve(&n.service).map(|(def, v)| {
                    let demand_region = self.mission.effective_demand_region();
                    // リージョン未指定のノードは既定リージョン扱い（docs/07 §10.1）。解決しないと
                    // 距離0・係数1.0になり、需要の発生元だけを変えても何も起きない。
                    // Global スコープ（CloudFront）はエッジ網なので None のまま＝距離を受けず
                    // 料金係数の適用外（§10.2-6）。ここで潰せば以降の計算に例外分岐が要らない
                    let region = match def.scope {
                        Scope::Global => None,
                        Scope::Regional => n
                            .region
                            .as_deref()
                            .or_else(|| self.mission.default_region()),
                    };
                    NodeInfo {
                        id: n.id,
                        role: def.role,
                        resources: v.effective_resources(),
                        workload: n.workload.unwrap_or_default().per_request(),
                        base_latency: v.base_latency_ms,
                        gate_open: n.gate_open,
                        pricing: def.effective_pricing(v),
                        hit_ratio: v.hit_ratio,
                        // 選び方は `nodes::effective_elastic` の1本（docs/43 段2）——
                        // ここで綴り直すと、画面の「捌ける上限」と食い違う
                        elastic: nodes::effective_elastic(n, v),
                        edge_cache: def.edge_cache,
                        // 未指定＝未予約（プール共有）。`Some(0)` は「関数を止める」で、
                        // 未予約とは意味が違うので `Option` のまま持ち上げる
                        concurrency: match n.reserved_concurrency {
                            Some(reserved) => ConcurrencyLimit::Reserved(reserved),
                            None => ConcurrencyLimit::Unreserved,
                        },
                        provisioned: n.provisioned_concurrency,
                        cold_start_ms: v.cold_start_ms,
                        timeout_sec: n.timeout_sec,
                        ephemeral_storage_mb: n.ephemeral_storage_mb,
                        // 未設定と「壊れている」を混ぜない:
                        //
                        // | 未設定（`None`） | ゲームの既定へ倒す——0 にすると「置いたのに無料」になる |
                        // |---|---|
                        // | 壊れている（負・NaN・∞） | 0 にする——既定へ倒すと打った覚えのない値で動く。0 なら料金が出ない形で目に見える |
                        //
                        // ここへ来ること自体が異常（保存の復元は `RestoreError::BadTokenUsage` で断り、
                        // 画面は `parse_tokens` で止める）。`Graph::set_tokens` は値を見ないので最後の砦
                        tokens: match n.tokens {
                            None => crate::graph::TokenUsage::GAME_DEFAULT,
                            Some(t) if t.is_valid() => t,
                            Some(_) => crate::graph::TokenUsage {
                                input_per_request: 0.0,
                                output_per_request: 0.0,
                            },
                        },
                        region: region.map(|r| r.to_owned()),
                        price_factor: self.catalog.price_factor(region),
                        region_distance: self.catalog.inter_latency(demand_region, region),
                    }
                })
            })
            .collect()
    }

    /// この時刻に走るジョブの軸別負荷（ノード別・rps 相当の pt。docs/07 §11.2-2）。
    ///
    /// `rate_per_min` は「件/分」なので 60 で割る。負荷プロファイルは辺と同じ規則——
    /// ジョブ側の指定が無ければ対象ノードの workload（§11.2-1b）。
    /// ジョブが1つも走らない tick では空を返すので、呼び出し側は引き算をせず値が変わらない。
    fn job_consumption(&self, t_min: u32, infos: &[NodeInfo]) -> Vec<(NodeId, AxisValues)> {
        let mut out: Vec<(NodeId, AxisValues)> = Vec::new();
        for job in &self.inputs.jobs {
            if !job.schedule.is_active(t_min) {
                continue;
            }
            // 宛先は解決済みの `NodeId`（ここで添字を解かない）。消したノードを指していたら何もしない
            let id = job.target;
            let Some(info) = infos.iter().find(|i| i.id == id) else {
                continue;
            };
            let rate = job.rate_per_min / SECONDS_PER_MINUTE; // 件/分 → 件/秒
            let w = job
                .workload
                .map(|w| w.per_request())
                .unwrap_or(info.workload);
            match out.iter_mut().find(|(x, _)| *x == id) {
                Some((_, cons)) => cons.add_scaled(&w, rate),
                None => {
                    let mut cons = AxisValues::uniform(0.0);
                    cons.add_scaled(&w, rate);
                    out.push((id, cons));
                }
            }
        }
        out
    }

    /// 走行中に、外から出来事を届ける（docs/68 段4a）。
    ///
    /// - 次の [`tick`](Self::tick) 1回だけ有効な一時入力——`tick` が消費して空になるので、
    ///   同じ出来事が2度届くことはない。
    /// - 設計状態を変えない——`Graph` も `Node.traffic` も触らないので、保存にも書き出しにも
    ///   出ない（`TrafficSource` とはそこが違う）。
    /// - 発火元を知らない——受け取るのは宛先ノードと件数だけ（`reserved_concurrency` と同じ考え方。
    ///   「アラーム」も「監視」もこの層の語彙には無い）。
    /// - 捌かれ方は S3 の発火と同じ（docs/41 §5-1）——受付（並行実行枠）を通り、利用率と料金に
    ///   乗る。入口のレイテンシにも可用性にも乗らず、盤面の線（`edge_flows`）にも出ない。
    /// - 知らない宛先・Serverless 以外の宛先は黙って落ちる（別のノードへ回さない）。人へ
    ///   伝えるのは呼び側（診断）の仕事。
    /// - 同じ宛先を複数回渡したら足し合わさる——1回の状態遷移から1回だけ渡すのは呼び側の
    ///   責任（docs/68 §2 ①「遷移1回につき出来事は1つ」）。
    pub fn deliver_arrivals(&mut self, arrivals: &[(NodeId, f64)]) {
        self.delivered = arrivals.to_vec();
    }

    pub fn summary(&self) -> SimSummary {
        let availability_pct = if self.total_requests > 0.0 {
            self.served_requests / self.total_requests * 100.0
        } else {
            100.0
        };
        SimSummary {
            total_requests: self.total_requests,
            served_requests: self.served_requests,
            served_without_db_path: self.served_without_db_requests,
            blocked_requests: self.blocked_requests,
            throttled_requests: self.throttled_requests,
            backlog_total: self.backlogs.iter().map(|(_, b)| *b).sum(),
            backlog_settled: self.backlogs.iter().map(|(_, b)| *b).sum::<f64>()
                - self.fresh_enqueued,
            availability_pct,
            p95_ms: weighted_p95(&self.latency_samples),
            total_cost_usd: self.cost_usd,
            cost_breakdown: self.cost_lines.lines(),
            node_costs: {
                let mut v: Vec<(NodeId, f64)> = self
                    .node_cost_total
                    .iter()
                    .filter(|(_, c)| *c != 0.0)
                    .copied()
                    .collect();
                v.sort_by_key(|(id, _)| *id);
                v
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ServiceRef;
    use crate::concurrency::Arrival;
    use crate::eval::evaluate;
    use crate::mission::{ClearConditions, DemandPoint, InitialGraph, Workload};

    fn alb() -> ServiceRef {
        ServiceRef::new("alb", "default")
    }
    fn ec2() -> ServiceRef {
        ServiceRef::new("ec2", "t3.micro")
    }
    fn rds() -> ServiceRef {
        ServiceRef::new("rds", "db.t3.small")
    }

    /// 2つ目の引数は達成条件であって物理ではない（docs/49 §4）——
    /// DB へ流れるかどうかは盤面（`web_graph` の `with_rds` など）が決める。
    fn test_mission(rps: f64, require_db_path: bool, duration_min: u32) -> Mission {
        Mission {
            id: "t".into(),
            title: "t".into(),
            brief: "t".into(),
            provider: "aws".into(),
            chapter: 1,
            order: 0,
            duration_min,
            start_min: 0,
            seed: 42,
            regions: vec![],
            demand_region: None,
            account_concurrency: BTreeMap::new(),
            demand: vec![DemandPoint { t_min: 0, rps }],
            initial: InitialGraph::default(),
            jobs: vec![],
            placeable: vec![],
            editable_variants: vec![],
            clear: ClearConditions {
                budget_usd: 100.0,
                p95_ms: 500.0,
                availability_pct: 99.0,
                require_empty_queues: false,
                require_db_path,
            },
            par_changes: 2,
        }
    }

    fn web_graph(ec2_count: usize, with_rds: bool) -> Graph {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let r = with_rds.then(|| g.add_node(rds()));
        for _ in 0..ec2_count {
            let e = g.add_node(ec2());
            g.connect(a, e);
            if let Some(r) = r {
                g.connect(e, r);
            }
        }
        g
    }

    fn run_to_end(mission: Mission, graph: Graph) -> SimSummary {
        let mut sim = Simulation::new(mission, Catalog::slice_default(), graph);
        while !sim.is_finished() {
            sim.tick();
        }
        sim.summary()
    }

    #[test]
    fn no_lb_drops_everything() {
        let mut g = Graph::new();
        g.add_node(ec2());
        let s = run_to_end(test_mission(100.0, false, 10), g);
        assert_eq!(s.served_requests, 0.0);
        assert!(s.availability_pct < 1.0);
    }

    #[test]
    fn unknown_service_is_ignored() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let bogus = g.add_node(ServiceRef::new("quantum-computer", "q1"));
        g.connect(a, bogus);
        let s = run_to_end(test_mission(50.0, false, 10), g);
        assert_eq!(s.served_requests, 0.0);
    }

    #[test]
    fn overloaded_ec2_fails_requests() {
        let s = run_to_end(test_mission(300.0, false, 60), web_graph(1, false));
        assert!(
            s.availability_pct < 50.0,
            "availability={}",
            s.availability_pct
        );
    }

    #[test]
    fn adding_ec2_improves_availability_and_latency() {
        let small = run_to_end(test_mission(300.0, false, 60), web_graph(1, false));
        let large = run_to_end(test_mission(300.0, false, 60), web_graph(4, false));
        assert!(large.availability_pct > small.availability_pct);
        assert!(large.p95_ms < small.p95_ms);
        assert!(large.availability_pct > 99.0, "4台なら余裕で捌ける");
    }

    /// DB を繋いでいないワーカーは、DB なし経路で完結する（docs/49 §3 受入1）。
    ///
    /// 物理は盤面が決めるので、繋いでいないなら DB を呼ぶ理由が無く成功する。代わりに達成条件
    /// （`clear.require_db_path`）が落とす——「捌けたが DB を経由していない」が数として出るので、
    /// 数値が良くてもクリアにならない。
    ///
    /// わざと壊して落ちることを見る: `workers.rs` の DB なし経路の勘定にある
    /// `if w.goes_to_db` を `if self.mission.clear.require_db_path` へ替える。
    #[test]
    fn a_worker_with_no_database_finishes_without_one_and_says_so() {
        let m = test_mission(50.0, true, 30);
        let mut sim = Simulation::new(m.clone(), Catalog::slice_default(), web_graph(1, false));
        while !sim.is_finished() {
            sim.tick();
        }
        let s = sim.summary();
        assert!(
            s.availability_pct > 99.0,
            "⚠️ **DB 未接続でも DB なし経路で完結する**（可用性 {}）",
            s.availability_pct
        );
        assert!(
            (s.served_without_db_path - s.served_requests).abs() < 1e-6,
            "⚠️ **捌いた全量が「DB を経由していない」に載る**べき（{} 対 {}）",
            s.served_without_db_path,
            s.served_requests
        );
        let ev = evaluate(&s, &m.clear, m.par_changes, 0);
        assert!(
            !ev.cleared && !ev.db_path_ok,
            "⚠️ **物理では成功しても達成条件で止まる**（docs/49 §4 案A）"
        );
    }

    /// DB を繋いだ盤面は、DB 経路を通って成功する（docs/49 §3 受入1）——ミッションの宣言に依らない。
    ///
    /// わざと壊して落ちることを見る: `database.rs` の DB 段の入口を
    /// `if !db_flows.is_empty()` から `if self.mission.clear.require_db_path` へ替え、
    /// `require_db_path: false` の側を回す。
    #[test]
    fn a_worker_wired_to_a_database_goes_through_it() {
        // 達成条件を宣言していないミッションでも DB を通る
        for require_db_path in [false, true] {
            let m = test_mission(50.0, require_db_path, 30);
            let mut sim = Simulation::new(m.clone(), Catalog::slice_default(), web_graph(1, true));
            let first = sim.tick();
            let rds_id = sim
                .graph
                .nodes_of_service("rds")
                .next()
                .expect("RDS が在る");
            let to_db: f64 = first
                .edge_flows
                .iter()
                .filter(|(_, to, _)| *to == rds_id)
                .map(|(_, _, v)| *v)
                .sum();
            assert!(
                to_db > 0.0,
                "⚠️ **繋いであるのに DB へ流れていない**（require_db_path={require_db_path}）"
            );
            while !sim.is_finished() {
                sim.tick();
            }
            let s = sim.summary();
            assert!(s.availability_pct > 99.0);
            assert!(s.p95_ms > 0.0);
            assert_eq!(
                s.served_without_db_path, 0.0,
                "DB を通っているのに「経由していない」に積まれている"
            );
            assert!(evaluate(&s, &m.clear, m.par_changes, 0).db_path_ok);
        }
    }

    #[test]
    fn same_seed_is_deterministic() {
        let a = run_to_end(test_mission(80.0, true, 120), web_graph(2, true));
        let b = run_to_end(test_mission(80.0, true, 120), web_graph(2, true));
        assert_eq!(a, b);
    }

    #[test]
    fn closed_compute_gate_blocks_its_share() {
        let mut g = web_graph(2, false);
        let closed = g.nodes_of_service("ec2").nth(1).unwrap();
        g.set_gate(closed, false);
        let mut sim = Simulation::new(test_mission(100.0, false, 60), Catalog::slice_default(), g);
        let mut blocked_flow_seen = false;
        while !sim.is_finished() {
            let r = sim.tick();
            if r.blocked_rps > 0.0 {
                blocked_flow_seen = blocked_flow_seen || !r.blocked_flows.is_empty();
            }
        }
        assert!(blocked_flow_seen);
        let s = sim.summary();
        assert!(s.blocked_requests > 0.0);
        assert!(
            s.availability_pct > 40.0 && s.availability_pct < 60.0,
            "avail={}",
            s.availability_pct
        );
    }

    #[test]
    fn closed_db_gate_blocks_everything() {
        let mut g = web_graph(1, true);
        let db = g.nodes_of_service("rds").next().unwrap();
        g.set_gate(db, false);
        let s = run_to_end(test_mission(50.0, true, 30), g);
        assert_eq!(s.served_requests, 0.0);
        assert!(s.blocked_requests > 0.0);
    }

    // --- Tier1: Cache / Storage ---

    #[test]
    fn cache_hits_reduce_downstream_load() {
        // CF(basic hit0.6) → ALB → EC2x1(cap100)。需要200でもミス80だけが下流に行き捌ける
        let mut g = Graph::new();
        let cf = g.add_node(ServiceRef::new("cloudfront", "basic"));
        let a = g.add_node(alb());
        let e = g.add_node(ec2());
        g.connect(cf, a);
        g.connect(a, e);
        let s = run_to_end(test_mission(200.0, false, 60), g);
        assert!(s.availability_pct > 99.0, "avail={}", s.availability_pct);
    }

    #[test]
    fn static_site_variant_upgrade_fixes_origin_overload() {
        // CF(basic .6) + S3(cap800): ピーク2400のミス960 > 800 で失敗、tuned(.85)ならミス360で成功
        let build = |variant: &str| {
            let mut g = Graph::new();
            let cf = g.add_node(ServiceRef::new("cloudfront", variant));
            let s3 = g.add_node(ServiceRef::new("s3", "standard"));
            g.connect(cf, s3);
            g
        };
        let basic = run_to_end(test_mission(2400.0, false, 120), build("basic"));
        let tuned = run_to_end(test_mission(2400.0, false, 120), build("tuned"));
        assert!(
            basic.availability_pct < 99.0,
            "basic={}",
            basic.availability_pct
        );
        assert!(
            tuned.availability_pct > 99.0,
            "tuned={}",
            tuned.availability_pct
        );
    }

    // --- Tier1: Queue / Serverless ---

    fn async_graph(with_worker: bool) -> Graph {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let e = g.add_node(ServiceRef::new("ec2", "t3.small"));
        let q = g.add_node(ServiceRef::new("sqs", "standard"));
        let r = g.add_node(rds());
        g.connect(a, e);
        g.connect(e, q);
        if with_worker {
            let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.connect(q, l);
            g.connect(l, r);
        }
        g
    }

    /// 到着元は実在する辺だけ。
    ///
    /// 「全ての開いた LB × 全てのワーカー」へ配ると、`LB-A → Lambda-A` / `LB-B → Lambda-B` の
    /// 分離構成で盤面に無い `LB-A → Lambda-B` に到着と流量が出る。
    #[test]
    fn arrivals_only_flow_along_edges_that_exist() {
        let mut g = Graph::new();
        let lb_a = g.add_node(alb());
        let lb_b = g.add_node(alb());
        let fn_a = g.add_node(ServiceRef::new("lambda", "mem-128"));
        let fn_b = g.add_node(ServiceRef::new("lambda", "mem-128"));
        // 交差させない——A系とB系を別々に繋ぐ
        g.connect(lb_a, fn_a);
        g.connect(lb_b, fn_b);
        let mut sim = Simulation::new(test_mission(100.0, false, 10), Catalog::slice_default(), g);
        let report = sim.tick();

        let phantom: Vec<(NodeId, NodeId)> = report
            .edge_flows
            .iter()
            .chain(report.blocked_flows.iter())
            .map(|(from, to, _)| (*from, *to))
            .filter(|(from, to)| (*from == lb_a && *to == fn_b) || (*from == lb_b && *to == fn_a))
            .collect();
        assert!(
            phantom.is_empty(),
            "盤面に無い辺へ流量が出ている: {phantom:?}"
        );

        // 実在する辺には出ている（「何も出ていないから空」を合格にしない）
        for (from, to) in [(lb_a, fn_a), (lb_b, fn_b)] {
            let flow: f64 = report
                .edge_flows
                .iter()
                .filter(|(f, t, _)| *f == from && *t == to)
                .map(|(_, _, rps)| *rps)
                .sum();
            assert!(flow > 0.0, "実在する辺 {from:?} → {to:?} に流量が無い");
        }

        // 片方のLBへ全部が行っていない——2つのLBは同じだけ受け持つ
        let flow_of = |from: NodeId, to: NodeId| -> f64 {
            report
                .edge_flows
                .iter()
                .filter(|(f, t, _)| *f == from && *t == to)
                .map(|(_, _, rps)| *rps)
                .sum()
        };
        assert!(
            (flow_of(lb_a, fn_a) - flow_of(lb_b, fn_b)).abs() < 1e-9,
            "同じ構成の2系統で流量が違う（{} と {}）",
            flow_of(lb_a, fn_a),
            flow_of(lb_b, fn_b)
        );

        // 到着が目減りしていない。幽霊の辺を作ると到着がそこへ分かれ、実在する辺だけを読む
        // 受付側で半分が消える——流量の左右が揃うだけでは気付けないので、保存則で押さえる
        assert!(
            (report.served_rps - report.demand_rps).abs() < 1e-6,
            "詰まっていないのに需要{}に対して{}しか捌けていない（到着が幽霊の辺へ漏れている）",
            report.demand_rps,
            report.served_rps
        );
    }

    /// 門で止まった流量も、実在する辺にだけ出る。
    #[test]
    fn blocked_flows_only_use_edges_that_exist() {
        let mut g = Graph::new();
        let lb_a = g.add_node(alb());
        let lb_b = g.add_node(alb());
        let fn_a = g.add_node(ServiceRef::new("lambda", "mem-128"));
        let fn_b = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(lb_a, fn_a);
        g.connect(lb_b, fn_b);
        // B系だけ門を閉じる——Blocked は `LB-B → Lambda-B` にだけ出るはず
        g.set_gate(fn_b, false);
        let mut sim = Simulation::new(test_mission(100.0, false, 10), Catalog::slice_default(), g);
        let report = sim.tick();

        assert!(!report.blocked_flows.is_empty(), "前提: 門で止まっている");
        for (from, to, rps) in &report.blocked_flows {
            assert!(
                (*from, *to) == (lb_b, fn_b),
                "盤面に無い辺へ Blocked が出ている: {from:?} → {to:?}（{rps}）"
            );
        }
    }

    /// 1つのワーカーへ複数の LB が繋がるときは、その全部が流入元。
    ///
    /// 「見つけたら記録しない」と書くと最初の1本だけが流入元になり、残りの LB からの到着が
    /// 消える。上の分離構成では1本ずつなので気付けない。
    #[test]
    fn a_worker_behind_two_load_balancers_receives_from_both() {
        let mut g = Graph::new();
        let lb_a = g.add_node(alb());
        let lb_b = g.add_node(alb());
        let shared = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(lb_a, shared);
        g.connect(lb_b, shared);
        let mut sim = Simulation::new(test_mission(100.0, false, 10), Catalog::slice_default(), g);
        let report = sim.tick();

        let flow_of = |from: NodeId| -> f64 {
            report
                .edge_flows
                .iter()
                .filter(|(f, t, _)| *f == from && *t == shared)
                .map(|(_, _, rps)| *rps)
                .sum()
        };
        assert!(flow_of(lb_a) > 0.0, "LB-A からの流量が無い");
        assert!(flow_of(lb_b) > 0.0, "LB-B からの流量が無い");
        assert!(
            (flow_of(lb_a) - flow_of(lb_b)).abs() < 1e-9,
            "2本のLBで流量が違う（{} と {}）",
            flow_of(lb_a),
            flow_of(lb_b)
        );
        assert!(
            (report.served_rps - report.demand_rps).abs() < 1e-6,
            "需要{}に対して{}しか捌けていない（流入元を取りこぼしている）",
            report.demand_rps,
            report.served_rps
        );
    }

    // --- 投入の一拍遅れ（docs/19 §10「2つ目の循環」） ---

    /// 今 tick の投入は、今 tick ではコンシューマへ流れない。
    ///
    /// 投入をドレインの前に積むと、Serverless の投入量が `admit` の結果に依存し、その `admit` が
    /// この候補を入力に取るので輪になる（Lambda → SQS → Lambda）。候補を tick 開始時点の
    /// 確定 backlog だけで決めることでそれを断っている。
    #[test]
    fn a_fresh_enqueue_is_not_drained_in_the_same_tick() {
        let mut sim = Simulation::new(
            test_mission(100.0, false, 60),
            Catalog::slice_default(),
            async_graph(true),
        );
        let first = sim.tick();
        // キューは空から始まるので、1tick目に流れるものは無い
        let q = sim
            .graph
            .nodes_of_service("sqs")
            .next()
            .expect("キューがある");
        let drained: f64 = first
            .edge_flows
            .iter()
            .filter(|(from, _, _)| *from == q)
            .map(|(_, _, rps)| *rps)
            .sum();
        assert_eq!(drained, 0.0, "投入したtickでコンシューマへ流れている");
        assert!(first.backlog_total > 0.0, "前提: 投入はされている");
        assert_eq!(
            first.backlog_settled, 0.0,
            "投入直後を滞留として数えている（キューを空にできなくなる）"
        );

        // 次tickでは候補になり、ドレインされる
        let second = sim.tick();
        let drained: f64 = second
            .edge_flows
            .iter()
            .filter(|(from, _, _)| *from == q)
            .map(|(_, _, rps)| *rps)
            .sum();
        assert!(drained > 0.0, "次tickでもドレインされていない");
    }

    /// Serverless が居ないキューでも同じ一拍遅れ。
    ///
    /// 消費側の種別で規則を分けると、同じ判断が2箇所に分かれて片方が古くなる。
    #[test]
    fn the_one_tick_delay_does_not_depend_on_the_consumer_being_serverless() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let e = g.add_node(ServiceRef::new("ec2", "t3.small"));
        let q = g.add_node(ServiceRef::new("sqs", "standard"));
        // コンシューマは EC2（Compute）——Serverless を一切通さない経路
        let w = g.add_node(ServiceRef::new("ec2", "t3.small"));
        g.connect(a, e);
        g.connect(e, q);
        g.connect(q, w);
        let mut sim = Simulation::new(test_mission(100.0, false, 60), Catalog::slice_default(), g);

        let first = sim.tick();
        let drained_first: f64 = first
            .edge_flows
            .iter()
            .filter(|(from, _, _)| *from == q)
            .map(|(_, _, rps)| *rps)
            .sum();
        assert_eq!(drained_first, 0.0, "Compute消費でも一拍遅れになっていない");

        let second = sim.tick();
        let drained_second: f64 = second
            .edge_flows
            .iter()
            .filter(|(from, _, _)| *from == q)
            .map(|(_, _, rps)| *rps)
            .sum();
        assert!(drained_second > 0.0, "次tickでドレインされていない");
    }

    // --- Serverless の二相化（docs/19 §10・受入条件） ---

    /// 受付段（②合算・③受付・④配り戻し）だけを見るための最小の Serverless ノード。
    /// `admit_serverless` が見るのは role / region / base_latency / concurrency だけ。
    fn serverless_info(id: NodeId, region: Option<&str>) -> NodeInfo {
        NodeInfo {
            id,
            role: Role::Serverless,
            edge_cache: false,
            resources: AxisValues::uniform(1.0),
            workload: AxisValues::uniform(1.0),
            base_latency: 45.0,
            gate_open: true,
            region: region.map(|r| r.to_owned()),
            price_factor: 1.0,
            region_distance: 0.0,
            pricing: Vec::new(),
            hit_ratio: 0.0,
            elastic: None,
            concurrency: ConcurrencyLimit::Unreserved,
            provisioned: None,
            cold_start_ms: 0.0,
            timeout_sec: None,
            ephemeral_storage_mb: None,
            tokens: crate::graph::TokenUsage::GAME_DEFAULT,
        }
    }

    /// リージョンの枠を絞ったミッション（教材ミッションの形・docs/19 §9）。
    fn tight_mission(rps: f64, region: &str, quota: u32) -> Mission {
        let mut m = test_mission(rps, false, 10);
        m.regions = vec![region.to_owned()];
        m.account_concurrency = BTreeMap::from([(region.to_owned(), quota)]);
        m
    }

    /// 実行時間45msの関数がリージョンの枠(1000)で捌ける上限（rps）。
    /// `枠 ÷ 実行時間`——tick幅は入らない（docs/19 §3）。
    fn cap_45ms() -> f64 {
        f64::from(concurrency::DEFAULT_ACCOUNT_CONCURRENCY) / 0.045
    }

    /// 同じ Lambda へ複数経路から来ても保存則が成り立つ（docs/19 §10 受入条件1・2）。
    ///
    /// 同期（LB）と非同期（Queue）の両方から到着したとき、合算した受付量を
    /// 到着量に比例して各辺へ戻す——段の並びで優劣を付けない。
    #[test]
    fn arrivals_from_several_paths_split_into_admitted_and_throttled() {
        let lambda = NodeId(3);
        let (from_lb, from_queue) = (NodeId(1), NodeId(2));
        let infos = vec![serverless_info(lambda, Some("ap-northeast-1"))];
        // 枠を超える量を送って、上限が効いている状態で見る（45msなら約22,000rpsが上限）
        let (lb_rps, queue_rps) = (30_000.0, 20_000.0);
        let total = lb_rps + queue_rps;
        let arrivals = [
            ((from_lb, lambda), lb_rps),
            ((from_queue, lambda), queue_rps),
        ];
        let admitted = admission::admit_serverless(&test_mission(0.0, false, 1), &infos, &arrivals);

        // ノード1つとして受け付けたらいくつになるか（合算の答え合わせ）
        let node = concurrency::admit(
            &[Arrival {
                id: lambda,
                arrivals_rps: total,
                duration_sec: 0.045,
                limit: ConcurrencyLimit::Unreserved,
                provisioned: None,
            }],
            concurrency::DEFAULT_ACCOUNT_CONCURRENCY,
        )
        .expect("入力の契約は満たしている")[0];
        assert!(node.throttled_rps > 0.0, "前提: 枠に当たっていない");
        assert!(
            (node.admitted_rps + node.throttled_rps - total).abs() < 1e-6,
            "合算到着 = 受付 + throttled が成り立っていない: {} + {}",
            node.admitted_rps,
            node.throttled_rps
        );

        let returned: f64 = admitted.per_edge.values().sum();
        assert!(
            (returned - node.admitted_rps).abs() < 1e-6,
            "各経路へ戻した受付量の合計({returned})がノードの受付量({})と違う",
            node.admitted_rps
        );
        assert!(
            (admitted.per_edge[&(from_lb, lambda)] - node.admitted_rps * (lb_rps / total)).abs()
                < 1e-6,
            "到着量に比例して戻っていない（段の並びが公平性を決めている）"
        );
    }

    /// リージョンごとに別の枠（docs/19 §2）。
    ///
    /// 1回にまとめて `admit` を呼ぶと、別リージョンの関数どうしが枠を食い合う。
    #[test]
    fn each_region_gets_its_own_account_pool() {
        let (tokyo, osaka) = (NodeId(1), NodeId(2));
        let infos = vec![
            serverless_info(tokyo, Some("ap-northeast-1")),
            serverless_info(osaka, Some("ap-northeast-3")),
        ];
        let arrivals = [
            ((NodeId(9), tokyo), 50_000.0),
            ((NodeId(9), osaka), 50_000.0),
        ];
        let admitted = admission::admit_serverless(&test_mission(0.0, false, 1), &infos, &arrivals);
        for (id, name) in [(tokyo, "東京"), (osaka, "大阪")] {
            let got = admitted.per_edge[&(NodeId(9), id)];
            assert!(
                (got - cap_45ms()).abs() < 1e-6,
                "{name}の受付が枠1本ぶん({})になっていない: {got}（別リージョンと食い合っている）",
                cap_45ms()
            );
        }
    }

    /// 収集した順が結果を変えない（docs/19 §10 受入条件3）。
    ///
    /// 比例配分は集合の性質なので列挙順に依らないが、浮動小数の加算順序は残る。
    /// 桁の離れた値を混ぜてあるので、辺の昇順へ正規化せずに畳むと合計が変わる。
    #[test]
    fn the_result_does_not_depend_on_the_order_the_arrivals_were_collected() {
        let lambda = NodeId(9);
        let infos = vec![serverless_info(lambda, None)];
        let small_a = ((NodeId(1), lambda), 1.0);
        let small_b = ((NodeId(2), lambda), 1.0);
        let huge = ((NodeId(3), lambda), 1e16);
        let forward = admission::admit_serverless(
            &test_mission(0.0, false, 1),
            &infos,
            &[small_a, small_b, huge],
        );
        let backward = admission::admit_serverless(
            &test_mission(0.0, false, 1),
            &infos,
            &[huge, small_b, small_a],
        );
        assert_eq!(
            forward.per_edge, backward.per_edge,
            "収集した順で受付・配り戻しが変わっている（辺の昇順に正規化していない）"
        );
    }

    /// 受付は前の呼び出しを引きずらない（docs/19 §3 の v1 の割り切り）。
    ///
    /// `in_flight`（同時実行数）はそのtickの観測値であって持ち越す状態ではない。
    /// 「残り + 受付」を積む形にすると、実行時間がtick幅より長いとき
    /// 毎tick同じ同時実行数を足してしまい、際限なく膨らむ。
    #[test]
    fn admission_does_not_carry_state_between_ticks() {
        let lambda = NodeId(1);
        let source = NodeId(9);
        let infos = vec![serverless_info(lambda, None)];
        // 枠に当たる量を何度も通す。持ち越す状態があると2回目以降が減る
        let arrivals = [((source, lambda), 50_000.0)];
        let first = admission::admit_serverless(&test_mission(0.0, false, 1), &infos, &arrivals);
        for round in 2..=10 {
            let again =
                admission::admit_serverless(&test_mission(0.0, false, 1), &infos, &arrivals);
            assert_eq!(
                again.per_edge, first.per_edge,
                "{round}回目の受付が1回目と違う（tickをまたぐ状態を持っている）"
            );
        }
        assert!(
            (first.per_edge[&(source, lambda)] - cap_45ms()).abs() < 1e-6,
            "上限が 枠÷実行時間 になっていない: {}",
            first.per_edge[&(source, lambda)]
        );
    }

    // --- 予約とリージョン別の枠（docs/19 §7・§9・手順3） ---

    /// 予約した関数はその枠で頭打ちになる（docs/19 §2）。
    ///
    /// 上限は `予約数 ÷ 実行時間`。容量（`capacity_rps`）とは別の軸で効く。
    #[test]
    fn a_reservation_caps_the_function_at_its_own_slots() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(a, l);
        // 予約9スロット・実行時間45ms → 200rps で頭打ち（容量400rpsは余っている）
        g.set_reserved_concurrency(l, Some(9));
        let mut sim = Simulation::new(
            tight_mission(300.0, "ap-northeast-1", 1000),
            Catalog::slice_default(),
            g,
        );
        let r = sim.tick();
        assert!(r.demand_rps > 200.0, "前提: 需要が予約枠を下回っている");
        assert!(
            (r.served_rps - 9.0 / 0.045).abs() < 1e-6,
            "予約9スロット(=200rps)を超えて捌けている: served={}",
            r.served_rps
        );
    }

    /// 予約は、呼ばれていなくても未予約プールから取り置く（docs/19 §2）。
    ///
    /// 到着のある関数だけを受付段へ入れると、遊んでいる予約が枠を返してしまう——
    /// 実物では予約したぶんは他の関数から見えなくなる。
    #[test]
    fn an_idle_reservation_still_takes_slots_away_from_the_pool() {
        // 枠15スロットのリージョンに、予約9の関数（線を引かない＝到着0）と未予約の関数を置く。
        // 需要300rpsは Lambda の容量400rps を下回るので、効くのは受付段だけ
        let build = |reserved: Option<u32>| {
            let mut g = Graph::new();
            let a = g.add_node(alb());
            let shared = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.connect(a, shared);
            let idle = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.set_reserved_concurrency(idle, reserved);
            let mut sim = Simulation::new(
                tight_mission(300.0, "ap-northeast-1", 15),
                Catalog::slice_default(),
                g,
            );
            sim.tick()
        };
        // 予約が無ければプールは15スロット = 333rps。需要300は通る
        let free = build(None);
        assert!(
            (free.served_rps - free.demand_rps).abs() < 1e-6,
            "前提: 予約が無くても絞られている: served={} demand={}",
            free.served_rps,
            free.demand_rps
        );
        // 予約9を取り置くと、残りは6スロット = 133rps
        let taken = build(Some(9));
        assert!(
            (taken.served_rps - 6.0 / 0.045).abs() < 1e-6,
            "遊んでいる予約が枠を返している: served={}（残り6スロット=133rpsのはず）",
            taken.served_rps
        );
    }

    /// `Some(0)` はその関数を止める（docs/19 §2）。
    ///
    /// 未設定と同じではない——0は「一切実行させない」という実物の操作で、
    /// 射影が `None`（未予約）へ潰していると、ここが素通りして気付けない。
    #[test]
    fn a_reservation_of_zero_stops_the_function_on_the_board() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(a, l);
        g.set_reserved_concurrency(l, Some(0));
        let mut sim = Simulation::new(test_mission(100.0, false, 10), Catalog::slice_default(), g);
        let r = sim.tick();
        assert!(r.demand_rps > 0.0, "前提: 需要が無い");
        assert_eq!(
            r.served_rps, 0.0,
            "予約0（＝関数を止める）なのに捌けている: served={}",
            r.served_rps
        );
    }

    /// 予約はリージョンをまたがない（docs/19 §2）。
    ///
    /// 東京で枠を取り置いても、大阪の関数の取り分は変わらない。
    #[test]
    fn a_reservation_in_one_region_does_not_touch_another() {
        // 東京と米国に1つずつ Lambda を置き、東京にだけ遊んでいる予約を足す
        let build = |tokyo_reserved: Option<u32>| {
            let mut g = Graph::new();
            let (tokyo, other) = ("ap-northeast-1", "us-east-1");
            let a_t = g.add_node_in(alb(), Some(tokyo.into()));
            let l_t = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(tokyo.into()));
            g.connect(a_t, l_t);
            let a_o = g.add_node_in(alb(), Some(other.into()));
            let l_o = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(other.into()));
            g.connect(a_o, l_o);
            let idle = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(tokyo.into()));
            g.set_reserved_concurrency(idle, tokyo_reserved);

            let mut m = test_mission(600.0, false, 10);
            m.regions = vec![tokyo.into(), other.into()];
            m.account_concurrency = BTreeMap::from([(tokyo.into(), 15u32), (other.into(), 15u32)]);
            let mut sim = Simulation::new(m, Catalog::slice_default(), g);
            let r = sim.tick();
            // 米国側へ届いた量（LB→Lambda の辺）
            let to_other: f64 = r
                .edge_flows
                .iter()
                .filter(|(from, to, _)| *from == a_o && *to == l_o)
                .map(|(_, _, rps)| *rps)
                .sum();
            (r.served_rps, to_other)
        };
        let (free_served, free_other) = build(None);
        let (taken_served, taken_other) = build(Some(9));
        assert!(
            (free_other - taken_other).abs() < 1e-9,
            "東京の予約で米国の取り分が変わった: {free_other} → {taken_other}"
        );
        assert!(
            taken_served < free_served,
            "前提: 東京側が絞られていない（{free_served} → {taken_served}）"
        );
    }

    /// 予約合計が枠を超えた構成は、丸めずに構成エラーにする（docs/19 §2）。
    ///
    /// 実物でも作れない構成なので、`min` で収めて「動いた」ことにしない。
    /// リージョンごとに独立——東京の超過は米国の判定に影響しない。
    #[test]
    fn an_over_reserved_region_is_reported_as_a_configuration_problem() {
        let (tokyo, other) = ("ap-northeast-1", "us-east-1");
        let mut g = Graph::new();
        // 東京: 枠15に対して 10 + 10 = 20（超過）
        for _ in 0..2 {
            let l = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(tokyo.into()));
            g.set_reserved_concurrency(l, Some(10));
        }
        // Serverless でない予約は数に入らない（枠は Lambda の資源）。
        // 数えてしまうと、超過していない米国側まで超過になる
        let ec2 = g.add_node_in(ServiceRef::new("ec2", "t3.micro"), Some(other.into()));
        g.set_reserved_concurrency(ec2, Some(999));
        // 米国: 枠15に対して 10（収まる）
        let ok = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(other.into()));
        g.set_reserved_concurrency(ok, Some(10));

        let mut m = test_mission(10.0, false, 10);
        m.regions = vec![tokyo.into(), other.into()];
        m.account_concurrency = BTreeMap::from([(tokyo.into(), 15u32), (other.into(), 15u32)]);
        let sim = Simulation::new(m, Catalog::slice_default(), g);

        let problems = sim.reservation_problems();
        assert_eq!(problems.len(), 1, "超過が1件になっていない: {problems:?}");
        assert_eq!(
            problems[0].region.as_deref(),
            Some(tokyo),
            "超過していないリージョンまで巻き添えにしている: {problems:?}"
        );
        assert_eq!(
            problems[0].error,
            concurrency::ConcurrencyError::ReservedExceedsAccount {
                reserved: 20,
                account: 15
            }
        );
    }

    /// 収まっていれば構成エラーにしない（ちょうども通る）。
    #[test]
    fn reservations_that_fit_the_quota_are_not_a_problem() {
        let region = "ap-northeast-1";
        let mut g = Graph::new();
        for _ in 0..3 {
            let l = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(region.into()));
            g.set_reserved_concurrency(l, Some(5));
        }
        let sim = Simulation::new(tight_mission(10.0, region, 15), Catalog::slice_default(), g);
        assert!(
            sim.reservation_problems().is_empty(),
            "枠ちょうど（5×3 = 15）を超過と言っている"
        );
    }

    /// 構成エラーのまま tick を回したら止まる（丸めて続けない）。
    #[test]
    #[should_panic(expected = "構成エラー")]
    fn ticking_an_over_reserved_board_stops_instead_of_clamping() {
        let region = "ap-northeast-1";
        let mut g = Graph::new();
        for _ in 0..2 {
            let l = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(region.into()));
            g.set_reserved_concurrency(l, Some(10));
        }
        let mut sim = Simulation::new(tight_mission(10.0, region, 15), Catalog::slice_default(), g);
        sim.tick();
    }

    /// 枠を食うのは Serverless だけ（docs/19 §2）。
    ///
    /// アカウントの並行実行枠は Lambda の資源で、EC2 や RDS はそこから取らない。
    /// 予約が他のRoleに入っていても——射影の誤りでも、将来の台帳の拡張でも——
    /// Lambda の取り分は変わらない。
    #[test]
    fn a_reservation_on_a_non_serverless_node_does_not_touch_the_pool() {
        let build = |ec2_reserved: Option<u32>| {
            let mut g = Graph::new();
            let a = g.add_node(alb());
            let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.connect(a, l);
            // 線を引かない EC2 に予約を付ける（枠の計算に混ざれば Lambda が絞られる）
            let e = g.add_node(ec2());
            g.set_reserved_concurrency(e, ec2_reserved);
            let mut sim = Simulation::new(
                tight_mission(300.0, "ap-northeast-1", 15),
                Catalog::slice_default(),
                g,
            );
            sim.tick()
        };
        let without = build(None);
        let with = build(Some(9));
        assert!(
            (without.served_rps - without.demand_rps).abs() < 1e-6,
            "前提: 予約なしでも絞られている: {}",
            without.served_rps
        );
        assert_eq!(
            with.served_rps, without.served_rps,
            "Serverless でないノードの予約が並行実行の枠を食っている"
        );
    }

    /// 枠はリージョンごと（docs/19 §9）。書いたリージョンだけが絞られる。
    #[test]
    fn the_account_quota_is_per_region_and_defaults_to_the_real_one() {
        let m = tight_mission(100.0, "ap-northeast-1", 12);
        assert_eq!(m.account_concurrency(Some("ap-northeast-1")), 12);
        assert_eq!(
            m.account_concurrency(Some("us-east-1")),
            concurrency::DEFAULT_ACCOUNT_CONCURRENCY,
            "書いていないリージョンまで絞られている"
        );
        assert_eq!(
            m.account_concurrency(None),
            concurrency::DEFAULT_ACCOUNT_CONCURRENCY,
            "リージョンに属さないノードまで絞られている"
        );
        assert!(m.account_concurrency_is_tightened(Some("ap-northeast-1")));
        assert!(
            !m.account_concurrency_is_tightened(Some("us-east-1")),
            "既定どおりなのに「絞ってある」と言っている"
        );
    }

    /// リージョンの枠がシムに効く（docs/19 §9）。
    ///
    /// 未指定のミッションは 1000 のままで従来どおり動くこと。
    #[test]
    fn the_mission_quota_replaces_the_default_in_the_sim() {
        let build = |mission: Mission| {
            let mut g = Graph::new();
            let a = g.add_node(alb());
            let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
            g.connect(a, l);
            let mut sim = Simulation::new(mission, Catalog::slice_default(), g);
            sim.tick()
        };
        // 既定（1000）なら 300rps は素通り
        let wide = build(test_mission(300.0, false, 10));
        assert!(
            (wide.served_rps - wide.demand_rps).abs() < 1e-6,
            "既定の枠で絞られている: served={} demand={}",
            wide.served_rps,
            wide.demand_rps
        );
        // 枠を9スロットへ絞ると 200rps で頭打ち
        let tight = build(tight_mission(300.0, "ap-northeast-1", 9));
        assert!(
            (tight.served_rps - 9.0 / 0.045).abs() < 1e-6,
            "ミッションの枠が効いていない: served={}",
            tight.served_rps
        );
    }

    /// 宣言していないリージョンへ枠を書けない（docs/19 §9）。
    ///
    /// 書けてしまうと誰も読まず、絞ったつもりで絞れていないミッションが黙って成立する。
    #[test]
    fn a_quota_for_an_undeclared_region_is_refused_at_load_time() {
        let ron = |regions: &str| {
            format!(
                r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 1,
                   regions: {regions},
                   account_concurrency: {{"ap-northeast-1": 12}},
                   demand: [(t_min: 0, rps: 10.0)],
                   initial: (nodes: [], edges: []),
                   clear: (budget_usd: 1.0, p95_ms: 100.0, availability_pct: 99.0),
                   par_changes: 1)"#
            )
        };
        let err = Mission::from_ron(&ron("[]")).expect_err("宣言していないリージョンの枠は弾く");
        assert!(
            format!("{err}").contains("account_concurrency"),
            "理由が読めること: {err}"
        );
        assert!(
            Mission::from_ron(&ron(r#"["ap-northeast-1"]"#)).is_ok(),
            "宣言してあるリージョンの枠が弾かれている"
        );
    }

    /// アカウント枠は、ワーカーの容量が余っていても受付で頭打ちにする。
    ///
    /// 容量判定（`capacity_rps`）とは別の上限であることを盤面ごしに固定する。
    /// 頭打ちの位置は `枠 ÷ 実行時間`（45msなら約22,000rps）で、
    /// tick幅は入らない——1分tickで割る実装に戻ると 16.7rps になってここが落ちる。
    #[test]
    fn the_account_limit_caps_admission_even_when_worker_capacity_is_free() {
        // 容量だけなら 40,000rps 通る盤面（ALB×4 と Lambda×8 を軽いワークロードで置く）。
        // 実効容量 = resources / workload なので、workload 0.1 で10倍になる
        let build = |rps: f64| {
            let mut g = Graph::new();
            let light = Workload {
                cpu: 0.1,
                mem: 0.1,
                disk_io: 0.1,
                net: 0.1,
            };
            let lbs: Vec<NodeId> = (0..4)
                .map(|_| {
                    let lb = g.add_node(alb());
                    g.set_workload(lb, light);
                    lb
                })
                .collect();
            for _ in 0..8 {
                let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
                g.set_workload(l, light);
                for lb in &lbs {
                    g.connect(*lb, l);
                }
            }
            let mut sim =
                Simulation::new(test_mission(rps, false, 10), Catalog::slice_default(), g);
            sim.tick()
        };

        let over = build(30_000.0);
        assert!(over.demand_rps > cap_45ms(), "前提: 需要が枠を超えていない");
        assert!(
            (over.served_rps - cap_45ms()).abs() < 1e-6,
            "枠から出る上限({})を超えて捌けている: served={}（容量32,000rpsは空いているので受付が唯一の上限）",
            cap_45ms(),
            over.served_rps
        );

        let under = build(15_000.0);
        assert!(under.demand_rps < cap_45ms(), "前提: 需要が枠を超えている");
        assert!(
            (under.served_rps - under.demand_rps).abs() < 1e-6,
            "枠に当たっていないのに絞られている: demand={} served={}",
            under.demand_rps,
            under.served_rps
        );
    }

    /// ドレインの候補はコンシューマの容量で頭打ちになる（docs/19 §10）。
    ///
    /// 候補 = `min(backlog / 60, Σコンシューマ容量)`。滞留がいくら積まれても
    /// 1tickで取り出せるのは捌ける量だけ——ここを外すと、キューは
    /// 「落とす代わりに並ばせる」器ではなく素通りする管になる。
    #[test]
    fn the_drain_candidate_is_capped_by_consumer_capacity() {
        // ALB → EC2×4（計880rps）→ SQS → Lambda×1（400rps）。投入が消費を上回る
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let q = g.add_node(ServiceRef::new("sqs", "standard"));
        for _ in 0..4 {
            let e = g.add_node(ServiceRef::new("ec2", "t3.small"));
            g.connect(a, e);
            g.connect(e, q);
        }
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(q, l);
        let mut sim = Simulation::new(test_mission(900.0, false, 10), Catalog::slice_default(), g);

        // 1tick目は投入だけ（今tickの投入は今tickでドレインされない）
        let first = sim.tick();
        assert!(
            first.backlog_total / 60.0 > 400.0,
            "前提: 滞留がコンシューマ容量を超えていない: {}",
            first.backlog_total
        );
        let second = sim.tick();
        let drained: f64 = second
            .edge_flows
            .iter()
            .filter(|(f, t, _)| *f == q && *t == l)
            .map(|(_, _, rps)| *rps)
            .sum();
        assert!(
            (drained - 400.0).abs() < 1e-9,
            "コンシューマ容量(400rps)を超えて取り出している: {drained}"
        );
    }

    // --- 観測の分離（docs/19 §11-B・手順4） ---

    /// 門で止まったぶんは `throttled` に数えない（docs/19 §11-B の混在検査①）。
    ///
    /// `throttled` は Lambdaに到着した流れの話で、門は到着する前に止める。
    /// 混ぜると「枠を増やせば直る」と読めてしまうが、直るのは門を開けたときである。
    #[test]
    fn traffic_stopped_at_a_closed_gate_is_not_counted_as_throttled() {
        // Lambda×8のうち4つの門を閉じ、開いた側だけで枠に当てる。
        // LBは需要を全部通せるだけ置く（LBで削られると「届いた量」がぼやける）
        let mut g = Graph::new();
        let light = Workload {
            cpu: 0.1,
            mem: 0.1,
            disk_io: 0.1,
            net: 0.1,
        };
        let lbs: Vec<NodeId> = (0..8)
            .map(|_| {
                let lb = g.add_node(alb());
                g.set_workload(lb, light);
                lb
            })
            .collect();
        let lambdas: Vec<NodeId> = (0..8)
            .map(|_| {
                let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
                g.set_workload(l, light);
                for lb in &lbs {
                    g.connect(*lb, l);
                }
                l
            })
            .collect();
        for l in &lambdas[4..] {
            g.set_gate(*l, false);
        }
        // 開いた4つへ届くのは需要の半分。そこだけで枠を超えるようにする
        let mut sim = Simulation::new(
            test_mission(60_000.0, false, 10),
            Catalog::slice_default(),
            g,
        );
        let r = sim.tick();

        let reaching = r.demand_rps / 2.0;
        assert!(
            reaching > cap_45ms(),
            "前提: 届いたぶんだけでは枠に当たらない"
        );
        assert!(r.blocked_rps > 0.0, "前提: 門で止まっていない");
        assert!(r.throttled_rps > 0.0, "前提: 枠で弾かれていない");
        // 枠で弾いたのは「届いたぶん − 受付」だけ。門で止まった半分は入らない
        assert!(
            (r.throttled_rps - (reaching - cap_45ms())).abs() < 1e-6,
            "門で止まったぶんが throttled に混ざっている: throttled={} 期待={}",
            r.throttled_rps,
            reaching - cap_45ms()
        );
        // 門で止まったぶんは `blocked` の側にある（同じ量を二重に数えない）
        assert!(
            (r.blocked_rps - reaching).abs() < 1e-6,
            "門で止まった量が blocked に出ていない: {}",
            r.blocked_rps
        );
        // `dropped_rps` の定義は変えない（docs/19 §11-B）。
        // `throttled` を引くと「Lambdaに届く前に失われたもの」まで説明が混ざる
        assert!(
            (r.dropped_rps - (r.demand_rps - r.served_rps)).abs() < 1e-9,
            "dropped_rps が demand - served でなくなっている（throttled を引いている）: dropped={} demand-served={}",
            r.dropped_rps,
            r.demand_rps - r.served_rps
        );
    }

    /// 受付の後にDBで落ちたぶんは `throttled` に数えない（混在検査②）。
    ///
    /// `admitted = served + dropped` の `dropped` は実行はした量で、
    /// `throttled` は実行させてもらえなかった量。対処が違う。
    #[test]
    fn work_that_failed_at_the_database_after_admission_is_not_counted_as_throttled() {
        // ALB → EC2 → SQS → Lambda → RDS（重いworkloadで実効容量を絞る）。
        // 枠も絞って、同じtickで throttled と DB落ちの両方を起こす
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let e = g.add_node(ServiceRef::new("ec2", "t3.small"));
        let q = g.add_node(ServiceRef::new("sqs", "standard"));
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        let r_db = g.add_node(rds());
        g.connect(a, e);
        g.connect(e, q);
        g.connect(q, l);
        g.connect(l, r_db);
        g.set_workload(
            r_db,
            Workload {
                cpu: 100.0,
                mem: 100.0,
                disk_io: 100.0,
                net: 100.0,
            },
        );
        // 枠9スロット = 200rps まで受け付ける。DBは 5rps しか通さない
        let mut sim = Simulation::new(
            tight_mission(220.0, "ap-northeast-1", 9),
            Catalog::slice_default(),
            g,
        );
        let first = sim.tick(); // 1tick目は投入だけ（今tickの投入は今tickでドレインされない）
        let second = sim.tick();

        let flow = |from: NodeId, to: NodeId| -> f64 {
            second
                .edge_flows
                .iter()
                .filter(|(f, t, _)| *f == from && *t == to)
                .map(|(_, _, rps)| *rps)
                .sum()
        };
        let executed = flow(q, l);
        let passed = flow(l, r_db);
        assert!(
            passed < executed,
            "前提: DBで落ちていない（{passed} / {executed}）"
        );
        assert!(second.throttled_rps > 0.0, "前提: 枠で弾かれていない");
        // 受付は枠ちょうど（9スロット ÷ 45ms）で、そこから先の失敗は別の話
        assert!(
            (executed - 9.0 / 0.045).abs() < 1e-6,
            "受付が枠と合わない: {executed}"
        );
        // 候補は 滞留とコンシューマ容量だけで決まる（docs/19 §10）
        let candidate = (first.backlog_total / 60.0).min(400.0);
        // throttled = 候補 − 受付。DBで落ちたぶん（executed − passed）は入らない
        assert!(
            (second.throttled_rps - (candidate - executed)).abs() < 1e-6,
            "throttled が「候補 − 受付」と合わない: throttled={} 期待={}",
            second.throttled_rps,
            candidate - executed
        );
        assert!(
            second.throttled_rps < executed - passed,
            "DBで落ちたぶん({})が throttled({})に混ざっている",
            executed - passed,
            second.throttled_rps
        );
        // ノード別でも同じ——Lambda の throttled に DB落ちが乗っていない
        let stat = second
            .node_stats
            .iter()
            .find(|s| s.id == l)
            .expect("Lambdaの観測がある");
        assert!(
            (stat.throttled_rps - second.throttled_rps).abs() < 1e-9,
            "ノード別と全体が食い違っている"
        );
        assert!(
            stat.throttled_rps < executed - passed,
            "ノード別の throttled にDB落ちが混ざっている"
        );
    }

    /// `in_flight` は捨てずに観測へ出す（docs/19 §11-B）。
    ///
    /// 捨てると、画面が「いま何件走っているか」を言えない。
    #[test]
    fn the_concurrency_of_each_function_is_reported() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        let e = g.add_node(ec2());
        g.connect(a, l);
        g.connect(a, e);
        let mut sim = Simulation::new(test_mission(200.0, false, 10), Catalog::slice_default(), g);
        let r = sim.tick();

        let lambda = r.node_stats.iter().find(|s| s.id == l).expect("Lambda");
        let served_by_lambda: f64 = r
            .edge_flows
            .iter()
            .filter(|(f, t, _)| *f == a && *t == l)
            .map(|(_, _, rps)| *rps)
            .sum();
        // リトルの法則そのもの（受付 × 実行時間45ms）
        assert!(
            (lambda.in_flight - served_by_lambda * 0.045).abs() < 1e-6,
            "同時実行数が「受付 × 実行時間」になっていない: in_flight={} 受付={served_by_lambda}",
            lambda.in_flight
        );
        // Serverless 以外は 0（受付段を通らない）
        let compute = r.node_stats.iter().find(|s| s.id == e).expect("EC2");
        assert_eq!(
            compute.in_flight, 0.0,
            "Serverless でないノードに同時実行数が出ている"
        );
        assert_eq!(
            compute.throttled_rps, 0.0,
            "Serverless でないノードが枠で弾かれている"
        );
    }

    /// リージョンの共有資源を観測に出す（docs/19 §11-B）。
    ///
    /// 未予約の分母は `unreserved_pool`（アカウント枠 − 取り置き合計）であって
    /// アカウント枠ではない——枠を分母にすると、他の関数が予約したぶんまで
    /// 未予約側が使えるように読める。
    #[test]
    fn the_shared_pool_is_reported_with_the_reservations_taken_out() {
        let region = "ap-northeast-1";
        let mut g = Graph::new();
        let a = g.add_node_in(alb(), Some(region.into()));
        let shared = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(region.into()));
        g.connect(a, shared);
        // 予約済みの関数にも流す——流れていないと、使用量へ混ぜても値が変わらず
        // 「未予約のぶんだけを数えているか」を確かめられない
        let booked = g.add_node_in(ServiceRef::new("lambda", "mem-128"), Some(region.into()));
        g.connect(a, booked);
        g.set_reserved_concurrency(booked, Some(12));
        let mut sim = Simulation::new(
            tight_mission(300.0, region, 100),
            Catalog::slice_default(),
            g,
        );
        let r = sim.tick();

        assert_eq!(
            r.regions.len(),
            1,
            "リージョンの観測が1件でない: {:?}",
            r.regions
        );
        let obs = &r.regions[0];
        assert_eq!(obs.region.as_deref(), Some(region));
        assert_eq!(obs.account, 100, "アカウント枠が違う");
        assert_eq!(obs.reserved_total, 12, "予約済み合計が違う");
        assert_eq!(
            obs.unreserved_pool, 88.0,
            "共有プールがアカウント枠のままになっている（予約を引いていない）"
        );
        // 使用量は未予約の関数の配分だけ（予約済みの枠は含めない）
        let shared_stat = r.node_stats.iter().find(|s| s.id == shared).expect("共有");
        let booked_stat = r.node_stats.iter().find(|s| s.id == booked).expect("予約");
        assert!(
            booked_stat.in_flight > 0.0,
            "前提: 予約済みの関数が走っていない（混同を検出できない）"
        );
        assert!(
            (obs.unreserved_used - shared_stat.in_flight).abs() < 1e-9,
            "共有プールの使用量が未予約の配分と合わない: {} vs {}（予約済みの{}を混ぜていないか）",
            obs.unreserved_used,
            shared_stat.in_flight,
            booked_stat.in_flight
        );
        assert!(
            obs.nodes.contains(&shared) && obs.nodes.contains(&booked),
            "リージョンに居る Serverless が載っていない"
        );
    }

    /// 累計も独立に積む（docs/19 §11-B）。
    #[test]
    fn the_summary_counts_throttled_requests_separately() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(a, l);
        let s = run_to_end(tight_mission(300.0, "ap-northeast-1", 9), g);
        assert!(
            s.throttled_requests > 0.0,
            "枠で弾かれた累計が出ていない: {}",
            s.throttled_requests
        );
        // 門は閉じていないので blocked は0のまま（別の箱に入っている）
        assert_eq!(
            s.blocked_requests, 0.0,
            "枠で弾いたぶんが blocked に混ざっている"
        );
    }

    /// DBが飽和してもメッセージは失われない（docs/19 §10 受入条件4）。
    ///
    /// 候補は backlog とコンシューマ容量だけで決まるので、DBが詰まっても
    /// 取り出す量は変わらない（＝Lambdaは実行され課金される）。
    /// 通らなかったぶんは `dropped` として backlog に残り、次tickの候補に入る。
    #[test]
    fn a_saturated_db_does_not_lose_messages_it_leaves_them_in_the_queue() {
        // ALB → EC2 → SQS → Lambda → RDS。RDSのworkloadを重くして実効容量だけを絞る
        let build = |db_workload: f64| {
            let mut g = Graph::new();
            let a = g.add_node(alb());
            let e = g.add_node(ServiceRef::new("ec2", "t3.small"));
            let q = g.add_node(ServiceRef::new("sqs", "standard"));
            let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
            let r = g.add_node(rds());
            g.connect(a, e);
            g.connect(e, q);
            g.connect(q, l);
            g.connect(l, r);
            g.set_workload(
                r,
                Workload {
                    cpu: db_workload,
                    mem: db_workload,
                    disk_io: db_workload,
                    net: db_workload,
                },
            );
            let mut sim =
                Simulation::new(test_mission(200.0, false, 10), Catalog::slice_default(), g);
            let first = sim.tick();
            let second = sim.tick();
            (e, q, l, r, first, second)
        };
        let flow = |r: &TickReport, from: NodeId, to: NodeId| -> f64 {
            r.edge_flows
                .iter()
                .filter(|(f, t, _)| *f == from && *t == to)
                .map(|(_, _, rps)| *rps)
                .sum()
        };

        // 実効容量 500/10 = 50rps しか通らないDB
        let (e, q, l, r, tight_first, tight) = build(10.0);
        // 実効容量 500rps（ドレイン候補200を超える＝詰まらない）
        let (_, _, _, _, _, loose) = build(1.0);

        let executed = flow(&tight, q, l);
        assert!(executed > 0.0, "前提: ドレインが起きていない");
        assert!(
            (executed - flow(&loose, q, l)).abs() < 1e-9,
            "DBの詰まりでドレイン量が変わっている（候補がDBの残容量を見ている）: {executed} vs {}",
            flow(&loose, q, l)
        );
        let passed = flow(&tight, l, r);
        assert!(
            passed < executed,
            "前提: DBが飽和していない（passed={passed} executed={executed}）"
        );

        // メッセージの保存則: 増えた滞留 = 今tickの投入 - 通せた量
        let enqueued = flow(&tight, e, q);
        let expected = tight_first.backlog_total + (enqueued - passed) * 60.0;
        assert!(
            (tight.backlog_total - expected).abs() < 1e-6,
            "DBで落ちたぶんがキューから消えている: backlog={} 期待={expected}",
            tight.backlog_total
        );
        assert!(
            tight.backlog_total > loose.backlog_total,
            "詰まっているのに滞留が増えていない: tight={} loose={}",
            tight.backlog_total,
            loose.backlog_total
        );

        // 課金は「受付」に対して行う——実機の Lambda は失敗した実行にも課金される。
        // 同じ量を実行した以上、DBで落ちても Lambda の請求は変わらない
        let lambda_cost = |r: &TickReport| {
            r.node_costs
                .iter()
                .find(|(id, _)| *id == l)
                .map(|(_, c)| *c)
                .unwrap_or(0.0)
        };
        assert!(lambda_cost(&tight) > 0.0, "前提: Lambdaに課金が出ていない");
        assert_eq!(
            lambda_cost(&tight),
            lambda_cost(&loose),
            "DBで落ちた実行が課金から消えている（受付ではなく成功量で課金している）"
        );
    }

    /// 実行時間の違う関数は、スロット需要の比でプールを分ける（docs/19 §3）。
    ///
    /// 到着rpsが同じでも、長く走る関数のほうが多くの枠を食う——
    /// rps比で配ると、この差が消えて「重い関数がタダで居座る」ことになる。
    #[test]
    fn functions_with_different_durations_share_the_pool_by_slot_demand() {
        let (fast, slow) = (NodeId(1), NodeId(2));
        let source = NodeId(9);
        let mut infos = vec![serverless_info(fast, None), serverless_info(slow, None)];
        infos[0].base_latency = 100.0; // 0.1秒
        infos[1].base_latency = 400.0; // 0.4秒（4倍長い）
        // 同じ到着rps。スロット需要は 1 : 4 になる
        let rps = 20_000.0;
        let admitted = admission::admit_serverless(
            &test_mission(0.0, false, 1),
            &infos,
            &[((source, fast), rps), ((source, slow), rps)],
        );
        let (got_fast, got_slow) = (
            admitted.per_edge[&(source, fast)],
            admitted.per_edge[&(source, slow)],
        );

        // 枠1000を 1:4 で分けると 200 と 800 スロット → rps は 2000 と 2000
        let pool = f64::from(concurrency::DEFAULT_ACCOUNT_CONCURRENCY);
        let (slots_fast, slots_slow) = (got_fast * 0.1, got_slow * 0.4);
        assert!(
            (slots_fast + slots_slow - pool).abs() < 1e-6,
            "枠を使い切っていない: {slots_fast} + {slots_slow} ≠ {pool}"
        );
        assert!(
            (slots_slow / slots_fast - 4.0).abs() < 1e-6,
            "スロット需要の比(1:4)で配れていない: {slots_fast} : {slots_slow}"
        );
    }

    /// 門で弾かれたぶんは並行実行の枠を食わない。
    ///
    /// 閉じた門のワーカーへは1件も届かない（門前でBlocked）ので、
    /// 収集にも出さない——出すと、届いていない需要が他の関数の枠を奪う。
    #[test]
    fn traffic_blocked_at_a_closed_gate_does_not_consume_the_pool() {
        // 容量40,000rpsぶんの盤面。Lambda×8のうち4つの門を閉じる
        let mut g = Graph::new();
        let light = Workload {
            cpu: 0.1,
            mem: 0.1,
            disk_io: 0.1,
            net: 0.1,
        };
        let lbs: Vec<NodeId> = (0..4)
            .map(|_| {
                let lb = g.add_node(alb());
                g.set_workload(lb, light);
                lb
            })
            .collect();
        let lambdas: Vec<NodeId> = (0..8)
            .map(|_| {
                let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
                g.set_workload(l, light);
                for lb in &lbs {
                    g.connect(*lb, l);
                }
                l
            })
            .collect();
        for l in &lambdas[4..] {
            g.set_gate(*l, false);
        }
        let mut sim = Simulation::new(
            test_mission(30_000.0, false, 10),
            Catalog::slice_default(),
            g,
        );
        let r = sim.tick();
        // 開いた4つへ行くのは半分。届く量だけなら枠に当たらない
        let reaching = r.demand_rps / 2.0;
        assert!(reaching < cap_45ms(), "前提: 届く量だけで枠を超えている");
        assert!(
            (r.served_rps - reaching).abs() < 1e-6,
            "門で弾かれたぶんが枠を食っている: served={} 期待={reaching}",
            r.served_rps
        );
    }

    #[test]
    fn queue_accepts_but_backlog_grows_without_worker() {
        let s = run_to_end(test_mission(100.0, false, 60), async_graph(false));
        assert!(s.availability_pct > 99.0, "同期応答は生きている");
        assert!(s.backlog_total > 100_000.0, "backlog={}", s.backlog_total);
        // 積み上がりは `backlog_settled` にも出る。直近tickの投入を差し引くのは
        // 1tickぶんだけ——毎tick戻し忘れると、いくら積んでも0に見えて
        // 警報もクリア判定も効かなくなる
        assert!(
            s.backlog_settled > 100_000.0,
            "settled={}",
            s.backlog_settled
        );
    }

    #[test]
    fn worker_drains_queue() {
        let s = run_to_end(test_mission(100.0, false, 60), async_graph(true));
        assert!(s.availability_pct > 99.0);
        // 掃けているかは `backlog_settled` で見る（docs/19 §10）。
        // `backlog_total` には直近tickの投入が必ず残るので、流入がある限り 0 にならない
        assert!(s.backlog_settled < 100.0, "settled={}", s.backlog_settled);
        // その「必ず残る1tickぶん」は、投入量（100rps × 60秒）を超えない
        assert!(
            s.backlog_total <= 6_000.0 + 1.0,
            "total={} が1tickの投入を超えている（掃けていない）",
            s.backlog_total
        );
    }

    // --- Tier1: Elastic (ASG/Fargate) ---

    #[test]
    fn elastic_scales_up_with_lag_and_recovers() {
        // ASG(1..6, +1/min): 需要ステップ400rpsに対しユニットが増えて追いつく
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let asg = g.add_node(ServiceRef::new("asg", "t3.micro-x1..6"));
        g.connect(a, asg);
        let mission = test_mission(400.0, false, 60);
        let mut sim = Simulation::new(mission, Catalog::slice_default(), g);
        let mut early_drop = false;
        let mut final_units = 0;
        while !sim.is_finished() {
            let r = sim.tick();
            if r.t_min < 3 && r.dropped_rps > 10.0 {
                early_drop = true;
            }
            final_units = r.node_stats.iter().find_map(|n| n.units).unwrap_or(0);
        }
        assert!(early_drop, "スケール前は取りこぼす（ラグ）");
        assert!(final_units >= 6, "units={final_units}");
        let s = sim.summary();
        assert!(s.availability_pct > 90.0, "avail={}", s.availability_pct);
    }

    #[test]
    fn fargate_scales_faster_than_asg() {
        let build = |sref: ServiceRef| {
            let mut g = Graph::new();
            let a = g.add_node(alb());
            let w = g.add_node(sref);
            g.connect(a, w);
            g
        };
        let asg = run_to_end(
            test_mission(500.0, false, 30),
            build(ServiceRef::new("asg", "t3.micro-x1..6")),
        );
        let fargate = run_to_end(
            test_mission(500.0, false, 30),
            build(ServiceRef::new("fargate", "task-0.5vcpu")),
        );
        assert!(
            fargate.availability_pct > asg.availability_pct,
            "fargate={} asg={}",
            fargate.availability_pct,
            asg.availability_pct
        );
    }

    #[test]
    fn lambda_costs_per_request() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(a, l);
        let s = run_to_end(test_mission(100.0, false, 60), g);
        assert!(s.availability_pct > 99.0);
        // 実額の内訳: 100rps × 3600秒 = 36万リクエスト
        //   Lambda requests  36万 × $0.0000002                        = $0.072
        //   Lambda duration  36万pt(CPU) × 0.005625GB秒 × $0.0000166667 = $0.034
        //   ALB uptime       1時間 × $0.0243                            = $0.024
        //   ALB LCU          36万 ÷ 90,000 × $0.008                     = $0.032
        // 合計 ≈ $0.162（ALBに転送料の明細は無く、EC2を通さないので転送は乗らない）。
        // 固定費より従量が主（Lambdaらしさ）であることも併せて固定する
        assert!(
            s.total_cost_usd > 0.13 && s.total_cost_usd < 0.20,
            "cost={}",
            s.total_cost_usd
        );
    }

    // --- ミッションの意図固定 ---

    fn load_mission(n: u8) -> Mission {
        let src = match n {
            1 => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission01.ron"
            )),
            2 => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission02.ron"
            )),
            3 => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission03.ron"
            )),
            4 => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission04.ron"
            )),
            _ => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/missions/mission05.ron"
            )),
        };
        Mission::from_ron(src).unwrap()
    }

    #[test]
    fn mission01_initial_build_alone_fails() {
        let mission = load_mission(1);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let g = mission.initial.to_graph();
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, par, 0);
        assert!(!ev.cleared);
        assert!(s.availability_pct < clear.availability_pct);
    }

    #[test]
    fn mission01_reactive_fix_at_first_overload_clears_with_three_stars() {
        let mission = load_mission(1);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let graph = mission.initial.to_graph();
        let mut sim = Simulation::new(mission, Catalog::slice_default(), graph);

        let mut fixed = false;
        let change_count = 3;
        while !sim.is_finished() {
            let report = sim.tick();
            let overloaded = report.node_stats.iter().any(|s| s.overloaded);
            if overloaded && !fixed {
                fixed = true;
                let a = sim.graph().nodes_of_service("alb").next().unwrap();
                let r = sim.graph().nodes_of_service("rds").next().unwrap();
                for _ in 0..change_count {
                    let g = sim.graph_mut();
                    let e = g.add_node(ec2());
                    g.connect(a, e);
                    g.connect(e, r);
                }
            }
        }
        assert!(fixed);
        let s = sim.summary();
        let ev = evaluate(&s, &clear, par, change_count);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd
        );
        assert_eq!(ev.stars, 3);
    }

    #[test]
    fn mission02_open_gates_at_first_block_clears_with_three_stars() {
        let mission = load_mission(2);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let graph = mission.initial.to_graph();
        let mut sim = Simulation::new(mission, Catalog::slice_default(), graph);

        let mut fixed = false;
        let change_count = 2;
        while !sim.is_finished() {
            let r = sim.tick();
            if r.blocked_rps > 0.0 && !fixed {
                fixed = true;
                let closed: Vec<_> = sim
                    .graph()
                    .nodes()
                    .iter()
                    .filter(|n| !n.gate_open)
                    .map(|n| n.id)
                    .collect();
                assert_eq!(closed.len(), 2);
                for id in closed {
                    sim.graph_mut().set_gate(id, true);
                }
            }
        }
        assert!(fixed);
        let s = sim.summary();
        let ev = evaluate(&s, &clear, par, change_count);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={} blocked={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd, s.blocked_requests
        );
        assert_eq!(ev.stars, 3);
    }

    /// シムと採点の閾値だけを見る（変更回数 `1` は直接渡す）。操作から採点までを通す試験は
    /// `game_app` 側（`play::project` の `type_change_count_tests::mission03`・docs/71 R2-3）。
    #[test]
    fn mission03_variant_upgrade_clears() {
        // 静的サイト: CFをtunedへ（変更1回）で★3
        let mission = load_mission(3);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let mut g = mission.initial.to_graph();
        let cf = g.nodes_of_service("cloudfront").next().unwrap();
        g.set_variant(cf, "tuned");
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, par, 1);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd
        );
        assert_eq!(ev.stars, 3);
    }

    #[test]
    fn mission03_without_fix_fails() {
        let mission = load_mission(3);
        let clear = mission.clear.clone();
        let g = mission.initial.to_graph();
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, mission_par(3), 0);
        assert!(!ev.cleared);
    }

    fn mission_par(n: u8) -> u32 {
        load_mission(n).par_changes
    }

    #[test]
    fn mission04_add_lambda_clears() {
        // 非同期ワーカー: Lambda追加（変更1回）でキューが掃けて★3
        let mission = load_mission(4);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let mut g = mission.initial.to_graph();
        let q = g.nodes_of_service("sqs").next().unwrap();
        let r = g.nodes_of_service("rds").next().unwrap();
        let l = g.add_node(ServiceRef::new("lambda", "mem-128"));
        g.connect(q, l);
        g.connect(l, r);
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, par, 1);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={} backlog={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd, s.backlog_total
        );
        assert_eq!(ev.stars, 3);
    }

    #[test]
    fn mission04_without_worker_fails_on_queue() {
        let mission = load_mission(4);
        let clear = mission.clear.clone();
        let g = mission.initial.to_graph();
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, mission_par(4), 0);
        assert!(!ev.cleared);
        assert!(!ev.queues_ok, "キュー滞留が原因で失敗する");
    }

    #[test]
    fn mission03_allows_tuning_but_not_placing_cloudfront() {
        let m = load_mission(3);
        assert!(!m.can_place("cloudfront"), "追加は不可");
        assert!(m.can_tune("cloudfront"), "設定変更は可");
    }

    /// mission05はFargateでも有効解（ASGより速くスケールする）。
    #[test]
    fn mission05_fargate_clears() {
        let mission = load_mission(5);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let mut g = mission.initial.to_graph();
        let a = g.nodes_of_service("alb").next().unwrap();
        let r = g.nodes_of_service("rds").next().unwrap();
        let f = g.add_node(ServiceRef::new("fargate", "task-0.5vcpu"));
        g.connect(a, f);
        g.connect(f, r);
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, par, 1);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd
        );
        assert_eq!(ev.stars, 3);
    }

    /// 手動EC2増設（t3.small×2 = 変更2回）でもクリアできるが、par超過で★2。
    /// 「自動スケール1手 vs 手動2手」の比較をテストで固定する。
    #[test]
    fn mission05_manual_ec2_clears_with_two_stars() {
        let mission = load_mission(5);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let mut g = mission.initial.to_graph();
        let a = g.nodes_of_service("alb").next().unwrap();
        let r = g.nodes_of_service("rds").next().unwrap();
        let change_count = 2;
        for _ in 0..change_count {
            let e = g.add_node(ServiceRef::new("ec2", "t3.small"));
            g.connect(a, e);
            g.connect(e, r);
        }
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, par, change_count);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd
        );
        assert_eq!(ev.stars, 2, "手動増設はクリアできるが★2止まり");
    }

    #[test]
    fn mission05_asg_clears() {
        // 波状需要: ASGを1つ置く（変更1回）で★3
        let mission = load_mission(5);
        let clear = mission.clear.clone();
        let par = mission.par_changes;
        let mut g = mission.initial.to_graph();
        let a = g.nodes_of_service("alb").next().unwrap();
        let r = g.nodes_of_service("rds").next().unwrap();
        let asg = g.add_node(ServiceRef::new("asg", "t3.micro-x1..6"));
        g.connect(a, asg);
        g.connect(asg, r);
        let s = run_to_end(mission, g);
        let ev = evaluate(&s, &clear, par, 1);
        assert!(
            ev.cleared,
            "avail={} p95={} cost={}",
            s.availability_pct, s.p95_ms, s.total_cost_usd
        );
        assert_eq!(ev.stars, 3);
    }
}
