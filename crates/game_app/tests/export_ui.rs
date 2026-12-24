//! 書き出しのUI結線（docs/17 §9.4）。
//!
//! 本命は「押す前に止まる理由が分かること」と「元テンプレートを消さないこと」。
//! 書き出しそのものの契約は `tests/export.rs` が見るので、ここは画面が受け取るものと
//! ファイルへの当て方を見る。

use game_app::iac::export::ExportError;
use game_app::iac::import::{DroppedSecret, ImportReport};
use game_app::play::design::document::IaCState;
use game_app::play::ui::windows::export::{
    ExportFormat, ExportPathInput, ExportUiError, Readiness, blocked_lines, default_export_path,
    export_to_path, overwrite_allowed, readiness,
};
use iac_core::OmittedForSave;
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::ledger::Sensitivity;
use iac_core::{IaCDocument, IaCResource, ImportSource, NodeBindings};
use sim_core::NodeId;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// バケット1つだけの正本。盤面にも結んである（`GameState` で書き出すため）。
fn one_bucket() -> IaCState {
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    let mut props = PropertyBag::new();
    props.insert("BucketName".into(), CfnValue::Str("data".into()));
    doc.resources
        .insert(
            id("Bucket1"),
            IaCResource::with_properties("AWS::S3::Bucket", props),
        )
        .unwrap();
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(0), vec![id("Bucket1")]).unwrap();
    IaCState {
        document: Some(doc),
        bindings,
        ..IaCState::default()
    }
}

fn with_secret_loss(mut state: IaCState) -> IaCState {
    state.losses = ImportReport {
        secrets_dropped: vec![
            DroppedSecret {
                logical_id: id("Db1"),
                property: "MasterUserPassword".into(),
                path: None,
            },
            // 入れ子の中の秘密も出す。混ぜないと、パス付きの表示が試されない
            DroppedSecret {
                logical_id: id("Task1"),
                property: "ContainerDefinitions".into(),
                path: Some("[0].Environment[1].Value".into()),
            },
        ],
    };
    state
}

/// このテスト専用の作業場。プロジェクトの中に書かない。
///
/// 前回の残骸を先に消す——残ると「作っていないこと」の検査が外の状態に依存する。
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("cloud-universe-export-ui");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::remove_file(&path).ok();
    path
}

// =============================================================================
// 押す前に分かること（本命1）
// =============================================================================

#[test]
fn nothing_imported_is_not_an_error_but_is_not_ready_either() {
    // 押せないが叱らない。まだ何もしていないだけ
    assert_eq!(readiness(&IaCState::default()), Readiness::Nothing);
    assert!(!readiness(&IaCState::default()).can_press());
}

#[test]
fn a_secret_loss_is_shown_before_the_button_is_pressed() {
    // 押してから「書き出せません」と言わない。取り込んだ時点で分かっている
    let state = with_secret_loss(one_bucket());
    let r = readiness(&state);
    assert!(!r.can_press(), "秘密を落としているのに押せる: {r:?}");
    let Readiness::BlockedBySecrets { losses } = r else {
        panic!("秘密で止まっていない");
    };
    // どこの何を失ったかまで出す。件数だけでは元テンプレートのどこを見ればよいか分からない
    assert_eq!(
        blocked_lines(&losses),
        [
            "Db1.MasterUserPassword",
            // どのプロパティのどこかまで。入れ子の秘密はプロパティ名だけだと探せない
            "Task1.ContainerDefinitions[0].Environment[1].Value",
        ]
    );
}

#[test]
fn a_clean_import_is_ready() {
    let r = readiness(&one_bucket());
    assert!(r.can_press(), "{r:?}");
    let Readiness::Ready { resources, .. } = r else {
        panic!("書き出せる状態でない");
    };
    assert_eq!(resources, 1);
}

#[test]
fn a_dangling_binding_is_shown_before_the_button_is_pressed() {
    // 押してから失敗しない。秘密だけでなく、盤面との食い違いでも押す前に止める
    let mut state = one_bucket();
    state.bindings.bind(NodeId(1), vec![id("Ghost")]).unwrap();

    let r = readiness(&state);
    assert!(!r.can_press(), "盤面と食い違っているのに押せる: {r:?}");
    assert!(
        matches!(
            r,
            Readiness::Blocked(ExportError::BlockedByDanglingBinding { .. })
        ),
        "{r:?}"
    );
}

#[test]
fn every_stopping_condition_is_shared_by_the_ui_and_the_exporter() {
    // 止まる条件を2か所に書かない——画面と書き出しの両方が `preflight` を通る
    let mut dangling = one_bucket();
    dangling
        .bindings
        .bind(NodeId(1), vec![id("Ghost")])
        .unwrap();

    // セーブで省いた値も同じ（docs/71 R1-4）
    let mut omitted = one_bucket();
    omitted.omitted = vec![omitted_user_data()];

    for (name, state) in [
        ("秘密の損失", with_secret_loss(one_bucket())),
        ("盤面との食い違い", dangling),
        ("セーブで省いた値", omitted),
        ("正常", one_bucket()),
    ] {
        let path = scratch("shared.json");
        let pressed = export_to_path(
            &state,
            None,
            path.to_str().unwrap(),
            true,
            ExportFormat::CfnJson,
        );
        assert_eq!(
            readiness(&state).can_press(),
            pressed.is_ok(),
            "{name}: 画面の可否と実際の書き出しが食い違う（{pressed:?}）"
        );
        std::fs::remove_file(&path).ok();
    }
}

/// 上書きの書き出しは、既存ファイルをその場で書き換えない（docs/71 R1-2）。
///
/// 原本へのハードリンクで見分ける——その場で書き換えるとリンク側も新しい中身になる。
#[test]
fn exporting_over_a_file_replaces_it_instead_of_rewriting_it() {
    for (name, format) in [
        ("cfn", ExportFormat::CfnJson),
        ("cdk", ExportFormat::CdkTypeScript),
    ] {
        let path = scratch(&format!("replace-{name}.out"));
        std::fs::write(&path, b"OLD").unwrap();
        let link = scratch(&format!("replace-{name}.link"));
        std::fs::hard_link(&path, &link).unwrap();

        export_to_path(&one_bucket(), None, path.to_str().unwrap(), true, format)
            .unwrap_or_else(|e| panic!("{name}: 書き出せない（{e:?}）"));

        assert_ne!(
            std::fs::read(&path).unwrap(),
            b"OLD",
            "{name}: 新しい中身が無い"
        );
        assert_eq!(
            std::fs::read(&link).unwrap(),
            b"OLD",
            "{name}: 既存ファイルをその場で書き換えた——途中で止まると元のファイルごと壊れる"
        );
        std::fs::remove_file(&path).ok();
        std::fs::remove_file(&link).ok();
    }
}

#[test]
fn the_ui_and_the_exporter_agree_on_the_secret_block() {
    // 止めるのは UI ではない。画面の可否をどう変えても、書き出し側が独立に止める
    let state = with_secret_loss(one_bucket());
    assert!(!readiness(&state).can_press());

    let path = scratch("never.json");
    let err = export_to_path(
        &state,
        None,
        path.to_str().unwrap(),
        true,
        ExportFormat::CfnJson,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            ExportUiError::Blocked(ExportError::BlockedBySecretLoss { .. })
        ),
        "{err:?}"
    );
    assert!(!path.exists(), "止めたのにファイルを作った");
}

// =============================================================================
// 元テンプレートを消さない（本命2）
// =============================================================================

#[test]
fn the_default_destination_is_not_the_source() {
    // 取り込み元をそのまま既定にしない——押した瞬間に元テンプレートが消える
    let src = std::path::Path::new("/tmp/refs.json");
    let dest = default_export_path(Some(src), ExportFormat::CfnJson);
    assert_ne!(dest, src.to_string_lossy(), "既定が取り込み元と同じ");
    assert_eq!(dest, "/tmp/refs-export.json");
}

#[test]
fn without_a_source_the_default_is_empty() {
    // 推測しない。取り込んでいなければ、どこへ書くかは人が決める
    assert_eq!(default_export_path(None, ExportFormat::CfnJson), "");
}

// =============================================================================
// 上書きの許しは保存先と一組（本命3）
// =============================================================================

#[test]
fn changing_the_destination_drops_the_permission() {
    // 前の保存先で許したまま道を書き換えられない（`bool` だと元テンプレートを消せた）
    let mut input = ExportPathInput {
        path: "/tmp/a-export.json".into(),
        ..ExportPathInput::default()
    };
    assert!(!overwrite_allowed(&input), "既定で許している");

    input.overwrite_for = Some(("/tmp/a-export.json".into(), ExportFormat::CfnJson));
    assert!(overwrite_allowed(&input));

    // 元テンプレートへ書き換えた——許しは付いてこない
    input.path = "/tmp/もとのテンプレート.json".into();
    assert!(!overwrite_allowed(&input), "道を変えたのに許しが残っている");

    // 戻せばまた許されている（許しは道と一組なので、これは正しい）
    input.path = "/tmp/a-export.json".into();
    assert!(overwrite_allowed(&input));
}

#[test]
fn the_permission_ignores_surrounding_spaces() {
    // 入力欄の前後の空白で許しが外れると、チェックが入っているのに書けない
    let input = ExportPathInput {
        path: "  /tmp/x.json  ".into(),
        overwrite_for: Some(("/tmp/x.json".into(), ExportFormat::CfnJson)),
        ..ExportPathInput::default()
    };
    assert!(overwrite_allowed(&input));
}

#[test]
fn an_existing_file_is_not_overwritten_by_default() {
    let path = scratch("existing.json");
    std::fs::write(&path, "もとからあった中身").unwrap();

    let err = export_to_path(
        &one_bucket(),
        None,
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnJson,
    )
    .unwrap_err();
    assert!(
        matches!(err, ExportUiError::WouldOverwrite { .. }),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "もとからあった中身",
        "止めたのに書き換えた"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn an_existing_file_is_overwritten_when_allowed() {
    // 同じ保存先へ何度も書き直すのは普通の使い方——許せば通る
    let path = scratch("allowed.json");
    std::fs::write(&path, "ふるい").unwrap();

    let out = export_to_path(
        &one_bucket(),
        None,
        path.to_str().unwrap(),
        true,
        ExportFormat::CfnJson,
    )
    .unwrap();
    assert_eq!(out.path, path.to_str().unwrap());
    let written = std::fs::read_to_string(&path).unwrap();
    assert_ne!(written, "ふるい");
    assert!(written.contains("Bucket1"), "{written}");
    std::fs::remove_file(&path).ok();
}

// =============================================================================
// 書き出せたとき
// =============================================================================

#[test]
fn the_written_file_can_be_imported_again() {
    // 往復が成立する——書いたものが読み直せなければ書き出しの意味が無い
    let path = scratch("roundtrip.json");
    let out = export_to_path(
        &one_bucket(),
        None,
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnJson,
    )
    .unwrap();
    assert!(out.bytes > 0);

    let json = std::fs::read_to_string(&path).unwrap();
    let back = game_app::iac::import::import_cfn_template(&json).expect("読み直せない");
    assert!(back.document.resources.contains(&id("Bucket1")));
    std::fs::remove_file(&path).ok();
}

#[test]
fn an_empty_destination_is_refused_without_touching_anything() {
    let err = export_to_path(&one_bucket(), None, "   ", false, ExportFormat::CfnJson).unwrap_err();
    assert_eq!(err, ExportUiError::EmptyPath);
}

#[test]
fn exporting_without_a_document_is_refused() {
    let path = scratch("nodoc.json");
    let err = export_to_path(
        &IaCState::default(),
        None,
        path.to_str().unwrap(),
        true,
        ExportFormat::CfnJson,
    )
    .unwrap_err();
    assert_eq!(err, ExportUiError::NothingToExport);
    assert!(!path.exists(), "止めたのにファイルを作った");
}

#[test]
fn a_binding_to_a_missing_resource_stops_the_export() {
    // 盤面が指しているリソースが正本に無い（docs/17 §7）。未配置（正常）と混ぜない
    let mut state = one_bucket();
    state.bindings.bind(NodeId(1), vec![id("Ghost")]).unwrap();

    let path = scratch("dangling.json");
    let err = export_to_path(
        &state,
        None,
        path.to_str().unwrap(),
        true,
        ExportFormat::CfnJson,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            ExportUiError::Blocked(ExportError::BlockedByDanglingBinding { .. })
        ),
        "{err:?}"
    );
    assert!(!path.exists(), "止めたのにファイルを作った");
}

#[test]
fn a_bad_destination_reports_where_it_failed() {
    // 書けないときは道も一緒に出す。「書けません」だけでは直しようが無い
    let err = export_to_path(
        &one_bucket(),
        None,
        "/存在しない階層/x/y.json",
        true,
        ExportFormat::CfnJson,
    )
    .unwrap_err();
    let ExportUiError::Write { path, .. } = &err else {
        panic!("{err:?}");
    };
    assert_eq!(path, "/存在しない階層/x/y.json");
    assert!(err.to_string().contains("/存在しない階層/x/y.json"));
}

// =============================================================================
// 書き出すのは正本であって盤面ではない
// =============================================================================

#[test]
fn the_board_edits_are_not_in_the_written_template() {
    // 盤面の結びだけ足しても、出るのは正本のまま。「正本に無いノード」は結べない
    // （DanglingBinding で止まる）ので、正本が1件のままであることを出力で確かめる
    let path = scratch("board-edit.json");
    let mut state = one_bucket();
    state.bindings.bind(NodeId(5), vec![]).unwrap();

    export_to_path(
        &state,
        None,
        path.to_str().unwrap(),
        true,
        ExportFormat::CfnJson,
    )
    .unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let resources = json["Resources"].as_object().unwrap();
    assert_eq!(
        resources.keys().collect::<Vec<_>>(),
        ["Bucket1"],
        "盤面の編集が正本へ混ざっている（あるいは正本が減った）"
    );
    std::fs::remove_file(&path).ok();
}

// =============================================================================
// 実経路: run_export（本番のシステム）
// =============================================================================

/// 本番の `run_export` を走らせる。純関数だけでは、`run_export` が許しの見方を変えても
/// 落ちない。
fn app_with_export(state: IaCState, input: ExportPathInput) -> bevy::prelude::App {
    use bevy::prelude::*;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(state)
        .insert_resource(input)
        .init_resource::<game_app::play::ui::windows::export::ExportState>()
        .add_systems(Update, game_app::play::ui::windows::export::run_export);
    app
}

#[test]
fn pressing_export_with_a_stale_permission_does_not_overwrite() {
    // 本命3。前の保存先で許したまま道を元テンプレートへ書き換えても、
    // 押した結果は「上書きしません」でなければならない
    let path = scratch("stale-permission.json");
    std::fs::write(&path, "もとのテンプレート").unwrap();

    let mut app = app_with_export(
        one_bucket(),
        ExportPathInput {
            format: ExportFormat::CfnJson,
            path: path.to_string_lossy().into_owned(),
            overwrite_for: Some(("/tmp/べつの-export.json".into(), ExportFormat::CfnJson)),
            requested: true,
            edited: true,
            recover_requested: false,
        },
    );
    app.update();

    let last = &app
        .world()
        .resource::<game_app::play::ui::windows::export::ExportState>()
        .0;
    assert!(
        matches!(last, Some(Err(ExportUiError::WouldOverwrite { .. }))),
        "{last:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "もとのテンプレート",
        "古い許しで上書きした"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn pressing_export_with_a_matching_permission_writes() {
    // 許しがその保存先のものなら通る（押しても何も起きない、を弾く）
    let path = scratch("fresh-permission.json");
    std::fs::write(&path, "ふるい").unwrap();
    let as_str = path.to_string_lossy().into_owned();

    let mut app = app_with_export(
        one_bucket(),
        ExportPathInput {
            format: ExportFormat::CfnJson,
            path: as_str.clone(),
            overwrite_for: Some((as_str, ExportFormat::CfnJson)),
            requested: true,
            edited: true,
            recover_requested: false,
        },
    );
    app.update();

    assert!(
        std::fs::read_to_string(&path).unwrap().contains("Bucket1"),
        "許しがあるのに書けていない"
    );
    // 要求は1回で消える——残ると毎フレーム書き続ける
    assert!(!app.world().resource::<ExportPathInput>().requested);
    std::fs::remove_file(&path).ok();
}

#[test]
fn without_a_press_nothing_is_written() {
    let path = scratch("unpressed.json");
    let mut app = app_with_export(
        one_bucket(),
        ExportPathInput {
            format: ExportFormat::CfnJson,
            path: path.to_string_lossy().into_owned(),
            ..ExportPathInput::default()
        },
    );
    app.update();

    assert!(!path.exists(), "押していないのに書いた");
    assert!(
        app.world()
            .resource::<game_app::play::ui::windows::export::ExportState>()
            .0
            .is_none()
    );
}

// =============================================================================
// セーブで省いた値は書き出しを止める（docs/17 §6.1）
// =============================================================================

fn omitted_user_data() -> OmittedForSave {
    OmittedForSave {
        logical_id: id("Instance1"),
        property: "UserData".into(),
        path: None,
        why: Sensitivity::MaySecret,
    }
}

#[test]
fn a_value_omitted_from_the_save_blocks_the_export() {
    // 本命。値を保存しない以上、ロード後に元の値は再出力できない——
    // そのまま書き出すとプロパティごと欠落したテンプレートが出る
    let mut state = one_bucket();
    state.omitted = vec![omitted_user_data()];

    let r = readiness(&state);
    assert!(!r.can_press(), "省いた値があるのに押せる: {r:?}");
    assert!(
        matches!(r, Readiness::BlockedByOmittedFromSave { .. }),
        "{r:?}"
    );
}

#[test]
fn the_omission_is_reported_separately_from_a_secret_loss() {
    // 原因が違うものを同じ箱に入れない（docs/17 §6.1）——「AWSの制約だから仕方ない」と見える
    let mut state = one_bucket();
    state.omitted = vec![omitted_user_data()];
    assert!(matches!(
        readiness(&state),
        Readiness::BlockedByOmittedFromSave { .. }
    ));

    let secret = with_secret_loss(one_bucket());
    assert!(matches!(
        readiness(&secret),
        Readiness::BlockedBySecrets { .. }
    ));
}

/// 画面のボタンを経ずに `export_to_path` を直接呼んでも止まる（docs/71 R1-4）。
/// CFn と CDK の両方で見る。
#[test]
fn a_value_omitted_from_the_save_stops_the_exporter_itself() {
    for (name, format) in [
        ("cfn", ExportFormat::CfnJson),
        ("cdk", ExportFormat::CdkTypeScript),
    ] {
        let mut state = one_bucket();
        state.omitted = vec![omitted_user_data()];
        let path = scratch(&format!("omitted-{name}.out"));

        let result = export_to_path(&state, None, path.to_str().unwrap(), true, format);

        let exists = path.exists();
        std::fs::remove_file(&path).ok();
        let err = result.expect_err(&format!("{name}: 省いた値があるのに書き出せた"));
        assert!(!exists, "{name}: 止めたのにファイルを作った");
        assert!(
            err.to_string().contains("保存時に省いた値が1件"),
            "{name}: 止めた理由が画面と違う: {err}"
        );
    }
}

#[test]
fn nothing_omitted_does_not_block() {
    let state = one_bucket();
    assert!(state.omitted.is_empty());
    assert!(readiness(&state).can_press());
}

// =============================================================================
// CDK で書き出す（docs/40 段3）
// =============================================================================

/// 形式で書くものが変わり、拡張子も変わる（docs/40 §4.2）。
/// `.json` に TypeScript を書くと次に開く道具が間違えるので、既定の保存先は形式が決める。
#[test]
fn the_default_destination_follows_the_format() {
    let src = std::path::Path::new("/tmp/two-vpcs-demo.json");
    assert_eq!(
        default_export_path(Some(src), ExportFormat::CfnJson),
        "/tmp/two-vpcs-demo-export.json"
    );
    assert_eq!(
        default_export_path(Some(src), ExportFormat::CdkTypeScript),
        "/tmp/two-vpcs-demo-export.ts"
    );
    // 取り込み元の拡張子には引きずられない
    let odd = std::path::Path::new("/tmp/x.yaml");
    assert_eq!(
        default_export_path(Some(odd), ExportFormat::CdkTypeScript),
        "/tmp/x-export.ts"
    );
}

/// CDK を選ぶと TypeScript が書かれる（docs/40 段3）。
/// クラス名は保存先の名前から作る——人が打った道はそのままでは識別子にならない。
#[test]
fn choosing_cdk_writes_typescript_named_after_the_file() {
    let path = scratch("my stack-2.ts");
    let out = export_to_path(
        &one_bucket(),
        None,
        path.to_str().unwrap(),
        true,
        ExportFormat::CdkTypeScript,
    )
    .expect("書き出せる");
    assert_eq!(out.format, ExportFormat::CdkTypeScript);
    let body = std::fs::read_to_string(&path).unwrap();
    // `my stack-2` → `MyStack2`（`iac_core::cdk::class_name_for`）
    assert!(
        body.contains("class MyStack2"),
        "保存先の名前がクラス名になっていない:\n{body}"
    );
    // JSON ではない——中身が同じなら、切り替えが効いていない
    assert!(
        !body.trim_start().starts_with('{'),
        "CDK を選んだのに JSON が書かれた:\n{body}"
    );
    assert!(out.cdk.is_some(), "CDK の報告が付いていない");
    std::fs::remove_file(&path).ok();
}

/// 止まる条件は形式によらない（docs/40 §4.1）。「CFn なら止まるが CDK なら書ける」を
/// 作らない（入口を2本にしない・docs/20 §1.3）。
#[test]
fn the_same_thing_stops_both_formats() {
    let path = scratch("blocked.ts");
    // 秘密を落としている正本は、どちらの形式でも書き出せない
    let state = with_secret_loss(one_bucket());
    for format in [ExportFormat::CfnJson, ExportFormat::CdkTypeScript] {
        let err = export_to_path(&state, None, path.to_str().unwrap(), true, format)
            .expect_err("秘密を落としているのに書き出せた");
        assert!(
            matches!(err, ExportUiError::Blocked(_)),
            "{format:?}: 止まる理由が違う: {err:?}"
        );
    }
    assert!(!path.exists(), "止まったのにファイルができている");
}

/// 出さなかったものを黙らせない（docs/40 §4.2・§3.3）。
///
/// 4種（節・総称・`DependsOn`・`readOnly`）すべてに字が在る。0件の種類は行を作らない
/// ——「0件です」を並べると本物の報告が埋もれる。
#[test]
fn the_cdk_report_says_what_it_left_out() {
    use game_app::play::ui::windows::export::cdk_notes;
    use iac_core::cdk::CdkReport;
    let id = |s: &str| iac_core::cfn::LogicalId::parse(s).unwrap();

    // 何も落としていなければ、1行も出さない
    assert!(cdk_notes(&CdkReport::default()).is_empty());

    // 4種それぞれが、単独でも字になる
    let cases: Vec<(CdkReport, &str)> = vec![
        (
            CdkReport {
                skipped_sections: vec!["Parameters".into()],
                ..Default::default()
            },
            "Parameters",
        ),
        (
            CdkReport {
                generic_resources: vec![id("X")],
                ..Default::default()
            },
            "汎用の CfnResource",
        ),
        (
            CdkReport {
                unwritable_depends_on: vec![id("Y")],
                ..Default::default()
            },
            "DependsOn",
        ),
        (
            CdkReport {
                read_only_omitted: vec![(id("Z"), "Arn".into())],
                ..Default::default()
            },
            "readOnly",
        ),
    ];
    // 循環は「出さなかった」ではなく「出したが通らない」——別の重さ
    let cyclic = CdkReport {
        cyclic_resources: vec![id("A"), id("B")],
        ..Default::default()
    };
    let notes = cdk_notes(&cyclic);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("循環参照"), "{}", notes[0]);

    for (report, want) in cases {
        let notes = cdk_notes(&report);
        assert_eq!(notes.len(), 1, "1件だけ落としたのに {notes:?}");
        assert!(
            notes[0].contains(want),
            "{want} が字に出ていない: {}",
            notes[0]
        );
    }
}

/// CDK の但し書きは、戻る道まで言う（docs/40 §4.3.1）。
///
/// 「読み戻せません」で止めると `CDK → cdk synth → CFn → ゲーム` の入口を塞ぐ。
/// 同時に「TypeScript を直接読める」とも誤解させない。画面と文書で字が割れないことまで見る。
#[test]
fn the_cdk_notice_points_at_the_way_back() {
    use game_app::play::ui::windows::export::CDK_IS_NOT_IMPORTABLE;
    assert!(
        CDK_IS_NOT_IMPORTABLE.contains("直接取り込めません"),
        "{CDK_IS_NOT_IMPORTABLE}"
    );
    // 戻る道を名指しする——無いと入口を塞ぐ
    for way in ["cdk synth", "CloudFormation"] {
        assert!(
            CDK_IS_NOT_IMPORTABLE.contains(way),
            "戻る道（{way}）を言っていない: {CDK_IS_NOT_IMPORTABLE}"
        );
    }
    // 文書と同じ字（docs/40 §4.3.1）
    let doc = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/history/40-cdk-export.md"
    ))
    .expect("docs/40");
    // 改行の折り返しは字面が違うので、印を外して1行にしてから比べる
    let flat = CDK_IS_NOT_IMPORTABLE
        .replace(['\n', ' '], "")
        .replace('※', "");
    let doc_flat = doc.replace(['\n', ' '], "").replace('※', "");
    assert!(
        doc_flat.contains(&flat),
        "docs/40 §4.3.1 と画面の字が割れている:\n  画面: {CDK_IS_NOT_IMPORTABLE}"
    );
}
