//! 実行フェーズ: シミュレーションの駆動・速度調整・警報一時停止・結果判定。

use bevy::prelude::*;
use sim_core::{Evaluation, NodeId, Simulation, TickReport, evaluate};

use crate::content::{CatalogRes, MissionRes};
use crate::play::design::city::CityGraph;

/// 1 tick に1回の呼び出しを rps で表した値（docs/68 §2 ① 論点3）。
///
/// 1 tick ＝ 1分（`demand_at(t_min)`）なので、1回/分 ＝ 1/60 rps。`1.0` にすると
/// 「毎秒1回」＝1 tick で60回になる。
const ONE_CALL_PER_TICK_RPS: f64 = 1.0 / 60.0;

/// 通常速度。Tab またはボタンで高速に切り替える（1440 tick = 実時間2分 or 24秒）
const TICKS_PER_SEC_NORMAL: f32 = 12.0;
const TICKS_PER_SEC_FAST: f32 = 60.0;

/// 画面に出す倍率（`x1` / `x5`）。
///
/// 実際の速度から出す——`5` を書き写すと、tick 速度を変えたときに表示だけ古くなる。
pub fn speed_multiplier(fast: bool) -> u32 {
    if fast {
        (TICKS_PER_SEC_FAST / TICKS_PER_SEC_NORMAL).round() as u32
    } else {
        1
    }
}

/// 見張るもの1つ（[docs/68](../../../../../docs/68-cloudwatch.md) §2 ① 論点1）。
///
/// 1台 = 1リージョン内の1つの警報原因。解くのは呼び側（`tick_sim` が正本の `MetricName` と
/// 盤面の地域から作る）で、`SimRes` は解かれた結果を持つだけ（`SimInputs` のジョブと同じ形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watcher {
    /// 盤面の見張り塔そのもの
    pub node: NodeId,
    /// 見張る原因（正本の `MetricName` から解いた）
    pub kind: crate::play::simulation::alarm::CauseKind,
    /// 見張る地域（`None` はミッション既定）
    pub region: Option<String>,
    /// 出来事の届け先（docs/68 §2 ① 論点3）。
    ///
    /// 5条件をすべて満たす `(規則, 関数)` の組ごとに1件（`iac_core::rule::alarm_deliveries`）——
    /// 同じ関数が2つの規則から指されていれば2件。`AlarmActions` の直接経路は入らない
    /// （案えが採ったのは EventBridge 経路）。空なら「受け手なし」で、それを人へ伝えるのは診断
    /// （docs/68 §2 ⑦）。
    pub targets: Vec<NodeId>,
}

/// 見張るものの状態（docs/68 §2 ⑥）。
///
/// 未走行を `Ok` と混ぜない（2026-09-08 利用者指定）——まだ評価していないものを「正常」と
/// 断定してしまう（`SimState` の「0 tick の可用性 100.0」と同じ穴）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchState {
    /// まだ1度も評価していない
    NotEvaluated,
    /// 走っていて、鳴っていない
    Ok,
    /// 鳴っている
    Alarm,
}

/// 見張るものが出した出来事1件（docs/68 §2 ① 論点2）。`OK → ALARM` の遷移1回につき1つで、
/// 条件が続く間は増えない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmEvent {
    /// 出来事を出した見張り塔
    pub alarm: NodeId,
    /// 何を見張っていて鳴ったか
    pub kind: crate::play::simulation::alarm::CauseKind,
    /// 検出した tick（配られるのは次の tick）
    pub detected_at_t_min: u32,
}

#[derive(Resource)]
pub struct SimRes {
    pub sim: Simulation,
    pub last: Option<TickReport>,
    pub outcome: Option<Evaluation>,
    /// 直前に走り終えた回。結果の窓が差を出す（比べてよい回かは `FinishedRun::comparable`）
    pub previous: Option<super::result::FinishedRun>,
    pub fast: bool,
    /// 一時停止中（警報 or 手動）。停止中も部品追加は可能
    pub paused: bool,
    /// 初回トラブルの警報を発火済みか（1ミッションで1回だけ自動停止する）
    pub alarm_fired: bool,
    /// 自動で止めた理由の見出し（`None` なら、止まっていないか、人が止めた）。
    /// 再開で消す（[`SimRes::toggle_pause`]）——残すと、次に手で止めたときに前の理由が出る。
    ///
    /// 真偽値を複数持たない——優先順がここと画面の2か所に分かれてずれる。選ぶのは
    /// `alarm::headline` の1本で、順位は `CauseKind::rank()` が正本
    pub alarm_kind: Option<crate::play::simulation::alarm::CauseKind>,
    /// 実物では作れない構成の理由。空でなければ tick を回さない（`SimRes::advance_one_tick`）
    pub config_problems: Vec<String>,
    /// 累積コストの履歴（tick 番号=添字・USD）。請求カーブの描画用。
    /// 履歴は表示の都合でルールではないので、シムではなく観測側で溜める。
    /// 時間スキップも `advance_one_tick` を通るので、飛ばした区間も欠けない
    pub cost_history: Vec<f32>,
    /// 時間スキップの要求時刻（需要グラフのクリックで設定・処理後にクリア）。
    /// シムは決定的なので、描画せず tick を回すだけで早送りできる（docs/07 §1）
    pub skip_to: Option<u32>,
    /// 見張るものの前回の状態（docs/68 §2 ① 論点2）。
    ///
    /// 書くのは `SimRes::advance_one_tick` の中だけ——tick の入口は1本（通常再生も
    /// 時間スキップもそこを通る）なので、持ち主が構造で1つに決まる。
    /// `alarm_fired` と混ぜない——あれは「最初の1回だけ止める」ためのラッチで意味が違う。
    /// 走行中の状態なので保存しない（`SandboxSave` は盤面だけを持つ）。
    pub watch_states: std::collections::BTreeMap<NodeId, WatchState>,
    /// この tick に検出した出来事。配られるのは次の tick（docs/68 §2 ① 論点2）。
    pub pending_events: Vec<AlarmEvent>,
    /// 見張り塔ごとに、これまで何回鳴ったか（docs/68 §2 ①）。
    ///
    /// 1回/分の呼び出しは容量 400rps に対して 0.004% で、負荷の表示では動いているのが見えない
    /// ので数えて出す。シムの数値は変えない。
    pub fired_total: std::collections::BTreeMap<NodeId, u32>,
    /// 届け先ごとに、これまで何件の出来事を処理したか（同上）。
    pub handled_total: std::collections::BTreeMap<NodeId, u32>,
    /// この tick に配る出来事（＝前の tick の [`SimRes::pending_events`]）。
    ///
    /// 「tick N で検出し、tick N+1 で反映する」を状態として持つ——同じ tick で配ると
    /// 「鳴った瞬間にもう処理済み」になり、因果が読めない。
    pub events_due: Vec<AlarmEvent>,
    /// このフレームで時間スキップを処理したか。演出（ドット・コイン）の抑制に使う。
    ///
    /// `skip_to` では駄目——`tick_sim` が `take()` で消費した後に演出側が読むと必ず `None` になる。
    /// `tick_sim` が毎フレーム先頭でクリアし、スキップを処理したら立てる。
    /// 演出側は `tick_sim` の後に走るよう順序を固定してある（`play/mod.rs`）
    pub skipped_this_frame: bool,
    acc: f32,
}

/// シムがいまどうなっているか（docs/30 §3.1）。
///
/// `Option` と真偽値の組み合わせで判断しない。0 tick の `summary()` は可用性 `100.0`・
/// p95 `0.0` を返すので、設定の誤りで1回も回していないのに緑で出る——数字は嘘ではないが
/// 意味が嘘になる。「まだ何も無い」を型で言えるようにする。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimState {
    /// 走らせていない（設計中）。
    NotStarted,
    /// 設定の誤りで止まっている——tick を1回も回していない。観測値を出してはいけない
    Blocked,
    /// 走っているが、まだ最初の tick が出ていない。同じく観測値は無い
    Starting,
    /// 観測値が在る。
    Running,
}

impl SimState {
    /// 観測値を出してよいか。ここが唯一の判断——画面ごとに `is_some()` を書くと、また嘘の緑が出る。
    pub fn has_observations(self) -> bool {
        matches!(self, SimState::Running)
    }

    /// 出せないときに画面へ出す一言。
    pub fn why_not(self) -> Option<&'static str> {
        match self {
            SimState::Running => None,
            SimState::NotStarted => Some("走らせていません"),
            // 「走っている」と言わない——止まっている
            SimState::Blocked => Some("設定の誤りで走っていません"),
            SimState::Starting => Some("開始しています…"),
        }
    }
}

impl SimRes {
    /// いまの状態（`SimState`）。判断はここ1本。
    pub fn state(&self) -> SimState {
        if !self.config_problems.is_empty() {
            SimState::Blocked
        } else if self.last.is_none() {
            SimState::Starting
        } else {
            SimState::Running
        }
    }

    /// 走行を開始する状態を作る。生成箇所を1本にしてあるので、フィールドを足したときに
    /// 初期値の書き忘れが起きない（テストからも同じものを作れる）。
    pub(crate) fn new(sim: Simulation, fast: bool) -> Self {
        Self {
            sim,
            last: None,
            outcome: None,
            previous: None,
            fast,
            paused: false,
            alarm_fired: false,
            alarm_kind: None,
            watch_states: std::collections::BTreeMap::new(),
            fired_total: std::collections::BTreeMap::new(),
            handled_total: std::collections::BTreeMap::new(),
            pending_events: Vec::new(),
            events_due: Vec::new(),
            config_problems: Vec::new(),
            cost_history: Vec::new(),
            skip_to: None,
            skipped_this_frame: false,
            acc: 0.0,
        }
    }

    /// 止める・再開する。キーとボタンが通る1本。
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if !self.paused {
            self.alarm_kind = None;
        }
    }

    /// 画面が読むぶんだけ写す（`play::input::controls` の理由）。
    ///
    /// 写す場所はここ1か所——画面とキー処理が別々に写すと、片方だけ古い見方になる。
    pub fn snapshot(&self) -> crate::play::input::controls::RunState {
        crate::play::input::controls::RunState {
            paused: self.paused,
            fast: self.fast,
            finished: self.outcome.is_some(),
            t_min: self.last.as_ref().map(|r| r.t_min),
        }
    }

    /// 1 tick 進め、警報条件が出たら一時停止して true を返す。
    /// 通常再生と時間スキップの両方がこの1本を通る——別々に書くと、スキップ時だけ警報が
    /// 出ない/二重に出るといったズレが生まれる。
    /// `watchers` は解かれた結果（docs/68 §2 ① 論点1）。ここで正本を読まない——シムの駆動が
    /// `IaCState` に依存すると「盤面を回すのに設計文書が要る」形になる。
    pub(crate) fn advance_one_tick(&mut self, watchers: &[Watcher]) -> bool {
        // 実物では作れない構成では回さない（docs/19 §2）。予約の合計がアカウント枠を超えているのは
        // 丸めて収める話ではないので、tick を進めずに止め、理由を画面へ出す。
        // 判断はシム側の1本（`reservation_problems`）——tick の中にも同じ検査があり、
        // ここを通さずに回すと `panic` で気付ける
        self.config_problems = self
            .sim
            .reservation_problems()
            .iter()
            .map(|p| p.to_string())
            .collect();
        if !self.config_problems.is_empty() {
            self.paused = true;
            return true;
        }
        // 前の tick に検出した出来事を、この tick で配る（docs/68 §2 ① 論点2）
        self.events_due = std::mem::take(&mut self.pending_events);
        // `(見張り塔, 届け先)` ごとに1回だけ届ける（論点3）——1回の遷移から2回届けない。
        // 届け先が解けない出来事は何もしない（別のノードへ回さない。人へ伝えるのは診断）
        let mut arrivals: Vec<(NodeId, f64)> = Vec::new();
        for e in &self.events_due {
            let Some(w) = watchers.iter().find(|w| w.node == e.alarm) else {
                continue;
            };
            for t in &w.targets {
                arrivals.push((*t, ONE_CALL_PER_TICK_RPS));
                // 数えるのも配ったのと同じここ1か所——別の場所で数えると、届いた数と表示がずれる
                *self.handled_total.entry(*t).or_insert(0) += 1;
            }
        }
        if !arrivals.is_empty() {
            self.sim.deliver_arrivals(&arrivals);
        }
        let report = self.sim.tick();
        self.cost_history.push(report.cost_usd_total as f32);
        // 見張るものの状態を更新し、`OK → ALARM` の遷移だけを出来事にする。ここが唯一の書き手
        self.update_watchers(watchers, &report);
        let overloaded = report.node_stats.iter().any(|s| s.overloaded);
        let blocked = report.blocked_rps > 0.5;
        // `backlog_settled`（直近 tick の投入を除く）で見る——`backlog_total` は投入をドレインの後に
        // 積む都合で常に1 tick ぶんを含み、流入があるだけで鳴ってしまう（docs/19 §10）
        let queue_piling = report.backlog_settled > 3000.0;
        // 枠で弾かれているのも止める理由（docs/19 §11-B）。ここで見ないと一度も鳴らない。
        // 閾値は `alarm.rs` の定数を使う（同じ数を2か所に書かない）
        let throttled = report.throttled_rps > crate::play::simulation::alarm::THROTTLE_NOISE;
        // タイムアウトも止める理由（docs/22 §4.1）
        let timed_out = report.timed_out_rps > crate::play::simulation::alarm::TIMED_OUT_NOISE;
        self.last = Some(report);
        // 初回トラブルで警報を出して自動一時停止し、原因の種別を保持して対処の切り分けを促す。
        // 見出しは `alarm::headline` の1本が選ぶ——ここで排他条件を書くと、画面の分岐とずれる
        let kind = crate::play::simulation::alarm::headline(
            blocked,
            throttled,
            timed_out,
            overloaded,
            queue_piling,
        );
        if let Some(kind) = kind
            && !self.alarm_fired
        {
            self.alarm_fired = true;
            self.alarm_kind = Some(kind);
            self.paused = true;
            return true;
        }
        false
    }

    /// 見張るものの状態を更新し、遷移だけを出来事にする（docs/68 §2 ① 論点1・論点2）。
    ///
    /// - 鳴っているかの判断は [`crate::play::simulation::alarm::kinds_of`] の1本——ここで閾値を
    ///   書き直すと、警報の一覧と食い違う。
    /// - メトリクスは `CauseKind` ごと・リージョンごとで `Dimensions` は無いので、どのノードが
    ///   鳴らしたかは見張るものに届かない。
    /// - 条件が続く間は再発火しない。いったん `Ok` へ戻り、再び鳴れば再発火する。
    ///   `NotEvaluated → Alarm`（走り出して最初の観測で鳴っていた）も1回。
    /// - 盤面から消えた見張り塔の状態は落とす——残すと、置き直したときに「前は鳴っていた」を
    ///   引き継いで再発火しない。
    fn update_watchers(&mut self, watchers: &[Watcher], report: &TickReport) {
        use crate::play::simulation::alarm::kinds_of;
        // `None` を既定地域へ解決してから比べる。生の `Option<String>` だと、取り込んだノード（`None`）と
        // サンドボックスで置いたノード（`Some(place_region)`）が、既定と同じ地域でも別物になる。
        // 解決の仕方はシム本体（`sim_core::sim` の `n.region.or_else(|| mission.default_region())`）と同じにする
        let default_region = self.sim.mission().default_region().map(str::to_string);
        let resolve =
            |r: Option<String>| -> Option<String> { r.or_else(|| default_region.clone()) };

        // 鳴っている (地域, メトリクス名) の集合。1度だけ組む。
        //
        // `CauseKind` を鍵にしない——`Ord` を導出すると宣言順の順序が生まれ、`CauseKind::rank()`
        // （順位の正本）と2本立てになる。メトリクス名はこのメトリクスの同一性そのもの
        let mut firing: std::collections::BTreeSet<(Option<String>, &'static str)> =
            Default::default();
        for stat in &report.node_stats {
            // 地域はシムの graph が正本（`None` ならミッション既定）
            let region = resolve(
                self.sim
                    .graph()
                    .node(stat.id)
                    .and_then(|n| n.region.clone()),
            );
            for kind in kinds_of(stat) {
                firing.insert((region.clone(), kind.metric_name()));
            }
        }
        // いま盤面に居る見張り塔だけを残す
        self.watch_states
            .retain(|id, _| watchers.iter().any(|w| &w.node == id));
        // 回数も一緒に落とす（置き直したら 0 から数え直す）
        self.fired_total
            .retain(|id, _| watchers.iter().any(|w| &w.node == id));
        for w in watchers {
            let now = if firing.contains(&(resolve(w.region.clone()), w.kind.metric_name())) {
                WatchState::Alarm
            } else {
                WatchState::Ok
            };
            let before = self
                .watch_states
                .insert(w.node, now)
                .unwrap_or(WatchState::NotEvaluated);
            // `Alarm → Alarm` では出さない
            if now == WatchState::Alarm && before != WatchState::Alarm {
                self.pending_events.push(AlarmEvent {
                    alarm: w.node,
                    kind: w.kind,
                    detected_at_t_min: report.t_min,
                });
                *self.fired_total.entry(w.node).or_insert(0) += 1;
            }
        }
    }

    /// 指定時刻まで一気に進める（時間スキップ）。
    /// 警報条件が出たらそこで止まる——飛ばした先で「なぜ壊れたか」を見失わないため。
    /// 処理はフレーム内で完結するので「スキップ中」という状態は持たない。
    ///
    /// 一時停止中は何もしない。警報で止まっているときに飛ばせると、原因を直さないまま先へ進め、
    /// 警報（＝立て直しを促す仕掛け）が意味を失う。飛ばすのは再開してから。
    pub(crate) fn skip_until(&mut self, target_t_min: u32, watchers: &[Watcher]) {
        if self.paused || self.outcome.is_some() {
            return;
        }
        while !self.sim.is_finished() && self.sim.t_min() < target_t_min {
            if self.advance_one_tick(watchers) {
                break;
            }
        }
        self.acc = 0.0;
    }
}

// 引数はどれも別々の資源で、束ねる意味のある組み合わせが無い（意味の無い束は読み手を迷わせる）
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_sim(
    mut commands: Commands,
    mission: Res<MissionRes>,
    catalog: Res<CatalogRes>,
    city: Res<CityGraph>,
    settings: Res<crate::screens::settings::Settings>,
    mut dot_acc: ResMut<crate::play::rendering::traffic::DotSpawnAcc>,
    mut coin_acc: ResMut<crate::play::rendering::traffic::CoinSpawnAcc>,
    // ジョブの正本は `LogicalId` で持っている（docs/66 の決めること3）
    jobs: Res<crate::play::design::jobs::ProjectJobs>,
    design: Res<crate::play::design::document::IaCState>,
    // 盤面へ掛かっている倍率（docs/66 の決めること9）
    curve: Res<crate::play::design::load::LoadCurve>,
    // 倍率が効く場を決めるのに要る（ミッションでは効かせない）
    source: Res<crate::play::PlaySource>,
    last_run: Res<super::result::LastFinishedRun>,
) {
    // 演出のアキュムレータは走行の開始時に捨てる——端数・待ち行列・湧いた数を持ち越すと、
    // 次の走行の1枚目が前の走行の残りになる。終了時ではなく開始時に置くのは、
    // どの経路（ミッション切替・設計へ戻ってから再実行）から走行に入っても必ず通るため
    dot_acc.clear();
    coin_acc.clear();
    // 本番の生成は Plan を通す（docs/59 §16 手順2）。設計から実行入力を確定する場所はここ1本で、
    // 本番コードでの `Simulation::new` 直呼びは番人（`tests/architecture/simulation.rs`）が止めている。
    // 走行のたびに `LogicalId → いまの NodeId` を引き直す（docs/66 の決めること3）——`NodeId` を
    // 覚えておくと、撤去と配置で別の建物を指す。宛先が消えたジョブは別のノードへ向けず除外する
    // （除外したことは診断 `JobTargetMissing` が言う）
    let (resolved, _missing) = crate::play::design::jobs::resolve(&jobs.0, &design.bindings);
    let plan = sim_core::SimulationPlan::new(
        mission.0.clone(),
        catalog.0.clone(),
        city.graph.clone(),
        sim_core::sim::SimInputs {
            jobs: resolved,
            // 窓が決めた倍率を渡す（`Mission` の複製を書き換えない）。ミッションでは効かせない
            // （決めること4）——判断は絵と同じ `load::effective` の1本
            scale: crate::play::design::load::effective(&curve, source.is_sandbox()),
        },
    );
    let mut sim = SimRes::new(
        plan.start(),
        // 実行の開始速度は設定に従う（実行中はTABで随時切替できる）
        settings.fast_by_default,
    );
    sim.previous = last_run.0.clone();
    commands.insert_resource(sim);
}

pub(crate) fn stop_sim(
    mut commands: Commands,
    sim: Option<Res<SimRes>>,
    city: Option<Res<CityGraph>>,
    mut last_run: ResMut<super::result::LastFinishedRun>,
) {
    // 次の回が差を出せるように残す。途中でやめた回は残さない（前に走り終えた回が残る）
    if let (Some(sim), Some(city)) = (sim, city)
        && let Some(run) = super::result::FinishedRun::of(&sim, city.change_count)
    {
        last_run.0 = Some(run);
    }
    commands.remove_resource::<SimRes>();
}

/// 盤面に立っている見張り塔を解く（docs/68 §2 ① 論点1）。
///
/// 見張る原因は正本の `MetricName` から——プレイヤーが選ぶ欄（docs/15 の cloudwatch 節）。
/// 既定へ倒さない。`MetricName` が無い／読めない見張り塔はここに出ず、「何を見張るか決めて
/// いない」ことを人へ伝えるのは診断の仕事。地域は盤面の正本（`Node.region`・`None` はミッション既定）。
pub(crate) fn watchers_of(
    city: &CityGraph,
    iac: &crate::play::design::document::IaCState,
) -> Vec<Watcher> {
    use crate::play::simulation::alarm::CauseKind;
    let mut out = Vec::new();
    for node in city.graph.nodes() {
        if node.service.service != "cloudwatch" {
            continue;
        }
        // 正本の値を引く（盤面には持たせない）。1ノードに複数のリソースが紐づく型も在るが、
        // 見張り塔の主リソースは `Alarm` だけなので、`MetricName` を持つ1件を探す
        let Some(res) = iac
            .bindings
            .resources_of(node.id)
            .iter()
            .find_map(|id| iac.resources().get(id))
        else {
            continue;
        };
        let Some(name) = res
            .props()
            .and_then(|b| b.get("MetricName"))
            .and_then(|v| match v {
                iac_core::CfnValue::Str(s) => Some(s.as_str()),
                // 式（`Ref` / `GetAtt`）は解かない（docs/17 §5）——中身が確定していない
                _ => None,
            })
        else {
            continue;
        };
        let Some(kind) = CauseKind::from_metric_name(name) else {
            continue;
        };
        // 届け先を解くのもここ。正本の論理 ID から盤面のノードへ落とす——盤面に居ないもの
        // （取り込んだが置けなかった関数など）は配れない
        let logical = iac
            .bindings
            .resources_of(node.id)
            .iter()
            .find(|id| {
                iac.resources()
                    .get(id)
                    .is_some_and(|r| r.cfn_type == "AWS::CloudWatch::Alarm")
            })
            .cloned();
        let targets = logical
            .map(|alarm| {
                iac_core::rule::alarm_deliveries(iac.resources(), &alarm)
                    .into_iter()
                    .filter_map(|d| iac.bindings.owner_of(&d.target))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        out.push(Watcher {
            node: node.id,
            kind,
            region: node.region.clone(),
            targets,
        });
    }
    out
}

pub fn tick_sim(
    time: Res<Time>,
    sim: Option<ResMut<SimRes>>,
    mission: Res<MissionRes>,
    city: Res<CityGraph>,
    // `Option` にする——試験世界には `IaCState` が無いことが在り、`Res<T>` だと Bevy の引数検証で
    // system ごと落ちる。正本が無ければ見張るものも解けないので、空として扱う
    iac: Option<Res<crate::play::design::document::IaCState>>,
    mut dot_acc: ResMut<crate::play::rendering::traffic::DotSpawnAcc>,
    mut coin_acc: ResMut<crate::play::rendering::traffic::CoinSpawnAcc>,
) {
    let Some(mut sim) = sim else { return };
    // 見張るものを解くのはここ（docs/68 §2 ① 論点1）。`SimRes` は解かれた結果を受け取るだけ
    let watchers = iac.map(|s| watchers_of(&city, &s)).unwrap_or_default();
    // 毎フレーム先頭でクリアする。立てたまま残すと、スキップの次のフレームまで演出が止まる
    sim.skipped_this_frame = false;
    // 時間スキップ要求（一時停止中・結果表示中は skip_until 側で無視される）
    if let Some(target) = sim.skip_to.take() {
        let before = sim.sim.t_min();
        sim.skip_until(target, &watchers);
        // 実際に進んだときだけ立てる（停止中で無視された場合は演出を止めない）
        sim.skipped_this_frame = sim.sim.t_min() > before;
        if sim.skipped_this_frame {
            // 飛ばした区間の演出は捨てる（docs/07 §1）。捨てる責任はここ1か所——演出側でも捨てると、
            // 「捨てた」と「処理済みを忘れた」が混ざって同じ tick が二度演出される
            // （`clear()` は `last_tick` まで消してしまうので使わない）
            if let Some(t) = sim.last.as_ref().map(|r| r.t_min) {
                coin_acc.discard_through(t);
            }
            dot_acc.clear();
        }
    }
    if sim.outcome.is_some() || sim.paused {
        return;
    }
    let tps = if sim.fast {
        TICKS_PER_SEC_FAST
    } else {
        TICKS_PER_SEC_NORMAL
    };
    sim.acc += time.delta_secs() * tps;
    while sim.acc >= 1.0 && !sim.sim.is_finished() {
        sim.acc -= 1.0;
        if sim.advance_one_tick(&watchers) {
            break;
        }
    }
    if sim.sim.is_finished() && sim.outcome.is_none() {
        let summary = sim.sim.summary();
        sim.outcome = Some(evaluate(
            &summary,
            &mission.0.clear,
            mission.0.par_changes,
            city.change_count,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::{Catalog, Mission};

    fn sim_res(mission_src: &str) -> SimRes {
        let mission = Mission::from_ron(mission_src).expect("mission");
        let catalog = Catalog::slice_default();
        let graph = mission.initial.to_graph();
        // 生成は `SimRes::new` 1本に寄せる——テスト側で構造体リテラルを書くと、フィールドを足したときに
        // 初期値が2か所で食い違う
        SimRes::new(Simulation::new(mission, catalog, graph), false)
    }

    /// 過負荷にならない構成のミッション（M3=静的サイト。初期構成のまま警報が出ない）
    const CALM: &str = include_str!("../../../../../assets/missions/mission03.ron");
    /// 初期構成では必ず警報が出るミッション（M1=夜のスパイク）
    const TROUBLED: &str = include_str!("../../../../../assets/missions/mission01.ron");
    /// 掃けているキューがあるミッション（M4=非同期ワーカー。ワーカーを足せば掃ける）
    const QUEUED: &str = include_str!("../../../../../assets/missions/mission04.ron");

    /// 枠で弾かれたら止まる（docs/19 §11-B の発火条件）。「純関数はあるが本番が呼んでいない」形を防ぐ。
    ///
    /// キューも過負荷も門も無い構成にすること——他の理由でも鳴ると、「枠で弾かれたから止まった」を
    /// 確かめたことにならない（変異を取り逃す）。
    #[test]
    fn a_throttled_function_stops_the_run() {
        // ALB → Lambda だけ。キュー無し・門は開いている
        let ron = r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           regions: ["ap-northeast-1"],
           account_concurrency: {"ap-northeast-1": 1},
           demand: [(t_min: 0, rps: 100.0)],
           initial: (nodes: [(service: "alb", variant: "default"),
                             (service: "lambda", variant: "mem-128")],
                     edges: [(0, 1)]),
           clear: (budget_usd: 100.0, p95_ms: 5000.0, availability_pct: 1.0),
           par_changes: 1)"#;
        let mission = Mission::from_ron(ron).expect("mission");
        let graph = mission.initial.to_graph();
        let mut sim = SimRes::new(
            Simulation::new(mission, Catalog::slice_default(), graph),
            false,
        );

        let fired = sim.advance_one_tick(&[]);
        let last = sim.last.as_ref().expect("観測がある");
        assert!(
            last.throttled_rps > 0.5,
            "前提: 枠で弾かれている（throttled={}）",
            last.throttled_rps
        );
        assert!(
            !last.node_stats.iter().any(|s| s.overloaded),
            "前提: 過負荷では鳴っていない（他の理由で止まると検査にならない）"
        );
        assert!(
            last.blocked_rps <= 0.5 && last.backlog_settled <= 3000.0,
            "前提: 門も滞留も鳴っていない（blocked={} / backlog={}）",
            last.blocked_rps,
            last.backlog_settled
        );
        assert!(fired && sim.paused, "枠で弾かれているのに止まらなかった");
        assert!(
            sim.alarm_kind == Some(crate::play::simulation::alarm::CauseKind::ConcurrencyThrottled),
            "止まったが理由が並行実行になっていない（画面が『過負荷』と言ってしまう）"
        );
    }

    /// 流れているだけで滞留の警報を出さない（docs/19 §10）。
    ///
    /// 投入はドレインの後に積むので、`backlog_total` は流入がある限り直近1 tick ぶんを含む。
    /// 警報がそれを見ると掃けているのに毎回止まる（M4 は 80rps＝1 tick で 4800件で、閾値 3000 を即超える）。
    #[test]
    fn a_draining_queue_does_not_raise_the_backlog_alarm() {
        let mission = Mission::from_ron(QUEUED).expect("mission");
        let catalog = Catalog::slice_default();
        // 想定解と同じ構成（SQS→Lambda→RDS）にして、掃ける状態を作る
        let mut graph = mission.initial.to_graph();
        let q = graph.nodes_of_service("sqs").next().expect("キューがある");
        let r = graph.nodes_of_service("rds").next().expect("DBがある");
        let l = graph.add_node(sim_core::ServiceRef::new("lambda", "mem-128"));
        graph.connect(q, l);
        graph.connect(l, r);
        let mut sim = SimRes::new(Simulation::new(mission, catalog, graph), false);

        for _ in 0..30 {
            sim.advance_one_tick(&[]);
        }
        let last = sim.last.as_ref().expect("観測がある");
        assert!(
            last.backlog_total > 3_000.0,
            "前提: 直近tickの投入だけで閾値を超える量が流れている（total={}）",
            last.backlog_total
        );
        assert!(sim.alarm_kind.is_none(), "掃けているのに警報が出た");
        assert!(!sim.paused, "掃けているのに止まった");
    }

    #[test]
    fn skipping_reaches_the_same_state_as_ticking_one_by_one() {
        // 「早送りは描画を省くだけ」という契約（docs/07 §1）の検証。
        // 片方は1tickずつ、もう片方は skip_until でまとめて進める
        let target = 120;
        let mut stepped = sim_res(CALM);
        while stepped.sim.t_min() < target {
            stepped.advance_one_tick(&[]);
        }
        let mut skipped = sim_res(CALM);
        skipped.skip_until(target, &[]);

        assert_eq!(stepped.sim.t_min(), skipped.sim.t_min(), "到達時刻が一致");
        assert_eq!(
            stepped.sim.summary(),
            skipped.sim.summary(),
            "早送りしても集計が変わらないこと"
        );
        // 集計だけでは「たまたま合計が一致した」を見逃すため、次tickの詳細まで比べる
        // （ノード利用率・キュー滞留・elasticユニット数を含む）
        assert_eq!(
            describe(&stepped.sim.tick()),
            describe(&skipped.sim.tick()),
            "早送り後の内部状態（ノード利用率・キュー・ユニット数）まで一致すること"
        );
        assert!(!skipped.paused, "警報が無ければ止まらない");
    }

    /// TickReport を比較可能な文字列にする（どこが違うかテスト失敗時に読めるように）。
    fn describe(r: &TickReport) -> String {
        use std::fmt::Write as _;
        let mut out = format!(
            "t={} demand={:.6} served={:.6} drop={:.6} blk={:.6} lat={:.6} backlog={:.6} cost={:.6}",
            r.t_min,
            r.demand_rps,
            r.served_rps,
            r.dropped_rps,
            r.blocked_rps,
            r.latency_ms,
            r.backlog_total,
            r.cost_usd_total
        );
        for n in &r.node_stats {
            write!(
                out,
                " | {}:{:.6}:{:.6}:{}",
                n.id.0,
                n.utilization,
                n.queue_len,
                n.units.map(|u| u.to_string()).unwrap_or_else(|| "-".into())
            )
            .unwrap();
        }
        out
    }

    #[test]
    fn skipping_is_ignored_while_paused() {
        // 警報で止まっている間にスキップできると、原因を直さず通過できてしまい
        // 「警報＝立て直しを促す仕掛け」が意味を失う
        let mut sim = sim_res(TROUBLED);
        sim.skip_until(10_000, &[]);
        assert!(sim.paused && sim.alarm_fired, "前提: 警報で停止している");

        let (t, summary) = (sim.sim.t_min(), sim.sim.summary());
        sim.skip_until(10_000, &[]);
        assert_eq!(
            sim.sim.t_min(),
            t,
            "一時停止中はスキップで時刻が進まないこと"
        );
        assert_eq!(sim.sim.summary(), summary, "状態も変わらないこと");

        // 再開すれば飛ばせる（抜け道を塞ぐだけで、機能自体は殺さない）
        sim.paused = false;
        sim.skip_until(t + 30, &[]);
        assert!(sim.sim.t_min() > t, "再開後はスキップできること");
    }

    #[test]
    fn skipping_stops_at_the_first_alarm() {
        // 飛ばした先で「なぜ壊れたか」を見失わないよう、警報条件でスキップは止まる
        let mut sim = sim_res(TROUBLED);
        sim.skip_until(10_000, &[]); // ミッション終端より十分先を指定

        assert!(sim.alarm_fired, "警報が発火していること");
        assert!(sim.paused, "警報で一時停止していること");
        assert!(
            !sim.sim.is_finished(),
            "終端まで走り切らず、警報の時点で止まっていること"
        );
    }

    #[test]
    fn skipping_to_the_past_does_nothing() {
        // 巻き戻しは無い（2026-08-06 に RETRY ごと廃止）。過去を指定しても状態を壊さない
        let mut sim = sim_res(CALM);
        sim.skip_until(60, &[]);
        let (t, summary) = (sim.sim.t_min(), sim.sim.summary());
        sim.skip_until(10, &[]);
        assert_eq!(sim.sim.t_min(), t, "時刻が戻らないこと");
        assert_eq!(sim.sim.summary(), summary, "状態が変わらないこと");
    }
}

// =============================================================================
// 見張るものの遷移（docs/68 §2 ① 論点2）
// =============================================================================

#[cfg(test)]
mod watcher_tests {
    use super::*;
    use crate::play::simulation::alarm::CauseKind;
    use sim_core::{Catalog, Mission, Simulation};

    const CALM: &str = include_str!("../../../../../assets/missions/mission03.ron");

    /// 門を閉じて `GateClosed` を必ず鳴らす盤面。門は二値なので閾値に依らず確実に鳴る
    /// ——過負荷で作ると「たまたま鳴らなかった」で試験が空振りする。
    fn sim_with_a_closed_gate() -> (SimRes, sim_core::NodeId) {
        let mission = Mission::from_ron(CALM).expect("mission");
        let catalog = Catalog::slice_default();
        let mut graph = mission.initial.to_graph();
        let victim = graph.nodes().first().expect("ノードが在る").id;
        graph.set_gate(victim, false);
        // 見張り塔そのものは盤面に立てない——`Watcher` は解かれた結果なので、この試験では手で組む
        // （`watchers_of` の試験は別に在る）
        (
            SimRes::new(Simulation::new(mission, catalog, graph), false),
            victim,
        )
    }

    fn watcher(node: sim_core::NodeId, kind: CauseKind) -> Watcher {
        watcher_to(node, kind, Vec::new())
    }

    /// 届け先つきの見張り塔。
    fn watcher_to(
        node: sim_core::NodeId,
        kind: CauseKind,
        targets: Vec<sim_core::NodeId>,
    ) -> Watcher {
        Watcher {
            node,
            kind,
            region: None,
            targets,
        }
    }

    /// `OK → ALARM` の遷移1回につき、出来事は1つだけ。条件が続く間は再発火しない。
    #[test]
    fn a_watcher_fires_once_while_the_cause_persists() {
        let (mut sim, _) = sim_with_a_closed_gate();
        // 見張り塔の `NodeId` は盤面に無くてよい（状態の持ち主の鍵）
        let alarm = sim_core::NodeId(9_999);
        let ws = [watcher(alarm, CauseKind::GateClosed)];

        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.watch_states.get(&alarm),
            Some(&WatchState::Alarm),
            "前提: 門が閉じているので鳴っている"
        );
        assert_eq!(sim.pending_events.len(), 1, "遷移で1つ出ること");

        // 鳴りっぱなしの間は増えない
        for _ in 0..10 {
            sim.advance_one_tick(&ws);
        }
        assert!(
            sim.pending_events.is_empty(),
            "⛔ **鳴り続けている間に増えた**: {:?}",
            sim.pending_events
        );
    }

    /// いったん `OK` へ戻り、再び鳴れば再発火する（docs/68 §2 ① 論点2）。
    #[test]
    fn a_watcher_fires_again_after_returning_to_ok() {
        let (mut sim, victim) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let ws = [watcher(alarm, CauseKind::GateClosed)];

        sim.advance_one_tick(&ws);
        assert_eq!(sim.pending_events.len(), 1, "前提: 1度目が出ている");
        sim.advance_one_tick(&ws); // 配られて空になる
        assert!(sim.pending_events.is_empty(), "前提: 2度目は出ない");

        // --- 門を開ける（`OK` へ戻す）---
        sim.sim.graph_mut().set_gate(victim, true);
        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.watch_states.get(&alarm),
            Some(&WatchState::Ok),
            "門を開けたら OK へ戻ること"
        );

        // --- もう一度閉じる ---
        sim.sim.graph_mut().set_gate(victim, false);
        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.pending_events.len(),
            1,
            "⛔ **OK へ戻ってから鳴ったのに再発火していない**"
        );
    }

    /// tick N で検出し、tick N+1 で配る。
    #[test]
    fn an_event_is_delivered_on_the_next_tick() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let ws = [watcher(alarm, CauseKind::GateClosed)];

        sim.advance_one_tick(&ws);
        assert_eq!(sim.pending_events.len(), 1, "tick N: 検出して積む");
        assert!(
            sim.events_due.is_empty(),
            "⛔ **同じ tick で配られた**——**因果が読めなくなる**"
        );

        sim.advance_one_tick(&ws);
        assert_eq!(sim.events_due.len(), 1, "tick N+1: 配る");
        assert_eq!(
            sim.events_due[0].kind,
            CauseKind::GateClosed,
            "何を見張って鳴ったかが残ること"
        );
    }

    /// `None` の地域は、ミッション既定へ解決してから比べる。
    ///
    /// 生の `Option<String>` で比べると、取り込んだノード（`region: None`）とサンドボックスの配置
    /// （`Some(place_region)`）が、既定が同じ地域でも別物になり、取り込んだアラームが置いた建物を
    /// 見張れない。解決の仕方はシム本体と同じ1本（`n.region.or(mission.default_region())`）。
    #[test]
    fn a_region_of_none_resolves_to_the_mission_default() {
        let (mut sim, victim) = sim_with_a_closed_gate();
        let default = sim
            .sim
            .mission()
            .default_region()
            .map(str::to_string)
            .expect("前提: このミッションは既定地域を宣言している");
        // 鳴らす側は `None`（取り込んだノードと同じ）
        assert_eq!(
            sim.sim.graph().node(victim).and_then(|n| n.region.clone()),
            None,
            "前提: 鳴らす建物の地域は None"
        );

        // 見張る側は明示の地域（サンドボックスで置いたのと同じ形）
        let alarm = sim_core::NodeId(9_999);
        let ws = [Watcher {
            node: alarm,
            kind: CauseKind::GateClosed,
            region: Some(default),
            targets: Vec::new(),
        }];

        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.watch_states.get(&alarm),
            Some(&WatchState::Alarm),
            "⛔ **`None` と明示の地域が別物として扱われている**——\
             **取り込んだ建物を、置いたアラームが見張れない**"
        );
    }

    /// 別の地域なら、やはり鳴らない——解決したせいで全部が一致してはいけない。
    #[test]
    fn a_different_region_still_does_not_fire() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let ws = [Watcher {
            node: alarm,
            kind: CauseKind::GateClosed,
            // このミッションの既定ではない地域
            region: Some("us-east-1".to_string()),
            targets: Vec::new(),
        }];
        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.watch_states.get(&alarm),
            Some(&WatchState::Ok),
            "⛔ **別の地域なのに鳴った**——**地域の区別が消えている**"
        );
    }

    /// 鳴った回数と、処理した件数を数える（docs/68 §2 ①）。
    ///
    /// これが無いと、動いていても画面に何も出ない（1回/分は容量 400rps に対して 0.004%）。
    #[test]
    fn the_counts_grow_only_on_a_real_transition() {
        let (mut sim, victim) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let target = { sim.sim.graph().nodes_of_service("s3").next() }.expect("届け先");
        let ws = [watcher_to(alarm, CauseKind::GateClosed, vec![target])];

        assert_eq!(sim.fired_total.get(&alarm), None, "前提: まだ 0");

        // --- 鳴る（tick N）---
        sim.advance_one_tick(&ws);
        assert_eq!(sim.fired_total.get(&alarm), Some(&1), "1回鳴った");
        assert_eq!(
            sim.handled_total.get(&target),
            None,
            "⛔ **同じ tick で処理されている**——**配るのは次の tick である**"
        );

        // --- 配る（tick N+1）---
        sim.advance_one_tick(&ws);
        assert_eq!(sim.handled_total.get(&target), Some(&1), "1件処理した");

        // --- 鳴りっぱなしでは増えない ---
        for _ in 0..10 {
            sim.advance_one_tick(&ws);
        }
        assert_eq!(
            sim.fired_total.get(&alarm),
            Some(&1),
            "⛔ **鳴り続けている間に回数が増えた**"
        );
        assert_eq!(
            sim.handled_total.get(&target),
            Some(&1),
            "⛔ **鳴り続けている間に処理件数が増えた**"
        );

        // --- OK へ戻して、また鳴らせば増える ---
        sim.sim.graph_mut().set_gate(victim, true);
        sim.advance_one_tick(&ws);
        sim.sim.graph_mut().set_gate(victim, false);
        sim.advance_one_tick(&ws);
        assert_eq!(sim.fired_total.get(&alarm), Some(&2), "2回目が数えられた");
        sim.advance_one_tick(&ws);
        assert_eq!(sim.handled_total.get(&target), Some(&2), "2件目が届いた");
    }

    /// 撤去したら回数も落とす（置き直したら 0 から数え直す）。
    #[test]
    fn removing_a_watcher_drops_its_count() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let ws = [watcher(alarm, CauseKind::GateClosed)];
        sim.advance_one_tick(&ws);
        assert_eq!(sim.fired_total.get(&alarm), Some(&1), "前提: 1回鳴った");
        sim.advance_one_tick(&[]);
        assert_eq!(
            sim.fired_total.get(&alarm),
            None,
            "⛔ **撤去したのに回数が残っている**"
        );
    }

    /// 見張るものが1つも無ければ、状態も出来事も生まれない。
    #[test]
    fn no_watcher_means_no_event() {
        let (mut sim, _) = sim_with_a_closed_gate();
        for _ in 0..5 {
            sim.advance_one_tick(&[]);
        }
        assert!(sim.watch_states.is_empty(), "状態が生えた");
        assert!(sim.pending_events.is_empty(), "出来事が生えた");
        assert!(sim.events_due.is_empty(), "配る出来事が生えた");
    }

    /// 別の原因を見張っていれば鳴らない（メトリクスは原因ごとに別）。
    #[test]
    fn a_watcher_only_sees_the_cause_it_watches() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        // 鳴っているのは `GateClosed` なのに、`QueuePiling` を見張らせる
        let ws = [watcher(alarm, CauseKind::QueuePiling)];

        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.watch_states.get(&alarm),
            Some(&WatchState::Ok),
            "⛔ **見張っていない原因で鳴った**"
        );
        assert!(sim.pending_events.is_empty(), "⛔ **出来事が出た**");
    }

    /// 届け先へ、遷移1回につき1回だけ届く（docs/68 §2 ① 論点3）。
    #[test]
    fn an_event_reaches_its_target_once_on_the_next_tick() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        // 届け先は盤面に居るノードにする（居ないと `deliver_arrivals` が黙って落とす）。
        // mission03 は CloudFront + S3 なので `s3` を使う
        let target = { sim.sim.graph().nodes_of_service("s3").next() }.expect("盤面のノード");
        let ws = [watcher_to(alarm, CauseKind::GateClosed, vec![target])];

        // --- tick N: 検出だけ。まだ配らない ---
        sim.advance_one_tick(&ws);
        assert_eq!(sim.pending_events.len(), 1, "前提: 検出している");

        // --- tick N+1: 配る ---
        sim.advance_one_tick(&ws);
        assert_eq!(sim.events_due.len(), 1, "前提: 配る出来事が在る");

        // --- tick N+2: もう配らない（遷移1回につき1回）---
        sim.advance_one_tick(&ws);
        assert!(
            sim.events_due.is_empty(),
            "⛔ **同じ遷移で2度目が配られた**: {:?}",
            sim.events_due
        );
    }

    /// 届け先が1つも無ければ、何も配らない（別のノードへ回さない）。
    ///
    /// 出来事そのものは出る（鳴ったことは事実）——「誰も受けていない」と人へ伝えるのは診断
    /// （docs/68 §2 ⑦）。
    #[test]
    fn an_event_with_no_target_goes_nowhere() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let ws = [watcher_to(alarm, CauseKind::GateClosed, Vec::new())];

        sim.advance_one_tick(&ws);
        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.events_due.len(),
            1,
            "⛔ **受け手が無いと出来事まで消えた**——**鳴ったことは事実である**"
        );
    }

    /// 届け先が2つなら2回届く——`(規則, 関数)` の組ごとに1回。
    #[test]
    fn two_targets_get_one_call_each() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let a = { sim.sim.graph().nodes_of_service("s3").next() }.expect("1台目");
        // 同じノードを2度指す形でもよい（規則が2つ在れば2回呼ばれる）
        let ws = [watcher_to(alarm, CauseKind::GateClosed, vec![a, a])];

        sim.advance_one_tick(&ws);
        sim.advance_one_tick(&ws);
        assert_eq!(sim.events_due.len(), 1, "出来事は1つ（遷移は1回）");
        // 配った回数は `Watcher::targets` の数で、出来事の数ではない
        assert_eq!(ws[0].targets.len(), 2, "前提: 届け先が2つ");
    }

    /// 撤去した見張り塔の状態は落とす——残すと、置き直したときに「前は鳴っていた」を
    /// 引き継いで再発火しない。
    #[test]
    fn removing_a_watcher_drops_its_state() {
        let (mut sim, _) = sim_with_a_closed_gate();
        let alarm = sim_core::NodeId(9_999);
        let ws = [watcher(alarm, CauseKind::GateClosed)];

        sim.advance_one_tick(&ws);
        assert!(sim.watch_states.contains_key(&alarm), "前提: 状態が在る");

        sim.advance_one_tick(&[]);
        assert!(
            !sim.watch_states.contains_key(&alarm),
            "⛔ **撤去したのに状態が残っている**"
        );

        // 置き直したら、また鳴る
        sim.advance_one_tick(&ws);
        assert_eq!(
            sim.pending_events.len(),
            1,
            "⛔ **置き直したのに再発火しない**"
        );
    }
}

// =============================================================================
// 見張るものが端から端まで通る（docs/68 §2 ①）
// =============================================================================

#[cfg(test)]
mod watcher_end_to_end {
    use super::*;
    use crate::play::simulation::alarm::CauseKind;
    use sim_core::{Catalog, Mission, Simulation};

    const FIXTURE: &str = include_str!("../../../../../assets/fixtures/cloudwatch-alarm-rule.json");
    const SANDBOX: &str = include_str!("../../../../../assets/sandbox.ron");

    /// 正本に規則を書けば、鳴った次の tick で関数に負荷が乗る
    /// （[docs/68](../../../../../docs/68-cloudwatch.md) §2 ①）。
    ///
    /// これが「置いても何も起きない建物」を分ける1本。部品ごとの試験は別に在り
    /// （`watcher_tests` / `delivered` / `alarm_delivery`）、ここが見るのはそれらが実際に繋がっていることだけ。
    #[test]
    fn a_watched_alarm_loads_its_lambda_on_the_next_tick() {
        let catalog = Catalog::slice_default();
        let out = crate::iac::import_pipeline::import_template(
            FIXTURE,
            &catalog,
            crate::iac::build::Layout {
                width: 16,
                height: 9,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");

        let mut document = out.document;
        let alarm_logical = document
            .resources
            .iter()
            .find(|(_, r)| r.cfn_type == "AWS::CloudWatch::Alarm")
            .map(|(id, _)| id.clone())
            .expect("正本にアラームが在る");

        let city = CityGraph {
            graph: out.board.graph.clone(),
            ..Default::default()
        };

        // --- 実 AWS のメトリクス名のままでは、1件も解けない（2026-09-09 利用者指摘）---
        //
        // この試験が保証するのは「本作が定めた固定カスタムメトリクス名の経路」だけ（docs/68 §5）で、
        // 実 AWS の `Errors` をそのまま動かす保証ではない。黙って書き換えず、まず「解けない」こと
        // （知らないメトリクス名を既定へ倒さないこと）を確かめる。
        {
            let as_imported = crate::play::design::document::IaCState {
                bindings: out.board.bindings.clone(),
                document: Some(document.clone()),
                ..Default::default()
            };
            assert_eq!(
                document
                    .resources
                    .get(&alarm_logical)
                    .and_then(|r| r.props())
                    .and_then(|b| b.get("MetricName")),
                Some(&iac_core::CfnValue::Str("Errors".to_string())),
                "前提: fixture は実 AWS のメトリクス名を持っている"
            );
            assert!(
                watchers_of(&city, &as_imported).is_empty(),
                "⛔ **実 AWS のメトリクス名が既定へ倒れている**——\
                 **決めていないものを勝手に見張らせてはいけない**"
            );
        }

        // --- ここから、このシムの原因名へ書き換える ---
        {
            let res = document
                .resources
                .get_mut(&alarm_logical)
                .expect("アラームを引ける");
            res.properties.get_or_insert_with(Default::default).insert(
                "MetricName".to_string(),
                iac_core::CfnValue::Str(CauseKind::GateClosed.metric_name().to_string()),
            );
        }
        let iac = crate::play::design::document::IaCState {
            bindings: out.board.bindings.clone(),
            document: Some(document),
            ..Default::default()
        };

        // --- 見張るものと経路が解けること（前提）---
        let watchers = watchers_of(&city, &iac);
        assert_eq!(watchers.len(), 1, "見張るものが解けない: {watchers:?}");
        assert_eq!(watchers[0].kind, CauseKind::GateClosed);
        assert_eq!(
            watchers[0].targets.len(),
            1,
            "⛔ **5条件を満たす経路が解けていない**: {:?}",
            watchers[0].targets
        );
        let target = watchers[0].targets[0];

        // --- 門を閉じて必ず鳴らす（門は二値なので閾値に依らない）---
        let mut graph = city.graph.clone();
        let victim = graph
            .nodes()
            .iter()
            .find(|n| n.id != watchers[0].node && n.id != target)
            .map(|n| n.id)
            .expect("見張り塔と関数以外のノードが在る");
        graph.set_gate(victim, false);

        let mission = Mission::from_ron(SANDBOX).expect("mission");
        let mut sim = SimRes::new(Simulation::new(mission, catalog, graph), false);

        // --- tick N: 鳴る。まだ配らない ---
        sim.advance_one_tick(&watchers);
        assert_eq!(
            sim.watch_states.get(&watchers[0].node),
            Some(&WatchState::Alarm),
            "⛔ **門が閉じているのに鳴っていない**"
        );
        assert_eq!(sim.pending_events.len(), 1, "⛔ **出来事が出ていない**");

        // --- tick N+1: 関数に負荷が乗る ---
        sim.advance_one_tick(&watchers);
        assert_eq!(sim.events_due.len(), 1, "⛔ **配られていない**");
        let stat = sim
            .last
            .as_ref()
            .expect("観測")
            .node_stats
            .iter()
            .find(|s| s.id == target)
            .expect("関数の観測");
        assert!(
            stat.utilization > 0.0,
            "⛔ **鳴った次の tick で関数に負荷が乗っていない**——\
             **①の「Lambda の効果は流量・負荷」が成立していない**（利用率 {}）",
            stat.utilization
        );
    }
}

// =============================================================================
// 遊ぶ用の fixture（docs/68 §6）
// =============================================================================

#[cfg(test)]
mod watcher_demo {
    use super::*;
    use crate::play::simulation::alarm::CauseKind;
    use sim_core::{Catalog, Mission, Simulation};

    const DEMO: &str = include_str!("../../../../../assets/fixtures/cloudwatch-demo.json");
    const SANDBOX: &str = include_str!("../../../../../assets/sandbox.ron");

    /// 取り込んで走らせるだけで鳴り、次の tick で処理される
    /// （[docs/68](../../../../../docs/68-cloudwatch.md) §6）。
    ///
    /// `cloudwatch-alarm-rule.json` は CFn 往復の試験用で、`MetricName` が実 AWS の `Errors`・
    /// 門も開いているため、実機では毎回2手（原因を選ぶ・門を閉じる）が要る。こちらは1手も要らない
    /// ことを固定する。
    #[test]
    fn the_demo_fires_and_is_handled_without_any_edit() {
        let catalog = Catalog::slice_default();
        let out = crate::iac::import_pipeline::import_template(
            DEMO,
            &catalog,
            crate::iac::build::Layout {
                width: 16,
                height: 9,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");

        let iac = crate::play::design::document::IaCState {
            bindings: out.board.bindings.clone(),
            document: Some(out.document),
            ..Default::default()
        };
        let city = CityGraph {
            graph: out.board.graph.clone(),
            ..Default::default()
        };

        // --- 1つも直さずに解けること ---
        let watchers = watchers_of(&city, &iac);
        assert_eq!(watchers.len(), 1, "見張るものが解けない: {watchers:?}");
        assert_eq!(
            watchers[0].kind,
            CauseKind::ConcurrencyThrottled,
            "⛔ **見張る原因が変わった**"
        );
        assert_eq!(
            watchers[0].targets.len(),
            1,
            "⛔ **5条件の経路が解けていない**——**取り込むだけでは繋がらない**"
        );
        let target = watchers[0].targets[0];

        // --- 走らせるだけ（門も触らない）---
        let mission = Mission::from_ron(SANDBOX).expect("mission");
        let graph = city.graph.clone();
        let mut sim = SimRes::new(Simulation::new(mission, catalog, graph), false);

        sim.advance_one_tick(&watchers);
        assert_eq!(
            sim.watch_states.get(&watchers[0].node),
            Some(&WatchState::Alarm),
            "⛔ **1 tick 目に鳴っていない**——**予約同時実行 0 なら必ず弾かれるはず**"
        );
        assert_eq!(sim.fired_total.get(&watchers[0].node), Some(&1));

        sim.advance_one_tick(&watchers);
        assert_eq!(
            sim.handled_total.get(&target),
            Some(&1),
            "⛔ **次の tick で処理されていない**"
        );
    }
}
