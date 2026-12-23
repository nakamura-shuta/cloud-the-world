//! システムの引数が互いに衝突しないこと。
//!
//! 同じリソースを `ResMut` と `Res` の両方で取ると、Bevy は `B0002` として起動時に落とす
//! （`cargo check` は通る）。ここは世界へ組み込むだけ（走らせない）——衝突は
//! `Schedule::initialize` の時点で分かるので、egui も画面も要らない。

use bevy::prelude::*;

#[test]
fn the_hud_parameters_do_not_conflict() {
    // 本命: 引数のどれかが同じリソースを可変と不変で取っていると、起動した瞬間に落ちる
    let mut world = World::new();
    let mut schedule = Schedule::default();
    schedule.add_systems(game_app::play::ui::hud::ui);
    schedule
        .initialize(&mut world)
        .expect("hud::ui の引数が衝突している（B0002）");
}

#[test]
fn the_play_systems_do_not_conflict() {
    // HUD 以外も同じ穴を持ちうる。足したときに気付けるようにしておく
    let mut world = World::new();
    let mut schedule = Schedule::default();
    schedule.add_systems((
        game_app::play::ui::windows::import::run_import,
        game_app::play::ui::windows::import::run_recover,
        game_app::play::ui::windows::export::run_export,
        game_app::play::input::camera_pan::pan_input,
        // 入場の掃除は Coordinator の1本——3処理を束で受けるので、引数の衝突がいちばん起きやすい
        game_app::play::enter_sandbox,
        // 保存・読み込み（`play/ui/windows/save.rs`）
        game_app::play::ui::windows::save::run_save,
        game_app::play::ui::windows::save::run_load,
        game_app::play::ui::windows::save::track_unsaved,
    ));
    // 配置系の系統はここに無い（docs/59 §18.9）——`answer_name_place` / `answer_subnet_window` が
    // `pub(crate)` なので、`play/placement/mod.rs` の `the_placement_systems_do_not_conflict` に置いた。
    // 試験のために可視性を広げない。
    schedule
        .initialize(&mut world)
        .expect("プレイ層のシステムの引数が衝突している（B0002）");
}

/// 本物の `PlayPlugin` を載せた `App` の `Update` を取り出す（走らせない）。
fn play_update_schedule() -> (App, Schedule) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<game_app::GameState>()
        .add_plugins(game_app::play::PlayPlugin);
    let schedule = app
        .world_mut()
        .resource_mut::<Schedules>()
        .remove(Update)
        .expect("PlayPlugin が Update に何も登録していない");
    (app, schedule)
}

/// 登録された順序の制約で、`earlier` から `later` へ辿り着けるか（スケジュールを組む前に読む）。
///
/// 登録した並び順ではなく、依存グラフの辺だけを見る——制約が無い2つは、
/// 組んだ結果どちらが先になっても「辿り着けない」と答える。
/// 集合に付いた制約は、その集合の中のシステムにも効くので、辿った集合は中身へ広げる。
fn is_ordered_before(schedule: &Schedule, earlier: &str, later: &str) -> bool {
    use bevy::ecs::schedule::{NodeId, graph::Direction};
    let g = schedule.graph();
    let (dep, tree) = (g.dependency().graph(), g.hierarchy().graph());
    // `set:名前` は系統ではなく集合（`EguiPostUpdateSet::EndPass` など）を名前で指す
    let type_set = |path: &str| {
        let want = match path.strip_prefix("set:") {
            Some(set) => set.to_string(),
            None => format!("SystemTypeSet:{path}"),
        };
        let hits: Vec<NodeId> = dep
            .nodes()
            .chain(tree.nodes())
            .filter(|n| matches!(n, NodeId::Set(_)) && g.get_node_name(n) == want)
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(
            hits.len(),
            1,
            "{path} の登録が {} 件ある（1件のはず）",
            hits.len()
        );
        hits[0]
    };
    let children = |n: NodeId| tree.neighbors_directed(n, Direction::Outgoing);
    let (from, to) = (type_set(earlier), type_set(later));

    // 出発点: 型の集合・そのシステム・システムを含む集合（どれに付いた制約も効く）
    let mut sources = vec![from];
    sources.extend(children(from));
    let mut up = sources.clone();
    while let Some(n) = up.pop() {
        for parent in tree.neighbors_directed(n, Direction::Incoming) {
            if !sources.contains(&parent) {
                sources.push(parent);
                up.push(parent);
            }
        }
    }
    let targets: Vec<NodeId> = std::iter::once(to).chain(children(to)).collect();

    // 出発点の集合は中身へ広げない——同じ束に居るだけで「辿り着けた」になる
    let mut stack: Vec<NodeId> = sources
        .iter()
        .flat_map(|n| dep.neighbors_directed(*n, Direction::Outgoing))
        .collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(n) = stack.pop() {
        if targets.contains(&n) {
            return true;
        }
        if !seen.insert(n) {
            continue;
        }
        stack.extend(dep.neighbors_directed(n, Direction::Outgoing));
        if matches!(n, NodeId::Set(_)) {
            stack.extend(children(n));
        }
    }
    false
}

/// 建物の絵の位置は、掴みを処理した後に決まる（docs/71 R2-1）。
///
/// 位置を書くのは `refresh_node_appearance` だけで、掴み（`drag_and_select`）は `DragState`
/// を変えるだけ。見た目が先に走ると、離した・掴みを捨てたフレームに古い位置が残る。
///
/// 本物の `PlayPlugin` の登録から読むので、登録の書き方（`.after` / `.before` / 集合）を
/// 変えても、順序が保たれていれば通る。あわせて、プレイ層の `Update` 全体が組めること
/// （順序の輪・引数の衝突 B0002 が無いこと）も確かめる。
#[test]
fn the_building_sprite_is_placed_after_the_grab_is_handled() {
    let (mut app, mut schedule) = play_update_schedule();
    assert!(
        is_ordered_before(
            &schedule,
            "game_app::play::placement::drag_and_select",
            "game_app::play::rendering::buildings::refresh_node_appearance",
        ),
        "⚠️ **建物の絵の位置が、掴みの処理より先に決まりうる**——\
         離したフレームに古い位置が残る（docs/71 R2-1）"
    );
    // 対照: 制約の無い2つは「辿り着けない」と答える（判定が何でも通すわけではない）
    assert!(
        !is_ordered_before(
            &schedule,
            "game_app::play::rendering::buildings::refresh_node_appearance",
            "game_app::play::placement::drag_and_select",
        ),
        "判定が逆向きにも辿り着いた——順序の輪か、判定の誤り"
    );
    schedule
        .initialize(app.world_mut())
        .expect("プレイ層の Update が組めない（順序の輪か、引数の衝突 B0002）");
}

/// 運んでいる建物と、それに付く物は、同じフレームの掴みを映す（docs/72 順1）。
///
/// 掴み → 射影（`project`）→ 描く、の順。どれかが先に走ると、その絵だけ1フレーム遅れて
/// カーソルや建物を追いかける。
#[test]
fn everything_on_a_carried_building_is_drawn_from_this_frames_grab() {
    let (_, schedule) = play_update_schedule();
    let project = "game_app::play::rendering::board_view::project";
    assert!(
        is_ordered_before(
            &schedule,
            "game_app::play::placement::drag_and_select",
            project
        ),
        "掴みより先に射影が走りうる——建物がカーソルに1フレーム遅れる"
    );
    let late: Vec<_> = [
        "game_app::play::rendering::buildings::refresh_node_appearance",
        "game_app::play::rendering::buildings::sync_gate_sprites",
        "game_app::play::rendering::buildings::sync_unconnected_badges",
        "game_app::play::rendering::buildings::sync_permission_badges",
        "game_app::play::rendering::traffic::rebuild_edges",
        "game_app::play::input::wiring::draw_wiring_overlay",
    ]
    .into_iter()
    .filter(|draw| !is_ordered_before(&schedule, project, draw))
    .collect();
    assert!(late.is_empty(), "射影より先に描きうる: {late:?}");
}

/// 名札を掴んだかは `pan_input` が決め、`drag_and_select` が同じフレームに受ける（docs/72 §13.3）。
/// 後に走ると、受ける前に次のフレームが掴みを消し、枠が動かない。
#[test]
fn the_frame_grip_is_decided_before_the_drag_starts() {
    let (_, schedule) = play_update_schedule();
    assert!(is_ordered_before(
        &schedule,
        "game_app::play::input::camera_pan::pan_input",
        "game_app::play::placement::drag_and_select",
    ));
}

/// 予告は、このフレームの狙いから出して、このフレームの枠に描く（docs/72 順2）。
///
/// 先に走ると、1つ前のマスの答え（置ける・断られる）を、いま指しているマスのつもりで見せる。
#[test]
fn the_forecast_reads_this_frames_aim_and_is_drawn_in_the_same_frame() {
    let (_, schedule) = play_update_schedule();
    let forecast = "game_app::play::placement::forecast_drop";
    let early: Vec<_> = [
        "game_app::play::placement::drag_and_select",
        "game_app::play::placement::drop_lost_grab",
        "game_app::play::placement::update_ghost",
        "game_app::play::rendering::board_view::project",
    ]
    .into_iter()
    .filter(|aim| !is_ordered_before(&schedule, aim, forecast))
    .collect();
    assert!(
        early.is_empty(),
        "狙いが決まる前に予告を出しうる: {early:?}"
    );
    assert!(
        is_ordered_before(
            &schedule,
            forecast,
            "game_app::play::rendering::enclosures::draw_enclosures"
        ),
        "予告より先に枠を描きうる"
    );
}

/// 本物の `PlayPlugin` を載せただけの `App`（スケジュールは組まない——登録を見るため）
fn real_play_plugin() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<game_app::GameState>()
        .add_plugins(game_app::play::PlayPlugin);
    app
}

/// `label` のスケジュールに、`path` の系統が何個載っているか（組む前の依存グラフから数える）
fn registered(app: &App, label: bevy::ecs::schedule::InternedScheduleLabel, path: &str) -> usize {
    let schedules = app.world().resource::<Schedules>();
    let schedule = schedules.get(label).expect("スケジュールが在る");
    let g = schedule.graph();
    let want = format!("SystemTypeSet:{path}");
    g.dependency()
        .graph()
        .nodes()
        .chain(g.hierarchy().graph().nodes())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .filter(|n| matches!(n, bevy::ecs::schedule::NodeId::Set(_)) && g.get_node_name(n) == want)
        .count()
}

/// 保存・読み込み・未保存の見張りは、egui のパスが終わった後に回る（docs/71 R3-2 まとまり F1）。
///
/// FILE の窓のボタンは頼みを置くだけで、当てるのはこの3つ。egui のパス（`EndPass`）より後なので、
/// 同じフレームに押した頼みをそのまま扱う。未保存の印は保存・読み込みの後に決める——
/// 先に決めると、押した直後の1フレームだけ古い印が出る。
/// 押した結果がその場に出ることは `hud_file::the_save_result_is_shown_where_you_pressed_save` が見る
#[test]
fn the_save_systems_run_after_the_egui_pass_in_the_real_plugin() {
    let mut app = real_play_plugin();
    let schedule = app
        .world_mut()
        .resource_mut::<Schedules>()
        .remove(PostUpdate)
        .expect("PlayPlugin が PostUpdate に何も登録していない");
    for path in [
        "game_app::play::ui::windows::save::run_save",
        "game_app::play::ui::windows::save::run_load",
        "game_app::play::ui::windows::save::track_unsaved",
    ] {
        assert!(
            is_ordered_before(&schedule, "set:EndPass", path),
            "{path} が egui のパスの後に回らない（押した頼みが次のフレームまで待つ）"
        );
    }
    for path in [
        "game_app::play::ui::windows::save::run_save",
        "game_app::play::ui::windows::save::run_load",
    ] {
        assert!(
            is_ordered_before(
                &schedule,
                path,
                "game_app::play::ui::windows::save::track_unsaved"
            ),
            "未保存の印が {path} より先に決まる（押した直後に古い印が出る）"
        );
    }
}

/// 走行中の見た目を当てる系統と、設計へ抜けるときに戻す系統が、本物の `PlayPlugin` に載っている
/// （docs/50 §4.2 判断4・判断8・docs/71 R3-2 まとまり H）。
///
/// 当てる側は `Update`、戻す側は `OnExit(Phase::Run)`。
/// 中身が純関数から出ることと、戻すと元の姿になることは `rendering::traffic::tests::the_running_look_comes_from_the_pure_functions_and_resets` が見る。
/// 走行中だけに絞る条件は見ない——設計中は `SimRes` が無く、どちらの系統も何もしない
#[test]
fn the_running_look_is_applied_and_reset_by_the_real_plugin() {
    use bevy::ecs::schedule::ScheduleLabel;
    let app = real_play_plugin();
    for path in [
        "game_app::play::rendering::traffic::tint_nodes_by_load",
        "game_app::play::rendering::traffic::light_edges_by_flow",
    ] {
        assert_eq!(
            registered(&app, Update.intern(), path),
            1,
            "{path} が `Update` に1つ載っていない（走行中に見た目が変わらない）"
        );
    }
    for path in [
        "game_app::play::rendering::traffic::reset_visuals",
        "game_app::play::rendering::traffic::reset_edge_visuals",
    ] {
        assert_eq!(
            registered(&app, OnExit(game_app::play::Phase::Run).intern(), path),
            1,
            "{path} が走行を抜けるときに1つ載っていない（前の走行の姿が残る）"
        );
    }
}

/// 確認の窓は、前提が崩れたら自分で閉じる——その見張りがプレイ中の `Update` に1つずつ載っている
/// （docs/28 §4.2.2・docs/71 R3-2 まとまり C）。載っていないと、消えた建物を訊き続ける。
/// 見張りそのものの振る舞いは各モジュールの単体テストが見る。
#[test]
fn every_confirmation_has_its_expiry_watch_registered() {
    let (_app, schedule) = play_update_schedule();
    let g = schedule.graph();
    let names: Vec<String> = g
        .dependency()
        .graph()
        .nodes()
        .chain(g.hierarchy().graph().nodes())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .filter(|n| matches!(n, bevy::ecs::schedule::NodeId::Set(_)))
        .map(|n| g.get_node_name(&n))
        .collect();
    for watch in [
        "game_app::play::ui::windows::confirm::expire",
        "game_app::play::placement::subnet_move_window::expire",
        "game_app::play::ui::windows::network_op::expire",
        "game_app::play::placement::place_into_window::expire",
    ] {
        let want = format!("SystemTypeSet:{watch}");
        assert_eq!(
            names.iter().filter(|n| **n == want).count(),
            1,
            "{watch} がプレイ中の Update に1つ載っていない"
        );
    }
}
