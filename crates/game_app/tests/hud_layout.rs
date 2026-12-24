//! HUD の配置と描く順（docs/71 R3-2 まとまり E）。
//!
//! 本物の `hud::ui` を窓なしで描き（[`super::hud_frame::Hud`]）、描かれた字の場所・
//! 切り抜き・パネルの地・記録した領域を見る。ソースの字面は読まない。

use super::hud_frame::Hud;
use bevy_egui::egui;
use game_app::dialogs::{FrontDialog, FrontWindow};
use game_app::play::ui::windows::import::DropAccepting;

/// 上の帯の地（画面の上端に付き、横幅いっぱいのもの）
fn top_bar(hud: &Hud) -> egui::Rect {
    hud.panel_fills()
        .into_iter()
        .find(|r| r.min.y <= hud.screen.min.y + 1.0)
        .unwrap_or_else(|| panic!("上の帯の地が無い: {:?}", hud.panel_fills()))
}

fn accepting(hud: &Hud) -> bool {
    hud.world().resource::<DropAccepting>().0
}

/// egui が ID の衝突を見つけると、画面に赤い字で書く
fn no_id_clash(hud: &Hud, scene: &str) {
    let clash: Vec<String> = hud
        .texts()
        .into_iter()
        .filter(|t| t.contains("use of") && t.contains(" ID "))
        .collect();
    assert!(
        clash.is_empty(),
        "{scene}: egui が ID の衝突を報せている: {clash:?}"
    );
}

// =============================================================================
// 取り込みの受け皿（ui.rs `the_drop_flag_is_cleared_before_the_section_is_drawn` の置き換え）
// =============================================================================

/// ファイルを落として取り込めるのは、取り込みの節が描かれているフレームだけ（docs/26 §6.1）。
///
/// 節が描かれないフレーム（FILE を開いていない・節を畳んだ・設定の窓へ差し替えた・FILE を閉じた）で
/// 受け皿が立ったままだと、見えない所でファイルを取り込む。
#[test]
fn the_drop_zone_accepts_only_while_the_import_section_is_drawn() {
    const ZONE: &str = "CloudFormation のテンプレート（JSON）を落";
    let mut hud = Hud::sandbox();
    assert!(!accepting(&hud), "FILE を開く前から受け入れている");

    hud.open(FrontWindow::File);
    assert!(hud.is_visible(ZONE), "前提: 落とし先が見えている");
    assert!(accepting(&hud), "落とし先が見えているのに受け入れていない");

    // 節を畳む（見出しの左の三角）
    let head = hud.must_show("設計図を取り込む").rect;
    let arrow = egui::pos2(head.min.x - 7.0, head.center().y);
    hud.click_at(arrow);
    assert!(
        hud.find(ZONE).is_none(),
        "前提: 節を畳めた: {:?}",
        hud.texts()
    );
    assert!(!accepting(&hud), "節を畳んだのに受け入れている");

    hud.click_at(arrow);
    assert!(accepting(&hud), "前提: 開き直すと受け入れる");
    hud.open(FrontWindow::Settings);
    assert!(!accepting(&hud), "設定の窓へ差し替えたのに受け入れている");

    hud.open(FrontWindow::File);
    assert!(accepting(&hud), "前提: FILE へ戻ると受け入れる");
    hud.world_mut().resource_mut::<FrontDialog>().close();
    hud.settle();
    assert!(!accepting(&hud), "FILE を閉じたのに受け入れている");
}

// =============================================================================
// 上の帯（`the_region_badge_is_placed_after_the_top_bar_is_taken`・
// `the_top_bar_is_drawn_before_every_side_panel` の置き換え）
// =============================================================================

/// 盤面のバッジは上の帯の下に置く（docs/28 §1.5）——帯より先に置くと帯に重なる
#[test]
fn the_region_badge_sits_below_the_top_bar() {
    let hud = Hud::sandbox();
    let badge = hud.must_show("リクエスト元  ").rect;
    let bar = top_bar(&hud);
    assert!(
        badge.min.y >= bar.max.y,
        "バッジ {badge:?} が上の帯 {bar:?} に重なっている"
    );
}

/// 上の帯は、横のパネルの有無にかかわらず画面の幅いっぱい（docs/31）。
///
/// 横のパネルより後に描くと、帯は残りの幅しか取れず、右パネルが出入りするたびに
/// 帯の中身の位置と egui の自動の ID がずれる（ID が衝突すると egui が赤い字を描く）
#[test]
fn the_top_bar_spans_the_screen_whether_or_not_a_side_panel_is_open() {
    let mut hud = Hud::sandbox();
    let node = hud.node_of("DBInstance4");
    let edge = *hud
        .world()
        .resource::<game_app::play::design::city::CityGraph>()
        .graph
        .edges()
        .first()
        .expect("線がある");
    let run_at = |hud: &Hud| hud.must_show("▶ 実行").rect;
    let before = run_at(&hud);
    for (scene, select) in [("建物を選んだ", Some(node)), ("何も選ばない", None)] {
        hud.select(select);
        let bar = top_bar(&hud);
        assert_eq!(
            bar.width(),
            hud.screen.width(),
            "{scene}: 上の帯が幅いっぱいでない"
        );
        assert_eq!(run_at(&hud), before, "{scene}: 上の帯の中身が動いた");
        no_id_clash(&hud, scene);
    }
    hud.world_mut()
        .resource_mut::<game_app::play::input::wiring::SelectedEdge>()
        .0 = Some(edge);
    hud.settle();
    assert!(
        hud.panel_fills().len() >= 3,
        "前提: 線のインスペクタが開いた: {:?}",
        hud.panel_fills()
    );
    assert_eq!(
        top_bar(&hud).width(),
        hud.screen.width(),
        "線を選んだ: 上の帯が幅いっぱいでない"
    );
    no_id_clash(&hud, "線を選んだ");
}

// =============================================================================
// 盤面の操作から除く領域（`every_panel_records_the_area_it_covers` の置き換え）
// =============================================================================

/// 描いたパネルはすべて、盤面の操作から除く領域として記録され、閉じたら外れる。
///
/// 記録し忘れたパネルの上では、押すと盤面のジェスチャが始まる（カメラが動く・建物が置ける）。
/// 前のフレームの記録が残ると、閉じたインスペクタの跡地で盤面が操作できない。
/// パネルの地（`panel_fill` の矩形）を描かれたものから拾い、記録と突き合わせる
#[test]
fn every_drawn_panel_is_recorded_and_a_closed_one_is_dropped() {
    let mut hud = Hud::sandbox();
    let node = hud.node_of("DBInstance4");
    let edge = *hud
        .world()
        .resource::<game_app::play::design::city::CityGraph>()
        .graph
        .edges()
        .first()
        .expect("線がある");
    let check = |hud: &Hud, scene: &str, at_least: usize| {
        let fills = hud.panel_fills();
        assert!(
            fills.len() >= at_least,
            "{scene}: 前提のパネルが描かれていない: {fills:?}"
        );
        let recorded = hud.recorded_panels();
        for fill in &fills {
            assert!(
                recorded.iter().any(|r| r.expand(1.0).contains_rect(*fill)),
                "{scene}: パネル {fill:?} が記録されていない（その上で盤面が動く）: {recorded:?}"
            );
        }
    };
    check(&hud, "入った直後", 2);
    hud.select(Some(node));
    check(&hud, "建物のインスペクタ", 3);
    let inspector = hud
        .panel_fills()
        .into_iter()
        .find(|r| r.max.x >= hud.screen.max.x - 1.0 && r.min.x > 0.0)
        .expect("右のパネル");
    hud.select(None);
    assert!(
        !hud.recorded_panels()
            .iter()
            .any(|r| r.contains(inspector.center())),
        "閉じたインスペクタの跡地がまだ記録されている（そこで盤面が操作できない）"
    );
    hud.world_mut()
        .resource_mut::<game_app::play::input::wiring::SelectedEdge>()
        .0 = Some(edge);
    hud.settle();
    check(&hud, "線のインスペクタ", 3);
}

// =============================================================================
// スクロールで隠れない（`the_unsaved_mark_is_not_hidden_by_the_panel_scroll`・
// `the_board_notices_are_not_hidden_by_the_scroll`・
// `the_diagnostics_are_not_hidden_by_the_panels_around_them` の置き換え）
// =============================================================================

/// 画面の低いサンドボックスで、左パネルを下まで送った状態
fn short_and_scrolled() -> Hud {
    let mut hud = Hud::sandbox_sized(1600.0, 420.0);
    hud.scroll(egui::pos2(150.0, 300.0), -3000.0);
    assert!(
        !hud.is_visible("CACHE"),
        "前提: 左パネルが下へ送られている: {:?}",
        hud.texts()
    );
    hud
}

/// 未保存の印は FILE ボタンの字に出て、左パネルを下まで送っても見える（docs/26 §5）
#[test]
fn the_unsaved_mark_stays_in_view_when_the_left_panel_is_scrolled() {
    let mut hud = short_and_scrolled();
    assert!(
        hud.find("ファイル（未保存）").is_none(),
        "保存済みなのに印が出ている"
    );
    hud.world_mut()
        .resource_mut::<game_app::play::ui::windows::save::SandboxSaveState>()
        .unsaved = true;
    hud.settle();
    assert!(
        hud.is_visible("ファイル（未保存）"),
        "未保存の印が見えない（字で出ていない・スクロールで流れた）: {:?}",
        hud.texts()
    );
    hud.hover("ファイル（未保存）");
    assert!(
        hud.is_visible("未保存の変更があります"),
        "FILE ボタンが印の意味を説明していない: {:?}",
        hud.texts()
    );
    hud.click("ファイル（未保存）");
    assert!(
        hud.is_visible("未保存"),
        "FILE の中の保存の行に未保存と出ていない: {:?}",
        hud.texts()
    );
}

/// 盤面の報せは、左パネルを下まで送っても見える（docs/24 §7.1）
#[test]
fn the_board_notice_stays_in_view_when_the_left_panel_is_scrolled() {
    let mut hud = short_and_scrolled();
    hud.world_mut()
        .resource_mut::<game_app::play::diagnostics::notice::Notices>()
        .post(
            game_app::play::diagnostics::notice::Topic::Board,
            game_app::play::diagnostics::notice::NoticeStyle::Failure,
            "ここには置けません（試験）",
        );
    hud.settle();
    assert!(
        hud.is_visible("ここには置けません（試験）"),
        "盤面の報せが見えない: {:?}",
        hud.texts()
    );
    // 描き方は報せの共通の形（印つき）——場所ごとに別の描き方をすると見え方が変わる
    let drawn = hud
        .drawn()
        .into_iter()
        .find(|d| d.text == "× ここには置けません（試験）")
        .unwrap_or_else(|| {
            panic!(
                "盤面の報せが共通の形（失敗の印 ×）で描かれていない: {:?}",
                hud.texts()
            )
        });
    assert_eq!(
        drawn.color,
        game_app::play::diagnostics::notice::color(
            game_app::play::diagnostics::notice::NoticeStyle::Failure
        ),
        "盤面の報せが共通の色で描かれていない（場所ごとに見え方が変わる）"
    );
}

/// 診断の件数の見出しは、左パネルを下まで送っても見える（docs/24 §7）
#[test]
fn the_diagnostics_heading_stays_in_view_in_the_left_panel() {
    let hud = short_and_scrolled();
    assert!(
        hud.is_visible("AWS で使うときの注意 1件"),
        "左パネルの診断の見出しが見えない: {:?}",
        hud.texts()
    );
}

/// インスペクタの診断の見出しは、節を畳んでも中身を下まで送っても見える（docs/24 §7）
#[test]
fn the_diagnostics_heading_stays_in_view_in_the_inspector() {
    let mut hud = Hud::sandbox_sized(1600.0, 420.0);
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    // 左パネルにも同じ見出しが出るので、インスペクタの場所に限って見る
    let inspector = hud
        .panel_fills()
        .into_iter()
        .find(|r| r.max.x >= hud.screen.max.x - 1.0 && r.min.x > 0.0)
        .expect("前提: インスペクタが開いた");
    assert!(
        hud.is_visible_in("AWS で使うときの注意 1件", inspector),
        "前提: インスペクタに見出しが出る"
    );
    // プロパティの節（IaC DETAILS）を開く——中身が伸び、下へ送れるようになる
    let closed = hud.texts().len();
    hud.click("プロパティ (");
    assert!(hud.texts().len() > closed, "前提: プロパティの節が開いた");
    assert!(
        hud.is_visible_in("AWS で使うときの注意 1件", inspector),
        "節を開いたら見出しが消えた"
    );
    hud.scroll(egui::pos2(1400.0, 380.0), -3000.0);
    assert!(
        !hud.is_visible_in("性能", inspector),
        "前提: インスペクタが下へ送られている: {:?}",
        hud.texts()
    );
    assert!(
        hud.is_visible_in("AWS で使うときの注意 1件", inspector),
        "インスペクタを下へ送ったら見出しが消えた: {:?}",
        hud.texts()
    );
}

/// 左右のパネルは同じ診断を同じ字で言う（docs/24 §7-4）——パネルごとに文を組むと食い違う
#[test]
fn both_panels_say_the_same_diagnostic_word_for_word() {
    let mut hud = Hud::sandbox();
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    let lines: Vec<String> = hud
        .drawn()
        .into_iter()
        .filter(|d| d.text.starts_with("DBInstance4 は DB subnet group"))
        .map(|d| d.text)
        .collect();
    assert_eq!(lines.len(), 2, "前提: 左右の両方に出る: {:?}", hud.texts());
    assert_eq!(lines[0], lines[1], "左右で違うことを言っている");
}

/// 診断の枠は高さに上限があり、件数の見出しは枠の中身より先（スクロールの外）に出る（docs/24 §7-1）
#[test]
fn the_diagnostics_frame_caps_its_height_and_keeps_the_heading_outside() {
    use game_app::play::diagnostics::{Diagnostic, DiagnosticCode, FRAME_MAX_HEIGHT, Scope, frame};
    let many: Vec<Diagnostic> = (0..40)
        .map(|i| Diagnostic {
            code: DiagnosticCode::ReservationOverAccount,
            scope: Scope::Global,
            message: format!("試験の診断 {i}"),
            source: "試験",
        })
        .collect();
    let items: Vec<&Diagnostic> = many.iter().collect();
    let ctx = egui::Context::default();
    let mut out = None;
    for _ in 0..2 {
        let mut o = ctx.run_ui(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = frame(ui, "probe", &items, false);
            });
        });
        o.textures_delta.clear();
        out = Some(o);
    }
    let out = out.expect("回した");
    let mut texts = Vec::new();
    for c in &out.shapes {
        if let egui::Shape::Text(t) = &c.shape {
            texts.push((
                t.galley.job.text.clone(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
                c.clip_rect,
            ));
        }
    }
    let first = texts
        .iter()
        .find(|(t, _, _)| t == "試験の診断 0")
        .unwrap_or_else(|| panic!("中身が描かれていない: {texts:?}"));
    assert!(
        first.2.height() <= FRAME_MAX_HEIGHT + 1.0,
        "枠の高さが上限を超えている（件数がそのままパネルの高さになる）: {:?}",
        first.2
    );
    let heading = texts
        .iter()
        .find(|(t, _, _)| t.ends_with(" 40件"))
        .unwrap_or_else(|| panic!("件数の見出しが無い: {texts:?}"));
    assert!(
        heading.1.max.y <= first.2.min.y + 1.0,
        "件数の見出しが枠の中身の中にある（流れると件数まで消える）"
    );
}

// =============================================================================
// ボタンが押し出されない（`a_button_is_never_pushed_out_of_the_panel_by_a_greedy_text_field` の置き換え）
// =============================================================================

/// 描いた字は、横へはみ出して切り抜かれない（docs/26 §6.3）。
///
/// 幅を宣言しない1行入力欄とボタンを同じ横並びに置くと、入力欄が残りの幅を取り、
/// ボタンがパネルの外へ押し出される（字が切り抜きの右へはみ出す）。
/// 左パネル・3つの道具の窓・FILE（節を全部開く）・インスペクタを、広い画面と狭い画面で描いて見る
#[test]
fn no_text_is_pushed_out_sideways_on_any_screen() {
    let check = |hud: &Hud, scene: &str| {
        let out: Vec<_> = hud
            .drawn()
            .into_iter()
            .filter(|d| d.rect.max.x > d.clip.max.x + 1.0)
            .map(|d| (d.text, d.rect.max.x, d.clip.max.x))
            .collect();
        assert!(
            out.is_empty(),
            "{scene}: 字が右へはみ出して切れている: {out:?}"
        );
    };
    for (w, h) in [(1600.0, 900.0), (1000.0, 700.0)] {
        let mut hud = Hud::sandbox_sized(w, h);
        check(&hud, &format!("{w}: 入った直後"));
        // 絞り込みに字を入れると、欄の横に解除のボタン（×）が出る
        hud.world_mut()
            .resource_mut::<game_app::play::ui::hud::PaletteUi>()
            .filter = "ec".into();
        hud.settle();
        assert!(
            hud.texts().iter().any(|t| t == "×"),
            "前提: 絞り込みの解除ボタンが描かれた: {:?}",
            hud.texts()
        );
        check(&hud, &format!("{w}: 絞り込み中"));
        for icon in ["🔍", "📊", "⚡"] {
            let closed = hud.texts().len();
            hud.click(icon);
            assert!(
                hud.texts().len() > closed,
                "{w}: 前提: {icon} の窓が開いた: {:?}",
                hud.texts()
            );
            if icon == "⚡" {
                // 需要の点の行（入力欄2つと「消す」が横に並ぶ）を出す
                hud.click("需要を設定する時刻を追加");
                hud.must_show("分に");
            }
            check(&hud, &format!("{w}: {icon}"));
            // 窓は互いを締め出すので、次を開く前に閉じる
            hud.world_mut().resource_mut::<FrontDialog>().close();
            hud.world_mut()
                .resource_mut::<game_app::play::ui::windows::capacity::CapacityWindow>()
                .open = false;
            hud.settle();
            assert_eq!(hud.texts().len(), closed, "{w}: 前提: {icon} の窓が閉じた");
        }
        hud.open(FrontWindow::File);
        hud.click("ファイルの場所を打って取り込む");
        assert!(
            hud.texts().iter().any(|t| t.contains("取り込む")
                && t != "ファイルの場所を打って取り込む"
                && t != "設計図を取り込む"),
            "前提: 取り込みの道の行が開いた: {:?}",
            hud.texts()
        );
        check(&hud, &format!("{w}: FILE（取り込みの道）"));
        let head = hud.must_show("設計図を書き出す").rect;
        hud.click_at(egui::pos2(head.min.x - 7.0, head.center().y));
        check(&hud, &format!("{w}: FILE（書き出し）"));
        hud.world_mut().resource_mut::<FrontDialog>().close();
        let node = hud.node_of("DBInstance4");
        hud.select(Some(node));
        check(&hud, &format!("{w}: インスペクタ"));
    }
}

// =============================================================================
// 右パネルの切り替え（2026-12-23 実機の egui の警告）
// =============================================================================

/// egui が「同じ矩形なのに ID が変わった」と見たときに描く赤い枠（開発版だけ・docs/31）。
///
/// 字は出さず、太さ 2 の赤い線だけを描く——`no_id_clash`（字を読む）では捕まらない。
fn id_change_frames(hud: &Hud) -> Vec<egui::Rect> {
    hud.last
        .as_ref()
        .expect("描いてから見る")
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r)
                if r.stroke.color == egui::Color32::RED && (r.stroke.width - 2.0).abs() < 0.01 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect()
}

/// 建物と線のインスペクタを切り替えても、egui が識別子の変化を報せない。
///
/// 2つは同じ場所（右端・幅 420）に出る。別々の識別子だと、切り替えたフレームで
/// 「同じ矩形なのに ID が違う」と判定され、右パネル全体に赤い枠が出た（2026-12-23 実機）。
#[test]
fn switching_between_the_building_and_line_inspectors_keeps_the_panel_id() {
    use game_app::play::design::city::CityGraph;
    use game_app::play::input::wiring::SelectedEdge;
    use game_app::play::placement::SelectedNode;
    use sim_core::ServiceRef;

    let mut hud = Hud::sandbox();
    let catalog = sim_core::Catalog::slice_default();
    let (alb, ec2) = {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        let alb = city.place(ServiceRef::new("alb", "default"), (3, 3));
        let ec2 = city.place(ServiceRef::new("ec2", "t3.micro"), (6, 3));
        assert!(city.connect(alb, ec2, &catalog), "前提: 線が引ける");
        (alb, ec2)
    };
    let select = |hud: &mut Hud, node: Option<sim_core::NodeId>, edge| {
        hud.world_mut().resource_mut::<SelectedNode>().0 = node;
        hud.world_mut().resource_mut::<SelectedEdge>().0 = edge;
    };

    select(&mut hud, Some(alb), None);
    hud.settle();
    hud.must_show("建物");
    // 建物 → 線 → 建物。切り替えたフレームそのものを見る（落ち着かせると枠は消える）
    for (node, edge, scene, title) in [
        (None, Some((alb, ec2)), "建物から線へ", "線"),
        (Some(ec2), None, "線から建物へ", "建物"),
    ] {
        select(&mut hud, node, edge);
        hud.frame(Vec::new());
        // 空振りを防ぐ——切り替わっていなければ、この試験は何も見ていない
        hud.must_show(title);
        assert!(
            id_change_frames(&hud).is_empty(),
            "{scene}: egui が識別子の変化を報せた（赤い枠）: {:?}",
            id_change_frames(&hud)
        );
    }

    // 両方選ばれていても、同じ識別子のパネルを2度描かない（建物を優先する）
    select(&mut hud, Some(alb), Some((alb, ec2)));
    hud.settle();
    hud.must_show("建物");
    no_id_clash(&hud, "建物と線を両方選んだ");
}
