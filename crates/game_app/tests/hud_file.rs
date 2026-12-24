//! FILE の窓・書き出し・保存（docs/71 R3-2 まとまり F1）。
//!
//! 本物の `hud::ui` を窓なしで描き（[`super::hud_frame::Hud`]）、押した結果を
//! 本番の系統（`run_export`・`run_save`・`run_load`）まで通して見る。

use super::hud_frame::Hud;
use bevy_egui::egui;
use game_app::dialogs::FrontWindow;
use game_app::persistence::sandbox::SandboxSaveFile;
use game_app::play::design::document::IaCState;
use game_app::play::ui::windows::export::{ExportPathInput, ExportState, run_export};
use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi, run_save};
use iac_core::OmittedForSave;
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::ledger::Sensitivity;

/// この試験専用の作業場（前回の残骸を先に消す）
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("cloud-universe-hud-file");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::remove_file(&path).ok();
    path
}

/// FILE を開き、書き出しの節を開く
fn open_export(hud: &mut Hud) {
    hud.open(FrontWindow::File);
    hud.toggle("設計図を書き出す");
    // 節の下の方（保存先と「書き出す」）は窓の中のスクロールの下にある
    let inside = hud.must_show("設計図を書き出す").rect.center();
    hud.scroll(inside, -3000.0);
    assert!(
        hud.drawn()
            .iter()
            .any(|d| d.text == "書き出す" && d.clip.contains_rect(d.rect)),
        "前提: 書き出しの節が開き、「書き出す」まで送れた: {:?}",
        hud.texts()
    );
}

// =============================================================================
// 書き出し（`the_hud_draws_the_export_section`・
// `the_export_reaches_missions_while_the_import_stays_closed` の置き換え）
// =============================================================================

/// FILE の窓から書き出しまで届く——窓の書き出しの節で「書き出す」を押すと、
/// 本番の書き出しの系統がその保存先へ書く
#[test]
fn pressing_export_in_the_file_window_writes_the_template() {
    let out = scratch("pressed.json");
    let mut hud = Hud::sandbox();
    open_export(&mut hud);
    hud.world_mut().resource_mut::<ExportPathInput>().path = out.display().to_string();
    hud.settle();
    hud.click_exact("書き出す");
    assert!(
        hud.world().resource::<ExportPathInput>().requested,
        "「書き出す」を押したのに書き出しを頼んでいない"
    );
    hud.run(run_export);
    assert!(
        matches!(hud.world().resource::<ExportState>().0, Some(Ok(_))),
        "書き出せていない: {:?}",
        hud.world().resource::<ExportState>().0
    );
    let written = std::fs::read_to_string(&out).expect("保存先に書かれている");
    assert!(
        written.contains("DBInstance4"),
        "書いた中身が盤面の正本でない"
    );
}

/// ミッションでも FILE から書き出しに届き、取り込みは黙って消さず理由を出す（docs/20 §1.8）
#[test]
fn a_mission_reaches_the_export_and_says_why_the_import_is_closed() {
    let mut hud = Hud::mission();
    assert!(
        hud.is_visible("ファイル"),
        "ミッションに FILE ボタンが無い——書き出しに辿り着けない: {:?}",
        hud.texts()
    );
    hud.click("ファイル");
    assert!(
        hud.world()
            .resource::<game_app::dialogs::FrontDialog>()
            .is_open(FrontWindow::File),
        "FILE ボタンを押しても窓が開かない"
    );
    assert!(
        hud.is_visible("設計図を書き出す"),
        "ミッションで書き出しの節が無い"
    );
    assert!(
        hud.is_visible("取り込みはサンドボックスだけ"),
        "ミッションで取り込みを閉じた理由を出していない: {:?}",
        hud.texts()
    );
    assert!(
        hud.find("設計図を取り込む").is_none(),
        "ミッションで取り込みの節が出ている（依頼の初期構成を置き換えてしまう）"
    );
}

/// 受け付けない場所へ落としたときの案内は、画面に実在する名前だけを指す
#[test]
fn the_refused_drop_points_at_names_that_are_on_the_screen() {
    use game_app::play::diagnostics::notice::{Notices, Topic};
    use game_app::play::ui::windows::import::run_import;
    let mut hud = Hud::sandbox();
    hud.world_mut()
        .write_message(bevy::window::FileDragAndDrop::DroppedFile {
            window: bevy::prelude::Entity::PLACEHOLDER,
            path_buf: scratch("dropped.json"),
        });
    hud.run(run_import);
    let told = hud
        .world()
        .resource::<Notices>()
        .get(Topic::Drop)
        .expect("受けなかったことを言う")
        .text
        .clone();
    let names: Vec<&str> = told
        .split('「')
        .skip(1)
        .filter_map(|rest| rest.split('」').next())
        .collect();
    assert!(
        !names.is_empty(),
        "どこを開けばよいかを言っていない: {told}"
    );

    // 案内のとおりに、名指しされた順に開いていける
    hud.click_exact(names[0]);
    for name in &names[1..] {
        assert!(
            hud.drawn().iter().any(|d| d.text == *name),
            "案内が指す「{name}」が画面に無い: {told}\n出ていた字 {:?}",
            hud.texts()
        );
    }
}

// =============================================================================
// デプロイ用の書き出し（docs/70 §6.4）
// =============================================================================

const DEPLOY: &str = "CloudFormation（デプロイ用 JSON）";
const JSON: &str = "CloudFormation（再取り込み用 JSON）";
const CDK: &str = "CDK（TypeScript）";

/// 形式を選び直す。書き出した後は窓が下まで送られているので、欄が見える所まで戻る
fn choose_format(hud: &mut Hud, format: &str) {
    for _ in 0..40 {
        if hud
            .drawn()
            .iter()
            .any(|d| d.text == format && d.clip.contains_rect(d.rect))
        {
            return hud.click_exact(format);
        }
        hud.scroll(hud.screen.center(), 100.0);
    }
    panic!("「{format}」まで戻れない: {:?}", hud.texts());
}

/// 3つの形式が何のためのものかを、選ぶ前に読める（2026-12-24 UI チェック 05）——「デプロイ用」は
/// 押すと AWS へ反映されそうに見え、CDK は取り込み直せるように見える
#[test]
fn the_formats_say_what_each_is_for_before_one_is_chosen() {
    let mut hud = Hud::mission();
    hud.click("ファイル");
    hud.toggle("設計図を書き出す");
    for line in [
        "この操作で AWS にリソースは作成されません",
        JSON,
        "設計図をそのまま書きます。このゲームに取り込み直せます",
        CDK,
        "コードとして渡します。このゲームには直接読み込めません",
        DEPLOY,
        "不足する設定を補ったコピーを作ります。補う内容を確認してください",
        "建物の配置や、手で引いた線は含みません",
    ] {
        assert!(
            hud.is_visible(line),
            "「{line}」が見えない: {:?}",
            hud.texts()
        );
    }
}

/// 補えない型は、いま対応しているものを添えて言う。「初回」とは言わない——2回目なら使えると読める
#[test]
fn a_type_the_deployment_format_cannot_fill_names_what_it_can() {
    let mut hud = Hud::sandbox();
    hud.import(
        "bucket",
        r#"{"Resources": {"Files": {"Type": "AWS::S3::Bucket"}}}"#,
    );
    open_export(&mut hud);
    choose_format(&mut hud, DEPLOY);
    to_the_button(&mut hud);
    hud.must_show("現在、補完に対応しているのは ALB・EC2・RDS のみです");
    hud.must_show("Files: AWS::S3::Bucket は補完できません");
    hud.must_show("ほかの形式なら書き出せます");
    assert!(hud.find("初回").is_none(), "{:?}", hud.texts());
}

/// 上書きの許しは、形式を変えたら外れる（2026-12-24 UI チェック 23）——残ると、JSON のために
/// 許した保存先が、押し直しの1回で TypeScript に置き換わる
#[test]
fn changing_the_format_takes_back_the_overwrite_permission() {
    let out = scratch("review.json");
    let mut hud = Hud::sandbox();
    open_export(&mut hud);
    {
        let mut input = hud.world_mut().resource_mut::<ExportPathInput>();
        input.path = out.display().to_string();
        input.edited = true;
    }
    hud.settle();
    press_export(&mut hud);
    let json = std::fs::read_to_string(&out).expect("前提: JSON を書けた");

    to_the_button(&mut hud);
    hud.click("既存のファイルを上書きする");
    for format in [CDK, DEPLOY] {
        choose_format(&mut hud, format);
        to_the_button(&mut hud);
        press_export(&mut hud);
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            json,
            "{format} に変えただけで、許していない上書きをした"
        );
    }

    // 断った後の行き先を、画面にある字で言う
    choose_format(&mut hud, CDK);
    to_the_button(&mut hud);
    press_export(&mut hud);
    hud.must_show("同じ名前のファイルがあります");
    // 拡張子が形式と合わないときは、合う名前へ1回で変えられる（勝手には変えない）
    hud.click("保存先を review.ts に変える");
    assert!(
        hud.world()
            .resource::<ExportPathInput>()
            .path
            .ends_with("review.ts")
    );
    let ts = out.with_extension("ts");
    std::fs::remove_file(&ts).ok();
    to_the_button(&mut hud);
    press_export(&mut hud);
    assert!(ts.exists(), "変えた保存先に書いていない: {:?}", hud.texts());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), json);
    std::fs::remove_file(&ts).ok();
}

/// 許した後に保存先か形式を変えたら、元に戻しても許しは戻らない。戻ると、しばらく前に付けた
/// チェックが、本人の覚えのないところで効く
#[test]
fn going_back_does_not_revive_the_overwrite_permission() {
    let out = scratch("round-trip.json");
    let mut hud = Hud::sandbox();
    open_export(&mut hud);
    let aim = |hud: &mut Hud, path: &std::path::Path| {
        let mut input = hud.world_mut().resource_mut::<ExportPathInput>();
        input.path = path.display().to_string();
        input.edited = true;
        hud.settle();
    };
    aim(&mut hud, &out);
    // ほかの人が書いた中身。これが残っていれば、上書きしていない
    let theirs = "消してはいけない中身";
    std::fs::write(&out, theirs).unwrap();

    type Detour<'a> = (&'a str, &'a dyn Fn(&mut Hud));
    let elsewhere = scratch("round-trip-elsewhere.json");
    let detours: [Detour; 2] = [
        ("形式を CDK に変えて JSON に戻す", &|hud| {
            choose_format(hud, CDK);
            choose_format(hud, JSON);
        }),
        ("保存先を変えて元に戻す", &|hud| {
            aim(hud, &elsewhere);
            aim(hud, &out);
        }),
    ];
    for (what, detour) in detours {
        to_the_button(&mut hud);
        hud.click("既存のファイルを上書きする");
        detour(&mut hud);
        to_the_button(&mut hud);
        press_export(&mut hud);
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            theirs,
            "{what}と、前の許しで上書きした"
        );
        hud.must_show("同じ名前のファイルがあります");
    }

    // 戻した後で許し直せば書ける（許しそのものを壊していない）
    to_the_button(&mut hud);
    hud.click("既存のファイルを上書きする");
    press_export(&mut hud);
    assert!(
        std::fs::read_to_string(&out).unwrap().contains("Resources"),
        "許し直したのに書けない: {:?}",
        hud.texts()
    );
    std::fs::remove_file(&out).ok();
}

/// 保持用の書き出しが、そのままでは動かないことを言う行
const NOT_READY: &str = "このままでは CloudFormation で有効化できません";

/// 押せる「書き出す」が見える所まで、窓の中を下へ送る
fn to_the_button(hud: &mut Hud) {
    hud.scroll(hud.screen.center(), -5000.0);
}

/// 「書き出す」を押して書き、結果まで送る動きが終わるのを待つ
fn press_export(hud: &mut Hud) {
    hud.click_exact("書き出す");
    hud.run(run_export);
    hud.settle();
}

/// M1 の画面だけで、選ぶ・保存先を打つ・書く、まで届く。結果は送らなくても見える。正本は変わらない
#[test]
fn a_mission_exports_the_deployment_template_from_the_window() {
    let out = scratch("mission-deploy.json");
    let mut hud = Hud::mission();
    hud.click("ファイル");
    hud.toggle("設計図を書き出す");
    hud.click(DEPLOY);
    for line in ["構成: M1 demo v1", "追加する資源 20件"] {
        assert!(
            hud.is_visible(line),
            "事前表示の「{line}」が見えない: {:?}",
            hud.texts()
        );
    }
    let before = hud.world().resource::<IaCState>().document.clone();

    // 保存先が空のまま押すと、理由が見える
    to_the_button(&mut hud);
    press_export(&mut hud);
    assert!(
        hud.is_visible("保存先を入れてください"),
        "押した結果が見えない（窓の下に隠れている）: {:?}",
        hud.texts()
    );

    // 保存先の欄は「書き出す」のすぐ上
    let button = (hud.drawn().into_iter())
        .find(|d| d.text == "書き出す")
        .expect("「書き出す」が描かれている")
        .rect;
    hud.click_at(button.center_top() + egui::vec2(60.0, -16.0));
    hud.frame(vec![egui::Event::Text(out.display().to_string())]);
    hud.settle();
    press_export(&mut hud);
    assert!(
        hud.is_visible("デプロイ用に44件を補いました"),
        "書けたことが見えない: {:?}",
        hud.texts()
    );

    let written = std::fs::read_to_string(&out).expect("打った保存先に書かれている");
    let v: serde_json::Value = serde_json::from_str(&written).expect("JSON");
    assert_eq!(v["Resources"].as_object().map(|r| r.len()), Some(24));
    assert_eq!(
        hud.world().resource::<IaCState>().document,
        before,
        "デプロイ用に書いただけで、正本が変わった"
    );
}

/// 「このままでは有効化できません」は、書くものについて言う——補って書くデプロイ用では言わない
#[test]
fn the_activation_warning_is_about_what_will_be_written() {
    let mut hud = Hud::mission();
    hud.click("ファイル");
    hud.toggle("設計図を書き出す");
    assert!(
        hud.is_visible(NOT_READY),
        "前提: M1 の保持用は足りない値がある: {:?}",
        hud.texts()
    );
    hud.click(DEPLOY);
    assert!(
        hud.find(NOT_READY).is_none(),
        "補って書くのに、足りないと言っている"
    );
    hud.click(JSON);
    assert!(
        hud.is_visible(NOT_READY),
        "保持用へ戻しても、足りないことを言わない"
    );

    // 補っても残るもの（無い資源を指す）は、デプロイ用でも言う。補ったぶんは言わない
    let instance = LogicalId::parse("Instance2").expect("論理ID");
    let mut iac = hud.world_mut().resource_mut::<IaCState>();
    let resources = &mut iac.document.as_mut().expect("M1 の正本").resources;
    let nowhere = CfnValue::reference("Nowhere").expect("論理ID");
    (resources.get_mut(&instance).expect("Instance2").properties)
        .get_or_insert_default()
        .insert("KeyName".into(), nowhere);
    hud.settle();
    hud.click(DEPLOY);
    to_the_button(&mut hud);
    assert!(
        hud.is_visible(NOT_READY) && hud.is_visible("Nowhere"),
        "補っても足りないものを黙っている: {:?}",
        hud.texts()
    );
    assert!(
        hud.find("ImageId・LaunchTemplate").is_none(),
        "補ったものを、足りないと言っている"
    );
}

/// 補えない盤面では、理由を出して押せない。セーブで省いた値で止まっているときは、同じ理由を二重に言わない
#[test]
fn the_deployment_format_cannot_be_pressed_on_a_board_it_cannot_supplement() {
    let mut hud = Hud::sandbox();
    hud.import(
        "networked",
        r#"{"Resources": {"Web": {"Type": "AWS::EC2::Instance"},
            "Net": {"Type": "AWS::EC2::VPC", "Properties": {"CidrBlock": "10.0.0.0/16"}}}}"#,
    );
    open_export(&mut hud);
    assert!(hud.find(NOT_READY).is_some(), "前提: 保持用は足りない");
    hud.click(DEPLOY);
    hud.world_mut().resource_mut::<ExportPathInput>().path =
        scratch("refused.json").display().to_string();
    to_the_button(&mut hud);
    assert!(
        hud.is_visible("デプロイ用に補えません（1件）")
            && hud.is_visible("Net: ネットワーク（AWS::EC2::VPC）を持つ盤面は"),
        "補えない理由が見えない: {:?}",
        hud.texts()
    );
    assert!(
        hud.find(NOT_READY).is_none(),
        "書けないのに「書き出しはできます」と言っている"
    );
    hud.click_exact("書き出す");
    assert!(
        !hud.world().resource::<ExportPathInput>().requested,
        "補えないのに書き出しを頼めた"
    );

    let mut hud = Hud::mission();
    let omitted = OmittedForSave {
        logical_id: LogicalId::parse("DBInstance4").expect("論理ID"),
        property: "MasterUserPassword".into(),
        path: None,
        why: Sensitivity::MaySecret,
    };
    (hud.world_mut().resource_mut::<IaCState>().omitted).push(omitted);
    open_export(&mut hud);
    hud.click(DEPLOY);
    assert!(
        hud.find("セーブで省いた値が").is_none(),
        "保持用で止まっている理由を、デプロイ用でもう一度言っている"
    );
    hud.click_exact("書き出す");
    assert!(
        !hud.world().resource::<ExportPathInput>().requested,
        "保持用で止まるものを、デプロイ用で頼めた"
    );
}

// =============================================================================
// 書き出せるか（`the_export_readiness_is_counted_from_the_diagnostics` の置き換え）
// =============================================================================

/// 書き出せるかは左パネルにだけ出し、診断から数える（docs/14 の 14b ⓒ）。
///
/// インスペクタの枠にも同じ見出しが通るので、見出しに混ぜると建物を選んだときにも出る。
/// セーブで省いた値があれば、左パネルの行も FILE の「書き出す」も同じく止まる
#[test]
fn the_export_line_is_on_the_left_only_and_agrees_with_the_export_button() {
    let mut hud = Hud::sandbox();
    assert!(
        hud.is_visible("ファイルに書き出せます"),
        "左パネルに書き出せるかが出ていない"
    );
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    let inspector = hud
        .panel_fills()
        .into_iter()
        .find(|r| r.max.x >= hud.screen.max.x - 1.0 && r.min.x > 0.0)
        .expect("前提: インスペクタが開いた");
    assert!(
        !hud.is_visible_in("書き出せ", inspector),
        "インスペクタにも書き出せるかが出ている（建物を選ぶたびに出る）"
    );
    hud.select(None);

    hud.world_mut()
        .resource_mut::<IaCState>()
        .omitted
        .push(OmittedForSave {
            logical_id: LogicalId::parse("DBInstance4").expect("論理ID"),
            property: "MasterUserPassword".into(),
            path: None,
            why: Sensitivity::MaySecret,
        });
    hud.settle();
    assert!(
        hud.is_visible("書き出せません（1 件）"),
        "省いた値があるのに、左パネルが書き出せると言っている: {:?}",
        hud.texts()
    );
    // 押せない「書き出す」は、押しても頼まない
    open_export(&mut hud);
    hud.click_exact("書き出す");
    assert!(
        !hud.world().resource::<ExportPathInput>().requested,
        "左パネルは止めているのに、書き出しを頼めた"
    );
}

// =============================================================================
// 保存（`the_failed_save_is_reported_where_you_pressed_it`・
// `the_save_and_load_are_reachable_as_commands` の置き換え）
// =============================================================================

/// 保存は FILE の窓から押せ、結果は押したその場に出る——書けなければ理由を、書けたら置き場を
#[test]
fn the_save_result_is_shown_where_you_pressed_save() {
    // 置き場が無い（試験の既定）——書けずに止まる
    let mut hud = Hud::sandbox();
    hud.open(FrontWindow::File);
    hud.click("盤面を保存");
    assert!(
        hud.world().resource::<SandboxSaveUi>().save_requested,
        "「盤面を保存」を押したのに保存を頼んでいない"
    );
    hud.run(run_save);
    assert!(
        hud.is_visible("保存できませんでした"),
        "保存の失敗を押した場所に出していない: {:?}",
        hud.texts()
    );
    assert!(
        hud.world().resource::<SandboxSaveState>().saved.is_none(),
        "書けていないのに保存地点を進めた"
    );

    // 置き場がある——書けて、その置き場を出す
    let at = scratch("sandbox.ron");
    hud.world_mut()
        .insert_resource(SandboxSaveFile(Some(at.clone())));
    hud.click("盤面を保存");
    hud.run(run_save);
    assert!(at.exists(), "保存先に書いていない");
    assert!(
        hud.is_visible("sandbox.ron"),
        "保存できた置き場を押した場所に出していない: {:?}",
        hud.texts()
    );
}

/// 読み込みも FILE の窓から押せる
#[test]
fn the_load_is_reachable_from_the_file_window() {
    let mut hud = Hud::sandbox();
    hud.open(FrontWindow::File);
    hud.click("保存した盤面を読み込む");
    assert!(
        hud.world().resource::<SandboxSaveUi>().load_requested,
        "「保存した盤面を読み込む」を押したのに読み込みを頼んでいない"
    );
}

/// 書き出しを止めている理由は、「書き出せません」のすぐ下に畳まずに出す。先頭の問題の枠にも、
/// 選んだ建物のインスペクタにも混ぜない（docs/14 の 14b ⓒ。`heading` を直に呼んでいた試験の置き換え）
#[test]
fn the_reason_the_export_is_stopped_stands_right_below_the_export_line() {
    let mut hud = Hud::mission();
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    (hud.world_mut().resource_mut::<IaCState>().omitted).push(OmittedForSave {
        logical_id: LogicalId::parse("DBInstance4").expect("論理ID"),
        property: "MasterUserPassword".into(),
        path: None,
        why: Sensitivity::MaySecret,
    });
    hud.settle();
    let about: Vec<_> = (hud.drawn().into_iter())
        .filter(|d| d.text.contains("書き出せません"))
        .collect();
    assert_eq!(about.len(), 2, "件数の行と理由の1件だけ: {about:?}");
    assert_eq!(about[0].text, "書き出せません（1 件）");
    let gap = about[1].rect.min.y - about[0].rect.max.y;
    assert!((0.0..12.0).contains(&gap), "理由がすぐ下に無い: {about:?}");
    assert!(
        about
            .iter()
            .all(|d| d.rect.max.x <= 321.0 && d.clip.intersects(d.rect)),
        "左パネルに見えていない: {about:?}"
    );
}

// =============================================================================
// 盤面を丸ごと置き換える操作は、保存していない変更があれば先に訊く（2026-12-24 UI チェック 01）
// =============================================================================

use game_app::play::design::city::CityGraph;
use game_app::play::ui::windows::import::{ImportPathInput, run_import, run_recover};
use game_app::play::ui::windows::save::{run_load, track_unsaved};

const TWO_QUEUES: &str =
    r#"{"Resources":{"A":{"Type":"AWS::SQS::Queue"},"B":{"Type":"AWS::SQS::Queue"}}}"#;
const ONE_QUEUE: &str = r#"{"Resources":{"C":{"Type":"AWS::SQS::Queue"}}}"#;

fn buildings(hud: &Hud) -> usize {
    hud.world().resource::<CityGraph>().graph.nodes().len()
}

/// 入ったときの盤面を保存し、2棟の盤面に替えて「未保存」にした FILE の窓。
/// 返すのは（HUD・保存してある棟数）
fn with_unsaved_changes(name: &str) -> (Hud, usize) {
    let mut hud = Hud::sandbox();
    let at = scratch(&format!("{name}.ron"));
    hud.world_mut().insert_resource(SandboxSaveFile(Some(at)));
    let saved = buildings(&hud);
    hud.world_mut()
        .resource_mut::<SandboxSaveUi>()
        .save_requested = true;
    hud.run(run_save);
    hud.import(name, TWO_QUEUES);
    hud.run(track_unsaved);
    assert!(
        hud.world().resource::<SandboxSaveState>().unsaved,
        "前提: 未保存の変更がある"
    );
    assert_eq!(buildings(&hud), 2, "前提: 2棟の盤面");
    assert_ne!(saved, 2, "前提: 保存した盤面と棟数が違う");
    hud.open(FrontWindow::File);
    (hud, saved)
}

fn dropped(name: &str, template: &str) -> std::path::PathBuf {
    let path = scratch(name);
    std::fs::write(&path, template).unwrap();
    path
}

fn drop_file(hud: &mut Hud, path: &std::path::Path) {
    hud.world_mut()
        .write_message(bevy::window::FileDragAndDrop::DroppedFile {
            window: bevy::prelude::Entity::PLACEHOLDER,
            path_buf: path.to_path_buf(),
        });
    hud.run(run_import);
}

/// 読み込みは、保存していない変更があれば訊いてから。やめれば変更は残り、FILE の窓へ戻る
#[test]
fn loading_over_unsaved_changes_asks_first() {
    let (mut hud, saved) = with_unsaved_changes("ask-load");
    hud.world_mut()
        .resource_mut::<SandboxSaveUi>()
        .load_requested = true;
    hud.run(run_load);
    assert_eq!(buildings(&hud), 2, "訊かずに置き換えた");
    hud.must_show("保存していない変更があります");

    hud.click_exact("取消");
    hud.run(run_load);
    assert_eq!(buildings(&hud), 2, "やめたのに置き換えた");
    hud.must_show("盤面を保存");

    hud.click("保存した盤面を読み込む");
    hud.run(run_load);
    hud.click("保存せずに読み込む");
    hud.run(run_load);
    assert_eq!(buildings(&hud), saved, "続けると答えたのに読み込まない");
    hud.must_show("読み込みました");
}

/// 置き換えの取り込みも訊く。どのファイルの話かを言う
#[test]
fn replacing_by_import_asks_first_and_names_the_file() {
    let (mut hud, _) = with_unsaved_changes("ask-import");
    let path = dropped("from-friend.json", ONE_QUEUE);
    drop_file(&mut hud, &path);
    assert_eq!(buildings(&hud), 2, "訊かずに置き換えた");
    hud.must_show("保存していない変更があります");
    hud.must_show("from-friend.json");

    hud.click("保存せずに取り込む");
    hud.run(run_import);
    assert_eq!(buildings(&hud), 1, "続けると答えたのに取り込まない");
    hud.must_show("取り込みました");
}

/// 失うものが無いときは訊かない——足す取り込み・読めなかったファイル・保存済みの盤面
#[test]
fn nothing_is_asked_when_nothing_would_be_lost() {
    // 足す取り込みは、いまの盤面を残す
    let (mut hud, _) = with_unsaved_changes("no-ask-merge");
    hud.world_mut().resource_mut::<ImportPathInput>().merge = true;
    drop_file(&mut hud, &dropped("more.json", ONE_QUEUE));
    assert_eq!(buildings(&hud), 3, "足す取り込みを止めた");

    // 読めないファイルは置き換えないので、理由だけを出す
    let (mut hud, _) = with_unsaved_changes("no-ask-broken");
    drop_file(&mut hud, &dropped("broken.json", "{"));
    assert_eq!(buildings(&hud), 2, "読めないファイルで盤面が変わった");
    assert!(
        hud.find("保存していない変更があります").is_none(),
        "置き換えられないのに訊いた"
    );

    // 保存済み
    let (mut hud, saved) = with_unsaved_changes("no-ask-saved");
    hud.world_mut().resource_mut::<SandboxSaveState>().unsaved = false;
    hud.click("保存した盤面を読み込む");
    hud.run(run_load);
    assert_eq!(buildings(&hud), saved, "失うものが無いのに訊いた");
}

/// 元テンプレートの読み直しも盤面を作り直すので、同じように訊く
#[test]
fn rereading_the_sources_asks_first() {
    let (mut hud, _) = with_unsaved_changes("ask-recover");
    // 取り込んだ後に手で1棟足した状態（読み直すと消える）
    hud.world_mut()
        .resource_mut::<CityGraph>()
        .graph
        .add_node(sim_core::ServiceRef::new("sqs", "standard"));
    let before = buildings(&hud);
    let ask = |hud: &mut Hud| {
        hud.world_mut()
            .resource_mut::<ExportPathInput>()
            .recover_requested = true;
        hud.run(run_recover);
    };
    ask(&mut hud);
    assert_eq!(buildings(&hud), before, "訊かずに作り直した");
    hud.click("保存せずに読み直す");
    hud.run(run_recover);
    assert_eq!(buildings(&hud), 2, "続けると答えたのに読み直さない");
}
