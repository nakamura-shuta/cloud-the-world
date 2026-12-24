//! 「この地域を整列」と「整列前に戻す」（docs/72 §11）。
//!
//! 本物の HUD のボタンを押し、本番の `Update` を回して確かめる。並べて変わってよいのは、
//! いま見ている地域の建物の位置と、空の枠の席だけ。

use super::drop_forecast::{armed, board, cell_of, click, fixture, grab, node, release, update};
use super::frame_census::{Census1, point_at};
use bevy::prelude::*;
use game_app::content::CatalogRes;
use game_app::persistence::sandbox::SandboxSaveFile;
use game_app::play::design::city::{CityGraph, GRID_H, GRID_W, cell_to_world};
use game_app::play::design::document::IaCState;
use game_app::play::diagnostics::notice::{Notices, Topic};
use game_app::play::placement::GhostAim;
use game_app::play::project::apply_move;
use game_app::play::rendering::board_view::{BoardProjection, BoardView};
use game_app::play::rendering::enclosures;
use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi};
use game_app::play::{Phase, SandboxSetup};
use game_app::sim_overrides::SimOverrides;
use iac_core::LogicalId;
use sim_core::NodeId;
use std::collections::{BTreeMap, BTreeSet};

const TIDY: &str = "この地域を整列";
const BACK: &str = "整列前に戻す";
const HOME: &str = "ap-northeast-1";
const AWAY: &str = "us-east-1";

type Cell = (i32, i32);
pub(super) type Cells = BTreeMap<NodeId, Cell>;
/// 枠の名前 → 左上と右下
pub(super) type Frames = BTreeMap<String, (Cell, Cell)>;

/// Subnet を持つ見本と、持たない見本
const SAMPLES: [&str; 8] = [
    "showcase",
    "two-vpcs-demo",
    "enclosure-demo",
    "tight-subnets",
    "long-names-demo",
    "rds-into-subnet",
    "eventbridge-demo",
    "sns-demo",
];

/// VPC ごとに Subnet と EC2、外に SQS・S3・Lambda。`empty` は中身の無い Subnet の数（VPC ごと）
fn crowded(
    name: &str,
    vpcs: usize,
    subnets: usize,
    ec2: usize,
    empty: usize,
    loose: usize,
) -> String {
    let mut r = Vec::new();
    for v in 0..vpcs {
        let vpc = format!("{name}V{v}");
        r.push(format!(
            r#""{vpc}":{{"Type":"AWS::EC2::VPC","Properties":{{"CidrBlock":"10.{v}.0.0/16"}}}}"#
        ));
        for n in 0..subnets + empty {
            r.push(format!(
                r#""{vpc}S{n}":{{"Type":"AWS::EC2::Subnet","Properties":{{"VpcId":{{"Ref":"{vpc}"}},"CidrBlock":"10.{v}.{n}.0/24"}}}}"#
            ));
            for e in 0..if n < subnets { ec2 } else { 0 } {
                r.push(format!(
                    r#""{vpc}S{n}E{e}":{{"Type":"AWS::EC2::Instance","Properties":{{"InstanceType":"t3.micro","SubnetId":{{"Ref":"{vpc}S{n}"}}}}}}"#
                ));
            }
        }
    }
    for l in 0..loose {
        r.push(match l % 3 {
            0 => format!(r#""{name}L{l}":{{"Type":"AWS::SQS::Queue","Properties":{{}}}}"#),
            1 => format!(r#""{name}L{l}":{{"Type":"AWS::S3::Bucket","Properties":{{}}}}"#),
            _ => format!(
                r#""{name}L{l}":{{"Type":"AWS::Lambda::Function","Properties":{{"MemorySize":128}}}}"#
            ),
        });
    }
    format!(r#"{{"Resources":{{{}}}}}"#, r.join(","))
}

/// いま見ている地域の建物（`GLOBAL` 帯の建物は除く）
fn here(s: &Census1) -> Vec<NodeId> {
    let w = s.hud.world();
    let (city, proj) = (w.resource::<CityGraph>(), w.resource::<BoardProjection>());
    city.graph
        .nodes()
        .iter()
        .map(|n| n.id)
        .filter(|id| proj.is_shown(*id) && !proj.display.contains_key(id))
        .collect()
}

pub(super) fn cells(s: &Census1) -> Cells {
    let city = s.hud.world().resource::<CityGraph>();
    city.graph
        .nodes()
        .iter()
        .map(|n| (n.id, city.pos[&n.id]))
        .collect()
}

/// 見えている枠の全部
pub(super) fn frames(s: &Census1) -> Frames {
    let w = s.hud.world();
    enclosures::current(w.resource(), w.resource(), w.resource())
        .into_iter()
        .map(|p| (p.id.to_string(), (p.rect.min, p.rect.max)))
        .collect()
}

/// いま見ている地域の建物を、重ならないマスへばらまく
fn mess(s: &mut Census1, seed: u32) {
    let mut state = seed.wrapping_mul(7919);
    let mut next = |n: i32| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((state >> 16) % n as u32) as i32
    };
    let ids = here(s);
    let mut used = BTreeSet::new();
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    for id in ids {
        let cell = loop {
            let c = (next(GRID_W), next(GRID_H));
            if used.insert(c) {
                break c;
            }
        };
        apply_move(&mut city, id, cell);
    }
    update(s);
    s.idle();
}

fn press(s: &mut Census1, label: &str) {
    s.hud.click_exact(label);
    update(s);
    s.idle();
}

fn offers(s: &mut Census1, label: &str) -> bool {
    s.idle();
    s.hud.is_visible(label)
}

pub(super) fn told(s: &Census1) -> Option<String> {
    let notices = s.hud.world().resource::<Notices>();
    notices.get(Topic::Board).map(|n| n.text.clone())
}

pub(super) fn unsaved(s: &Census1) -> bool {
    s.hud.world().resource::<SandboxSaveState>().unsaved
}

/// 位置のほかの設計の全部（正本・配線と建物の中身・変更回数・シム側の上書き）
pub(super) fn design(s: &Census1) -> (String, String, u32, String) {
    let w = s.hud.world();
    let city = w.resource::<CityGraph>();
    (
        format!("{:?}", w.resource::<IaCState>().document),
        format!("{:?}", city.graph),
        city.change_count,
        format!("{:?}", w.resource::<SimOverrides>()),
    )
}

/// 枠どうしの重なりと、属さない枠の中に見える建物の数
fn misread(s: &Census1) -> usize {
    let w = s.hud.world();
    let (city, iac) = (w.resource::<CityGraph>(), w.resource::<IaCState>());
    let props = iac.resources();
    let shown = enclosures::current(city, w.resource(), iac);
    let parent: BTreeMap<LogicalId, LogicalId> = iac_core::enclosure::enclosures_of(props)
        .into_iter()
        .filter_map(|e| Some((e.id, e.parent?)))
        .collect();
    let mut own: BTreeSet<(LogicalId, LogicalId)> = BTreeSet::new();
    for (frame, ids) in iac_core::enclosure::subnet_members(props)
        .into_iter()
        .chain(iac_core::vpc_reach::vpc_members(props))
    {
        for id in ids {
            if let Some(vpc) = parent.get(&frame) {
                own.insert((vpc.clone(), id.clone()));
            }
            own.insert((frame.clone(), id));
        }
    }
    let mut n = 0;
    for (i, a) in shown.iter().enumerate() {
        for b in &shown[i + 1..] {
            let nested = parent.get(&a.id) == Some(&b.id) || parent.get(&b.id) == Some(&a.id);
            let apart = a.rect.max.0 < b.rect.min.0
                || b.rect.max.0 < a.rect.min.0
                || a.rect.max.1 < b.rect.min.1
                || b.rect.max.1 < a.rect.min.1;
            n += usize::from(!nested && !apart);
        }
        for id in here(s) {
            let main = iac.bindings.resources_of(id).first().cloned();
            let mine = main.is_some_and(|m| own.contains(&(a.id.clone(), m)));
            n += usize::from(!mine && a.rect.contains(city.pos[&id]));
        }
    }
    n
}

/// 線の長さの合計（マス）。両端が見ている地域に居る線だけ
fn wire_length(s: &Census1) -> f32 {
    let (at, on) = (cells(s), here(s));
    let city = s.hud.world().resource::<CityGraph>();
    city.graph
        .edges()
        .iter()
        .filter(|(a, b)| on.contains(a) && on.contains(b))
        .map(|(a, b)| {
            let (p, q) = (at[a], at[b]);
            (((p.0 - q.0).pow(2) + (p.1 - q.1).pow(2)) as f32).sqrt()
        })
        .sum()
}

/// いちばん近い2棟の間（隣のマスなら1）
fn closest(s: &Census1) -> i32 {
    let (at, on) = (cells(s), here(s));
    let mut least = i32::MAX;
    for (i, a) in on.iter().enumerate() {
        for b in &on[i + 1..] {
            let (p, q) = (at[a], at[b]);
            least = least.min((p.0 - q.0).abs().max((p.1 - q.1).abs()));
        }
    }
    least
}

fn look_at(s: &mut Census1, region: &str) {
    let w = s.hud.world_mut();
    *w.resource_mut::<BoardView>() = BoardView::Region(region.into());
    w.resource_mut::<SandboxSetup>().place_region = region.into();
    update(s);
    s.idle();
    let now = s.hud.world().resource::<BoardView>();
    assert_eq!(*now, BoardView::Region(region.into()), "前提: 映っている");
}

fn move_to_region(s: &mut Census1, ids: &[NodeId], region: &str) {
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    for id in ids {
        city.graph.set_region(*id, Some(region.into()));
    }
    update(s);
    s.idle();
}

/// 散らかした見本を並べると、枠の食い違いが無くなり、建物は1マスあけて、線は短くなる。
/// 結果は散らかり方によらず、もう一度押しても動かない
#[test]
fn tidying_a_messy_board_settles_on_one_arrangement() {
    for name in SAMPLES {
        let mut first: Option<(Vec<Cell>, Frames)> = None;
        for seed in 1..=3 {
            let mut s = board(&fixture(name));
            mess(&mut s, seed);
            let messy = wire_length(&s);
            press(&mut s, TIDY);
            assert_eq!(misread(&s), 0, "{name}: 枠が食い違う {:?}", frames(&s));
            assert!(closest(&s) >= 2, "{name}: 建物が隣り合っている");
            if messy > 0.0 {
                assert!(wire_length(&s) < messy, "{name}: 線が短くならない");
            }
            let now = (cells(&s).into_values().collect(), frames(&s));
            press(&mut s, TIDY);
            let again = (cells(&s).into_values().collect(), frames(&s));
            assert_eq!(again, now, "{name}: もう一度押したら動いた");
            assert_eq!(
                *first.get_or_insert_with(|| now.clone()),
                now,
                "{name}: 散らかり方で結果が変わる"
            );
        }
    }
}

/// 並べて変わるのは位置だけ。戻すと、建物も空の枠も未保存の印も元どおりになる
#[test]
fn going_back_restores_the_whole_look_once() {
    let dir = std::env::temp_dir().join(format!("arrange-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時置き場を作れる");
    for name in SAMPLES {
        for seed in 1..=3 {
            let mut s = board(&fixture(name));
            mess(&mut s, seed);
            let file = SandboxSaveFile(Some(dir.join(format!("{name}{seed}.json"))));
            s.hud.world_mut().insert_resource(file);
            s.hud
                .world_mut()
                .resource_mut::<SandboxSaveUi>()
                .save_requested = true;
            s.idle();
            assert!(!offers(&mut s, BACK), "並べる前から戻せる");
            assert!(!unsaved(&s), "前提: 保存した");
            let (at, look, facts) = (cells(&s), frames(&s), design(&s));

            press(&mut s, TIDY);
            assert_ne!(cells(&s), at, "前提: {name} は動いた");
            assert_eq!(design(&s), facts, "{name}: 位置のほかも変わった");
            assert!(unsaved(&s), "位置は保存する中身なので、未保存になる");
            // 何も動かない2度目は、戻り先を上書きしない
            press(&mut s, TIDY);
            assert!(offers(&mut s, BACK), "{name}: 戻せない");

            press(&mut s, BACK);
            assert_eq!(cells(&s), at, "{name}: 建物が戻らない");
            assert_eq!(frames(&s), look, "{name}: 空の枠が戻らない");
            assert_eq!(design(&s), facts);
            assert!(!unsaved(&s), "{name}: 保存したときの姿なのに未保存のまま");
            assert!(!offers(&mut s, BACK), "2回戻せる");
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// 並べた後に何か動かしたら、戻せない——動かした位置を古い配置で上書きしない。
/// 運んだ建物のほかは動かない（自動では並べない）
#[test]
fn a_later_move_takes_the_way_back_away() {
    let mut s = board(&fixture("showcase"));
    mess(&mut s, 1);
    press(&mut s, TIDY);
    assert!(offers(&mut s, BACK));
    let (before, id) = (cells(&s), node(&s, "sqs"));
    let to = (0, GRID_H - 1);
    grab(&mut s, id);
    point_at(s.hud.world_mut(), cell_to_world(to));
    update(&mut s);
    release(&mut s);
    assert_eq!(cell_of(&s, id), to, "前提: 運べた");
    assert!(!offers(&mut s, BACK), "動かした後も戻せる");
    let mut want = before;
    want.insert(id, to);
    assert_eq!(cells(&s), want, "運んだ建物のほかも動いた");
}

/// いつまで戻せるかは、並べたときに言う。ボタンの説明は、マウスを重ねるまで読めない
#[test]
fn arranging_says_how_long_it_can_be_undone() {
    let mut s = board(&fixture("showcase"));
    mess(&mut s, 1);
    press(&mut s, TIDY);
    let said = told(&s).expect("並べたのに何も言っていない");
    assert!(
        said.contains("建物を動かす前なら1回戻せます"),
        "いつまで戻せるかが無い: {said}"
    );
}

/// LOAD したら、前の配置へは戻せない——同じ番号の建物が同じ所に居ても、別の盤面である
#[test]
fn a_new_board_forgets_the_way_back() {
    let at = std::env::temp_dir().join(format!("arrange-load-{}.json", std::process::id()));
    let mut s = board(&fixture("enclosure-demo"));
    s.hud
        .world_mut()
        .insert_resource(SandboxSaveFile(Some(at.clone())));
    mess(&mut s, 1);
    press(&mut s, TIDY);
    let tidied = cells(&s);
    let ask = |s: &mut Census1, load: bool| {
        let mut ui = s.hud.world_mut().resource_mut::<SandboxSaveUi>();
        (ui.save_requested, ui.load_requested) = (!load, load);
        s.idle();
        update(s);
    };
    ask(&mut s, false);
    assert!(offers(&mut s, BACK), "前提: 保存しただけなら戻せる");
    ask(&mut s, true);
    assert_eq!(cells(&s), tidied, "前提: 並べた姿を読み込んだ");
    assert!(!offers(&mut s, BACK));
    std::fs::remove_file(&at).ok();
}

/// 動くのは見ている地域だけ。よその地域と `GLOBAL` 帯の建物は、設計の座標も見える所も変わらない
#[test]
fn only_the_region_on_screen_moves() {
    let mut s = board(&fixture("showcase"));
    let global = node(&s, "cloudfront");
    let away: Vec<NodeId> = ["sqs", "s3", "rds"].map(|x| node(&s, x)).to_vec();
    move_to_region(&mut s, &away, AWAY);
    for (region, other) in [(HOME, AWAY), (AWAY, HOME)] {
        look_at(&mut s, other);
        mess(&mut s, 5);
        look_at(&mut s, region);
        mess(&mut s, 6);
        let (at, movable) = (cells(&s), here(&s));
        assert!(movable.len() >= 3 && !movable.contains(&global), "前提");
        let strip = s.hud.world().resource::<BoardProjection>().display.clone();
        assert!(strip.contains_key(&global), "前提: 帯に出ている");

        press(&mut s, TIDY);
        let now = cells(&s);
        assert!(movable.iter().any(|id| now[id] != at[id]), "前提: 動いた");
        for (id, cell) in &now {
            assert!(
                movable.contains(id) || *cell == at[id],
                "{region} を並べたら、映っていない {id:?} が動いた"
            );
        }
        assert_eq!(s.hud.world().resource::<BoardProjection>().display, strip);
        assert_eq!(misread(&s), 0);

        // 戻せるのは、並べた地域を見ている間だけ
        look_at(&mut s, other);
        assert!(!offers(&mut s, BACK), "{other} で {region} の整列を戻せる");
        look_at(&mut s, region);
        press(&mut s, BACK);
        assert_eq!(cells(&s), at);
    }
}

/// 混んだ盤面でも並ぶ。1マスあけて入らなければ詰める
#[test]
fn a_crowded_board_still_gets_tidied() {
    for (label, json, roomy) in [
        ("25棟", crowded("A", 1, 4, 4, 0, 9), true),
        ("25棟・空の Subnet 2つ", crowded("A", 1, 4, 4, 2, 9), true),
        ("30棟", crowded("A", 2, 2, 5, 0, 10), false),
        ("35棟・空の Subnet 2つ", crowded("A", 2, 2, 6, 1, 11), false),
        ("60棟", crowded("A", 2, 3, 7, 0, 18), false),
        ("20棟・空の Subnet 5つ", crowded("A", 1, 3, 4, 5, 8), true),
        ("Subnet なしの80棟", crowded("A", 0, 0, 0, 0, 80), true),
    ] {
        let mut s = board(&json);
        let count = here(&s).len();
        assert_eq!(
            count,
            json.matches("\"Type\"").count()
                - json.matches("::VPC\"").count()
                - json.matches("::Subnet\"").count(),
            "前提: {label} を取り込めた"
        );
        // 線: EC2 → 外の建物
        let ids = here(&s);
        let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
        for k in 0..count / 2 {
            city.graph.connect(ids[k], ids[count - 1 - k / 2]);
        }
        mess(&mut s, 3);
        press(&mut s, TIDY);
        let at: BTreeSet<Cell> = here(&s).iter().map(|id| cell_of(&s, *id)).collect();
        assert_eq!(at.len(), count, "{label}: 同じマスに2棟いる");
        assert!(
            at.iter()
                .all(|c| (0..GRID_W).contains(&c.0) && (0..GRID_H).contains(&c.1)),
            "{label}: 盤面の外"
        );
        assert_eq!(misread(&s), 0, "{label}: 枠が食い違う（{:?}）", told(&s));
        assert_eq!(closest(&s) >= 2, roomy, "{label}: 間隔");
    }
}

/// 入りきらない盤面では、何も動かさず、理由を出す。前の「戻す」も消さない
#[test]
fn a_board_that_cannot_be_tidied_is_left_alone() {
    let mut s = board(&crowded("A", 2, 3, 7, 0, 18));
    let first = here(&s);
    move_to_region(&mut s, &first, AWAY);
    s.hud
        .world_mut()
        .resource_mut::<game_app::play::ui::windows::import::ImportPathInput>()
        .merge = true;
    s.hud.import("more", &crowded("B", 2, 3, 7, 0, 18));
    update(&mut s);
    look_at(&mut s, AWAY);
    let more: Vec<NodeId> = cells(&s)
        .into_keys()
        .filter(|id| !first.contains(id))
        .collect();
    assert_eq!(
        (first.len(), more.len()),
        (60, 60),
        "前提: 2つとも取り込めた"
    );
    move_to_region(&mut s, &more, AWAY);
    mess(&mut s, 2);
    let (at, look, facts) = (cells(&s), frames(&s), design(&s));
    press(&mut s, TIDY);
    assert_eq!(cells(&s), at, "断ったのに動いた");
    assert_eq!(frames(&s), look, "断ったのに枠が動いた");
    assert_eq!(design(&s), facts);
    assert!(!offers(&mut s, BACK));
    let why = told(&s).expect("理由が出ていない");
    assert!(why.contains("並べられません"), "{why}");
}

/// 出すのは、設計中に地域を映していて、並べる建物があるときだけ
#[test]
fn the_button_is_offered_only_while_designing_a_region() {
    let mut s = board(&fixture("showcase"));
    assert!(offers(&mut s, TIDY));
    let away = [node(&s, "sqs")];
    move_to_region(&mut s, &away, AWAY);
    *s.hud.world_mut().resource_mut::<BoardView>() = BoardView::Overview;
    update(&mut s);
    assert!(!offers(&mut s, TIDY), "概要に出ている");
    look_at(&mut s, HOME);
    assert!(offers(&mut s, TIDY));
    s.hud.click("▶ 実行");
    update(&mut s);
    assert_eq!(*s.hud.world().resource::<State<Phase>>().get(), Phase::Run);
    assert!(!offers(&mut s, TIDY), "実行中に出ている");

    let mut empty = board(r#"{"Resources": {}}"#);
    for id in here(&empty) {
        empty
            .hud
            .world_mut()
            .resource_mut::<CityGraph>()
            .remove_node(id);
    }
    update(&mut empty);
    assert!(!offers(&mut empty, TIDY), "建物が無いのに出ている");
}

/// 並べても、シミュレーションの結果は変わらない
#[test]
fn tidying_does_not_change_the_simulation() {
    let run = |tidy: bool| {
        let mut s = board(&fixture("showcase"));
        mess(&mut s, 4);
        if tidy {
            press(&mut s, TIDY);
        }
        let w = s.hud.world();
        let (city, catalog) = (w.resource::<CityGraph>(), &w.resource::<CatalogRes>().0);
        let mission = &w.resource::<game_app::content::MissionRes>().0;
        let mut sim =
            sim_core::Simulation::new(mission.clone(), catalog.clone(), city.graph.clone());
        (0..200)
            .map(|_| format!("{:?}", sim.tick()))
            .collect::<Vec<_>>()
    };
    assert_eq!(run(true), run(false));
}

/// 枠の重なりを消しきれない盤面: いまより増えるなら何も動かさず、増えないなら並べて、
/// 残ったことを言う
#[test]
fn overlaps_never_grow_and_leftovers_are_admitted() {
    let mut s = board(&crowded("A", 3, 1, 1, 3, 9));
    mess(&mut s, 1);
    press(&mut s, TIDY);
    assert_eq!(misread(&s), 0, "前提: 線が無ければ、重ならずに並ぶ");

    // 線を足すと、同じ並べ方では重なりが残る
    let ids = here(&s);
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    for i in 0..ids.len() {
        city.graph.connect(ids[i], ids[(i * 6 + 1) % ids.len()]);
    }
    update(&mut s);
    let (at, look) = (cells(&s), frames(&s));
    press(&mut s, TIDY);
    let why = told(&s).expect("理由が出ていない");
    assert!(why.contains("並べられません"), "{why}");
    assert_eq!((cells(&s), frames(&s)), (at, look), "断ったのに動いた");
    assert!(offers(&mut s, BACK), "断ったのに、前の戻り先が消えた");

    mess(&mut s, 1);
    let was = misread(&s);
    press(&mut s, TIDY);
    let (now, said) = (misread(&s), told(&s).expect("報せが出ていない"));
    assert!(0 < now && now < was, "前提: 減ったが残った {was} → {now}");
    assert!(said.contains("残っています"), "残ったのに言わない: {said}");
    let once = (cells(&s), frames(&s));
    press(&mut s, TIDY);
    assert_eq!((cells(&s), frames(&s)), once, "もう一度押したら動いた");
}

/// 窓が出ている間は出さない。名前を決める窓は後ろを押せるので、選んであるマスを
/// 整列で埋めてしまう
#[test]
fn the_button_steps_aside_while_a_name_is_asked() {
    let mut s = armed(&fixture("two-vpcs-demo"), "ec2");
    assert!(offers(&mut s, TIDY), "前提");
    // パネルの下のマスは押せないので、置く予告が出るマスを探す
    let open = (0..GRID_W * GRID_H)
        .map(|k| (k % GRID_W, k / GRID_W))
        .find(|c| {
            point_at(s.hud.world_mut(), cell_to_world(*c));
            update(&mut s);
            s.hud.world().resource::<GhostAim>().0 == Some(*c)
        })
        .expect("置けるマスがある");
    click(&mut s, open);
    let asking = s
        .hud
        .world()
        .resource::<game_app::dialogs::FrontDialog>()
        .is_open(game_app::dialogs::FrontWindow::NameForPlacement);
    assert!(asking, "前提: 名前を訊いている（{:?}）", told(&s));
    assert!(!offers(&mut s, TIDY));
}

/// ボタンが全部出ていても、起動したときの窓の幅に収まる
#[test]
fn the_top_bar_still_fits_the_window() {
    let mut s = Census1::new(super::hud_frame::Hud::sandbox_sized(1280.0, 720.0));
    s.hud.import("showcase", &fixture("showcase"));
    update(&mut s);
    let away = [node(&s, "sqs")];
    move_to_region(&mut s, &away, AWAY);
    look_at(&mut s, HOME);
    mess(&mut s, 1);
    press(&mut s, TIDY);
    for label in [TIDY, BACK, "◀ 全体", "⚙"] {
        let at = s.hud.must_show(label).rect;
        assert!(at.right() <= 1280.0 && at.top() < 40.0, "{label}: {at:?}");
    }
    let (tidy, back) = (s.hud.must_show(TIDY).rect, s.hud.must_show(BACK).rect);
    let all = s.hud.must_show("◀ 全体").rect;
    assert!(tidy.right() < back.left() && back.right() < all.left());
}

/// 乱数で作った盤面を並べて、結果と所要時間を数える（docs/72 §11.4 の表はこの出力）。
///
/// 時間は、押してから次のフレームが落ち着くまで。1面ずつ測る——同時に回すと互いに遅くなる
#[test]
#[ignore = "測定（docs/72 §11.4）。--ignored で回す"]
fn tidy_census() {
    #[derive(Default)]
    struct Row {
        /// 食い違いなし・残った・断った
        ended: [usize; 3],
        ms: Vec<f64>,
    }
    let mut rows: BTreeMap<&str, Row> = BTreeMap::new();
    let (mut skipped, mut moved_again) = (0, 0);
    let mut slowest = (0.0, String::new());
    for k in 0..240u32 {
        let mut state = (k + 1).wrapping_mul(2_654_435_761);
        let mut pick = |lo: usize, hi: usize| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            lo + (state as usize) % (hi - lo + 1)
        };
        let (vpcs, subnets, ec2) = (pick(0, 3), pick(1, 4), pick(1, 8));
        let (empty, loose) = (pick(0, 4), pick(0, 30));
        let mut s = board(&crowded("A", vpcs, subnets, ec2, empty, loose));
        let ids = here(&s);
        // 盤面に入らない構成は取り込みで断られる。5棟に満たないものは並べるまでもない
        if ids.len() < 5 || ids.len() != vpcs * subnets * ec2 + loose {
            skipped += 1;
            continue;
        }
        for _ in 0..ids.len() {
            let (a, b) = (ids[pick(0, ids.len() - 1)], ids[pick(0, ids.len() - 1)]);
            let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
            city.graph.connect(a, b);
        }
        mess(&mut s, k + 1);

        let from = std::time::Instant::now();
        s.hud.click_exact(TIDY);
        update(&mut s);
        let ms = from.elapsed().as_secs_f64() * 1000.0;
        s.idle();
        let refused = told(&s).is_some_and(|t| t.contains("並べられません"));
        let ended = if refused {
            2
        } else {
            usize::from(misread(&s) > 0)
        };
        let once = (cells(&s), frames(&s));
        press(&mut s, TIDY);
        moved_again += usize::from((cells(&s), frames(&s)) != once);

        let what = format!(
            "{}棟・VPC {vpcs}・Subnet {}・空 {}",
            ids.len(),
            vpcs * subnets,
            vpcs * empty
        );
        if ms > slowest.0 {
            slowest = (ms, what);
        }
        for row in [
            match vpcs * empty {
                0..=4 => "空の Subnet 4つ以下",
                _ => "空の Subnet 5つ以上",
            },
            "合計",
        ] {
            let row = rows.entry(row).or_default();
            row.ended[ended] += 1;
            row.ms.push(ms);
        }
    }
    println!("| 盤面 | 面数 | 食い違いなし | 残った | 断った | 中央値 ms | 95% ms | 最大 ms |");
    for (name, mut row) in rows {
        row.ms.sort_by(f64::total_cmp);
        let n = row.ms.len();
        let [clean, left, refused] = row.ended;
        println!(
            "| {name} | {n} | {clean} | {left} | {refused} | {:.1} | {:.1} | {:.1} |",
            row.ms[n / 2],
            row.ms[n * 95 / 100],
            row.ms[n - 1]
        );
    }
    println!("対象外 {skipped} 面・2度目に動いた {moved_again} 面・最も長い {slowest:?}");
}
