//! 画面の字が、いま何が起きるか・次に何をするかを言うこと（2026-12-24 UI チェック 07・08・13・18・19）。

use crate::hud_frame::Hud;
use game_app::dialogs::FrontWindow;
use game_app::play::rendering::board_view::BoardView;
use game_app::play::simulation::run::{SimRes, tick_sim};

fn tick(hud: &mut Hud, t_min: u32) {
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(t_min);
    hud.run(tick_sim);
}

/// 上の帯の数字は、同じ単位（毎秒）のものだけを並べ、起きていないことは書かない。
/// 略号はホバーに残す
#[test]
fn the_flow_line_reads_as_words() {
    let mut hud = Hud::mission();
    hud.click("▶ 実行");
    tick(&mut hud, 30);
    {
        let mut sim = hud.world_mut().resource_mut::<SimRes>();
        sim.paused = true;
        let last = sim.last.as_mut().expect("前提: 計算した");
        (last.requested_rps, last.served_rps) = (181.4, 180.6);
        // 引き算の残りは、負の 0 になることがある
        (last.dropped_rps, last.injected_rps) = (-0.0, -0.3);
        (last.blocked_rps, last.throttled_rps, last.backlog_total) = (0.0, 0.0, 0.0);
    }
    hud.settle();
    let line = hud.must_show("毎秒  要求").text;
    assert_eq!(line, "毎秒  要求 181 ／ 処理 181 ／ あふれ 0");
    for old in ["req", "served", "drop", "-0"] {
        assert!(!line.contains(old), "「{old}」が残っている: {line}");
    }
    {
        let mut sim = hud.world_mut().resource_mut::<SimRes>();
        let last = sim.last.as_mut().unwrap();
        (last.injected_rps, last.blocked_rps) = (50.0, 7.0);
        (last.throttled_rps, last.backlog_total) = (3.0, 1250.0);
    }
    hud.settle();
    assert_eq!(
        hud.must_show("毎秒  要求").text,
        "毎秒  要求 181（うち入口 50） ／ 処理 181 ／ あふれ 0 ／ 門で停止 7 ／ 上限で拒否 3 　 処理待ち 1,250件"
    );
}

/// 実行をやめるボタンは、終わることと行き先を言う。上の帯は既定の窓の幅に収まる
#[test]
fn leaving_a_run_says_where_it_goes() {
    let mut hud = Hud::sandbox_sized(1280.0, 720.0);
    hud.click("▶ 実行");
    let leave = hud.must_show("実行を終えて設計へ").rect;
    assert!(hud.find("中断").is_none(), "後から再開できるように読める");
    let mut bar: Vec<_> = (hud.drawn().into_iter())
        .filter(|d| d.rect.min.y < 20.0)
        .collect();
    bar.sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
    assert!(
        bar.iter().any(|d| d.text == "⚙"),
        "前提: 帯の端まで見ている"
    );
    for pair in bar.windows(2) {
        assert!(
            pair[0].rect.max.x <= pair[1].rect.min.x,
            "上の帯で字が重なっている: {pair:?}"
        );
    }
    assert!(
        bar.last().unwrap().rect.max.x <= 1280.0,
        "帯が窓からはみ出た"
    );
    hud.click_at(leave.center());
    hud.must_show("▶ 実行");
}

/// 地域を変えたら、建物は動かないことをその場で言う
#[test]
fn switching_the_region_says_the_buildings_stay() {
    let mut hud = Hud::sandbox();
    hud.must_show("表示・配置先");
    assert!(hud.find("既存の建物は移動しません").is_none());
    hud.click("東京 (ap-northeast-1)");
    let other = (hud.drawn().into_iter())
        .find(|d| d.text.contains("(us-east-1)"))
        .expect("前提: 地域の一覧が開いた");
    hud.click_at(other.rect.center());
    assert_eq!(
        *hud.world().resource::<BoardView>(),
        BoardView::Region("us-east-1".into()),
        "前提: 切り替わった"
    );
    hud.must_show("既存の建物は移動しません");
}

/// 道具のボタンは絵だけにしない——⚡ は実行や高速化に見える。4つともパネルに収まる
#[test]
fn the_tool_buttons_are_named() {
    for unsaved in [false, true] {
        let mut hud = Hud::sandbox();
        (hud.world_mut())
            .resource_mut::<game_app::play::ui::windows::save::SandboxSaveState>()
            .unsaved = unsaved;
        hud.settle();
        let file = if unsaved {
            "ファイル（未保存）"
        } else {
            "ファイル"
        };
        for label in [file, "🔍 検索", "📊 処理能力", "⚡ 負荷設定"] {
            let at = (hud.drawn().into_iter())
                .find(|d| d.text == label)
                .unwrap_or_else(|| panic!("「{label}」が無い: {:?}", hud.texts()));
            assert!(at.rect.max.x <= 312.0, "「{label}」がはみ出た: {at:?}");
            assert!(hud.is_visible(label), "「{label}」が見えない");
        }
    }
}

/// 読めなかったファイルは、どこを直すかと、盤面が無事なことを言う
#[test]
fn a_failed_import_says_what_to_fix_and_that_the_board_is_safe() {
    let mut hud = Hud::sandbox();
    hud.open(FrontWindow::File);
    hud.click("設計図を取り込む");

    hud.import("broken", "{\n  Resources: {}\n}");
    hud.open(FrontWindow::File);
    hud.must_show("盤面は変更されていません");
    hud.must_show("JSON の2行目（");
    hud.must_show("文字目の付近）を確認してください");
    hud.must_show("項目名は二重引用符（\"）で囲みます");
    assert!(hud.find("at line").is_none(), "英語のまま出ている");

    (hud.world_mut())
        .resource_mut::<game_app::play::ui::windows::import::ImportPathInput>()
        .requested = Some("/nowhere/none.json".into());
    hud.run(game_app::play::ui::windows::import::run_import);
    hud.settle();
    hud.must_show("ファイルが見つかりません。場所とファイル名を確認してください");
    hud.must_show("/nowhere/none.json");
    hud.must_show("盤面は変更されていません");
    assert!(hud.find("os error").is_none(), "OS の字がそのまま出ている");
}

/// 線を切れない理由と、切れるようにする操作を言う
#[test]
fn a_running_board_says_how_to_change_the_links() {
    let mut hud = Hud::mission_sized(1600.0, 2400.0);
    hud.click("▶ 実行");
    hud.must_show("実行中は線を変えられません。変えるときは一時停止してください（SPACE）");
    let edge = *(hud.world())
        .resource::<game_app::play::design::city::CityGraph>()
        .graph
        .edges()
        .first()
        .expect("前提: 線がある");
    (hud.world_mut())
        .resource_mut::<game_app::play::input::wiring::SelectedEdge>()
        .0 = Some(edge);
    hud.settle();
    hud.must_show("実行中は線を切れません。切るときは一時停止してください（SPACE）");
}

/// 門は予測のための抽象。取り込んだ Security Group を変えたと思わせない
#[test]
fn the_gate_says_it_only_changes_the_forecast() {
    let mut hud = Hud::sandbox_sized(1600.0, 2400.0);
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    hud.toggle("セキュリティ");
    hud.must_show("門（ゲーム内の通信許可）: 開いている");
    hud.must_show("門の開閉は予測にだけ反映します。Security Group の設定は変わりません");
}

/// 性能の節は、単位を「件/秒」で言い、同時実行数の目安を計算できる形で書く
#[test]
fn the_performance_section_speaks_in_plain_units() {
    let mut hud = Hud::sandbox_sized(1600.0, 2400.0);
    hud.import(
        "one-function",
        r#"{"Resources":{"Worker":{"Type":"AWS::Lambda::Function","Properties":{
            "Runtime":"nodejs22.x","Handler":"index.handler","MemorySize":128,
            "Role":"arn:aws:iam::123456789012:role/worker","Code":{"ZipFile":"x"}}}}}"#,
    );
    let node = hud.node_of("Worker");
    hud.select(Some(node));
    hud.toggle("性能");
    hud.must_show("処理能力の目安: ");
    hud.must_show("必要な同時実行数の目安 ＝ 1秒あたりの呼び出し数 × 実行時間（秒）");
    for old in ["旧来", "rps", "軸別", "並行実行"] {
        let left: Vec<_> = (hud.texts().into_iter())
            .filter(|t| t.contains(old))
            .collect();
        assert!(left.is_empty(), "「{old}」が残っている: {left:?}");
    }
}

/// 離れる前に、残す手順をボタンの字で言う
#[test]
fn leaving_says_which_buttons_keep_the_changes() {
    let mut hud = Hud::sandbox();
    (hud.world_mut())
        .resource_mut::<game_app::play::ui::windows::save::SandboxSaveState>()
        .unsaved = true;
    hud.settle();
    hud.click("◀ タイトル");
    hud.must_show(
        "変更を残すには、「取消」→「ファイル（未保存）」→「盤面を保存」の順に押してください",
    );
}

/// プロパティの札は、AWS の側の話か、このゲームの予測の話かを分ける
#[test]
fn the_property_badges_say_whose_limit_it_is() {
    use game_app::play::ui::inspector::Badge;
    for (badge, mark) in [
        (Badge::CreateOnly, "AWS で更新時に置換"),
        (Badge::NotReadableBack, "AWS から取得不可"),
        (Badge::NotImplemented, "予測には使いません"),
        (Badge::NotHeld, "機密値（保存しない）"),
        (Badge::MayContainSecret, "機密値の混入に注意"),
    ] {
        assert_eq!(badge.mark(), mark);
    }
    assert!(
        Badge::NotImplemented
            .tooltip()
            .contains("設計図には残ります")
    );
}

/// 書き出しを止める理由と、代わりに出したものを、開発の言葉を使わずに言う
#[test]
fn the_export_reasons_name_what_is_missing() {
    use game_app::play::ui::windows::export::{ExportBlock, cdk_notes};
    // 戻せるかどうかは、診断が見出しの後ろに添える（`diagnostics::from_export`）
    assert_eq!(
        ExportBlock::Secrets(2).line(),
        "取り込み時に除外した機密値が2件あるので書き出せません"
    );
    assert_eq!(
        ExportBlock::Omitted(1).line(),
        "保存時に省いた値が1件あるので書き出せません"
    );
    let notes = cdk_notes(&iac_core::cdk::CdkReport {
        generic_resources: ["A", "B"]
            .map(|id| iac_core::cfn::LogicalId::parse(id).unwrap())
            .to_vec(),
        ..Default::default()
    });
    assert_eq!(
        notes,
        ["※ 専用クラスが見つからないため、2件を汎用の CfnResource で出力しました"]
    );
}
