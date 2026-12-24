//! 同時実行の需要と並行実行の枠（docs/19）。
//!
//! Lambda の並行実行は「毎秒いくら流せるか」ではなく「同時に何件走っているか」の上限で、
//! アカウント枠（リージョンごと・既定1000）を関数が分け合う。ここは到着（rps）と実行時間（秒）
//! から同時実行の需要（スロット）を出し、枠へ収まるぶんだけ受け付ける純関数。
//!
//! # 単位を混ぜない: スロットは個数、到着は rps
//!
//! ```text
//! 要求スロット   = arrivals_rps × duration_sec      ← リトルの法則そのもの
//! 配分           = 予約枠／未予約プールへ、要求スロット比で配る
//! admitted_rps   = 配分スロット / duration_sec
//! in_flight      = 配分スロット
//! ```
//!
//! tick 幅（`dt`）は入らない。`arrivals_rps × dt` を同時実行数として枠と比べると、
//! `dt > duration` の関数では枠が `dt / duration` 倍きつくなる（tick 60秒・実行 45ms なら
//! 既定枠1000でも 16.7rps で頭打ち）。上限は `枠 ÷ 実行時間`（45ms なら約22,000rps・
//! 5秒なら200rps）で、これが実物に沿う。
//!
//! # v1 の割り切り: `in_flight` は平均同時実行数であって個別追跡ではない
//!
//! 1 tick（=1分）に対して Lambda の実行は十分短い、という前提を置く。`in_flight` はその tick の
//! 同時実行需要の観測値で、tick をまたいで持ち越さない。「前 tick の残り + 今 tick の受付」を
//! 積むと、毎 tick 同じ同時実行数を足して際限なく膨らむ。分単位の実行を扱うには、
//! リクエストの残り時間を持つ別のモデルが要る（v1 の範囲外）。
//!
//! # 列挙順に依らない
//!
//! 未予約プールは需要に比例して配る——先着にすると盤面の並びで結果が変わる。
//! 浮動小数の加算順序が残るので、`NodeId` 昇順に正規化してから畳む。

use crate::NodeId;

/// アカウントの並行実行枠の実物の既定値（リージョンごと）。
///
/// 実行時間 45ms の関数なら `1000 / 0.045 ≒ 22,000rps` まで通るので、通常の盤面では上限に
/// 当たらない——教材ミッションだけ小さい値で上書きする（docs/19 §9）。
pub const DEFAULT_ACCOUNT_CONCURRENCY: u32 = 1000;

/// 並行実行の上限。未予約は個別上限を持たない（docs/19 §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConcurrencyLimit {
    /// 未予約。未予約プールを共有する
    Unreserved,
    /// 予約済み。その関数専用の上限（`0` は全呼び出しを拒否）
    Reserved(u32),
}

/// 1関数が枠から取り置くもの（docs/21 §2.4）。
///
/// `reserved` と `provisioned` を足さない——実物の `ClaimedAccountConcurrency` は
///
/// ```text
/// allocated = Σ reserved（全関数）
///           + Σ provisioned（予約を持たない関数だけ）
/// ```
///
/// で、予約を持つ関数の provisioned は既に `reserved` の中に含まれている
/// （契約1で `provisioned ≤ reserved`）。単純合算すると二重に引く。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub limit: ConcurrencyLimit,
    /// 常時ウォームな実行環境の数（docs/21 §2.1）。
    ///
    /// `None` は「設定が無い」。`Some(0)` は設定として不正——実物の最小は1で、0 を通すと
    /// 「設定済みだが効果も課金も0」が黙って成立する。`u32` の 0 で兼ねると2つを区別できない
    pub provisioned: Option<u32>,
}

impl Allocation {
    /// 予約だけ（Provisioned なし）。既存の呼び側のための近道。
    pub fn reserved_only(limit: ConcurrencyLimit) -> Self {
        Self {
            limit,
            provisioned: None,
        }
    }

    /// この関数がアカウント枠から取り置く数（docs/21 §2.4 の算入式）。
    /// 予約があるときは `reserved` だけ——`provisioned` を足さない。
    fn claimed(self) -> u64 {
        match self.limit {
            ConcurrencyLimit::Reserved(n) => u64::from(n),
            ConcurrencyLimit::Unreserved => u64::from(self.provisioned.unwrap_or(0)),
        }
    }
}

/// 1関数ぶんの入力。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrival {
    pub id: NodeId,
    /// 上流から来た需要（rps）
    pub arrivals_rps: f64,
    /// 1リクエストの処理時間（秒）。正の有限値だけ（`admit` が検査する）。
    /// v1 は `base_latency_ms`（`Timeout` で頭打ち）だけ——下流の待ちを含めると
    /// 固定点問題が戻る（docs/19 §9）
    pub duration_sec: f64,
    pub limit: ConcurrencyLimit,
    /// 常時ウォームな実行環境の数（docs/21）。`None` = 設定なし。
    ///
    /// 受付の判定そのものは変えない（§2.1）——受け付けたぶんのうちどれがウォームかを分けるだけ。
    /// 枠への算入は [`Allocation`] が持つ
    pub provisioned: Option<u32>,
}

impl Arrival {
    /// この関数が枠から取り置くもの（docs/21 §2.4）。
    pub fn allocation(&self) -> Allocation {
        Allocation {
            limit: self.limit,
            provisioned: self.provisioned,
        }
    }
}

/// 1関数ぶんの結果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Admission {
    pub id: NodeId,
    /// 受け付けた（rps）。この先だけが既存の容量判定へ進む——同じ到着分を二重に落とさない（docs/19 §9）
    pub admitted_rps: f64,
    /// 上限で弾いた（rps）。`dropped` と別に持つ（原因が違う）
    pub throttled_rps: f64,
    /// この tick の同時実行数（個）＝受け付けたぶんが占めるスロット。
    /// 観測値であって持ち越す状態ではない。`in_flight = admitted_rps × duration_sec` は定義から常に成り立つ
    pub in_flight: f64,
    /// ウォームな環境で処理されたぶん（個）＝ `min(in_flight, provisioned)`。
    /// コールドスタートが乗らないぶん（docs/21 §2.1）
    pub warm: f64,
    /// Provisioned から溢れてオンデマンドへ回ったぶん（rps・docs/21 §2.2）。
    ///
    /// `cold_start_rps` とは呼ばない——状態を持たず「毎 tick の溢れをすべてコールドスタート」と
    /// する近似なので、実測のコールドスタート回数ではない。画面の文言も
    /// 「追加レイテンシが発生しうる到着」にする
    pub on_demand_spillover_rps: f64,
}

/// 構成として成り立たない理由。
#[derive(Debug, Clone, PartialEq)]
pub enum ConcurrencyError {
    /// 予約済みの合計がアカウント枠を超えている。実物でも作れない構成なので動かさない（docs/19 §2）
    ReservedExceedsAccount { reserved: u64, account: u32 },
    /// 処理時間が正の有限値でない。0 秒だと占めるスロットが `rps × 0 = 0` になり、
    /// いくら流しても枠を食わない
    InvalidDuration { id: NodeId, value: f64 },
    /// 到着が有限かつ 0 以上でない。`NaN` を1つ通すと全部の配分が `NaN` になり、
    /// 負を通すと保存則が破れる（`-1 = 0 + 0`）
    InvalidArrival { id: NodeId, value: f64 },
    /// 同じ `NodeId` が2つある。どちらの需要を使うか決まらない
    DuplicateNode { id: NodeId },
    /// Provisioned が 0。
    ///
    /// 実物の最小値は 1（`put-provisioned-concurrency-config` の
    /// `--provisioned-concurrent-executions` は 1 以上）。0 を通すと「設定済みだが効果も課金も0」が
    /// 黙って成立する。`Reserved` の 0（「この関数を一切実行させない」有効な設定・docs/20 §1.6）とは別物
    ProvisionedMustBePositive { id: NodeId },
    /// Provisioned が Reserved を超えている（docs/21 §2.4 の契約1）。
    ///
    /// 実物が設定を拒む（「the provisioned concurrency cannot exceed the reserved
    /// concurrency」）ので、丸めずに構成エラーにする
    ProvisionedExceedsReserved {
        id: NodeId,
        provisioned: u32,
        reserved: u32,
    },
    /// Provisioned の合計が未予約枠の余地を超えている（docs/21 §2.4 の契約3）。
    ///
    /// 実物: 「You can configure up to the Unreserved account concurrency in your account,
    /// minus 100」。1件ずつではなくリージョン全体の合計で見る——各件が上限以下でも合計で超えうる
    ProvisionedExceedsUnreserved {
        /// 予約を持たない関数の Provisioned の合計
        provisioned: u64,
        /// 使える上限 = `account - Σreserved - 100`
        allowed: u64,
        account: u32,
    },
}

impl std::fmt::Display for ConcurrencyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConcurrencyError::ReservedExceedsAccount { reserved, account } => write!(
                f,
                "予約した同時実行数の合計（{reserved}）が、この地域の同時実行数の上限（{account}）を超えています"
            ),
            ConcurrencyError::InvalidDuration { id, value } => write!(
                f,
                "建物{}番の処理時間が正の有限値でありません: {value}",
                id.0
            ),
            ConcurrencyError::InvalidArrival { id, value } => write!(
                f,
                "建物{}番の到着が有限かつ0以上でありません: {value}",
                id.0
            ),
            ConcurrencyError::DuplicateNode { id } => {
                write!(f, "建物{}番が2つあります", id.0)
            }
            ConcurrencyError::ProvisionedMustBePositive { id } => write!(
                f,
                "建物{}番のプロビジョニング済み同時実行数が0です（実物の最小は1。設定を消すか1以上にしてください）",
                id.0
            ),
            ConcurrencyError::ProvisionedExceedsReserved {
                id,
                provisioned,
                reserved,
            } => write!(
                f,
                "建物{}番のプロビジョニング済み同時実行数（{provisioned}）が予約（{reserved}）を超えています",
                id.0
            ),
            ConcurrencyError::ProvisionedExceedsUnreserved {
                provisioned,
                allowed,
                account,
            } => write!(
                f,
                "プロビジョニング済み同時実行数の合計（{provisioned}）が上限（{allowed}）を超えています\
                 （この地域の上限 {account} のうち、予約の無い関数のために {PROVISIONED_HEADROOM} を残します）"
            ),
        }
    }
}

impl std::error::Error for ConcurrencyError {}

/// Provisioned の構成が実物で作れるか（docs/21 §2.4・受入8/9）。
///
/// - リージョン全体の合計で見る（受入9）——1件ずつ比べると、未予約枠900で予約なしの2関数に
///   600ずつ設定した構成が「各600 ≤ 900」で通ってしまう（合計1200で不正）。
/// - 予約を持つ関数の Provisioned は合計に加えない——既に `Σreserved` で算入済み。
/// - 止めるのはここだけ（docs/21 受入10・11）——Qualifier が複数／`$LATEST` 宛ては構成として
///   不正ではないので、射影側が `Unresolved` として報告する。
pub fn validate_provisioned(
    allocations: impl IntoIterator<Item = (NodeId, Allocation)>,
    account: u32,
) -> Result<(), ConcurrencyError> {
    let list: Vec<(NodeId, Allocation)> = allocations.into_iter().collect();
    // 契約0: 0 は設定として不正（実物の最小は1）。設定が無いことは `None` で表す
    for (id, a) in &list {
        if a.provisioned == Some(0) {
            return Err(ConcurrencyError::ProvisionedMustBePositive { id: *id });
        }
    }
    // 契約1: `provisioned ≤ reserved`（両方あるとき）
    for (id, a) in &list {
        if let ConcurrencyLimit::Reserved(reserved) = a.limit
            && let Some(provisioned) = a.provisioned
            && provisioned > reserved
        {
            return Err(ConcurrencyError::ProvisionedExceedsReserved {
                id: *id,
                provisioned,
                reserved,
            });
        }
    }
    // 契約3: 合計が「アカウント枠 − Σreserved − 100」以下
    let reserved: u64 = reserved_total(list.iter().map(|(_, a)| a.limit));
    let provisioned: u64 = list
        .iter()
        .filter(|(_, a)| a.limit == ConcurrencyLimit::Unreserved)
        .map(|(_, a)| u64::from(a.provisioned.unwrap_or(0)))
        .sum();
    let allowed = u64::from(account)
        .saturating_sub(reserved)
        .saturating_sub(u64::from(PROVISIONED_HEADROOM));
    if provisioned > allowed {
        return Err(ConcurrencyError::ProvisionedExceedsUnreserved {
            provisioned,
            allowed,
            account,
        });
    }
    Ok(())
}

/// 予約の合計がアカウント枠に収まるか（ロード時・編集時に通す）。
pub fn validate_reservations(
    limits: impl IntoIterator<Item = ConcurrencyLimit>,
    account: u32,
) -> Result<(), ConcurrencyError> {
    let reserved = reserved_total(limits);
    if reserved > u64::from(account) {
        return Err(ConcurrencyError::ReservedExceedsAccount { reserved, account });
    }
    Ok(())
}

/// 予約済みの合計。`u64` で足す——`u32` だと関数が多いとき溢れる。
/// 画面が予約済みの合計を出すので公開している（引き算で復元させると定義が2か所に分かれる・docs/19 §11-B）。
pub fn reserved_total(limits: impl IntoIterator<Item = ConcurrencyLimit>) -> u64 {
    limits
        .into_iter()
        .filter_map(|l| match l {
            ConcurrencyLimit::Reserved(n) => Some(u64::from(n)),
            ConcurrencyLimit::Unreserved => None,
        })
        .sum()
}

/// 未予約プール（個）＝アカウント枠 − [`allocated_total`]（予約と、予約なしの Provisioned）。
///
/// 負にしない——予約が枠を超えた構成でも 0 を返す（この関数を直に使う呼び側へ負の枠を漏らさない）。
pub fn unreserved_pool(allocations: impl IntoIterator<Item = Allocation>, account: u32) -> f64 {
    (f64::from(account) - allocated_total(allocations) as f64).max(0.0)
}

/// アカウント枠から取り置かれている合計（docs/21 §2.4 の `ClaimedAccountConcurrency`）。
///
/// 算入式はここ1か所——[`unreserved_pool`] も画面もここを通る。
/// 2か所に書くと、片方だけ `reserved + provisioned` と足して二重に引く。
pub fn allocated_total(allocations: impl IntoIterator<Item = Allocation>) -> u64 {
    allocations.into_iter().map(Allocation::claimed).sum()
}

/// 未予約の関数に残しておく最小の枠（docs/21 §2.4 の契約3）。
///
/// 実物: 「You can configure up to the Unreserved account concurrency in your account,
/// minus 100」
pub const PROVISIONED_HEADROOM: u32 = 100;

/// 同時実行の需要を枠へ収める（純関数・docs/19 §3）。
///
/// tick 幅も前 tick の状態も引数に取らない——同じ到着と実行時間ならいつ呼んでも同じ答え
/// （単位を混ぜる余地を型から消してある）。結果は `NodeId` 昇順で返る（docs/19 §6）。
pub fn admit(arrivals: &[Arrival], account: u32) -> Result<Vec<Admission>, ConcurrencyError> {
    // `NodeId` 昇順に正規化してから畳む。列挙順で浮動小数の加算順序が変わると、結果まで変わる
    let mut sorted: Vec<&Arrival> = arrivals.iter().collect();
    sorted.sort_by_key(|a| a.id);
    // 先に全部検査する。途中で気付くと、半分だけ進んだ状態を返すことになる
    check_inputs(&sorted)?;

    // ① 要求をスロット（同時実行数）へ直す。リトルの法則そのもので、
    //    ここが単位変換の唯一の場所——`duration_sec > 0` は検査済み
    let wanted: Vec<f64> = sorted
        .iter()
        .map(|a| a.arrivals_rps * a.duration_sec)
        .collect();

    // ② 未予約プールと、そこへの要求の合計（算入式は `unreserved_pool` の1か所・docs/21 §2.4）
    let pool = unreserved_pool(sorted.iter().map(|a| a.allocation()), account);
    let wanted_unreserved: f64 = sorted
        .iter()
        .zip(&wanted)
        .filter(|(a, _)| a.limit == ConcurrencyLimit::Unreserved)
        .map(|(_, w)| *w)
        .sum();

    // ③ 配る。1パスで過不足が出ない（docs/19 §3）——
    //    `枠 < 要求合計` なら全員が比例配分で切られて合計はちょうど枠、
    //    `枠 ≥ 要求合計` なら `min` が効いて全要求が通る
    Ok(sorted
        .iter()
        .zip(&wanted)
        .map(|(a, want)| {
            let slots = match a.limit {
                ConcurrencyLimit::Reserved(n) => want.min(f64::from(n)),
                ConcurrencyLimit::Unreserved => {
                    // 需要に比例。`min` を付けるので、要求より多くは配らない
                    if wanted_unreserved > 0.0 {
                        want.min(pool * (want / wanted_unreserved))
                    } else {
                        0.0
                    }
                }
            };
            // スロット → rps。`duration_sec > 0` は検査済みなので0除算にならない
            let admitted_rps = slots / a.duration_sec;
            // 配るスロットは要求を超えないので、割り戻した受付が到着を超えることはない。
            // `max(0.0)` で丸めると不変条件が壊れたとき黙って 0 に見える——クランプではなく検査にする
            debug_assert!(
                admitted_rps <= a.arrivals_rps + 1e-9,
                "受付({admitted_rps})が到着({})を超えている",
                a.arrivals_rps
            );
            // どれがウォームかを分けるだけ（docs/21 §2.1）——受付の判定は上で終わっている
            let warm = slots.min(f64::from(a.provisioned.unwrap_or(0)));
            Admission {
                id: a.id,
                admitted_rps,
                // 保存則——弾いたぶんは到着から受付を引いたもの
                throttled_rps: a.arrivals_rps - admitted_rps,
                in_flight: slots,
                warm,
                // 溢れたスロットを rps へ戻す。`duration` は太らせない（docs/21 §2.2）
                on_demand_spillover_rps: (slots - warm) / a.duration_sec,
            }
        })
        .collect())
}

/// 入力の契約を確かめる（先に全部）。`0` 秒の実行や重複した `NodeId` は黙って別の意味になる。
fn check_inputs(sorted: &[&Arrival]) -> Result<(), ConcurrencyError> {
    let mut previous: Option<NodeId> = None;
    for a in sorted {
        // 昇順に並べてあるので、隣どうしを見れば重複が分かる
        if previous == Some(a.id) {
            return Err(ConcurrencyError::DuplicateNode { id: a.id });
        }
        previous = Some(a.id);
        // 0 も ∞ も弾く——0 は「いくら流しても枠を食わない関数」を作り、∞ は `0 × ∞` から `NaN` を作る
        if !(a.duration_sec.is_finite() && a.duration_sec > 0.0) {
            return Err(ConcurrencyError::InvalidDuration {
                id: a.id,
                value: a.duration_sec,
            });
        }
        // 符号も見る——負を通すと `arrivals = admitted + throttled` が `-1 = 0 + 0` になる
        if !(a.arrivals_rps.is_finite() && a.arrivals_rps >= 0.0) {
            return Err(ConcurrencyError::InvalidArrival {
                id: a.id,
                value: a.arrivals_rps,
            });
        }
    }
    Ok(())
}
