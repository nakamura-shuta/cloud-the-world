//! Serverless の受付（docs/19 §10-11・docs/21・docs/22 §4.1）。
//!
//! - 受付は状態を持たない——tick をまたいで持ち越さず、毎 tick 到着から作り直す。
//! - 到着を集める順序で結果が変わってはいけない（`BTreeMap` で畳む）。
//! - `tick` の「②合算・③受付・④配り戻し」だけがここを呼ぶ。

use std::collections::BTreeMap;

use super::NodeInfo;
use super::cost::MILLIS_PER_SECOND;
use super::report::RegionConcurrency;
use crate::catalog::Role;
use crate::concurrency::{self, Admission, Arrival, ConcurrencyLimit};
use crate::graph::NodeId;
use crate::mission::Mission;

/// Lambda の時間（docs/22 §4.1）。用途の違う時間を混ぜないのが要点。
///
/// | | 何のための時間か |
/// |---|---|
/// | `execution` | 枠の消費（docs/19 の `duration` そのもの） |
/// | `timed_out_warm` / `timed_out_cold` | `Timeout` と比べるためだけ |
/// | `occupied` | 枠を握っている時間——`min` は「失敗する呼び出しが `Timeout` で解放する」を表すためだけ |
///
/// `min` に通すのは `execution`（追加レイテンシを含まない）。含めるとスロット消費へ入り、
/// docs/21 の「コールドスタートは並行実行の計算に入れない」と両立しない。
/// `min` は成功化のためではない——成功したかは `timed_out_*` が決める。
#[derive(Debug, Clone, Copy)]
pub(super) struct LambdaTimes {
    /// 枠を握る時間（秒）= `min(execution, timeout)`。枠の消費はこれだけ
    pub(super) occupied: f64,
    /// ウォームな呼び出しが Timeout を超えるか
    pub(super) timed_out_warm: bool,
    /// オンデマンド（コールドスタートを踏む）呼び出しが Timeout を超えるか
    pub(super) timed_out_cold: bool,
}
impl LambdaTimes {
    /// Timeout 判定に含める追加レイテンシはコールドスタートだけ（docs/22 §4.1）。
    ///
    /// ウォームな呼び出しには乗らないので、溢れたぶんだけ判定が変わる。
    /// 下流の待ち時間は含めない（docs/19 §9 の固定点問題が戻るため）。
    pub(super) fn of(info: &NodeInfo) -> Self {
        let execution = info.base_latency / MILLIS_PER_SECOND;
        let cold = info.cold_start_ms / MILLIS_PER_SECOND;
        match info.timeout_sec {
            // 上限が無ければ失敗しないし、占有も実行時間のまま
            None => Self {
                occupied: execution,
                timed_out_warm: false,
                timed_out_cold: false,
            },
            Some(timeout) => Self {
                occupied: execution.min(timeout),
                timed_out_warm: execution > timeout,
                // 判定にだけ追加レイテンシを足す（枠の消費は太らない）
                timed_out_cold: execution + cold > timeout,
            },
        }
    }
}
/// 受付段の結果（docs/19 §10・§11-B）。
///
/// 辺ごとの受付量だけでなく、観測（`throttled` / `in_flight` / 共有資源）も一緒に返す
/// ——捨てると「なぜ弾かれたか」を画面が言えない。
pub(super) struct Admissions {
    /// 辺 `(from, to)` ごとの受付量（rps）。この先が既存の容量判定へ進む
    pub(super) per_edge: BTreeMap<(NodeId, NodeId), f64>,
    /// ノードごとの受付の内訳。`NodeId` 昇順（決定性）
    pub(super) per_node: BTreeMap<NodeId, Admission>,
    /// リージョンごとの共有資源
    pub(super) regions: Vec<RegionConcurrency>,
}

/// ②合算・③受付・④配り戻し（docs/19 §10）。
///
/// `arrivals` は ①収集 が集めた辺 `(from, to)` ごとの到着（rps）。辺で持つのは、同じ Lambda へ
/// 同期（LB）と非同期（Queue）の両方から来たとき、どちらへ戻したかを取り違えないため。
///
/// 戻り値は辺ごとの受付量（rps）。`throttled` されたぶんは渡さない——同じ到着を二重に
/// 落とさない（docs/19 §9）。`in_flight`（同時実行数）はその tick の観測値で、持ち越さない
/// （docs/19 §3・§5 の v1 の割り切り）。
///
/// アカウント枠はミッションがリージョンごとに持つ（docs/19 §9）。未指定なら実物の既定 1000。
pub(super) fn admit_serverless(
    mission: &Mission,
    infos: &[NodeInfo],
    arrivals: &[((NodeId, NodeId), f64)],
) -> Admissions {
    // --- ② 合算 ---
    // 辺 `(from, to)` の昇順へ正規化してから畳む。比例配分は列挙順に依らないが、
    // 浮動小数の加算順序は残る——盤面の並びを変えただけで結果が動くのを防ぐ（docs/19 §3・§10）
    let mut edges: Vec<((NodeId, NodeId), f64)> = arrivals.to_vec();
    edges.sort_by_key(|e| e.0);
    let mut per_node: BTreeMap<NodeId, f64> = BTreeMap::new();
    for ((_, to), rps) in &edges {
        *per_node.entry(*to).or_insert(0.0) += rps;
    }

    // --- ③ 受付 ---
    // 枠はリージョンごとのアカウント共有資源（docs/19 §2）なので、リージョンごとに1回だけ
    // `admit` を呼ぶ。リージョンの解決は `resolve_nodes` に従う（`game_app` の判定を写さない）。
    //
    // - 到着が無い Serverless も全部入れる——居ないと、呼ばれていない関数の予約が枠を返してしまう。
    // - 実行時間が正なことはカタログ検証が保証する（`catalog.rs` の Serverless 規則）。
    //   ここで拾って素通りさせる分岐は置かない（契約違反を握り潰す）。
    // - 枠を食うのは Serverless だけ。他の Role の予約は見ない（EC2 や RDS は枠から取らない）
    let mut by_region: BTreeMap<Option<&str>, Vec<Arrival>> = BTreeMap::new();
    for i in infos.iter().filter(|i| i.role == Role::Serverless) {
        by_region
            .entry(i.region.as_deref())
            .or_default()
            .push(Arrival {
                id: i.id,
                arrivals_rps: per_node.get(&i.id).copied().unwrap_or(0.0),
                // 枠を握る時間（docs/22 §4.1）——`Timeout` で頭打ち。判定用の時間は入れない
                duration_sec: LambdaTimes::of(i).occupied,
                limit: i.concurrency,
                provisioned: i.provisioned,
            });
    }
    let mut admitted_node: BTreeMap<NodeId, Admission> = BTreeMap::new();
    let mut regions: Vec<RegionConcurrency> = Vec::new();
    for (region, region_arrivals) in by_region {
        // 予約合計が枠を超えた構成は実物でも作れない（docs/19 §2）。`min` で黙って収めると
        // 作れない構成で「動いた」ことになる。判断は `reservation_problems` と同じ関数で、
        // 盤面の側が先に止める——ここへ来るのは、その検査を通さずに tick を回したときだけ
        if let Err(e) = concurrency::validate_reservations(
            region_arrivals.iter().map(|a| a.limit),
            mission.account_concurrency(region),
        )
        .and_then(|()| {
            // Provisioned も丸めずに止める（docs/21 受入8・9）
            concurrency::validate_provisioned(
                region_arrivals.iter().map(|a| (a.id, a.allocation())),
                mission.account_concurrency(region),
            )
        }) {
            panic!(
                "構成エラー（リージョン {}）: {e}——`Simulation::reservation_problems` で先に止めること",
                region.unwrap_or("未指定")
            );
        }
        // 入力の契約（実行時間が正・到着が有限で非負・`NodeId` が一意）はカタログ検証と
        // グラフの不変条件で満たしてある。ここが失敗するのはシムの不変条件が壊れたときなので、
        // 続行せずに原因を出して止める
        let account = mission.account_concurrency(region);
        let result = concurrency::admit(&region_arrivals, account)
            .unwrap_or_else(|e| panic!("並行実行の受付に壊れた入力を渡した: {e}"));
        // 共有資源の観測（docs/19 §11-B）。分母は `unreserved_pool` であってアカウント枠ではない
        // ——枠を分母にすると、他の関数が予約したぶんまで未予約側が使えるように読める。
        // どちらも `concurrency` の関数から引く（定義を2か所に分けない）
        let limits: Vec<ConcurrencyLimit> = region_arrivals.iter().map(|a| a.limit).collect();
        let allocations: Vec<concurrency::Allocation> =
            region_arrivals.iter().map(|a| a.allocation()).collect();
        let unreserved_used: f64 = result
            .iter()
            .zip(&region_arrivals)
            .filter(|(_, a)| a.limit == ConcurrencyLimit::Unreserved)
            .map(|(r, _)| r.in_flight)
            .sum();
        regions.push(RegionConcurrency {
            region: region.map(|r| r.to_owned()),
            account,
            reserved_total: concurrency::reserved_total(limits.iter().copied()),
            // 算入式は `unreserved_pool` の1か所（docs/21 §2.4）。Provisioned も枠を食う
            unreserved_pool: concurrency::unreserved_pool(allocations.iter().copied(), account),
            provisioned_total: region_arrivals
                .iter()
                .map(|a| u64::from(a.provisioned.unwrap_or(0)))
                .sum(),
            allocated_total: concurrency::allocated_total(allocations),
            unreserved_used,
            nodes: region_arrivals.iter().map(|a| a.id).collect(),
        });
        for a in result {
            admitted_node.insert(a.id, a);
        }
    }

    // --- ④ 配り戻し ---
    // 到着量に比例して各辺へ戻す（docs/19 §10・2026-08-03 利用者決定）。
    // 段順で「LB 優先」にすると、段を並べ替えただけで結果が変わる。
    //
    // `admitted * (rps / total)` の括弧は意図的——辺が1本なら `rps / total` が厳密に 1.0 になり、
    // 受付量がそのまま戻る（丸めを入れない）
    let per_edge = edges
        .iter()
        .map(|((from, to), rps)| {
            let total = per_node.get(to).copied().unwrap_or(0.0);
            // 辺の宛先は必ず Serverless（収集がそう絞っている）で、全部上の受付へ入れてある。
            // 破れていたら止める——受付を通っていない到着を通すと、上限が効かない経路が増える
            let admitted = admitted_node
                .get(to)
                .unwrap_or_else(|| panic!("受付を通っていないノード{}へ到着を集めた", to.0))
                .admitted_rps;
            let share = if total > 0.0 {
                admitted * (rps / total)
            } else {
                0.0
            };
            ((*from, *to), share)
        })
        .collect();
    Admissions {
        per_edge,
        per_node: admitted_node,
        regions,
    }
}

/// 溢れたぶんに乗る追加レイテンシ（ms・docs/21 §2.2）。
///
/// 到着のうちオンデマンドへ回った割合ぶんだけ、variant の `cold_start_ms` を乗せる。
/// `duration_sec` は触らない——スロット需要を太らせないため。
/// Provisioned を設定していない関数は全部オンデマンドなので、`cold_start_ms` が 0 でない限り
/// 常に乗る（実物どおり）。
pub(super) fn cold_start_penalty(info: &NodeInfo, admitted: &Admissions, arrived: f64) -> f64 {
    if info.cold_start_ms == 0.0 || arrived <= 0.0 {
        return 0.0;
    }
    let Some(a) = admitted.per_node.get(&info.id) else {
        return 0.0;
    };
    if a.admitted_rps <= 0.0 {
        return 0.0;
    }
    // 加重平均——全部が溢れていれば満額、半分なら半分
    info.cold_start_ms * (a.on_demand_spillover_rps / a.admitted_rps).clamp(0.0, 1.0)
}

/// ④配り戻しの結果を読む（docs/19 §10）。
///
/// `from` からの辺が1本も収集されていなければ `None`——その段の受付を通っていない
/// （＝Serverless でない）。呼び側は候補量をそのまま使う。
pub(super) fn admitted_on(
    admitted: &BTreeMap<(NodeId, NodeId), f64>,
    from: impl IntoIterator<Item = NodeId>,
    to: NodeId,
) -> Option<f64> {
    let mut sum: Option<f64> = None;
    for f in from {
        if let Some(v) = admitted.get(&(f, to)) {
            sum = Some(sum.unwrap_or(0.0) + v);
        }
    }
    sum
}

/// タイムアウトして失敗したぶん（rps・docs/22 §4.1）。
///
/// ウォームとオンデマンドで判定が変わる——コールドスタートは判定にだけ効くので、
/// docs/21 で分けた溢れの割合をそのまま使う。
pub(super) fn timed_out_of(info: &NodeInfo, admitted: &Admissions, executed: f64) -> f64 {
    let times = LambdaTimes::of(info);
    if !times.timed_out_warm && !times.timed_out_cold {
        return 0.0;
    }
    // 溢れの割合（＝コールドスタートを踏む割合）。観測が無ければ全部ウォーム扱い
    let cold_fraction = admitted
        .per_node
        .get(&info.id)
        .filter(|a| a.admitted_rps > 0.0)
        .map(|a| (a.on_demand_spillover_rps / a.admitted_rps).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let cold = if times.timed_out_cold {
        cold_fraction
    } else {
        0.0
    };
    let warm = if times.timed_out_warm {
        1.0 - cold_fraction
    } else {
        0.0
    };
    executed * (cold + warm)
}
