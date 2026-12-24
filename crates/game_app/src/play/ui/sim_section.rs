//! SIMULATION の設定——能力の上書きと入口の需要（docs/25・docs/14 §2.4）。
//!
//! # `Properties` と混ぜない
//!
//! 右インスペクタでは `Properties`（CFn の設定・書き出しに含まれる）と別の節にする
//! ——混ぜると、書き出されるものとされないものが同じ見た目で並ぶ。
//!
//! | 節 | 持つもの | CFn書き出し |
//! |---|---|---|
//! | SIMULATION CAPACITY | カタログの variant を指名して能力を上書きするか、導出のままか | 含めない |
//! | SIMULATION INPUTS | この入口への外部到着 rps（[`TrafficSource`]） | 含めない |
//!
//! 自由入力の「処理能力 rps」は作らない（docs/25 §6）——容量は出典付きの事実で、
//! プレイヤーが動かせるのは「どの実在の型として扱うか」までである。
//!
//! # 器は1つ、入口は2つ（docs/25 §3）
//!
//! 上書きを開く道は右インスペクタと診断の行（建物が無いリソース）の2つで、開く先は
//! [`capacity_section`] の1本。`InstanceType: p4d.24xlarge` のように盤面に出ない型が
//! 上書きの最重要のユースケースなので、診断の行からの入口が要る。
//!
//! # 描いている最中に何も書き換えない
//!
//! ここが返すのは [`SimEdit`] だけで、`hud::ui` が頼みごとへ積み、
//! `play::project::hud_requests::apply_hud_requests` が当てる。`CityGraph` も
//! `SimOverrides` の `&mut` も引数に取らないので、書きようが無い。

use bevy::ecs::resource::Resource;
use bevy_egui::egui;
use iac_core::IaCDocument;
use iac_core::cfn::LogicalId;
use iac_core::plan::{Placement, PropertyOrigin, VariantOrigin, plan_resource};
use sim_core::catalog::{Catalog, Role};
use sim_core::{NodeId, TrafficSource};

use crate::sim_overrides::SimOverrides;

/// 描画中に決まったシムの設定変更。
///
/// 束で受ける——上書きの指名と入口の確定が同じフレームに決まりうる
/// （欄からフォーカスが外れるのと、候補を押すのが同時）。
#[derive(Debug, Clone, PartialEq)]
pub enum SimEdit {
    /// カタログの variant を指名する（自由入力ではない・docs/25 §6）
    SetVariant {
        logical_id: LogicalId,
        variant: String,
    },
    /// 上書きをやめて導出へ戻す。
    ///
    /// 上書きで初めて建物が出たリソースは盤面から降りる（docs/25 §8.5）。撤去ではなく
    /// 射影の結果なので、`IaCDocument` のリソースはそのまま残る
    ClearVariant { logical_id: LogicalId },
    /// この入口への外部到着。`None` は入口ごと外す（docs/25 §4）
    SetTraffic {
        node: NodeId,
        traffic: Option<TrafficSource>,
    },
    /// 1呼び出しあたりのトークン量（docs/60 §3.1）。シムだけの入力で、正本には書かれない。
    /// `None` は既定へ戻す（外すのではない——モデルは必ずトークンを使う）。
    SetTokens {
        node: NodeId,
        tokens: Option<sim_core::TokenUsage>,
    },
}

/// 建物が無いリソースの上書きを開いている（docs/25 §3）。
///
/// 盤面に建物が無いので `SelectedNode` では指せない——`LogicalId` で持つ。
#[derive(Resource, Default)]
pub struct SimOverrideTarget(pub Option<LogicalId>);

/// 入口の rps を打っている欄。
///
/// 画面で1つ——インスペクタは一度に1ノードしか出さない（`DetailScopeUi` と同じ判断）。
#[derive(Resource, Default)]
pub struct TrafficInput {
    /// どのノードの欄か。変わったら入れ直す（残すと前の建物の数字が出る）
    pub node: Option<NodeId>,
    /// 盤面の値から入れ直したときの字。盤面の値はほかの道（⚡・読み込み・取り込み）でも
    /// 変わるので、これと違えば入れ直す。値の写しは持たない——量の持ち主は盤面だけ
    filled: String,
    pub text: String,
    /// 直前の確定で出た理由（押しても何も起きないを防ぐ）
    pub error: Option<String>,
}

impl TrafficInput {
    /// このノードの欄として使う。選択か盤面の値が変わったときだけ入れ直す
    /// ——毎フレーム入れ直すと打ちかけの字が消え、入れ直さないと古い数字を書き戻せてしまう。
    pub fn focus(&mut self, node: NodeId, current: Option<TrafficSource>) {
        let board = match current {
            Some(t) => t.rps.to_string(),
            None => String::new(),
        };
        if self.node == Some(node) && self.filled == board {
            return;
        }
        self.node = Some(node);
        self.error = None;
        self.text = board.clone();
        self.filled = board;
    }
}

/// トークン量を打っている欄（docs/60 §3.1）。[`TrafficInput`] と同じ形で、欄は入力・出力の2つ。
#[derive(Resource, Default)]
pub struct TokenInput {
    pub node: Option<NodeId>,
    /// 盤面の値から入れ直したときの字（[`TrafficInput`] と同じ）。順に入力・出力
    filled: (String, String),
    pub input_text: String,
    pub output_text: String,
    /// 直前の確定で出た理由（押しても何も起きないを防ぐ）
    pub error: Option<String>,
}

impl TokenInput {
    /// このノードの欄として使う。入れ直すのは [`TrafficInput::focus`] と同じとき。
    pub fn focus(&mut self, node: NodeId, current: Option<sim_core::TokenUsage>) {
        // 未設定でも空欄にせず既定の値を見せる——空欄だと「0 トークン（無料）」に見える
        let t = current.unwrap_or(sim_core::TokenUsage::GAME_DEFAULT);
        let board = (
            t.input_per_request.to_string(),
            t.output_per_request.to_string(),
        );
        if self.node == Some(node) && self.filled == board {
            return;
        }
        self.node = Some(node);
        self.error = None;
        (self.input_text, self.output_text) = board.clone();
        self.filled = board;
    }

    /// 入れ直してから字が変わったか。数ではなく字で比べる——初期値と同じ数を「決定」で
    /// 指定することは、それとは別にできる。
    fn edited(&self) -> bool {
        self.input_text != self.filled.0 || self.output_text != self.filled.1
    }
}

/// HUD が SIMULATION 節を描くのに要るもの。`hud::ui` の引数を bevy の上限（16）内に
/// 収めるため、`IaCPanels` に入れ子で入れる。
#[derive(bevy::ecs::system::SystemParam)]
pub struct SimPanel<'w> {
    // 上書き（`SimOverrides`）はここに無い（docs/59 §18.10）——`ProjectWrite` が持つ。
    // 両方に持たせると、`cargo check` は通るのに起動時に落ちる（B0002）。
    /// 建物が無いリソースの窓を開いているか
    pub target: bevy::prelude::ResMut<'w, SimOverrideTarget>,
    /// rps の欄に打った字
    pub traffic: bevy::prelude::ResMut<'w, TrafficInput>,
    /// トークン量の欄に打った字（docs/60 §3.1）
    pub tokens: bevy::prelude::ResMut<'w, TokenInput>,
}

/// 盤面を置き換えるたびに落とす画面の状態（上書きそのものは別に落とす）。
/// 落とすのは [`crate::play::BoardReplaced`]——入場・読み込み・取り込み・読み直しのどれも通る。
#[derive(bevy::ecs::system::SystemParam)]
pub struct SimReset<'w> {
    pub target: bevy::prelude::ResMut<'w, SimOverrideTarget>,
    pub traffic: bevy::prelude::ResMut<'w, TrafficInput>,
    /// どちらの欄も `NodeId` を握る。置き換えると ID は振り直されるので、残すと同じ ID の
    /// 建物に、前の盤面で打ちかけた字が出る
    pub tokens: bevy::prelude::ResMut<'w, TokenInput>,
}

impl SimReset<'_> {
    pub fn clear(&mut self) {
        *self.target = SimOverrideTarget::default();
        *self.traffic = TrafficInput::default();
        *self.tokens = TokenInput::default();
    }
}

/// 入口の数として読めなかった理由。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrafficError {
    NotANumber,
    /// 0・負・NaN・無限。丸めない——0にしたいなら入口ごと外す（docs/25 §4）
    NotPositive,
}

impl std::fmt::Display for TrafficError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrafficError::NotANumber => write!(f, "数字を入れてください"),
            // 次にすることを言う（`EditError` と同じ方針）
            TrafficError::NotPositive => {
                write!(
                    f,
                    "0 より大きい数を入れてください（入力を止めるには、解除のボタンを押します）"
                )
            }
        }
    }
}

impl std::error::Error for TrafficError {}

/// 打った字を入口に変える（純関数）。
///
/// 妥当性は [`TrafficSource::is_valid`] の1本を通す（書き直すとシム側と2箇所になる）。
pub fn parse_rps(input: &str) -> Result<TrafficSource, TrafficError> {
    let rps: f64 = input.trim().parse().map_err(|_| TrafficError::NotANumber)?;
    let source = TrafficSource { rps };
    if source.is_valid() {
        Ok(source)
    } else {
        Err(TrafficError::NotPositive)
    }
}

/// この Role に入口を付けられるか（docs/25 §4）。
///
/// 受けられるかを決めるのはシムの側（[`sim_core::accepts_traffic`]）——画面が別表を持つと、
/// 欄が出ない／欄は出るのに効かない、がすぐ起きる。ここが持つのは理由の文言だけ。
///
/// 配るもの（`EventRouter`）の入口の条件は正本が決める（docs/56 §5.1）。判断の正本は
/// [`iac_core::rule::RouterEntry`] で、ここは画面の語彙へ写すだけ。`accepts_traffic` は
/// サービス単位なので、それだけでは空の規則にも入口の欄が出る。
pub use iac_core::rule::RouterEntry;

pub fn traffic_support(def: &sim_core::ServiceDef, router: RouterEntry) -> TrafficSupport {
    // サービス単位で訊く（docs/46 §10）——`Role::Cache` には CloudFront（外から叩ける）と
    // ElastiCache（VPC の中からしか叩けない）が同居するので、Role では決められない。
    // サービスへ先に訊く順序は番人 `the_entrance_is_decided_by_the_service_before_the_role`
    // （`tests/architecture/simulation.rs`）が位置で見張っている。
    // 配るものだけはここで返さない——「この規則がいま入口になるか」は正本が決める
    // （下の `EventRouter` の腕・docs/56 §5.1）。
    if sim_core::accepts_traffic(def) && def.role != Role::EventRouter {
        return TrafficSupport::Injectable;
    }

    // `_ =>` で畳まない——Role が増えたときに、理由を決めないまま既定へ倒れる
    // （`DiagnosticCode::severity` と同じ規律）
    match def.role {
        // docs/19 §10 の①収集（到着元キーの拡張）が要る
        Role::Serverless | Role::Compute => TrafficSupport::NotYet(
            "この建物に直接リクエストを送ることはできません。送る側の建物から線をつないでください",
        ),
        // 外部投入はイベント駆動（docs/14 順位6）で扱う
        Role::Queue => TrafficSupport::NotYet(
            "この建物に直接リクエストを送ることはできません。送る側の建物から線をつないでください",
        ),
        // 終端であって入口ではない
        Role::Database => TrafficSupport::Never("データ層は外部リクエストの入口になりません"),
        // ここへ来るのは「その Role だが入口ではないサービス」（ElastiCache 等）。
        // 「まだ」ではなく「そもそも」——AWS がそう作っている
        Role::Cache | Role::Storage | Role::LoadBalancer => {
            TrafficSupport::Never("このサービスは外部リクエストの入口になりません")
        }
        // モデルは終端（docs/60 §3.4）。呼ぶのはアプリのコードで、時刻で湧くものが無い
        Role::Inference => {
            TrafficSupport::Never("モデルの呼び出しは外部リクエストの入口になりません")
        }
        // 見張るものは入口にならない（docs/68 §2 ①）。鳴るきっかけは要求ではなく、
        // 盤面が出すメトリクスである
        Role::Observability => {
            TrafficSupport::Never("見張るものは外部リクエストの入口になりません")
        }
        // 配るものは条件つきで入口になる（docs/56 §5.1）——正本を読んで決まる。
        //
        // | `EventPattern` だけ | 手入力（上流が publish する量は人しか知らない） |
        // |---|---|
        // | `rate(...)` だけ | 式から導く——手入力させない |
        // | 両方 | 手入力も要る（加算される） |
        // | `cron(...)` | 導出できない——0 にしない（「動かない」という嘘） |
        // | どちらも無い | 手入力でも動かせない（何にも反応しない規則） |
        //
        // 同じ Role でも SNS は入口にならない（publish はアプリコードで、CFn に現れない・
        // docs/57）。`accepts_traffic` はサービス単位なので、そちらで分ける。
        Role::EventRouter if !sim_core::accepts_traffic(def) => {
            TrafficSupport::Never("このサービスは外部リクエストの入口になりません")
        }
        // 止まっている規則には入口の欄を出さない（docs/62 §4）——打った数が1件も効かない
        // （`hand_events_enabled` が false）。設定値は残り、`State` を戻せば元の値で動く
        Role::EventRouter if router.disabled => {
            TrafficSupport::Never("止めてあります（設定はそのまま残ります）")
        }
        Role::EventRouter => match (router.schedule, router.has_pattern) {
            // 式が読めて、パターンも在る——両方が独立に発火するので手入力も受ける
            (Some(s), true) if s.rps().is_some() => TrafficSupport::Injectable,
            // 式だけ——量は正本から来る
            (Some(s), false) if s.rps().is_some() => TrafficSupport::FromSource,
            // 読めない式（`cron` / 壊れた式）——パターンが在れば手入力はできる
            (Some(_), true) => TrafficSupport::Injectable,
            (Some(_), false) => TrafficSupport::NotYet(
                "スケジュール式から量を出せません（パターンを書けば手で入れられます）",
            ),
            (None, true) => TrafficSupport::Injectable,
            // `Never` にする——手入力でも動かせない（docs/56 §6 の診断も出る）
            (None, false) => TrafficSupport::Never(
                "何にも反応しない規則です（パターンかスケジュールが要ります）",
            ),
        },
    }
}

/// 入口を付けられるか、まだ付けられないか、そもそも付けないか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrafficSupport {
    /// v1 の tick の段が受けられる
    Injectable,
    /// 量は正本から来る（`Rule.ScheduleExpression` の `rate(...)`・docs/56 §5.1）。手入力させない。
    /// 入口ではある（量が別の口から入るだけ）ので `Never` と混ぜない
    FromSource,
    /// 器は在るが、シムの段がまだ受けられない
    NotYet(&'static str),
    /// 入口にしない。設計上の理由のほか、「いまは入口にならない」（`State: DISABLED` の規則）
    /// も含む——画面ですること（欄を出さない）が同じなので分けず、理由は文言が言う
    Never(&'static str),
}

/// 入口の呼び方（docs/25 §4 の UI契約）。
///
/// LB は「このLBへの入力」と書かない——実装はプール（`per_lb = lb_inflow / lbs.len()`）で、
/// 1台に付けたつもりの入力は他の LB にも分配され、その1台を止めても消えない。
/// 言葉を実装に合わせてあるので、per-LB 分離を入れるならこの文言も変える。
///
/// `_ =>` で畳まない——Role を足した人が呼び方を決めないまま通るのを止める。
pub fn inflow_label(role: Role) -> &'static str {
    match role {
        Role::LoadBalancer => "LBグループへの入力",
        // 配る量（docs/56）——受けた出来事の数であって、要求の数ではない
        Role::EventRouter => "規則へ届いた出来事",
        // 呼ばれた数（docs/60）——要求の数ではない（1要求で何度も呼べる）。
        // トークン量は別に持つので、ここは回数だけ
        Role::Inference => "モデルへの呼び出し",
        // 見張るものに流入は無い（docs/68 §2 ⑥）。「0 rps」と出すと「測って 0 だった」と読める
        Role::Observability => "入力はありません",
        Role::Cache
        | Role::Storage
        | Role::Compute
        | Role::Serverless
        | Role::Queue
        | Role::Database => "この建物への入力",
    }
}

/// その入口の単位（docs/66 §5 の決めること1）。
///
/// [`inflow_label`] の真下に置く——呼び方と単位は同じ判断で、離すと片方だけ直した日にずれる。
/// 足し算させないための単位で、要求毎秒と出来事毎秒と呼び出し毎秒は総覧で節を分けて出す。
///
/// `_ =>` で畳まない——Role を足した人が単位を決めないまま通るのを止める。
pub fn inflow_unit(role: Role) -> &'static str {
    match role {
        // 配る量——受けた出来事の数であって、要求の数ではない（docs/56）
        Role::EventRouter => "出来事/秒",
        // 呼ばれた数——要求の数ではない（1要求で何度も呼べる・docs/60）
        Role::Inference => "呼び出し/秒",
        // 単位が無い（docs/68 §2 ⑥）——`件/秒` を借りない
        Role::Observability => "",
        Role::LoadBalancer
        | Role::Cache
        | Role::Storage
        | Role::Compute
        | Role::Serverless
        | Role::Queue
        | Role::Database => "件/秒",
    }
}

/// SIMULATION CAPACITY に出すもの（egui の外の純関数で組む）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapacityView {
    pub logical_id: LogicalId,
    /// ゲーム内サービスID。`None` なら上書きの当てようが無い
    /// （主リソースでない・カタログに無い型）
    pub service: Option<String>,
    /// いま宣言されている上書き。カタログに在るとは限らない——
    /// 解決は [`crate::iac::projection::effective_variant`] の仕事で、ここは字面を持つだけ
    pub declared: Option<String>,
    /// 指名できる variant（カタログの並び順）。自由入力は無い（docs/25 §6）
    pub choices: Vec<String>,
    /// このミッションでは型を変えられない理由（docs/71 R2-4）。`Some` なら指名させない
    pub refused: Option<String>,
    /// 設計図だけから決まるタイプ。設計図に無いリソースは `None`
    pub design: Option<Placement>,
}

impl CapacityView {
    /// 上書きを指名できるか。
    pub fn can_override(&self) -> bool {
        !self.choices.is_empty()
    }

    /// 宣言された上書きがカタログに在るか。在らなければ診断が出ている——
    /// ここでは「選び直せる」ことだけを示す。
    pub fn declared_is_usable(&self) -> bool {
        self.declared
            .as_ref()
            .is_some_and(|d| self.choices.iter().any(|c| c == d))
    }

    /// 指定を外すと建物が盤面から降りるか（docs/25 §8.5）——設計図のタイプだけでは建物が出ない。
    pub fn leaves_when_cleared(&self) -> bool {
        self.declared_is_usable() && matches!(self.design, Some(Placement::Unplaced { .. }))
    }
}

/// このリソースの SIMULATION CAPACITY を組む（純関数）。
///
/// サービスIDは正本の型から引く（[`iac_core::relation::primary_service_of`]）——
/// 建物が無いリソースにも要るので、盤面の `ServiceRef` からは引けない。
pub fn capacity_view(
    document: Option<&IaCDocument>,
    logical_id: &LogicalId,
    overrides: &SimOverrides,
    catalog: &Catalog,
    // 変更処理（`project::apply_sim_override`）と同じ規則を見る
    rule: crate::play::project::TuneRule<'_>,
) -> CapacityView {
    let service = document
        .and_then(|d| d.resources.get(logical_id))
        .and_then(|r| iac_core::relation::primary_service_of(iac_core::plan::PROVIDER, &r.cfn_type))
        .map(str::to_string);
    // 候補はそのサービスの variant だけ——`effective_variant` はそのサービスの中で
    // 解決するので、別のサービスの型を並べても解決できない
    let choices = service
        .as_deref()
        .and_then(|s| catalog.service(s))
        .map(|def| def.variants.iter().map(|v| v.id.clone()).collect())
        .unwrap_or_default();
    CapacityView {
        logical_id: logical_id.clone(),
        refused: service.as_deref().and_then(|s| rule.refusal(s)),
        service,
        declared: overrides.variant_of(logical_id).map(str::to_string),
        choices,
        design: document
            .and_then(|d| d.resources.get(logical_id))
            .map(|r| plan_resource(logical_id, r, catalog).placement),
    }
}

/// 設計図のタイプを1行で言う（純関数）。書かれていなければ、既定を使っていることまで言う。
fn design_type_line(placement: &Placement) -> String {
    match placement {
        Placement::Placeable {
            variant, origin, ..
        } => {
            let unset: Vec<&str> = match origin {
                VariantOrigin::FromProperties(parts) => parts
                    .iter()
                    .filter_map(|p| match p {
                        PropertyOrigin::Unset { property } => Some(*property),
                        PropertyOrigin::Written { .. } => None,
                    })
                    .collect(),
                VariantOrigin::NoSuchSettingInCfn { .. }
                | VariantOrigin::NotFollowedFromReferences { .. } => {
                    return format!("{variant}（この設計図では決まらないため既定）");
                }
            };
            if unset.is_empty() {
                variant.clone()
            } else {
                format!("{variant}（{} が書かれていないため既定）", unset.join("・"))
            }
        }
        Placement::Unplaced { reason } => reason.to_string(),
    }
}

/// 予測用の指定が、書き出す設計図を変えないこと
const ONLY_FORECAST: &str = "ここで変わるのはゲーム内の予測だけです。書き出す設計図は変わりません";
/// 指定をやめる（設計図から決まるタイプへ戻す）
const USE_THE_DESIGN: &str = "設計図の値を使う";

/// SIMULATION CAPACITY（docs/25 §6）——導出のままか、カタログの variant を指名するか。
///
/// `running` はいま盤面の建物が動いている型。建物が無ければ `None`。
///
/// 右インスペクタからも診断の行から開いた窓からも、通るのはこの関数だけ（docs/25 §3）。
pub fn capacity_section(
    ui: &mut egui::Ui,
    view: &CapacityView,
    running: Option<&str>,
    out: &mut Vec<SimEdit>,
) {
    ui.label(format!("リソース: {}", view.logical_id.as_str()));
    // 選ぶ前に読める所へ出す（2026-12-24 UI チェック 05）——後ろだと、選んだ性能が書き出されると読める
    ui.weak(ONLY_FORECAST);
    if let Some(design) = &view.design {
        ui.label(format!("設計図のタイプ: {}", design_type_line(design)));
    }
    match (running, &view.declared) {
        (Some(variant), Some(_)) if view.declared_is_usable() => {
            ui.label(format!("予測に使うタイプ: {variant}（ここで指定）"))
        }
        (Some(variant), _) => {
            ui.label(format!("予測に使うタイプ: {variant}（設計図から自動設定）"))
        }
        // 在るふりをしない——建物が無いことは診断が言っているので、ここは事実だけ
        (None, _) => ui.weak("予測に使うタイプ: なし（建物は出ていません）"),
    };
    if let Some(why) = &view.refused {
        // 変えられない理由を言う（docs/71 R2-4）。作者の決めた導出へ戻す道は残す
        ui.weak(why);
        if view.declared.is_some() && ui.button(USE_THE_DESIGN).clicked() {
            out.push(SimEdit::ClearVariant {
                logical_id: view.logical_id.clone(),
            });
        }
        return;
    }
    if !view.can_override() {
        // 黙って空欄にしない——「上書きできない」ことも情報である
        ui.weak(match &view.service {
            Some(service) => format!("{service} には、選べるタイプがありません"),
            None => "予測に使えるタイプがゲームにありません".to_string(),
        });
        return;
    }
    // 指名する（自由入力にしない・docs/25 §6）
    for choice in &view.choices {
        let picked = view.declared.as_deref() == Some(choice.as_str());
        if ui.selectable_label(picked, choice).clicked() && !picked {
            out.push(SimEdit::SetVariant {
                logical_id: view.logical_id.clone(),
                variant: choice.clone(),
            });
        }
    }
    if view.leaves_when_cleared() {
        ui.weak("この指定を外すと、建物は盤面から消えます（設計図には残ります）");
    }
    // 戻せる道を必ず出す（2026-08-06 利用者指摘）——無いと上書きで出した建物を降ろせない
    if ui
        .add_enabled(view.declared.is_some(), egui::Button::new(USE_THE_DESIGN))
        .clicked()
    {
        out.push(SimEdit::ClearVariant {
            logical_id: view.logical_id.clone(),
        });
    }
    if view.declared.is_some() && !view.declared_is_usable() {
        // 理由は診断が言う（docs/24 §2）。ここは選び直せることだけを示す
        ui.weak("指定したタイプがゲームの一覧にありません。選び直してください");
    }
}

/// SIMULATION INPUTS（docs/25 §4）——この入口への外部到着 rps。
///
/// port / protocol と消費プロファイルは v1 で持たない（docs/25 §4）——先に入れると
/// 「論理ラベルなのに疎通判定だ」と読まれる害が大きい。
#[allow(clippy::too_many_arguments)]
pub fn inputs_section(
    ui: &mut egui::Ui,
    node: NodeId,
    def: &sim_core::ServiceDef,
    // 正本から読んだ入口の条件（docs/56 §5.1）——配るもの以外では既定
    router: RouterEntry,
    current: Option<TrafficSource>,
    // シナリオの需要が入るなら、いちばん多いときの量（`simulation::entrance::demand_peak_at`）
    demand: Option<f64>,
    input: &mut TrafficInput,
    out: &mut Vec<SimEdit>,
) {
    // 呼び方は Role、受けられるかはサービスで決まる（別の判断）
    ui.label(inflow_label(def.role));
    match traffic_support(def, router) {
        TrafficSupport::NotYet(why) | TrafficSupport::Never(why) => {
            // 欄を出さない——押しても効かない欄を並べると、壊れているように見える
            ui.weak(why);
            // 式が在るなら、その1行も出す（`cron` なのか綴りが違うのか、が分からないと直せない）
            if let Some(s) = router.schedule {
                ui.weak(s.note());
            }
            return;
        }
        // 量は正本から来る（`rate(...)`）——欄を出さず、読んだ結果を出す
        TrafficSupport::FromSource => {
            if let Some(s) = router.schedule {
                ui.label(s.note());
                if let Some(rps) = s.rps() {
                    ui.weak(format!("= {rps:.6}件/秒（設計図のスケジュールから）"));
                }
            }
            ui.weak("※ 量は設計図の式で決まります（手では入れません）");
            return;
        }
        TrafficSupport::Injectable => {}
    }
    // 手入力と式は足される（docs/56 §5.1）——書かないと「入れた数と違う」と読まれる
    if let Some(s) = router.schedule
        && s.rps().is_some()
    {
        ui.weak(format!("＋ 設計図のスケジュール: {}", s.note()));
    }
    input.focus(node, current);
    // 需要が入る建物は、量を足さなくても入口（docs/61 §3.4）。足すことと、足したものを外すことが
    // 分かる字にする——「入口にする」だと、まだ入口ではないように読める
    if let Some(peak) = demand {
        let peak = crate::play::simulation::observed::quantity(peak);
        ui.label(format!(
            "シナリオの需要がここに入ります（最大 {peak}件/秒）"
        ));
    }
    match (current, demand) {
        (Some(t), Some(_)) => {
            ui.label(format!("上乗せ: {}件/秒", t.rps));
        }
        (Some(t), None) => {
            ui.label(format!("基本の入力: {}件/秒", t.rps));
        }
        (None, Some(_)) => {}
        (None, None) => {
            ui.weak("入口に設定していません");
        }
    }
    ui.horizontal(|ui| {
        ui.label("毎秒のリクエスト数");
        // 幅を宣言する——しないと欄が利用可能幅を全部取り、同じ行のボタンがパネルの外へ出る
        ui.add(egui::TextEdit::singleline(&mut input.text).desired_width(120.0));
    });
    ui.horizontal(|ui| {
        let typed = parse_rps(&input.text);
        // 同じ値なら押せなくする。読めない字は押せるままにする——押すと理由が出る
        let same = current.is_some() && typed.ok() == current;
        let label = match (current, demand) {
            (Some(_), _) => "入力を更新",
            (None, Some(_)) => "入力を上乗せ",
            (None, None) => "入口にする",
        };
        if ui.add_enabled(!same, egui::Button::new(label)).clicked() {
            match typed {
                Ok(traffic) => {
                    input.error = None;
                    out.push(SimEdit::SetTraffic {
                        node,
                        traffic: Some(traffic),
                    });
                }
                // 黙って捨てない・黙って書かない（`edit::respond` と同じ）
                Err(e) => input.error = Some(e.to_string()),
            }
        }
        let clear = match demand {
            Some(_) => "上乗せを解除",
            None => "入口の設定を解除",
        };
        if ui
            .add_enabled(current.is_some(), egui::Button::new(clear))
            .clicked()
        {
            input.error = None;
            input.text.clear();
            out.push(SimEdit::SetTraffic {
                node,
                traffic: None,
            });
        }
    });
    if let Some(e) = &input.error {
        ui.weak(e);
    }
    ui.weak("シミュレーション上の負荷に加算されます（設計図には書きません）");
}

/// 右インスペクタの SIMULATION 節（docs/14 §2.4 の表）。
///
/// `Properties` とは別の節として並べる（モジュールの説明を参照）。
// 節へ配るだけの引数の列。束ねると、各節が受け取るものが
// 画面の都合の構造体に隠れて「何を触れるか」が読めなくなる
#[allow(clippy::too_many_arguments)]
pub fn sections(
    ui: &mut egui::Ui,
    view: &CapacityView,
    node: NodeId,
    // Role ではなくサービス定義——入口になれるかは Role では決まらない（docs/46 §10）
    def: &sim_core::ServiceDef,
    // 正本から読んだ入口の条件（docs/56 §5.1）
    router: RouterEntry,
    running: &str,
    traffic: Option<TrafficSource>,
    demand: Option<f64>,
    input: &mut TrafficInput,
    tokens: Option<sim_core::TokenUsage>,
    token_input: &mut TokenInput,
    out: &mut Vec<SimEdit>,
) {
    egui::CollapsingHeader::new("予測に使うタイプ")
        .id_salt("sec_sim_capacity")
        .show(ui, |ui| capacity_section(ui, view, Some(running), out));
    egui::CollapsingHeader::new("想定の入口")
        .id_salt("sec_sim_inputs")
        .show(ui, |ui| {
            inputs_section(ui, node, def, router, traffic, demand, input, out)
        });
    // モデルを呼ぶものだけ（docs/60 §3.1）。他のサービスには節ごと出さない
    if def.role == sim_core::Role::Inference {
        egui::CollapsingHeader::new("1回あたりのトークン量")
            .id_salt("sec_sim_tokens")
            .default_open(true)
            .show(ui, |ui| tokens_section(ui, node, tokens, token_input, out));
    }
}

/// 1呼び出しあたりのトークン量の欄（docs/60 §3.1）。
///
/// 既定は AWS の事実ではなく「ゲームの初期仮定」なので、画面にそう書く（§3.1.1）。
pub fn tokens_section(
    ui: &mut egui::Ui,
    node: NodeId,
    current: Option<sim_core::TokenUsage>,
    input: &mut TokenInput,
    out: &mut Vec<SimEdit>,
) {
    input.focus(node, current);
    ui.weak("プロンプトの長さは AWS の設定ではないので、CFn には書かれません。");
    let mut left = false;
    ui.horizontal(|ui| {
        ui.label("入力");
        left |= ui
            .add(egui::TextEdit::singleline(&mut input.input_text).desired_width(80.0))
            .lost_focus();
    });
    ui.horizontal(|ui| {
        ui.label("出力");
        left |= ui
            .add(egui::TextEdit::singleline(&mut input.output_text).desired_width(80.0))
            .lost_focus();
    });
    // 欄を移るだけでは決めない——触っただけで「未保存」になり、何を保存するのか分からない
    let mut commit = left && input.edited();
    if left && !commit {
        input.error = None;
    }
    if current.is_none() {
        // 既定で動いていることを言う——打っていないのに値が出ている理由
        ui.weak("ゲームの初期値を使用中（AWS の値ではありません）");
    }
    let mut reset = false;
    ui.horizontal(|ui| {
        if ui.button("決定").clicked() {
            commit = true;
        }
        if ui.button("ゲームの初期値に戻す").clicked() {
            reset = true;
        }
    });
    // 押した結果を決めるのは純関数 `token_commit`
    match token_commit(commit, reset, &input.input_text, &input.output_text) {
        TokenCommit::Nothing => {}
        TokenCommit::Reset => {
            input.node = None; // 次のフレームで入れ直す
            input.error = None;
            out.push(SimEdit::SetTokens { node, tokens: None });
        }
        TokenCommit::Set(t) => {
            input.error = None;
            out.push(SimEdit::SetTokens {
                node,
                tokens: Some(t),
            });
        }
        TokenCommit::Failed(why) => input.error = Some(why),
    }
    if let Some(why) = &input.error {
        ui.colored_label(egui::Color32::from_rgb(220, 90, 90), why);
    }
}

/// 押した結果、何をするか。
#[derive(Debug, Clone, PartialEq)]
pub enum TokenCommit {
    /// 何も起きない
    Nothing,
    /// 既定へ戻す（外すのではない——モデルは必ずトークンを使う）
    Reset,
    Set(sim_core::TokenUsage),
    /// 打った字が数にならなかった理由
    Failed(String),
}

/// 「ゲームの初期値に戻す」が「確定」に勝つ（純関数）。
///
/// 欄からボタンへ移ると、同じフレームで `lost_focus()` も立つ——両方を積むと
/// `None` のあとに `Some(打った値)` が乗り、初期値に戻したのに直前の入力が残る。
pub fn token_commit(commit: bool, reset: bool, input: &str, output: &str) -> TokenCommit {
    if reset {
        return TokenCommit::Reset;
    }
    if !commit {
        return TokenCommit::Nothing;
    }
    match parse_tokens(input, output) {
        Ok(t) => TokenCommit::Set(t),
        Err(why) => TokenCommit::Failed(why),
    }
}

/// 打った字面をトークン量にする。丸めない——直すのは打った人である。
fn parse_tokens(input: &str, output: &str) -> Result<sim_core::TokenUsage, String> {
    let one = |text: &str, name: &str| -> Result<f64, String> {
        let v: f64 = text
            .trim()
            .parse()
            .map_err(|_| format!("{name}は数で入れてください（{text:?}）"))?;
        if !v.is_finite() || v < 0.0 {
            return Err(format!("{name}は0以上の数にしてください（{v}）"));
        }
        Ok(v)
    };
    Ok(sim_core::TokenUsage {
        input_per_request: one(input, "入力")?,
        output_per_request: one(output, "出力")?,
    })
}

/// 建物が無いリソースの上書きを開く窓（docs/25 §3）。
///
/// 診断の行から開く道で、中身は右インスペクタと同じ [`capacity_section`]。
/// インスペクタは `SelectedNode` に紐づくので、建物が無いぶんは窓で出す。
pub fn override_window(
    ctx: &egui::Context,
    target: &mut Option<LogicalId>,
    view: &CapacityView,
    running: Option<&str>,
    out: &mut Vec<SimEdit>,
) {
    let mut open = true;
    // 押した印だけ立てる——窓を描いている最中に開閉の状態を書き換えない
    let mut closing = false;
    egui::Window::new("予測に使うタイプを選ぶ")
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(ctx, |ui| {
            capacity_section(ui, view, running, out);
            closing = ui.button("閉じる").clicked();
        });
    if !open || closing {
        *target = None;
    }
}
