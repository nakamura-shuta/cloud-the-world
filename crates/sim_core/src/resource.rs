//! リソースモデル: 容量（AWS の事実）と消費（アプリ固有）を型で分ける。docs/16。
//!
//! 解いている問題は1つ——`capacity_rps: 100` は AWS の事実ではない。
//! rps は「容量 ÷ 1リクエストあたりの消費」の導出値で、容量は AWS が決め、消費はアプリが決める。
//! 次元の違うものを同じ型に入れると「出典付きの顔をした架空の数字」ができるので、型で分ける:
//!
//! - `CapacityProfile` 系（`AxisCapacityModel` 等）… AWS の事実。`source_ref`/`fidelity` を持つ
//! - [`WorkloadProfile`] … アプリ固有。`source_ref` を書こうとしても型に無い
//! - [`DerivedThroughput`] … 上2つからの導出値。[`ThroughputAxis`] しか指せない
//!
//! # メモリを型で導出から外している（docs/16 §3.2）
//!
//! CPU・IO・ネットは「毎秒いくら」の流量だが、メモリは同時に処理中のリクエスト数で決まる在庫で、
//! 容量計算にレイテンシが入る（リトルの法則）。式の形が違うものを `min` に混ぜると嘘になる。
//! そこで [`ThroughputAxis`] にメモリを入れず、[`MemoryCapacity`] を別枠にしてある。
//!
//! # docs/16 S1 の境界
//!
//! 器と検証だけ。実単位・出典・性能計算は docs/16 の S3 で入れる。既存 variant はすべて
//! [`LegacyRps`] に載っており、実モデルへ移したら `LegacyRps` は型ごと消す（docs/16 §3.5）。
//! 型を残すと、後から追加したサービスが再び `LegacyRps` に落ちても気付けない。

use serde::{Deserialize, Serialize};

use crate::catalog::{Fidelity, Role, is_finite_non_negative, is_finite_positive};

/// rps を決める軸。docs/16 §3.2 の決定によりメモリを含まない。
///
/// [`DerivedThroughput`] はこの型でしか軸を指せないので、「メモリが律速だった」という結果は表現できない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThroughputAxis {
    Cpu,
    DiskIo,
    Net,
}

impl ThroughputAxis {
    /// 反復順の正（表示・ボトルネック判定の並びを固定して決定性を保つ）。
    /// メモリは無い——ここに足してはいけない（足すなら docs/16 §3.2 の決定から覆す）。
    pub const ALL: [ThroughputAxis; 3] = [
        ThroughputAxis::Cpu,
        ThroughputAxis::DiskIo,
        ThroughputAxis::Net,
    ];

    /// この軸で意味を持つ単位。MiB を cpu に書けないようにするのが目的。
    /// 単位を型に持たせただけでは「cpu に MiB」を止められないので、対応表を持つ。
    pub fn accepts(self, unit: CapacityUnit) -> bool {
        matches!(
            (self, unit),
            (ThroughputAxis::Cpu, CapacityUnit::VCpuMillisPerSec)
                | (
                    ThroughputAxis::DiskIo,
                    CapacityUnit::Iops | CapacityUnit::BytesPerSec
                )
                | (ThroughputAxis::Net, CapacityUnit::BytesPerSec)
        )
    }
}

/// 容量の単位。値と単位を型で結ぶ（`vCPU-ms/s` と `MiB` を取り違えられないように）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CapacityUnit {
    /// CPU: 1秒あたりに使える vCPU ミリ秒
    VCpuMillisPerSec,
    /// ストレージIO: 1秒あたりのIO操作数
    Iops,
    /// 帯域・転送量: 1秒あたりのバイト数
    BytesPerSec,
    /// メモリ在庫（流量ではない）
    Mebibytes,
    RequestsPerSec,
    MessagesPerSec,
    /// 期間（SQS の保持期間など）。流量ではないので `ThroughputAxis` は受け付けない
    Minutes,
}

impl CapacityUnit {
    /// 表示用の短い単位。表示専用で計算には使わない（`PricingComponent.unit_label` と同じ扱い）。
    pub fn label(self) -> &'static str {
        match self {
            CapacityUnit::VCpuMillisPerSec => "vCPU-ms/s",
            CapacityUnit::Iops => "IOPS",
            CapacityUnit::BytesPerSec => "B/s",
            CapacityUnit::Mebibytes => "MiB",
            CapacityUnit::RequestsPerSec => "req/s",
            CapacityUnit::MessagesPerSec => "msg/s",
            CapacityUnit::Minutes => "min",
        }
    }
}

/// AWS の事実としての容量値1つ。出典と忠実度が必須。
///
/// `source_ref` は `PricingComponent` と同じ安定 ID の考え方（URL を直接入れない）。
/// 形式の厳密な検査は、実際の出典エントリを書く docs/16 S3 で入れる（いまは非空のみ）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapacityFact {
    pub value: f64,
    pub unit: CapacityUnit,
    /// 出典エントリの安定 ID。空は不可——出典の無い容量は「AWS の事実」ではない
    pub source_ref: String,
    #[serde(default)]
    pub fidelity: Fidelity,
    /// 近似の理由・実物との差（`Approximate` では必須。`PricingComponent` と同じ規則）
    #[serde(default)]
    pub note: String,
}

/// 軸の有無を明示的に宣言する。`Option` にしない理由は docs/16 §3.4——
/// `None` だと「書き忘れ」と「そもそも概念が無い」が同じ値になる。
/// `Absent { reason }` を必須にすれば書き忘れはロード時に落ち、
/// 理由はそのままUIの「該当なし」表示に使える。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CapacityAxis {
    Present(CapacityFact),
    /// 例: 「このサービスにCPUの概念はありません（LCUで決まります）」
    Absent {
        reason: String,
    },
}

impl CapacityAxis {
    pub fn fact(&self) -> Option<&CapacityFact> {
        match self {
            CapacityAxis::Present(f) => Some(f),
            CapacityAxis::Absent { .. } => None,
        }
    }

    /// UIの「該当なし」に出す理由。
    pub fn absent_reason(&self) -> Option<&str> {
        match self {
            CapacityAxis::Absent { reason } => Some(reason),
            CapacityAxis::Present(_) => None,
        }
    }
}

/// メモリ容量。[`ThroughputAxis`] とは別の型（docs/16 §3.2）。
/// 容量として保持も表示もするが、`DerivedThroughput` へ渡せない。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryCapacity {
    pub capacity: CapacityAxis,
}

/// 1リクエストあたりの消費。アプリ次第の値なので、AWS の出典という概念が無い。
///
/// `source_ref` も `fidelity` もフィールドとして存在しない——「消費に出典を付ける」が型として
/// 書けないことが、この分離の目的。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WorkloadProfile {
    pub cpu: f64,
    pub disk_io: f64,
    pub net: f64,
    /// 在庫側。rps の導出には使わない（[`WorkloadProfile::axis`] から引けない）
    pub memory_per_request: f64,
}

impl WorkloadProfile {
    /// 導出に使う軸の消費。メモリは引けない（引数の型に無い）。
    pub fn axis(&self, axis: ThroughputAxis) -> f64 {
        match axis {
            ThroughputAxis::Cpu => self.cpu,
            ThroughputAxis::DiskIo => self.disk_io,
            ThroughputAxis::Net => self.net,
        }
    }

    pub fn validate(&self, ctx: &str, problems: &mut Vec<String>) {
        for axis in ThroughputAxis::ALL {
            if !is_finite_non_negative(self.axis(axis)) {
                problems.push(format!(
                    "{ctx}: workload.{axis:?} は有限かつ非負（実際: {}）",
                    self.axis(axis)
                ));
            }
        }
        if !is_finite_non_negative(self.memory_per_request) {
            problems.push(format!(
                "{ctx}: workload.memory_per_request は有限かつ非負（実際: {}）",
                self.memory_per_request
            ));
        }
    }
}

/// 容量 ÷ 消費 の導出結果。
///
/// `binding_axis` が [`ThroughputAxis`] なので、メモリが律速という結果は型として作れない。
/// フィールドを private にしてあるのは、構築経路を [`DerivedThroughput::new`] 1本に閉じるため。
///
/// 計算そのものはまだ実装しない（性能計算は docs/16 S3）。ここで固定しているのは契約の方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DerivedThroughput {
    rps: f64,
    binding_axis: ThroughputAxis,
}

impl DerivedThroughput {
    /// 唯一の構築経路。[`ThroughputAxis`] しか受け取らない。
    pub fn new(rps: f64, binding_axis: ThroughputAxis) -> Self {
        Self { rps, binding_axis }
    }

    pub fn rps(&self) -> f64 {
        self.rps
    }

    /// どの軸で決まったか。「IO が先に尽きるので100rps」を出すための情報。
    pub fn binding_axis(&self) -> ThroughputAxis {
        self.binding_axis
    }
}

/// 軸別の容量（Compute / Database / Serverless）。docs/16 §3.1。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisCapacityModel {
    pub cpu: CapacityAxis,
    pub disk_io: CapacityAxis,
    pub net: CapacityAxis,
    /// 在庫。rps の導出には渡さない（[`AxisCapacityModel::axis`] から引けない）
    pub memory: MemoryCapacity,
}

impl AxisCapacityModel {
    /// 導出に使う軸の容量。メモリは引けない（引数の型に無い）。
    pub fn axis(&self, axis: ThroughputAxis) -> &CapacityAxis {
        match axis {
            ThroughputAxis::Cpu => &self.cpu,
            ThroughputAxis::DiskIo => &self.disk_io,
            ThroughputAxis::Net => &self.net,
        }
    }
}

/// 固定の性能上限を持たないサービス（AWS 側がスケールを管理する）。ALB がこれ。
///
/// LCU を容量にしてはいけない。LCU は課金量を正規化する単位であって性能天井ではない。
/// 容量として扱うと2つ壊れる:
///
/// 1. 課金モデル（`catalog-provenance.md` §3 の LCU 近似）と意味が重複する
/// 2. 実物に無い「1 LCUで詰まる」という上限を作ってしまう
///
/// 予約LCU（`MinimumLoadBalancerCapacity`）を実装したら、そこで初めて
/// 「予約した分は確保されている容量」として扱える（docs/16 §11.3）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceManagedScale {
    /// なぜ固定上限を持たないか。そのまま UI に出す（`Absent{reason}` と同じ役割）
    pub reason: String,
}

/// 移行用。hit 率を直接置いていた状態を表す（docs/16 §11.7）。
/// docs/16 S3 で TTL からの導出へ移したら、この型ごと削除する（`LegacyRps` と同じ扱い）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LegacyCacheHitRatio {
    /// キャッシュヒット率（0..1）
    pub hit_ratio: f64,
}

/// キャッシュの TTL 設定。hit 率を決める原因側（docs/15 cloudfront 節）。
///
/// 単位は秒。`MinTTL <= DefaultTTL <= MaxTTL` の順序制約があり、`validate` で検査する。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TtlPolicy {
    pub min_ttl_sec: f64,
    pub default_ttl_sec: f64,
    pub max_ttl_sec: f64,
}

/// hit 率をどこから得ているか。
///
/// 列挙にしてあるのが要点——「TTL から導出した hit 率」と「variant に直接書いた hit 率」が
/// 併存するとどちらが正か分からなくなるので、型として同時に持てない形にした。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum CacheHitSource {
    /// 移行用（docs/16 S3 で削除）
    Legacy(LegacyCacheHitRatio),
    /// TTL とキャッシュキーから導く（docs/16 S3 で有効化）
    DerivedFromTtl(TtlPolicy),
}

/// CloudFrontの容量。オリジンへ抜ける量が下流の入力になる。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheModel {
    /// hit率の出どころ。
    ///
    /// hit 率は容量ではなく振る舞いのパラメータなので `CapacityFact` にしていない
    /// （AWS が決める事実ではなく、TTL とキャッシュキーとコンテンツ次第で決まる結果）。
    /// そのため容量欄には出さない（docs/16 §8）。
    pub hit: CacheHitSource,
    pub edge_transfer: CapacityAxis,
}

/// SQSの上限。単位はメッセージ/秒であって「CPU」ではない。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueQuota {
    pub throughput: CapacityAxis,
    /// 保持期間。裸の `f64` にしない——AWS が決める事実なので出典と忠実度が要る（裸の数値だと
    /// 画面で実額と同じ顔をして出る）。キューには保持期間が必ずあるので `CapacityAxis` ではなく
    /// `CapacityFact` で足りる。
    pub retention: CapacityFact,
}

/// S3の容量。リクエスト種別ごとに上限が違う。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StorageRequestModel {
    pub get: CapacityAxis,
    pub put: CapacityAxis,
}

/// 移行用。実単位をまだ取得していない variant を表す（docs/16 §3.5）。
///
/// `capacity_rps` を [`CapacityFact`] へ写すと「100」が `vCPU-ms/s` なのか `Iops` なのか
/// 誰も言えない架空の単位値になる。だから単位を持たない形で明示的に別扱いする。
/// docs/16 S3 で全 variant が実モデルへ移ったら、この型ごと削除する。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LegacyRps {
    pub capacity_rps: f64,
}

/// Role 固有の性能モデル。無理に共通化しない（docs/16 §3.1）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PerfModel {
    /// 移行用（docs/16 S3 で削除）
    Legacy(LegacyRps),
    Axis(AxisCapacityModel),
    ServiceManaged(ServiceManagedScale),
    Cache(CacheModel),
    Queue(QueueQuota),
    Storage(StorageRequestModel),
}

impl PerfModel {
    /// エラーメッセージ・表示用の名前。
    pub fn kind(&self) -> &'static str {
        match self {
            PerfModel::Legacy(_) => "Legacy",
            PerfModel::Axis(_) => "Axis",
            PerfModel::ServiceManaged(_) => "ServiceManaged",
            PerfModel::Cache(_) => "Cache",
            PerfModel::Queue(_) => "Queue",
            PerfModel::Storage(_) => "Storage",
        }
    }

    /// 移行が済んでいないか。全 variant が `false` になったら [`LegacyRps`] を型ごと消す。
    pub fn is_legacy(&self) -> bool {
        matches!(self, PerfModel::Legacy(_))
    }

    /// この Role で使える性能モデルか。移行用 `Legacy` は全 Role で可（docs/16 §3.5）。
    ///
    /// Roleを増やしたときは `false` 側に落ちる——ロード時に落ちるので静かには壊れない。
    fn fits_role(&self, role: Role) -> bool {
        matches!(
            (self, role),
            (PerfModel::Legacy(_), _)
                | (
                    PerfModel::Axis(_),
                    Role::Compute | Role::Database | Role::Serverless
                )
                | (PerfModel::ServiceManaged(_), Role::LoadBalancer)
                | (PerfModel::Cache(_), Role::Cache)
                | (PerfModel::Queue(_), Role::Queue)
                | (PerfModel::Storage(_), Role::Storage)
        )
    }

    /// 整合性検査。ロード時に必ず通す（`Catalog::validate` から呼ぶ）。
    pub fn validate(&self, role: Role, ctx: &str, problems: &mut Vec<String>) {
        if !self.fits_role(role) {
            problems.push(format!(
                "{ctx}: 性能モデル {} は Role::{role:?} では使えない（docs/16 §3.1）",
                self.kind()
            ));
        }
        match self {
            PerfModel::Legacy(l) => {
                if !is_finite_positive(l.capacity_rps) {
                    problems.push(format!(
                        "{ctx}: LegacyRps.capacity_rps は有限かつ正（実際: {}）",
                        l.capacity_rps
                    ));
                }
            }
            PerfModel::Axis(m) => {
                for axis in ThroughputAxis::ALL {
                    check_capacity(
                        m.axis(axis),
                        &format!("{ctx}: {axis:?}"),
                        |u| axis.accepts(u),
                        problems,
                    );
                }
                check_capacity(
                    &m.memory.capacity,
                    &format!("{ctx}: memory"),
                    |u| u == CapacityUnit::Mebibytes,
                    problems,
                );
            }
            PerfModel::ServiceManaged(m) => {
                // 理由が空だと「上限が無い」のか「調べていない」のか区別が付かない
                if m.reason.trim().is_empty() {
                    problems.push(format!(
                        "{ctx}: ServiceManagedScale の reason は必須（空不可）"
                    ));
                }
            }
            PerfModel::Cache(m) => {
                match &m.hit {
                    CacheHitSource::Legacy(l) => {
                        if !(0.0..=1.0).contains(&l.hit_ratio) || !l.hit_ratio.is_finite() {
                            problems.push(format!(
                                "{ctx}: hit_ratio は0..1の有限値（実際: {}）",
                                l.hit_ratio
                            ));
                        }
                    }
                    CacheHitSource::DerivedFromTtl(t) => {
                        for (label, v) in [
                            ("min_ttl_sec", t.min_ttl_sec),
                            ("default_ttl_sec", t.default_ttl_sec),
                            ("max_ttl_sec", t.max_ttl_sec),
                        ] {
                            if !is_finite_non_negative(v) {
                                problems
                                    .push(format!("{ctx}: {label} は有限かつ非負（実際: {v}）"));
                            }
                        }
                        // 順序制約（docs/15 cloudfront 節）。逆転を通すと
                        // 「最大より長い既定TTL」のような実物に無い設定が作れてしまう
                        if !(t.min_ttl_sec <= t.default_ttl_sec
                            && t.default_ttl_sec <= t.max_ttl_sec)
                        {
                            problems.push(format!(
                                "{ctx}: TTLは min <= default <= max（実際: {} / {} / {}）",
                                t.min_ttl_sec, t.default_ttl_sec, t.max_ttl_sec
                            ));
                        }
                    }
                }
                check_capacity(
                    &m.edge_transfer,
                    &format!("{ctx}: edge_transfer"),
                    |u| u == CapacityUnit::BytesPerSec,
                    problems,
                );
            }
            PerfModel::Queue(m) => {
                check_capacity(
                    &m.throughput,
                    &format!("{ctx}: throughput"),
                    |u| u == CapacityUnit::MessagesPerSec,
                    problems,
                );
                check_fact(
                    &m.retention,
                    &format!("{ctx}: retention"),
                    |u| u == CapacityUnit::Minutes,
                    problems,
                );
            }
            PerfModel::Storage(m) => {
                for (label, cap) in [("get", &m.get), ("put", &m.put)] {
                    check_capacity(
                        cap,
                        &format!("{ctx}: {label}"),
                        |u| u == CapacityUnit::RequestsPerSec,
                        problems,
                    );
                }
            }
        }
    }
}

/// 「AWS の事実」1つ分の検査。値・単位・出典・近似の理由をまとめて見る。
///
/// `CapacityAxis` を経由しない値（`QueueQuota::retention` など）も必ずここを通す——
/// 通さない経路があると、そこだけ出典なしの数値が画面へ出る。
fn check_fact(
    f: &CapacityFact,
    ctx: &str,
    unit_ok: impl Fn(CapacityUnit) -> bool,
    problems: &mut Vec<String>,
) {
    if !is_finite_positive(f.value) {
        problems.push(format!("{ctx}: 値は有限かつ正（実際: {}）", f.value));
    }
    if !unit_ok(f.unit) {
        problems.push(format!("{ctx}: 単位 {:?} はここでは使えない", f.unit));
    }
    // 出典の無い容量は「AWS の事実」ではない。空を通すと実額と近似の区別が容量側で崩れる
    if f.source_ref.trim().is_empty() {
        problems.push(format!("{ctx}: source_ref は必須（空不可）"));
    }
    // 近似の理由を書かせるのは PricingComponent と同じ規則
    if f.fidelity == Fidelity::Approximate && f.note.trim().is_empty() {
        problems.push(format!("{ctx}: fidelity=Approximate では note が必須"));
    }
}

/// 容量1つ分の検査。単位の対応まで見るのが要点——
/// `CapacityUnit` を型に持たせただけでは「cpu に MiB」を止められない。
fn check_capacity(
    cap: &CapacityAxis,
    ctx: &str,
    unit_ok: impl Fn(CapacityUnit) -> bool,
    problems: &mut Vec<String>,
) {
    match cap {
        CapacityAxis::Present(f) => check_fact(f, ctx, unit_ok, problems),
        CapacityAxis::Absent { reason } => {
            // 理由はそのままUIの「該当なし」表示に出る。空だと
            // 「概念が無い」のか「書き忘れ」なのかが画面からも分からなくなる
            if reason.trim().is_empty() {
                problems.push(format!("{ctx}: Absent の reason は必須（空不可）"));
            }
        }
    }
}
