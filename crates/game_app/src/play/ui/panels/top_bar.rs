//! 上部バー（フェーズ・時刻・実行操作・いまの地域・歯車。docs/42 段2）。
//!
//! 描いている最中にフェーズを進めたり画面を切り替えたりしない——同じフレームの他のパネルが
//! 進んだ後の前提で描かれる。押されたことは [`TopBar`] で返し、当てるのは組み立て役（`hud::ui`）。
//! 例外は「見る地域」と「次に置く地域」の対だけ——`board_view::synced` の1か所で対にして決める
//! 契約（docs/28 §1.7a）で、返り値で分けると呼び側で片方だけ当てる道ができる。
//!
//! 区画ごとに幅を固定する——egui は矩形と順番でウィジェットを見分けるので、文言や桁数で幅が
//! 変わると隣がずれて別のウィジェットの矩形を踏む。

use bevy_egui::egui;
use bevy_egui::egui::{Ui, UiBuilder};
use sim_core::{Catalog, TickReport};
use std::collections::BTreeSet;

use crate::play::design::city::CityGraph;
use crate::play::input::controls::{Command, Controls};
use crate::play::placement::arrange::Arrange;
use crate::play::rendering::board_view::BoardView;
use crate::play::simulation::run::SimRes;
use crate::play::ui::panels::region_view::{REGION_PICK_WIDTH, region_label};
use crate::screens::settings::gear_clicked;

/// 上部バーの各区画の幅。いちばん長い文言が入る幅を取る（入らないと溢れて隣を押す）。
/// 長さの上限は `controls::MAX_PRIMARY_LABEL_CHARS` がテストで固定している。
const PRIMARY_WIDTH: f32 = 120.0;
const SPEED_WIDTH: f32 = 88.0;
const CLOCK_WIDTH: f32 = 56.0;
const ABORT_WIDTH: f32 = 130.0;
const ARRANGE_WIDTH: f32 = 232.0;

/// 幅を先に取ってから中身を描く。空でも同じ幅を占める——出たり消えたりする区画
/// （速度・時刻・中断）で隣がずれない。
///
/// `allocate_ui_with_layout` では駄目——「最大でこの大きさ」を渡すだけで、カーソルは中身の
/// 大きさしか進まず、中身が空だと幅0になる（同じ矩形に別のウィジェットが来て egui が ID の警告を出す）。
pub fn fixed_width(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let height = ui.spacing().interact_size.y;
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut child);
}

/// 上部バーが押されて決まったこと。ここで当てない——`hud::ui` が描き終えてから当てる。
pub(crate) struct TopBar {
    /// 実行操作（▶ / ⏸ / 速度 / 中断）
    pub(crate) command: Option<Command>,
    /// ミッション選択（またはタイトル）へ出る（行き先と可否は `content` が持つ）
    pub(crate) go_missions: bool,
    /// 概要（リージョンを並べる層）へ出る
    pub(crate) go_overview: bool,
    /// 見る地域を切り替えた（建物は動かないことを報せに出す）
    pub(crate) switched_region: bool,
    /// 整列の操作（docs/72 §11）
    pub(crate) arrange: Option<Arrange>,
    /// 設定の窓を開く（前面の窓は `FrontDialog` が1つで持つ）
    pub(crate) open_settings: bool,
    /// バーが覆った矩形（盤面の当たり判定から除くために呼び側が記録する）
    pub(crate) rect: egui::Rect,
}

/// いまの1秒あたりの量を1行で（docs/25 §5）。
///
/// - 同じ単位のものだけを ／ で並べ、件数の「処理待ち」は離す。
/// - `admitted` は出さない（全体の系列としては実装に無く、引き算で捏造すると、どこで失われたのかが
///   読めなくなる）。要求は注入の定義から来た値で、盤面の遍歴の合計ではない。
/// - 起きていないことは書かない——常に「門で停止 0」が出ると、本当に出たときに気付けない。
fn flow_line(r: &TickReport) -> String {
    // 引き算の残りは負の 0 や、丸めると 0 になる負の数になる——「-0」と出さない
    let n = |v: f64| crate::play::simulation::observed::count(v);
    let some = |v: f64| v >= 0.5;
    let mut s = format!("毎秒  要求 {}", n(r.requested_rps));
    if some(r.injected_rps) {
        s.push_str(&format!("（うち入口 {}）", n(r.injected_rps)));
    }
    s.push_str(&format!(
        " ／ 処理 {} ／ あふれ {}",
        n(r.served_rps),
        n(r.dropped_rps)
    ));
    if some(r.blocked_rps) {
        s.push_str(&format!(" ／ 門で停止 {}", n(r.blocked_rps)));
    }
    if some(r.throttled_rps) {
        s.push_str(&format!(" ／ 上限で拒否 {}", n(r.throttled_rps)));
    }
    if some(r.backlog_total) {
        s.push_str(&format!(" 　 処理待ち {}件", n(r.backlog_total)));
    }
    s
}

/// 上部バーを描く。
#[allow(clippy::too_many_arguments)] // 画面の状態を数え上げているだけで、束ねると何を触るか読めなくなる
pub(crate) fn top_bar(
    root: &mut Ui,
    bar: &Controls,
    sim: Option<&SimRes>,
    city: &CityGraph,
    catalog: &Catalog,
    regions_now: &BTreeSet<String>,
    is_sandbox: bool,
    view: &mut BoardView,
    place_region: &mut String,
    // 整列を出すか（`None` は出さない）。`Some(true)` は「戻す」も出す
    arrange: Option<bool>,
) -> TopBar {
    let mut out = TopBar {
        command: None,
        go_missions: false,
        go_overview: false,
        switched_region: false,
        arrange: None,
        open_settings: false,
        rect: egui::Rect::NOTHING,
    };
    let top = egui::Panel::top("status").show(root, |ui| {
        // 領域ごとに固定する（モジュールの説明を参照）:
        // ① 区画ごとに `push_id` で名前を付ける（順番に頼らない）
        // ② 文言が変わる区画は幅を先に取る（主操作・時刻）
        // ③ 速度は値ではなく意味の名前（`x5` が `x10` になっても同じ ID）
        ui.horizontal(|ui| {
            ui.push_id("bar_missions", |ui| {
                // ミッションの切替は選択画面が担当する。可否は `content::enter_missions` が持つ
                // （ここで直に遷移させると、タイトルのボタンを無効にしてもこの経路から素通りできる）。
                // サンドボックスはタイトルへ返す。行き先の判断は `content::leave_play` の1本で、ここは字だけ
                let label = if is_sandbox || !crate::content::missions_available() {
                    "◀ タイトル"
                } else {
                    "◀ ミッション"
                };
                if ui.button(label).clicked() {
                    out.go_missions = true;
                }
            });
            ui.push_id("bar_primary", |ui| {
                // 幅を固定——`▶ 実行` と `⏸ 一時停止` で幅が変わると隣がずれる
                fixed_width(ui, PRIMARY_WIDTH, |ui| {
                    // `None` は概要（`Controls::without_commands`）——出さない
                    if let Some(primary) = bar.primary
                        && ui.button(primary.label).clicked()
                    {
                        out.command = Some(primary.command);
                    }
                });
            });
            ui.push_id("bar_speed", |ui| {
                fixed_width(ui, SPEED_WIDTH, |ui| {
                    if let Some(speed) = bar.speed {
                        // 意味の名前（`x5` が `x10` になっても同じ ID）
                        for (name, fast) in [("normal", false), ("fast", true)] {
                            let label = format!(
                                "x{}",
                                crate::play::simulation::run::speed_multiplier(fast)
                            );
                            // キー（`TAB`）をホバーで言う（docs/50 §4.4 C-15）
                            let hit = ui
                                .push_id(name, |ui| ui.selectable_label(speed.fast == fast, label))
                                .inner
                                .on_hover_text("TAB でも切り替えられます");
                            if hit.clicked() {
                                out.command =
                                    Some(crate::play::input::controls::Command::SetFast(fast));
                            }
                        }
                    }
                });
            });
            ui.push_id("bar_clock", |ui| {
                // 桁が変わっても幅を変えない（`09:05` と `23:30`）
                fixed_width(ui, CLOCK_WIDTH, |ui| {
                    if let Some(clock) = bar.clock {
                        ui.label(format!("{clock}"));
                    }
                });
            });
            ui.push_id("bar_abort", |ui| {
                fixed_width(ui, ABORT_WIDTH, |ui| {
                    // キー（`ESC`）をホバーで言う（docs/50 §4.4 C-15）
                    if bar.abort
                        && ui
                            .button("実行を終えて設計へ")
                            .on_hover_text("ESC でも戻れます。この回の計算は途中で終わります")
                            .clicked()
                    {
                        out.command = Some(crate::play::input::controls::Command::BackToDesign);
                    }
                });
            });
            // --- いまの地域（docs/28 §1.2a）---
            //
            // セレクトボックス1つ（「追加」と「移動」を分けると分かりにくい）。選んでも建物は移らない
            // ——タブと同じ「いまどこに居るか」の操作。建物の数を添える——「消えたのではなく、
            // 別の地域に在る」を一目で言う唯一の手段
            if is_sandbox
                && let crate::play::rendering::board_view::BoardView::Region(here) = &*view
            {
                let count_in = |r: &str| {
                    city.graph
                        .nodes()
                        .iter()
                        .filter(|n| city.effective_region(catalog, n.id) == Some(r))
                        .count()
                };
                let mut picked = here.clone();
                ui.push_id("bar_region", |ui| {
                    ui.label("表示・配置先");
                    egui::ComboBox::from_id_salt("current_region")
                        .selected_text(region_label(catalog, here))
                        .width(REGION_PICK_WIDTH)
                        .show_ui(ui, |ui| {
                            for r in &catalog.regions {
                                let n = count_in(&r.id);
                                // 建物がある地域はそう見せる（空欄との差が「ここには何も無い」を言う）
                                let label = if n > 0 {
                                    format!("{}  ・建物 {n}", region_label(catalog, &r.id))
                                } else {
                                    region_label(catalog, &r.id)
                                };
                                ui.selectable_value(&mut picked, r.id.clone(), label);
                            }
                        })
                        .response
                        .on_hover_text(
                            "見る地域と、次に建物を置く地域を切り替えます\n\
                             ※ 既存の建物は移動しません\n\
                             ※ VPC と Subnet は全体で1組です（建物を置いた地域に属します）",
                        );
                });
                if picked != *here {
                    // 判断は `synced` の1か所（docs/28 §1.7a）——別々に書くと見ている地域と次に置く地域がずれる
                    let (next_view, next_place) =
                        crate::play::rendering::board_view::synced(view, &picked, true);
                    *view = next_view;
                    *place_region = next_place;
                    out.switched_region = true;
                }
            }
            ui.push_id("bar_arrange", |ui| {
                fixed_width(ui, ARRANGE_WIDTH, |ui| {
                    let Some(can_restore) = arrange else { return };
                    let tidy = ui.button("この地域を整列").on_hover_text(
                        "いま見ている地域の建物を、つながりの近い順に並べ直します\n\
                         ※ 接続・所属・変更回数は変わりません",
                    );
                    if tidy.clicked() {
                        out.arrange = Some(Arrange::Tidy);
                    }
                    if can_restore
                        && ui
                            .button("整列前に戻す")
                            .on_hover_text("建物を動かす前なら1回戻せます")
                            .clicked()
                    {
                        out.arrange = Some(Arrange::Restore);
                    }
                });
            });
            // 概要へ戻る入口（docs/28 §1.1）。`Esc` に割り当てない（実行中断と競合する）。
            // 1リージョンなら出さない（docs/28 §1.2.1）——押せないボタンを置かない
            ui.push_id("bar_overview", |ui| {
                if crate::play::rendering::board_view::can_open_overview(regions_now)
                    && !matches!(
                        *view,
                        crate::play::rendering::board_view::BoardView::Overview
                    )
                    && ui
                        .button("◀ 全体")
                        .on_hover_text("リージョンを並べて見る")
                        .clicked()
                {
                    out.go_overview = true;
                }
            });
            // FILE が左・歯車が右（docs/26 決定6）——操作対象のデータを先、環境設定を端に置く
            ui.push_id("bar_gear", |ui| {
                if gear_clicked(ui) {
                    out.open_settings = true;
                }
            });
        });
        // 状態と「いつ効くか」を言葉で。上部バーは短く保つので2行目に置く
        ui.horizontal(|ui| {
            ui.weak(bar.hint.text());
            if let Some(s) = sim
                && let Some(r) = &s.last
            {
                ui.weak(flow_line(r)).on_hover_text(
                    "要求 = 届いた量（うち入口 = 盤面の入口から入れたぶん）\n\
                     処理 = 応答を返せた量／あふれ = 処理しきれず失った量\n\
                     門で停止 = 閉じた門で止まった量／上限で拒否 = 同時実行数の上限で断られた量\n\
                     処理待ち = キューに残っている件数（毎秒の量ではありません）\n\
                     略号: req / +in / served / drop / blk / thr / q",
                );
            }
            // 実物では作れない構成では走らせない（docs/19 §2）ので、止まっている理由を出す。
            // 2行目の中に入れる——行を増やすとバーの高さが変わり、下のパネルの矩形が動く
            if let Some(s) = sim {
                for problem in &s.config_problems {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 90, 90),
                        format!("構成エラー: {problem}（予約を減らすか枠を見直す）"),
                    );
                }
            }
        });
    });
    out.rect = top.response.rect;
    out
}

#[cfg(test)]
mod tests {
    //! 上の帯は押されたことを返すだけ（docs/71 R3-2 まとまり F2）——
    //! 層の切り替え・窓の開閉・画面の切り替えは組み立て役（`hud::ui`）が当てる。
    //! 上の帯の中で当てると、同じフレームの HUD の後段と当てる順が決まらない。
    //! 例外は地域の対（`synced`）だけで、それは `hud_top_bar` の結合試験が見る。
    use super::*;
    use crate::play::Phase;
    use crate::play::input::controls::controls;
    use crate::play::rendering::board_view::BoardView;

    /// 本物の `top_bar` を egui の数フレームで描き、`label` の字を押す。
    /// 押したフレームの戻り値と、押した後の見ている地域を返す
    fn press(label: &str) -> (TopBar, BoardView) {
        let ctx = egui::Context::default();
        let catalog = Catalog::slice_default();
        let city = CityGraph::default();
        let regions: BTreeSet<String> = ["ap-northeast-1", "us-east-1"]
            .into_iter()
            .map(String::from)
            .collect();
        let bar = controls(Phase::Design, None, 0);
        let mut view = BoardView::Region("ap-northeast-1".into());
        let mut place = "ap-northeast-1".to_string();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
        let draw = |events: Vec<egui::Event>, view: &mut BoardView, place: &mut String| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = None;
            let mut full = ctx.run_ui(input, |ctx| {
                let mut root = Ui::new(
                    ctx.clone(),
                    "viewport".into(),
                    UiBuilder::new()
                        .layer_id(egui::LayerId::background())
                        .max_rect(ctx.viewport_rect()),
                );
                out = Some(top_bar(
                    &mut root, &bar, None, &city, &catalog, &regions, true, view, place, None,
                ));
            });
            full.textures_delta.clear();
            (out.expect("描いた"), full)
        };
        let (_, full) = draw(Vec::new(), &mut view, &mut place);
        let at = full
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.job.text == label => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("「{label}」が上の帯に描かれていない"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            vec![egui::Event::PointerMoved(at), button(true)],
            &mut view,
            &mut place,
        );
        let (out, _) = draw(vec![button(false)], &mut view, &mut place);
        (out, view)
    }

    #[test]
    fn pressing_overview_only_asks_for_it() {
        let (out, view) = press("◀ 全体");
        assert!(out.go_overview, "「◀ 全体」を押したのに概要を頼んでいない");
        assert_eq!(
            view,
            BoardView::Region("ap-northeast-1".into()),
            "上の帯が自分で概要へ切り替えた（当てるのは組み立て役）"
        );
    }

    #[test]
    fn pressing_the_gear_or_the_way_back_only_asks_for_it() {
        let (out, view) = press("⚙");
        assert!(out.open_settings, "⚙ を押したのに設定を頼んでいない");
        assert!(!out.go_overview && !out.go_missions && out.command.is_none());
        assert_eq!(view, BoardView::Region("ap-northeast-1".into()));
        let (out, _) = press("◀ タイトル");
        assert!(
            out.go_missions,
            "「◀ タイトル」を押したのに戻ることを頼んでいない"
        );
    }

    #[test]
    fn pressing_run_only_returns_the_command() {
        let (out, _) = press("▶ 実行");
        assert_eq!(
            out.command,
            Some(crate::play::input::controls::Command::Start),
            "「▶ 実行」が実行の命令を返していない"
        );
    }
}
