//! プレイ画面の egui システム（[`ui`]）。上部バー・左右のパネル・前面の窓を、
//! 中身は `panels::` / `windows::` に任せて、呼ぶ順番だけをここが持つ。
//!
//! 描いている最中には設計を書かない（docs/71 S6）。押されたことは
//! [`HudRequests`](crate::play::project::hud_requests::HudRequests) へ積み、
//! `play::project::hud_requests::apply_hud_requests` が描き終えた後に当てる。

use bevy::prelude::*;
use bevy_egui::egui::{LayerId, Ui, UiBuilder};
use bevy_egui::{EguiContexts, egui};

use crate::GameState;
use crate::content::PlaySource;
/// 結合テストからの入口（docs/42 段2）。`panels` は `pub(crate)` なので、
/// 純関数の試験のためにモジュールを公開せず、再輸出1本で足りるようにしてある。
pub use crate::play::ui::panels::region_view::region_badge_lines;
/// `region_badge_lines` と同じ理由の再輸出。
pub use crate::play::ui::panels::top_bar::fixed_width;

use crate::play::Phase;
use crate::play::input::wiring::{SelectedEdge, wiring_allowed};
use crate::play::placement::{SelectedNode, SelectedService};
use crate::play::simulation::run::SimRes;

/// 依頼と達成条件を左パネルの先頭に固定する、最小の高さ（px）。
///
/// 固定するぶん（依頼3行・達成条件・診断の枠・下端の道具）は合わせて 400px ほどあり、
/// これより低いと、送れる欄に建物の一覧がほとんど残らない。
const MISSION_HEAD_MIN_HEIGHT: f32 = 600.0;

/// パレットの画面側の状態（選択そのものは `SelectedService`）。
///
/// 盤面の状態ではないので `BoardSelection` には入れない——
/// 絞り込みの文字列は、盤面を作り直しても意味が変わらない。開いている行は持たない（docs/20 §2）。
#[derive(Resource, Default)]
pub struct PaletteUi {
    pub filter: String,
}

/// HUDが読む選択の状態。
///
/// bevy のシステム引数の上限（16）に収めるための束。意味のうえでも
/// 「いま何が選ばれているか」でひとまとまり。
#[derive(bevy::ecs::system::SystemParam)]
pub struct Selection<'w> {
    pub service: ResMut<'w, SelectedService>,
    pub node: ResMut<'w, SelectedNode>,
    pub edge: ResMut<'w, SelectedEdge>,
    /// ドラッグ中の配線の判定。線と同じものを文言でも出す
    pub link_hint: ResMut<'w, crate::play::input::wiring::LinkHint>,
}

#[allow(clippy::too_many_arguments)] // Bevyのシステム引数はDIの列挙であり分割する意味がない
/// 取り込みと書き出しの画面状態を1つにまとめる。
///
/// bevy のシステム引数の上限（16）に収めるための束。IaC 関連を1つずつ足すとすぐ超える。
#[derive(bevy::ecs::system::SystemParam)]
pub struct IaCPanels<'w> {
    // 正本（`IaCState`）はここに無い（docs/59 §18.10）——`ProjectWrite` が持つ。
    // ここにも持たせると同じリソースを2度可変で取り、起動時に落ちる（B0002）。
    pub import: crate::play::ui::windows::import::ImportUi<'w>,
    pub export: crate::play::ui::windows::export::ExportUi<'w>,
    /// いま開いている編集（docs/18 §5.5）
    pub editing: ResMut<'w, crate::play::project::edit::EditTarget>,
    /// IaC DETAILS を全件出すか（docs/18 §5.7）
    pub scope: ResMut<'w, DetailScopeUi>,
    /// ゴーストが出ているマス（docs/36 段2）。
    ///
    /// 入り先を決めるのは落としたマスなので、SUBNET 欄は読み取りにしてある（docs/36 §5.0）。
    pub ghost_aim: Res<'w, crate::play::placement::GhostAim>,
    /// シムの上書きと入口（docs/25）。`hud::ui` の引数を上限内に収めるため入れ子にしてある。
    ///
    /// `IaCState` の中ではない——ここは bevy の DI の束であって器ではないので、
    /// 「書き出しが上書きに触れない」を器で分けておく契約（docs/25 §3）は保たれる。
    pub sim: crate::play::ui::sim_section::SimPanel<'w>,
    /// 確認待ちの囲い間移動（docs/28 §4.2.2・段4）。
    ///
    /// 窓を描く `hud::ui` と、答えを当てる `hud_requests::apply_hud_requests` の両方が使う
    /// （どちらもこの束を受ける）
    pub pending_move: ResMut<'w, crate::play::placement::subnet_move_window::PendingSubnetMove>,
    /// 答え待ちのネットワーク操作（docs/37 §4.3）。
    ///
    /// `pending_move` と同じく、窓を描く側と答えを当てる側の両方が使う
    pub pending_network: ResMut<'w, crate::play::ui::windows::network_op::PendingNetworkOp>,
    /// 答え待ちのリソース削除（docs/64 段A）。`pending_network` と同じく両方が使う
    pub remove_resource:
        ResMut<'w, crate::play::ui::windows::remove_resource::PendingRemoveResource>,
    /// 答え待ちの既定ネットワーク復元（docs/63 §2）。`pending_network` と同じく両方が使う
    pub restore_network: ResMut<'w, crate::play::ui::windows::restore_network::PendingRestore>,
    /// 検索の窓に打った字（docs/65）。結果は持たない（索引になる・docs/65 §2）。
    pub search: ResMut<'w, crate::play::ui::windows::search::SearchInput>,
    /// 処理能力の窓が開いているか（docs/66 §6）。画面の一時状態で、中身は毎フレーム
    /// `capacity::overview` で組み直す。
    pub capacity: ResMut<'w, crate::play::ui::windows::capacity::CapacityWindow>,
    /// 負荷の窓に打っている字（docs/66 の決めること8）。入口の rps の正本は `Graph::Node.traffic`。
    pub load_draft: ResMut<'w, crate::play::design::load::LoadDraft>,
    /// 盤面へ掛かっている倍率（同上）。新しく保存するのはこれだけ。
    pub curve: ResMut<'w, crate::play::design::load::LoadCurve>,
    /// 時刻駆動のジョブの正本（docs/66 の決めること3）。設計の一部なので
    /// `TransientUiReset` には入れない。
    pub jobs: Res<'w, crate::play::design::jobs::ProjectJobs>,
    /// 操作の結果の報せ（docs/24 §4）。診断と別の器——混ぜると、
    /// やり直せば消える失敗が「いまの状態」の顔をして残る。
    pub notices: ResMut<'w, crate::play::diagnostics::notice::Notices>,
}

/// IaC DETAILS の表示範囲（docs/18 §5.7）。
///
/// 画面で1つ——ノードごとに覚えると、選ぶたびに表示量が変わる理由が分からなくなる。
/// 既定は絞り込み（`false`）。
#[derive(Resource, Default)]
pub struct DetailScopeUi(pub bool);

// Bevy のシステム引数は DI の列挙。上限は16なので、足すときは意味の近いものを束ねる
#[allow(clippy::too_many_arguments)]
pub fn ui(
    mut contexts: EguiContexts,
    phase: Res<State<Phase>>,
    mut next: ResMut<NextState<Phase>>,
    mut next_game: ResMut<NextState<GameState>>,
    // 画面がいま何を映しているか（前面の窓・盤面の層・リージョン別カメラ・docs/28 §1）
    mut screen: crate::play::rendering::board_view::ScreenState,
    // 設計は読むだけの束で受ける（docs/71 R6-1z）——描くだけのフレームで設計を変更扱いにしない
    design_state: crate::play::project::ProjectRead,
    mut sel: Selection,
    mut sim: Option<ResMut<SimRes>>,
    source: Res<PlaySource>,
    mut sandbox: ResMut<crate::play::SandboxSetup>,
    mut iac: IaCPanels,
    mut palette_ui: ResMut<PaletteUi>,
    mut view: crate::play::input::camera_pan::BoardViewUi,
    // 保存・読み込み
    mut save: crate::play::ui::windows::save::SaveUi,
    mut requests: ResMut<crate::play::project::hud_requests::HudRequests>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let crate::play::project::ProjectRead {
        city,
        mission,
        iac: design,
        overrides,
        catalog,
    } = &design_state;
    // 入場の途中では盤面もミッションもまだ無い。この画面は在るときだけ描く
    let Some(city) = city.as_deref() else {
        return Ok(());
    };
    let Some(mission) = mission.as_deref() else {
        return Ok(());
    };
    let design: &crate::play::design::document::IaCState = design;
    let overrides: &crate::sim_overrides::SimOverrides = overrides;
    let catalog: &crate::content::CatalogRes = catalog;
    let m = &mission.0;
    // 配線を触れるのは設計フェーズか、実行中の一時停止のとき（07 §5）
    let can_wire = wiring_allowed(phase.get(), sim.as_deref());

    // egui 0.35: パネルはビューポート全域の root Ui に対して描く（Window系は従来どおり ctx）
    let mut root = Ui::new(
        ctx.clone(),
        "viewport".into(),
        UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );

    // 今フレームのパネル領域を採り直す。前フレームの矩形が残ると、
    // 消えたインスペクタの跡地で盤面の操作が止まる
    view.panels.0.clear();

    // --- 診断（docs/24 §4）---
    //
    // 保存せず、いまの事実から毎回作る。左右のパネルが同じ集合を絞って描くので、
    // ここで一度だけ作って両方へ渡す（パネルごとに作ると食い違う）。導出の入口と頻度は
    // 変えていない（docs/24 §9 段2）——ここは出来ている事実を表示用の器へ移すだけ。
    //
    // 盤面の事実も渡す（docs/49 §4）——正本だけでは「DB へ到達する経路が無い」が言えない。
    // `None` を渡すとこの診断が静かに消えるので、`tests/hud_navigation.rs` が
    // 画面に出ることを確かめている（docs/71 R3-2 まとまり F4）
    let diagnostics = crate::play::diagnostics::collect(
        design,
        Some(crate::play::diagnostics::BoardFacts {
            graph: &city.graph,
            catalog: &catalog.0,
            clear: &m.clear,
            // 正本のジョブ——設計中でも「宛先が消えた」を言えるように
            jobs: &iac.jobs.0,
        }),
    );

    // --- 入口の合計（docs/25 §5）---
    //
    // シムと同じ `sim_core::injected_total` から取る。画面で数え直すと、
    // シムの `requested_rps` と食い違ったまま気付けない
    let injected_rps = sim_core::injected_total(&city.graph, &catalog.0);

    // --- SIMULATION の設定で決まった操作（docs/25 §7）---
    //
    // 集めて頼みごとへ積む。`Vec` なのは、候補を押すのと rps の欄の確定が
    // 同じフレームに決まりうるからで、`Option` だと後の1件が前の1件を黙って捨てる
    let mut sim_edits: Vec<crate::play::ui::sim_section::SimEdit> = Vec::new();
    // 診断の行から「上書きを開いてくれ」と言われたリソース（docs/25 §3）
    let mut open_override: Option<iac_core::LogicalId> = None;
    // 診断の行から「消してくれ」と言われたリソース（docs/64 段A）。確認の窓を開くだけ
    let mut remove_resource: Option<iac_core::LogicalId> = None;
    // 診断の行・処理能力の総覧から「この建物へ行く」と言われたノード（14b ⓑ）。
    // 描いている最中に選択もカメラも触らない——他のパネルが動いた後の前提で描かれる
    let mut go_to_node: Option<sim_core::NodeId> = None;

    // いま盤面に関わっているリージョン（docs/28 §1.2）。ノードと `place_region` から毎フレーム作る。
    // Global（CloudFront 等）は `effective_region` が `None` を返すので除かれる
    let regions_now = crate::play::rendering::board_view::regions_in_play(
        city.graph
            .nodes()
            .iter()
            .map(|n| city.effective_region(&catalog.0, n.id)),
        &sandbox.place_region,
    );

    // --- 上部バー: フェーズ・時刻・操作 ---
    //
    // 上部バーを左右パネルより先に描く。順番を変えてはならない（docs/31）——
    // egui のパネルの内側 Ui の Id は `root` にそれまで作られた子の個数に依存するので、
    // 後に描くと、右インスペクタが現れる／消えるたびに上部バー配下の Id が総入れ替えになり、
    // `warn_if_rect_changes_id` の赤枠が出る。空パネルを常設して個数を合わせる案は採らない
    // ——パネルを足すたびに同じ罠が復活する（docs/31 §B）。
    //
    // 操作は常にボタンでも出す（キーを知らないと走らせられない）。判断は `controls` の
    // 純関数1本で、キーと同じ `Command` を作り、同じ `apply_command` を通る
    let mut bar = crate::play::input::controls::controls(
        *phase.get(),
        sim.as_deref()
            .map(crate::play::simulation::run::SimRes::snapshot),
        m.start_min,
    );
    // 概要では実行の操作を出さない（docs/28 §1.3）。キーは `run_if(not(is_overview))` で
    // 止まるが、egui のボタンはその条件を通らない。押せなくするのではなく出さない
    if matches!(
        *screen.view,
        crate::play::rendering::board_view::BoardView::Overview
    ) {
        bar = bar.without_commands();
    }
    // 整列は設計中だけ（建物を動かせるのと同じ）。窓が出ている間も出さない——名前を決める窓は
    // 後ろを押せるので、選んであるマスを整列で埋めてしまう
    let arrange = (*phase.get() == Phase::Design && !screen.dialog.any_open())
        .then(|| crate::play::placement::arrange::offer(city, &screen.projection, &catalog.0))
        .flatten();
    // 中身は `panels::top_bar`（docs/42 段2）——押されたことは返り値で受ける
    let top = crate::play::ui::panels::top_bar::top_bar(
        &mut root,
        &bar,
        sim.as_deref(),
        city,
        &catalog.0,
        &regions_now,
        source.is_sandbox(),
        &mut screen.view,
        &mut sandbox.place_region,
        arrange,
    );
    requests.arrange = top.arrange;
    // 切り替えると建物が消えたように見える——その場で言う
    if top.switched_region {
        iac.notices.post(
            crate::play::diagnostics::notice::Topic::Board,
            crate::play::diagnostics::notice::NoticeStyle::Success,
            "表示・配置先の地域を切り替えました。既存の建物は移動しません",
        );
    }
    // 未保存のまま離れるときだけ訊く（docs/50 §4.2 判断6）——戻ると `enter_sandbox` が
    // 正本・上書き・保存状態を落とすので、その回の作業が消える
    if top.go_missions {
        crate::play::ui::windows::confirm::request_leave(
            save.state.unsaved,
            &mut screen.dialog,
            &mut screen.pending_leave,
            &mut sel.node,
            &mut next_game,
            source.is_sandbox(),
        );
    }
    if screen
        .dialog
        .is_open(crate::dialogs::FrontWindow::ConfirmLeave)
    {
        let answer = crate::play::ui::windows::confirm::leave_window(
            ctx,
            crate::content::missions_available(),
        );
        crate::play::ui::windows::confirm::settle_leave(
            answer,
            &mut screen.dialog,
            &mut screen.pending_leave,
            &mut sel.node,
            &mut next_game,
            source.is_sandbox(),
        );
    }
    // 未保存のまま盤面を丸ごと置き換える確認。頼んだ系統（読み込み・取り込み・読み直し）が開く
    if screen
        .dialog
        .is_open(crate::dialogs::FrontWindow::ConfirmReplace)
    {
        let answer =
            crate::play::ui::windows::confirm::replace_window(ctx, &screen.pending_replace);
        crate::play::ui::windows::confirm::settle_replace(
            answer,
            &mut screen.dialog,
            &mut screen.pending_replace,
        );
    }
    // 画面の切替はここで当てる（docs/42 段2）——上部バーの中で書くと、後続のパネルが
    // 切り替わった後の前提で描かれる。位置は左パネルより前
    if top.go_overview {
        *screen.view = crate::play::rendering::board_view::BoardView::Overview;
    }
    if top.open_settings {
        screen.dialog.open(crate::dialogs::FrontWindow::Settings);
    }
    let command = top.command;

    // --- 左パネル: パレット / メーター / インスペクタ ---
    let left = egui::Panel::left("mission")
        // 幅を固定するのは文字の折り返しを防ぐため（赤枠の対策ではない・docs/31）。
        // 320: 最長のサービス行が 260 では折り返した（2026-07-30 利用者指摘）
        .exact_size(320.0)
        .show(&mut root, |ui| {
            // --- 依頼と達成条件（2026-12-24 UI チェック 6）---
            //
            // ミッションでは先頭に固定する——何を作るのかより先に注意が並ぶと、それを解くのが
            // 依頼に見える。低い画面では固定しない（建物の一覧が潰れて選べなくなる）。
            let head_on_top =
                !source.is_sandbox() && ui.available_height() >= MISSION_HEAD_MIN_HEIGHT;
            if head_on_top {
                crate::play::ui::panels::left_input::mission_head(ui, m);
                crate::play::ui::panels::left_input::goals(ui, m, sim.as_deref());
                ui.separator();
            }
            // --- 診断の要約枠（docs/24 §6）---
            //
            // スクロールの外に置く——中に置くと、長い左パネルでは画面外へ流れ、
            // egui が描画そのものを省く（「畳んでいると見えない」と同じ不具合）。
            // フェーズでもサンドボックスでも絞らない（空なら1行も描かない）。
            // AWS で使うときだけの注意は、下端の書き出しのそばへ分ける。
            //
            // 戻り値は要求だけ（docs/25 §3・docs/64 段A）——上書きは既存の器へ、消すは確認の窓へ。
            let found = crate::play::diagnostics::split_summary(&diagnostics);
            let mut asked = crate::play::diagnostics::frame(
                ui,
                "diag_summary",
                &found.board,
                // 要約枠からは飛べる（14b ⓑ）
                true,
            );
            // --- 盤面の報せ（docs/24 §7.1・docs/50 §4.2 判断9）---
            //
            // スクロールの外（診断の要約枠と同じ理由）。
            crate::play::ui::panels::left_input::board_notices(ui, iac.notices.on_the_board());
            // --- FILE を開くボタン（docs/26 契約5）---
            //
            // パネルの下端に固定する（未保存の印が見えないと、保存を押し忘れる）。
            // 中身（SAVE・LOAD・IaC 取り込み・書き出し）は窓の中にあり、左パネルに
            // 常設の節は置かない。ミッションでも出す（docs/20 §1.8）。窓の中で何を出すかは
            // `windows::file` が決める（ここで判断すると2箇所になる）。
            //
            // 常設の入口（FILE・さがす・処理能力・負荷）は横に並べる。どれも窓を開くだけの小さな入口。
            // 書き出しに関することは、書き出しの入口のそばにまとめる。
            egui::Panel::bottom("left_tools")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    // 字を付けたので、未保存と出ると1行に入らない——折り返す
                    ui.horizontal_wrapped(|ui| {
                        crate::play::ui::windows::file::file_button(
                            ui,
                            &mut screen.dialog,
                            save.state.unsaved,
                        );
                        // --- さがす（docs/65 §6）---
                        //
                        // 常設する（利用者判断）——キーボードだけでは見つからない。
                        if crate::play::ui::windows::search::search_button(ui, &mut screen.dialog) {
                            crate::play::ui::windows::search::open(
                                &mut screen.dialog,
                                &mut iac.search,
                            );
                        }
                        // --- 処理能力（docs/66 §6）---
                        //
                        // 常設する（利用者判断・理由は 🔍 と同じ）。どちらも見るための道具なので隣に置く。
                        if crate::play::ui::windows::capacity::capacity_button(ui, &screen.dialog) {
                            iac.capacity.open = true;
                        }
                        // --- 負荷（docs/66 の決めること8）---
                        //
                        // 📊 の隣（「見る」と「入れる」を並べる）。打ちかけは開いたときに盤面から作る。
                        if crate::play::ui::windows::load::load_button(ui, &screen.dialog) {
                            *iac.load_draft = crate::play::design::load::LoadDraft::from_board(
                                city,
                                &catalog.0,
                                &iac.curve.0,
                                // シナリオの需要はミッションでは触らせない（docs/61 §5.2a）——
                                // 作者が書いた需要は作者のもの（docs/66 の決めること4 と同じ規律）
                                source.is_sandbox().then_some(m.demand.as_slice()),
                            );
                            screen.dialog.open(crate::dialogs::FrontWindow::Load);
                        }
                    });
                    // --- いま書き出せるか（docs/14 の 14b ⓒ）---
                    //
                    // 判定は既に出ている診断を数えるだけ（`diagnostics::blocks_export` が code ごとに決める）。
                    ui.weak(crate::play::diagnostics::export_line(&diagnostics));
                    for row in [
                        crate::play::diagnostics::export_reasons(ui, &found.export),
                        crate::play::diagnostics::aws_notes(ui, &found.aws, source.is_sandbox()),
                    ] {
                        if row != crate::play::diagnostics::RowAction::None {
                            asked = row;
                        }
                    }
                });
            match asked {
                crate::play::diagnostics::RowAction::OpenOverride(id) => {
                    open_override = Some(id);
                }
                crate::play::diagnostics::RowAction::Remove(id) => {
                    remove_resource = Some(id);
                }
                // その建物へ行く（14b ⓑ）——下の `go_to_node` の経路を使い、診断側に再実装しない
                crate::play::diagnostics::RowAction::Go(node) => {
                    go_to_node = Some(node);
                }
                crate::play::diagnostics::RowAction::None => {}
            }
            if source.is_sandbox() {
                // --- 既定ネットワークを戻す（docs/63 §2）---
                //
                // 建物を選ばずに押せる場所が要る（取り込みで一式が消えると、インスペクタから辿れない）。
                // 揃っているときは出さない。押すと確認の窓を開くだけ。
                if let crate::iac::author::RestorePlan::Restorable(missing) =
                    crate::iac::author::plan_restore(design.resources())
                    && ui
                        .button(format!(
                            "不足しているネットワーク部品を追加（{}件）",
                            missing.len()
                        ))
                        .clicked()
                    && !screen.dialog.any_open()
                {
                    crate::play::ui::windows::restore_network::open(
                        &mut screen.dialog,
                        &mut iac.restore_network,
                        crate::play::ui::windows::restore_network::restoring_from(&missing),
                    );
                }
                ui.separator();
            }
            // 縦スクロール: 窓の高さによっては下の方が画面外に消えて触れなくなる。
            // `auto_shrink` を切るのは、中身が短いときに幅が縮んでパネル幅とずれ、
            // egui の「同じ矩形なのに ID が違う」警告を誘発するのを避けるため
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // 中身は `panels::left_input`（docs/42 §2.7）
                    if !head_on_top {
                        crate::play::ui::panels::left_input::mission_head(ui, m);
                        if !source.is_sandbox() {
                            crate::play::ui::panels::left_input::goals(ui, m, sim.as_deref());
                        }
                    }
                    // スキップ要求は返り値で受ける（パネルはシムに書かない。実処理は `run::tick_sim`）
                    let skip_to = crate::play::ui::panels::left_input::clock(
                        ui,
                        m,
                        injected_rps,
                        // 絵にも走行と同じ関数で倍率を掛ける（掛けないと「打った値と絵が違う」）
                        &crate::play::design::load::effective(&iac.curve, source.is_sandbox()),
                        sim.as_ref().and_then(|s| s.last.as_ref()),
                    );
                    if let Some(target) = skip_to
                        && let Some(s) = sim.as_mut()
                    {
                        s.skip_to = Some(target);
                    }
                    ui.separator();

                    // --- リージョン（docs/07 §10・05 §6.6） ---
                    //
                    // サービス一覧より上に置く（建てる前に見る情報。下だとパネルの下端を突き抜ける）。
                    // サンドボックスでは出さない（docs/61 §6.0）——すぐ下の `sandbox_region` が
                    // 同じことを操作つきで言う。
                    if !source.is_sandbox() {
                        crate::play::ui::panels::left_readonly::region_summary(
                            ui, m, city, &catalog.0,
                        );
                    }
                    // --- サンドボックス: リージョンを画面から選ぶ ---
                    //
                    // 中身は `panels::left_input::sandbox_region`（docs/42 §2.7）。届け先が3つあるので、
                    // 当てる側は `project::apply_demand_region` の1本を通る
                    if let Some(demand) = crate::play::ui::panels::left_input::sandbox_region(
                        ui,
                        &catalog.0,
                        source.is_sandbox(),
                        &sandbox.demand_region,
                        &sandbox.place_region,
                    ) {
                        requests.picked_origin = Some(demand);
                    }

                    // --- SERVICES: Role別・1サービス1行・絞り込み ---
                    //
                    // 中身は `panels::left_input::services`（docs/42 §2.7）。選んだものは返り値で受ける
                    match crate::play::ui::panels::left_input::services(
                        ui,
                        m,
                        &catalog.0,
                        &mut palette_ui.filter,
                        &sel.service.0.clone(),
                    ) {
                        crate::play::ui::panels::left_input::Picked::Unchanged => {}
                        crate::play::ui::panels::left_input::Picked::Set(next) => {
                            sel.service.0 = next;
                        }
                    }

                    crate::play::ui::panels::left_input::observations(
                        ui,
                        m,
                        city,
                        &catalog.0,
                        sim.as_deref(),
                        source.is_sandbox(),
                    );

                    // --- 配線 ---
                    crate::play::ui::panels::left_readonly::wiring_summary(ui, city, can_wire);
                    // --- IaC 取り込み・書き出しはここに無い（docs/26）---
                    //
                    // FILE の窓の中にある。常設の節を置くと縦を消費し、診断が見えない場所へ落ちる
                });
        });
    view.record_panel(left.response.rect);

    // --- 右パネル: 接続線のインスペクタ（建物とは排他） ---
    //
    // 中身は `panels::inspector_edge`（docs/42 §2.10）。線を切るのも選択を外すのも返り値で受ける
    //
    // 建物が選ばれているあいだは描かない——2つのパネルは同じ識別子（`RIGHT_INSPECTOR_ID`）なので、
    // 両方描くと同じ ID を2度使う。選ぶ側も排他にしてある（線を押すと建物の選択を外し、
    // 建物へ行くと線の選択を外す）ので、ここは取りこぼしの受け皿
    if let Some((from, to)) = sel.edge.0
        && sel.node.0.is_none()
    {
        let edge = crate::play::ui::panels::inspector_edge::edge_inspector(
            &mut root,
            city,
            sim.as_ref().and_then(|s| s.last.as_ref()),
            from,
            to,
            can_wire,
            &design.bindings,
            &catalog.0,
        );
        if edge.cut {
            requests.cut_edge = Some((from, to));
        }
        if edge.deselect {
            sel.edge.0 = None;
        }
        view.record_panel(edge.rect);
    }

    // 編集で決まった操作。頼みごとへ積み、当てる系統が描き終えた後に正本を書く。
    //
    // 1つに絞らない——欄が常時開くので、1フレームに2件決まることがある
    // （打っていた欄からフォーカスが外れると同時に、別の行のトグルが押される）。
    let mut edit_actions: Vec<crate::play::project::edit::EditAction> = Vec::new();
    // 押されたネットワーク操作（docs/37 §4.3）。ここでは意図を受け取るだけで、
    // 確認窓の答えを当てる側が `author::apply_network` の1本を通る
    let mut network_op: Option<iac_core::network_ops::NetworkOp> = None;

    // 撤去する建物。束にしない——撤去ボタンを描くのは選択中の1ノードのインスペクタだけ。
    // マスではなく `NodeId` で覚える——帯へ射影された Global（CloudFront）は座標から引けない。
    let mut demolish_at: Option<sim_core::NodeId> = None;

    // --- 右パネル: インスペクタ（選択ノードのプロパティ表示・編集） ---
    //
    // 中身は `panels::inspector::node`（docs/42 §2.12）。撤去・門の開閉・選択の解除は返り値で受ける
    if let Some(id) = sel.node.0 {
        match city.graph.node(id).cloned() {
            None => sel.node.0 = None, // 撤去済みノードの選択を掃除
            Some(node) => {
                let out = crate::play::ui::panels::inspector::node::node_inspector(
                    &mut root,
                    id,
                    &node,
                    m,
                    city,
                    &catalog.0,
                    sim.as_deref(),
                    design,
                    overrides,
                    *phase.get(),
                    &diagnostics,
                    &mut edit_actions,
                    &mut sim_edits,
                    &mut iac.sim.traffic,
                    &mut iac.sim.tokens,
                    &mut iac.editing,
                    &mut iac.scope,
                    &mut network_op,
                    crate::play::project::TuneRule::of(*source, m),
                );
                // 門の反転とシムへの反映は対——片方だけだと盤面とシムがずれる
                if out.toggle_gate {
                    requests.toggle_gate = Some(id);
                }
                if out.demolish {
                    demolish_at = Some(id);
                }
                if let Some(logical) = out.open_override {
                    open_override = Some(logical);
                }
                if out.deselect {
                    sel.node.0 = None;
                }
                view.record_panel(out.rect);
            }
        }
    }

    // --- 建物が無いリソースの SIMULATION 上書き（docs/25 §3）---
    //
    // 盤面に出ないリソース（`InstanceType: p4d.24xlarge` 等）は診断の行を入口にする。
    // 開く先は右パネルと同じ `ui::sim_section::capacity_section`。
    // 要求を先に当て、左パネルで押されたぶんを同じフレームの窓に反映する
    if let Some(logical) = open_override {
        iac.sim.target.0 = Some(logical);
    }
    // 消す確認を開く（docs/64 段A）。窓は1つしか出せないので、別の窓が出ているなら開かない
    if let Some(logical) = remove_resource
        && !screen.dialog.any_open()
    {
        // 参照元は正本から導く——画面で数え直さない
        let referrers =
            crate::play::ui::windows::remove_resource::referrers_of(design.resources(), &logical);
        crate::play::ui::windows::remove_resource::open(
            &mut screen.dialog,
            &mut iac.remove_resource,
            crate::play::ui::windows::remove_resource::Removing {
                id: logical,
                referrers,
            },
        );
    }
    // --- 処理能力の総覧（docs/66 §6）---
    //
    // `go_to_node` を当てる前に描く——行から建物へ行く経路を1本に保つ（総覧専用の
    // 切替・選択・カメラを作らない）。中身は毎フレーム組み直す（索引を持たない）。
    {
        let here = match &*screen.view {
            crate::play::rendering::board_view::BoardView::Region(r) => Some(r.as_str()),
            _ => None,
        };
        let overview = crate::play::simulation::capacity::overview(
            city,
            &catalog.0,
            &design.bindings,
            sim.as_ref().and_then(|s| s.last.as_ref()),
            &iac.jobs.0,
        );
        if let Some(node) =
            crate::play::ui::windows::capacity::window(ctx, &mut iac.capacity, &overview, here)
        {
            go_to_node = Some(node);
        }
    }
    if let Some(logical) = iac.sim.target.0.clone() {
        // 正本から消えたら窓ごと閉じる（撤去・置き換え取り込み）
        if design
            .document
            .as_ref()
            .is_none_or(|d| !d.resources.contains(&logical))
        {
            iac.sim.target.0 = None;
        } else {
            // 建物が出たならその型も出す（窓のままでも「いま何で動いているか」が読める）
            let running = design
                .bindings
                .owner_of(&logical)
                .and_then(|node| city.graph.node(node))
                .map(|n| n.service.variant.clone());
            let capacity = crate::play::ui::sim_section::capacity_view(
                design.document.as_ref(),
                &logical,
                overrides,
                &catalog.0,
                crate::play::project::TuneRule::of(*source, m),
            );
            crate::play::ui::sim_section::override_window(
                ctx,
                &mut iac.sim.target.0,
                &capacity,
                running.as_deref(),
                &mut sim_edits,
            );
        }
    }

    // --- FILE ダイアログ（docs/26）---
    //
    // 条件を付けずに毎フレーム呼ぶ——閉じている間にドロップの受け口を落とす必要があり、
    // 呼ばないフレームがあると「窓を閉じたのに落とすと取り込まれる」が復活する（docs/26 §6.1）
    crate::play::ui::windows::file::ui(
        ctx,
        &mut screen.dialog,
        &mut save,
        design,
        &mut iac.import,
        &mut iac.export,
        Some(crate::play::ui::windows::export::DeployBoard {
            graph: &city.graph,
            overrides,
        }),
        source.is_sandbox(),
        matches!(phase.get(), Phase::Design),
    );

    // --- さがす（docs/65）---
    //
    // 開いている間は毎フレーム探す——結果を溜めない（docs/65 §2）。
    if screen.dialog.is_open(crate::dialogs::FrontWindow::Search) {
        let hits = crate::play::ui::board_search::find(
            &iac.search.query,
            city,
            design,
            &catalog.0,
            &diagnostics,
        );
        let here = match &*screen.view {
            crate::play::rendering::board_view::BoardView::Region(r) => Some(r.as_str()),
            _ => None,
        };
        match crate::play::ui::windows::search::window(
            ctx,
            &mut screen.dialog,
            &mut iac.search,
            &hits,
            here,
        ) {
            // 盤面に在る（docs/65 §4 系統A）——当てるのは下の1か所
            crate::play::ui::windows::search::Answer::Go(node) => {
                go_to_node = Some(node);
            }
            // 盤面に無いものは押せない行——当てる答えが無い（`windows::search` の注記）
            crate::play::ui::windows::search::Answer::Waiting
            | crate::play::ui::windows::search::Answer::Close => {}
        }
    }

    // 建物へ行く（14b ⓑ）: 切替 → 選択 → カメラ。診断・総覧・検索の入口ごとに作らない
    if let Some(node) = go_to_node {
        use crate::play::rendering::board_view::BoardView;
        let region = match city.effective_region(&catalog.0, node) {
            Some(r) => Some(r),
            // `GLOBAL` 帯は地域の画面にだけ出る。概要からは、直前に見ていた地域へ入る
            None if matches!(&*screen.view, BoardView::Overview) => {
                Some(sandbox.place_region.as_str())
            }
            None => None,
        };
        if let Some(r) = region
            && !matches!(&*screen.view, BoardView::Region(here) if here == r)
        {
            *screen.view = BoardView::Region(r.to_owned());
        }
        *sel.node = crate::play::placement::SelectedNode(Some(node));
        // 建物と線の選択は排他（`wiring` の線を押したときと対）——残すと右パネルが線のまま
        sel.edge.0 = None;
        view.focus.0 = Some(node);
    }

    // --- ネットワーク部品の操作（docs/37 段3）---
    //
    // 押された意図は例外なく確認の窓へ。`plan` で断られたら、理由を出して窓を開かない
    if let Some(op) = network_op.take()
        && let Some(document) = design.document.as_ref()
    {
        match iac_core::network_ops::plan(&document.resources, &op) {
            Ok(plan) => crate::play::ui::windows::network_op::open(
                &mut screen.dialog,
                &mut iac.pending_network,
                crate::play::ui::windows::network_op::PendingOp { op, plan },
            ),
            Err(why) => iac.notices.post(
                crate::play::diagnostics::notice::Topic::Board,
                crate::play::diagnostics::notice::NoticeStyle::Failure,
                why.to_string(),
            ),
        }
    }
    // 窓に出す名前は `author::peek_names` に訊く——別に数えると、実際に採番される名前と食い違う
    let peeked = match (iac.pending_network.0.as_ref(), design.document.as_ref()) {
        (Some(p), Some(doc)) => crate::iac::author::peek_names(doc, &design.allocator, &p.plan),
        _ => Vec::new(),
    };
    let answer = crate::play::ui::windows::network_op::window(
        ctx,
        &screen.dialog,
        &iac.pending_network,
        &peeked,
    );
    // 答えが出たフレームだけ積む（docs/71 R4-1）——待っているだけのフレームで
    // 当てる系統に正本を変更扱いさせない
    if !matches!(
        answer,
        crate::play::ui::windows::network_op::Answer::Waiting
    ) {
        requests.network_answer = Some(answer);
    }

    // 既定ネットワークの復元（docs/63 §2）。答えは頼みごとへ積む
    let answer = crate::play::ui::windows::restore_network::window(
        ctx,
        &screen.dialog,
        &iac.restore_network,
    );
    if !matches!(
        answer,
        crate::play::ui::windows::restore_network::Answer::Waiting
    ) {
        requests.restore_network_answer = Some(answer);
    }

    // 盤面に出ないリソースの削除（docs/64 段A）。答えは頼みごとへ積む
    let answer = crate::play::ui::windows::remove_resource::window(
        ctx,
        &screen.dialog,
        &iac.remove_resource,
    );
    if !matches!(
        answer,
        crate::play::ui::windows::remove_resource::Answer::Waiting
    ) {
        requests.remove_resource_answer = Some(answer);
    }

    // 囲いをまたぐ移動の確認（docs/28 §4.2.2・段4）。答えは頼みごとへ積み、
    // 当てる系統が移した編集を欄の編集の後ろへ足して1度に当てる
    let answer =
        crate::play::placement::subnet_move_window::window(ctx, &screen.dialog, &iac.pending_move);
    if !matches!(
        answer,
        crate::play::placement::subnet_move_window::Answer::Waiting
    ) {
        requests.subnet_answer = Some(answer);
    }
    requests.edits.append(&mut edit_actions);

    // 撤去は頼みごとへ積む——当てる系統が、同じフレームの編集を当てた後に
    // 盤面の右クリックと同じ1本（`ui::windows::confirm::request_removal`）を通す
    requests.demolish = demolish_at;

    // --- 撤去の確認（docs/50 §4.2 判断6）---
    if screen
        .dialog
        .is_open(crate::dialogs::FrontWindow::ConfirmRemove)
    {
        let answer = crate::play::ui::windows::confirm::remove_window(ctx, &screen.pending_remove);
        if !matches!(answer, crate::play::ui::windows::confirm::Answer::Waiting) {
            requests.remove_answer = Some(answer);
        }
    }

    // --- 負荷の窓（docs/66 の決めること8・9）---
    //
    // 窓は「これを当てたい」を返すだけ。当てる系統は `project::apply_traffic` の1本を通る。
    // 検証を通ったものだけが来るので数え直さない
    match crate::play::ui::windows::load::window(
        ctx,
        &mut screen.dialog,
        &mut iac.load_draft,
        city,
        &catalog.0,
        &design.bindings,
        // ミッションでは倍率の節を出さない（決めること4。出すと効かない欄になる）
        source.is_sandbox(),
        // 需要は「サンドボックス」かつ「設計中」だけ（docs/61 §5.2a。走行中のシムには届かない）
        source.is_sandbox() && *phase.get() == crate::play::Phase::Design,
    ) {
        crate::play::ui::windows::load::Answer::Apply(settled) => requests.load = Some(settled),
        // 盤面は触らない——打ちかけごと捨てる
        crate::play::ui::windows::load::Answer::Cancel => screen.dialog.close(),
        crate::play::ui::windows::load::Answer::Waiting => {}
    }

    // --- SIMULATION の設定（docs/25 §2・§7）---
    //
    // 上書きは設定も解除も、当てる側で射影1本（`project::apply_sim_override`）を通る
    requests.sim_edits.append(&mut sim_edits);

    // --- 盤面のリージョン表示（地面の左上に重ねる）---
    // 上部バーを確保した後に呼ぶ——バッジは `root` の残り矩形の左上へ `fixed_pos` で置くので、
    // バーより先に描くとバーの上に重なる。順番そのものが位置を決めている
    crate::play::ui::panels::region_view::region_badge(&mut root, city, &catalog.0, m);

    // --- 概要（リージョンを並べる）---
    //
    // 地面を不透明な面で覆ってリージョンの札を並べる——地面の描画は層に依らず
    // 走り続ける（docs/28 §1.4）。押せるのは「入る」だけ（§1.3）で、配置・撤去・配線・選択は
    // `run_if(not(is_overview))` でシステムごと止めてある
    if matches!(
        *screen.view,
        crate::play::rendering::board_view::BoardView::Overview
    ) && let Some(enter) =
        crate::play::ui::panels::overview::overview(&mut root, &regions_now, city, &catalog.0)
    {
        *screen.view = crate::play::rendering::board_view::BoardView::Region(enter);
    }

    view.record_panel(top.rect);
    if let Some(command) = command {
        crate::play::apply_command(command, &mut next, sim.as_deref_mut());
    }

    // --- 配線の可否を文言でも（`panels::link_hint`）---
    crate::play::ui::panels::link_hint::tooltip(ctx, &mut sel.link_hint);

    // --- 一時停止 / 警報 ---
    //
    // 中身は `panels::alert`（docs/42 段2）。寄せ先は返り値で受けてから当てる
    if let Some(s) = sim.as_ref() {
        let focus_on = crate::play::ui::panels::alert::window(
            ctx,
            s,
            city,
            &design.bindings,
            &screen.projection,
            &mut sel.node.0,
        );
        if focus_on.is_some() {
            view.focus.0 = focus_on;
        }
    }

    // --- 結果 ---
    //
    // 中身は `panels::result`。フェーズを進めるのはここで、キー・上部バーと同じ
    // `Command` を通す（docs/50 §4.4 C-1）——`next.set` を直に呼ぶと、
    // `BackToDesign` に処理が増えたときここだけ抜ける
    if let Some(s) = sim.as_ref()
        && crate::play::ui::panels::result::window(
            ctx,
            s,
            city,
            &design.bindings,
            &catalog.0,
            source.is_sandbox(),
        )
    {
        crate::play::apply_command(
            crate::play::input::controls::Command::BackToDesign,
            &mut next,
            sim.as_deref_mut(),
        );
    }

    Ok(())
}

/// 需要カーブの高さ（rps・docs/25 §4・§5）——カーブの値に入口の合計を足す。
///
/// `injected` は [`sim_core::injected_total`] の値そのもの——シムの `requested_rps` と
/// 同じ定義から来ていなければ、グラフと数字が食い違う。
///
/// ジッタは掛けない（「いつ混むか」の設計図なので）。倍率はシムと同じ形で掛ける
/// （[`sim_core::LoadScale::apply`]。掛けないとスパイクを入れても絵が動かない）。
/// シムは需要にも入口にも同じ倍率を掛けるので、足した後に1度掛けるのと同じ値になる。
pub fn curve_rps(m: &sim_core::Mission, injected: f64, scale: &sim_core::LoadScale, t: u32) -> f64 {
    scale.apply(t, m.demand_at(t) + injected)
}

/// カーブの縦の基準（rps）。入口を足し、いちばん大きい倍率を掛けた高さで取る
/// ——でないとバーが天井を突き抜ける。上限であって必ず届く高さではないが、時刻ごとの
/// 厳密な最大は取らない（絵の刻みが変わるたびに基準が動く）。下限 1.0 は 0 除算よけ。
pub fn curve_peak(m: &sim_core::Mission, injected: f64, scale: &sim_core::LoadScale) -> f64 {
    let plain = m.demand.iter().map(|d| d.rps).fold(0.0_f64, f64::max) + injected;
    let factor = scale.max_factor();
    // ×1.0 では乗算しない——既存の高さをビット単位で維持する（`LoadScale::apply` と同じ）
    let peak = if factor == 1.0 { plain } else { plain * factor };
    peak.max(1.0)
}
