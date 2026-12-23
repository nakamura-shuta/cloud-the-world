//! ゴールデン（`golden.rs`）と軸のテスト（`axes.rs`）で共有するシナリオ定義。
//!
//! 同じ盤面をそれぞれの test binary に書き写すと、片方だけ直して食い違う。
//! シナリオは「どのコードパスを決定的に通すか」の正本なので1箇所に置く。
//!
//! 一部だけ使う test binary（`access.rs` は `MISSIONS` のみ）があるので dead_code は許可する。
#![allow(dead_code)]

use sim_core::{Catalog, Graph, Mission, NodeId, Role};

pub const MISSIONS: [(&str, &str); 5] = [
    (
        "mission01",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/missions/mission01.ron"
        )),
    ),
    (
        "mission02",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/missions/mission02.ron"
        )),
    ),
    (
        "mission03",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/missions/mission03.ron"
        )),
    ),
    (
        "mission04",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/missions/mission04.ron"
        )),
    ),
    (
        "mission05",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/missions/mission05.ron"
        )),
    ),
];

/// 記録するシナリオ。想定解の知識に依存せず決定的に再現できる2種類を使う。
#[derive(Clone, Copy, PartialEq)]
pub enum Scenario {
    /// 初期構成のまま（過負荷・閉門など「失敗する経路」を捉える）
    Initial,
    /// 全門を開け、ワーカー（Compute/Serverless）を複製して同接続を張る。
    /// M2の閉門を解いて通常経路を通し、LBの容量加重分配も働かせる＝「成功する経路」を捉える
    Scaled,
    /// 全門を開け、`placeable` の各サービスを1つずつ標準配線で追加する。
    /// 初期構成に現れない lambda / asg / fargate（＝elastic・キュー消費の経路）を通すためのシナリオ
    Placeable,
}

pub const ALL_SCENARIOS: [Scenario; 3] = [Scenario::Initial, Scenario::Scaled, Scenario::Placeable];

impl Scenario {
    pub fn suffix(self) -> &'static str {
        match self {
            Scenario::Initial => "initial",
            Scenario::Scaled => "scaled",
            Scenario::Placeable => "placeable",
        }
    }
}

/// ワーカー増設シナリオのグラフを機械的に組み立てる（想定解そのものではない。
/// 目的は「多くのコードパスを決定的に通すこと」であり、クリアの正しさではない）。
pub fn scaled_graph(mission: &Mission, catalog: &Catalog) -> Graph {
    let mut g = mission.initial.to_graph();
    let ids: Vec<NodeId> = g.nodes().iter().map(|n| n.id).collect();
    for id in &ids {
        g.set_gate(*id, true);
    }
    for id in ids {
        let node = g.node(id).expect("node exists");
        if !matches!(
            catalog.role_of(&node.service),
            Some(Role::Compute) | Some(Role::Serverless)
        ) {
            continue;
        }
        let sref = node.service.clone();
        let incoming: Vec<NodeId> = g
            .edges()
            .iter()
            .filter(|(_, to)| *to == id)
            .map(|(from, _)| *from)
            .collect();
        let outgoing: Vec<NodeId> = g.targets_of(id).collect();
        let clone = g.add_node(sref);
        for from in incoming {
            g.connect(from, clone);
        }
        for to in outgoing {
            g.connect(clone, to);
        }
    }
    g
}

/// カバレッジ用のグラフ組み立て（`mission.placeable` のサービスを1つずつ追加する）。
///
/// ゲーム層の配線を検証するものではない。配線ルールの正本はゲーム層にあり、ここは
/// lambda/asg/fargate の経路を決定的に通すために、それらしい形へ繋ぐだけ
/// （形は docs/06 §3 のルール v2 に倣うが、一致の保証は無い）。
pub fn coverage_graph(mission: &Mission, catalog: &Catalog) -> Graph {
    coverage_graph_of(mission, catalog, &mission.placeable)
}

/// 置くものを呼び側が決める版（docs/46 段4）。
///
/// ゴールデンはミッションの `placeable` のまま（盤面が変わると基準が動く）。軸の検証
/// （`axes.rs`）だけは全サービスを通す——目的が「軸対応経路を1つも未検証で残さないこと」なので。
/// ミッションの `placeable` に足して済ませない——あれは「そのミッションで何を学ばせるか」で、
/// 試験の都合で広げるものではない。
pub fn coverage_graph_of(mission: &Mission, catalog: &Catalog, services: &[String]) -> Graph {
    let mut g = mission.initial.to_graph();
    for id in g.nodes().iter().map(|n| n.id).collect::<Vec<_>>() {
        g.set_gate(id, true);
    }
    let ids_of = |g: &Graph, role: Role| -> Vec<NodeId> {
        g.nodes()
            .iter()
            .filter(|n| catalog.role_of(&n.service) == Some(role))
            .map(|n| n.id)
            .collect()
    };
    for service_id in services {
        let Some(def) = catalog.service(service_id) else {
            continue;
        };
        let sref = sim_core::ServiceRef::new(service_id, &def.default_variant().id);
        let lbs = ids_of(&g, Role::LoadBalancer);
        let queues = ids_of(&g, Role::Queue);
        let dbs = ids_of(&g, Role::Database);
        let new_id = g.add_node(sref);
        match def.role {
            // LB→全Compute、Compute→全DB+全Queue
            Role::Compute => {
                for lb in lbs {
                    g.connect(lb, new_id);
                }
                for db in dbs {
                    g.connect(new_id, db);
                }
                for q in queues {
                    g.connect(new_id, q);
                }
            }
            // Queueがあれば Queue→Serverless、無ければ LB→Serverless。Serverless→全DB
            Role::Serverless => {
                let sources = if queues.is_empty() { lbs } else { queues };
                for src in sources {
                    g.connect(src, new_id);
                }
                for db in dbs {
                    g.connect(new_id, db);
                }
            }
            // アプリ層のキャッシュ（docs/46）: Compute → Cache → DB。
            // 入口のキャッシュ（CDN）はここで足さない——`edge_cache` が需要を横取りし、
            // 既存シナリオの流量が動く。以下どの腕も、繋ぎ先が無ければ置かない（浮いたノードを作らない）
            Role::Cache if !def.edge_cache => {
                let computes = ids_of(&g, Role::Compute);
                if computes.is_empty() || dbs.is_empty() {
                    g.remove_node(new_id);
                } else {
                    for c in computes {
                        g.connect(c, new_id);
                    }
                    for db in dbs {
                        g.connect(new_id, db);
                    }
                }
            }
            // 2つ目の入口（docs/54）: Compute と Serverless へ繋ぐ。入口なので向きが逆（LB → ワーカー）。
            // Role ごとに腕を書く——`_` で捨てると、サービスを足した瞬間に
            // 「1度も実行されなかった」で番人が鳴る（Cache・LoadBalancer・Database で踏んだ）
            Role::LoadBalancer => {
                let workers: Vec<NodeId> = ids_of(&g, Role::Compute)
                    .into_iter()
                    .chain(ids_of(&g, Role::Serverless))
                    .collect();
                if workers.is_empty() {
                    g.remove_node(new_id);
                } else {
                    for w in workers {
                        g.connect(new_id, w);
                    }
                }
            }
            // 配るもの（docs/56）: Storage から受け、Serverless へ配る。入口ではない
            // （`role_flow_rank` も Serverless の後ろ）
            Role::EventRouter => {
                let sources = ids_of(&g, Role::Storage);
                let targets = ids_of(&g, Role::Serverless);
                if sources.is_empty() || targets.is_empty() {
                    g.remove_node(new_id);
                } else {
                    for src in sources {
                        g.connect(src, new_id);
                    }
                    for t in targets {
                        g.connect(new_id, t);
                    }
                }
            }
            // 2つ目の Database（docs/51 §5）: Compute と Serverless から繋ぐ
            Role::Database => {
                let workers: Vec<NodeId> = ids_of(&g, Role::Compute)
                    .into_iter()
                    .chain(ids_of(&g, Role::Serverless))
                    .collect();
                if workers.is_empty() {
                    g.remove_node(new_id);
                } else {
                    for w in workers {
                        g.connect(w, new_id);
                    }
                }
            }
            // モデルを呼ぶ終端（docs/60 §3.4）: Compute と Serverless から呼ばれ、先へは何も出ない。
            // `Database` と同じ形だが同じ腕にまとめない——料金の計り方も診断も別なので、
            // まとめると片方だけ変えたいときに割れる
            Role::Inference => {
                let callers: Vec<NodeId> = ids_of(&g, Role::Compute)
                    .into_iter()
                    .chain(ids_of(&g, Role::Serverless))
                    .collect();
                if callers.is_empty() {
                    g.remove_node(new_id);
                } else {
                    for c in callers {
                        g.connect(c, new_id);
                    }
                }
            }
            _ => {
                g.remove_node(new_id);
            }
        }
    }
    g
}

/// カタログに居るが、まだシムの流路が無いサービス（docs/60）。いまは空
/// （`bedrock` は推論の段 `sim/workers.rs` の「モデルの呼び出し」を書いて外れた）。
///
/// `golden.rs` と `axes.rs` の両方が見るので1か所だけに置く。両方の番人が
/// 「ちょうどこの一覧と一致すること」を見るので、増えても減っても落ちる。空のまま保つのが仕事。
pub const NO_SIM_PATH_YET: [&str; 0] = [];

/// そもそも要求の流れに乗らない Role（docs/68 §2 ②）。
///
/// [`NO_SIM_PATH_YET`] と混ぜない——あちらは「まだ」で減らすのが仕事、こちらは「そもそも」
/// （見張るものには要求が通らない）で、流路を書く日は来ない。id ではなく Role で書くのは、
/// 同じ棚に載る2つ目（`Logs::LogGroup` 等）が来ても判断が要らないため。
///
/// 例外の裏は番人が取る: `architecture::simulation::the_watcher_does_not_join_the_capacity` が
/// `sim_core::sim` に `Role::Observability` が現れないことを見張る。
/// `_` で畳まない——Role を足した人に、乗るか乗らないかを決めさせる。
pub fn never_on_the_request_path(role: Role) -> bool {
    match role {
        Role::Observability => true,
        Role::LoadBalancer
        | Role::Compute
        | Role::Database
        | Role::Cache
        | Role::Queue
        | Role::Storage
        | Role::Serverless
        | Role::EventRouter
        | Role::Inference => false,
    }
}

/// シナリオに対応するグラフ（`golden.rs` と `axes.rs` で同じものを使う）。
pub fn graph_for(scenario: Scenario, mission: &Mission, catalog: &Catalog) -> Graph {
    match scenario {
        Scenario::Initial => mission.initial.to_graph(),
        Scenario::Scaled => scaled_graph(mission, catalog),
        Scenario::Placeable => coverage_graph(mission, catalog),
    }
}
