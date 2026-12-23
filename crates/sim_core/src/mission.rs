use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::catalog::{
    AxisValues, Catalog, Role, Scope, ServiceRef, default_provider, is_finite_non_negative,
};
use crate::graph::{Graph, NodeId};

/// ミッションの読み込み・検証エラー。
#[derive(Debug)]
pub enum MissionError {
    Parse(ron::error::SpannedError),
    /// スキーマとしては読めたが、設計上の不整合がある
    Invalid(Vec<String>),
}

impl fmt::Display for MissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "ミッションの構文エラー: {e}"),
            Self::Invalid(problems) => {
                write!(f, "ミッションの整合性エラー:\n  {}", problems.join("\n  "))
            }
        }
    }
}

impl std::error::Error for MissionError {}

/// 需要カーブのキーフレーム。t_min 昇順で持つ。
///
/// `PartialEq` は画面が「打ちかけと確定を比べる」ために要る（docs/61 §5.2a）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DemandPoint {
    pub t_min: u32,
    pub rps: f64,
}

/// 1リクエストあたりの資源消費プロファイル（docs/07 §9.1）。ミッションと Scenario で共有する型。
///
/// 各軸の既定は 1.0（docs/07 §9.2 の互換規則）。1軸だけ書けば残りは1のままなので
/// `workload: (cpu: 4.0)` のように「重い軸だけ」を宣言できる。
/// 消費0の軸は「その資源を使わない＝詰まらない」意味になる。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Workload {
    #[serde(default = "one")]
    pub cpu: f64,
    #[serde(default = "one")]
    pub mem: f64,
    #[serde(default = "one")]
    pub disk_io: f64,
    #[serde(default = "one")]
    pub net: f64,
}

fn one() -> f64 {
    1.0
}

impl Default for Workload {
    /// 4軸すべて1.0 = 旧ワークロード（未定義）と同じ（互換規則）。
    fn default() -> Self {
        Self {
            cpu: 1.0,
            mem: 1.0,
            disk_io: 1.0,
            net: 1.0,
        }
    }
}

impl Workload {
    /// シムが扱う4軸の組へ。
    pub fn per_request(&self) -> AxisValues {
        AxisValues {
            cpu: self.cpu,
            mem: self.mem,
            disk_io: self.disk_io,
            net: self.net,
        }
    }

    fn is_finite_and_used(&self) -> bool {
        let v = [self.cpu, self.mem, self.disk_io, self.net];
        v.iter().all(|x| x.is_finite() && *x >= 0.0) && v.iter().any(|x| *x > 0.0)
    }
}

/// 需要駆動の経路に循環があるかを返す（あれば循環に含まれるノード添字の1つ）。
///
/// 判定はここ1本——RON の検証とゲーム層の手動配線が別々に実装すると、片方だけ通り抜ける道が
/// できる（docs/07 §10.3）。v1 では循環を拒否する: 1リクエストがその輪を回り続け、呼び出し回数が
/// 無限に増えるため。
pub fn has_demand_cycle(node_count: usize, edges: &[(usize, usize)]) -> Option<usize> {
    // 深さ優先で後退辺を探す（0=未訪問 / 1=探索中 / 2=完了）
    let mut state = vec![0u8; node_count];
    let mut stack: Vec<(usize, usize)> = Vec::new(); // (ノード, 次に見る辺の添字)
    for start in 0..node_count {
        if state[start] != 0 {
            continue;
        }
        state[start] = 1;
        stack.push((start, 0));
        while let Some((node, edge_i)) = stack.pop() {
            let next = edges
                .iter()
                .enumerate()
                .skip(edge_i)
                .find(|(_, (from, _))| *from == node);
            match next {
                Some((i, (_, to))) => {
                    stack.push((node, i + 1));
                    if *to >= node_count {
                        continue; // 範囲外は別の検査が弾く
                    }
                    match state[*to] {
                        1 => return Some(*to), // 探索中のノードへ戻った＝循環
                        0 => {
                            state[*to] = 1;
                            stack.push((*to, 0));
                        }
                        _ => {}
                    }
                }
                None => state[node] = 2,
            }
        }
    }
    None
}

/// 辺ごとのアクセス定義（docs/07 §11.2-1）。省略時は 1回・呼び出し先ノードの workload。
///
/// 1リクエストがこの辺を何回通るか（`calls_per_request`）と、その呼び出し1回の軸別負荷
/// （`workload`）を持つ。
///
/// 分岐は各辺へ全量が流れる（ファンアウト）。分配したいときは `0.8` / `0.2` のように
/// 比率で書く——「複数辺があれば自動で等分」にしないのは、ファンアウト（全部に投げる）と
/// ロードバランス（分けて投げる）が別物で、暗黙に等分すると前者が書けなくなるため。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EdgeSpec {
    /// 1リクエストがこの辺を通る回数（N+1問題なら 10.0 等）。有限かつ正
    #[serde(default = "one")]
    pub calls_per_request: f64,
    /// この呼び出し1回の軸別負荷。省略時は呼び出し先ノードの workload（既定値の置き場）。
    /// 同じDBでも呼び出し元によって重さが違う（軽い読み取り vs 重い集計）ことを表すためにある
    #[serde(default)]
    pub workload: Option<Workload>,
}

impl Default for EdgeSpec {
    /// 省略時 = 1回・呼び出し先ノードの workload に従う。
    fn default() -> Self {
        Self {
            calls_per_request: 1.0,
            workload: None,
        }
    }
}

/// その辺で [`EdgeSpec`] が読まれるか（純関数）。
///
/// 「書いたのに効かない」を作らないための1本——検証はこれで弾き、シムはこの組でだけ
/// `calls_per_request` を読む。表が2つに割れると、片方だけ増えたときに黙って無視される辺ができる。
///
/// | 組 | 意味 |
/// |---|---|
/// | `Compute/Serverless → Database` | 1リクエストがこの辺を通る回数（N+1問題） |
/// | 発火の辺すべて | 発火の係数（docs/41 §5-1）——到達1回につき何回発火するか |
///
/// 発火の辺は [`crate::is_event_edge`] に訊く——ここへ書き写すと、Role を足したときに表だけ古くなる。
fn spec_applies(from: Option<Role>, to: Option<Role>) -> bool {
    if let (Some(f), Some(t)) = (from, to)
        && crate::is_event_edge(f, t)
    {
        return true;
    }
    matches!(
        (from, to),
        (
            Some(Role::Compute) | Some(Role::Serverless),
            Some(Role::Database)
        )
    )
}

impl EdgeSpec {
    fn is_valid(&self) -> bool {
        self.calls_per_request.is_finite()
            && self.calls_per_request > 0.0
            && self.workload.is_none_or(|w| w.is_finite_and_used())
    }
}

/// 時刻駆動のジョブ（docs/07 §11.2-2）。辺の自己ループにはしない——辺は「リクエストが通る道」で、
/// バッチは需要と無関係に発生する。同じ器に混ぜると `calls_per_request` の「1リクエストあたり」
/// という意味が壊れる。
///
/// 扱い: 容量は食いコストは発生するが、可用性には数えない（ユーザー向けリクエストではない）。
/// tick 内はジョブ → ユーザー需要の順に載せる（決定性のため順序を固定する）。
///
/// # 3つの器に分かれている（docs/66 §5 の決めること3）
///
/// 1つの型に「RON の定義」と「実行時のジョブ」を兼ねさせない——添字という意味が実行時まで漏れ、
/// 盤面を触ると別の建物を指す。
///
/// | [`JobSpec`] | RON 用。`target` は `initial.nodes` の添字（既存形式を維持） |
/// |---|---|
/// | [`crate::ResolvedJob`] | 実行用。`target` は [`NodeId`] |
/// | `game_app` の `ProjectJob` | 正本。`target` は `LogicalId`（盤面を触ってもずれない） |
///
/// 走行の直前に `ProjectJob → NodeBindings::owner_of → ResolvedJob` と解くのが `game_app` の仕事で、
/// 見つからないジョブは黙って別のノードへ向けず、除外して診断にする。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    pub id: String,
    /// 負荷を注入するノード（`initial.nodes` の添字）。
    /// 添字はここまで——実行へ渡すときは [`crate::ResolvedJob`] へ解く。
    pub target: usize,
    pub schedule: Schedule,
    /// 何件/分の呼び出しを注入するか。有限かつ非負
    pub rate_per_min: f64,
    /// 1件あたりの軸別負荷。省略時は対象ノードの workload
    #[serde(default)]
    pub workload: Option<Workload>,
}

/// 実行時のジョブ。宛先は [`NodeId`] で、添字ではない。
///
/// 作るのは呼び側——ミッションなら [`Mission::jobs_by_index`]、`game_app` なら `ProjectJob` からの解決。
/// `sim_core` は `LogicalId` を知らない（層の向きは `iac_core → sim_core` の1方向だけ）。
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedJob {
    pub id: String,
    pub target: NodeId,
    pub schedule: Schedule,
    pub rate_per_min: f64,
    pub workload: Option<Workload>,
}

/// ジョブの実行タイミング。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Schedule {
    /// `period_min` 分ごとに1分だけ走る（`offset_min` だけずらす）。
    /// `period_min > 0` かつ `0 <= offset_min < period_min`
    Every { period_min: u32, offset_min: u32 },
    /// 半開区間 `[from_min, to_min)` の間ずっと走る。`0 <= from < to <= duration_min`。
    /// 半開にするのは、隣接する窓を並べたときに境界の tick が二重に走らないようにするため
    Window { from_min: u32, to_min: u32 },
}

impl Schedule {
    /// この時刻にジョブが走るか。
    pub fn is_active(&self, t_min: u32) -> bool {
        match *self {
            Schedule::Every {
                period_min,
                offset_min,
            } => period_min > 0 && t_min % period_min == offset_min % period_min,
            Schedule::Window { from_min, to_min } => t_min >= from_min && t_min < to_min,
        }
    }
}

/// ミッション開始時の初期構成。edges はこの nodes 列に対するインデックスの組。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InitialGraph {
    pub nodes: Vec<ServiceRef>,
    pub edges: Vec<(usize, usize)>,
    /// 初期状態で門（SG）が閉じているノードのインデックス（「なぜか繋がらない」パズル用）
    #[serde(default)]
    pub closed_gates: Vec<usize>,
    /// ノードindex → 配置リージョンid（docs/07 §10）。未指定のノードはミッション既定リージョン。
    /// BTreeMap なのは反復順を固定して決定性を保つため
    #[serde(default)]
    pub node_regions: BTreeMap<usize, String>,
    /// ノードindex → そのノードでの1リクエストあたり処理負荷（docs/07 §9.1）。
    /// 未指定のノードは4軸すべて 1.0（`Workload::default`）。
    /// 辺側の指定が無いときの既定値の置き場（docs/07 §11.2-1b）
    #[serde(default)]
    pub node_workloads: BTreeMap<usize, Workload>,
    /// `edges` の添字 → その辺のアクセス定義（docs/07 §11.2-1）。
    /// 省略した辺は `EdgeSpec::default()`＝1回・呼び出し先ノードの workload
    #[serde(default)]
    pub edge_specs: BTreeMap<usize, EdgeSpec>,
}

impl InitialGraph {
    /// 添字 `i` のノードが `to_graph()` で受け取るID。
    ///
    /// `to_graph()` は新しい `Graph` に 0 から連番で採番するので、添字と ID は一致する。
    /// ジョブの `target`（添字）を実行中のグラフのノードへ結び付けるのにこれを使う——
    /// 「`nodes()` の i 番目」で引くとプレイヤーが初期ノードを消した時点でずれるので採らない。
    /// この一致は `to_graph_assigns_ids_matching_the_node_index` で固定してある。
    pub fn node_id(index: usize) -> NodeId {
        NodeId(index as u32)
    }

    pub fn to_graph(&self) -> Graph {
        let mut g = Graph::new();
        let ids: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, sref)| g.add_node_in(sref.clone(), self.node_regions.get(&i).cloned()))
            .collect();
        for (a, b) in &self.edges {
            g.connect(ids[*a], ids[*b]);
        }
        for idx in &self.closed_gates {
            if let Some(id) = ids.get(*idx) {
                g.set_gate(*id, false);
            }
        }
        for (idx, workload) in &self.node_workloads {
            if let Some(id) = ids.get(*idx) {
                g.set_workload(*id, *workload);
            }
        }
        // 辺の添字 → 実際の辺へ載せ替える（docs/07 §11.2-1）。
        // ここで移し替えるのは、シムが受け取るのは編集後のグラフで添字が対応しないため
        for (idx, spec) in &self.edge_specs {
            if let Some((a, b)) = self.edges.get(*idx)
                && let (Some(from), Some(to)) = (ids.get(*a), ids.get(*b))
            {
                g.set_edge_spec(*from, *to, *spec);
            }
        }
        g
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClearConditions {
    /// ミッション期間中の運用コスト合計の上限（USD）
    pub budget_usd: f64,
    pub p95_ms: f64,
    pub availability_pct: f64,
    /// 終了時に滞留が解消していることを要求する（非同期ミッション用）。
    ///
    /// 見るのは `SimSummary::backlog_settled`——直近 tick の投入は数えない。投入はドレインの後に
    /// 積むので（docs/19 §10）、流入が続く限りキューは空にならない。「空」ではなく
    /// 「取り出す機会があったのに残っているぶんが基準未満」が条件
    #[serde(default)]
    pub require_empty_queues: bool,
    /// DB へ到達する経路を要求する（docs/49 §4 の案A）。
    ///
    /// 物理は盤面が決める（繋いだものが動く）。ここに残るのは作者の教材意図だけ——「この依頼は
    /// DB を経由する処理である」という宣言で、満たさなければ数値が良くてもクリアにならない。
    ///
    /// ここを物理へ戻さない——旧 `Mission::requires_db` は物理と達成条件を1つのフラグで表し、
    /// サンドボックスで RDS も ElastiCache も動かなかった（docs/49 §1）。案C（診断だけで止めない）は
    /// 却下——M1/M2/M5 が DB なしでクリアできてしまう。
    ///
    /// 見るのは [`SimSummary::served_without_db_path`](crate::SimSummary::served_without_db_path)
    /// ——DB を1度も経由せずに捌いた量で、0 を要求する。
    #[serde(default)]
    pub require_db_path: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mission {
    pub id: String,
    pub title: String,
    pub brief: String,
    /// このミッションが属するクラウドプロバイダ（docs/06 §5）。既定は "aws"
    #[serde(default = "default_provider")]
    pub provider: String,
    /// ミッション選択画面での章（docs/06 §2）。ファイル自身が持つので中央レジストリが要らない
    #[serde(default = "default_chapter")]
    pub chapter: u32,
    /// 章内の並び順（同値ならファイル名順）
    #[serde(default)]
    pub order: u32,
    /// シミュレーション時間の長さ（分）。1 tick = 1分
    pub duration_min: u32,
    /// ミッション開始時の壁時計（0:00からの分）。時計表示と昼夜表現に使う（シム自体はtキー）
    #[serde(default)]
    pub start_min: u32,
    /// 需要ジッタ用シード（同シード同結果の決定性を保証）
    pub seed: u64,
    /// このミッションで使うリージョン id（docs/07 §10）。先頭が既定リージョン。
    /// 空＝単一リージョン扱いで、距離0・料金係数 1.0。
    #[serde(default)]
    pub regions: Vec<String>,
    /// 需要の発生リージョン（docs/07 §10.2-2）。入口までの距離レイテンシの起点になる。
    /// 省略時は `regions` の先頭（＝既定リージョン）で、単一リージョンなら距離0。
    ///
    /// v1 では1ミッションに1つ（複数の発生元を混ぜる形は採らない）。M12「遠い国からのアクセス」は
    /// 単一発生元で成立し、混在はシムの需要分割を伴うため。
    #[serde(default)]
    pub demand_region: Option<String>,
    /// リージョンごとのアカウント並行実行枠（docs/19 §9）。書いた分だけ上書きする。
    ///
    /// 未指定なら実物に合わせて 1000（[`crate::concurrency::DEFAULT_ACCOUNT_CONCURRENCY`]）で、
    /// 45ms の関数なら約22,000rps まで通るので上限に当たらない。盤面は16×9なので、
    /// 教材ミッションだけ小さい値へ絞る:
    ///
    /// ```ron
    /// regions: ["ap-northeast-1"],
    /// account_concurrency: {"ap-northeast-1": 12},
    /// ```
    ///
    /// キーは `regions` に宣言したリージョンだけ（`validate_self` が弾く）——宣言していない
    /// リージョンへ書いても誰も読まず、絞ったつもりで絞れていないミッションが黙って成立する
    #[serde(default)]
    pub account_concurrency: BTreeMap<String, u32>,
    pub demand: Vec<DemandPoint>,
    /// ミッション開始時に配置済みの構成。プレイヤーはここから編集する
    pub initial: InitialGraph,
    /// 時刻駆動のジョブ（docs/07 §11.2-2）。空ならジョブなし
    #[serde(default)]
    pub jobs: Vec<JobSpec>,
    /// プレイヤーが追加・削除できるサービスID。ここに無いサービス（初期配置の固定インフラ）は追加・撤去不可。
    /// 例: mission01 は "ec2" のみ（RDS を足すかは難易度の判断。理由は mission01 の RON に書いてある）
    #[serde(default)]
    pub placeable: Vec<String>,
    /// 追加・撤去は不可だがバリアント（設定）変更だけ許可するサービスID。
    /// 例: mission03 はCloudFrontの追加は不可だが、ヒット率チューニング（basic→tuned）は可
    #[serde(default)]
    pub editable_variants: Vec<String>,
    pub clear: ClearConditions,
    /// スコア(星)の基準となる想定変更回数。
    /// 変更回数 = 初期構成からの構成変更の合計（ノード追加・削除・タイプ変更・SG開閉
    /// ＋手動の接続・切断。作者定義の初期 edges とドラッグ移動は数えない。docs/07 §5）
    pub par_changes: u32,
}

fn default_chapter() -> u32 {
    1
}

impl Mission {
    /// RON の添字を、初期構成の [`NodeId`] へ解く。
    ///
    /// 使ってよいのは初期化のときと `sim_core` の試験だけ。走行のたびに呼ばない——添字は
    /// `initial.nodes` の並びに紐づいているので、撤去・追加した後の盤面では別の建物を指す。
    /// `game_app` は一度だけここを通し、以降は `LogicalId` で持つ（docs/66 §5 の決めること3）。
    pub fn jobs_by_index(&self) -> Vec<ResolvedJob> {
        self.jobs
            .iter()
            .map(|j| ResolvedJob {
                id: j.id.clone(),
                target: InitialGraph::node_id(j.target),
                schedule: j.schedule,
                rate_per_min: j.rate_per_min,
                workload: j.workload,
            })
            .collect()
    }

    /// 既定リージョン（`regions` の先頭）。リージョン未指定のノードはここに居るものとして扱う。
    pub fn default_region(&self) -> Option<&str> {
        self.regions.first().map(|s| s.as_str())
    }

    /// このリージョンのアカウント並行実行枠（docs/19 §9）。
    ///
    /// 書いていないリージョン（と、リージョンを宣言していないミッションの `None`）は実物の既定 1000。
    /// ここが唯一の解決点で、シムも画面も同じ答えを見る。
    pub fn account_concurrency(&self, region: Option<&str>) -> u32 {
        region
            .and_then(|r| self.account_concurrency.get(r).copied())
            .unwrap_or(crate::concurrency::DEFAULT_ACCOUNT_CONCURRENCY)
    }

    /// ゲームの都合で絞ってあるか（画面の但し書きの判断）。出すのは実物と違う数を使っているときだけ（docs/19 §9）。
    pub fn account_concurrency_is_tightened(&self, region: Option<&str>) -> bool {
        self.account_concurrency(region) != crate::concurrency::DEFAULT_ACCOUNT_CONCURRENCY
    }

    /// 需要の発生リージョン。省略時は `regions` の先頭（既定リージョン）。
    /// どちらも無ければ None＝単一リージョン扱いで距離0（docs/07 §10.2-5 の互換規則）。
    pub fn effective_demand_region(&self) -> Option<&str> {
        self.demand_region
            .as_deref()
            .or_else(|| self.default_region())
    }

    /// RON を読み、ミッション単体で判定できる整合性まで検証する。
    /// カタログとの突き合わせ（サービス・リージョンの実在）は `validate_against` で行う。
    pub fn from_ron(s: &str) -> Result<Self, MissionError> {
        let mission: Self = ron::from_str(s).map_err(MissionError::Parse)?;
        mission.validate_self()?;
        Ok(mission)
    }

    /// カタログを必要としない検査（添字の範囲・需要カーブ・数値の健全性）。
    fn validate_self(&self) -> Result<(), MissionError> {
        let mut problems = Vec::new();
        let n = self.initial.nodes.len();

        for (i, (a, b)) in self.initial.edges.iter().enumerate() {
            if *a >= n || *b >= n {
                problems.push(format!(
                    "initial.edges[{i}]: ノード添字が範囲外（({a}, {b}) / ノード数 {n}）"
                ));
            } else if a == b {
                problems.push(format!("initial.edges[{i}]: 自己ループ（{a}）"));
            }
            // 重複辺を拒否する（docs/07 §11.2-3）。`Graph` は同じ from→to を1本しか保持しないので、
            // 重複を許すと複数の `EdgeSpec` が実体1本の辺を指し、どちらが効くのか決められない
            if let Some(first) = self.initial.edges[..i].iter().position(|e| e == &(*a, *b)) {
                problems.push(format!(
                    "initial.edges[{i}]: 辺 ({a}, {b}) が initial.edges[{first}] と重複している                     ——グラフは同じ辺を1本しか持てないため、edge_specs の指す先が曖昧になる"
                ));
            }
        }
        for idx in &self.initial.closed_gates {
            if *idx >= n {
                problems.push(format!(
                    "initial.closed_gates: ノード添字 {idx} が範囲外（ノード数 {n}）"
                ));
            }
        }
        // --- アクセス定義（docs/07 §11.2-3）---
        for (idx, spec) in &self.initial.edge_specs {
            if *idx >= self.initial.edges.len() {
                problems.push(format!(
                    "initial.edge_specs: 辺の添字 {idx} が範囲外（辺の数 {}）",
                    self.initial.edges.len()
                ));
            }
            if !spec.is_valid() {
                problems.push(format!(
                    "initial.edge_specs[{idx}]: calls_per_request は有限かつ正（0にしたいなら辺を張らない）、\
                     workload は各軸が有限かつ非負で少なくとも1軸は正（実際: {spec:?}）"
                ));
            }
        }
        // --- アカウント並行実行枠（docs/19 §9）---
        // 宣言していないリージョンへ書かせない（書いても誰も読まない）
        for region in self.account_concurrency.keys() {
            if !self.regions.iter().any(|r| r == region) {
                problems.push(format!(
                    "account_concurrency: {region} はこのミッションの regions に無い\
                     （枠はリージョンごとの資源なので、宣言したリージョンにしか付けられない）"
                ));
            }
        }
        for (i, job) in self.jobs.iter().enumerate() {
            let label = format!("jobs[{i}]（{}）", job.id);
            // ID は非空かつミッション内で一意。報告と表示の識別子なので、同じ ID が並ぶと
            // 画面でもテストでも識別できない
            if job.id.trim().is_empty() {
                problems.push(format!("{label}: id は非空（報告と表示の識別子になる）"));
            } else if let Some(first) = self.jobs[..i].iter().position(|j| j.id == job.id) {
                problems.push(format!(
                    "{label}: id が jobs[{first}] と重複している（ミッション内で一意）"
                ));
            }
            if job.target >= n {
                problems.push(format!(
                    "{label}: target {} が範囲外（ノード数 {n}）",
                    job.target
                ));
            }
            if !is_finite_non_negative(job.rate_per_min) {
                problems.push(format!(
                    "{label}: rate_per_min は有限かつ非負（実際: {}）",
                    job.rate_per_min
                ));
            }
            if let Some(w) = job.workload
                && !w.is_finite_and_used()
            {
                problems.push(format!(
                    "{label}: workload の各軸は有限かつ非負・少なくとも1軸は正"
                ));
            }
            match job.schedule {
                Schedule::Every {
                    period_min,
                    offset_min,
                } => {
                    if period_min == 0 {
                        problems.push(format!("{label}: Every.period_min は1以上"));
                    } else if offset_min >= period_min {
                        problems.push(format!(
                            "{label}: Every.offset_min は 0 <= offset < period（実際: {offset_min} / {period_min}）"
                        ));
                    }
                }
                // 半開区間 [from, to)。隣接する窓を並べても境界のtickが二重に走らない
                Schedule::Window { from_min, to_min } => {
                    if from_min >= to_min {
                        problems.push(format!(
                            "{label}: Window は半開区間 [from, to) なので from < to（実際: {from_min}..{to_min}）"
                        ));
                    } else if to_min > self.duration_min {
                        problems.push(format!(
                            "{label}: Window.to_min はミッション長以内（実際: {to_min} > {}）",
                            self.duration_min
                        ));
                    }
                }
            }
        }
        // 需要駆動の循環は v1 では拒否（判定は `has_demand_cycle` 1本。ゲーム層の手動配線と共有）
        if let Some(cycle) = has_demand_cycle(self.initial.nodes.len(), &self.initial.edges) {
            problems.push(format!(
                "initial.edges: 需要駆動の経路に循環がある（{cycle:?}）。v1では拒否する\
                 ——1リクエストがこの輪を回り続け、呼び出し回数が無限に増えるため"
            ));
        }

        // 「キーが範囲外なら黙って無視」だと配置ミスに気づけないため、明示的に弾く
        for (idx, w) in &self.initial.node_workloads {
            if *idx >= n {
                problems.push(format!(
                    "initial.node_workloads: ノード添字 {idx} が範囲外（ノード数 {n}）"
                ));
            }
            if !w.is_finite_and_used() {
                problems.push(format!(
                    "initial.node_workloads[{idx}]: 各軸は有限かつ非負で、少なくとも1軸は正である必要がある（全軸0だと容量が無限になる）"
                ));
            }
        }
        for (idx, region) in &self.initial.node_regions {
            if *idx >= n {
                problems.push(format!(
                    "initial.node_regions: ノード添字 {idx} が範囲外（ノード数 {n}）"
                ));
            }
            if !self.regions.is_empty() && !self.regions.contains(region) {
                problems.push(format!(
                    "initial.node_regions[{idx}]: リージョン {region} はこのミッションの regions に無い"
                ));
            }
        }
        if self.duration_min == 0 {
            problems.push("duration_min は1以上".into());
        }
        // クリア条件は HUD の達成率表示で除数になるため、0 や NaN を水際で止める
        if !crate::catalog::is_finite_positive(self.clear.budget_usd) {
            problems.push(format!(
                "clear.budget_usd は有限かつ正（実際: {}）",
                self.clear.budget_usd
            ));
        }
        if !crate::catalog::is_finite_positive(self.clear.p95_ms) {
            problems.push(format!(
                "clear.p95_ms は有限かつ正（実際: {}）",
                self.clear.p95_ms
            ));
        }
        if !self.clear.availability_pct.is_finite()
            || !(0.0..=100.0).contains(&self.clear.availability_pct)
        {
            problems.push(format!(
                "clear.availability_pct は0..100の有限値（実際: {}）",
                self.clear.availability_pct
            ));
        }
        if self.demand.is_empty() {
            problems.push("demand が空（需要カーブが必要）".into());
        }
        for w in self.demand.windows(2) {
            if w[1].t_min <= w[0].t_min {
                problems.push(format!(
                    "demand は t_min 昇順であること（{} の後に {}）",
                    w[0].t_min, w[1].t_min
                ));
                break;
            }
        }
        for p in &self.demand {
            if !is_finite_non_negative(p.rps) {
                problems.push(format!(
                    "demand[t_min={}]: rps は有限かつ非負（実際: {}）",
                    p.t_min, p.rps
                ));
            }
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(MissionError::Invalid(problems))
        }
    }

    /// カタログとの突き合わせ検証。読込層はロード時にこれを必ず通す。
    pub fn validate_against(&self, catalog: &Catalog) -> Result<(), MissionError> {
        let mut problems = Vec::new();

        if self.provider != catalog.provider {
            problems.push(format!(
                "provider が不一致（ミッション: {} / カタログ: {}）",
                self.provider, catalog.provider
            ));
        }
        // 需要の発生リージョンは、カタログに在り、かつこのミッションの regions に在ること。
        // 黙って距離0に落とすと「遠い国からのアクセス」の課題が無言で成立してしまう
        if let Some(dr) = &self.demand_region {
            if catalog.region(dr).is_none() {
                problems.push(format!("demand_region: {dr} はカタログに定義が無い"));
            }
            if !self.regions.is_empty() && !self.regions.contains(dr) {
                problems.push(format!(
                    "demand_region: {dr} はこのミッションの regions に無い"
                ));
            }
        }
        // 配線は同一リージョン内のみ（docs/07 §10.2-1）。
        // Globalスコープ（CloudFront）は例外で、どのリージョンのオリジンにも繋げる（§10.2-6）。
        // 黙って許すと「海を渡る配線」が距離を受けずに成立してしまう
        let region_of = |idx: usize| -> Option<&str> {
            self.initial
                .node_regions
                .get(&idx)
                .map(|s| s.as_str())
                .or_else(|| self.default_region())
        };
        let is_global = |idx: usize| -> bool {
            self.initial
                .nodes
                .get(idx)
                .and_then(|sref| catalog.resolve(sref))
                .is_some_and(|(def, _)| def.scope == Scope::Global)
        };
        for (i, (a, b)) in self.initial.edges.iter().enumerate() {
            let count = self.initial.nodes.len();
            if *a >= count || *b >= count || is_global(*a) || is_global(*b) {
                continue;
            }
            let (ra, rb) = (region_of(*a), region_of(*b));
            if ra != rb {
                problems.push(format!(
                    "initial.edges[{i}]: リージョンを跨ぐ配線（{} -> {}）。\
                     v1では同一リージョン内のみ（Globalスコープのサービスは例外）",
                    ra.unwrap_or("既定"),
                    rb.unwrap_or("既定")
                ));
            }
        }
        for region in &self.regions {
            if catalog.region(region).is_none() {
                problems.push(format!("regions: {region} はカタログに定義が無い"));
            }
        }
        for (i, sref) in self.initial.nodes.iter().enumerate() {
            if sref.provider != self.provider {
                problems.push(format!(
                    "initial.nodes[{i}]: provider {} がミッションの {} と不一致",
                    sref.provider, self.provider
                ));
            } else if catalog.resolve(sref).is_none() {
                problems.push(format!(
                    "initial.nodes[{i}]: 未知のサービス/タイプ（{}/{}）",
                    sref.service, sref.variant
                ));
            }
        }
        for id in self.placeable.iter().chain(self.editable_variants.iter()) {
            if catalog.service(id).is_none() {
                problems.push(format!("placeable/editable_variants: 未知のサービス {id}"));
            }
        }
        // アクセス定義が効くのは `spec_applies` の組（ワーカー → Database と発火の辺）だけ
        // （docs/07 §11.2-3）。他の辺は書いても黙って無視されるので弾く——「書いたのに効かない」が
        // 一番たちが悪い失敗の仕方
        for (idx, spec) in &self.initial.edge_specs {
            if *spec == EdgeSpec::default() {
                continue; // 既定と同じ＝何も指定していないのと同じ
            }
            let Some((a, b)) = self.initial.edges.get(*idx) else {
                continue; // 範囲外は validate_self が弾く
            };
            let role_of = |i: &usize| -> Option<Role> {
                self.initial
                    .nodes
                    .get(*i)
                    .and_then(|sref| catalog.resolve(sref))
                    .map(|(def, _)| def.role)
            };
            if !spec_applies(role_of(a), role_of(b)) {
                problems.push(format!(
                    "initial.edge_specs[{idx}]: アクセス定義が効くのは                      Compute/Serverless -> Database と Storage -> Queue/Serverless の辺だけ                     （実際: {:?} -> {:?}）。他の経路は書いても無視されるので拒否する",
                    role_of(a),
                    role_of(b)
                ));
            }
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(MissionError::Invalid(problems))
        }
    }

    pub fn can_place(&self, service_id: &str) -> bool {
        self.placeable.iter().any(|s| s == service_id)
    }

    /// バリアント（インスタンスタイプ/設定）を変更できるか。placeable は暗黙に変更可。
    pub fn can_tune(&self, service_id: &str) -> bool {
        self.can_place(service_id) || self.editable_variants.iter().any(|s| s == service_id)
    }

    /// 時刻 t_min の需要（req/sec）。キーフレーム間は線形補間、範囲外は端値。
    pub fn demand_at(&self, t_min: u32) -> f64 {
        let pts = &self.demand;
        if pts.is_empty() {
            return 0.0;
        }
        if t_min <= pts[0].t_min {
            return pts[0].rps;
        }
        for w in pts.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if t_min <= b.t_min {
                let span = (b.t_min - a.t_min).max(1) as f64;
                let frac = (t_min - a.t_min) as f64 / span;
                return a.rps + (b.rps - a.rps) * frac;
            }
        }
        pts[pts.len() - 1].rps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mission_with_demand(demand: Vec<DemandPoint>) -> Mission {
        Mission {
            id: "t".into(),
            title: "t".into(),
            brief: "t".into(),
            provider: "aws".into(),
            chapter: 1,
            order: 0,
            duration_min: 100,
            start_min: 0,
            seed: 1,
            regions: vec![],
            demand_region: None,
            account_concurrency: BTreeMap::new(),
            demand,
            initial: InitialGraph::default(),
            jobs: vec![],
            placeable: vec![],
            editable_variants: vec![],
            clear: ClearConditions {
                budget_usd: 1.0,
                p95_ms: 100.0,
                availability_pct: 99.0,
                require_empty_queues: false,
                require_db_path: false,
            },
            par_changes: 1,
        }
    }

    #[test]
    fn initial_graph_builds_nodes_and_edges() {
        let init = InitialGraph {
            nodes: vec![
                ServiceRef::new("alb", "default"),
                ServiceRef::new("ec2", "t3.micro"),
                ServiceRef::new("rds", "db.t3.small"),
            ],
            edges: vec![(0, 1), (1, 2)],
            closed_gates: vec![2],
            ..Default::default()
        };
        let g = init.to_graph();
        assert_eq!(g.nodes().len(), 3);
        assert_eq!(g.edges().len(), 2);
        let alb = g.nodes_of_service("alb").next().unwrap();
        let ec2 = g.nodes_of_service("ec2").next().unwrap();
        let rds = g.nodes_of_service("rds").next().unwrap();
        assert_eq!(g.targets_of(alb).collect::<Vec<_>>(), vec![ec2]);
        assert!(g.node(ec2).unwrap().gate_open);
        assert!(
            !g.node(rds).unwrap().gate_open,
            "closed_gates指定が反映される"
        );
    }

    #[test]
    fn demand_interpolates_linearly() {
        let m = mission_with_demand(vec![
            DemandPoint {
                t_min: 10,
                rps: 100.0,
            },
            DemandPoint {
                t_min: 20,
                rps: 200.0,
            },
        ]);
        assert_eq!(m.demand_at(0), 100.0, "before first -> first");
        assert_eq!(m.demand_at(15), 150.0, "midpoint");
        assert_eq!(m.demand_at(99), 200.0, "after last -> last");
    }

    #[test]
    fn mission01_fixture_parses() {
        let src = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/missions/mission01.ron"
        ));
        let m = Mission::from_ron(src).expect("mission01.ron should parse");
        assert!(m.duration_min > 0);
        assert!(!m.demand.is_empty());
        // 達成条件の側に在る（docs/49 §4）——物理は盤面が決めるので、
        // ミッションが宣言するのは「DB を経由する処理を求める」という教材意図だけ
        assert!(m.clear.require_db_path);
        assert!(!m.initial.nodes.is_empty(), "初期構成が定義されていること");
        assert_eq!(m.placeable, vec!["ec2"], "mission01はEC2のみ追加可能");
        assert!(m.can_place("ec2"));
        assert!(!m.can_place("rds"));
    }
}
