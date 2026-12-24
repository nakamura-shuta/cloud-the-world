//! 1 tick が外へ返す値（`TickReport` とその部品）。
//!
//! ここには判断を置かない——`tick` が積んだ結果を載せるだけの器。
//! 契約（docs/19 §11-B・docs/21 §2.2）は「どこで失われたかを混ぜない」こと。

use crate::catalog::{Axis, AxisValues, BillingMeter};
use crate::graph::NodeId;

/// 描画用のノード状態。utilization は 0.0〜（1.0超=過負荷）。
#[derive(Debug, Clone)]
pub struct NodeStat {
    pub id: NodeId,
    pub utilization: f64,
    pub overloaded: bool,
    /// 門（SG 簡易表現）が開いているか
    pub gate_open: bool,
    /// Queue ノードの滞留リクエスト数（それ以外は 0）
    pub queue_len: f64,
    /// オートスケール中の現在ユニット数（elastic 以外は None）
    pub units: Option<u32>,
    /// ボトルネック軸（docs/07 §9.1）。最も余裕の無い軸＝先に飽和する軸。
    /// None = Generic（全軸同率。互換モードでは常にこうなるので軸アイコンを出さない）
    pub bottleneck: Option<Axis>,
    /// 並行実行の枠で弾いた量（rps・Serverless 以外は 0。docs/19 §11-B）。
    /// `dropped` とも `blocked` とも別——警報が「どの関数が枠に当たっているか」を言えるように
    pub throttled_rps: f64,
    /// この tick の同時実行数（個・Serverless 以外は 0）。
    /// `admit` が返す観測値で、tick をまたぐ状態ではない（docs/19 §3 の割り切り）
    pub in_flight: f64,
    /// ウォームな環境で処理されたぶん（個・docs/21 §2.1）。Provisioned を設定していなければ 0
    pub warm: f64,
    /// Provisioned から溢れてオンデマンドへ回ったぶん（rps・docs/21 §2.2）。
    ///
    /// 実測のコールドスタート回数ではない——毎 tick の溢れをそのまま扱う近似。
    /// 画面では「追加レイテンシが発生しうる到着」と説明する
    pub on_demand_spillover_rps: f64,
    /// `Timeout` を超えて失敗した量（rps・docs/22 §4.1）。
    /// 警報が「どの関数がタイムアウトしているか」を言えるようにする
    pub timed_out_rps: f64,
}
/// リージョンの並行実行の共有資源（docs/19 §11-B）。
///
/// 未予約の関数は個別上限を持たず共有プールを分け合うので、関数の値だけでは
/// 「なぜ弾かれたか」を説明できない。画面が「この関数: 9 slots ／ 東京の共有未予約プール:
/// 使用 980 / 988 slots」と書けるように、リージョン単位の数もそのまま渡す。
#[derive(Debug, Clone, PartialEq)]
pub struct RegionConcurrency {
    /// `None` = リージョンを宣言していないミッション
    pub region: Option<String>,
    /// このリージョンのアカウント枠（ミッションの指定・既定 1000）
    pub account: u32,
    /// 予約済みの合計。未予約プールはこのぶん減る（予約は他から取り置く・docs/19 §2）
    pub reserved_total: u64,
    /// 共有未予約プール（`concurrency::unreserved_pool`。Provisioned も引く・docs/21 §2.4）。
    ///
    /// 画面の分母はこれ——`account` を分母にすると、他の関数が予約した枠まで
    /// 未予約側が使えるように読める（§11-B）
    pub unreserved_pool: f64,
    /// 未予約の関数へ配ったスロットの合計（＝プールの使用量）
    pub unreserved_used: f64,
    /// Provisioned の合計（docs/21）。予約の有無に関わらず設定されているぶん全部——
    /// 表示用で、枠への算入とは別（算入は `allocated_total`）
    pub provisioned_total: u64,
    /// 枠から取り置かれている合計（`ClaimedAccountConcurrency`・docs/21 §2.4）。
    ///
    /// `Σreserved + Σprovisioned（予約なしの関数だけ）`。
    /// `reserved_total + provisioned_total` と足さない——二重に引く
    pub allocated_total: u64,
    /// このリージョンに居る Serverless ノード（枠を食う面々）。
    ///
    /// 画面が「このノードはどのプールを分け合っているか」を引くために持つ——
    /// 呼び側がリージョンを解決し直すと、シムと違う規則で解決した瞬間にずれる
    pub nodes: Vec<NodeId>,
}
/// 課金内訳の1行。`component_id` 単位で集計する。
///
/// メーター単位では足りない: Fargate の「vCPU時間」と「メモリGB時間」はどちらも
/// `UptimeHours` なので、メーターで足すと画面で区別できず、出典 ID も衝突する。
///
/// 逆に、異なるサービスの同じ `component_id` はまとめる（ec2/rds/alb の "uptime" は1行）。
/// 請求の第一階層は「何で課金されたか」であって「どのノードか」ではないため。
/// ノード別の分解は `node_costs` が持つ。
#[derive(Debug, Clone, PartialEq)]
pub struct CostLine {
    pub meter: BillingMeter,
    /// 明細の安定ID（`PricingComponent::component_id`）。表示ラベルは `unit_label` 側
    pub component_id: String,
    pub amount_usd: f64,
}
/// 入口1つに注いだ量と、それを受けた建物の上限。
///
/// 2つを組で返す——設定値（倍率を掛ける前）と利用率（掛けた後）を画面で組み合わせると、
/// 「余力がある」と「上限を超えた」が同じ建物に出る。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntryFlow {
    pub node: NodeId,
    /// 倍率を掛けた後の量（毎秒）
    pub rps: f64,
    /// この tick の計算に使った上限（毎秒）。台数とジョブの負荷を織り込んだ値で、
    /// `NodeStat::units`（この tick の結果で増減した後の台数）とは時点が違う
    pub limit_rps: f64,
}
/// 1 tick（=シミュレーション1分）の観測結果。レンダラはこれだけ見れば描画できる。
#[derive(Debug, Clone)]
pub struct TickReport {
    pub t_min: u32,
    /// 需要カーブの値（ジッタ込み・rps）。入口（`TrafficSource`）は入っていない——
    /// 「カーブがいくつか」と「全体でいくつ要求されたか」は別の数
    pub demand_rps: f64,
    /// この tick の要求量（rps・docs/25 §5）＝ `demand_rps` ＋ `injected_rps`。
    ///
    /// 盤面の遍歴から作らない——作り手は [`injected_traffic`](crate::injected_traffic) の1本で、
    /// 数えるのは注入点で1回だけ。多段構成で辺の流量合計が何倍あっても動かない。
    /// 可用性（`SimSummary::total_requests`）と残差（`dropped_rps`）の基準はこちら。
    /// 入口が1つも無ければ `demand_rps` と厳密に同じ値
    pub requested_rps: f64,
    /// 入口が注入した量（rps・docs/25 §4）。ジッタは掛けない——入れた量がそのまま観測できる
    /// ことが教材価値。`requested_rps - demand_rps` そのものだが、引き算で作らせないために別掲する
    pub injected_rps: f64,
    pub served_rps: f64,
    pub dropped_rps: f64,
    /// 門（SG）で弾かれた量。過負荷落ちと区別して表示するため別掲
    pub blocked_rps: f64,
    /// 並行実行の枠で弾いた量（rps・docs/19 §4・§11-B）。
    ///
    /// `dropped_rps` から引き算して作らない——あちらは `requested - served` で、門で止まった量も
    /// LB や Compute で落ちた量も入った画面向けの残差。こちらは Lambda に到着した流れの
    /// 保存則（`arrivals = admitted + throttled`）の側で、混ぜるとどこで失われたのかが読めない
    pub throttled_rps: f64,
    /// Provisioned から溢れてオンデマンドへ回った量（rps・docs/21 §2.2）。
    /// コールドスタートの実測回数ではない
    pub on_demand_spillover_rps: f64,
    /// `Timeout` を超えて失敗した量（rps・docs/22 §4.1）。
    ///
    /// `throttled`（枠で弾いた）とも `dropped`（後段で落ちた）とも別——原因が違う。
    /// 保存則は `admitted = served + timed_out + その他の実行後失敗`
    pub timed_out_rps: f64,
    /// リージョンごとの並行実行の共有資源（docs/19 §11-B）。
    /// Serverless が1つも無いリージョンは載らない
    pub regions: Vec<RegionConcurrency>,
    /// この tick の同期経路の代表レイテンシ（ms、served 加重平均）
    pub latency_ms: f64,
    /// 全キューの滞留合計（リクエスト数）。直近 tick の投入も含む
    pub backlog_total: f64,
    /// 取り出す機会があったのに残っているぶん（＝`backlog_total` から直近 tick の投入を除く）。
    ///
    /// 投入はドレインの後に積むので（docs/19 §10）、`backlog_total` は流入が続く限り
    /// 必ず直近1 tick ぶんを含む。「掃けているか」は、警報もクリア判定もこちらを見る
    pub backlog_settled: f64,
    pub cost_usd_total: f64,
    /// この tick の明細別内訳（0 の行は含まない・メーター宣言順→component_id 順）。
    /// 合計は `cost_usd_total` とほぼ一致するが、厳密一致は保証しない——総額とは加算順が
    /// 違うので、最下位ビットだけずれうる（表示用の分解と割り切る）
    pub cost_breakdown: Vec<CostLine>,
    pub node_stats: Vec<NodeStat>,
    /// (from, to, rps) 。ドット描画の流量ソース
    pub edge_flows: Vec<(NodeId, NodeId, f64)>,
    /// 閉じた門に向かって弾かれた流量（バウンス演出用）
    pub blocked_flows: Vec<(NodeId, NodeId, f64)>,
    /// この tick にジョブが注入した負荷（ノード別・rps 相当。docs/07 §11.2-2）。
    /// ユーザー向けリクエストではないので可用性に数えず、`demand_rps`/`requested_rps`/
    /// `served_rps`/`blocked_rps` には含めない。`TrafficSource`（docs/25 §4）はユーザー
    /// リクエストの入口なので `requested_rps` に入る——混ぜない
    pub job_flows: Vec<(NodeId, f64)>,
    /// この tick のノード別コスト（USD）。0 の行は含まない。
    ///
    /// 明細（`cost_breakdown`）とは別の軸——明細は同じ `uptime` に ec2/rds/alb が合算される。
    /// 「どの建物にいくら」はこちらで見る（コイン演出の発生源・リザルトの内訳。docs/05 §4）
    pub node_costs: Vec<(NodeId, f64)>,
    /// ジョブ負荷が容量を超えて溢れた量（ノード別・軸別）。
    /// 可用性を下げない代わりに、溢れたことはここで見せる（docs/07 §11.2-2）。
    ///
    /// rps 1本にまとめないのは、ワークロードの異なる複数ジョブが同じノードに載ると、
    /// 軸別の超過量を単一の rps へ換算できないため。画面用のバーは
    /// 「超過量 ÷ その軸の容量」で軸ごとに導出する
    pub job_overflow: Vec<(NodeId, AxisValues)>,
    /// この tick に掛かっていた倍率（`LoadScale`）。画面が別に引くと、一時停止中に倍率を
    /// 変えたとき、計算に使っていない倍率を出す
    pub load_factor: f64,
    /// 入口ごとに注いだ量（`NodeId` 昇順とは限らない。合計は `injected_rps`）
    pub entry_flows: Vec<EntryFlow>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct SimSummary {
    pub total_requests: f64,
    pub served_requests: f64,
    /// DB を1度も経由せずに捌いた累計リクエスト数（docs/49 §4）。
    ///
    /// `served_requests` の部分集合で、失敗した量ではない。物理は盤面が決めるので、
    /// DB へ繋がっていないワーカーは DB なし経路で成功する（docs/49 §3 受入1）。
    /// [`ClearConditions::require_db_path`](crate::mission::ClearConditions::require_db_path)
    /// がこれを「0 であること」を達成条件にする。
    /// `served_requests` から引き算して作らない——DB 経路を通って成功した量と混ざる。
    pub served_without_db_path: f64,
    /// 門（SG）で弾かれた累計リクエスト数
    pub blocked_requests: f64,
    /// 並行実行の枠で弾かれた累計リクエスト数（docs/19 §11-B）。
    /// `blocked_requests` とは別の原因なので別に積む
    pub throttled_requests: f64,
    /// 現在（通常は終了時）のキュー滞留合計。直近 tick の投入も含む
    pub backlog_total: f64,
    /// 取り出す機会があったのに残っているぶん（`TickReport` と同じ意味）
    pub backlog_settled: f64,
    pub availability_pct: f64,
    pub p95_ms: f64,
    pub total_cost_usd: f64,
    /// ミッション通算の明細別内訳（0 の行は含まない）。結果画面・コスト内訳の表示用
    pub cost_breakdown: Vec<CostLine>,
    /// ミッション通算のノード別コスト（USD・0 の行は含まない・ノード ID 順）。
    /// リザルトの「どの建物にいくら掛かったか」に使う（docs/05 §4）
    pub node_costs: Vec<(NodeId, f64)>,
}
/// 実物では作れない構成（docs/19 §2）。リージョンごとに1件。
///
/// 「予約の合計がアカウント枠を超えている」は丸めて収める話ではない——
/// 実物でも作れないので、盤面の誤りとして人に伝える。
#[derive(Debug, Clone, PartialEq)]
pub struct ReservationProblem {
    /// どのリージョンか（`None` = リージョンを宣言していないミッション）
    pub region: Option<String>,
    pub error: crate::concurrency::ConcurrencyError,
}
impl std::fmt::Display for ReservationProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "リージョン {}: {}",
            self.region.as_deref().unwrap_or("未指定"),
            self.error
        )
    }
}
/// (値, 重み) サンプル列の重み付き P95。サンプルが無ければ 0。
pub(super) fn weighted_p95(samples: &[(f64, f64)]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<(f64, f64)> = samples.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: f64 = sorted.iter().map(|(_, w)| w).sum();
    let threshold = total * 0.95;
    let mut acc = 0.0;
    for (v, w) in &sorted {
        acc += w;
        if acc >= threshold {
            return *v;
        }
    }
    sorted[sorted.len() - 1].0
}
