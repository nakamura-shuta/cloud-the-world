//! サンドボックスの保存・読み込み（明示コマンド。2026-08-06決定）。
//!
//! # なぜ押す操作にしたか
//!
//! 退場で黙って保存し入場で黙って復元する形は、失敗を出す場所が「もう居ない画面」しかなく
//! （`capture` が保存を拒むとその回の作業が全部消える）、入るたびの状態も読めなかった。
//! いまはタイトルから入るたび空の盤面で始まり、`SAVE` / `LOAD` を押したときだけディスクに触る。
//! 代わりに押し忘れると失うので、[未保存の印](is_unsaved)を出す。
//!
//! # 未保存の印は診断ではない
//!
//! 「まだ保存していない」はいま何かが間違っているという主張ではないので、
//! [`Diagnostic`](crate::play::diagnostics::Diagnostic) にしない（docs/24 §2）。新しい器も作らず、
//! `SAVE` の隣に出す。判定は純関数 [`is_unsaved`] にある（egui の中に書かない）。

use bevy::prelude::*;
use bevy_egui::egui;

use crate::content::PlaySource;
use crate::persistence::sandbox::{
    CaptureError, LoadError, SandboxSave, WriteError, capture, load_from_disk, write_to_disk,
};
use crate::play::design::city::CityGraph;
use crate::play::design::document::IaCState;
use crate::play::ui::windows::confirm::{ReplaceBoard, ReplaceGuard};
use crate::play::{BoardReplaced, Phase};
use crate::sim_overrides::SimOverrides;

/// 押された要求。パネルは要求を置くだけ——描いている最中にファイルを読み書きしない（取り込み・書き出しと同じ）。
#[derive(Resource, Default)]
pub struct SandboxSaveUi {
    /// `SAVE` が押された
    pub save_requested: bool,
    /// `LOAD` が押された
    pub load_requested: bool,
}

/// 直近の結果と、未保存かどうか。
#[derive(Resource, Default)]
pub struct SandboxSaveState {
    /// 直近1件の結果（docs/24 §4「報せ」——タイマーで消さない・次の操作で上書き）。
    ///
    /// 保存と読み込みで同じ席——人が読むのは「さっき押したものがどうなったか」1つだけ
    pub last: Option<Result<Outcome, Failure>>,
    /// 最後に保存／読み込みした内容。[未保存の判定](is_unsaved)の起点で、`None` は「入場してから
    /// 一度も保存も読み込みもしていない」。セーブそのものを持つのは、保存したら何が書かれるかと
    /// 比べるため（[`is_unsaved`] の理由）
    pub saved: Option<SandboxSave>,
    /// 入場直後の姿（docs/71 R1-5）。`saved` が無いときの[未保存の判定](is_unsaved)の起点。
    ///
    /// 入場で空に戻り、入場後に最初に走った [`track_unsaved`] が記録する。「入場直後とは何か」を
    /// 条件で手書きしない——保存する項目が増えたときに条件が追随しない
    pub entry: Option<SandboxSave>,
    /// いま保存していない変更が在るか。[`track_unsaved`] が毎フレーム決める
    pub unsaved: bool,
}

/// できたこと。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 書いた先まで言う。「保存しました」だけだと、どこに在るのか分からない
    Saved { path: String },
    /// 何が戻ったかまで言う（docs/17 §7）——件数が思っていたのと違えば、それは別のセーブである
    Loaded { nodes: usize, edges: usize },
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::Saved { path } => write!(f, "{path} へ保存しました"),
            Outcome::Loaded { nodes, edges } => {
                write!(f, "読み込みました（建物{nodes}件・線{edges}本）")
            }
        }
    }
}

/// できなかったこと。人がすべきことが違うので混ぜない。
///
/// `Eq` は付けない——`LoadError` が壊れた `f64` をそのまま持つため。
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// 壊れた状態は保存しない（`capture` が拒んだ）。盤面と正本のずれを直してから押し直す——
    /// そのまま書くと、次に読んだとき復元で止まる
    CannotCapture(CaptureError),
    /// 書けない（場所・権限・ディスク）
    CannotWrite(WriteError),
    /// 読めない（まだ無い・壊れている）
    CannotLoad(LoadError),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // 「保存しませんでした」と言い切る——「保存できません」だと、何かは書かれたのかもしれないと読める
            Failure::CannotCapture(e) => write!(
                f,
                "保存しませんでした（{e}）。壊れたまま書くと、次に読めなくなります"
            ),
            // 入れ子の括弧にしない——中の理由が括弧を持つことがある
            Failure::CannotWrite(e) => write!(f, "保存できませんでした: {e}"),
            Failure::CannotLoad(e) => write!(f, "読み込めませんでした: {e}"),
        }
    }
}

impl std::error::Error for Failure {}

/// いま保存していない変更が在るか（純関数）。
///
/// # なぜ「変えた」を数えないか
///
/// 判定を `CityGraph::change_count` やフラグで作ると、印を付ける場所を配置・撤去・配線・移動・門・
/// 取り込み・編集・読み直しの全部に置くことになり、1つ忘れた経路がそのまま取りこぼしになる
/// （`change_count` は取り込みと移動を数えない——それが正しい定義だから）。
///
/// 問うのは「いま SAVE を押したら書かれるもの」が「最後に書いた／読んだもの」と違うかだけ。
/// 比べる中身は `capture` が決めるので、保存する項目が増えれば判定も自動で追随する。
///
/// # 起点
///
/// 最後に保存／読み込みした内容、それが無ければ入場直後の姿（[`SandboxSaveState::entry`]・docs/71 R1-5）。
/// どちらも「その時点で SAVE を押したら書かれたもの」なので、入場直後の定義を条件で手書きしない
/// ——手書きすると、保存する項目（倍率・需要）が増えたときに追随せず、変えたのに「変更なし」と出る。
///
/// # 保存できない状態も「未保存」
///
/// `capture` が拒む状態（対応表と正本のずれ）は、押せば理由が出る。「保存済み」に見せると、
/// 直さないまま離れて失う。
pub fn is_unsaved(baseline: &SandboxSave, current: &Result<SandboxSave, CaptureError>) -> bool {
    match current {
        Ok(now) => now != baseline,
        Err(_) => true,
    }
}

/// 保存する需要（docs/61 §5.2a）。入場の途中ではミッションがまだ無いので `Option` で受ける
/// （`ProjectWrite::mission` と同じ理由）。
fn demand_of<'a>(
    mission: &'a Option<Res<crate::content::MissionRes>>,
) -> Option<&'a [sim_core::mission::DemandPoint]> {
    mission.as_ref().map(|m| m.0.demand.as_slice())
}

/// いまの状態を保存できる形にする。保存も判定もここを通る——別々に組み立てると、保存する中身と
/// 比べる中身が食い違う。
fn capture_now(
    city: &CityGraph,
    iac: &IaCState,
    overrides: &SimOverrides,
    curve: &crate::play::design::load::LoadCurve,
    // シナリオの需要（docs/61 §5.2a）。`None` は「触っていない」
    demand: Option<&[sim_core::mission::DemandPoint]>,
) -> Result<SandboxSave, CaptureError> {
    capture(
        city,
        iac.document.as_ref(),
        &iac.bindings,
        &iac.losses,
        // 前回省いたぶんも渡す——渡さないと2回目の保存で番人が外れる
        &iac.omitted,
        &iac.imported_from,
        // 採番の状態を保存する（docs/17 §9.2・docs/20 §1.3）——削除したIDが再利用されないのはこれで決まる
        iac.allocator.next_serial(),
        // シムの上書きも保存する（docs/25 §3）——復元で作り直せない層
        overrides,
        // 倍率も保存する（docs/66 の決めること9）——入れないと SAVE で倍率だけ消え、未保存の判定からも漏れる
        &curve.0,
        // 需要も保存する（倍率と同じ理由）
        demand,
    )
}

/// 入場のたびに落とすもの（`ExportReset` と同じ形）。
///
/// 結果も保存地点も持ち越さない——持ち越すと、空の盤面なのに「保存しました」が出たままになる。
#[derive(bevy::ecs::system::SystemParam)]
pub struct SaveReset<'w> {
    pub input: ResMut<'w, SandboxSaveUi>,
    pub state: ResMut<'w, SandboxSaveState>,
}

impl SaveReset<'_> {
    pub fn clear(&mut self) {
        *self.input = SandboxSaveUi::default();
        *self.state = SandboxSaveState::default();
    }
}

/// HUD が保存の行を描くのに要るもの（Bevy のシステム引数は16までなので束ねる）。
#[derive(bevy::ecs::system::SystemParam)]
pub struct SaveUi<'w> {
    pub input: ResMut<'w, SandboxSaveUi>,
    pub state: Res<'w, SandboxSaveState>,
}

/// 成功の緑・失敗の赤（既存の値をそのまま使う。色の集約は docs/24 段4）。
const OK_COLOR: egui::Color32 = egui::Color32::from_rgb(120, 200, 130);
const NG_COLOR: egui::Color32 = egui::Color32::from_rgb(220, 90, 90);

/// 保存の行（サンドボックスだけ。ファイルの窓の先頭に置く）。
///
/// 未保存の印は走行中も出す。`LOAD` は盤面を置き換えるので、取り込みと同じく設計フェーズだけ。
pub fn panel(ui: &mut egui::Ui, save: &mut SaveUi, in_design: bool) {
    let (input, state) = (&mut *save.input, &*save.state);
    // 1操作＝1行（docs/61 §6.0b）——取り込み・書き出しと同じ見た目。注意書きはボタンと同じ行に置く
    ui.horizontal(|ui| {
        if ui.button("盤面を保存").clicked() {
            input.save_requested = true;
        }
        // 保存先が1つであることを言う——言わないと、前の盤面も残ると読める
        ui.weak("保存先は1つです（前に保存した盤面は上書きされます）");
        // 未保存だけを強調する
        if state.unsaved {
            ui.strong("未保存");
        } else {
            ui.weak("変更なし");
        }
    });
    ui.horizontal(|ui| {
        // 押せない理由は同じ行に出す
        if ui
            .add_enabled(in_design, egui::Button::new("保存した盤面を読み込む"))
            .clicked()
        {
            input.load_requested = true;
        }
        // 押す前に言う——押してから盤面が消えるのが一番悪い
        ui.weak(if in_design {
            "いまの盤面と置き換えます"
        } else {
            "設計中だけ（盤面を置き換えるため）"
        });
    });
    match &state.last {
        None => {}
        Some(Ok(outcome)) => {
            ui.colored_label(OK_COLOR, outcome.to_string());
        }
        // 失敗はその場に出す（出さないと、押しても何も起きないように見える）
        Some(Err(failure)) => {
            ui.colored_label(NG_COLOR, failure.to_string());
        }
    }
}

/// `SAVE` の要求を受けて実際に書く。描画（[`panel`]）から分けてあるのは、描いている最中に
/// ファイルへ触らないため。
///
/// ミッションでは走らない——ミッションの盤面を書くとサンドボックスのセーブが上書きされる。
#[allow(clippy::too_many_arguments)] // BevyのシステムはDIの列挙（`run_load` と同じ）
pub fn run_save(
    mut input: ResMut<SandboxSaveUi>,
    source: Res<PlaySource>,
    city: Res<CityGraph>,
    iac: Res<IaCState>,
    overrides: Res<SimOverrides>,
    // 倍率も保存の対象（docs/66 の決めること9）
    curve: Res<crate::play::design::load::LoadCurve>,
    // シナリオの需要も保存の対象（docs/61 §5.2a）。入場でまだ無いことがある
    mission: Option<Res<crate::content::MissionRes>>,
    file: Res<crate::persistence::sandbox::SandboxSaveFile>,
    mut state: ResMut<SandboxSaveState>,
) {
    if !std::mem::take(&mut input.save_requested) || !source.is_sandbox() {
        return;
    }
    let save = match capture_now(&city, &iac, &overrides, &curve, demand_of(&mission)) {
        Ok(save) => save,
        // 壊れたものを保存しない（盤面は手元に在るので、直して押し直せる）。
        // 保存地点も動かさない（この枝で `state.saved` を触らないこと）
        Err(e) => {
            state.last = Some(Err(Failure::CannotCapture(e)));
            return;
        }
    };
    match write_to_disk(&save, &file) {
        Ok(path) => {
            // 書けたところを保存地点にする——ここから先の変更が「未保存」
            state.saved = Some(save);
            state.last = Some(Ok(Outcome::Saved {
                path: path.display().to_string(),
            }));
        }
        // 保存地点は動かさない。書けていないのに「保存済み」にすると失う
        Err(e) => {
            state.last = Some(Err(Failure::CannotWrite(e)));
        }
    }
}

/// `LOAD` の要求を受けて保存済みを読み込む。
///
/// サンドボックスの設計フェーズだけ（盤面を置き換えるので、`ui::windows::import::run_import` と同じ警戒）。
/// 読めなければ何も触らない——いまの盤面のまま理由を出す。
#[allow(clippy::too_many_arguments)] // BevyのシステムはDIの列挙
pub fn run_load(
    mut input: ResMut<SandboxSaveUi>,
    source: Res<PlaySource>,
    phase: Res<State<Phase>>,
    // 設計を書くのは Command だけ（docs/59 §18.4）——`CityGraph` / `IaCState` / `SimOverrides` を直に受けない
    mut write: crate::play::project::ProjectWrite,
    mut state: ResMut<SandboxSaveState>,
    mut replaced: BoardReplaced,
    mut edit_target: ResMut<crate::play::project::edit::EditTarget>,
    file: Res<crate::persistence::sandbox::SandboxSaveFile>,
    mut guard: ReplaceGuard,
) {
    let confirmed = guard
        .take_confirmed(|what| matches!(what, ReplaceBoard::Load))
        .is_some();
    if !std::mem::take(&mut input.load_requested) && !confirmed {
        return;
    }
    if !source.is_sandbox() || *phase.get() != Phase::Design {
        return;
    }
    let (save, restored) = match load_from_disk(&file) {
        Ok(loaded) => loaded,
        Err(e) => {
            state.last = Some(Err(Failure::CannotLoad(e)));
            return;
        }
    };
    if !confirmed && guard.asks(state.unsaved, ReplaceBoard::Load) {
        return;
    }
    // 設計の確定は Command が持つ（docs/59 §18.4）。正本から盤面への射影もその中（取り込み・編集と同じ関数）
    let migrated = restored.allocator_migrated;
    crate::play::project::apply(
        crate::play::project::ProjectCommand::Load(Box::new(restored)),
        &mut write,
    );
    if migrated {
        // 黙って直さない（docs/17 §9.2）——このセーブは削除の履歴を持たないので、過去に消したIDが再利用されうる
        warn!("{}", iac_core::LogicalIdAllocator::migration_warning());
    }
    // UI 状態は呼び手が落とす（§15.1）。盤面が入れ替わるので、`NodeId` を持つ選択を持ち越すと別の建物を指す
    replaced.clear();
    // 開いたままの編集も落とす——前の正本のリソースを指している
    *edit_target = crate::play::project::edit::EditTarget::default();
    let city = write
        .city
        .as_deref()
        .expect("読み込みは入場より後（盤面が在る）");
    state.last = Some(Ok(Outcome::Loaded {
        nodes: city.graph.nodes().len(),
        edges: city.graph.edges().len(),
    }));
    // 読み込んだ地点が新しい起点。入れるのはファイルの中身であって、射影で直した後の盤面ではない
    // ——写しが古いセーブ（`variant` が正本と食い違う等）を読むと、その場で「未保存」が点く。
    // それは本当のことで、押せばファイルが揃う
    state.saved = Some(save);
}

/// 未保存の判定で保存用の中身を組み立てた回数（docs/71 R4-3）。
///
/// 判定を飛ばしたフレームを外から数えるためだけに在る（測定 `frame_census` と試験が読む）
#[derive(Resource, Debug, Default)]
pub struct UnsavedChecks(pub u64);

/// 未保存かどうかを、比べる材料が変わったフレームだけ決め直す（docs/24 §4 と同じ規律——
/// 保存せず、いまの事実から作る）。
///
/// # 材料が変わったときだけ組み立てることについて（docs/71 R4-3）
///
/// 比べる中身を `capture` に任せる以上、作らずには比べられない（[`is_unsaved`] の理由）。
/// 答えは材料（盤面・正本・上書き・倍率・需要・起点・遊び方）だけで決まるので、どれも
/// 変わっていなければ前の答えのままでよい。
/// 材料を足したら、下の「変わったか」にも足す——足さないと、それだけ変えたときに印が点かない
/// （F5 と同じ漏れ方）。サンドボックス以外では走らせない。
#[allow(clippy::too_many_arguments)]
pub fn track_unsaved(
    source: Res<PlaySource>,
    city: Res<CityGraph>,
    iac: Res<IaCState>,
    overrides: Res<SimOverrides>,
    // 倍率も比べる——見ないと、倍率だけ変えたときに「変更なし」と出る
    curve: Res<crate::play::design::load::LoadCurve>,
    // 需要も同じ（docs/61 §5.2a）
    mission: Option<Res<crate::content::MissionRes>>,
    mut state: ResMut<SandboxSaveState>,
    checks: Option<ResMut<UnsavedChecks>>,
) {
    if !source.is_sandbox() {
        return;
    }
    // 自分が書いた `state` はここでは「変わった」に見えない（Bevy は自分の書き込みを次の回に数えない）。
    // 保存・読み込み・入場が書いたぶんだけが見える
    let inputs_moved = source.is_changed()
        || city.is_changed()
        || iac.is_changed()
        || overrides.is_changed()
        || curve.is_changed()
        // 需要の資源はプレイ中ずっと在る（盤面の系統が `Res` で受ける）。入れ直しは `is_changed` に出る。
        // プレイ中に外す道を作るなら、ここで「外れた」も見る
        || mission.as_ref().is_some_and(|m| m.is_changed())
        || state.is_changed();
    if !inputs_moved {
        return;
    }
    if let Some(mut n) = checks {
        n.0 += 1;
    }
    let now = capture_now(&city, &iac, &overrides, &curve, demand_of(&mission));
    // 入場後に最初に走ったときの姿を起点にする（docs/71 R1-5）——入場（`SaveReset`）で `entry` は
    // 空に戻る。書くのはこの1回だけ（毎フレーム `ResMut` を汚さない）
    if state.saved.is_none()
        && state.entry.is_none()
        && let Ok(entry) = &now
    {
        state.entry = Some(entry.clone());
    }
    let unsaved = match state.saved.as_ref().or(state.entry.as_ref()) {
        Some(baseline) => is_unsaved(baseline, &now),
        // 起点を取れない（保存できない状態のまま入場した）——「保存済み」に見せない
        None => now.is_err(),
    };
    // 変わったときだけ書く（`persistence/progress.rs` の `would_improve` と同じ理由）——
    // `ResMut` は可変で触った時点で「変更あり」になる
    if state.unsaved != unsaved {
        state.unsaved = unsaved;
    }
}
