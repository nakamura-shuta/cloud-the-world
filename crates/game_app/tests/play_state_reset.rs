//! プレイに入り直したとき、前回の状態が居座らないこと。
//!
//! `NodeId` は盤面を作り直すと0から振り直されるので、持ち越すと前の選択が別の建物を指し、
//! 掴んだままの配線が新しい盤面へ効き、前の対応表と秘密損失の表示が残る。
//! 実際に状態遷移させて確かめ、取り込み側は本番の `apply` を直に呼ぶ
//! （擬似のシステムだと、本番が掃除をやめても気付けない）。

use bevy::prelude::*;
use game_app::GameState;
use game_app::iac::import::{DroppedSecret, ImportReport};
use game_app::play::design::document::IaCState;
use game_app::play::input::camera_pan::{BoardClick, GestureState};
use game_app::play::input::wiring::{LinkDrag, SelectedEdge};
use game_app::play::placement::{DragState, SelectedNode, SelectedService};
use game_app::play::ui::windows::export::{ExportPathInput, ExportState};
use game_app::play::ui::windows::import::{DropAccepting, FileHovering, ImportPathInput};
use game_app::play::{Phase, enter_sandbox};
use iac_core::cfn::LogicalId;
use iac_core::{IaCDocument, ImportSource, NodeBindings};
use sim_core::{NodeId, ServiceRef};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// 前回のプレイで溜まっていた状態を全部載せたアプリ。
///
/// 入口はここで自前に登録しているので、`PlayPlugin` 側の登録し忘れはこれでは落ちない
/// ——そちらは `the_play_state_reset_is_registered_on_entering_the_game`
/// （`tests/architecture/project.rs`）が見る。
fn app_with_leftovers() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<GameState>()
        .init_state::<Phase>()
        .init_resource::<SelectedNode>()
        .init_resource::<DragState>()
        .init_resource::<game_app::play::rendering::board_view::BoardProjection>()
        .init_resource::<SelectedService>()
        .init_resource::<LinkDrag>()
        .init_resource::<SelectedEdge>()
        .init_resource::<game_app::play::input::wiring::LinkHint>()
        .init_resource::<IaCState>()
        .init_resource::<game_app::sim_overrides::SimOverrides>()
        .init_resource::<ImportPathInput>()
        .init_resource::<DropAccepting>()
        .init_resource::<FileHovering>()
        .init_resource::<ExportPathInput>()
        .init_resource::<ExportState>()
        .init_resource::<game_app::play::project::edit::EditTarget>()
        // SIMULATION 節の画面状態（docs/25 §7）——前の盤面の ID を握る
        .init_resource::<game_app::play::ui::sim_section::SimOverrideTarget>()
        .init_resource::<game_app::play::ui::sim_section::TrafficInput>()
        .init_resource::<game_app::play::ui::sim_section::TokenInput>()
        .init_resource::<GestureState>()
        .init_resource::<game_app::play::input::gesture::UiPanels>()
        .init_resource::<BoardClick>()
        .init_resource::<game_app::play::input::frame_grip::FrameLabels>()
        .init_resource::<game_app::play::input::frame_grip::FrameGrip>()
        .init_resource::<game_app::play::input::camera_pan::FocusRequest>()
        .init_resource::<game_app::play::rendering::traffic::DotSpawnAcc>()
        .init_resource::<game_app::play::rendering::traffic::CoinSpawnAcc>()
        .init_resource::<game_app::play::ui::windows::save::SandboxSaveUi>()
        .init_resource::<game_app::play::ui::windows::save::SandboxSaveState>()
        // UI 一時状態（`enter_sandbox` の2つ目の処理・docs/62 §4）
        .init_resource::<game_app::play::diagnostics::notice::Notices>()
        .init_resource::<game_app::play::ui::windows::confirm::PendingRemove>()
        .init_resource::<game_app::play::ui::windows::confirm::PendingLeave>()
        .init_resource::<game_app::play::ui::windows::confirm::PendingReplace>()
        .init_resource::<game_app::play::simulation::result::LastFinishedRun>()
        .init_resource::<game_app::play::placement::place_into_window::PendingSubnetWindow>()
        .init_resource::<game_app::play::placement::name_window::PendingName>()
        .init_resource::<game_app::play::placement::subnet_move_window::PendingSubnetMove>()
        .init_resource::<game_app::play::ui::windows::network_op::PendingNetworkOp>()
        // 盤面に出ないリソースを消す確認（docs/64 段A）
        .init_resource::<game_app::play::ui::windows::remove_resource::PendingRemoveResource>()
        // 既定ネットワークを戻す確認（docs/63 §2）
        .init_resource::<game_app::play::ui::windows::restore_network::PendingRestore>()
        // 探す窓の打ちかけの字（docs/65 段2）
        .init_resource::<game_app::play::ui::windows::search::SearchInput>()
        // 処理能力の窓が開いているか（docs/66 §6）
        .init_resource::<game_app::play::ui::windows::capacity::CapacityWindow>()
        // 負荷の窓に打っている字（docs/66 の決めること8）
        .init_resource::<game_app::play::design::load::LoadDraft>()
        // 盤面の見え方と掴みかけ
        .init_resource::<game_app::play::rendering::board_view::BoardView>()
        .init_resource::<game_app::play::rendering::board_view::CameraByRegion>()
        .init_resource::<game_app::play::placement::GhostAim>()
        .init_resource::<game_app::play::placement::DropForecast>()
        .init_resource::<game_app::play::placement::PickedSubnets>()
        .init_resource::<game_app::play::ui::hud::PaletteUi>()
        .init_resource::<game_app::play::ui::hud::DetailScopeUi>()
        // 設計を組む入力——`enter_sandbox` は `ProjectCommand::Reset` を通すので、ミッションを
        // 読む材料が要る。既定（`PlaySource::Mission`＋空の目次）は埋め込み版へ落ちる（I/O なし）
        .insert_resource(game_app::content::CatalogRes(
            sim_core::Catalog::slice_default(),
        ))
        .init_resource::<game_app::content::MissionIndex>()
        .init_resource::<game_app::content::MissionSlot>()
        .init_resource::<game_app::content::PlaySource>()
        .add_systems(OnEnter(GameState::InGame), enter_sandbox);

    // --- 前のプレイの残骸 ---
    app.world_mut().resource_mut::<SelectedNode>().0 = Some(NodeId(7));
    app.world_mut().resource_mut::<SelectedService>().0 = Some(ServiceRef::new("ec2", "t3.micro"));
    app.world_mut().resource_mut::<LinkDrag>().from = Some(NodeId(3));
    app.world_mut().resource_mut::<SelectedEdge>().0 = Some((NodeId(1), NodeId(2)));

    let mut iac = app.world_mut().resource_mut::<IaCState>();
    iac.document = Some(IaCDocument::new(ImportSource::CfnTemplate));
    iac.bindings = {
        let mut b = NodeBindings::new();
        b.bind(NodeId(9), vec![id("Ghost")]).unwrap();
        b
    };
    iac.losses = ImportReport {
        secrets_dropped: vec![DroppedSecret {
            logical_id: id("Db1"),
            property: "MasterUserPassword".into(),
            path: None,
        }],
    };
    app.world_mut().resource_mut::<ImportPathInput>().path = "/前回のパス.json".into();
    // 「足す」の選択も持ち越さない——残ると次の取り込みが意図と違う経路へ行く
    app.world_mut().resource_mut::<ImportPathInput>().merge = true;
    // 受け皿も消えること——残ると、入り直した直後に見えない場所で受ける
    app.world_mut().resource_mut::<DropAccepting>().0 = true;
    // 掴んでいる印。`HoveredFileCanceled` が来ない遷移（フォーカス喪失など）で残りうる
    app.world_mut().resource_mut::<FileHovering>().0 = true;
    // 押下中の状態。ボタンを押したまま入場すると、1フレーム目に建物が置かれる
    app.world_mut().resource_mut::<GestureState>().0 =
        game_app::play::input::gesture::Gesture::Panning {
            last: bevy::math::Vec2::new(3.0, 4.0),
        };
    app.world_mut().resource_mut::<BoardClick>().0 = Some(bevy::math::Vec2::new(5.0, 6.0));
    {
        use game_app::play::input::frame_grip::{FrameGrip, FrameLabels};
        let gone = iac_core::LogicalId::parse("Gone").unwrap();
        let rect = bevy::math::Rect::new(0.0, 0.0, 9.0, 9.0);
        app.world_mut().resource_mut::<FrameLabels>().0 = vec![(gone.clone(), rect)];
        *app.world_mut().resource_mut::<FrameGrip>() = FrameGrip {
            hover: true,
            lifted: Some((gone, bevy::math::Vec2::ZERO)),
        };
    }
    // 書き出しの保存先と結果
    {
        let mut ex = app.world_mut().resource_mut::<ExportPathInput>();
        ex.path = "/前回の保存先.json".into();
        ex.overwrite_for = Some(("/前回の保存先.json".into(), Default::default()));
        ex.edited = true;
    }
    app.world_mut().resource_mut::<ExportState>().0 = Some(Err(
        game_app::play::ui::windows::export::ExportUiError::EmptyPath,
    ));
    // 保存の結果・保存地点・押された要求
    {
        let mut save = app
            .world_mut()
            .resource_mut::<game_app::play::ui::windows::save::SandboxSaveState>();
        save.last = Some(Ok(game_app::play::ui::windows::save::Outcome::Saved {
            path: "/前回のセーブ.ron".into(),
        }));
        save.saved = Some(
            game_app::persistence::sandbox::capture(
                &game_app::play::design::city::CityGraph::default(),
                None,
                &NodeBindings::new(),
                &ImportReport::default(),
                &[],
                &[],
                0,
                &Default::default(),
                &sim_core::LoadScale::none(),
                None,
            )
            .expect("空の盤面は保存できる"),
        );
        save.unsaved = true;
    }
    app.world_mut()
        .resource_mut::<game_app::play::ui::windows::save::SandboxSaveUi>()
        .save_requested = true;
    // 開いたままの SIMULATION の窓と rps の欄（docs/25 §7）
    app.world_mut()
        .resource_mut::<game_app::play::ui::sim_section::SimOverrideTarget>()
        .0 = Some(id("Ghost"));
    {
        let mut traffic = app
            .world_mut()
            .resource_mut::<game_app::play::ui::sim_section::TrafficInput>();
        traffic.node = Some(NodeId(9));
        traffic.text = "42".into();
        traffic.error = Some("前回のエラー".into());
    }
    // トークン量の欄（docs/60 §3.1）——rps の欄と同じく `NodeId` を握る
    {
        let mut tokens = app
            .world_mut()
            .resource_mut::<game_app::play::ui::sim_section::TokenInput>();
        tokens.node = Some(NodeId(9));
        tokens.input_text = "900".into();
        tokens.output_text = "90".into();
        tokens.error = Some("前回のエラー".into());
    }
    app
}

/// 前のプレイのミッションを作る（中身は何でもよい・`id` で見分ける）。
/// `Mission` は `Default` を持たないので、出荷しているミッションを1本読んで使う。
fn stale_mission() -> sim_core::Mission {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/missions/mission01.ron");
    let src = std::fs::read_to_string(&path).expect("mission01.ron");
    sim_core::Mission::from_ron(&src).expect("mission01.ron が読める")
}

fn enter_game(app: &mut App) {
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::InGame);
    app.update();
}

#[test]
fn entering_the_game_drops_every_node_id_bearing_selection() {
    // 盤面を作り直すと `NodeId` は0から振り直される。持ち越すと前の選択が別の建物を指す
    let mut app = app_with_leftovers();
    enter_game(&mut app);

    let w = app.world();
    assert_eq!(w.resource::<SelectedNode>().0, None, "選択ノード");
    assert!(w.resource::<DragState>().0.is_none(), "ドラッグ");
    assert_eq!(w.resource::<LinkDrag>().from, None, "配線ドラッグ");
    assert_eq!(w.resource::<SelectedEdge>().0, None, "選択中の線");
    // パレットの選択も落とす——新しい盤面でそのサービスが置ける保証が無い
    assert!(w.resource::<SelectedService>().0.is_none(), "パレット");
}

#[test]
fn entering_the_game_drops_the_imported_document() {
    // 残すと、盤面は新しいのに前のテンプレートの対応表・秘密損失の表示が居座る
    let mut app = app_with_leftovers();
    enter_game(&mut app);

    let w = app.world();
    let iac = w.resource::<IaCState>();
    // 正本そのものは在ってよい（初期ノードを通すので入場直後から在る・docs/20 §1.8）。
    // 残ってはいけないのは前のプレイの取り込み
    let doc = iac.document.as_ref().expect("入場したのに正本が無い");
    assert_ne!(
        doc.source,
        ImportSource::CfnTemplate,
        "前の取り込み（テンプレート由来の正本）が残った"
    );
    assert!(
        iac.bindings.resources_of(NodeId(9)).is_empty(),
        "前の対応表（Ghost）が残った"
    );
    assert!(
        !iac.losses.blocks_export(),
        "秘密損失が残った（書き出しが理由なく止まる）"
    );
    assert!(iac.last.is_none(), "前回の取り込み結果が残った");
    assert!(
        w.resource::<ImportPathInput>().path.is_empty(),
        "パスが残った"
    );
    assert!(
        !w.resource::<ImportPathInput>().merge,
        "「足す」の選択が残っている"
    );
    assert!(
        w.resource::<IaCState>().last_merge.is_none(),
        "前回の併合結果が残っている"
    );
    assert!(
        w.resource::<ImportPathInput>().requested.is_none(),
        "取り込み要求が残った（入り直した直後に前回のファイルを読む）"
    );
    assert!(
        !w.resource::<DropAccepting>().0,
        "受け皿が残った（見えない場所で受ける）"
    );
    assert!(
        !w.resource::<FileHovering>().0,
        "掴んでいる印が残った（何も掴んでいないのに受け皿が緑のまま）"
    );
}

/// 保存の状態も持ち越さない。前回の保存地点が残ると、何も保存していない盤面が
/// 「変更なし」に見える（押し忘れて失う）。
#[test]
fn entering_the_game_drops_the_save_point() {
    use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi};

    let mut app = app_with_leftovers();
    enter_game(&mut app);

    let w = app.world();
    let save = w.resource::<SandboxSaveState>();
    assert!(save.saved.is_none(), "前回の保存地点が残った");
    assert!(save.last.is_none(), "前回の「保存しました」が残った");
    assert!(
        !w.resource::<SandboxSaveUi>().save_requested,
        "押された要求が残った（入り直した直後に保存が走る）"
    );
}

/// 開いたままの SIMULATION の設定も持ち越さない（docs/25 §7）。窓は `LogicalId`、
/// rps の欄は `NodeId` を握るので、残ると別のものを指す（`EditTarget` と同じ理由）。
#[test]
fn entering_the_game_drops_the_open_simulation_panel() {
    use game_app::play::ui::sim_section::{SimOverrideTarget, TrafficInput};

    let mut app = app_with_leftovers();
    enter_game(&mut app);

    let w = app.world();
    assert!(
        w.resource::<SimOverrideTarget>().0.is_none(),
        "上書きの窓が前の正本のリソースを指したまま残った"
    );
    let traffic = w.resource::<TrafficInput>();
    assert!(
        traffic.node.is_none(),
        "rps の欄が前の建物を指したまま残った"
    );
    assert!(traffic.text.is_empty(), "前回打った数字が残った");
    assert!(traffic.error.is_none(), "前回のエラーが残った");
}

/// トークン量の欄も持ち越さない（docs/60 §3.1）。入り直すと `NodeId` は振り直されるので、
/// 残ると同じ ID の建物に前回打った数字が出る（画面での確認は `hud_apply` の
/// `reentering_shows_the_new_board_tokens_not_the_last_typed_ones`）
#[test]
fn entering_the_game_drops_the_token_fields() {
    use game_app::play::ui::sim_section::TokenInput;

    let mut app = app_with_leftovers();
    enter_game(&mut app);

    let tokens = app.world().resource::<TokenInput>();
    assert!(
        tokens.node.is_none(),
        "トークン量の欄が前の建物を指したまま残った"
    );
    assert!(
        tokens.input_text.is_empty() && tokens.output_text.is_empty(),
        "前回打った数字が残った"
    );
    assert!(tokens.error.is_none(), "前回のエラーが残った");
}

/// 入場は設計の4つ（盤面・ミッション・上書き・正本）をまとめて置き換える
/// （docs/59 §16 手順4' の4）。前の盤面を握ったまま入場しても、この試験でしか落ちない。
#[test]
fn entering_the_game_replaces_all_four_pieces_of_the_design() {
    let mut app = app_with_leftovers();

    // 前のプレイの盤面（ノードも変更回数も持つ）
    let mut leftover = game_app::play::design::city::CityGraph::default();
    let ghost = leftover.graph.add_node(ServiceRef::new("ec2", "t3.micro"));
    leftover.pos.insert(ghost, (30, 17));
    leftover.change_count = 5;
    leftover.default_region = Some("us-east-1".into());
    app.insert_resource(leftover);

    // 前のプレイのミッション——「在るか」だけだと差し替えを消しても通るので、中身で見る
    let mut stale = stale_mission();
    stale.id = "zz_stale_mission".into();
    app.insert_resource(game_app::content::MissionRes(stale));

    // 前のプレイの上書き——宣言だけ残ると、新しい盤面の同名リソースに効く（docs/25 §3）
    app.world_mut()
        .resource_mut::<game_app::sim_overrides::SimOverrides>()
        .set_variant(id("Web1"), "t3.large");

    enter_game(&mut app);

    // --- 1. 盤面 ---
    let city = app
        .world()
        .resource::<game_app::play::design::city::CityGraph>();
    assert_eq!(
        city.change_count, 0,
        "⚠️ **変更回数が持ち越された**——★の判定が前のプレイのぶんで始まる"
    );
    assert!(
        !city.pos.contains_key(&ghost) || city.graph.nodes().len() != 1,
        "⚠️ **前の盤面がそのまま残っている**"
    );
    assert_eq!(
        city.default_region.as_deref(),
        Some("ap-northeast-1"),
        "⚠️ **既定リージョンが前のプレイのまま**——配線判定がシムとずれる"
    );

    // --- 2. ミッション ---
    let mission = app
        .world()
        .get_resource::<game_app::content::MissionRes>()
        .expect(
            "⚠️ **ミッションが差されていない**——同じ画面で動く hud::ui / \
                 start_sim / tick_sim が「Resource does not exist」で落ちる",
        );
    assert_ne!(
        mission.0.id, "zz_stale_mission",
        "⚠️ **前のプレイのミッションが居座っている**——\
         クリア条件も予算も前の依頼のままになる"
    );

    // --- 3. 上書き ---
    assert!(
        app.world()
            .resource::<game_app::sim_overrides::SimOverrides>()
            .is_empty(),
        "⚠️ **前のプレイの上書きが残っている**（docs/25 §3）"
    );

    // --- 4. 正本 ---（初期ノードは通すので在る。見るのは前の取り込みが消えたか・docs/20 §1.8）
    let iac = app.world().resource::<IaCState>();
    let doc = iac
        .document
        .as_ref()
        .expect("⚠️ **入場したのに正本が無い**");
    assert_ne!(
        doc.source,
        ImportSource::CfnTemplate,
        "⚠️ **前のプレイの正本が残っている**"
    );
    assert!(
        iac.bindings.resources_of(NodeId(9)).is_empty(),
        "⚠️ **前のプレイの対応表が残っている**"
    );
}

/// Reset は `IaCState` の残りの欄（取り込み元・省いた記録・併合の結果・射影の報告）も落とす
/// （docs/59 §16.3・docs/71 R3-2）。欄が増えても落とし忘れないよう、Reset は既定から組む。
#[test]
fn entering_the_game_drops_the_rest_of_the_imported_state() {
    let mut app = app_with_leftovers();
    {
        let mut iac = app.world_mut().resource_mut::<IaCState>();
        iac.imported_from
            .push(game_app::persistence::sandbox::ImportedFrom {
                path: "/前回の取り込み.json".into(),
                sha256: "aaa".into(),
                applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
            });
        iac.omitted.push(iac_core::OmittedForSave {
            logical_id: id("Ghost"),
            property: "UserData".into(),
            path: None,
            why: iac_core::Sensitivity::MaySecret,
        });
        iac.last_merge = Some(iac_core::MergeReport {
            added: vec![id("Ghost")],
            identical: vec![],
        });
        iac.reservations
            .rejected_overrides
            .push(game_app::iac::projection::RejectedOverride {
                node: None,
                logical_id: id("Ghost"),
                declared: "t9.huge".into(),
            });
    }
    enter_game(&mut app);

    let iac = app.world().resource::<IaCState>();
    assert!(
        iac.imported_from.is_empty(),
        "前の取り込み元が残った（別の盤面で読み直す）"
    );
    assert!(
        iac.omitted.is_empty(),
        "前に省いた記録が残った（理由なく書き出せない）"
    );
    assert!(iac.last_merge.is_none(), "前回の併合の結果が残った");
    assert!(
        iac.reservations.rejected_overrides.is_empty(),
        "前の盤面の射影の報告が残った"
    );
}

#[test]
fn a_second_entry_starts_clean_too() {
    // 1度目で消えても、2度目に前の残骸が復活しないこと
    let mut app = app_with_leftovers();
    enter_game(&mut app);

    // 2度目のプレイで溜め直す
    app.world_mut().resource_mut::<SelectedNode>().0 = Some(NodeId(2));
    app.world_mut().resource_mut::<IaCState>().document =
        Some(IaCDocument::new(ImportSource::InGame));
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Title);
    app.update();
    enter_game(&mut app);

    let w = app.world();
    assert_eq!(w.resource::<SelectedNode>().0, None);
    // 溜めた空の正本が組み直したものへ置き換わっていること（中身が在れば置き換わった証拠）
    let doc = w
        .resource::<IaCState>()
        .document
        .as_ref()
        .expect("⚠️ **2度目の入場で正本が無い**");
    assert!(
        !doc.resources.is_empty(),
        "⚠️ **2度目に溜めた空の正本が居座っている**（組み直していない）"
    );
}

// =============================================================================
// 取り込み側（盤面の置き換え）
// =============================================================================

/// 盤面を置き換える本番の3系統（取り込み・読み直し・読み込み）は、選択を落とす
/// （docs/59 §18.4・docs/71 R3-2 まとまり B）。本番のシステムそのものを回す
/// ——擬似のシステムだと、本番が掃除をやめても鳴らない。
mod board_replacement {
    use super::*;
    use bevy::ecs::message::Messages;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::window::FileDragAndDrop;
    use game_app::content::{CatalogRes, PlaySource};
    use game_app::play::design::city::CityGraph;

    const TEMPLATE: &str = r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue"}}}"#;

    fn scratch_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ctw-replace-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("試験用の場所を作れる");
        let path = dir.join("refs.json");
        std::fs::write(&path, TEMPLATE).expect("書ける");
        path
    }

    /// サンドボックスの設計中。前の盤面の選択を握っている
    fn design_world() -> World {
        let mut world = World::new();
        world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::panic,
        ));
        world.insert_resource(PlaySource::Sandbox);
        world.insert_resource(State::new(Phase::Design));
        world.insert_resource(CatalogRes(sim_core::Catalog::slice_default()));
        world.insert_resource(CityGraph::default());
        world.insert_resource(IaCState::default());
        world.init_resource::<game_app::sim_overrides::SimOverrides>();
        world.init_resource::<ImportPathInput>();
        world.init_resource::<DropAccepting>();
        world.init_resource::<Messages<FileDragAndDrop>>();
        world.init_resource::<game_app::play::diagnostics::notice::Notices>();
        world.init_resource::<game_app::play::ui::windows::save::SandboxSaveState>();
        world.init_resource::<game_app::play::ui::windows::confirm::PendingReplace>();
        world.init_resource::<game_app::dialogs::FrontDialog>();
        world.init_resource::<ExportPathInput>();
        world.init_resource::<ExportState>();
        world.init_resource::<DragState>();
        world.init_resource::<game_app::play::rendering::board_view::BoardProjection>();
        world.init_resource::<game_app::play::ui::sim_section::SimOverrideTarget>();
        world.init_resource::<game_app::play::ui::sim_section::TrafficInput>();
        world.init_resource::<game_app::play::ui::sim_section::TokenInput>();
        world.init_resource::<SelectedService>();
        world.init_resource::<game_app::play::input::wiring::LinkHint>();
        world.insert_resource(SelectedNode(Some(NodeId(7))));
        world.insert_resource(LinkDrag {
            from: Some(NodeId(3)),
            ..Default::default()
        });
        world.insert_resource(SelectedEdge(Some((NodeId(1), NodeId(2)))));
        world
    }

    fn assert_dropped_and_replaced(world: &World, what: &str) {
        assert_eq!(
            world.resource::<SelectedNode>().0,
            None,
            "{what}: 選択ノードが残った"
        );
        assert_eq!(
            world.resource::<LinkDrag>().from,
            None,
            "{what}: 掴んだ配線が残った"
        );
        assert_eq!(
            world.resource::<SelectedEdge>().0,
            None,
            "{what}: 選択中の線が残った"
        );
        // 盤面も実際に置き換わっている（掃除だけして当てていない、を弾く）
        assert_eq!(
            world.resource::<CityGraph>().graph.nodes().len(),
            1,
            "{what}: 盤面が置き換わっていない"
        );
    }

    #[test]
    fn importing_drops_the_selection() {
        let path = scratch_file("import");
        let mut world = design_world();
        world.resource_mut::<ImportPathInput>().requested = Some(path.clone());
        world
            .run_system_once(game_app::play::ui::windows::import::run_import)
            .expect("回る");
        assert_dropped_and_replaced(&world, "取り込み");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn recovering_drops_the_selection() {
        let path = scratch_file("recover");
        let mut world = design_world();
        world.resource_mut::<IaCState>().imported_from.push(
            game_app::persistence::sandbox::ImportedFrom {
                path: path.display().to_string(),
                sha256: game_app::persistence::sandbox::digest_of(TEMPLATE.as_bytes()),
                applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
            },
        );
        world.resource_mut::<ExportPathInput>().recover_requested = true;
        world
            .run_system_once(game_app::play::ui::windows::import::run_recover)
            .expect("回る");
        assert!(
            world.resource::<ExportState>().0.is_none(),
            "前提: 読み直しが失敗した"
        );
        assert_dropped_and_replaced(&world, "読み直し");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 取り込みと読み直しは、盤面の大きさ（`GRID_W`×`GRID_H`）で並べる（docs/29 §4.2・docs/71 R3-2 まとまり H）。
    ///
    /// 空きマスは範囲の中心から近い順に使う（`build::free_cells`）ので、1つ置いた建物が盤面の
    /// 中心に来れば盤面の大きさで並べている。中心は定数から出す（ベタ書きした経路だけがずれて落ちる）。
    fn assert_laid_out_on_the_whole_board(world: &World, what: &str) {
        use game_app::play::design::city::{GRID_H, GRID_W};
        let city = world.resource::<CityGraph>();
        let node = city.graph.nodes().first().expect("置かれている").id;
        let cell = city.pos[&node];
        let centers_x = [(GRID_W - 1) / 2, GRID_W / 2];
        let centers_y = [(GRID_H - 1) / 2, GRID_H / 2];
        assert!(
            centers_x.contains(&cell.0) && centers_y.contains(&cell.1),
            "{what}: 盤面（{GRID_W}×{GRID_H}）の中心に置かれていない——別の大きさで並べた: {cell:?}"
        );
    }

    #[test]
    fn importing_lays_out_on_the_whole_board() {
        let path = scratch_file("import-size");
        let mut world = design_world();
        world.resource_mut::<ImportPathInput>().requested = Some(path.clone());
        world
            .run_system_once(game_app::play::ui::windows::import::run_import)
            .expect("回る");
        assert_laid_out_on_the_whole_board(&world, "取り込み");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn recovering_lays_out_on_the_whole_board() {
        let path = scratch_file("recover-size");
        let mut world = design_world();
        world.resource_mut::<IaCState>().imported_from.push(
            game_app::persistence::sandbox::ImportedFrom {
                path: path.display().to_string(),
                sha256: game_app::persistence::sandbox::digest_of(TEMPLATE.as_bytes()),
                applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
            },
        );
        world.resource_mut::<ExportPathInput>().recover_requested = true;
        world
            .run_system_once(game_app::play::ui::windows::import::run_recover)
            .expect("回る");
        assert_laid_out_on_the_whole_board(&world, "読み直し");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn loading_drops_the_selection() {
        use game_app::persistence::sandbox::{SandboxSaveFile, write_to_path};
        use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi};

        // 1つ置いた盤面を保存しておく
        let path = scratch_file("load").with_file_name("sandbox.ron");
        let imported = game_app::iac::import_pipeline::import_template(
            TEMPLATE,
            &sim_core::Catalog::slice_default(),
            game_app::iac::build::Layout {
                width: 16,
                height: 9,
            },
            None,
            game_app::iac::import_pipeline::Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");
        let mut city = CityGraph::default();
        let bindings = city.apply_board(imported.board);
        let save = game_app::persistence::sandbox::capture(
            &city,
            Some(&imported.document),
            &bindings,
            &ImportReport::default(),
            &[],
            &[],
            0,
            &Default::default(),
            &sim_core::LoadScale::none(),
            None,
        )
        .expect("保存できる");
        write_to_path(&save, path.clone()).expect("書ける");

        let mut world = design_world();
        world.insert_resource(SandboxSaveFile(Some(path.clone())));
        world.init_resource::<SandboxSaveState>();
        world.insert_resource(SandboxSaveUi {
            load_requested: true,
            ..Default::default()
        });
        world.init_resource::<game_app::play::project::edit::EditTarget>();
        world
            .run_system_once(game_app::play::ui::windows::save::run_load)
            .expect("回る");
        assert_dropped_and_replaced(&world, "読み込み");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

/// 取り込みを1回走らせるだけのアプリ。
fn app_with_import() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<GameState>()
        .init_state::<Phase>()
        .init_resource::<SelectedNode>()
        .init_resource::<DragState>()
        .init_resource::<game_app::play::rendering::board_view::BoardProjection>()
        .init_resource::<SelectedService>()
        .init_resource::<LinkDrag>()
        .init_resource::<SelectedEdge>()
        .init_resource::<game_app::play::input::wiring::LinkHint>()
        .init_resource::<game_app::play::design::city::CityGraph>()
        .init_resource::<IaCState>()
        .init_resource::<game_app::sim_overrides::SimOverrides>()
        .add_systems(Update, import_into_board);
    app
}

/// テンプレートを1つ取り込んで盤面へ当てる（本番と同じ Command）。
///
/// 選択の掃除は本番の `run_import` が受け持つ——ここは取り込み結果の記録だけを見る
/// （選択は `board_replacement::importing_drops_the_selection` が見る）。
fn import_into_board(
    mut city: ResMut<game_app::play::design::city::CityGraph>,
    mut state: ResMut<IaCState>,
    mut selection: game_app::play::BoardSelection,
) {
    let imported = game_app::iac::import_pipeline::import_template(
        r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue"}}}"#,
        &sim_core::Catalog::slice_default(),
        game_app::iac::build::Layout {
            width: 16,
            height: 9,
        },
        None,
        game_app::iac::import_pipeline::Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    game_app::play::project::apply_import(
        &mut state,
        &mut city,
        &mut Default::default(),
        Ok(imported),
        Some(game_app::persistence::sandbox::ImportedFrom {
            path: "/どこか/refs.json".into(),
            sha256: "aaa".into(),
            applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
        }),
    );
    selection.clear();
}

#[test]
fn re_entering_clears_the_pointer_gesture() {
    // 押下中のジェスチャと、渡しかけのクリックを持ち越さない
    // ——`BoardClick` が残ると `place_or_remove` が1フレーム目に建物を置く
    let mut app = app_with_leftovers();
    enter_game(&mut app);

    assert_eq!(
        app.world().resource::<GestureState>().0,
        game_app::play::input::gesture::Gesture::Idle,
        "押下中の状態が残っている"
    );
    assert_eq!(
        app.world().resource::<BoardClick>().0,
        None,
        "配置のクリックが残っている"
    );
    use game_app::play::input::frame_grip::{FrameGrip, FrameLabels};
    assert!(
        app.world().resource::<FrameLabels>().0.is_empty(),
        "前の画面の名札を、同じ所で掴める"
    );
    assert_eq!(*app.world().resource::<FrameGrip>(), FrameGrip::default());
}

#[test]
fn re_entering_clears_the_export_destination() {
    // 前のミッションの保存先を持ち越さない——そのまま押して関係の無いファイルを上書きする
    let mut app = app_with_leftovers();
    enter_game(&mut app);

    let ex = app.world().resource::<ExportPathInput>();
    assert!(ex.path.is_empty(), "保存先が残っている: {}", ex.path);
    assert!(ex.overwrite_for.is_none(), "上書きの許しが残っている");
    assert!(!ex.edited, "人が触った印が残っている");
    assert!(
        app.world().resource::<ExportState>().0.is_none(),
        "前回の結果が残っている"
    );
}

#[test]
fn a_successful_import_remembers_where_it_came_from() {
    // 保存先の既定はここから作る（`ui::windows::export::default_export_path`）。
    // 覚えるのをやめても、ほかの試験は気付かない
    let mut app = app_with_import();
    app.update();

    assert_eq!(
        app.world().resource::<IaCState>().last_import_path(),
        Some(std::path::Path::new("/どこか/refs.json"))
    );
    // その値が実際に保存先の既定になる（覚えるだけで使わない、を弾く）
    assert_eq!(
        game_app::play::ui::windows::export::default_export_path(
            app.world().resource::<IaCState>().last_import_path(),
            game_app::play::ui::windows::export::ExportFormat::CfnJson
        ),
        "/どこか/refs-export.json"
    );
}

/// 読めなかったファイルを当てる（本番と同じ `apply`）。
fn failed_import(
    mut city: ResMut<game_app::play::design::city::CityGraph>,
    mut state: ResMut<IaCState>,
    _selection: game_app::play::BoardSelection,
) {
    game_app::play::project::apply_import(
        &mut state,
        &mut city,
        &mut Default::default(),
        Err(game_app::iac::import_pipeline::ImportFlowError::Read {
            path: "/よめない.json".into(),
            kind: std::io::ErrorKind::NotFound,
        }),
        Some(game_app::persistence::sandbox::ImportedFrom {
            path: "/よめない.json".into(),
            sha256: "bbb".into(),
            applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
        }),
    );
}

#[test]
fn a_failed_import_does_not_change_where_it_came_from() {
    // 読めなかった道を保存先の既定にしない（前に取り込んだもののままでいる）
    use bevy::ecs::system::RunSystemOnce;
    let mut app = app_with_import();
    app.world_mut()
        .resource_mut::<IaCState>()
        .imported_from
        .push(game_app::persistence::sandbox::ImportedFrom {
            path: "/まえの/a.json".into(),
            sha256: "ccc".into(),
            applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
        });
    app.world_mut().run_system_once(failed_import).unwrap();

    assert_eq!(
        app.world().resource::<IaCState>().last_import_path(),
        Some(std::path::Path::new("/まえの/a.json"))
    );
}

// =============================================================================
// 「足す」は省いた記録を消さない
// =============================================================================

/// セーブから戻した直後の状態——`UserData` が抜けていて、その記録が在る。
fn state_restored_with_an_omission() -> IaCState {
    let mut doc = iac_core::IaCDocument::new(ImportSource::CfnTemplate);
    // 値はもう無い（セーブに入れなかった）。記録だけが残っている
    doc.resources
        .insert(
            id("Instance1"),
            iac_core::IaCResource::new("AWS::EC2::Instance"),
        )
        .unwrap();
    IaCState {
        document: Some(doc),
        // すでに1本取り込んである（これが置き換えで捨てられるか見る）
        imported_from: vec![game_app::persistence::sandbox::ImportedFrom {
            path: "/a.json".into(),
            sha256: "aaa".into(),
            applied_as: game_app::persistence::sandbox::AppliedAs::Replace,
        }],
        omitted: vec![iac_core::OmittedForSave {
            logical_id: id("Instance1"),
            property: "UserData".into(),
            path: None,
            why: iac_core::ledger::Sensitivity::MaySecret,
        }],
        ..IaCState::default()
    }
}

const CLEAN_TEMPLATE: &str = r#"{"Resources":{
    "Bucket9": {"Type":"AWS::S3::Bucket","Properties":{"BucketName":"logs"}}
}}"#;

/// 本番の `apply` を通す（擬似の経路だと、本番が規則を変えても気付けない）。
fn apply_a_template(applied_as: game_app::persistence::sandbox::AppliedAs) -> IaCState {
    use bevy::ecs::system::RunSystemOnce;
    use game_app::iac::import_pipeline::{Existing, import_template};

    let mut app = app_with_import();
    *app.world_mut().resource_mut::<IaCState>() = state_restored_with_an_omission();

    app.world_mut()
        .run_system_once(
            move |mut city: ResMut<game_app::play::design::city::CityGraph>,
                  mut state: ResMut<IaCState>,
                  _selection: game_app::play::BoardSelection| {
                let board = game_app::board::Board::default();
                let doc = state.document.clone().unwrap();
                let existing = match applied_as {
                    game_app::persistence::sandbox::AppliedAs::Replace => Existing::Replace,
                    game_app::persistence::sandbox::AppliedAs::Merge => Existing::MergeInto {
                        document: &doc,
                        board: &board,
                        losses: &state.losses,
                    },
                };
                let result = import_template(
                    CLEAN_TEMPLATE,
                    &sim_core::Catalog::slice_default(),
                    game_app::iac::build::Layout {
                        width: 16,
                        height: 9,
                    },
                    None,
                    existing,
                    &Default::default(),
                );
                game_app::play::project::apply_import(
                    &mut state,
                    &mut city,
                    &mut Default::default(),
                    result,
                    Some(game_app::persistence::sandbox::ImportedFrom {
                        path: "/b.json".into(),
                        sha256: "bbb".into(),
                        applied_as,
                    }),
                );
            },
        )
        .unwrap();
    std::mem::take(&mut *app.world_mut().resource_mut::<IaCState>())
}

#[test]
fn merging_keeps_the_earlier_omissions() {
    // 本命: 「足す」は既存の正本を読み直さないので、A で抜けた値は抜けたまま
    // ——記録を消すと欠けたテンプレートを書き出せる
    use game_app::play::ui::windows::export::{Readiness, readiness};

    let after = apply_a_template(game_app::persistence::sandbox::AppliedAs::Merge);
    assert_eq!(
        after.omitted.len(),
        1,
        "足したら記録が消えた: {:?}",
        after.omitted
    );

    let r = readiness(&after);
    assert!(
        matches!(r, Readiness::BlockedByOmittedFromSave { .. }),
        "足したら書き出せるようになった: {r:?}"
    );
    // 履歴は積まれる——A→B と足した正本は、B だけ読み直しても戻らない
    let paths: Vec<&str> = after
        .imported_from
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(paths, ["/a.json", "/b.json"], "履歴が積まれていない");
}

#[test]
fn replacing_clears_the_earlier_omissions() {
    // 置き換えは消してよい——前の正本ごと捨てる
    use game_app::play::ui::windows::export::{Readiness, readiness};

    let after = apply_a_template(game_app::persistence::sandbox::AppliedAs::Replace);
    assert!(after.omitted.is_empty(), "{:?}", after.omitted);
    assert!(!matches!(
        readiness(&after),
        Readiness::BlockedByOmittedFromSave { .. }
    ));
    // 履歴もそこまでを捨てる——残すと復元手順が2通りになる
    let paths: Vec<&str> = after
        .imported_from
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(paths, ["/b.json"], "置き換えたのに前の履歴が残っている");
}

// =============================================================================
// サンドボックスの初期ネットワーク（docs/33 段2）
// =============================================================================

/// 入場したら遊べる状態になっている（docs/33 段2）。
///
/// 種まきは初期設計の一部で、`ProjectCommand::Reset` が正本ごと差し替える（まく順序という
/// 概念は無い・手順4' の4）。なので順序ではなく入場後の中身を見る。
mod seeding {
    use super::*;
    use game_app::content::PlaySource;
    use game_app::iac::author::{SANDBOX_PRIVATE_SUBNET, SANDBOX_PUBLIC_SUBNET, SANDBOX_VPC};

    /// 足すのは `PlaySource` だけ（種まき用のシステムは無い）。
    fn app_for(source: PlaySource) -> App {
        let mut app = app_with_leftovers();
        app.insert_resource(source);
        app
    }

    #[test]
    fn entering_the_sandbox_seeds_a_network() {
        let mut app = app_for(PlaySource::Sandbox);
        enter_game(&mut app);

        let iac = app.world().resource::<IaCState>();
        let doc = iac
            .document
            .as_ref()
            .expect("入場したのに正本が無い（掃除の後にまいていない）");
        for name in [SANDBOX_VPC, SANDBOX_PUBLIC_SUBNET, SANDBOX_PRIVATE_SUBNET] {
            assert!(
                doc.resources.get(&id(name)).is_some(),
                "{name} が種まきされていない"
            );
        }
        // 囲いは建物ではないので対応表に入らない。初期ノードは結ばれるので、対応表が空かでは
        // なく「囲いが入っていないか」を見る（docs/20 §1.8）
        for name in [SANDBOX_VPC, SANDBOX_PUBLIC_SUBNET, SANDBOX_PRIVATE_SUBNET] {
            assert!(
                iac.bindings.owner_of(&id(name)).is_none(),
                "{name} が対応表に入っている（囲いを建物として扱っている）"
            );
        }
    }

    /// ミッションではまかない（docs/20 §1.8 と同じ線引き）。
    #[test]
    fn a_mission_gets_no_seeded_network() {
        let mut app = app_for(PlaySource::Mission);
        enter_game(&mut app);
        // 正本は作られる（初期ノード）が、ネットワークはまかない（盤面の見た目と遊びを変えない）
        let iac = app.world().resource::<IaCState>();
        let doc = iac
            .document
            .as_ref()
            .expect("ミッションの初期ノードが正本になっていない");
        for name in [SANDBOX_VPC, SANDBOX_PUBLIC_SUBNET, SANDBOX_PRIVATE_SUBNET] {
            assert!(
                doc.resources.get(&id(name)).is_none(),
                "{name} がミッションにまかれている"
            );
        }
    }

    /// 入り直しても同じ——2回目に種が二重にならない・消えない。
    #[test]
    fn a_second_entry_seeds_the_same_network() {
        let mut app = app_for(PlaySource::Sandbox);
        enter_game(&mut app);
        let first = app.world().resource::<IaCState>().document.clone();
        app.world_mut()
            .resource_mut::<NextState<GameState>>()
            .set(GameState::Title);
        app.update();
        enter_game(&mut app);
        let second = app.world().resource::<IaCState>().document.clone();
        assert_eq!(first, second, "入り直すと初期ネットワークが変わる");
    }
}

/// 入場直後に「未保存」の印を出さない（docs/33 段2）。種まきで入場直後の姿は「空」では
/// ないので、`document.is_none()` を条件にすると入った瞬間から印が出る。
#[test]
fn the_seeded_network_alone_is_not_unsaved() {
    use game_app::persistence::sandbox::SandboxSave;
    use game_app::play::ui::windows::save::is_unsaved;

    // 入場直後の姿（盤面は空・正本は種まきしたまま）。`Default` を持たない型なので欄を
    // 明示して組む——欄が増えたらここもコンパイルが通らなくなる
    let entry = SandboxSave {
        version: 1,
        nodes: Vec::new(),
        edges: Vec::new(),
        change_count: 0,
        default_region: None,
        document: Some(game_app::iac::author::sandbox_network()),
        bindings: Vec::new(),
        next_serial: 0,
        imported_from: Vec::new(),
        losses: ImportReport::default(),
        omitted: Vec::new(),
        overrides: Default::default(),
        // 入場直後は倍率も無い（×1.0）
        scale: sim_core::LoadScale::none(),
        // 需要も触っていない（`sandbox.ron` のまま）
        demand: None,
    };
    // 起点は入場直後の姿そのもの（docs/71 R1-5）——手書きの条件ではなく比較で決める。
    // 本物の入場で見る試験は下の `unsaved_mark`
    assert!(
        !is_unsaved(&entry, &Ok(entry.clone())),
        "入場しただけで「未保存」が出る"
    );

    // 種に手を入れたら「未保存」——比較で見ている証拠
    let mut touched = entry.clone();
    touched
        .document
        .as_mut()
        .unwrap()
        .resources
        .remove(&id(game_app::iac::author::SANDBOX_PRIVATE_SUBNET));
    assert!(
        is_unsaved(&entry, &Ok(touched)),
        "初期ネットワークを変えても「未保存」にならない"
    );
}

/// 入場直後からの変化は、どれも「未保存」（docs/71 R1-5）——倍率や需要だけを変えても
/// 「変更なし」と出ると、押し忘れて失う。本物の入場（`enter_sandbox`）と `track_unsaved` を回す。
mod unsaved_mark {
    use super::*;
    use game_app::content::{MissionRes, PlaySource};
    use game_app::play::ui::windows::save::{SandboxSaveState, track_unsaved};

    /// サンドボックスへ入り、もう1フレーム回した世界
    fn entered_sandbox() -> App {
        let mut app = app_with_leftovers();
        app.insert_resource(PlaySource::Sandbox);
        // 欠けた引数で黙って飛ばされないように（既定の処理は warn 止まり）
        app.insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::panic,
        ));
        app.add_systems(
            PostUpdate,
            track_unsaved.run_if(in_state(GameState::InGame)),
        );
        enter_game(&mut app);
        // 入場の次のフレームも回す——入った瞬間だけ印が無い、を見逃さない
        app.update();
        app
    }

    fn unsaved(app: &App) -> bool {
        app.world().resource::<SandboxSaveState>().unsaved
    }

    #[test]
    fn entering_alone_is_not_unsaved() {
        let app = entered_sandbox();
        assert!(!unsaved(&app), "入場しただけで「未保存」が出る");
    }

    #[test]
    fn changing_only_the_load_scale_is_unsaved() {
        let mut app = entered_sandbox();
        app.world_mut()
            .resource_mut::<game_app::play::design::load::LoadCurve>()
            .0 = sim_core::LoadScale::new(vec![(0, 2.0)]).unwrap();
        app.update();
        assert!(
            unsaved(&app),
            "倍率だけ変えても「未保存」にならない——押し忘れて倍率を失う"
        );
    }

    #[test]
    fn changing_only_the_demand_is_unsaved() {
        let mut app = entered_sandbox();
        app.world_mut().resource_mut::<MissionRes>().0.demand.push(
            sim_core::mission::DemandPoint {
                t_min: 9999,
                rps: 7.0,
            },
        );
        app.update();
        assert!(
            unsaved(&app),
            "需要だけ変えても「未保存」にならない——押し忘れて需要を失う"
        );
    }
}

/// 入り直すと、前の盤面の倍率を持ち越さない（docs/66・docs/71 R3-2）——
/// 持ち越すと、別のミッションで「なぜか5倍」が起きる
#[test]
fn entering_the_game_drops_the_previous_load_scale() {
    use game_app::content::PlaySource;
    use game_app::play::design::load::LoadCurve;
    for source in [PlaySource::Sandbox, PlaySource::Mission] {
        let mut app = app_with_leftovers();
        app.insert_resource(source);
        app.insert_resource(LoadCurve(sim_core::LoadScale::new(vec![(0, 5.0)]).unwrap()));
        enter_game(&mut app);
        assert_eq!(
            *app.world().resource::<LoadCurve>(),
            LoadCurve::default(),
            "{source:?}: 入り直しても前の倍率が残っている"
        );
    }
}

/// 選んでも書かれない選択を出さない（docs/33 §2.5）——Lambda に SUBNET の欄を出すと、
/// 選んでも効かない。判断は `can_move` の1本（台帳のプロパティの形）で、型名を並べない。
mod which_types_can_choose {
    use game_app::play::{SubnetPicker, subnet_picker};
    use sim_core::catalog::ServiceRef;

    fn pick(service: &str) -> SubnetPicker {
        subnet_picker(Some(&ServiceRef::new(service, "default")))
    }

    /// 単一の `SubnetId` を持てる種類は選ばせる。RDS は `DBSubnetGroupName` で別リソース
    /// 経由に持つので入らない（docs/28 §4.2.1 の表）。
    #[test]
    fn a_single_subnet_type_can_choose() {
        assert_eq!(pick("ec2"), SubnetPicker::Choose);
    }

    /// 配列や別リソース経由で持つ種類は選ばせない——理由を出す。
    #[test]
    fn a_multi_subnet_type_says_why_instead() {
        // RDS も含む（`DBSubnetGroupName` は別リソース経由）
        for service in ["lambda", "alb", "rds"] {
            match pick(service) {
                SubnetPicker::CannotHold(why) => {
                    // 「移せません」ではない——置こうとしているだけ
                    assert!(
                        !why.contains("移せません"),
                        "{service}: 移動の文言が置くときに出ている: {why}"
                    );
                    assert!(
                        why.contains("入り先"),
                        "{service}: 何が選べないのか読めない: {why}"
                    );
                }
                other => panic!("{service} が入り先を選べることになっている: {other:?}"),
            }
        }
    }

    /// VPC に属さない種類（S3・CloudFront）も選ばせない。
    #[test]
    fn a_type_outside_any_vpc_says_why_instead() {
        for service in ["s3", "cloudfront", "sqs"] {
            assert!(
                matches!(pick(service), SubnetPicker::CannotHold(_)),
                "{service} が入り先を選べることになっている"
            );
        }
    }

    /// 何も選んでいないときは出しておく（次に置くもののため）。
    #[test]
    fn nothing_armed_still_shows_the_choice() {
        assert_eq!(subnet_picker(None), SubnetPicker::Choose);
    }
}

// =============================================================================
// UI 一時状態（docs/59 §15.1・docs/62 §4「再入場してもエラー・ダイアログが残る」）
// =============================================================================
//
// 設計状態とは別の処理（`TransientUiReset` / `BoardViewReset`）で、`ProjectCommand::Reset`
// の対象にしない——ダイアログまで Project Model へ入れたら God Object（docs/59 §4.2）。
// 試験を「消える対象」ごとに分ける——`clear` を1つ外す変異で、どれが鳴るかで壊れ方が読める
// （docs/59 §15.5）。

mod transient_ui {
    use super::*;
    use game_app::play::diagnostics::notice::{NoticeStyle, Notices, Topic};

    /// 出したままの報せが、次の Sandbox へ持ち越されない。全 `Topic` に出しておく
    /// ——1つだけ消す実装を通さない。
    #[test]
    fn re_entering_clears_every_notice() {
        let mut app = app_with_leftovers();
        {
            let mut n = app.world_mut().resource_mut::<Notices>();
            for topic in Topic::ALL {
                n.post(topic, NoticeStyle::Failure, "前の盤面のエラー");
            }
        }
        assert!(
            Topic::ALL
                .iter()
                .all(|t| app.world().resource::<Notices>().get(*t).is_some()),
            "前提: 報せが出ている"
        );
        enter_game(&mut app);
        for topic in Topic::ALL {
            assert!(
                app.world().resource::<Notices>().get(topic).is_none(),
                "⚠️ **{topic:?} の報せが残っている**（入った瞬間に前の盤面のエラーが見える）"
            );
        }
    }

    /// 開いたままの確認画面が、次の Sandbox へ持ち越されない（残ると入った瞬間に「戻りますか」が出る）。
    #[test]
    fn re_entering_closes_the_confirmation_dialogs() {
        use game_app::play::ui::windows::confirm::PendingLeave;
        let mut app = app_with_leftovers();
        app.world_mut().resource_mut::<PendingLeave>().0 = true;
        enter_game(&mut app);
        assert!(
            !app.world().resource::<PendingLeave>().0,
            "⚠️ **退出の確認が残っている**"
        );

        // 「続ける」と答えた後のまま残ると、入り直した盤面が置き換わる
        use game_app::play::ui::windows::confirm::{PendingReplace, ReplaceBoard};
        let mut app = app_with_leftovers();
        *app.world_mut().resource_mut::<PendingReplace>() =
            PendingReplace::Confirmed(ReplaceBoard::Load);
        enter_game(&mut app);
        assert_eq!(
            *app.world().resource::<PendingReplace>(),
            PendingReplace::None,
            "盤面を置き換える確認が残っている"
        );
    }

    /// 置くときの窓が、次の Sandbox へ持ち越されない（どれも前の盤面の ID を握っている）。
    #[test]
    fn re_entering_closes_the_placement_dialogs() {
        use game_app::play::placement::name_window::PendingName;
        use game_app::play::placement::place_into_window::PendingSubnetWindow;
        use game_app::play::placement::subnet_move_window::PendingSubnetMove;
        use game_app::play::ui::windows::network_op::PendingNetworkOp;
        let mut app = app_with_leftovers();
        enter_game(&mut app);
        let w = app.world();
        assert!(
            w.resource::<PendingSubnetWindow>().is_closed(),
            "⚠️ **Subnet 選びの窓が残っている**"
        );
        assert!(
            w.resource::<PendingName>().0.is_none(),
            "⚠️ **論理ID を訊く窓が残っている**"
        );
        // 盤面に出ないリソースを消す窓（docs/64 段A）——前の盤面の `LogicalId` を握る
        assert!(
            w.resource::<game_app::play::ui::windows::remove_resource::PendingRemoveResource>()
                .0
                .is_none(),
            "⚠️ **リソースを消す窓が残っている**"
        );
        assert!(
            w.resource::<PendingSubnetMove>().0.is_none(),
            "⚠️ **引っ越しの窓が残っている**"
        );
        assert!(
            w.resource::<PendingNetworkOp>().0.is_none(),
            "⚠️ **ネットワーク操作の窓が残っている**"
        );
    }

    /// 掴みかけ・映し方が、次の Sandbox へ持ち越されない。
    #[test]
    fn re_entering_clears_the_board_view_and_half_finished_gestures() {
        use game_app::play::placement::{DropForecast, Forecast, GhostAim, Verdict};
        use game_app::play::rendering::board_view::BoardView;
        use game_app::play::ui::hud::{DetailScopeUi, PaletteUi};
        let mut app = app_with_leftovers();
        {
            let w = app.world_mut();
            w.resource_mut::<GhostAim>().0 = Some((3, 4));
            w.resource_mut::<DropForecast>().now = Some(Forecast {
                at: Some((1, 1)),
                verdict: Verdict::Refused("置けません".into()),
            });
            w.resource_mut::<PaletteUi>().filter = "lambda".into();
            w.resource_mut::<DetailScopeUi>().0 = true;
            *w.resource_mut::<BoardView>() = BoardView::Region("us-east-1".into());
        }
        enter_game(&mut app);
        let w = app.world();
        assert_eq!(
            w.resource::<GhostAim>().0,
            None,
            "⚠️ **ゴーストの狙い先が残っている**"
        );
        assert!(
            w.resource::<DropForecast>().now.is_none(),
            "⚠️ **断ったマスの札が残っている**"
        );
        assert!(
            w.resource::<PaletteUi>().filter.is_empty(),
            "⚠️ **パレットに打った字が残っている**"
        );
        assert!(
            !w.resource::<DetailScopeUi>().0,
            "⚠️ **詳細の広さが残っている**"
        );
        assert_eq!(
            *w.resource::<BoardView>(),
            BoardView::default(),
            "⚠️ **前の盤面のリージョンを映したまま入場する**"
        );
    }

    /// 入場前に選んだリージョンは消さない——`SandboxSetup` は入る前に決めるもので、
    /// 持ち越しではない（既定へ戻すと選んだリージョンが無視される）。
    #[test]
    fn re_entering_keeps_the_region_chosen_before_entering() {
        let mut app = app_with_leftovers();
        app.init_resource::<game_app::play::SandboxSetup>();
        {
            let mut setup = app
                .world_mut()
                .resource_mut::<game_app::play::SandboxSetup>();
            setup.demand_region = "us-east-1".into();
            setup.place_region = "us-east-1".into();
        }
        enter_game(&mut app);
        let setup = app.world().resource::<game_app::play::SandboxSetup>();
        assert_eq!(
            setup.demand_region, "us-east-1",
            "⚠️ **入場前に選んだリージョンを消している**"
        );
        assert_eq!(setup.place_region, "us-east-1");
    }
}
