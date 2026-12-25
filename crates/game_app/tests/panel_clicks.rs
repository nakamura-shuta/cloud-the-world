//! パネルを押したクリックが、裏の盤面へ抜けないこと。
//!
//! 本番の1フレームと同じ順に回す——盤面の入力（`Update`）が先、パネル（egui）が後で、
//! 「UI がポインタを取っているか」は前のフレームの答えを読む。パネルだけを回す試験では、
//! 押した瞬間に盤面の側が選択を外し、ボタンごと消えることが見えない。

use super::drop_forecast::{armed, fixture};
use super::frame_census::{Census1, spawn_window};
use super::hud_frame::Hud;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::play::design::city::{CityGraph, cell_to_world};
use game_app::play::input::wiring::SelectedEdge;
use game_app::play::placement::{DragState, GhostAim, SelectedNode};
use sim_core::NodeId;

const SCREEN: Vec2 = Vec2::new(2400.0, 1400.0);

/// 窓と egui の画面の大きさをそろえた、線のある盤面
fn board() -> Census1 {
    let mut hud = Hud::sandbox_sized(SCREEN.x, SCREEN.y);
    spawn_window(hud.world_mut());
    let mut s = Census1::new(hud);
    s.idle();
    s
}

/// 本番の1フレーム。カーソルは窓と egui の両方で同じ所を指す
fn frame(s: &mut Census1, at: Vec2, button: Option<(MouseButton, bool)>) {
    let world = s.hud.world_mut();
    world
        .query::<&mut Window>()
        .single_mut(world)
        .expect("窓が1つ")
        .set_cursor_position(Some(at));
    let mut events = vec![egui::Event::PointerMoved(egui::pos2(at.x, at.y))];
    {
        let mut b = world.resource_mut::<ButtonInput<MouseButton>>();
        b.clear();
        if let Some((which, down)) = button {
            if down {
                b.press(which);
            } else {
                b.release(which);
            }
            events.push(egui::Event::PointerButton {
                pos: egui::pos2(at.x, at.y),
                button: match which {
                    MouseButton::Right => egui::PointerButton::Secondary,
                    _ => egui::PointerButton::Primary,
                },
                pressed: down,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }
    world.run_schedule(Update);
    s.hud.frame(events);
    s.hud
        .world_mut()
        .run_system_once(bevy_egui::input::write_egui_wants_input_system)
        .expect("egui の答えを写せる");
}

/// 乗せる → 押す → 離す
fn click(s: &mut Census1, at: Vec2, which: MouseButton) {
    frame(s, at, None);
    frame(s, at, None);
    frame(s, at, Some((which, true)));
    frame(s, at, Some((which, false)));
    frame(s, at, None);
}

/// 前提: 何も無い盤面の上では、egui はポインタを取っていない。
/// ここが崩れると、下の試験は「盤面の側が一度も動かない」ので全部通ってしまう
#[test]
fn egui_does_not_take_the_pointer_over_the_open_board() {
    let mut s = board();
    let at = SCREEN / 2.0;
    frame(&mut s, at, None);
    frame(&mut s, at, None);
    let wants = s.hud.world().resource::<bevy_egui::input::EguiWantsInput>();
    assert!(
        !wants.wants_any_pointer_input(),
        "盤面の上なのに UI の上と答えた"
    );
    super::frame_census::assert_only_drawing_was_skipped();
}

fn first_edge(s: &Census1) -> (NodeId, NodeId) {
    let city = s.hud.world().resource::<CityGraph>();
    *city.graph.edges().first().expect("前提: 線が在る")
}

/// ちょうど `label` の字の真ん中（画面の座標）
fn center_of(s: &Census1, label: &str) -> Vec2 {
    let found = s.hud.drawn().into_iter().find(|d| d.text == label);
    let c = found
        .unwrap_or_else(|| panic!("「{label}」が無い: {:?}", s.hud.texts()))
        .rect
        .center();
    Vec2::new(c.x, c.y)
}

/// カメラを動かして、マス `cell` を画面の `at` へ持ってくる
fn bring_under(s: &mut Census1, cell: (i32, i32), at: Vec2) {
    let world = s.hud.world_mut();
    let foot = cell_to_world(cell) + Vec2::Y;
    let eye = foot - Vec2::new(at.x - SCREEN.x / 2.0, SCREEN.y / 2.0 - at.y);
    let mut q = world.query_filtered::<(&mut Transform, &mut GlobalTransform), With<Camera2d>>();
    let (mut local, mut global) = q.single_mut(world).expect("カメラが1つ");
    *local = Transform::from_xyz(eye.x, eye.y, 0.0);
    *global = GlobalTransform::from(*local);
}

fn cell_of(s: &Census1, id: NodeId) -> (i32, i32) {
    s.hud.world().resource::<CityGraph>().pos[&id]
}

/// 盤面の左の端に近い空きマス。左パネルの裏へ持ってきても、建物は盤面の見える所に残る
const FREE: (i32, i32) = (2, 15);

fn selected(s: &Census1) -> Option<NodeId> {
    s.hud.world().resource::<SelectedNode>().0
}

/// 右パネルの「線を消す」を押すと、線が消える
#[test]
fn the_cut_button_cuts_the_line_when_the_board_sees_the_same_click() {
    let mut s = board();
    let edge = first_edge(&s);
    s.hud.world_mut().resource_mut::<SelectedEdge>().0 = Some(edge);
    s.idle();
    let at = center_of(&s, "線を消す（Delete）");
    click(&mut s, at, MouseButton::Left);
    let city = s.hud.world().resource::<CityGraph>();
    assert!(
        !city.graph.edges().contains(&edge),
        "「線を消す」を押しても線が残っている"
    );
}

/// 2つの建物。1つ目を選んで右パネルを開き、2つ目をパネルの裏へ置く。返すのは押す所
fn a_building_behind_the_inspector(s: &mut Census1) -> (NodeId, NodeId, Vec2) {
    let ids: Vec<NodeId> = {
        let city = s.hud.world().resource::<CityGraph>();
        city.graph.nodes().iter().map(|n| n.id).collect()
    };
    s.hud.select(Some(ids[0]));
    // 右パネルの下のほうの余白。ボタンの上だと、押した結果とまざる
    let at = Vec2::new(SCREEN.x - 30.0, SCREEN.y - 200.0);
    let cell = cell_of(s, ids[1]);
    bring_under(s, cell, at);
    s.idle();
    (ids[0], ids[1], at)
}

/// パネルの裏に建物があっても、右クリックで取り外さない
#[test]
fn a_right_click_on_a_panel_does_not_remove_the_building_behind_it() {
    let mut s = board();
    let (_, behind, at) = a_building_behind_the_inspector(&mut s);
    click(&mut s, at, MouseButton::Right);
    let city = s.hud.world().resource::<CityGraph>();
    assert!(
        city.graph.node(behind).is_some()
            && !s
                .hud
                .world()
                .resource::<game_app::dialogs::FrontDialog>()
                .any_open(),
        "パネルを右クリックしたら、裏の建物を取り外そうとした"
    );
}

/// パネルの裏に建物があっても、押して選び替えない（設計中）
#[test]
fn a_click_on_a_panel_does_not_select_the_building_behind_it() {
    let mut s = board();
    let (front, _, at) = a_building_behind_the_inspector(&mut s);
    click(&mut s, at, MouseButton::Left);
    assert_eq!(selected(&s), Some(front), "裏の建物を選んだ");
}

/// パネルの裏に建物があっても、押して選び替えない（実行中）
#[test]
fn a_click_on_a_panel_during_a_run_does_not_select_the_building_behind_it() {
    let mut s = board();
    s.hud.click("▶ 実行");
    s.idle();
    let (front, _, at) = a_building_behind_the_inspector(&mut s);
    click(&mut s, at, MouseButton::Left);
    assert_eq!(selected(&s), Some(front), "裏の建物を選んだ");
}

/// 運んでいる建物をパネルの上で離したら、裏の空きマスへ置かずに元へ戻す
#[test]
fn letting_go_over_a_panel_does_not_drop_the_building_behind_it() {
    let mut s = board();
    let id = first_edge(&s).0;
    let home = cell_of(&s, id);
    // 左パネルの上。裏には空きマスが来る
    let panel = Vec2::new(160.0, 700.0);
    bring_under(&mut s, FREE, panel);
    let off = cell_to_world(home) - cell_to_world(FREE);
    let start = Vec2::new(panel.x + off.x, panel.y - off.y);
    frame(&mut s, start, None);
    frame(&mut s, start, Some((MouseButton::Left, true)));
    assert!(
        s.hud.world().resource::<DragState>().0.is_some(),
        "前提: 建物を掴めていない"
    );
    frame(&mut s, start + Vec2::new(40.0, 0.0), None);
    frame(&mut s, panel, None);
    frame(&mut s, panel, Some((MouseButton::Left, false)));
    frame(&mut s, panel, None);
    assert_eq!(cell_of(&s, id), home, "パネルの裏へ置いた");
}

/// 置く建物を選んでいても、パネルの上では配置予告を出さない
#[test]
fn the_ghost_is_not_shown_behind_a_panel() {
    let mut s = armed(&fixture("showcase"), "rds");
    let aim = |s: &Census1| s.hud.world().resource::<GhostAim>().0;
    let open = SCREEN / 2.0;
    bring_under(&mut s, FREE, open);
    frame(&mut s, open, None);
    frame(&mut s, open, None);
    assert_eq!(aim(&s), Some(FREE), "前提: 盤面の上では予告が出る");
    let panel = Vec2::new(160.0, 700.0);
    bring_under(&mut s, FREE, panel);
    frame(&mut s, panel, None);
    frame(&mut s, panel, None);
    assert_eq!(aim(&s), None, "パネルの裏に予告を出した");
}
