//! ゲームプレイ層: ミッションの設計⇄実行。
//!
//! 責務は「入力を graph 編集に変換し、TickReport を絵にする」ことに限る。
//! ルール・数値・判定は sim_core とデータ（RON）が正（docs/03 §1 分離原則）。
pub mod design;
pub mod diagnostics;
pub mod input;
pub mod placement;
pub mod project;
pub mod rendering;
pub mod simulation;
pub mod ui;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;
use bevy_egui::input::{egui_wants_any_keyboard_input, egui_wants_any_pointer_input};

use crate::GameState;
use crate::content::{CatalogRes, MissionIndex, MissionSlot, PlaySource};
use project::initial::InitialDesign;

/// 設計（時間停止・自由編集）⇄ 実行（トラフィック流入・追加のみ可）。
/// `GameState::InGame` の下位の状態。
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Phase {
    #[default]
    Design,
    Run,
}

/// サンドボックスで画面から変えられる設定（ミッションでは触らない）。
///
/// 実装したものを触って確かめるのがサンドボックスの目的なので、
/// リージョンのように「データに書かないと試せない」ものを画面から動かせるようにする。
#[derive(Resource)]
pub struct SandboxSetup {
    /// 需要の発生リージョン（距離レイテンシの起点）
    pub demand_region: String,
    /// これから置くノードの配置リージョン
    pub place_region: String,
}

impl Default for SandboxSetup {
    fn default() -> Self {
        Self {
            demand_region: "ap-northeast-1".into(),
            place_region: "ap-northeast-1".into(),
        }
    }
}

// これから置く建物の入り先は、落としたマスが決める（docs/36 段4・`rendering::enclosures`）。
// 入り先を持つ画面の状態はここに置かない。`Loose`（VPC の外）も盤面で置く（docs/36 §3.2）。

/// 入り先の選択を出してよいか（docs/33 §2.5）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubnetPicker {
    /// 選ばせる（単一の `SubnetId` を持てる種類）
    Choose,
    /// 選ばせない——選んでも書けないので、理由を出す
    CannotHold(String),
}

/// VPC の余白（帯）に落ちたとき、何を訊くか（純関数・docs/52 §3.2）。
///
/// `bool` を返さない——呼び側が `if` を書くと、番人は「呼んでいるか」しか見られない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandAsk {
    /// 訊かない——書ける形が無い（S3・ALB）。VPC の外へ置く。
    Nothing,
    /// 1つの Subnet を選ばせる（EC2 など）
    One,
    /// 複数の Subnet を選ばせる（RDS）——Group を作るか、既存を選ぶ。
    Many,
}

/// 帯に落ちた種類に、何を訊くかを決める。
///
/// 型名を並べない——判断は [`iac_core::subnet_move`] の1本から引く（並べると、足し忘れが
/// 黙って `Nothing` になる）。
pub fn band_ask(service: Option<&sim_core::catalog::ServiceRef>) -> BandAsk {
    let Some(service) = service else {
        return BandAsk::One;
    };
    let Some(cfn_type) =
        iac_core::relation::placeable_primary_of(iac_core::plan::PROVIDER, &service.service)
    else {
        return BandAsk::Nothing;
    };
    // 複数で置ける形を先に見る——`can_move` は「単一で移せるか」しか答えない。
    if iac_core::subnet_move::many_subnets(cfn_type).is_some() {
        return BandAsk::Many;
    }
    match iac_core::subnet_move::can_move(cfn_type) {
        Ok(()) => BandAsk::One,
        Err(_) => BandAsk::Nothing,
    }
}

/// その VPC で共有できる既存の Group（純関数・docs/52 §3.2）。
///
/// 窓に「既存の Group を選ぶ」を出すかどうかは、これが空かどうかで決まる。
///
/// 同じ VPC のものだけ（利用者指定・2026-08-16）——別の VPC の Group を選ばせると、
/// 実物では作れない構成が画面だけで組める。
///
/// 型名を並べない——作る型は [`iac_core::subnet_move::many_subnets`] の `ViaGroup { group_type }`
/// から引く。[`BandAsk::Many`] でない種類は空。`band_ask` を呼んで弾き直さない——
/// `many_subnets` と同じ条件なので、前置きの検査は成立せず、守っているように読めるだけになる。
pub fn shareable_groups(
    resources: &iac_core::IaCProperties,
    service: Option<&sim_core::catalog::ServiceRef>,
    vpc: &iac_core::cfn::LogicalId,
) -> Vec<iac_core::cfn::LogicalId> {
    let Some(cfn_type) = service.and_then(|s| {
        iac_core::relation::placeable_primary_of(iac_core::plan::PROVIDER, &s.service)
    }) else {
        return Vec::new();
    };
    // これが「複数選ばせるか」を決める1本（`band_ask` も同じものを見る）。
    // `ViaGroup` 以外の腕が増えたら、そちらは Group を持たないので空でよい。
    let Some(iac_core::subnet_move::ManySubnets::ViaGroup { group_type, .. }) =
        iac_core::subnet_move::many_subnets(cfn_type)
    else {
        return Vec::new();
    };
    resources
        .iter()
        .filter(|(_, r)| r.cfn_type == group_type)
        .map(|(id, _)| id.clone())
        // 辿れないものは出さない——どの VPC に居るか分からない Group を
        // 「この VPC のもの」として並べない。
        .filter(|id| iac_core::vpc_reach::vpc_of(resources, id).as_ref() == Ok(vpc))
        .collect()
}

/// この種類の「複数選ぶ」書き先の形（純関数・docs/53）。
///
/// 窓はこれで形を変える——`ViaGroup` は「Group を作る」、`Nested` は「この VPC に入れる」。
/// `band_ask` と同じ1本から引く（`BandAsk::Many` になる型が、ちょうどここで `Some` になる）。
pub fn placement_shape(
    service: Option<&sim_core::catalog::ServiceRef>,
) -> Option<iac_core::subnet_move::ManySubnets> {
    let cfn_type = service.and_then(|s| {
        iac_core::relation::placeable_primary_of(iac_core::plan::PROVIDER, &s.service)
    })?;
    iac_core::subnet_move::many_subnets(cfn_type)
}

/// その VPC で付けられる Security Group（純関数・docs/53 §3 決定1）。
///
/// `Nested` の種類でしか出さない（RDS の `DBSubnetGroup` は Security Group を持たない）。
/// 同じ VPC のものだけ（`shareable_groups` と同じ理由）。
///
/// 型は [`iac_core::enclosure`] の `SECURITY_GROUP` から引き、書き先のプロパティ名は
/// `many_subnets` から引く。
pub fn attachable_security_groups(
    resources: &iac_core::IaCProperties,
    service: Option<&sim_core::catalog::ServiceRef>,
    vpc: &iac_core::cfn::LogicalId,
) -> Vec<iac_core::cfn::LogicalId> {
    // 書き先が `Nested` でなければ空——選ばせても書けない
    let Some(iac_core::subnet_move::ManySubnets::Nested { .. }) = placement_shape(service) else {
        return Vec::new();
    };
    resources
        .iter()
        .filter(|(_, r)| r.cfn_type == iac_core::enclosure::SECURITY_GROUP)
        .map(|(id, _)| id.clone())
        // 辿れないものは出さない——どの VPC の SG か分からないものを
        // 「この VPC のもの」として並べない。
        .filter(|id| iac_core::vpc_reach::vpc_of(resources, id).as_ref() == Ok(vpc))
        .collect()
}

/// これから置く種類が、入り先を選べるか（純関数・docs/33 §2.5）。
///
/// 選んでも書かれない選択を出さない（画面が嘘をつくのといちばん近い形）。
/// 判断は [`iac_core::subnet_move::can_move`] の1本（台帳のプロパティの形）から引く。
pub fn subnet_picker(service: Option<&sim_core::catalog::ServiceRef>) -> SubnetPicker {
    // 何も選んでいないなら、次に置くもののために出しておく
    let Some(service) = service else {
        return SubnetPicker::Choose;
    };
    let Some(cfn_type) =
        iac_core::relation::placeable_primary_of(iac_core::plan::PROVIDER, &service.service)
    else {
        // 主リソースが決まっていない種類は、そもそも正本を持たない
        return SubnetPicker::CannotHold("この種類は設計図のリソースを持ちません".into());
    };
    match iac_core::subnet_move::can_move(cfn_type) {
        Ok(()) => SubnetPicker::Choose,
        // 言い方は「置くとき」のもの——「掴んで移せません」ではない
        Err(why) => SubnetPicker::CannotHold(why.when_placing()),
    }
}

/// プレイ中だけ存在する見た目のエンティティ（都市タイル・建物・門・配線・人・ゴースト）。
/// 戻るときにこれを目印にまとめて片付ける——個別のマーカーを列挙すると、足したとき消し忘れる。
#[derive(Component)]
struct PlayScene;

/// プレイ画面のシステム一式。
pub struct PlayPlugin;

impl Plugin for PlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<Phase>()
            .init_resource::<placement::SelectedService>()
            .init_resource::<placement::SelectedNode>()
            .init_resource::<placement::DragState>()
            .init_resource::<placement::GhostAim>()
            .init_resource::<placement::DropForecast>()
            .init_resource::<input::wiring::LinkDrag>()
            .init_resource::<input::wiring::SelectedEdge>()
            .init_resource::<SandboxSetup>()
            // 盤面が何を映しているか（docs/28 §1・段2）。
            // `CameraByRegion` はセッション内だけ——保存形式は変えない（§1.6）
            .init_resource::<rendering::board_view::BoardView>()
            .init_resource::<rendering::board_view::BoardProjection>()
            .init_resource::<rendering::board_view::CameraByRegion>()
            .init_resource::<rendering::traffic::DotSpawnAcc>()
            .init_resource::<rendering::traffic::CoinSpawnAcc>()
            // 取り込んだIaCの正本と対応表（docs/18 §3.4——盤面には持たせない）
            .init_resource::<design::document::IaCState>()
            // シムの能力上書き（docs/25 §3）。正本（`IaCState`）とは別の器——
            // 分けてあるので「書き出しが上書きに触れない」をソースで固定できる
            .init_resource::<crate::sim_overrides::SimOverrides>()
            // SIMULATION 節の画面状態（docs/25 §7。どの窓を開いているか・欄に打った字）
            .init_resource::<ui::sim_section::SimOverrideTarget>()
            .init_resource::<ui::sim_section::TrafficInput>()
            .init_resource::<ui::sim_section::TokenInput>()
            .init_resource::<ui::windows::import::ImportPathInput>()
            .init_resource::<ui::windows::export::ExportPathInput>()
            .init_resource::<ui::windows::export::ExportState>()
            .init_resource::<ui::windows::import::DropAccepting>()
            // 前面に出ている窓（`crate::dialogs::FrontDialog`）は設定と共用なので、
            // `ScreensPlugin` の1か所で登録する
            .init_resource::<ui::windows::import::FileHovering>()
            .init_resource::<ui::hud::PaletteUi>()
            .init_resource::<input::camera_pan::GestureState>()
            .init_resource::<input::camera_pan::BoardClick>()
            .init_resource::<input::frame_grip::FrameLabels>()
            .init_resource::<input::frame_grip::FrameGrip>()
            .init_resource::<input::gesture::UiPanels>()
            .init_resource::<input::camera_pan::FocusRequest>()
            .init_resource::<input::wiring::LinkHint>()
            .init_resource::<project::edit::EditTarget>()
            .init_resource::<ui::hud::DetailScopeUi>()
            // 保存・読み込みは押されたときだけ（2026-08-06決定・`ui::windows::save`）
            .init_resource::<diagnostics::notice::Notices>()
            .init_resource::<placement::subnet_move_window::PendingSubnetMove>()
            // 窓の持ち主は1つ——配置と移動で共有する（docs/59 §18.14）
            .init_resource::<placement::place_into_window::PendingSubnetWindow>()
            // 置くときに論理IDを訊く
            .init_resource::<placement::name_window::PendingName>()
            .init_resource::<ui::windows::confirm::PendingRemove>()
            // 盤面に出ないリソースを消す確認（docs/64 段A）
            .init_resource::<ui::windows::remove_resource::PendingRemoveResource>()
            // 欠けた既定ネットワークを戻す確認（docs/63 §2）
            .init_resource::<ui::windows::restore_network::PendingRestore>()
            .init_resource::<ui::windows::search::SearchInput>()
            .init_resource::<ui::windows::capacity::CapacityWindow>()
            .init_resource::<design::jobs::ProjectJobs>()
            .init_resource::<design::load::LoadCurve>()
            .init_resource::<design::load::LoadDraft>()
            .init_resource::<placement::PickedSubnets>()
            .init_resource::<ui::windows::confirm::PendingLeave>()
            .init_resource::<ui::windows::confirm::PendingReplace>()
            .init_resource::<simulation::result::LastFinishedRun>()
            .init_resource::<ui::windows::network_op::PendingNetworkOp>()
            .init_resource::<ui::windows::save::SandboxSaveUi>()
            .init_resource::<ui::windows::save::SandboxSaveState>()
            .init_resource::<ui::windows::save::UnsavedChecks>()
            .init_resource::<project::hud_requests::HudRequests>()
            // サンドボックスのセーブの置き場（docs/71 R3-2）——試験は差し替える
            .init_resource::<crate::persistence::sandbox::SandboxSaveFile>()
            // スプライトはアプリ全体で共有するので起動時に一度だけ
            .add_systems(Startup, rendering::buildings::load_sprite_assets)
            // プレイ世界の生成/破棄は InGame の出入りに紐づける
            .add_systems(
                OnEnter(GameState::InGame),
                // 掃除を先に——盤面を作り直す前に、前回の選択や取り込んだ正本を落とす。
                // 入口は `enter_sandbox` の1本（設計は `ProjectCommand::Reset` が丸ごと入れ替える）。
                // 「入る時」に確定する（「戻る時」ではない）——戻る確認をキャンセルしたときに、
                // 現在の盤面を消さないため。
                (
                    enter_sandbox,
                    rendering::ground::spawn_grid,
                    rendering::buildings::spawn_ghost,
                    // ここに復元を挟まない（2026-08-06決定）——入るたびに前回の続きが戻ると、
                    // 盤面に在るものが今日置いたものか分からない。読み込みは `LOAD` を押したときだけ。
                    //
                    // 盤面を作った後にカメラを中心へ
                    input::camera_pan::recenter_on_enter,
                )
                    .chain(),
            )
            // ここで保存しない（2026-08-06決定）。黙って保存すると、拒まれたのに気付けない
            .add_systems(OnExit(GameState::InGame), despawn_play_scene)
            .add_systems(OnEnter(Phase::Run), simulation::run::start_sim)
            .add_systems(
                OnExit(Phase::Run),
                (
                    simulation::run::stop_sim,
                    rendering::traffic::reset_visuals,
                    rendering::traffic::reset_edge_visuals,
                ),
            )
            .add_systems(
                EguiPrimaryContextPass,
                (
                    ui::hud::ui,
                    // HUD の頼みごとを当てる（docs/71 R6-1）。`hud` の直後・帯の窓より前
                    project::hud_requests::apply_hud_requests
                        .after(ui::hud::ui)
                        .before(placement::answer_name_place)
                        .before(placement::answer_subnet_window),
                    // 跨ぐ線の行き先名（docs/28 §1.5）。`hud` の後——
                    // パネルを描いた後に浮かせる（先に出すとパネルの下に潜る）
                    rendering::board_view::draw_crossing_labels.after(ui::hud::ui),
                    // 囲いの名前（docs/28 §2.1）。同じ理由で `hud` の後
                    rendering::enclosures::draw_enclosure_labels.after(ui::hud::ui),
                    // 離す前の理由（docs/72 順2）。枠の名前より後——重なったら、いま要る字を上に
                    rendering::drop_label::draw_drop_label
                        .after(rendering::enclosures::draw_enclosure_labels),
                    // 入口の印（docs/61 §3.4）。枠の名前をよけるので、その後
                    rendering::entrance_marks::draw_entrance_marks
                        .after(rendering::enclosures::draw_enclosure_labels)
                        .before(rendering::drop_label::draw_drop_label),
                    input::frame_grip::show_grip.after(ui::hud::ui),
                    // 帯の窓（docs/36 §3.1）。`hud` が開閉を扱った後に描く。名前の窓が先
                    placement::answer_name_place.after(ui::hud::ui),
                    // 配置と移動で1本——窓が1つなので読み手も1つ（2本だと片方が相手の窓を閉じる）
                    placement::answer_subnet_window.after(ui::hud::ui),
                )
                    .run_if(in_state(GameState::InGame)),
            )
            // 取り込みは egui のパスが終わった後。`EguiPrimaryContextPass` は `PostUpdate` の
            // `EguiPostUpdateSet::EndPass` で走るので、`Update` だと前フレームの要求を読む
            .add_systems(
                PostUpdate,
                (
                    ui::windows::import::run_import,
                    ui::windows::export::run_export,
                    ui::windows::import::run_recover,
                    // ファイルに触る操作はここに揃える
                    ui::windows::save::run_save,
                    ui::windows::save::run_load,
                    // 未保存の印は最後に決める（`chain`）——先に決めると、同じフレームの
                    // 保存・取り込みが反映されず、1フレームだけ古い印が出る
                    ui::windows::save::track_unsaved,
                )
                    .chain()
                    .after(bevy_egui::EguiPostUpdateSet::EndPass)
                    .run_if(in_state(GameState::InGame)),
            )
            .add_systems(
                Update,
                (
                    // ドラッグ中かを追うのは egui のパスより前（同じフレームで光らせる）。
                    // `pan_input` より先——明示しないと、ファイルを掴んだフレームに古い
                    // `FileHovering=false` を読んでパンを始めうる（ソース順は保証ではない）
                    ui::windows::import::track_file_hover.before(input::camera_pan::pan_input),
                    // 映す層を毎フレーム導出する（docs/28 §1.2.1）——
                    // 状態を持たせると、一覧から消えたリージョンを映したまま残る。
                    // 入力より先に置く（層が変わったフレームに古い選択で触らせない）
                    rendering::board_view::settle
                        .before(rendering::board_view::drop_selection_on_change)
                        .before(placement::select_kind),
                    rendering::board_view::drop_selection_on_change.before(placement::select_kind),
                    // カメラはリージョンごと（docs/28 §1.6）。保存しない
                    rendering::board_view::remember_camera_per_region
                        .after(rendering::board_view::settle),
                    // 欄に打った字をキーとして取らない（欄に `100` と打つと `1` で ALB が選ばれる）。
                    // キーを読むシステムは全部同じ門を通す
                    placement::select_kind.run_if(
                        not(egui_wants_any_keyboard_input)
                            .and_then(not(rendering::board_view::is_overview)),
                    ),
                    placement::update_ghost.run_if(not(rendering::board_view::is_overview)),
                    // 手動配線は配置・撤去・移動より先にクリックを見る（同じボタンを共有するため、
                    // 先に見た側が「消費した」と印を付け、後続はそのフレーム手を出さない）
                    (
                        // egui の判定を run_if に付けない: 走らないフレームで消費フラグが落ちず、
                        // 立ったまま残って配置が効かなくなる。egui 優先の判定は関数の中で行う
                        input::wiring::link_input
                            .run_if(not(rendering::board_view::is_overview))
                            .before(placement::drag_and_select)
                            .before(placement::place_or_remove)
                            .before(placement::select_during_run),
                        // 配置より先にジェスチャの所有者を決める。配線の判定を読むので `link_input` の後
                        // 建物の絵の位置が決まってから寄せる。地域を切り替えたフレームは、覚えていた
                        // 位置へ戻した後に寄せないと、寄せた先が上書きされる
                        input::camera_pan::run_focus
                            .after(rendering::board_view::project)
                            .after(rendering::board_view::remember_camera_per_region),
                        input::camera_pan::pan_input
                            .after(input::wiring::link_input)
                            // 名札を掴んだかは、ここで決めて同じフレームに渡す（docs/72 §13.3）
                            .before(placement::drag_and_select)
                            .before(placement::place_or_remove)
                            .before(placement::select_during_run),
                        input::wiring::prune_selected_edge,
                        // パネルの上で離された掴みを片付ける。egui の判定を付けない——付けると同じ穴が開く
                        placement::drop_lost_grab
                            .after(placement::drag_and_select)
                            .before(rendering::board_view::project),
                        // 欄に字を打っている間は走らない——BackSpace で選んだ線が切れる（docs/71 R3-3）
                        input::wiring::cut_selected_edge.run_if(
                            not(egui_wants_any_keyboard_input)
                                .and_then(not(rendering::board_view::is_overview)),
                        ),
                        input::wiring::draw_wiring_overlay.after(rendering::board_view::project),
                    ),
                    // eguiのパネル/ボタン操作中のクリックをグリッドへ通さない
                    placement::drag_and_select.run_if(
                        in_state(Phase::Design)
                            .and_then(not(egui_wants_any_pointer_input))
                            .and_then(not(rendering::board_view::is_overview)),
                    ),
                    placement::place_or_remove.run_if(
                        in_state(Phase::Design)
                            .and_then(not(egui_wants_any_pointer_input))
                            .and_then(not(rendering::board_view::is_overview)),
                    ),
                    placement::select_during_run.run_if(
                        in_state(Phase::Run)
                            .and_then(not(egui_wants_any_pointer_input))
                            .and_then(not(rendering::board_view::is_overview)),
                    ),
                    // 射影は配置の「後」に当てる（docs/28 §1.8）——入力より前の `settle` で済ませると、
                    // 置いたフレームに新しいノードを知らず、1フレームだけ元のマスに出てから帯へ飛ぶ
                    rendering::board_view::project
                        .after(placement::place_or_remove)
                        .after(placement::select_during_run)
                        // 運んでいる位置も同じフレームに写す（docs/72 順1）——遅れると建物がカーソルを追いかける
                        .after(placement::drag_and_select)
                        .before(rendering::buildings::refresh_node_appearance)
                        .before(rendering::buildings::sync_node_sprites)
                        .before(rendering::buildings::sync_gate_sprites),
                    // 建物の位置を書くのはここだけ（docs/71 R2-1）。掴みの後に走るので、
                    // 離した・捨てたフレームのうちに正しいマスへ下りる
                    rendering::buildings::refresh_node_appearance.after(placement::drag_and_select),
                    // 印は別のスプライトを添えるだけで、建物の色を決める2つとの順序は要らない。
                    // 2つまとめて1要素にする（Bevy のタプルは20要素まで）
                    (
                        rendering::buildings::sync_unconnected_badges
                            .after(rendering::buildings::sync_node_sprites),
                        // 権限の印（docs/55 §5.2）——未接続の印と同じ扱い
                        rendering::buildings::sync_permission_badges
                            .after(rendering::buildings::sync_node_sprites),
                    ),
                    // 入力欄にフォーカスがある間はキーを取らない——欄に空白を打つと実行が始まり、
                    // 欄が全部消える（docs/18 §5.8）。
                    // 概要では実行の操作もしない（docs/28 §1.3）——概要でできるのは「見ることと
                    // 入ること」だけで、実行キーだけ残すと走らせられるのに止められない。
                    // 入れ子にしてある（Bevy のタプルは20要素まで）
                    (
                        phase_keys.run_if(
                            not(egui_wants_any_keyboard_input)
                                .and_then(not(rendering::board_view::is_overview)),
                        ),
                        // 概要でも使える（docs/65 §5。選ぶとリージョンへ入る＝「入ること」の範囲）。
                        // egui が字を受けている間は動かさない——打っている `f` で開き直さない。
                        search_key.run_if(not(egui_wants_any_keyboard_input)),
                        // 総覧も概要で使える（見るための道具）
                        capacity_key.run_if(not(egui_wants_any_keyboard_input)),
                        // 負荷の窓も同じ規律（打っている字を奪わない）
                        load_key.run_if(not(egui_wants_any_keyboard_input)),
                    ),
                    simulation::run::tick_sim.run_if(in_state(Phase::Run)),
                    // やり直し（RETRY）は置かない——確認も取り消しも無いキーで建てたものが全部消える。
                    // 走行から戻る道は「Back to design」（SPACE）だけ
                    rendering::buildings::sync_node_sprites,
                    rendering::buildings::sync_gate_sprites,
                    // 映していないリージョンの建物は隠す（docs/28 §1）。
                    // `sync_*` の後に走らせて、作られた直後のスプライトにも効かせる
                    rendering::buildings::hide_nodes_outside_the_view
                        .after(rendering::buildings::sync_node_sprites)
                        .after(rendering::buildings::sync_gate_sprites),
                    rendering::ground::day_night_tint,
                    // 流れと負荷の描画（Bevyのシステムタプルは20要素までなので束ねる）
                    (
                        // 射影の後——先に走ると、運んでいる建物より線が1フレーム遅れる
                        rendering::traffic::rebuild_edges.after(rendering::board_view::project),
                        rendering::traffic::update_queue_bars,
                        rendering::traffic::move_dots,
                        rendering::traffic::tint_nodes_by_load.run_if(in_state(Phase::Run)),
                        // 辺は tick ごとに太さと色が変わる（docs/50 束4）
                        rendering::traffic::light_edges_by_flow.run_if(in_state(Phase::Run)),
                        rendering::traffic::draw_bottleneck_marks.run_if(in_state(Phase::Run)),
                        // 囲いの枠（docs/28 §2.1）。`Phase::Run` にしない——囲いは動いていなくても在る。
                        // 予告は、このフレームの狙いと映し方を読んでから、描く前に出す（docs/72 順2）
                        placement::forecast_drop
                            .after(placement::update_ghost)
                            .after(rendering::board_view::project)
                            .before(rendering::enclosures::draw_enclosures),
                        rendering::enclosures::draw_enclosures,
                        // 確認が失効したら閉じて戻す（docs/28 §4.2.2）。フェーズや窓の条件を付けない
                        // ——付けると、その条件を跨いだときに確認が取り残される
                        placement::subnet_move_window::expire,
                        placement::place_into_window::expire,
                        ui::windows::confirm::expire,
                        ui::windows::network_op::expire,
                    ),
                )
                    // プレイ中以外では一切動かさない。モーダル表示中も、配置・キー操作・シム進行を
                    // まとめて止める——窓を開けている間に盤面を触れると、保存しようとしている物が
                    // 背後で変わる（docs/26 §3.1）。前面の窓は高々1つなので条件は1つでよい
                    .run_if(
                        in_state(GameState::InGame)
                            .and_then(not(crate::dialogs::dialog_blocks_input)),
                    ),
            );
        // 演出（ドット・コイン）は `rendering::traffic` の1関数で登録する。
        // 順序（tick_sim の後）と実行条件をそこに閉じ込め、試験からも同じ形で検証する
        rendering::traffic::add_effect_systems(app);
    }
}

/// プレイ世界の見た目を片付ける（タイトル/選択画面へ戻るとき）。
/// `PlayScene` マーカー1つを目印にするので、エンティティの種類が増えても消し忘れない。
fn despawn_play_scene(mut commands: Commands, scene: Query<Entity, With<PlayScene>>) {
    for entity in &scene {
        commands.entity(entity).despawn();
    }
}

/// `NodeId` を持ち回る操作の状態。盤面を作り直すと `NodeId` は振り直されるので、持ち越すと
/// 前の選択が別の建物を指す。
///
/// 1つの束にまとめてある——入場と取り込みで落とす必要があり、別々に書くと片方だけ増やし忘れる。
#[derive(bevy::ecs::system::SystemParam)]
pub struct BoardSelection<'w> {
    pub node: ResMut<'w, placement::SelectedNode>,
    pub drag: ResMut<'w, placement::DragState>,
    /// パレットの選択。`NodeId` は持たないが、盤面ごと変わったら
    /// そのサービスが置ける保証が無いので一緒に落とす
    pub service: ResMut<'w, placement::SelectedService>,
    pub link_drag: ResMut<'w, input::wiring::LinkDrag>,
    pub edge: ResMut<'w, input::wiring::SelectedEdge>,
    /// ドラッグ中の判定。掴んだまま盤面が変わったら消す
    pub link_hint: ResMut<'w, input::wiring::LinkHint>,
}

impl BoardSelection<'_> {
    /// 盤面を作り直したら全部落とす。
    pub fn clear(&mut self) {
        self.node.0 = None;
        self.drag.0 = None;
        self.service.0 = None;
        self.link_drag.from = None;
        self.edge.0 = None;
        self.link_hint.0 = None;
    }
}

/// 盤面を丸ごと差し替えたときに落とすもの（入場・取り込み・読み直し・LOAD）。
///
/// 地域を切り替えただけなら [`BoardSelection`] だけを落とす——盤面は同じなので、空の枠の席は残す。
#[derive(bevy::ecs::system::SystemParam)]
pub struct BoardReplaced<'w> {
    pub selection: BoardSelection<'w>,
    /// 見せ方のうち、前のフレームから持ち越すもの（空の枠の席・運んでいる建物。docs/72）
    pub projection: ResMut<'w, rendering::board_view::BoardProjection>,
    /// 開いたままの SIMULATION の窓と、入口・トークン量の欄（docs/25 §7。前の盤面の ID を指す）
    pub sim_panel: ui::sim_section::SimReset<'w>,
}

impl BoardReplaced<'_> {
    pub fn clear(&mut self) {
        self.selection.clear();
        self.projection.forget_the_board();
        self.sim_panel.clear();
    }
}

/// 開いたままの窓と、出したままの報せ（docs/59 §15.1）。
///
/// 設計状態ではないので `ProjectCommand::Reset` の対象にしない——Project Model へダイアログまで
/// 入れたら God Object（docs/59 §4.2）。[`enter_sandbox`] が設計の Reset とは別に順に呼ぶ。
/// 落とし忘れると、再入場してもエラーや窓が残る（docs/62 §4）。
#[derive(bevy::ecs::system::SystemParam)]
pub struct TransientUiReset<'w> {
    /// 報せ——前の盤面のエラーが次の盤面で鳴り続ける
    pub notices: ResMut<'w, diagnostics::notice::Notices>,
    /// 撤去の確認——前の盤面の `NodeId` を指したまま残る
    pub remove: ResMut<'w, ui::windows::confirm::PendingRemove>,
    /// 退出の確認——残ると入った瞬間に「戻りますか」が出る
    pub leave: ResMut<'w, ui::windows::confirm::PendingLeave>,
    /// 盤面を置き換える確認——「続ける」が残ると、入った盤面が置き換わる
    pub replace: ResMut<'w, ui::windows::confirm::PendingReplace>,
    /// 置くときの窓（Subnet 選び・論理ID 入力・引っ越し・ネットワーク操作）——
    /// どれも前の盤面の対象を握っている
    pub place_into: ResMut<'w, placement::place_into_window::PendingSubnetWindow>,
    pub name: ResMut<'w, placement::name_window::PendingName>,
    pub subnet_move: ResMut<'w, placement::subnet_move_window::PendingSubnetMove>,
    pub network_op: ResMut<'w, ui::windows::network_op::PendingNetworkOp>,
    /// 盤面に出ないリソースを消す確認（docs/64 段A）——
    /// 前の盤面の `LogicalId` を握ったまま残る
    pub remove_resource: ResMut<'w, ui::windows::remove_resource::PendingRemoveResource>,
    /// 既定ネットワークを戻す確認（docs/63 §2）
    pub restore_network: ResMut<'w, ui::windows::restore_network::PendingRestore>,
    /// 打ちかけの字を持ち越さない（docs/65）
    pub search: ResMut<'w, ui::windows::search::SearchInput>,
    /// 前の盤面で開いた総覧を持ち越さない（docs/66 §6）
    pub capacity: ResMut<'w, ui::windows::capacity::CapacityWindow>,
    /// 前の盤面の打ちかけを持ち越さない（docs/66 の決めること8）
    pub load_draft: ResMut<'w, design::load::LoadDraft>,
    /// 前に走り終えた回——残ると、別の盤面の結果と差を出す
    pub last_run: ResMut<'w, simulation::result::LastFinishedRun>,
}

impl TransientUiReset<'_> {
    /// 1つ外すと試験が鳴る（`tests/play_state_reset.rs`）——全部要る。件数は書かない（足すたびに古くなる）。
    pub fn clear(&mut self) {
        self.notices.clear_all();
        *self.remove = ui::windows::confirm::PendingRemove::default();
        *self.leave = ui::windows::confirm::PendingLeave::default();
        *self.replace = ui::windows::confirm::PendingReplace::default();
        *self.place_into = placement::place_into_window::PendingSubnetWindow::default();
        *self.name = placement::name_window::PendingName::default();
        *self.subnet_move = placement::subnet_move_window::PendingSubnetMove::default();
        *self.network_op = ui::windows::network_op::PendingNetworkOp::default();
        *self.remove_resource = ui::windows::remove_resource::PendingRemoveResource::default();
        *self.restore_network = ui::windows::restore_network::PendingRestore::default();
        *self.search = ui::windows::search::SearchInput::default();
        *self.capacity = ui::windows::capacity::CapacityWindow::default();
        *self.load_draft = design::load::LoadDraft::default();
        *self.last_run = simulation::result::LastFinishedRun::default();
    }
}

/// 盤面の見え方と、掴みかけの状態。
///
/// [`TransientUiReset`]（窓と報せ）と分けてある——どちらも設計状態ではないが、
/// 外したときに壊れ方が違うので別の試験にする。
#[derive(bevy::ecs::system::SystemParam)]
pub struct BoardViewReset<'w> {
    /// どの層を映しているか——前の盤面のリージョンを指したまま残ると、
    /// 新しい盤面が「何も無い層」から始まる
    pub view: ResMut<'w, rendering::board_view::BoardView>,
    /// リージョンごとのカメラ位置——前の盤面の座標
    pub cameras: ResMut<'w, rendering::board_view::CameraByRegion>,
    /// ゴーストの狙い先と、離す前の予告——掴みかけのまま入場する
    pub ghost: ResMut<'w, placement::GhostAim>,
    pub forecast: ResMut<'w, placement::DropForecast>,
    /// 置き先に選んだ Subnet——前の盤面の `LogicalId`
    pub picked: ResMut<'w, placement::PickedSubnets>,
    /// パレットの絞り込みと、詳細の広さ——打った字が残る
    pub palette: ResMut<'w, ui::hud::PaletteUi>,
    pub detail: ResMut<'w, ui::hud::DetailScopeUi>,
}

impl BoardViewReset<'_> {
    pub fn clear(&mut self) {
        *self.view = rendering::board_view::BoardView::default();
        *self.cameras = rendering::board_view::CameraByRegion::default();
        *self.ghost = placement::GhostAim::default();
        *self.forecast = placement::DropForecast::default();
        *self.picked = placement::PickedSubnets::default();
        *self.palette = ui::hud::PaletteUi::default();
        *self.detail = ui::hud::DetailScopeUi::default();
    }
}

/// 初期設計を組むのに要る入力の束（「設計を組むのに何が要るか」を1か所に書く）。
///
/// `MissionSlot` は設計ではない（選択画面のリソース）——消えたミッションを指していたときに
/// 丸めるためだけに `ResMut` で持つ。
#[derive(bevy::ecs::system::SystemParam)]
pub struct DesignInputs<'w> {
    pub catalog: Res<'w, CatalogRes>,
    pub index: Res<'w, MissionIndex>,
    pub slot: ResMut<'w, MissionSlot>,
    pub source: Res<'w, PlaySource>,
}

impl DesignInputs<'_> {
    /// 丸めてから組む——組み立ては [`InitialDesign`] の中だけ。
    ///
    /// 選択中のミッションが削除された場合、丸めた値をリソースにも戻す（戻さないと選択画面の
    /// 表示と開いたミッションがずれる）。`InitialDesign` は丸めた後の添字を受け、ここは触らない。
    pub fn resolve_initial(&mut self) -> InitialDesign {
        let selected = self.slot.0.min(self.index.0.len().saturating_sub(1));
        if self.slot.0 != selected {
            self.slot.0 = selected;
        }
        InitialDesign::resolve(&self.catalog.0, &self.index, selected, *self.source)
    }
}

/// 書き出し画面の持ち越してはいけない状態。
#[derive(bevy::ecs::system::SystemParam)]
pub struct ExportReset<'w> {
    pub path: ResMut<'w, ui::windows::export::ExportPathInput>,
    pub last: ResMut<'w, ui::windows::export::ExportState>,
}

impl ExportReset<'_> {
    pub fn clear(&mut self) {
        *self.path = ui::windows::export::ExportPathInput::default();
        *self.last = ui::windows::export::ExportState::default();
    }
}

/// 新しい Sandbox / ミッションへ入るときの、ただ1つの入口（docs/59 §15.1）。
///
/// 「入る時」に確定する——タイトルへ戻る操作では何も消さない（戻る確認をキャンセルしたときに
/// 盤面が消える）。`OnEnter(GameState::InGame)` に置くので、入ると決まった瞬間にだけ走る。
///
/// 3つを順に呼ぶだけ（docs/59 §15.1）。
///
/// | 1 | [`project::apply`] の [`ProjectCommand::Reset`](project::ProjectCommand::Reset) | ✅ 設計の全部（ミッション・盤面・正本・上書き）を1つの値で置き換える |
/// |---|---|---|
/// | 2 | `clear_board_ui` ＋ [`TransientUiReset`] ＋ [`BoardViewReset`] | UI 状態（選択・窓・報せ・掴みかけ・映し方・書き出し先・保存の結果） |
/// | 3 | `SimRes` の破棄 | Simulation（時刻・滞留・累計・RNG） |
///
/// ここに判断を書かない——3つはそれぞれ独立した処理で、ここは順序だけを持つ。
/// 設計を触る道はこの1本（設計の種まきも盤面作りも `Reset` に畳んである）。
///
/// 消さないもの: 設定・音量・ミッション進捗・最高評価（永続状態）、`SandboxSetup`
/// （入場前に選ぶリージョン。戻すと選択が無視される）、`MissionSlot`（丸めるだけ）。
///
/// 2回続けて呼んでも同じ初期状態になる（設計は値で置き換え、UI と Simulation は既定へ戻す）
/// ——`tests/play_state_reset.rs::a_second_entry_starts_clean_too` が確かめる。
pub fn enter_sandbox(
    mut commands: Commands,
    // 1つ目: 設計——組むのに要る入力（docs/59 §7.3・I/O は `resolve` の中）
    mut inputs: DesignInputs,
    // 設計を書ける唯一の窓口（docs/59 §18.4）
    mut write: project::ProjectWrite,
    // 2つ目: UI 状態——設計状態とは別の処理（docs/59 §15.1）
    board_ui: BoardUiReset,
    transient: TransientUiReset,
    view: BoardViewReset,
) {
    // 1つ目: 設計——組んでから、1つの Command で丸ごと置き換える。
    let design = inputs.resolve_initial();
    project::apply(project::ProjectCommand::Reset(Box::new(design)), &mut write);
    // 2つ目: UI 状態
    clear_board_ui(board_ui);
    clear_transient_ui(transient, view);
    // 3つ目: Simulation——時刻・滞留・累計・RNG を捨てる（`stop_sim` は `Phase` の遷移用）
    commands.remove_resource::<simulation::run::SimRes>();
}

/// UI 一時状態を落とす（3処理のうちの2つ目。設計状態とは別・docs/59 §15.1）。
fn clear_transient_ui(mut transient: TransientUiReset, mut view: BoardViewReset) {
    transient.clear();
    view.clear();
}

/// 盤面まわりの UI 状態の束——選択・開いている編集欄・SIMULATION の窓・書き出し先・
/// 保存の結果・掴んでいる印・押下中・演出のアキュムレータ。
///
/// ここに設計状態を入れない（正本・上書き・盤面は `project::apply` が置き換える・docs/59 §15.1）。
#[derive(bevy::ecs::system::SystemParam)]
pub struct BoardUiReset<'w> {
    pub board: BoardReplaced<'w>,
    pub import_path: ResMut<'w, ui::windows::import::ImportPathInput>,
    pub edit_target: ResMut<'w, project::edit::EditTarget>,
    pub export_ui_state: ExportReset<'w>,
    pub drop_zone: ResMut<'w, ui::windows::import::DropAccepting>,
    pub hovering: ResMut<'w, ui::windows::import::FileHovering>,
    pub pointer: input::camera_pan::PointerState<'w>,
    pub dot_acc: ResMut<'w, rendering::traffic::DotSpawnAcc>,
    pub coin_acc: ResMut<'w, rendering::traffic::CoinSpawnAcc>,
    pub save: ui::windows::save::SaveReset<'w>,
}

/// 盤面まわりの UI 状態を落とす（[`TransientUiReset`] と対）。
///
/// 窓と報せは [`clear_transient_ui`] が持つ（1つ外したときに鳴る試験が違う・docs/59 §15.5）。
fn clear_board_ui(design: BoardUiReset) {
    let BoardUiReset {
        mut board,
        mut import_path,
        mut edit_target,
        mut export_ui_state,
        mut drop_zone,
        mut hovering,
        mut pointer,
        mut dot_acc,
        mut coin_acc,
        mut save,
    } = design;

    board.clear();
    *import_path = ui::windows::import::ImportPathInput::default();
    // 開いたままの編集も落とす——別の盤面のリソースを指したまま残る
    *edit_target = project::edit::EditTarget::default();
    // 書き出し先と結果も落とす（何も取り込んでいないのに書き出し先だけ埋まる）
    export_ui_state.clear();
    // 保存の結果と保存地点も落とす——前回の「保存しました」がどの盤面の話か分からず、
    // 保存地点を持ち越すと空の盤面が「未保存」に見えない
    save.clear();
    *drop_zone = ui::windows::import::DropAccepting::default();
    // 掴んでいる印も落とす——`HoveredFileCanceled` が来ない遷移（フォーカス喪失など）のあと、
    // 受け皿が緑のまま残る
    *hovering = ui::windows::import::FileHovering::default();
    // 押下中の状態も落とす
    pointer.clear();
    // 演出のアキュムレータも捨てる。`Phase::Run` からの離脱だけに任せない
    // （ミッション切替は `GameState` 側の遷移で来る）
    dot_acc.clear();
    coin_acc.clear();
}

/// SPACE: 設計→実行 / 実行中は一時停止トグル（結果表示中は設計へ）。
/// TAB: 速度。ESC: 実行を中断して設計へ。
///
/// 判断はここに書かない——ボタンと同じ `controls` を通す（別々だとキーとボタンで違うことが起きる）。
fn phase_keys(
    keys: Res<ButtonInput<KeyCode>>,
    current: Res<State<Phase>>,
    mut next: ResMut<NextState<Phase>>,
    mut sim: Option<ResMut<simulation::run::SimRes>>,
) {
    let press = input::controls::KeyPress {
        space: keys.just_pressed(KeyCode::Space),
        tab: keys.just_pressed(KeyCode::Tab),
        escape: keys.just_pressed(KeyCode::Escape),
    };
    let run = sim.as_deref().map(simulation::run::SimRes::snapshot);
    let Some(command) = input::controls::command_from_keys(*current.get(), run, press) else {
        return;
    };
    apply_command(command, &mut next, sim.as_deref_mut());
}

/// ⌘F / Ctrl+F で検索の窓を開く（docs/65 §6）。
///
/// 判断は [`input::controls::command_shortcut`]（3つのキーで1本）。
/// ここに `if` を増やさない（`phase_keys` と同じ規律）。
fn search_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut dialog: ResMut<crate::dialogs::FrontDialog>,
    mut input: ResMut<ui::windows::search::SearchInput>,
) {
    if input::controls::command_shortcut(&keys, KeyCode::KeyF, dialog.any_open()) {
        ui::windows::search::open(&mut dialog, &mut input);
    }
}

/// ⌘L / Ctrl+L で処理能力の窓を開く（docs/66 §6）。
fn capacity_key(
    keys: Res<ButtonInput<KeyCode>>,
    dialog: Res<crate::dialogs::FrontDialog>,
    mut win: ResMut<ui::windows::capacity::CapacityWindow>,
) {
    if input::controls::command_shortcut(&keys, KeyCode::KeyL, dialog.any_open()) {
        win.open = true;
    }
}

/// ⌘K / Ctrl+K で負荷の窓を開く（docs/66 の決めること8）。打ちかけを作るのは `ui::hud`——ここは開けるだけ。
fn load_key(keys: Res<ButtonInput<KeyCode>>, mut dialog: ResMut<crate::dialogs::FrontDialog>) {
    if input::controls::command_shortcut(&keys, KeyCode::KeyK, dialog.any_open()) {
        dialog.open(crate::dialogs::FrontWindow::Load);
    }
}

/// [`input::controls::Command`] を実際に当てる。キーもボタンもここを通る。
pub fn apply_command(
    command: input::controls::Command,
    next: &mut NextState<Phase>,
    sim: Option<&mut simulation::run::SimRes>,
) {
    match command {
        input::controls::Command::Start => next.set(Phase::Run),
        input::controls::Command::BackToDesign => next.set(Phase::Design),
        input::controls::Command::TogglePause => {
            if let Some(sim) = sim {
                sim.toggle_pause();
            }
        }
        input::controls::Command::SetFast(fast) => {
            if let Some(sim) = sim {
                sim.fast = fast;
            }
        }
    }
}

/// キーの実行操作は、ボタンと同じ `apply_command` を通る（docs/71 R3-2 まとまり G）。
///
/// 本物の `phase_keys` を回した結果が、`command_from_keys` の答えを `apply_command` で当てた結果と
/// 一致し、しかもその答えが期待どおりであることを見る（両方が何もしない、を通さない）。
/// キーとボタンが同じ `Command` を作ることは `tests/controls.rs` が見る。
#[cfg(test)]
mod phase_keys_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    fn running_sim() -> simulation::run::SimRes {
        let catalog = sim_core::Catalog::slice_default();
        let mission = crate::content::load_sandbox(&catalog);
        simulation::run::SimRes::new(
            sim_core::Simulation::new(mission, catalog, sim_core::Graph::default()),
            false,
        )
    }

    /// `phase` で `key` を押し、本物の `phase_keys` を1回回した後の（次のフェーズ, 停止, 速送り）
    fn after_keys(phase: Phase, with_sim: bool, key: KeyCode) -> (String, Option<(bool, bool)>) {
        let mut world = World::new();
        world.insert_resource(State::new(phase));
        world.init_resource::<NextState<Phase>>();
        if with_sim {
            world.insert_resource(running_sim());
        }
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(key);
        world.insert_resource(keys);
        world.run_system_once(phase_keys).expect("回る");
        (
            format!("{:?}", world.resource::<NextState<Phase>>()),
            world
                .get_resource::<simulation::run::SimRes>()
                .map(|s| (s.paused, s.fast)),
        )
    }

    /// 同じ状態へ、キーの答えを `apply_command` で直に当てた結果
    fn via_command(phase: Phase, with_sim: bool, key: KeyCode) -> (String, Option<(bool, bool)>) {
        let mut next = NextState::<Phase>::default();
        let mut sim = with_sim.then(running_sim);
        let press = input::controls::KeyPress {
            space: key == KeyCode::Space,
            tab: key == KeyCode::Tab,
            escape: key == KeyCode::Escape,
        };
        let run = sim.as_ref().map(simulation::run::SimRes::snapshot);
        if let Some(command) = input::controls::command_from_keys(phase, run, press) {
            apply_command(command, &mut next, sim.as_mut());
        }
        (format!("{next:?}"), sim.map(|s| (s.paused, s.fast)))
    }

    #[test]
    fn the_keys_land_exactly_where_the_command_path_lands() {
        let cases = [
            ("設計中に SPACE", Phase::Design, false, KeyCode::Space),
            ("走行中に ESC", Phase::Run, true, KeyCode::Escape),
            ("走行中に SPACE", Phase::Run, true, KeyCode::Space),
            ("走行中に TAB", Phase::Run, true, KeyCode::Tab),
        ];
        for (name, phase, with_sim, key) in cases {
            assert_eq!(
                after_keys(phase, with_sim, key),
                via_command(phase, with_sim, key),
                "{name}: キーとボタンの経路で結果が違う"
            );
        }
        // 両方が何もしない、で一致しているのではないこと
        assert!(
            after_keys(Phase::Design, false, KeyCode::Space)
                .0
                .contains("Run")
        );
        assert!(
            after_keys(Phase::Run, true, KeyCode::Escape)
                .0
                .contains("Design")
        );
        assert_eq!(
            after_keys(Phase::Run, true, KeyCode::Space).1,
            Some((true, false))
        );
        assert_eq!(
            after_keys(Phase::Run, true, KeyCode::Tab).1,
            Some((false, true))
        );
    }
}

/// 3つのキーの系統は、それぞれ自分の窓を自分のキーで開く（docs/71 R8-2）。
///
/// 判断（修飾キー・ほかの窓）は `command_shortcut` の試験（`tests/controls.rs`）が見る。
/// ここは、本物の系統を回して「どのキーでどの窓が開くか」の結び付けを見る。
#[cfg(test)]
mod shortcut_keys_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// ⌘ と `key` を押した世界で、3つの系統を1回ずつ回し、開いた窓を返す（検索・処理能力・負荷）
    fn opened_by(key: KeyCode) -> (bool, bool, bool) {
        let mut world = World::new();
        world.init_resource::<crate::dialogs::FrontDialog>();
        world.init_resource::<ui::windows::search::SearchInput>();
        world.init_resource::<ui::windows::capacity::CapacityWindow>();
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::SuperLeft);
        keys.press(key);
        world.insert_resource(keys);
        world.run_system_once(search_key).expect("回る");
        let search = world
            .resource::<crate::dialogs::FrontDialog>()
            .is_open(crate::dialogs::FrontWindow::Search);
        // 検索が開いたら、ほかの系統は「窓が開いている」で黙る。結び付けを見るために閉じてから回す
        world.resource_mut::<crate::dialogs::FrontDialog>().close();
        world.run_system_once(capacity_key).expect("回る");
        let capacity = world
            .resource::<ui::windows::capacity::CapacityWindow>()
            .open;
        world.run_system_once(load_key).expect("回る");
        let load = world
            .resource::<crate::dialogs::FrontDialog>()
            .is_open(crate::dialogs::FrontWindow::Load);
        (search, capacity, load)
    }

    #[test]
    fn each_key_opens_its_own_window() {
        assert_eq!(opened_by(KeyCode::KeyF), (true, false, false), "⌘F");
        assert_eq!(opened_by(KeyCode::KeyL), (false, true, false), "⌘L");
        assert_eq!(opened_by(KeyCode::KeyK), (false, false, true), "⌘K");
        assert_eq!(
            opened_by(KeyCode::KeyG),
            (false, false, false),
            "⌘G で何かが開いた"
        );
    }
}
