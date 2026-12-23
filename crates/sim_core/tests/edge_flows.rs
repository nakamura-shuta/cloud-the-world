//! `edge_flows` に出るのは、盤面に在る辺だけ（docs/48 §9）。
//!
//! 負荷の計算が合っていても、絵だけが嘘になりうる（キャッシュ経由で DB に届いた量を
//! 盤面に無い `worker → db` へ積むと、利用率も課金も正しいまま負荷の番人は緑になる）。
//! だからここは値を見ず、「どの辺に出したか」だけを見る。値の正しさは `traffic.rs` が
//! 受け持つ（役割を混ぜると、どちらの理由で落ちたのか分からなくなる）。
//!
//! `blocked_flows` も同じ番人が見る（docs/49 §5）——「絵と実在する辺の不一致」は1つの事実で、
//! 止まった量か通った量かで判定が変わる理由が無い。
//!
//! # 判定は「いま張ってある辺か」（docs/49 §5.1）
//!
//! `can_connect` や Role の表へ戻さない——規則上引ける辺なら実在しなくても通ってしまう
//! （`Compute → Database` は `can_connect` が許すが、盤面に張っていないことがある）。
//! カタログ起点・全サービス配置は試験入力の網羅のためで、判定の根拠ではない。

use sim_core::catalog::{Catalog, Role, ServiceDef, ServiceRef};
use sim_core::{Graph, Mission, NodeId, Simulation};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 達成条件（`require_db_path`）を渡せる形——物理に効かないことも総当たりで見る（docs/49 §4）。
fn mission(rps: f64, require_db_path: bool) -> Mission {
    Mission::from_ron(&format!(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: {rps})],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0,
                   require_db_path: {require_db_path}),
           par_changes: 1)"#
    ))
    .expect("ミッションが読める")
}

/// カタログから条件に合うサービスを既定 variant で集める。
///
/// 起点はカタログの項目（docs/47 §5.1）——名前を直書きすると、次に足したサービスが番人の外に落ちる。
fn services_where(c: &Catalog, f: &dyn Fn(&ServiceDef) -> bool) -> Vec<ServiceRef> {
    c.services
        .iter()
        .filter(|d| f(d))
        .map(|d| ServiceRef::new(&d.id, &d.default_variant))
        .collect()
}

/// 土台に1つ要るだけのサービス（LB・DB・キュー・キュー消費）。
///
/// 無ければ止まる——「居ないので回さなかった」を緑にしない。
fn one_where(c: &Catalog, what: &str, f: &dyn Fn(&ServiceDef) -> bool) -> ServiceRef {
    services_where(c, f)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("土台: カタログに {what} が1つも無い"))
}

/// キューの繋ぎ方——「消費側が LB 配下にも居るか」で通る段が変わる。
///
/// `AlsoAWorker`（`ALB → Lambda` と `SQS → Lambda` が同じ Lambda）は、段3（LB 経由）と
/// 段5（キュー消費）が1つのノードで交わる。
#[derive(Clone, Copy, PartialEq)]
enum QueueShape {
    /// キューを置かない
    None,
    /// `ワーカー → キュー → 消費側`。消費側は LB 配下に居ない（段5 だけを通る）
    SeparateConsumer,
    /// 同上＋消費側も LB 配下に置く（段3 と段5 の両方を通る）
    AlsoAWorker,
}

/// どこの門を閉じるか（docs/49 §5）。
///
/// `blocked_flows` は門を閉じないと1本も出ないので、閉じない盤面だけでは何も確かめていない。
/// 閉じる先は `blocked_flows` へ積む段と1対1——段を足したらここへ腕を足す。
#[derive(Clone, Copy, PartialEq)]
enum ClosedGate {
    /// 全部開いている（`edge_flows` 側の総当たり）
    None,
    /// DB の門（`worker → [cache] → 閉じた db` で盤面に無い `worker → db` を出さない・docs/48 §9.5）
    Db,
    /// ワーカーの門（`lb → worker` で止まる）
    Worker,
    /// キューの門（`worker → queue` で止まる）。キューの無い盤面では作らない
    Queue,
}

/// 1つの盤面。ワーカー・キャッシュ・入口キャッシュ・キュー・門・達成条件の総当たり。
struct BoardSpec {
    worker: ServiceRef,
    /// アプリ層のキャッシュ（`Role::Cache` かつ入口ではない）。`None` なら DB へ直結
    cache: Option<ServiceRef>,
    /// 入口のキャッシュ（CDN）。`Some` なら LB の手前に置く
    entry: Option<ServiceRef>,
    queue: QueueShape,
    closed: ClosedGate,
    /// 達成条件（`clear.require_db_path`）——物理に効かないことを見るための軸
    require_db_path: bool,
}

impl BoardSpec {
    fn label(&self) -> String {
        let name = |s: &Option<ServiceRef>| {
            s.as_ref()
                .map(|r| r.service.clone())
                .unwrap_or_else(|| "-".into())
        };
        format!(
            "worker={} cache={} entry={} queue={} closed={} require_db_path={}",
            self.worker.service,
            name(&self.cache),
            name(&self.entry),
            match self.queue {
                QueueShape::None => "-",
                QueueShape::SeparateConsumer => "別ノード",
                QueueShape::AlsoAWorker => "LB配下と兼任",
            },
            match self.closed {
                ClosedGate::None => "-",
                ClosedGate::Db => "DB",
                ClosedGate::Worker => "ワーカー",
                ClosedGate::Queue => "キュー",
            },
            self.require_db_path
        )
    }
}

/// 盤面を組む。繋ぎ方は1箇所に置く——試験ごとに書くと形が食い違う。
///
/// ```text
/// [入口キャッシュ?] → LB → ワーカー →（アプリ層キャッシュ?）→ DB
///                       └→ ワーカー → キュー? → 消費側 → DB（＋キャッシュ）
/// ```
fn build(c: &Catalog, spec: &BoardSpec) -> Graph {
    let lb_service = one_where(c, "LoadBalancer", &|d| d.role == Role::LoadBalancer);
    let db_service = one_where(c, "Database", &|d| d.role == Role::Database);
    let mut g = Graph::new();
    let lb = g.add_node(lb_service);
    let db = g.add_node(db_service);
    let w = g.add_node(spec.worker.clone());
    g.connect(lb, w);
    // キャッシュは1台を共有する——worker ごとだと容量の合算（docs/46 §12.11）を通らない
    let cache = spec.cache.as_ref().map(|s| {
        let id = g.add_node(s.clone());
        g.connect(id, db);
        id
    });
    match cache {
        Some(id) => {
            g.connect(w, id);
        }
        None => {
            g.connect(w, db);
        }
    }
    if let Some(entry) = &spec.entry {
        let id = g.add_node(entry.clone());
        g.connect(id, lb);
    }
    if spec.queue != QueueShape::None {
        let q = g.add_node(one_where(c, "Queue", &|d| d.role == Role::Queue));
        let consumer = g.add_node(one_where(c, "Serverless", &|d| d.role == Role::Serverless));
        g.connect(w, q);
        g.connect(q, consumer);
        // 消費側は DB へ直結させる（段5 は直結の DB しか見ない）。キャッシュも繋ぎ、
        // 直結とキャッシュ越しが同居する形（段3 は直結を優先する）を通す
        g.connect(consumer, db);
        if let Some(id) = cache {
            g.connect(consumer, id);
        }
        if spec.queue == QueueShape::AlsoAWorker {
            g.connect(lb, consumer);
        }
    }
    // 門は辺を張り終えてから閉じる。閉じる先はノードで指す——期待する辺を書くと
    // 「実装が言うとおり」になる
    match spec.closed {
        ClosedGate::None => {}
        ClosedGate::Db => {
            g.set_gate(db, false);
        }
        ClosedGate::Worker => {
            g.set_gate(w, false);
        }
        ClosedGate::Queue => {
            for id in g
                .nodes()
                .iter()
                .filter(|n| c.role_of(&n.service) == Some(Role::Queue))
                .map(|n| n.id)
                .collect::<Vec<_>>()
            {
                g.set_gate(id, false);
            }
        }
    }
    g
}

/// 総当たりの盤面を作る。キャッシュ・入口キャッシュ・キューは「無し」も回す。
fn all_boards(c: &Catalog) -> Vec<BoardSpec> {
    let workers = services_where(c, &|d| matches!(d.role, Role::Compute | Role::Serverless));
    let app_caches = services_where(c, &|d| d.role == Role::Cache && !d.edge_cache);
    let entries = services_where(c, &|d| d.role == Role::Cache && d.edge_cache);
    // 土台が痩せたら鳴らない番人になるので、前提のほうを先に言う（docs/46 §12.8）
    let role_of = |r: &ServiceRef| c.service(&r.service).expect("カタログに在る").role;
    assert!(
        workers.iter().any(|w| role_of(w) == Role::Compute)
            && workers.iter().any(|w| role_of(w) == Role::Serverless),
        "土台: Compute と Serverless が両方カタログに要る"
    );
    assert!(!app_caches.is_empty(), "土台: アプリ層のキャッシュが要る");
    assert!(!entries.is_empty(), "土台: 入口のキャッシュが要る");

    let mut out = Vec::new();
    for worker in &workers {
        for cache in std::iter::once(None).chain(app_caches.iter().cloned().map(Some)) {
            for entry in std::iter::once(None).chain(entries.iter().cloned().map(Some)) {
                for queue in [
                    QueueShape::None,
                    QueueShape::SeparateConsumer,
                    QueueShape::AlsoAWorker,
                ] {
                    // 門を閉じる盤面も回す（docs/49 §5）。キューが無い盤面でキューの門は作らない
                    // （閉じる相手が居ない軸は「鳴らない組み合わせ」を増やすだけ）
                    let gates: Vec<ClosedGate> = if queue == QueueShape::None {
                        vec![ClosedGate::None, ClosedGate::Db, ClosedGate::Worker]
                    } else {
                        vec![
                            ClosedGate::None,
                            ClosedGate::Db,
                            ClosedGate::Worker,
                            ClosedGate::Queue,
                        ]
                    };
                    for closed in gates {
                        for require_db_path in [false, true] {
                            out.push(BoardSpec {
                                worker: worker.clone(),
                                cache: cache.clone(),
                                entry: entry.clone(),
                                queue,
                                closed,
                                require_db_path,
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

/// `edge_flows` と `blocked_flows` は盤面に在る辺しか使わない（docs/48 §9 → docs/49 §5.1）。
///
/// 流量を積む段は tick の中に何か所もあり（入口キャッシュ・LB・キュー投入・DB・ドレイン・発火・
/// 発火先のキュー）、どれかが「近くのノード」で積み始めても負荷の番人は緑のまま。
/// 両方を1本で見る——片方だけだと、もう片方に同じ違反が残る（docs/48 §9.5）。
///
/// わざと壊して落ちることを見る:
///
/// | 変異（`sim/database.rs`） | どちらが鳴るか |
/// |---|---|
/// | 段3 の DB 流量を `t.via_cache.unwrap_or(*c_id)` から `*c_id` 固定へ戻す | `edge_flows` |
/// | 門を閉じた DB の `blocked` を `*c_id` 固定へ戻す | `blocked_flows` |
#[test]
fn every_edge_flow_lands_on_an_edge_that_exists_on_the_board() {
    let c = catalog();
    let boards = all_boards(&c);
    assert!(
        boards.len() >= 24,
        "土台: 構成が痩せている（{}）",
        boards.len()
    );
    // 門を閉じた盤面で `blocked_flows` を1本も見なかったら、番人が鳴っていない
    // （docs/46 §12.8）。全体で数える——需要が届かない組み合わせでは何も止まらないことがある
    let mut boards_with_blocked = 0;
    for spec in &boards {
        let g = build(&c, spec);
        let edges: Vec<(NodeId, NodeId)> = g.edges().to_vec();
        let name = {
            let names: Vec<(NodeId, String)> = g
                .nodes()
                .iter()
                .map(|n| (n.id, n.service.service.clone()))
                .collect();
            move |id: NodeId| -> String {
                names
                    .iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_else(|| format!("{id:?}"))
            }
        };
        let mut sim = Simulation::new(mission(200.0, spec.require_db_path), c.clone(), g);
        // 3tick 回す——キュー消費は tick 開始時点の backlog で決まるので
        // （docs/19 §10「2つ目の循環」）、1tick 目には段5 を通らない
        let mut seen_any = false;
        let mut seen_blocked = false;
        for t in 0..3 {
            let r = sim.tick();
            seen_any = seen_any || !r.edge_flows.is_empty();
            seen_blocked = seen_blocked || !r.blocked_flows.is_empty();
            // 同じ判定を2つの列に当てる——器の名前で規則を分けない
            for (kind, flows) in [("流量", &r.edge_flows), ("Blocked", &r.blocked_flows)] {
                for (from, to, rps) in flows {
                    assert!(
                        edges.contains(&(*from, *to)),
                        "⚠️ **盤面に無い辺へ{kind}が出ている**: {} → {}（{rps} rps・tick {t}）\
                         ／構成: {}\
                         ／⚠️ **利用率と課金は正しくても、線が嘘をつく**——\
                         **通った量も止まった量も、その辺に載せること**",
                        name(*from),
                        name(*to),
                        spec.label()
                    );
                }
            }
        }
        // 「何も出ていないから空」を合格にしない（docs/46 §12.8）。唯一のワーカーの門を
        // 閉じると流量が出ないことがあるので、どちらかが出ていることを見る
        assert!(
            seen_any || seen_blocked,
            "土台: この構成で辺の流量も Blocked も1本も出ていない（{}）",
            spec.label()
        );
        if seen_blocked {
            boards_with_blocked += 1;
        }
    }
    // 門を閉じる軸が実際に `blocked_flows` を作っていること（作らなければ何も確かめていない）
    assert!(
        boards_with_blocked >= boards.len() / 4,
        "土台: `blocked_flows` が出た盤面が {boards_with_blocked}/{} しか無い——\
         門を閉じる軸が効いていない",
        boards.len()
    );
}
