//! 診断と報せ（docs/24）。表示の契約を1か所で持つ層。
//!
//! - 状態の表明＝診断（[`Diagnostic`]）は「いまも成り立っていること」で、いまの事実から毎回作り直す。
//!   一過性のイベント＝報せ（[`notice`]）は「起きたこと」で、出て消える。状態を報せのように
//!   （畳める節の中・流れるスクロールの下に）置くと、読む時機を選べず画面から消える。
//! - 低層の Report は置き換えない。`iac_core` / `sim_core` の語彙はそのまま残し、UI 境界で
//!   ここへ変換する——低層へ severity・code・表示文言を持ち込まない（docs/03 §1 の分離原則）。
//!   文言は各 Report の純関数（`UnresolvedReservation::line` 等）の字面をそのまま使う。
//! - 色はここに書かない（docs/24 §8）。severity ごとの見た目は [`DiagnosticStyle`] が持ち、
//!   このモジュールに `from_rgb` が現れないことを番人が見ている。

pub mod notice;
pub mod style;

use bevy_egui::egui;
use iac_core::LogicalId;
use sim_core::NodeId;

use crate::iac::projection::{ReservationKind, ReservationReport};
use crate::play::design::document::IaCState;
use crate::play::diagnostics::style::DiagnosticStyle;

/// 重さの3段（docs/24 §3）。「直してください」を基準にしない——正本とシムのずれは常態
/// （docs/22 §4.2 決定8）で、相違は Affects であってエラーではない。
///
/// 並び順に使うので宣言順が重い順。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// プレイヤーの意図した進行（走らせる・書き出す）が実際に止まっている
    Blocking,
    /// 進みはするが、結果が見た目の設定と変わる
    Affects,
    /// 進行にも結果にも効かないが、知らずにいると誤読する
    Info,
}

/// 何に関わる診断か（見出しに出す分類）。重さ（[`Severity`]）とは別——「止まる」だけでは、
/// 実行・書き出し・達成のどれが止まるのか分からない（2026-12-24 UI チェック 10）。
///
/// 宣言順がそのまま見出しの並び順。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bearing {
    /// 実行できない
    Run,
    /// ファイルに書き出せない
    Export,
    /// この依頼の達成条件を満たせない
    Goal,
    /// 予測の数字が設計図のとおりにならない
    Forecast,
    /// ゲームの中では困らないが、書き出して AWS で使うときに効く
    Aws,
    /// どれも妨げない
    Note,
}

impl Bearing {
    pub fn label(self) -> &'static str {
        match self {
            Bearing::Run => "実行できません",
            Bearing::Export => "書き出せません",
            Bearing::Goal => "達成条件を満たせません",
            Bearing::Forecast => "予測への影響",
            Bearing::Aws => "AWS で使うときの注意",
            Bearing::Note => "参考",
        }
    }
}

/// 何についての診断か（docs/24 §3）。
///
/// 宣言順が対象の昇順（`Global` → `NodeId` → `LogicalId` → プロパティ名）で、並び順の最後の決め手になる。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// 盤面全体・書き出し全体
    Global,
    /// 盤面の建物
    Node(NodeId),
    /// 正本のリソース。盤面に建物が無いものも指せる——`InstanceType: p4d.24xlarge` は
    /// そもそも置けないので `NodeId` が無い
    Resource(LogicalId),
    /// プロパティ1行（論理ID・プロパティ名）
    Property(LogicalId, String),
}

/// 事実の名前（docs/24 §5 のコード表）。作った関数の名前ではない——取り込み経由でも
/// 編集経由でも `(VariantUndecidable, Resource("Web1"))` は同じ1件。
///
/// この宣言順がそのまま [`DiagnosticCode::rank`] で、コード表の掲載順と1対1。新しい code は
/// 表のどこへ入れるかを決めてからここへ挿す（順位を別表に持つと必ず食い違う）。
///
/// 粒度は設定の族（kind）単位で、reason 単位ではない。同一対象・同一設定に同時に成り立つ
/// reason は1つなので、reason を同一性に入れても重複排除は変わらず、コード表だけ肥大する
/// （reason の詳細は `message` と `source` が保つ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticCode {
    /// 予約合計がアカウント枠を超え、tick 前に止まっている（器: `run::config_problems`。移すのは docs/24 段5）
    ReservationOverAccount,
    /// 秘密の本文を落としたので書き出せない（器: `IaCState::losses`）
    ExportBlockedBySecrets,
    /// セーブに入れなかった値が在るので書き出せない（器: `IaCState::omitted`）
    ExportBlockedByOmitted,
    /// 宣言したシムの上書きがカタログに無い（器: `ReservationReport::rejected_overrides`）。
    ///
    /// `VariantUndecidable` より上に置く（docs/25 §8.4）。同じリソースに両方立つことがあり、
    /// 上から直せば次が繰り上がる——カタログに在る型を選び直せば、上書きが効いて建物が出るので
    /// variant のほうも消える。逆は無い。
    SimOverrideRejected,
    /// 正本から `variant` を決められない＝シムは別の設定で動いている
    /// （器: `ReservationReport`(kind=Variant) の1本。`BuildReport::not_placed` は件数と過去形の
    /// 記録だけを持ち、現在形の主張はここからしか出ない）
    VariantUndecidable,
    /// `ReservedConcurrentExecutions` を上限へ解決できない（器: `ReservationReport`）
    ReservedNotProjected,
    /// `ProvisionedConcurrentExecutions` を上限へ解決できない（同）
    ProvisionedNotProjected,
    /// `Timeout` を射影できない（同）
    TimeoutNotProjected,
    /// `EphemeralStorage.Size` を射影できない（同）
    EphemeralStorageNotProjected,
    /// 台数の範囲を正本から採れず、カタログの既定で動いている（docs/43 段3）。
    ///
    /// 「効いていない」ではない——動いてはいるが、正本の値ではない。要約（PERFORMANCE 節）は
    /// 常時「カタログ既定」と出るので、ここが担うのは「なぜ戻したか」だけ。
    UnitRangeNotProjected,
    /// 書き出せるが CloudFormation で有効化できない（器: `ExportReport::blocks_activation`。docs/24 段5）
    ActivationBlocked,
    /// 必須プロパティが欠けている（器: `inspector::missing_required`。docs/24 段5）
    MissingRequired,
    /// 未接続の建物。生産者は居ない——足さないと決め、バッジで伝える（docs/50 §4.2.3・`UnconnectedBadge`）
    NotConnected,
    /// 時刻駆動のジョブの宛先が盤面に居ない（器: [`crate::play::design::jobs::resolve`]）。
    ///
    /// 黙って別のノードへ向けない（docs/66 の決めること3）ので、そのジョブは走らない。言わないと
    /// 「バッチが動いていない」が理由なしで起きる。`Affects`——走行は進み、消えるのはそのジョブだけ。
    JobTargetMissing,
    /// DB へ到達する経路が無い（器: [`sim_core::workers_without_db_path`]・docs/49 §4）。
    ///
    /// `NotConnected` の1つ下——まったく繋がっていない建物のほうが基本的な誤りで、繋いだ次に
    /// こちらが繰り上がる（docs/24 §5）。
    ///
    /// `Affects`——走行は進み、可用性も P95 も予算も基準内に出る。変わるのは達成判定だけ
    /// （`clear.require_db_path`）。これが無いと「数値は全部緑なのにクリアにならない」理由が画面に出ない。
    ///
    /// 要求していないミッション（サンドボックス・M3・M4）では出さない——DB を使わない構成が
    /// 正常な場に警告を出すと、本物の欠落が埋もれる（`VpcUnresolved` と同じ判断）。
    DbPathMissing,
    /// VPC を決められない（器: `iac_core::vpc_reach::unresolved`・docs/28 §4.9）。
    ///
    /// `SubnetId` / `Subnets` / `VpcConfig.SubnetIds` を持っているのに参照が追えない・複数の VPC に
    /// 辿り着く。`Affects`——所属も到達判定も決まらないので、配線の可否と囲いの見え方に効く。
    ///
    /// VPC に属さないのが正常なもの（素の Lambda・S3）は対象外——正常な構成に警告が出続けると
    /// 本物の欠落が埋もれる。
    VpcUnresolved,
    /// 規則が思ったとおりに配らない（器: `iac_core::rule::rule_problems`・docs/56 §6）。
    ///
    /// 4つの事実（何にも反応しない／配る先が無い／式から量を出せない／スケジュールをカスタムバスに
    /// 載せている）を1つの code にまとめ、理由は `message`（`RuleProblem::note`）が言う。1つの規則に
    /// 同時に立つ（空の規則は「反応しない」と「配り先が無い」が必ず両方）ので、分けると同じ建物に
    /// 何行も並ぶ。
    ///
    /// `Affects`——建っているのに何も配らず、走行は止まらないので、言わないと「動いているはず」と
    /// 読まれる。置いた直後は言わない（docs/55 §5.2.3）——置いた瞬間は必ず空で、常に鳴る警告になる。
    RuleDoesNotDeliver,
    /// Group を指していないので、AWS 側の既定 DB subnet group に依存する（docs/20 §1.8）。
    ///
    /// 「必須が欠けている」ではない——`DBSubnetGroupName` は CloudFormation の必須項目ではなく、
    /// テンプレートは正しく書き出しも止まらない（`MissingRequired` とは別物）。ただし既定が無い環境では
    /// デプロイに失敗する。
    ///
    /// 意味だけなら `Info` だが、`Info` は「対象のそばに出す」前提で要約には出ない
    /// （docs/64 段A の `OrphanGroup` と同じ穴）。盤面は普通の DB に見えるのに書き出したものは
    /// 環境依存なので、「見た目と結果が違う」の側（`Affects`）で数える。
    DbSubnetGroupDefaulted,
    /// どの RDS からも参照されていない Group が残っている（docs/64 段A）。
    ///
    /// ノードに結ばれていないので建物の撤去では消えず、`NETWORK_PARTS` でもないので
    /// `NetworkOp::Delete` の対象でもない——消す手段が無いまま書き出しに残り続ける。
    ///
    /// `Affects`——盤面には何も無いのに、書き出しにはリソースが在る。`Info` にすると、
    /// `Scope::Resource` は建物が無いのでインスペクタに出ず、`summary` も `Info` を外すので、
    /// どこにも出ない診断になる。
    OrphanGroup,
    /// 規則が止まっている（`State: DISABLED`・器は `RuleDoesNotDeliver` と同じ）。
    ///
    /// `Info`——意図して止めることが在るので誤りではないが、盤面では動いている規則と見分けが
    /// 付かないので言う。`RuleDoesNotDeliver` と分けたのは severity が違うため（同じ code にすると、
    /// 正当な設定が警告の色で出る）。
    RuleDisabled,
    /// トピックが思ったとおりに配らない（器: `iac_core::topic::topic_problems`・docs/57 §6）。
    ///
    /// `RuleDoesNotDeliver` と分けた——同じ「配るもの」だが、規則は `Targets` を書き足し、
    /// トピックは購読（別のリソース）を足す。1つの code だと message を読むまでどちらを直すか分からない。
    ///
    /// `Affects`（`RuleDoesNotDeliver` と同じ立場）。置いた直後は言わない——`Topic` にも必須が
    /// 1つも無いので、置いた瞬間は必ず「購読が無い」。
    TopicDoesNotDeliver,
    /// 購読先が盤面の外だけ（器は上と同じ・docs/57 §6）。
    ///
    /// `Info`——実物では正しく配信されるので誤りではないが、線が1本も出ないので、黙っていると
    /// 「取り込みが壊れている」と読まれる。`RuleDisabled` と同じく、正当な設定を警告の色で出さない。
    TopicDeliversOffBoard,
    /// S3 の公開ブロック設定に無効な項目がある。正当な構成でエラーではない（判定: `inspector::public_access`）
    PublicAccessOpen,
    /// モデルを呼んでいるのにトークン量が 0（器: `Node::tokens`・docs/60 §3.1）。
    ///
    /// `Affects`——走行は進むが料金が1円も出ず、この盤面でいちばん高くつくはずのものが
    /// いちばん安く見える。0 は正当な入力（入力だけで出力が無い構成が在りうるので
    /// `TokenUsage::is_valid` は 0 を通す）なので `Blocking` にはしない。
    ///
    /// 置いた直後は言わない——既定は 1,000 / 500 なので、0 になるのは人が打ったときだけ。
    ModelChargesNothing,
    /// 見張るものの出来事を受ける規則が無い
    /// （器: `iac_core::rule::alarm_problems`・[docs/68](../../../../../docs/68-cloudwatch.md) §2 ⑦）。
    ///
    /// `Affects`——走行も書き出しも止まらないが、鳴っても何も起きない。`Blocking` にしない
    /// （2026-09-08 利用者決定）。
    ///
    /// 文言は EventBridge 経路に限った言い方にしてある（`AlarmProblem::note`）——「誰も受けて
    /// いません」だと `AlarmActions` の直接経路を誤って「受け手なし」と呼ぶ。
    /// `RuleDoesNotDeliver` と分けたのは直す場所が違うため（あちらは `Targets` を書き足し、
    /// こちらは規則そのものを作る）。
    AlarmNotDelivered,
    /// 有効だが、このシミュレーションの対象外の経路が在る（器は上と同じ・docs/68 §2 ⑦）。
    ///
    /// `Info`——実物では届くので誤りではなく、こちらが追っていないだけ（台帳の 🔨 と同じ立て方）。
    /// それでも言うのは、`AlarmActions` を書いた人が「書いたのに何も起きない」と読むから。
    AlarmPathOutOfScope,
}

impl DiagnosticCode {
    /// この事実の重さ。コード表が1対1で決めているので、診断が個別に持たない。
    ///
    /// 腕をまとめない——`_ =>` で畳むと、新しい code を足したときに重さを決めないまま既定へ倒れる。
    pub fn severity(self) -> Severity {
        match self {
            DiagnosticCode::ReservationOverAccount
            | DiagnosticCode::ExportBlockedBySecrets
            | DiagnosticCode::ExportBlockedByOmitted => Severity::Blocking,
            DiagnosticCode::SimOverrideRejected
            | DiagnosticCode::VariantUndecidable
            | DiagnosticCode::ReservedNotProjected
            | DiagnosticCode::ProvisionedNotProjected
            | DiagnosticCode::TimeoutNotProjected
            | DiagnosticCode::EphemeralStorageNotProjected
            | DiagnosticCode::UnitRangeNotProjected
            | DiagnosticCode::ActivationBlocked
            | DiagnosticCode::MissingRequired
            | DiagnosticCode::NotConnected
            | DiagnosticCode::JobTargetMissing
            | DiagnosticCode::DbPathMissing
            // 走行は進むが、料金が1円も出ない
            | DiagnosticCode::ModelChargesNothing
            | DiagnosticCode::VpcUnresolved
            | DiagnosticCode::DbSubnetGroupDefaulted
            // 盤面には何も無いのに、書き出しにはリソースが在る（`Info` にするとどこにも出ない。変種の説明を参照）
            | DiagnosticCode::OrphanGroup
            | DiagnosticCode::RuleDoesNotDeliver
            | DiagnosticCode::TopicDoesNotDeliver
            // 鳴っても何も起きない（docs/68 §2 ⑦）。書き出しも走行も止まらないので `Blocking` にしない
            | DiagnosticCode::AlarmNotDelivered => Severity::Affects,
            DiagnosticCode::RuleDisabled
            | DiagnosticCode::TopicDeliversOffBoard
            // 有効だが対象外の経路（docs/68 §2 ⑦）——誤りではない
            | DiagnosticCode::AlarmPathOutOfScope
            | DiagnosticCode::PublicAccessOpen => Severity::Info,
        }
    }

    /// 何に関わるか（見出しの分類）。
    ///
    /// `_ =>` で畳まない——code を足した人が決めないまま、無難な見出しへ倒れるのを止める。
    #[deny(clippy::wildcard_enum_match_arm)]
    pub fn bearing(self) -> Bearing {
        match self {
            DiagnosticCode::ReservationOverAccount => Bearing::Run,
            DiagnosticCode::ExportBlockedBySecrets | DiagnosticCode::ExportBlockedByOmitted => {
                Bearing::Export
            }
            DiagnosticCode::DbPathMissing => Bearing::Goal,
            DiagnosticCode::SimOverrideRejected
            | DiagnosticCode::VariantUndecidable
            | DiagnosticCode::ReservedNotProjected
            | DiagnosticCode::ProvisionedNotProjected
            | DiagnosticCode::TimeoutNotProjected
            | DiagnosticCode::EphemeralStorageNotProjected
            | DiagnosticCode::UnitRangeNotProjected
            | DiagnosticCode::NotConnected
            | DiagnosticCode::JobTargetMissing
            | DiagnosticCode::ModelChargesNothing
            | DiagnosticCode::VpcUnresolved
            | DiagnosticCode::RuleDoesNotDeliver
            | DiagnosticCode::TopicDoesNotDeliver
            | DiagnosticCode::AlarmNotDelivered => Bearing::Forecast,
            DiagnosticCode::ActivationBlocked
            | DiagnosticCode::MissingRequired
            | DiagnosticCode::DbSubnetGroupDefaulted
            | DiagnosticCode::OrphanGroup => Bearing::Aws,
            DiagnosticCode::RuleDisabled
            | DiagnosticCode::TopicDeliversOffBoard
            | DiagnosticCode::AlarmPathOutOfScope
            | DiagnosticCode::PublicAccessOpen => Bearing::Note,
        }
    }

    /// 同じ severity の中の順位（docs/24 §5・小さいほど重い）。
    ///
    /// 警報の `CauseKind::rank` と同じ発想——上から直せば次が繰り上がる。
    pub fn rank(self) -> u8 {
        self as u8
    }
}

/// 状態の表明（docs/24 §3）。`game_app` の表示用モデルで、保存しない。
///
/// セーブに入れずイベントとしても溜めない——表示のたびに、いまの事実から作る。
/// この規律が「復元で報告を作り直し忘れて表示だけ消える」型の不具合を型ごと消す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// 事実の名前。`(code, scope)` が同じなら同じ1件
    pub code: DiagnosticCode,
    pub scope: Scope,
    /// 画面に出す1行。既存の純関数から作る（右パネル用に文を作り直さない）
    pub message: String,
    /// どの導出から来たか。画面には出さない——テストとログのために持つ
    pub source: &'static str,
}

impl Diagnostic {
    /// 重さは[コード表](DiagnosticCode::severity)が決める。
    ///
    /// フィールドに持たない——表と診断の2か所に重さが在ると、片方だけ直した実装が通る。
    pub fn severity(&self) -> Severity {
        self.code.severity()
    }
}

/// 一過性のイベントの色分け（docs/24 §3・§4）。報せの本体は [`notice`]。
///
/// 診断と別の型にする——保存成功・取り込み成功を診断と同じ器に混ぜると、古い成功が
/// 状態のような顔をして残る。§7 の「外側で隠さない」契約は診断だけのもので、報せには課さない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeStyle {
    Success,
    Failure,
}

/// いまの事実から診断を作る（docs/24 §4——保存しない・毎回導出）。
///
/// 変換は毎フレームでよいが、導出そのものの入口と頻度は変えない——`ReservationReport` を作る
/// 射影（取り込み・編集・復元→ `apply_document_to_board` 1本）は従来のままで、ここはできている
/// 事実を表示用へ移すだけ（毎フレーム `plan_import` を回すコストは実測していない。docs/24 §12）。
///
/// 器を足すのはこの関数1か所。`IaCState` に無い事実は引数で渡す（[`BoardFacts`]）。
pub fn collect(state: &IaCState, board: Option<BoardFacts<'_>>) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    from_reservations(&state.reservations, &mut out);
    from_rejected_overrides(&state.reservations, &mut out);
    from_units(&state.reservations, &mut out);
    from_unresolved_vpc(state, &mut out);
    from_orphan_groups(state, &mut out);
    from_defaulted_groups(state, &mut out);
    from_public_access(state, &mut out);
    from_export(state, &mut out);
    from_jobs(state, board, &mut out);
    from_rules(state, &mut out);
    from_topics(state, &mut out);
    from_alarms(state, &mut out);
    if let Some(board) = board {
        from_board(board, &mut out);
    }
    sort(&mut out);
    out
}

/// 盤面側の事実（docs/24 §4 の「引数を足して渡す」・docs/49 §4）。
///
/// `IaCState` は正本しか知らない——どう繋いだかと、この依頼が何を求めているかはあちらに無い。
///
/// `Option` で受けるのは、正本の射影だけを見る試験が「盤面については何も言わない」と
/// 表明できるようにするため。本番（`ui/hud.rs`）が `None` を渡すと診断が静かに消えるので、
/// `tests/hud_navigation.rs` が画面に出ることを確かめている（docs/71 R3-2 まとまり F4）。
#[derive(Clone, Copy)]
pub struct BoardFacts<'a> {
    pub graph: &'a sim_core::Graph,
    pub catalog: &'a sim_core::Catalog,
    /// このミッションの達成条件。診断を出すかどうかを決めるのは作者の宣言
    pub clear: &'a sim_core::ClearConditions,
    /// 時刻駆動のジョブ（docs/66 の決めること3）。宛先は `LogicalId` なので盤面を触ってもずれない。
    /// 走行の結果ではなく正本を渡す——設計中にも「宛先が消えた」を言えるようにするため。
    pub jobs: &'a [crate::play::design::jobs::ProjectJob],
}

/// DB へ到達しない処理経路 → 診断（docs/49 §4）。
///
/// 判定は [`sim_core::workers_without_db_path`] の1本——画面で数え直さない。`can_connect` を
/// 見ない（docs/49 §5.1）——「引いてよい辺か」ではなく「いま張ってある辺か」で、前者だと
/// 繋いでいないのに緑になる。走らせる前から出るのがこの診断の値（結果画面で言われても遅い）。
fn from_board(board: BoardFacts<'_>, out: &mut Vec<Diagnostic>) {
    // モデルを呼んでいるのに料金が出ない（docs/60 §3.1）。達成条件とは関係が無いので、
    // `require_db_path` の判定より前に置く——下の早期 return に巻き込まれると、いちばん触る
    // サンドボックスで一度も出ない
    out.extend(
        board
            .graph
            .nodes()
            .iter()
            .filter(|n| {
                board.catalog.role_of(&n.service) == Some(sim_core::Role::Inference)
                    // 打ったときだけ（未設定は既定 1,000 / 500 で動く）
                    && n.tokens.is_some_and(|t| {
                        t.is_valid() && t.input_per_request == 0.0 && t.output_per_request == 0.0
                    })
            })
            .map(|n| Diagnostic {
                code: DiagnosticCode::ModelChargesNothing,
                scope: Scope::Node(n.id),
                message: MODEL_CHARGES_NOTHING_LINE.into(),
                source: "play::diagnostics::from_board",
            }),
    );
    // 要求していないミッションでは何も出さない（DB を使わない構成が正常な場に警告を出すと、
    // 本物の欠落が埋もれる）
    if !board.clear.require_db_path {
        return;
    }
    out.extend(
        sim_core::workers_without_db_path(board.graph, board.catalog)
            .into_iter()
            .map(|node| Diagnostic {
                code: DiagnosticCode::DbPathMissing,
                scope: Scope::Node(node),
                message: DB_PATH_MISSING_LINE.into(),
                source: "sim_core::workers_without_db_path",
            }),
    );
}

/// 「未接続」とは書かない——繋がってはいる（LB からは来ている）。足りないのは向こう側だと読めること。
const DB_PATH_MISSING_LINE: &str = "この建物から DB まで線がつながっていません。\
     処理は成功しますが、DB を通す依頼なので達成条件は満たせません";

/// 「0 が間違い」とは書かない（入力だけの構成が在りうる・docs/60 §3.1）。書くのは
/// 「そのぶん料金が出ない」という事実と、どこで直すかだけ。
const MODEL_CHARGES_NOTHING_LINE: &str = "1回あたりのトークン量が、入力・出力とも 0 です。\
     呼び出しても予測料金は $0 です（右パネルの「1回あたりのトークン量」で決めます）";

/// 思ったとおりに配らない規則 → 診断（docs/56 §6）。
///
/// 事実は [`iac_core::rule::rule_problems`] の1本——画面で数え直さない。ここの判断は
/// 「印を出すか」だけ（docs/55 §6.1.2 と同じ分け方）。
///
/// 置いた直後は言わない。空の規則は正当に書けるが、置いた瞬間は必ず空なので、鳴らすと常に鳴る
/// 警告になり読まれなくなる（`inspector::missing_required` と同じ）。抑えるのは「書いていないこと」を
/// 咎める `RespondsToNothing` と `NoTargets` だけ（残る3つは書いたから起きる）。
/// `ImportSource` だけでは足りない——取り込んだ文書へ後から手で置いた規則にも出てしまうので、
/// そのリソースに何か書かれているかまで見る（docs/55 §8.2）。
fn from_rules(state: &IaCState, out: &mut Vec<Diagnostic>) {
    let imported = matches!(
        state.document.as_ref().map(|d| &d.source),
        Some(iac_core::ImportSource::CfnTemplate | iac_core::ImportSource::LiveAccount { .. })
    );
    for (logical_id, res) in state.resources().iter() {
        let problems = iac_core::rule::rule_problems(Some(res));
        if problems.is_empty() {
            continue;
        }
        // 人が何か書いたか（空の `Properties` は「まだ何も決めていない」）
        let wrote_something = res.props().is_some_and(|b| !b.is_empty());
        let show_missing = imported && wrote_something;
        let scope = match state.bindings.owner_of(logical_id) {
            Some(node) => Scope::Node(node),
            None => Scope::Resource(logical_id.clone()),
        };
        let mut say = |code: DiagnosticCode, lines: Vec<&'static str>| {
            if lines.is_empty() {
                return;
            }
            out.push(Diagnostic {
                code,
                scope: scope.clone(),
                // 理由は全部並べる——1つ直しても次が在ることが読めないと、直したのに消えない印になる
                message: lines.join("／"),
                source: "iac_core::rule::rule_problems",
            });
        };
        use iac_core::rule::RuleProblem;
        say(
            DiagnosticCode::RuleDoesNotDeliver,
            problems
                .iter()
                .filter(|p| **p != RuleProblem::Disabled)
                .filter(|p| {
                    show_missing
                        || !matches!(p, RuleProblem::RespondsToNothing | RuleProblem::NoTargets)
                })
                .map(|p| p.note())
                .collect(),
        );
        say(
            DiagnosticCode::RuleDisabled,
            problems
                .iter()
                .filter(|p| **p == RuleProblem::Disabled)
                .map(|p| p.note())
                .collect(),
        );
    }
}

/// 何も配らないトピック → 診断（docs/57 §6）。
///
/// 事実は [`iac_core::topic::topic_problems`] の1本。`from_rules` と同じ形だが関数は分ける——
/// `Events::Rule` と `SNS::Topic` は配り先の決まり方が逆（あちらは規則が書き、こちらは購読側が
/// 申し込む）。置いた直後は言わない規律も同じで、抑えるのは `DeliversToNothing` だけ
/// （残る3つは `FifoTopic` を書いた・購読を書いた、から起きる）。
fn from_topics(state: &IaCState, out: &mut Vec<Diagnostic>) {
    let imported = matches!(
        state.document.as_ref().map(|d| &d.source),
        Some(iac_core::ImportSource::CfnTemplate | iac_core::ImportSource::LiveAccount { .. })
    );
    let props = state.resources();
    for (logical_id, res) in props.iter() {
        if res.cfn_type != iac_core::topic::TOPIC_TYPE {
            continue;
        }
        let problems = iac_core::topic::topic_problems(props, logical_id);
        if problems.is_empty() {
            continue;
        }
        let wrote_something = res.props().is_some_and(|b| !b.is_empty());
        let show_missing = imported && wrote_something;
        let scope = match state.bindings.owner_of(logical_id) {
            Some(node) => Scope::Node(node),
            None => Scope::Resource(logical_id.clone()),
        };
        let mut say = |code: DiagnosticCode, lines: Vec<String>| {
            if lines.is_empty() {
                return;
            }
            out.push(Diagnostic {
                code,
                scope: scope.clone(),
                message: lines.join("／"),
                source: "iac_core::topic::topic_problems",
            });
        };
        use iac_core::topic::TopicProblem;
        say(
            DiagnosticCode::TopicDoesNotDeliver,
            problems
                .iter()
                .filter(|p| **p != TopicProblem::OnlyOffBoard)
                .filter(|p| show_missing || **p != TopicProblem::DeliversToNothing)
                .map(|p| p.note())
                .collect(),
        );
        say(
            DiagnosticCode::TopicDeliversOffBoard,
            problems
                .iter()
                .filter(|p| **p == TopicProblem::OnlyOffBoard)
                .map(|p| p.note())
                .collect(),
        );
    }
}

/// 見張るものの経路 → 診断（[docs/68](../../../../../docs/68-cloudwatch.md) §2 ⑦）。
///
/// 事実は [`iac_core::rule::alarm_problems`] の1本。`from_rules` / `from_topics` と同じ形だが、
/// 「この Alarm を受ける規則が在るか」は Alarm 単体では分からないので、正本全体を取る
/// （docs/68 §2 ① 論点3）。
///
/// 置いた直後から言う（`RuleDoesNotDeliver` とは逆）——`Alarm` を置く時点で「何かを見張らせる」
/// 意図が在り、受け手が無いことは最初から知らせてよい。`Blocking` ではないので赤くはならない。
fn from_alarms(state: &IaCState, out: &mut Vec<Diagnostic>) {
    use iac_core::rule::AlarmProblem;
    for (logical_id, res) in state.resources().iter() {
        if res.cfn_type != "AWS::CloudWatch::Alarm" {
            continue;
        }
        let problems = iac_core::rule::alarm_problems(state.resources(), logical_id);
        if problems.is_empty() {
            continue;
        }
        let scope = match state.bindings.owner_of(logical_id) {
            Some(node) => Scope::Node(node),
            None => Scope::Resource(logical_id.clone()),
        };
        let mut say = |code: DiagnosticCode, want: AlarmProblem| {
            if !problems.contains(&want) {
                return;
            }
            out.push(Diagnostic {
                code,
                scope: scope.clone(),
                message: want.note().to_string(),
                source: "iac_core::rule::alarm_problems",
            });
        };
        // 2つを別の code で出す（2026-09-08 利用者決定）——1つの code で文言だけ変えると、
        // 絞り込みで区別できなくなる
        say(
            DiagnosticCode::AlarmNotDelivered,
            AlarmProblem::NoDeliveringRule,
        );
        say(
            DiagnosticCode::AlarmPathOutOfScope,
            AlarmProblem::OutOfScopePath,
        );
    }
}

/// VPC を決められないもの → 診断（docs/28 §4.9）。
///
/// 一覧とインスペクタが同じ1本を読む——別々に判定を作ると片方にだけ出る。文言も
/// `NotReachable::message` が唯一の作り手。いまの正本から毎回導出し、イベントとして溜めない。
fn from_unresolved_vpc(state: &IaCState, out: &mut Vec<Diagnostic>) {
    out.extend(
        iac_core::vpc_reach::unresolved(state.resources())
            .into_iter()
            .map(|(logical_id, why)| Diagnostic {
                code: DiagnosticCode::VpcUnresolved,
                // 建物が在ればその建物、無ければ正本のリソース
                scope: match state.bindings.owner_of(&logical_id) {
                    Some(node) => Scope::Node(node),
                    None => Scope::Resource(logical_id.clone()),
                },
                message: why.message(),
                source: "vpc_reach::unresolved",
            }),
    );
}

/// 孤立した Group → 診断（docs/64 段A）。
///
/// Group は盤面のノードに結ばない（複数の RDS が同じものを参照できる・docs/52 §3.1）ので、
/// 参照が全部消えた Group を消す手段が無いまま書き出しに残り続ける。それを画面に出す。
///
/// 判定は `iac_core::subnet_move::orphan_groups` の1本——画面で数え直さない。参照中の Group は
/// 返らないので、「使っているのに消せる」行は出ない。建物が無いので `Scope::Resource`。
fn from_orphan_groups(state: &IaCState, out: &mut Vec<Diagnostic>) {
    out.extend(
        iac_core::subnet_move::orphan_groups(state.resources())
            .into_iter()
            .map(|logical_id| Diagnostic {
                code: DiagnosticCode::OrphanGroup,
                message: format!(
                    "{logical_id} はどこからも使われていません（撤去した DB の Subnet Group が残っています）"
                ),
                scope: Scope::Resource(logical_id),
                source: "subnet_move::orphan_groups",
            }),
    );
}

/// Group を指していない DB → 診断（docs/20 §1.8）。
///
/// 「必須項目が欠けている」ではない——報せるのは「AWS 側の既定 DB subnet group に依存し、
/// 無い環境ではデプロイに失敗しうる」ことだけ。
///
/// ミッションには既定ネットワークを足さないと決めた（2026-09-01）ので、初期構成の RDS は
/// Group を持たずここに来る（黙って書き出すと「そのまま流せる」と読まれる）。
///
/// 判定は `iac_core::subnet_move::defaulted_groups` の1本——画面で数え直さない。
fn from_defaulted_groups(state: &IaCState, out: &mut Vec<Diagnostic>) {
    out.extend(
        iac_core::subnet_move::defaulted_groups(state.resources())
            .into_iter()
            .map(|logical_id| Diagnostic {
                code: DiagnosticCode::DbSubnetGroupDefaulted,
                message: format!(
                    "{logical_id} は DB subnet group を指していません（AWS 側の既定に依存し、無い環境ではデプロイに失敗します）"
                ),
                // 建物が在ればその建物、無ければ正本のリソース（`VpcUnresolved` と同じ）
                scope: match state.bindings.owner_of(&logical_id) {
                    Some(node) => Scope::Node(node),
                    None => Scope::Resource(logical_id.clone()),
                },
                source: "subnet_move::defaulted_groups",
            }),
    );
}

/// 公開ブロック設定に無効な項目があるバケット → 診断（docs/24 のコード表・docs/62 §2.3）。
///
/// `Info`——公開したいバケットは正当な構成（静的サイト・配布物）なので、「直せ」と読める
/// 文言にしない。知らずに開いている場合だけを助ける。
///
/// 判定は [`crate::play::ui::inspector::public_access`] の1本——4値の読み方をここで書き直すと
/// 右パネルと食い違う。無効だと言い切れる項目が無ければ何も言わない。
fn from_public_access(state: &IaCState, out: &mut Vec<Diagnostic>) {
    for (logical_id, res) in state.resources().iter() {
        if res.cfn_type != "AWS::S3::Bucket" {
            continue;
        }
        if crate::play::ui::inspector::public_access(res.properties.as_ref())
            != crate::play::ui::inspector::PublicAccess::SomeOff
        {
            continue;
        }
        out.push(Diagnostic {
            code: DiagnosticCode::PublicAccessOpen,
            message: format!(
                "{logical_id} の公開ブロック設定は、一部または全部が無効です。意図した設定ならそのままで構いません"
            ),
            // 建物が在ればその建物、無ければ正本のリソース
            scope: match state.bindings.owner_of(logical_id) {
                Some(node) => Scope::Node(node),
                None => Scope::Resource(logical_id.clone()),
            },
            source: "inspector::public_access",
        });
    }
}

/// 書き出しを止めている理由 → 診断（docs/62 §2.4）。
///
/// [`blocks_export`] が真を返すのはこの2つ（`ExportBlockedBySecrets` / `ExportBlockedByOmitted`）
/// だけなので、これが無いと左パネルの1行は「書き出せます」しか出ない。
///
/// - 判定を増やさない。[`crate::play::ui::windows::export::blocking_export`] の1本を読むだけで、
///   文言も [`crate::play::ui::windows::export::ExportBlock::line`] から取る（窓と左パネルを食い違わせない）。
/// - 毎フレーム走る。`readiness()` は [`crate::iac::export::preflight`] でテンプレートを丸ごと組むので
///   呼ばない（止める2つは組まずに分かる）。
/// - `Readiness::Blocked(_)`（盤面と正本の食い違い等）には診断コードが無く、そのとき左パネルは
///   「書き出せます」と言う（別件として docs/62 に残してある）。
fn from_export(state: &IaCState, out: &mut Vec<Diagnostic>) {
    use crate::play::ui::windows::export::ExportBlock;
    let Some(block) = crate::play::ui::windows::export::blocking_export(state) else {
        return;
    };
    // `_ =>` で畳まない——理由を足した人に、診断コードを決めさせる
    let (code, hint) = match block {
        ExportBlock::Omitted(_) => (
            DiagnosticCode::ExportBlockedByOmitted,
            "「ファイル」の「元テンプレートを読み直す」で復元を試せます",
        ),
        ExportBlock::Secrets(_) => (
            DiagnosticCode::ExportBlockedBySecrets,
            "このゲームでは復元できません",
        ),
    };
    out.push(Diagnostic {
        code,
        // 見出しは1本から（窓と別の字を綴らない）
        message: format!("{}（{hint}）", block.line()),
        // 盤面のどれか1つの話ではない（`Scope::Global`）
        scope: Scope::Global,
        source: "ui::windows::export::blocking_export",
    });
}

/// 宛先が盤面に居ないジョブ → 診断（docs/66 の決めること3）。
///
/// 宛先が見つからないジョブは走らない（別のノードへ向け直さない）。言わなければ
/// 「バッチが動いていない」が理由なしで起きる。正本（`ProjectJob`）を見るので、建物を撤去した
/// その場で出る（走らせて初めて分かるのでは遅い。`DbPathMissing` と同じ判断）。
///
/// 判定は [`crate::play::design::jobs::resolve`] の1本——画面で数え直さない。
fn from_jobs(state: &IaCState, board: Option<BoardFacts<'_>>, out: &mut Vec<Diagnostic>) {
    let Some(board) = board else {
        return;
    };
    let (_, missing) = crate::play::design::jobs::resolve(board.jobs, &state.bindings);
    out.extend(missing.into_iter().map(|logical_id| Diagnostic {
        code: DiagnosticCode::JobTargetMissing,
        message: format!("{logical_id} へ流すはずの処理は走りません（その建物が盤面にありません）"),
        // 建物が無いから出ている診断なので、指せるのは正本のリソースだけ
        scope: Scope::Resource(logical_id),
        source: "jobs::resolve",
    }));
}

/// 射影の報告 → 診断（docs/24 §11.4）。
///
/// 文言は変えない——`UnresolvedReservation::line` が唯一の作り手で、左右のパネルは同じ1件を
/// 絞って描くだけ。右パネル用に文を作り直すと、同じ事実が2か所で育って食い違う。
fn from_reservations(report: &ReservationReport, out: &mut Vec<Diagnostic>) {
    out.extend(report.unresolved.iter().map(|u| Diagnostic {
        // 設定の族ごとに1つ。reason で切らない（コード表だけ肥大する）
        code: match u.kind {
            ReservationKind::Variant => DiagnosticCode::VariantUndecidable,
            ReservationKind::Reserved => DiagnosticCode::ReservedNotProjected,
            ReservationKind::Provisioned => DiagnosticCode::ProvisionedNotProjected,
            ReservationKind::Timeout => DiagnosticCode::TimeoutNotProjected,
            ReservationKind::EphemeralStorage => DiagnosticCode::EphemeralStorageNotProjected,
        },
        // 建物が無いものは `Resource`（docs/24 §3）——そもそも置けなかったリソースには `NodeId` が無い。
        // 適当なノードを充てると無関係な建物を指す
        scope: match u.node {
            Some(node) => Scope::Node(node),
            None => Scope::Resource(u.logical_id.clone()),
        },
        message: u.line(),
        source: "iac::projection::apply_document_to_board",
    }));
}

/// 台数をカタログへ戻した理由 → 診断（docs/43 段3）。
///
/// 正本から採れたものは出さない——常時の要約が「正本」と言っているので、ここに出すと
/// 同じ事実が2か所に出る。文言は `DerivedUnits::fallback_line` の1本。
fn from_units(report: &ReservationReport, out: &mut Vec<Diagnostic>) {
    out.extend(report.derived_units.iter().filter_map(|u| {
        Some(Diagnostic {
            code: DiagnosticCode::UnitRangeNotProjected,
            scope: Scope::Node(u.node),
            message: u.fallback_line()?,
            source: "iac::projection::apply_elastic",
        })
    }));
}

/// 使えなかった上書き → 診断（docs/25 §8.2 の申し送りの接続先）。
///
/// 文言は `RejectedOverride::line` の1本——ここで文を組み立て直さない。
fn from_rejected_overrides(report: &ReservationReport, out: &mut Vec<Diagnostic>) {
    out.extend(report.rejected_overrides.iter().map(|r| Diagnostic {
        code: DiagnosticCode::SimOverrideRejected,
        // 建物が無いものは `Resource`（`from_reservations` と同じ判断）。
        // 上書きの主役は `p4d.24xlarge` なので、こちらが普通の姿
        scope: match r.node {
            Some(node) => Scope::Node(node),
            None => Scope::Resource(r.logical_id.clone()),
        },
        message: r.line(),
        source: "iac::projection::report_rejected_overrides",
    }));
}

/// 診断の行で押されたもの（docs/64 段A）。
///
/// `Option<LogicalId>` に2つの意図を通さない——同じ器へ別の意味を載せると、読み手がどちらか
/// 分からなくなる（docs/59 §18.14）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RowAction {
    #[default]
    None,
    /// SIMULATION の上書きを開く（docs/25 §3）
    OpenOverride(LogicalId),
    /// 正本から消す（docs/64 段A）——確認の窓を通る
    Remove(LogicalId),
    /// その建物へ行く。ここではカメラを知らない——当てるのは `ui/hud.rs`
    /// （docs/65 の経路をそのまま使う: 切替 → 選択 → `FocusRequest`）。
    Go(NodeId),
}

/// この行から SIMULATION の上書きを開けるか（docs/25 §3）。
///
/// 開けるのは建物が無いリソースの行だけ。`InstanceType: p4d.24xlarge` はそもそも盤面に出ないので
/// 右パネルを開けず、入口を用意しないと作った層が最重要の場面で使えない。
/// 建物が在るぶん（`Scope::Node`）は右インスペクタの SIMULATION 節が同じ器を出している
/// ——入口は2つでも、開く先は1つ。
///
/// `_ =>` で畳まない——code を足した人が「この行から上書きを開けるか」を決めないまま
/// 既定へ倒れるのを止める（`DiagnosticCode::severity` と同じ規律）。
#[deny(clippy::wildcard_enum_match_arm)] // 腕をまとめると、code を足しても決めずに通る
pub fn override_entry(d: &Diagnostic) -> Option<&LogicalId> {
    let Scope::Resource(id) = &d.scope else {
        return None;
    };
    match d.code {
        // どちらも上書きを選び直せば直る。宣言する先はこのリソース
        DiagnosticCode::SimOverrideRejected | DiagnosticCode::VariantUndecidable => Some(id),
        // 見張るものの経路は、上書きでも削除でも直らない（docs/68 §2 ⑦）——直すのは EventBridge 規則を書くこと
        DiagnosticCode::AlarmNotDelivered
        | DiagnosticCode::AlarmPathOutOfScope
        | DiagnosticCode::ReservationOverAccount
        | DiagnosticCode::ExportBlockedBySecrets
        | DiagnosticCode::ExportBlockedByOmitted
        | DiagnosticCode::ReservedNotProjected
        | DiagnosticCode::ProvisionedNotProjected
        | DiagnosticCode::TimeoutNotProjected
        | DiagnosticCode::EphemeralStorageNotProjected
        | DiagnosticCode::UnitRangeNotProjected
        | DiagnosticCode::ActivationBlocked
        | DiagnosticCode::MissingRequired
        | DiagnosticCode::NotConnected
        | DiagnosticCode::JobTargetMissing
        // DB へ届かないのは配線の話（線を引く）
        | DiagnosticCode::DbPathMissing
        // トークン量はノードの設定（右パネルの「1回あたりのトークン量」で直す）
        | DiagnosticCode::ModelChargesNothing
        // VPC の不明は正本の参照そのもの（別スタックの Subnet を指している等）で直す
        | DiagnosticCode::VpcUnresolved
        // 直すのは Subnet を選び直す操作
        | DiagnosticCode::DbSubnetGroupDefaulted
        // 規則の直し方は正本のプロパティ（`Targets` / `EventPattern`）
        | DiagnosticCode::RuleDoesNotDeliver
        | DiagnosticCode::RuleDisabled
        // トピックの直し方も正本（購読を足す・`FifoTopic` を変える）
        | DiagnosticCode::TopicDoesNotDeliver
        | DiagnosticCode::TopicDeliversOffBoard
        // 孤立した Group は消す（[`remove_entry`]）
        | DiagnosticCode::OrphanGroup
        | DiagnosticCode::PublicAccessOpen => None,
    }
}

/// この行から「消す」を出せるか（docs/64 段A）。
///
/// 消す対象は盤面のどこにも出ていないので入口が要る。新しい画面は作らず（利用者決定）、
/// [`override_entry`] と同じく診断の行に置く。出すのは孤立した Group だけ——`orphan_groups` は
/// 参照中のものを返さないので、「使っているのに消せる」行は出ない（docs/64 §4）。
/// VPC / Subnet とノードに結ばれた建物は [`crate::play::project::apply_remove_resource`] が型で断る
/// ——こちらは「行に出すか」だけを決める。
///
/// `_ =>` で畳まない（[`override_entry`] と同じ規律）。
pub fn remove_entry(d: &Diagnostic) -> Option<&LogicalId> {
    let Scope::Resource(id) = &d.scope else {
        return None;
    };
    match d.code {
        // どこからも使われていないので、消してよい
        DiagnosticCode::OrphanGroup => Some(id),
        // 見張るものの経路は、消しても直らない
        DiagnosticCode::AlarmNotDelivered
        | DiagnosticCode::AlarmPathOutOfScope
        | DiagnosticCode::ReservationOverAccount
        | DiagnosticCode::ExportBlockedBySecrets
        | DiagnosticCode::ExportBlockedByOmitted
        | DiagnosticCode::SimOverrideRejected
        | DiagnosticCode::VariantUndecidable
        | DiagnosticCode::ReservedNotProjected
        | DiagnosticCode::ProvisionedNotProjected
        | DiagnosticCode::TimeoutNotProjected
        | DiagnosticCode::EphemeralStorageNotProjected
        | DiagnosticCode::UnitRangeNotProjected
        | DiagnosticCode::ActivationBlocked
        | DiagnosticCode::MissingRequired
        | DiagnosticCode::NotConnected
        | DiagnosticCode::JobTargetMissing
        | DiagnosticCode::DbPathMissing
        | DiagnosticCode::ModelChargesNothing
        // 参照が追えないだけで、そのリソース自体は要る
        | DiagnosticCode::VpcUnresolved
        // 直すのは Subnet を選び直す操作
        | DiagnosticCode::DbSubnetGroupDefaulted
        | DiagnosticCode::RuleDoesNotDeliver
        | DiagnosticCode::RuleDisabled
        | DiagnosticCode::TopicDoesNotDeliver
        | DiagnosticCode::TopicDeliversOffBoard
        | DiagnosticCode::PublicAccessOpen => None,
    }
}

/// 決定的な並び（docs/24 §5）: severity → [`DiagnosticCode::rank`] → 対象の昇順。
///
/// 同じ入力なら同じ並びで出る（列挙順に依らない）。並べるのは [`collect`] の中の1回だけで、
/// 描く側は並べ直さない。公開しているのは規則そのものを試験できるようにするため。
pub fn sort(items: &mut [Diagnostic]) {
    items.sort_by(|a, b| {
        a.severity()
            .cmp(&b.severity())
            .then(a.code.rank().cmp(&b.code.rank()))
            .then(a.scope.cmp(&b.scope))
    });
}

/// 左パネルの要約枠に出すぶん（docs/24 §6 規則3・5）。
///
/// `Blocking` を畳まない——「ほか N件」に隠すと、止まっている理由が画面から消える。
/// `Info` は出さない——要約に混ざると `Affects` が薄まる（対象のそばには出る）。
pub fn summary(all: &[Diagnostic]) -> Vec<&Diagnostic> {
    all.iter()
        .filter(|d| d.severity() != Severity::Info)
        .collect()
}

/// 選択ノードぶん（docs/24 §6「インスペクタ」）。
///
/// `Info` も出す——要約枠に出さないぶん、対象のそばでは見えなければならない。
/// 盤面に建物が無いぶん（`Scope::Resource`）はここに出ない（どのインスペクタにも属さず、
/// 要約枠の仕事）。ノードに束ねられた `Resource` / `Property` を併せて出すことはしていない。
pub fn for_node(all: &[Diagnostic], node: NodeId) -> Vec<&Diagnostic> {
    all.iter()
        .filter(|d| d.scope == Scope::Node(node))
        .collect()
}

/// 左パネルの出し場所で分けた要約（2026-12-24 UI チェック 6）。
///
/// ゲームの中で進むのに要らないことが先頭に在ると、先に解く必要があるように読める。
/// 書き出しに関する2つは、書き出しの入口のそばへ出す。
#[derive(Debug, Default, PartialEq)]
pub struct Split<'a> {
    /// 先頭の枠（[`frame`]）——実行・達成・予測に関わるもの
    pub board: Vec<&'a Diagnostic>,
    /// 書き出しを止めている理由。[`export_line`] のすぐ下に、畳まずに出す
    pub export: Vec<&'a Diagnostic>,
    /// AWS で使うときの注意（[`aws_notes`]）
    pub aws: Vec<&'a Diagnostic>,
}

/// [`summary`] を出し場所で分ける。どれも捨てない。
pub fn split_summary(all: &[Diagnostic]) -> Split<'_> {
    let mut out = Split::default();
    for d in summary(all) {
        match d.code.bearing() {
            Bearing::Export => out.export.push(d),
            Bearing::Aws => out.aws.push(d),
            Bearing::Run | Bearing::Goal | Bearing::Forecast | Bearing::Note => out.board.push(d),
        }
    }
    out
}

/// 枠の見出し（docs/24 §6 規則2）。件数は常時見える——中身が枠内でスクロールしても、
/// 何件在るかは見出しが言う。0件の段は出さない（毎回出すと、本当に止まったときに埋もれる）。
pub fn heading(items: &[&Diagnostic]) -> String {
    [
        Bearing::Run,
        Bearing::Export,
        Bearing::Goal,
        Bearing::Forecast,
        Bearing::Aws,
        Bearing::Note,
    ]
    .into_iter()
    .filter_map(|b| {
        let n = items.iter().filter(|d| d.code.bearing() == b).count();
        (n > 0).then(|| format!("{} {n}件", b.label()))
    })
    .collect::<Vec<_>>()
    .join(" ・ ")
}

/// いま書き出せるか（[docs/14 の 14b ⓒ](../../../../../docs/14-feature-backlog.md)）。
///
/// 「`Blocking` の件数」ではない——`Blocking` には走行を止めるだけのもの
/// （[`DiagnosticCode::ReservationOverAccount`]）も混ざり、数えると「書き出せません（1件）」と嘘をつく。
/// 別の判定は作らず、既に出ている診断を分類するだけ（「秘密を落としたか」の判定は
/// `ImportReport::blocks_export` の1本のまま）。
///
/// `_ =>` で畳まない——code を足した人が「これは書き出しを止めるか」を決めないまま既定へ
/// 倒れるのを止める。守らせるのは lint（`clippy::wildcard_enum_match_arm`）。
#[deny(clippy::wildcard_enum_match_arm)]
pub fn blocks_export(code: DiagnosticCode) -> bool {
    match code {
        // 書き出しそのものを止める（docs/17 §7・§6.1）
        DiagnosticCode::ExportBlockedBySecrets | DiagnosticCode::ExportBlockedByOmitted => true,
        // 走行を止めるが、書き出しは通る
        DiagnosticCode::ReservationOverAccount
        // 書き出せるが、CloudFormation で有効化できない（止めてはいない）
        | DiagnosticCode::ActivationBlocked
        | DiagnosticCode::MissingRequired
        | DiagnosticCode::SimOverrideRejected
        | DiagnosticCode::VariantUndecidable
        | DiagnosticCode::ReservedNotProjected
        | DiagnosticCode::ProvisionedNotProjected
        | DiagnosticCode::TimeoutNotProjected
        | DiagnosticCode::EphemeralStorageNotProjected
        | DiagnosticCode::UnitRangeNotProjected
        | DiagnosticCode::NotConnected
        | DiagnosticCode::JobTargetMissing
        | DiagnosticCode::DbPathMissing
        | DiagnosticCode::VpcUnresolved
        | DiagnosticCode::RuleDoesNotDeliver
        | DiagnosticCode::DbSubnetGroupDefaulted
        | DiagnosticCode::OrphanGroup
        | DiagnosticCode::RuleDisabled
        | DiagnosticCode::TopicDoesNotDeliver
        | DiagnosticCode::TopicDeliversOffBoard
        | DiagnosticCode::PublicAccessOpen
        // どちらも書き出しは通る（docs/68 §2 ⑦）——5条件を満たさない経路も有効な CFn で、無損失で往復する
        | DiagnosticCode::AlarmNotDelivered
        | DiagnosticCode::AlarmPathOutOfScope
        | DiagnosticCode::ModelChargesNothing => false,
    }
}

/// 書き出し可否の一言（14b ⓒ）。要約枠のそばに1行——止まる理由が他の診断に埋もれるのを防ぐ。
/// [`heading`] に混ぜない（あちらはインスペクタも通る）。
pub fn export_line(all: &[Diagnostic]) -> String {
    let n = all.iter().filter(|d| blocks_export(d.code)).count();
    if n == 0 {
        "ファイルに書き出せます".to_string()
    } else {
        format!("書き出せません（{n} 件）")
    }
}

/// 枠に割く高さの上限（px。docs/24 §6 規則4）。
///
/// 320px 幅で診断1件が2〜3行に折り返す実測 × 3件 ＋ 見出し1行（「直すべき原因を3件程度に絞る」
/// 既存の基準）。件数では切らない——折り返し行数は文言で変わるので、件数上限は高さを保証しない。
/// 高さで切り、件数は見出しが言う。
pub const FRAME_MAX_HEIGHT: f32 = 160.0;

/// 診断の枠（docs/24 §6）。左パネルの要約枠もインスペクタのノード枠もここを通る。
///
/// # 外側で隠さない（docs/24 §7）
///
/// 外側のパネルの折りたたみ・スクロールで、診断の存在と重要順の先頭を隠さない。折りたたみの中や
/// 縦スクロールの下（egui は画面外を描画ごと省く）に置くと消えるので、呼び側は
/// `CollapsingHeader` の外・`ScrollArea` の前で呼ぶ（`tests/hud_layout.rs` が見ている）。
/// 内部スクロールは禁止ではない——枠内スクロールは見出しの件数と上端の数件を常に残すが、
/// 外側に飲まれると存在ごと消える。自分でも畳まない（`CollapsingHeader` にしない）。
/// 空なら枠ごと描かない。
///
/// # 戻り値は「開いてくれ」という要求だけ（docs/25 §3）
///
/// 行に付くボタン（上書き・消す・行く）が押されたら返すだけで、ここでは何も書き換えない——
/// 描いている最中に上書きや正本を `&mut` で触ると、同じものを読みながら書くことになる
/// （`edit_actions` と同じ規律）。1フレームに押せるボタンは1つなので、1つの [`RowAction`] で返す。
#[must_use]
pub fn frame(
    ui: &mut egui::Ui,
    id_salt: &str,
    items: &[&Diagnostic],
    // その枠から建物へ飛べるか。インスペクタの枠では `false`——既にその建物を選んでいるので、
    // 「行く」を出すと押しても何も起きない
    can_go: bool,
) -> RowAction {
    if items.is_empty() {
        return RowAction::None;
    }
    // 見出しはスクロールの外（規則2）。中へ入れると、流れた瞬間に件数が消える
    ui.strong(heading(items));
    let open = rows(ui, id_salt, items, can_go);
    ui.separator();
    open
}

/// 書き出しを止めている理由（[`export_line`] のすぐ下）。件数は [`export_line`] が言うので見出しは付けない。
pub fn export_reasons(ui: &mut egui::Ui, items: &[&Diagnostic]) -> RowAction {
    if items.is_empty() {
        return RowAction::None;
    }
    rows(ui, "diag_export", items, true)
}

/// AWS で使うときの注意（左パネルの下端・書き出しのそば）。件数の見出しは常に見える。
///
/// 中身を畳めるのはここだけ——実行・達成・書き出しを妨げるものは [`frame`] に残り、畳まない。
pub fn aws_notes(
    ui: &mut egui::Ui,
    items: &[&Diagnostic],
    // 最初から開いておくか（サンドボックスは実物の設計が目的なので開く）
    open_at_first: bool,
) -> RowAction {
    if items.is_empty() {
        return RowAction::None;
    }
    egui::CollapsingHeader::new(heading(items))
        .id_salt("diag_aws")
        .default_open(open_at_first)
        .show(ui, |ui| rows(ui, "diag_aws_rows", items, true))
        .body_returned
        .unwrap_or(RowAction::None)
}

/// 診断の行と、その下のボタン。
fn rows(ui: &mut egui::Ui, id_salt: &str, items: &[&Diagnostic], can_go: bool) -> RowAction {
    let mut open = RowAction::None;
    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .max_height(FRAME_MAX_HEIGHT)
        .show(ui, |ui| {
            for d in items {
                // 色は重さから引く（docs/24 §8）。ここに RGB を書ける場所を残すと、同じ重さの診断が枠ごとに違う色で出る
                DiagnosticStyle::of(d.severity()).label(ui, &d.message);
                // 建物が無いリソースへの入口（docs/25 §3）。行の下に置く——同じ行に並べると、320px 幅では
                // 文が折り返してボタンがパネルの外へ押し出される
                if let Some(id) = override_entry(d)
                    && ui
                        .small_button(format!("{} の予測に使うタイプを選ぶ…", id.as_str()))
                        .clicked()
                {
                    open = RowAction::OpenOverride(id.clone());
                }
                // その建物へ行く（要約枠だけ・`can_go`）。上書きと同じく行の下に置く
                if can_go
                    && let Scope::Node(node) = &d.scope
                    && ui.small_button("この建物へ行く").clicked()
                {
                    open = RowAction::Go(*node);
                }
                // 消す入口（docs/64 段A）。新しい画面を作らず、同じく行の下に置く
                if let Some(id) = remove_entry(d)
                    && ui
                        .small_button(format!("{} を消す…", id.as_str()))
                        .clicked()
                {
                    open = RowAction::Remove(id.clone());
                }
            }
        });
    open
}

#[cfg(test)]
mod export_line_tests {
    use super::*;

    fn d(code: DiagnosticCode) -> Diagnostic {
        Diagnostic {
            code,
            scope: Scope::Global,
            message: "試験".into(),
            source: "試験",
        }
    }

    /// 何も無ければ「ファイルに書き出せます」。
    #[test]
    fn nothing_in_the_way_says_you_can_export() {
        assert_eq!(export_line(&[]), "ファイルに書き出せます");
    }

    /// `Blocking` の件数では嘘になる（14b ⓒ の要点）。`ReservationOverAccount` は走行を止めるだけで、
    /// 書き出しは通る——数えると、押せるボタンを止めて見せる。
    #[test]
    fn a_run_blocker_does_not_stop_the_export() {
        let all = [d(DiagnosticCode::ReservationOverAccount)];
        assert_eq!(
            export_line(&all),
            "ファイルに書き出せます",
            "⚠️ **走行を止める診断を、書き出しを止めるものとして数えている**"
        );
    }

    /// 書き出しを止めるものだけを数える。
    #[test]
    fn only_the_export_blockers_are_counted() {
        let all = [
            d(DiagnosticCode::ExportBlockedBySecrets),
            d(DiagnosticCode::ExportBlockedByOmitted),
            // 以下は書き出しを止めない
            d(DiagnosticCode::ReservationOverAccount),
            d(DiagnosticCode::ActivationBlocked),
            d(DiagnosticCode::MissingRequired),
            d(DiagnosticCode::NotConnected),
            // 走行に影響するが書き出しは通る
            d(DiagnosticCode::JobTargetMissing),
        ];
        assert_eq!(export_line(&all), "書き出せません（2 件）");
    }

    /// 「書き出せるが有効化できない」は止めない（docs/24 の `ActivationBlocked`）。
    #[test]
    fn what_cannot_be_activated_can_still_be_exported() {
        assert!(!blocks_export(DiagnosticCode::ActivationBlocked));
        assert!(!blocks_export(DiagnosticCode::MissingRequired));
        assert!(blocks_export(DiagnosticCode::ExportBlockedBySecrets));
        assert!(blocks_export(DiagnosticCode::ExportBlockedByOmitted));
    }
}

#[cfg(test)]
mod orphan_group_tests {
    use super::*;
    use iac_core::cfn::{CfnValue, PropertyBag};
    use iac_core::{IaCProperties, IaCResource};

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 孤立した Group だけが在る正本（RDS は撤去済み）。
    fn after_removing_the_database() -> IaCState {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        let mut sub = IaCResource::new("AWS::EC2::Subnet");
        let mut bag = PropertyBag::new();
        bag.insert("VpcId".to_string(), CfnValue::reference("Vpc").unwrap());
        sub.properties = Some(bag);
        p.insert(id("Sub"), sub).unwrap();
        p.insert(
            id("DBSubnetGroup1"),
            IaCResource::new("AWS::RDS::DBSubnetGroup"),
        )
        .unwrap();
        let mut iac = IaCState::default();
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::CfnTemplate);
        doc.resources = p;
        iac.document = Some(doc);
        iac
    }

    /// 要約枠に本当に出ること。`collect` だけでは足りない——`Info` にしていたときは `collect` は
    /// 返すのに `summary` が外し、`Scope::Resource` はインスペクタにも出ないので、どこにも出なかった。
    /// 「利用者が見る面に届くか」まで確かめる。
    #[test]
    fn an_orphan_group_reaches_the_summary_the_player_actually_sees() {
        let iac = after_removing_the_database();
        let all = collect(&iac, None);
        let shown = summary(&all);
        assert!(
            shown.iter().any(|d| d.code == DiagnosticCode::OrphanGroup),
            "⚠️ **孤立した Group が要約枠に出ていない**——\
             どの面にも出ないので、消す入口へ辿り着けない: {:?}",
            all.iter().map(|d| d.code).collect::<Vec<_>>()
        );
    }

    /// 4値のどれかが false のバケットだけを拾う（docs/62 §2.3）。
    ///
    /// `Info` なので要約枠には出ない（建物を選んだときに出る）。ここで「要約枠に出ること」を
    /// 試験しない（出さないと決めてある）。
    #[test]
    fn a_bucket_that_can_be_seen_from_outside_is_reported() {
        use iac_core::CfnValue;
        let mut iac = after_removing_the_database();
        let doc = iac.document.as_mut().expect("正本");
        let mut open = IaCResource::new("AWS::S3::Bucket");
        // 1つでも false なら公開されうる（`inspector::public_access`）
        let conf: std::collections::BTreeMap<String, CfnValue> = [
            ("BlockPublicAcls", true),
            ("BlockPublicPolicy", false),
            ("IgnorePublicAcls", true),
            ("RestrictPublicBuckets", true),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), CfnValue::Bool(v)))
        .collect();
        let mut bag = iac_core::PropertyBag::new();
        bag.insert(
            "PublicAccessBlockConfiguration".to_owned(),
            CfnValue::Map(conf),
        );
        open.properties = Some(bag);
        doc.resources.insert(id("Open1"), open).unwrap();
        // 4値が揃っていないバケットは黙る——一部だけで断じない
        doc.resources
            .insert(id("Silent1"), IaCResource::new("AWS::S3::Bucket"))
            .unwrap();

        let all = collect(&iac, None);
        let found: Vec<_> = all
            .iter()
            .filter(|d| d.code == DiagnosticCode::PublicAccessOpen)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "⚠️ **公開されうるバケットだけが1件出ること**: {:?}",
            all.iter().map(|d| (d.code, &d.scope)).collect::<Vec<_>>()
        );
        assert!(
            found[0].message.contains("Open1"),
            "⚠️ **どのバケットか言うこと**: {}",
            found[0].message
        );
        // エラーではない——公開したいバケットは正当な構成
        assert_eq!(found[0].code.severity(), Severity::Info);
    }

    /// Group を指していない DB が、要約枠に本当に出ること。`Info` だと `summary` が外す
    /// （`OrphanGroup` と同じ穴・上の試験）。
    #[test]
    fn a_database_without_a_group_reaches_the_summary() {
        let mut iac = after_removing_the_database();
        let doc = iac.document.as_mut().expect("正本");
        // `DBSubnetGroupName` を書かない（ミッションの初期 DB と同じ形）
        doc.resources
            .insert(id("Db1"), IaCResource::new("AWS::RDS::DBInstance"))
            .unwrap();
        let all = collect(&iac, None);
        let shown = summary(&all);
        assert!(
            shown
                .iter()
                .any(|d| d.code == DiagnosticCode::DbSubnetGroupDefaulted),
            "⚠️ **既定依存の DB が要約枠に出ていない**: {:?}",
            all.iter().map(|d| d.code).collect::<Vec<_>>()
        );
    }

    /// 陰性対照——Group を指している DB では出ない（無いと「常に鳴る診断」でも緑になる）。
    #[test]
    fn a_database_pointing_at_a_group_is_not_reported() {
        let mut iac = after_removing_the_database();
        let doc = iac.document.as_mut().expect("正本");
        let mut db = IaCResource::new("AWS::RDS::DBInstance");
        let mut bag = PropertyBag::new();
        bag.insert(
            "DBSubnetGroupName".to_string(),
            CfnValue::reference("DBSubnetGroup1").unwrap(),
        );
        db.properties = Some(bag);
        doc.resources.insert(id("Db1"), db).unwrap();
        let all = collect(&iac, None);
        assert!(
            !all.iter()
                .any(|d| d.code == DiagnosticCode::DbSubnetGroupDefaulted),
            "⚠️ **Group を指しているのに既定依存だと言っている**"
        );
    }

    /// その行から「消す」を押せること——行は出るがボタンが無い、を作らない。
    #[test]
    fn the_row_offers_the_remove_button() {
        let iac = after_removing_the_database();
        let all = collect(&iac, None);
        let row = all
            .iter()
            .find(|d| d.code == DiagnosticCode::OrphanGroup)
            .expect("⚠️ **孤立の診断が出ていない**");
        assert_eq!(
            remove_entry(row),
            Some(&id("DBSubnetGroup1")),
            "⚠️ **行は出るのに「消す」を出していない**"
        );
    }

    /// 陰性対照——使用中の Group では行が出ない。
    #[test]
    fn a_group_in_use_does_not_appear() {
        let mut iac = after_removing_the_database();
        let doc = iac.document.as_mut().expect("正本");
        let mut db = IaCResource::new("AWS::RDS::DBInstance");
        let mut bag = PropertyBag::new();
        bag.insert(
            "DBSubnetGroupName".to_string(),
            CfnValue::reference("DBSubnetGroup1").unwrap(),
        );
        db.properties = Some(bag);
        doc.resources.insert(id("Db1"), db).unwrap();

        let all = collect(&iac, None);
        assert!(
            !all.iter().any(|d| d.code == DiagnosticCode::OrphanGroup),
            "⚠️ **使用中の Group を孤立として出している**"
        );
    }
}
