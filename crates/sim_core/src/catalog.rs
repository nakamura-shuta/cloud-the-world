use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::resource::{LegacyRps, PerfModel};

pub(crate) fn default_provider() -> String {
    "aws".into()
}

/// 有限かつ正か（容量・単価の基準量など、0や無限大・NaNでは計算が壊れる値の検査）。
pub(crate) fn is_finite_positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// 有限かつ非負か（料金・レイテンシなど0を許す値の検査）。
pub(crate) fn is_finite_non_negative(v: f64) -> bool {
    v.is_finite() && v >= 0.0
}

/// サービスがリージョンに属するか、全リージョンで機能するか（docs/07 §10.2-6）。
///
/// S3 は Regional（グローバルなのはバケット名の名前空間だけで、バケット実体とデータは
/// 特定リージョンに属する）。v1 で Global なのは CloudFront のみ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Scope {
    /// いずれかのリージョンに配置される（既定）
    #[default]
    Regional,
    /// リージョンに属さず、全リージョンで機能する（配置1つで全大陸の入口に分身が出る）
    Global,
}

/// リージョン（docs/07 §10）。シムは `Catalog::inter_latency` と `Catalog::price_factor` で読む。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Region {
    /// 実名の識別子（"ap-northeast-1" 等）
    pub id: String,
    /// 表示名（都市名。"東京" 等）
    pub name: String,
    /// ISO 3166-1 alpha-2。国旗アイコン表示用。
    /// 同一国に複数リージョンがあるため、表示は必ず「国旗＋都市名」の組で行う
    pub country_code: String,
    /// 他リージョンへの片道レイテンシ（ms）。
    /// BTreeMap なのは反復順を固定してシミュレーションの決定性を保つため
    #[serde(default)]
    pub inter_latency_ms: BTreeMap<String, f64>,
    /// リージョンによる料金係数（fidelity=Approximate。主要リージョンは実額へ置換可）
    #[serde(default = "default_price_factor")]
    pub price_factor: f64,
}

fn default_price_factor() -> f64 {
    1.0
}

/// 課金の単位（何の単位で課金するか）。docs/06「課金明細モデル」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BillingMeter {
    /// 稼働時間 × ユニット数（EC2/RDS/ALBの時間額）
    UptimeHours,
    /// リクエスト数（Lambda呼出・S3 GET/PUT・CFリクエスト）
    PerRequest,
    /// 実行時間×性能量（vCPU秒/GB秒。Lambda duration・Fargate）——シムv3の軸消費から算出
    ComputeDuration,
    /// 送出データ量（GB。CF/EC2のアウト転送）——シムv3のネット軸消費から算出
    DataTransferOut,
    /// 保存量×期間（S3/EBS）。スキーマ予約のみ（状態量の導入後に実装）
    StorageGbMonth,
    /// 予約した容量（プロビジョンドIOPS等）。スキーマ予約のみ
    ProvisionedUnits,
    /// トークン量（1,000トークン単位・docs/60 §1.1）。
    ///
    /// `PerRequest` で代用できない——Bedrock の課金は「何トークン流したか」で、リクエスト数で
    /// 近似すると長いプロンプトも短いプロンプトも同じ値段になる。入力と出力で単価が違う
    /// （0.5〜15倍とばらつき、出力のほうが安いモデルも在る）ので、計測元のほうで分ける
    /// （[`UsageBasis::InputTokens`] / [`UsageBasis::OutputTokens`]）。
    TokensThousand,
}

impl BillingMeter {
    /// 内訳の並び順の正（この宣言順で表示・集計する）。
    /// 並びを固定するのは、tick ごとに順番が入れ替わると内訳 UI がちらつくため。
    pub const ALL: [BillingMeter; 7] = [
        BillingMeter::UptimeHours,
        BillingMeter::PerRequest,
        BillingMeter::ComputeDuration,
        BillingMeter::DataTransferOut,
        BillingMeter::StorageGbMonth,
        BillingMeter::ProvisionedUnits,
        // 足すときは末尾へ——既存の並びを動かさない（内訳 UI の順が変わる）
        BillingMeter::TokensThousand,
    ];

    /// `ALL` 上の位置（メーター別に積み上げる配列の添字）。
    pub fn index(self) -> usize {
        match self {
            BillingMeter::UptimeHours => 0,
            BillingMeter::PerRequest => 1,
            BillingMeter::ComputeDuration => 2,
            BillingMeter::DataTransferOut => 3,
            BillingMeter::StorageGbMonth => 4,
            BillingMeter::ProvisionedUnits => 5,
            BillingMeter::TokensThousand => 6,
        }
    }
}

/// 4軸の値の組（容量・消費の両方に使う）。docs/07 §9.1。
///
/// 省略時の既定が互換性の要（docs/07 §9.2 で数式として固定）:
/// - `Variant.resources` 未定義 → 4軸すべて容量 = `capacity_rps`
/// - `Workload` 未定義 → 1リクエストあたり各軸の消費 = 1
///
/// この2つが揃うと各軸の利用率 = `rps / capacity_rps` となり、1軸の利用率と厳密に一致する
/// （書かなければ1軸と同じ）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxisValues {
    pub cpu: f64,
    pub mem: f64,
    pub disk_io: f64,
    pub net: f64,
}

impl AxisValues {
    /// 全軸に同じ値を入れる（互換の既定を作るのに使う）。
    pub fn uniform(v: f64) -> Self {
        Self {
            cpu: v,
            mem: v,
            disk_io: v,
            net: v,
        }
    }

    /// 軸ごとに `other[axis] × scale` を足し込む（流入辺の負荷を1ノードへ合算する。docs/07 §11.2-1b）。
    ///
    /// 引数の順を「負荷プロファイル × 流量」に固定しているのは浮動小数の再現性のため。
    /// 互換モード（プロファイル全軸 1.0）では `1.0 × 流量` が流量そのものと厳密に等しい。
    pub(crate) fn add_scaled(&mut self, other: &AxisValues, scale: f64) {
        self.cpu += other.cpu * scale;
        self.mem += other.mem * scale;
        self.disk_io += other.disk_io * scale;
        self.net += other.net * scale;
    }

    pub fn get(&self, axis: Axis) -> f64 {
        match axis {
            Axis::Cpu => self.cpu,
            Axis::Mem => self.mem,
            Axis::DiskIo => self.disk_io,
            Axis::Net => self.net,
        }
    }

    /// 軸ごとの余裕 `容量 / 1リクエストあたり消費` のうち最小値と、その軸。
    ///
    /// これがそのノードの実効容量になる。軸別利用率は `load × 消費 / 容量` なので
    /// `max_axis(load × w / c) = load / min_axis(c / w)`——最も余裕の無い軸が全体の上限を決め、
    /// その軸がボトルネック。この同値性で、シム側は `util = load / cap` と `out = load.min(cap)` を
    /// そのまま使える。
    ///
    /// 全軸が同率なら軸は `None`（docs/07 §9.1 の `Generic`）。互換モードでは常にこうなる。
    /// 消費 0 の軸は「詰まらない」ものとして無限の余裕にする。
    pub fn tightest(&self, workload: &AxisValues) -> (f64, Option<Axis>) {
        let headroom = |axis: Axis| {
            let w = workload.get(axis);
            if w == 0.0 {
                f64::INFINITY
            } else {
                self.get(axis) / w
            }
        };
        let mut best = (f64::INFINITY, Axis::Cpu);
        for axis in Axis::ALL {
            let h = headroom(axis);
            if h < best.0 {
                best = (h, axis);
            }
        }
        // 同率判定は厳密一致でよい: 互換モードは同じ式から同じ値が出るのでビット一致する
        let tie = Axis::ALL.iter().all(|a| headroom(*a) == best.0);
        (best.0, if tie { None } else { Some(best.1) })
    }
}

/// シムの資源軸（docs/07 §9）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Axis {
    Cpu,
    Mem,
    DiskIo,
    Net,
}

impl Axis {
    /// 反復順の正（表示・ボトルネック判定の並びを固定して決定性を保つ）。
    pub const ALL: [Axis; 4] = [Axis::Cpu, Axis::Mem, Axis::DiskIo, Axis::Net];
}

/// 計測元（何を数えたか）。同じ PerRequest でもサービスにより基準が違うため分離する。
/// 例: CloudFront=エッジ受信(Received) / S3のGET=オリジン到達分(OriginRequest)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UsageBasis {
    /// そのノードに到達した量（自ノードの容量では切らない）。
    /// 実サービスは届いた時点で課金するものが多いため
    /// （ALB は接続が届けば課金・CloudFront はエッジ受信で課金・S3 は GET が届けば課金）。
    ///
    /// 既知の例外: Cache の計測点は容量で切った量（`admitted`）を渡している（既存の値を
    /// 変えないため）。差が出るのは Cache が容量超過しているときだけ
    Received,
    /// 処理に成功した量
    Served,
    /// キューへ投入された量
    Enqueued,
    /// キャッシュヒットした分
    CacheHit,
    /// キャッシュミスでオリジンへ到達した分
    OriginRequest,
    /// ユニット数 × 稼働時間
    UnitUptime,
    /// 確保しているプロビジョニング済み同時実行数 × 稼働時間（docs/21 §2.3）。
    ///
    /// `UnitUptime` で代用しない——あれは「ノードが何台立っているか」で、Provisioned は
    /// 同じノードの中の別の数。実行が 0 でも掛かる（実物: 「runs continually and incurs
    /// separate billing」）
    ProvisionedUptime,
    /// `/tmp` の超過ぶん × 実行時間 × 実行回数（GB秒・docs/22 §2.3）。
    ///
    /// 実物は「Invocation duration weighted by ephemeral storage assigned to function,
    /// measured in GB-s」で、512MB までは無料。超えたぶんだけ課金される
    EphemeralStorageGbSeconds,
    /// シムの軸消費（pt）。この場合のみ `pt_to_unit` が必須
    AxisConsumption(Axis),
    /// モデルへ送った入力トークンの総数（docs/60 §3.1）。
    ///
    /// 計測点は「通った呼び出し × 1呼び出しあたりの入力トークン数」（`sim/workers.rs`）。
    /// 容量を超えて通らなかった呼び出しは数えない（AWS へ届いていない・docs/60 §3.1.1）。
    InputTokens,
    /// モデルが返した出力トークンの総数（同上）。
    /// 入力と単価が違う（0.5〜15倍）ので分ける——畳むと「出力が長い構成ほど高い」が出せない。
    OutputTokens,
}

/// 発火の辺か（純関数・docs/41 §5-1・docs/56 §4）。
///
/// 判断はここ1本——シムの発火（`sim/storage.rs` の 2b・2c）も、盤面の線の描き方
/// （`game_app` の `board/wiring.rs`）も、配線中の文言も、ここを読む。写しを2つ持つと、
/// Role を足すとき片方だけ直して「繋げるのに流れない」辺ができる。
///
/// 他の辺と意味が違う——通り道ではなく、置いたことをきっかけに下流へ負荷が生まれる。
/// 書いた人は待たないので、入口のレイテンシにも可用性にも乗らない（docs/41 §4.3）。
/// `_ =>` で畳まず、足した Role がどこに入るかを表に書かせる。
pub fn is_event_edge(from: Role, to: Role) -> bool {
    matches!(
        (from, to),
        // S3 の通知（docs/41）——書き込みが下流を起こす
        (Role::Storage, Role::Queue)
            | (Role::Storage, Role::Serverless)
            // 配るもの（docs/56）——受ける辺も配る辺もイベント辺。S3 の通知が EventBridge へ届き、
            // 規則が配り先を呼ぶ（1つの出来事が配り先の数だけ生まれる）。
            //
            // 配り先は Serverless と Queue だけ——実物の `Targets` はもっと多い（ECS・
            // Step Functions・Kinesis…）が、盤面の Role で受けられるのはこの2つ。`Compute` を
            // 入れないのは、EventBridge が EC2 を直接呼ぶ形が無いため（`RunCommand` は SSM 経由）。
            // `(EventRouter, EventRouter)` は入れない——バス間の転送は v1 の対象外（docs/56 §10）で、
            // 入れると発火が再帰し、段を1つでは書けなくなる
            | (Role::Storage, Role::EventRouter)
            | (Role::EventRouter, Role::Serverless)
            | (Role::EventRouter, Role::Queue)
            // 見張るもの（docs/68 §2 ①）——アラームの状態変化が規則へ届く（実 AWS でも保証つき）。
            // `Observability` から出る辺はこれ1本だけで、入ってくる辺は無い（見張る相手を辺では
            // 表さない）ので輪はできない。`(Observability, Serverless)`（`AlarmActions` の直接経路）
            // は書かない——採ったのは EventBridge 経路（docs/68 §1.5.6）
            | (Role::Observability, Role::EventRouter)
    )
}

impl UsageBasis {
    /// この計測元が、その Role の計算で実際に量を供給されているか（docs/06 計測元の対応表）。
    ///
    /// コストは `usage_basis` の完全一致で明細を拾うので、シム側に計測点が無い計測元を書くと
    /// エラーにならず黙って 0 円になる。それを `Catalog::validate` でロード時に弾くための表。
    ///
    /// シム（`sim/` の各段）の計測点と対で保守する。計測点を増やしたらここも開け、
    /// ここを開けたら `tests/pricing.rs` の網羅テストが「本当に 0 でない」ことを検査する。
    pub fn is_metered_for(self, role: Role) -> bool {
        match self {
            // 稼働時間は全 Role で積んでいる（6) コストの固定費ループ）
            UsageBasis::UnitUptime => true,
            // Provisioned と `/tmp` の超過は Serverless だけ（他の Role に計測点が無い）
            UsageBasis::ProvisionedUptime => role == Role::Serverless,
            UsageBasis::EphemeralStorageGbSeconds => role == Role::Serverless,
            // 到達量: LoadBalancer=LB に届いた量（ALB の LCU 近似）/ Cache=エッジ受信量 /
            // Storage=オリジンに届いた量 /
            // Database=`edge_flows` の DB 宛て（docs/51 §7.4。DynamoDB の従量課金は届いた量で
            // 決まる。盤面の辺そのものなので絵と課金が同じ数から出る）/
            // EventRouter=2c に届いた出来事の合計（docs/57 §4.5。SNS の `Publish` API 要求・
            // EventBridge の受信数。容量を超えても捨てないので `out` と同量だが、意味は届いた量）
            UsageBasis::Received => {
                matches!(
                    role,
                    Role::LoadBalancer
                        | Role::Cache
                        | Role::Storage
                        | Role::Database
                        | Role::EventRouter
                )
            }
            UsageBasis::CacheHit => role == Role::Cache,
            UsageBasis::OriginRequest => role == Role::Storage,
            UsageBasis::Enqueued => role == Role::Queue,
            UsageBasis::Served => matches!(role, Role::Compute | Role::Serverless | Role::Storage),
            // 軸消費。Database には処理件数の計測点が無い。Inference は量は届くが数えているのは
            // トークンで、軸（CPU/IO/…）の消費を持たない（docs/60 §5.3）——開けると
            // 「軸課金を書けて黙って 0 円」になる
            UsageBasis::AxisConsumption(_) => !matches!(role, Role::Database | Role::Inference),
            // トークンは Inference だけ（docs/60 段3）。計測点は `sim/workers.rs` の
            // `merge_app_calls`（Compute/Serverless から呼ばれた量）
            UsageBasis::InputTokens | UsageBasis::OutputTokens => role == Role::Inference,
        }
    }
}

/// 実課金との対応精度。Approximate は近似の理由を `note` に必ず書く。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Fidelity {
    /// 実際の課金ディメンションに1:1対応（実額）
    #[default]
    Exact,
    /// ゲーム用の近似（内訳・図鑑に「≈近似」を明示表示する）
    Approximate,
}

/// 課金明細の1項目。コスト = 計測量 ÷ quantity_per_rate × rate_usd。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingComponent {
    /// 明細の安定 ID（`Variant` 内で一意・kebab-case）。例: "uptime" / "requests" / "lcu" / "vcpu"。
    ///
    /// メーターでは足りない: Fargate の「vCPU時間」と「メモリGB時間」はどちらも `UptimeHours` で、
    /// メーターだけで集計すると画面で区別できず、出典 ID も衝突する。
    /// 用途は ①内訳（`CostLine`）の集計キー ②出典 ID の語幹
    /// （`catalog-provenance.md#<provider>-<service>-<variant>-<component_id>`）。
    /// 表示名は `unit_label` が持つので、こちらは変えない識別子として扱う
    #[serde(default)]
    pub component_id: String,
    pub meter: BillingMeter,
    pub rate_usd: f64,
    /// 単価の基準量（$0.20/1000リクエストなら 1000）。計算可能性の要
    #[serde(default = "default_quantity_per_rate")]
    pub quantity_per_rate: f64,
    pub usage_basis: UsageBasis,
    /// 軸消費 pt → 請求単位の換算係数。AxisConsumption のとき必須・それ以外は None
    #[serde(default)]
    pub pt_to_unit: Option<f64>,
    #[serde(default)]
    pub fidelity: Fidelity,
    /// 近似の理由・実課金との差（Approximate では必須）
    #[serde(default)]
    pub note: String,
    /// 出典エントリの安定 ID。`catalog-provenance.md#<provider>-<service>-<variant>-<component_id>` 形式
    /// （組み立ては `source_ref_for()` 1本）。URL を直接入れない——同じ URL が多数のメーターに
    /// 重複し、どの filters/SKU の値か特定できなくなる。実 URL・取得日時・全 filters・SKU・
    /// rate code は `assets/catalog-provenance.md` の同 ID 見出しに置く。
    #[serde(default)]
    pub source_ref: Option<String>,
    /// 表示用単位（"時間", "1Kリクエスト"…）。表示専用で計算には使わない
    #[serde(default)]
    pub unit_label: String,
}

fn default_quantity_per_rate() -> f64 {
    1.0
}

/// `YYYY-MM-DD` か（chronoを足さずに済ませる範囲の検査）。
fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// 出典エントリの安定IDに使える文字か（kebab-case）。
/// provenanceは Markdown の見出しアンカーで引くので、記号や大文字を混ぜると引けなくなる。
fn is_kebab_case(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// 出典エントリの安定 ID。`assets/catalog-provenance.md` の見出しと1:1に対応する。
///
/// ID の組み立てはここ1本——カタログ側・検証側・ゲーム層の実在チェック側で別々に作ると、
/// 規則がずれた瞬間に照合できなくなる。`.` と `_` は落とす（`t3.micro` → `t3micro`）。
pub fn provenance_id(provider: &str, service: &str, variant: &str, component_id: &str) -> String {
    let norm = |s: &str| {
        s.to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
            .collect::<String>()
    };
    format!(
        "{}-{}-{}-{}",
        norm(provider),
        norm(service),
        norm(variant),
        norm(component_id)
    )
}

/// `source_ref` に入れるべき参照文字列（`catalog-provenance.md#<id>`）。
pub fn source_ref_for(provider: &str, service: &str, variant: &str, component_id: &str) -> String {
    format!(
        "{PROVENANCE_FILE}#{}",
        provenance_id(provider, service, variant, component_id)
    )
}

/// 出典を書くファイル名。パスは持たない——sim_core はアセットの置き場所を知らない層なので、
/// 実ファイルの存在確認はゲーム層（`game_app::content`）の責務（docs/03 §1 分離原則）。
pub const PROVENANCE_FILE: &str = "catalog-provenance.md";

/// カタログの読み込み・検証エラー。
#[derive(Debug)]
pub enum CatalogError {
    Parse(ron::error::SpannedError),
    /// スキーマとしては読めたが、設計上の不整合がある（docs/06 の規則違反）
    Invalid(Vec<String>),
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "カタログの構文エラー: {e}"),
            Self::Invalid(problems) => {
                write!(f, "カタログの整合性エラー:\n  {}", problems.join("\n  "))
            }
        }
    }
}

impl std::error::Error for CatalogError {}

/// シミュレーション上の振る舞いの種別。
/// Role の追加＝シム挙動の追加（コード変更）。同 Role のサービス/バリアント追加はカタログデータのみで可能。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    /// 入口。需要を受け、配下の Compute へ分配する
    LoadBalancer,
    /// 処理層。Database へ繋げば DB 経路を通り、繋がなければそこで完結する
    /// （docs/49 §2——物理は盤面が決める。`clear.require_db_path` は達成条件だけ）
    Compute,
    /// データ層。Compute からの問い合わせを受ける終端
    Database,
    /// キャッシュ。`edge_cache` のもの（CloudFront 等）は需要を先に受け、hit_ratio 分を即 served に
    /// してミスを下流へ流す。アプリ層のもの（ElastiCache）はワーカーと DB の間に入る
    Cache,
    /// キュー（SQS 等）。落とす代わりに並ばせる。backlog を持ち、コンシューマ容量でドレイン
    Queue,
    /// 大容量の静的終端（S3 等）。Cache のオリジンになる
    Storage,
    /// サーバレス実行（Lambda 等）。挙動は Compute と同じだが固定費0・リクエスト従量が基本
    Serverless,
    /// 配るもの（EventBridge 等・docs/56 §4）。
    ///
    /// `LoadBalancer` と混ぜない——あちらは「分ける」（1つの要求は1つの配下へ）、
    /// こちらは「配る」（1つの出来事が全員に届く）。`Queue` とも混ぜない——溜めない。
    /// 出て行く辺はイベント辺（docs/41 §7.1「分けるのではなく生まれる」）なので保存則は壊れない。
    EventRouter,
    /// モデルを呼ぶ終端（Bedrock 等・docs/60 §3.4）。
    ///
    /// `Serverless` を使い回さない——あちらは実質 Lambda で、リージョン共有の同時実行枠
    /// （`sim/admission.rs`）・予約/プロビジョニング済み同時実行・コールドスタート・`/tmp` の課金・
    /// `Queue` を掃く役・`Storage`/`EventRouter` からの発火・「この関数の実行時間」という画面の
    /// 文言を引き連れ、どれも Bedrock には嘘になる（docs/59 §15.3 の条件2）。
    ///
    /// 終端なので輪はできない。入口にもならない——モデルの呼び出しはアプリコードで、
    /// 時刻で湧くものが無い。
    Inference,
    /// 見張るもの（CloudWatch Alarm・[docs/68](../../../docs/68-cloudwatch.md) §2 ②）。
    ///
    /// 要求の流れに乗らない——入口でも終端でも通り道でもない。`sim_core::sim` の Role の
    /// 絞り込みがこの腕に当たらないのは偶然なので、番人で固定する
    /// （`architecture::simulation::the_watcher_does_not_join_the_capacity`）。
    ///
    /// `EventRouter` を使い回さない（docs/68 §2 ②）——あちらは「配る」、こちらは「見張って、
    /// 変わった瞬間に1回だけ鳴る」。流用すると、パレットの見出しも総覧の単位も席順も「配る台」になる。
    /// 出て行く辺はイベント辺（`Observability → EventRouter`）だけで、入ってくる辺は無い
    /// （見張る相手を辺では表さない・docs/68 §2 ①）。
    Observability,
}

/// オートスケール設定（ASG/Fargate等）。ユニット数が target_util を保つよう毎分増減する。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Elastic {
    pub min_units: u32,
    pub max_units: u32,
    /// この使用率を保つようにユニット数を調整する（0..1）
    pub target_util: f64,
    /// 1分（tick）あたりに増減できるユニット数。スケーリングのラグ＝遊び
    #[serde(default = "default_scale_per_min")]
    pub scale_per_min: u32,
}

fn default_scale_per_min() -> u32 {
    1
}

/// インスタンスタイプ相当（例: t3.micro / db.t3.small）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Variant {
    pub id: String,
    /// 1ノード（elastic時は1ユニット）が処理できるリクエスト数（req/sec）
    pub capacity_rps: f64,
    /// 旧固定費（USD/時。elastic 時は1ユニットあたり）。
    /// `pricing` へ移行済みの variant では省略する（併存はロード時エラー。旧 RON は無修正で読める）
    #[serde(default)]
    pub cost_per_hour_usd: f64,
    /// 無負荷時のホップレイテンシ（ms）
    pub base_latency_ms: f64,
    /// コールドスタートの追加レイテンシ（ms・docs/21 §2.2）。省略時は 0。
    ///
    /// `base_latency_ms` に足さない——足すとスロット需要（`rps × duration`）まで太る。
    /// Provisioned から溢れた到着にだけ乗る。実物はランタイム・パッケージサイズ・VPC 構成で
    /// 大きく変わるので、カタログの値は代表値（出典を `catalog-provenance.md` に記録する）
    #[serde(default)]
    pub cold_start_ms: f64,
    /// 【旧形式・docs/16 S3 で削除】4軸の資源容量（抽象pt/分。elastic 時は1ユニットあたり）。docs/07 §9.1。
    /// 省略時は4軸すべて `capacity_rps`（→ `effective_resources`）。
    ///
    /// 単位を持たない抽象 pt で、出典も付けられない（docs/16 §1）。実単位・出典付きの容量は
    /// `perf` 側（`CapacityFact`）が正で、`perf` との併存はロード時エラー（シムはこちらを
    /// 読むので、併存すると書いた `perf` が黙って無視される）。
    #[serde(default)]
    pub resources: Option<AxisValues>,
    /// 見た目の表示倍率（大きいタイプ=大きいビル）。描画・当たり判定に使う
    #[serde(default = "default_scale")]
    pub scale: f64,
    /// リクエスト従量課金（USD/1000リクエスト）。Lambda/S3/CloudFront等
    #[serde(default)]
    pub cost_per_1k_req_usd: f64,
    /// 【旧形式・docs/16 S3 で削除】Cache 用: キャッシュヒット率（0..1）。Cache 以外は無視。
    ///
    /// hit 率は結果であって設定ではない（docs/15 cloudfront 節）——実物では TTL ＋ キャッシュキー ＋
    /// コンテンツの性質から決まる。実単位・出典付きのモデルは `perf` 側（`CacheModel.hit`）が正で、
    /// `perf` に Cache モデルを書いたら併存はロード時エラー（`resources` と同じ理由）。
    #[serde(default)]
    pub hit_ratio: f64,
    /// オートスケール設定（ASG/Fargate）。None なら固定容量
    #[serde(default)]
    pub elastic: Option<Elastic>,
    /// 課金明細（docs/06）。空なら旧2フィールドから合成する（`effective_pricing`）。
    /// 両方を書くと曖昧なのでロード時エラーにする
    #[serde(default)]
    pub pricing: Vec<PricingComponent>,
    /// Role 固有の性能モデル（docs/16）。省略時は移行用 `LegacyRps`（`perf_model()`）。
    /// 全 variant が実モデルへ移ったら `LegacyRps` は型ごと消す（docs/16 §3.5）
    #[serde(default)]
    pub perf: Option<PerfModel>,
}

impl Variant {
    /// 【旧形式・docs/16 S3 で削除】4軸の資源容量。省略時は4軸すべて `capacity_rps`
    /// （docs/07 §9.2 の互換規則）。
    ///
    /// 既定をここ1か所に閉じてある——シム側で「None なら…」と分岐すると、書き忘れた所に
    /// 軸ごとに違う既定が入り、互換性が静かに壊れる。
    pub fn effective_resources(&self) -> AxisValues {
        self.resources
            .unwrap_or_else(|| AxisValues::uniform(self.capacity_rps))
    }

    /// Role 固有の性能モデル。省略時は移行用 `LegacyRps { capacity_rps }`（docs/16 §3.5）。
    /// 既定をここ1か所に閉じてあるのは `effective_resources` と同じ理由。
    ///
    /// `capacity_rps` を `CapacityFact` へ写さない——写すと「100」が `vCPU-ms/s` なのか `Iops`
    /// なのか言えない架空の単位値になる。`LegacyRps` は単位を持たないので取り違えようがない。
    pub fn perf_model(&self) -> PerfModel {
        self.perf.clone().unwrap_or(PerfModel::Legacy(LegacyRps {
            capacity_rps: self.capacity_rps,
        }))
    }
}

fn default_scale() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceDef {
    /// 安定識別子（ミッション定義・セーブデータから参照される。変更禁止）
    pub id: String,
    /// 表示名（AWS実名。商標リスク顕在化時はここを差し替えるだけでよい）
    pub name: String,
    pub role: Role,
    /// リージョン所属（既定=Regional）。docs/07 §10.2-6
    #[serde(default)]
    pub scope: Scope,
    /// 正本が未指定のときに使う、ゲームのシム・外観用の既定バリアント（docs/20 §2.6）。
    ///
    /// AWS の既定値ではない（EC2 の `t3.micro` は実物の既定ではなく、`AWS::EC2::Instance` に
    /// `InstanceType` の既定は無い）。実物の既定値は台帳（`assets/property-ledger.tsv`）が持つ。
    /// `Option` にも `#[serde(default)]` にもしない——宣言し忘れが黙って「先頭バリアント」依存へ
    /// 戻る。宣言値が `variants` に実在することは [`Catalog::validate`] が止める。
    pub default_variant: String,
    /// 外部需要の入口として選べるか（docs/25 §4・docs/46 §10）。
    ///
    /// サービスの事実——インターネットから直接叩けるかという分類で、ゲームがどう扱うかではない。
    /// CloudFront・ALB・S3 は叩ける、ElastiCache は VPC の中からしか叩けない。
    /// `edge_cache` と兼ねない——入口かどうかと需要を先に受けるかは別の話（API Gateway は
    /// 外部から到達できるが CDN ではない）。既定は `false`——宣言し忘れたサービスが黙って
    /// 入口になるより、「入口にできない」と出るほうが直しやすい。
    #[serde(default)]
    pub accepts_traffic: bool,
    /// 需要を LB の前で受け、キャッシュ流量として処理するか（docs/46 §10）。
    ///
    /// ゲームのモデル（事実ではない）——[`Self::accepts_traffic`] が AWS の分類なのに対し、
    /// こちらは「CDN は需要を先に受ける」というシムの決め。`true` のノードが在ると、
    /// 段 1) Cache 層が需要をそこで受け、ミスだけを下流へ流す（`lb_inflow` を置き換える）。
    /// `false` のキャッシュ（ElastiCache）は、盤面のどこに置いても入口の量を変えない。
    #[serde(default)]
    pub edge_cache: bool,
    pub variants: Vec<Variant>,
}

impl ServiceDef {
    pub fn variant(&self, id: &str) -> Option<&Variant> {
        self.variants.iter().find(|v| v.id == id)
    }

    /// 宣言した既定バリアント（docs/20 §2.6）。`variants` の並び順を見ない。
    ///
    /// 先頭バリアントへ落とすフォールバックを書かない——宣言し忘れや綴り違いが黙って
    /// 並び順依存へ戻る。実在は [`Catalog::validate`] が保証していて、`Catalog::from_ron` は必ず通る。
    pub fn default_variant(&self) -> &Variant {
        self.variant(&self.default_variant).expect(
            "default_variant は variants に在る（Catalog::validate が読み込み時に止めている）",
        )
    }

    /// このサービスにおける「リクエスト従量課金の計測元」（docs/06 旧フィールド変換の Role 別規則）。
    /// Cache は受信量（ヒット+ミス）、Queue は投入量、それ以外は処理成功量で数える。
    fn legacy_request_basis(&self) -> Option<UsageBasis> {
        match self.role {
            Role::Cache => Some(UsageBasis::Received),
            Role::Queue => Some(UsageBasis::Enqueued),
            // `Inference` と `Observability` は `None`——[`Catalog::validate`] が読み込みの水際で断る。
            // `Served`（処理成功量）の計測点が無く（Inference が数えるのはトークン・docs/60 §1.1、
            // Observability には要求が通らない・docs/68 §2）、旧形式にはどちらも存在しなかった。
            // `UnitUptime` へ寄せない——[`ServiceDef::effective_pricing`] は「1Kリクエスト」と
            // 書いた明細を作るので、稼働時間で計算される「1Kリクエスト」料金という嘘になる
            Role::Inference => None,
            Role::Observability => None,
            Role::LoadBalancer
            | Role::Compute
            | Role::Database
            | Role::Storage
            | Role::Serverless
            | Role::EventRouter => Some(UsageBasis::Served),
        }
    }

    /// バリアントの課金明細を解決する。
    ///
    /// - `pricing` が非空ならそれが正
    /// - 空なら旧2フィールド（`cost_per_hour_usd`/`cost_per_1k_req_usd`）から Role 別 basis で合成
    ///
    /// 併存（pricing非空かつ旧フィールド非ゼロ）は曖昧なため `Catalog::validate` で弾く。
    pub fn effective_pricing(&self, variant: &Variant) -> Vec<PricingComponent> {
        if !variant.pricing.is_empty() {
            return variant.pricing.clone();
        }
        let mut out = Vec::new();
        if variant.cost_per_hour_usd != 0.0 {
            out.push(PricingComponent {
                component_id: "uptime".into(),
                meter: BillingMeter::UptimeHours,
                rate_usd: variant.cost_per_hour_usd,
                quantity_per_rate: 1.0,
                usage_basis: UsageBasis::UnitUptime,
                pt_to_unit: None,
                fidelity: Fidelity::Exact,
                note: String::new(),
                source_ref: None,
                unit_label: "時間".into(),
            });
        }
        // 計測元が無い Role では明細を作らない（`Catalog::validate` が断っているので、読み込みを
        // 通ったカタログではここに来ない）。それでも代わりの計測元を黙って当てない
        if let (true, Some(basis)) = (
            variant.cost_per_1k_req_usd != 0.0,
            self.legacy_request_basis(),
        ) {
            out.push(PricingComponent {
                component_id: "requests".into(),
                meter: BillingMeter::PerRequest,
                rate_usd: variant.cost_per_1k_req_usd,
                quantity_per_rate: 1000.0,
                usage_basis: basis,
                pt_to_unit: None,
                fidelity: Fidelity::Exact,
                note: String::new(),
                source_ref: None,
                unit_label: "1Kリクエスト".into(),
            });
        }
        out
    }
}

/// ノードが指すサービス+バリアント。
/// `provider` はマルチクラウド対応の名前空間（docs/06 §5）。既存データ互換のため既定は "aws"。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServiceRef {
    #[serde(default = "default_provider")]
    pub provider: String,
    pub service: String,
    pub variant: String,
}

impl ServiceRef {
    /// 既定プロバイダ（aws）のサービス参照。
    pub fn new(service: &str, variant: &str) -> Self {
        Self {
            provider: default_provider(),
            service: service.into(),
            variant: variant.into(),
        }
    }

    /// プロバイダを明示したサービス参照（GCP/Azure対応時に使う）。
    pub fn with_provider(provider: &str, service: &str, variant: &str) -> Self {
        Self {
            provider: provider.into(),
            service: service.into(),
            variant: variant.into(),
        }
    }
}

/// サービス定義表。RON（assets/catalog.ron。将来は assets/catalogs/&lt;provider&gt;.ron）から読み込む。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    /// このカタログのプロバイダ（docs/06 §5）。既定は "aws"
    #[serde(default = "default_provider")]
    pub provider: String,
    /// リージョン定義（docs/07 §10）。空なら単一リージョン扱い
    #[serde(default)]
    pub regions: Vec<Region>,
    /// 料金・仕様値の基準時点（`YYYY-MM-DD`）。図鑑の「2026年7月時点」表示と、
    /// 値が古くなったことの検知に使う。空＝未記載
    #[serde(default)]
    pub as_of: String,
    /// カタログ全体の出典 URL（仕様ページ・料金ページ）。
    /// メーター単位の出典は `PricingComponent.source_ref` で、こちらは「どの資料を見て作ったか」を
    /// 残す粒度（忠実性ポリシー=docs/06 設計原則6の裏付け）
    #[serde(default)]
    pub sources: Vec<String>,
    pub services: Vec<ServiceDef>,
}

impl Catalog {
    /// RON を読み、設計上の整合性（docs/06）まで検証して返す。
    pub fn from_ron(s: &str) -> Result<Self, CatalogError> {
        let catalog: Self = ron::from_str(s).map_err(CatalogError::Parse)?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// docs/06 の規則に対する整合性検査。ロード時に必ず通す。
    pub fn validate(&self) -> Result<(), CatalogError> {
        let mut problems = Vec::new();
        // as_of は「空（未記載）」か「YYYY-MM-DD」のどちらか。
        // 中途半端な書式を許すと図鑑の表示と鮮度判定がどちらも当てにならなくなる
        if !self.as_of.is_empty() && !is_iso_date(&self.as_of) {
            problems.push(format!(
                "as_of は YYYY-MM-DD 形式（実際: {:?}）",
                self.as_of
            ));
        }
        for s in &self.sources {
            if s.trim().is_empty() {
                problems.push("sources に空文字が含まれている".into());
            }
        }
        for def in &self.services {
            if def.variants.is_empty() {
                problems.push(format!("{}: バリアントが空", def.id));
            }
            // 宣言した既定バリアントが実在すること（docs/20 §2.6）。綴り違いを実行時まで持ち越すと
            // `default_variant()` が落ち、先頭へ落とすと宣言が効いていないことに誰も気付けない
            if def.variant(&def.default_variant).is_none() {
                problems.push(format!(
                    "{}: default_variant {:?} が variants にない（在るのは {:?}）",
                    def.id,
                    def.default_variant,
                    def.variants
                        .iter()
                        .map(|v| v.id.as_str())
                        .collect::<Vec<_>>()
                ));
            }
            for v in &def.variants {
                // 数値の健全性（0除算・NaN汚染・負のコストを水際で止める）
                if !is_finite_positive(v.capacity_rps) {
                    problems.push(format!(
                        "{}/{}: capacity_rps は有限かつ正（実際: {}）",
                        def.id, v.id, v.capacity_rps
                    ));
                }
                if !is_finite_non_negative(v.cost_per_hour_usd) {
                    problems.push(format!(
                        "{}/{}: cost_per_hour_usd は有限かつ非負（実際: {}）",
                        def.id, v.id, v.cost_per_hour_usd
                    ));
                }
                // 明示した軸容量は有限かつ正。0 や負・NaN/∞ を通すと、利用率・容量加重の分配・
                // レイテンシ倍率へ壊れた値が伝播する（0除算で inf、負で負の util、NaN は全部を汚染）
                if let Some(r) = v.resources {
                    for axis in Axis::ALL {
                        if !is_finite_positive(r.get(axis)) {
                            problems.push(format!(
                                "{}/{}: resources.{axis:?} は有限かつ正（実際: {}）",
                                def.id,
                                v.id,
                                r.get(axis)
                            ));
                        }
                    }
                }
                if !is_finite_non_negative(v.cost_per_1k_req_usd) {
                    problems.push(format!(
                        "{}/{}: cost_per_1k_req_usd は有限かつ非負（実際: {}）",
                        def.id, v.id, v.cost_per_1k_req_usd
                    ));
                }
                // リクエスト従量の計測点が無い Role（`legacy_request_basis` が `None`）では、旧形式の
                // 単価を断る（docs/60）。別の計測元へ寄せると「1Kリクエストと書いてあるのに稼働時間で
                // 計算する」嘘に、0 を当てると「単価を入れたのに請求が出ない」になる
                if v.cost_per_1k_req_usd != 0.0 && def.legacy_request_basis().is_none() {
                    problems.push(format!(
                        "{}/{}: {:?} には旧形式の cost_per_1k_req_usd を書けない\
                         （リクエスト従量の計測点が無い。pricing に明細を書くこと）",
                        def.id, v.id, def.role
                    ));
                }
                if !is_finite_non_negative(v.cold_start_ms) {
                    problems.push(format!(
                        "{}/{}: cold_start_ms は有限かつ非負（実際: {}）",
                        def.id, v.id, v.cold_start_ms
                    ));
                }
                // Serverless だけは正を要求する（docs/19 §3）。並行実行の枠は `到着rps × 実行時間`
                // で食うので、実行時間 0 の関数はいくら流しても枠を食わない。`base_latency_ms` を
                // 実行時間の代理に使っている以上、ここが入力契約——シム側で握り潰さず水際で弾く。
                // 他の Role では 0 に意味がある（遅延を持たないノード）
                let latency_ok = if def.role == Role::Serverless {
                    is_finite_positive(v.base_latency_ms)
                } else {
                    is_finite_non_negative(v.base_latency_ms)
                };
                if !latency_ok {
                    problems.push(format!(
                        "{}/{}: base_latency_ms は有限かつ{}（実際: {}）——Serverlessは実行時間を並行実行の枠に使うので0を許さない",
                        def.id,
                        v.id,
                        if def.role == Role::Serverless {
                            "正"
                        } else {
                            "非負"
                        },
                        v.base_latency_ms
                    ));
                }
                if !is_finite_positive(v.scale) {
                    problems.push(format!(
                        "{}/{}: scale は有限かつ正（実際: {}）",
                        def.id, v.id, v.scale
                    ));
                }
                if !(0.0..=1.0).contains(&v.hit_ratio) || !v.hit_ratio.is_finite() {
                    problems.push(format!(
                        "{}/{}: hit_ratio は0..1の有限値（実際: {}）",
                        def.id, v.id, v.hit_ratio
                    ));
                }
                if let Some(e) = &v.elastic {
                    if e.max_units == 0 || e.min_units > e.max_units {
                        problems.push(format!(
                            "{}/{}: elastic の min_units({}) <= max_units({}) かつ max>0 であること",
                            def.id, v.id, e.min_units, e.max_units
                        ));
                    }
                    // target_util は保とうとする使用率なので、1.0 超（常時過負荷が目標）と 0 は不可
                    if !is_finite_positive(e.target_util) || e.target_util > 1.0 {
                        problems.push(format!(
                            "{}/{}: elastic.target_util は0より大きく1.0以下（実際: {}）",
                            def.id, v.id, e.target_util
                        ));
                    }
                    // 0 だと永久にスケールできず elastic の意味が無いため不可
                    if e.scale_per_min == 0 {
                        problems.push(format!(
                            "{}/{}: elastic.scale_per_min は1以上（0ではスケールできない）",
                            def.id, v.id
                        ));
                    }
                }
                // 性能モデル（docs/16）。Role との対応・単位・出典まで見る
                if let Some(perf) = &v.perf {
                    let ctx = format!("{}/{}", def.id, v.id);
                    // 旧 resources との併存禁止。シムが読むのは resources 側なので、併存を許すと
                    // 書いた perf が黙って無視される。docs/16 S3 で resources を消したらこの分岐も消える
                    if v.resources.is_some() {
                        problems.push(format!(
                            "{ctx}: perf と旧 resources の併存（シムは resources を読むため perf が無視される）"
                        ));
                    }
                    // hit 率も同じ罠——TTL から導いた率と variant に直接書いた率が併存すると、
                    // どちらが正か分からなくなる
                    if matches!(perf, PerfModel::Cache(_)) && v.hit_ratio != 0.0 {
                        problems.push(format!(
                            "{ctx}: perf(Cache) と旧 hit_ratio の併存（シムは hit_ratio を読むため perf が無視される）"
                        ));
                    }
                    perf.validate(def.role, &ctx, &mut problems);
                    // Legacy は `perf_model()` の既定であって手書きするものではない。
                    // 書けると capacity_rps と2つの正が並び、静かにずれる
                    if perf.is_legacy() {
                        problems.push(format!(
                            "{ctx}: perf に Legacy は書けない（移行用の既定なので capacity_rps が正）"
                        ));
                    }
                }
                // 課金明細と旧フィールドの併存は「どちらが正か」が曖昧になるため禁止
                if !v.pricing.is_empty()
                    && (v.cost_per_hour_usd != 0.0 || v.cost_per_1k_req_usd != 0.0)
                {
                    problems.push(format!(
                        "{}/{}: pricing と旧フィールド(cost_per_hour_usd/cost_per_1k_req_usd)の併存",
                        def.id, v.id
                    ));
                }
                for p in &v.pricing {
                    // component_id は内訳の集計キーかつ出典 ID の語幹。空や重複を許すと
                    // 「画面で別項目に見えるのに同じ ID で出典が引ける」矛盾が起きる
                    if !is_kebab_case(&p.component_id) {
                        problems.push(format!(
                            "{}/{}: component_id は空でないkebab-case（英小文字・数字・ハイフン）\
                             が必須（実際: {:?}）",
                            def.id, v.id, p.component_id
                        ));
                    } else if v
                        .pricing
                        .iter()
                        .filter(|o| o.component_id == p.component_id)
                        .count()
                        > 1
                    {
                        problems.push(format!(
                            "{}/{}: component_id \"{}\" が重複（variant内で一意にする）",
                            def.id, v.id, p.component_id
                        ));
                    }
                    // 出典の参照は形式だけを検査する。実ファイルに見出しが在るかの確認は
                    // ゲーム層の責務（sim_core はアセットの置き場所を知らない）
                    if let Some(sref) = &p.source_ref {
                        let expected =
                            source_ref_for(&self.provider, &def.id, &v.id, &p.component_id);
                        if *sref != expected {
                            problems.push(format!(
                                "{}/{}: source_ref は \"{expected}\" の形式にする（実際: \"{sref}\"）",
                                def.id, v.id
                            ));
                        }
                    }
                    // シム側に計測点が無い計測元は黙って 0 円になるので、ここで落とす
                    if !p.usage_basis.is_metered_for(def.role) {
                        problems.push(format!(
                            "{}/{}: usage_basis={:?} は Role={:?} では計測されない（そのまま使うと\
                             エラーにならず0円になる）。docs/06の対応表を参照",
                            def.id, v.id, p.usage_basis, def.role
                        ));
                    }
                    let is_axis = matches!(p.usage_basis, UsageBasis::AxisConsumption(_));
                    if is_axis && p.pt_to_unit.is_none() {
                        problems.push(format!(
                            "{}/{}: usage_basis=AxisConsumption には pt_to_unit が必須",
                            def.id, v.id
                        ));
                    }
                    if !is_axis && p.pt_to_unit.is_some() {
                        problems.push(format!(
                            "{}/{}: pt_to_unit は AxisConsumption 以外では指定できない",
                            def.id, v.id
                        ));
                    }
                    if !is_finite_positive(p.quantity_per_rate) {
                        problems.push(format!(
                            "{}/{}: quantity_per_rate は有限かつ正（実際: {}）",
                            def.id, v.id, p.quantity_per_rate
                        ));
                    }
                    if !is_finite_non_negative(p.rate_usd) {
                        problems.push(format!(
                            "{}/{}: rate_usd は有限かつ非負（実際: {}）",
                            def.id, v.id, p.rate_usd
                        ));
                    }
                    if let Some(f) = p.pt_to_unit
                        && !is_finite_positive(f)
                    {
                        problems.push(format!(
                            "{}/{}: pt_to_unit は有限かつ正（実際: {f}）",
                            def.id, v.id
                        ));
                    }
                    if p.fidelity == Fidelity::Approximate && p.note.trim().is_empty() {
                        problems.push(format!(
                            "{}/{}: fidelity=Approximate には近似の理由(note)が必須",
                            def.id, v.id
                        ));
                    }
                }
            }
        }
        // リージョン間レイテンシの参照先が実在すること
        let region_ids: Vec<&str> = self.regions.iter().map(|r| r.id.as_str()).collect();
        for r in &self.regions {
            if !is_finite_positive(r.price_factor) {
                problems.push(format!(
                    "region {}: price_factor は有限かつ正（実際: {}）",
                    r.id, r.price_factor
                ));
            }
            for (target, ms) in &r.inter_latency_ms {
                if !region_ids.contains(&target.as_str()) {
                    problems.push(format!(
                        "region {}: 未知のリージョン {target} へのレイテンシが定義されている",
                        r.id
                    ));
                }
                if !is_finite_non_negative(*ms) {
                    problems.push(format!(
                        "region {} → {target}: レイテンシは有限かつ非負（実際: {ms}）",
                        r.id
                    ));
                }
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(CatalogError::Invalid(problems))
        }
    }

    pub fn region(&self, id: &str) -> Option<&Region> {
        self.regions.iter().find(|r| r.id == id)
    }

    /// 2リージョン間の片道レイテンシ（ms）。docs/07 §10.2-2。
    ///
    /// 同一・未指定・未知はすべて 0（単一リージョン扱い）。引き方をここ1本にしてあるのは、
    /// 呼び出し側で「None なら 0」を書くたびに書き忘れる余地を作らないため。
    pub fn inter_latency(&self, from: Option<&str>, to: Option<&str>) -> f64 {
        let (Some(from), Some(to)) = (from, to) else {
            return 0.0;
        };
        if from == to {
            return 0.0;
        }
        self.region(from)
            .and_then(|r| r.inter_latency_ms.get(to).copied())
            .unwrap_or(0.0)
    }

    /// リージョンの料金係数。未指定・未知は 1.0。
    /// `scope=Global` のサービスは係数の適用外なので、呼び出し側が `None` を渡す（docs/07 §10.2-6）。
    pub fn price_factor(&self, region: Option<&str>) -> f64 {
        region
            .and_then(|id| self.region(id))
            .map(|r| r.price_factor)
            .unwrap_or(1.0)
    }

    pub fn service(&self, id: &str) -> Option<&ServiceDef> {
        self.services.iter().find(|s| s.id == id)
    }

    /// ServiceRef を (定義, バリアント) に解決する。未知 ID と他プロバイダ参照は None。
    pub fn resolve(&self, sref: &ServiceRef) -> Option<(&ServiceDef, &Variant)> {
        if sref.provider != self.provider {
            return None;
        }
        let def = self.service(&sref.service)?;
        let variant = def.variant(&sref.variant)?;
        Some((def, variant))
    }

    /// ServiceRef の課金明細（旧フィールドからのレガシー合成を含む）。
    pub fn effective_pricing(&self, sref: &ServiceRef) -> Option<Vec<PricingComponent>> {
        let (def, variant) = self.resolve(sref)?;
        Some(def.effective_pricing(variant))
    }

    pub fn role_of(&self, sref: &ServiceRef) -> Option<Role> {
        self.resolve(sref).map(|(def, _)| def.role)
    }

    /// サービスのリージョン所属（Global はリージョンに属さない）。
    pub fn scope_of(&self, sref: &ServiceRef) -> Option<Scope> {
        self.resolve(sref).map(|(def, _)| def.scope)
    }

    /// 縦切り用の既定カタログ（assets/catalog.ron と同内容のフォールバック）。
    pub fn slice_default() -> Self {
        Self::from_ron(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/catalog.ron"
        )))
        .expect("embedded catalog.ron must parse")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_catalog_is_sane() {
        let c = Catalog::slice_default();
        for id in ["alb", "ec2", "rds"] {
            let def = c.service(id).unwrap_or_else(|| panic!("{id} missing"));
            assert!(!def.variants.is_empty());
            for v in &def.variants {
                assert!(v.capacity_rps > 0.0);
                assert!(v.base_latency_ms > 0.0);
                // pricing へ移行済みなので旧 cost_per_hour_usd は 0。料金は解決済み明細で見る
                let pricing = def.effective_pricing(v);
                assert!(!pricing.is_empty(), "{}/{}: 料金明細が空", def.id, v.id);
                assert!(
                    pricing.iter().any(|p| p.rate_usd > 0.0),
                    "{}/{}: 全明細が0円",
                    def.id,
                    v.id
                );
            }
        }
        assert_eq!(c.service("alb").unwrap().role, Role::LoadBalancer);
        assert_eq!(c.service("ec2").unwrap().role, Role::Compute);
        assert_eq!(c.service("rds").unwrap().role, Role::Database);
    }

    #[test]
    fn resolve_finds_variant() {
        let c = Catalog::slice_default();
        let (def, v) = c.resolve(&ServiceRef::new("ec2", "t3.micro")).unwrap();
        assert_eq!(def.role, Role::Compute);
        assert_eq!(v.id, "t3.micro");
        assert!(c.resolve(&ServiceRef::new("ec2", "nonexistent")).is_none());
    }
}
