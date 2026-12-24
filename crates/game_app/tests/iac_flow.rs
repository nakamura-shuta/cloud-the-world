//! UI結線: テンプレート1本 → 盤面（docs/17 §9.1）。
//!
//! ゲームを起動せずに、取り込みの筋道と「画面に何が出るか」を固定する。判断は
//! `iac::import_pipeline` と `play::ui::windows::import::summarize` の純関数に寄せてある。

use game_app::iac::build::Layout;
use game_app::iac::import::ImportReport;
use game_app::iac::import_pipeline::Existing;
use game_app::iac::import_pipeline::{ImportFlowError, import_file, import_template};
use game_app::play::ui::windows::import::summarize;
use iac_core::cfn::LogicalId;
use sim_core::catalog::Catalog;

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn fixture_path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!(
        "{}/../../assets/fixtures/roundtrip/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
}

/// ALB → Listener → TargetGroup → EC2 2台 + 部品 + 未対応の型。
const REALISTIC: &str = r#"{"Resources":{
    "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
    "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
        "LoadBalancerArn":{"Ref":"LoadBalancer1"},
        "DefaultActions":[{"TargetGroupArn":{"Ref":"TargetGroup1"}}]}},
    "TargetGroup1":{"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{
        "Targets":[{"Id":{"Ref":"Instance1"}},{"Id":{"Ref":"Instance2"}}]}},
    "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
    "Instance2":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.small"}},
    "Policy1":{"Type":"AWS::SNS::TopicPolicy","Properties":{"PolicyDocument":{},"Topics":[]}}
}}"#;

// =============================================================================
// 筋道（C1 → C2a → C2b が1本に繋がっている）
// =============================================================================

#[test]
fn one_template_becomes_a_board_with_nodes_and_edges() {
    let out = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");

    assert_eq!(out.build.placed.len(), 3, "ALB + EC2 2台");
    assert_eq!(out.board.graph.nodes().len(), 3);
    assert_eq!(out.board.graph.edges().len(), 2, "LB → EC2 が2本");
    // 正本は全リソースを持つ（盤面に出なかったものも捨てていない）
    assert_eq!(out.document.resources.len(), 6);
    assert!(out.import.is_lossless());
}

#[test]
fn every_fixture_can_go_all_the_way_to_a_board() {
    // 取り込めるものは盤面まで行ける（途中で落ちると「読めたのに置けない」が黙って起きる）
    for name in [
        "minimal",
        "refs",
        "unknown-props",
        "defaults-omitted",
        "nested",
        "template-envelope",
        "numbers",
        "secret",
        "nested-secret",
    ] {
        let out = import_file(
            &fixture_path(name),
            &catalog(),
            BOARD,
            None,
            Existing::Replace,
            &Default::default(),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        // 置いた・すでに居た・置かなかった の合計が正本と一致する
        assert_eq!(
            out.build.accounted(),
            out.document.resources.len(),
            "{name}: どこにも入らないリソースがある"
        );
    }
}

#[test]
fn a_secret_bearing_template_still_loads_but_keeps_the_loss() {
    // 取り込みは通すが、失ったことは持ち歩く——在る間は書き出しが止まる（docs/17 §7）
    let out = import_file(
        &fixture_path("secret"),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    assert!(out.import.blocks_export(), "秘密を落としたのに記録が無い");
    assert!(!out.import.secrets_dropped.is_empty());
}

#[test]
fn a_missing_file_is_reported_with_its_path() {
    // 「読めません」だけでは、打ち間違いなのか場所違いなのか分からない
    let err = import_file(
        std::path::Path::new("/nowhere/does-not-exist.json"),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap_err();
    let ImportFlowError::Read { path, .. } = &err else {
        panic!("段が違う: {err}");
    };
    assert!(path.contains("does-not-exist.json"), "{path}");
}

#[test]
fn each_stage_reports_its_own_failure() {
    // 段ごとに人がすべきことが違うので混ぜない
    let parse = import_template(
        "{ これはJSONではない",
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap_err();
    assert!(matches!(parse, ImportFlowError::Parse(_)), "{parse}");

    // 盤面に入りきらない（C2b）
    let tiny = Layout {
        width: 1,
        height: 1,
    };
    let build = import_template(
        REALISTIC,
        &catalog(),
        tiny,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap_err();
    assert!(matches!(build, ImportFlowError::Build(_)), "{build}");

    // 別プロバイダのカタログ（C2a）
    let mut foreign = catalog();
    foreign.provider = "gcp".into();
    let plan = import_template(
        REALISTIC,
        &foreign,
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap_err();
    assert!(matches!(plan, ImportFlowError::Plan(_)), "{plan}");
}

#[test]
fn a_failure_produces_nothing_at_all() {
    // 途中で失敗したら盤面も正本も返さない。呼び側は前の状態を保てる
    let tiny = Layout {
        width: 1,
        height: 1,
    };
    assert!(
        import_template(
            REALISTIC,
            &catalog(),
            tiny,
            None,
            Existing::Replace,
            &Default::default()
        )
        .is_err()
    );
}

// =============================================================================
// 画面に何が出るか
// =============================================================================

/// 節どうしの egui ID が衝突しない。ID は見出しを塩にしているので、見出しが互いに違うことが
/// 条件になる（行数で作ると、同じ行数の節どうしで「widget ID」の衝突が出る）。
#[test]
fn no_two_sections_share_a_heading() {
    let out = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let sections = summarize(&out.build, &out.import, None);

    // 同じ行数の節が実際にあることを先に確かめる——無ければこの検査は無意味
    let counts: Vec<usize> = sections.iter().map(|(_, lines)| lines.len()).collect();
    let mut sorted = counts.clone();
    sorted.sort_unstable();
    let before = sorted.len();
    sorted.dedup();
    assert!(
        sorted.len() < before,
        "行数が重なる節が無いので、この検査が衝突を捕まえられない: {counts:?}"
    );

    let mut heads: Vec<&str> = sections.iter().map(|(h, _)| h.as_str()).collect();
    let total = heads.len();
    heads.sort_unstable();
    heads.dedup();
    assert_eq!(heads.len(), total, "見出しが重複している: {heads:?}");
}

#[test]
fn the_summary_shows_what_was_placed_and_what_was_not() {
    let out = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let sections = summarize(&out.build, &out.import, None);
    let heads: Vec<&str> = sections.iter().map(|(h, _)| h.as_str()).collect();

    assert!(
        heads.iter().any(|h| h.starts_with("盤面に置いた 3件")),
        "{heads:?}"
    );
    assert!(
        heads.iter().any(|h| h.starts_with("盤面に出なかった 3件")),
        "Listener1 / TargetGroup1 / Topic1: {heads:?}"
    );
    assert!(
        heads
            .iter()
            .any(|h| h.starts_with("参照から辿って引いた線 2本")),
        "{heads:?}"
    );
}

#[test]
fn the_summary_says_why_a_line_exists() {
    // なぜ繋がっているかを出せないと、勝手に線が引かれたようにしか見えない
    let out = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let sections = summarize(&out.build, &out.import, None);
    let lines = &sections
        .iter()
        .find(|(h, _)| h.starts_with("参照から辿って引いた線"))
        .expect("線の節がある")
        .1;
    assert!(
        lines.iter().all(|l| l.contains("Listener1 → TargetGroup1")),
        "経由が出ていない: {lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("Instance1")));
}

#[test]
fn an_empty_section_is_not_shown_at_all() {
    // 「引けなかった線: 0本」を毎回出すと、本当に出たときに埋もれる
    let out = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let sections = summarize(&out.build, &out.import, None);
    assert!(sections.iter().all(|(_, lines)| !lines.is_empty()));
    assert!(
        !sections.iter().any(|(h, _)| h.contains("引けなかった")),
        "何も引けなかったわけではないのに出ている"
    );
    assert!(!sections.iter().any(|(h, _)| h.contains("機密値")));
}

#[test]
fn a_dropped_secret_is_shown_with_the_export_consequence() {
    // 落としたことだけでなく、その先で何が起きるかを出す
    let out = import_file(
        &fixture_path("secret"),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let sections = summarize(&out.build, &out.import, None);
    let (head, lines) = sections
        .iter()
        .find(|(h, _)| h.contains("機密値"))
        .expect("秘密の節がある");
    assert!(head.contains("書き出せなくなります"), "{head}");
    assert!(!lines.is_empty(), "どのプロパティかを出していない");
}

#[test]
fn a_cross_region_line_tells_the_player_what_to_do() {
    // 「跨ぎます」だけでは次の手が分からない
    let first = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        Some("ap-northeast-1"),
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let moved = first.board.bindings.owner_of(&id("Instance1")).unwrap();
    let mut board = first.board.clone();
    board.graph.set_region(moved, Some("eu-central-1".into()));
    let lb = board.bindings.owner_of(&id("LoadBalancer1")).unwrap();
    board.graph.disconnect(lb, moved);

    // 同じ正本をもう一度、引っ越し済みの盤面へ
    let catalog = catalog();
    let plan = iac_core::plan_import(&first.document.resources, &catalog).unwrap();
    let again = game_app::iac::build::build_board(
        &plan,
        &first.document,
        &board,
        BOARD,
        game_app::iac::build::WiringPolicy {
            catalog: &catalog,
            default_region: Some("ap-northeast-1"),
        },
        &Default::default(),
    )
    .unwrap();

    let sections = summarize(&again.report, &ImportReport::default(), None);
    let lines = &sections
        .iter()
        .find(|(h, _)| h.contains("引けなかった"))
        .expect("引けなかった節がある")
        .1;
    assert!(
        lines
            .iter()
            .any(|l| l.contains("引っ越しを戻すとつながります")),
        "次の手が書かれていない: {lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("eu-central-1")));
}

#[test]
fn a_template_with_no_resources_at_all_summarizes_to_nothing() {
    // 空でも落ちない。「リソースがありませんでした」と出すのは画面側の判断
    let out = import_template(
        r#"{"Resources":{}}"#,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    assert!(summarize(&out.build, &out.import, None).is_empty());
    assert_eq!(out.board.graph.nodes().len(), 0);
}

// =============================================================================
// 既存の構成へ足す（docs/17 §9.5）
// =============================================================================

const SECOND: &str = r#"{"Resources":{
    "Bucket9": {"Type":"AWS::S3::Bucket","Properties":{"BucketName":"logs"}}
}}"#;

#[test]
fn a_second_template_can_be_added_to_the_board() {
    // 本命: 置き換えずに2つ目を足せる
    let first = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let before = first.board.graph.nodes().len();

    let second = import_template(
        SECOND,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap();

    // 元のノードが残っている（置き換わっていない）
    assert!(
        second.board.graph.nodes().len() > before,
        "{} → {}",
        before,
        second.board.graph.nodes().len()
    );
    assert!(second.document.resources.contains(&id("Bucket9")));
    let merge = second.merge.expect("足した結果が無い");
    assert_eq!(merge.added, [id("Bucket9")]);
    // 既存のぶんは `already_placed` に来る（C2b の契約）
    assert!(
        !second.build.already_placed.is_empty(),
        "既存が置き直されている: {:?}",
        second.build
    );
}

#[test]
fn adding_the_same_template_twice_changes_nothing() {
    // 同じファイルを2度落とす操作は自然。盤面が増えないこと
    let first = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let again = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap();

    assert_eq!(
        again.board.graph.nodes().len(),
        first.board.graph.nodes().len()
    );
    assert!(again.build.placed.is_empty(), "{:?}", again.build.placed);
    assert!(again.merge.expect("結果が無い").added.is_empty());
}

#[test]
fn a_colliding_template_leaves_the_board_untouched() {
    // 足せないと分かった時点で盤面には何も起きていない
    let first = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let clash = r#"{"Resources":{
        "Instance1": {"Type":"AWS::S3::Bucket","Properties":{"BucketName":"べつもの"}}
    }}"#;

    let err = import_template(
        clash,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ImportFlowError::Merge(_)), "{err:?}");
    // 段が分かる言い方（読めない・組めないと混ぜない）
    assert!(err.to_string().contains("足せません"), "{err}");
}

#[test]
fn the_summary_says_what_was_added_and_what_was_already_there() {
    let first = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let second = import_template(
        SECOND,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap();

    let sections = summarize(&second.build, &second.import, second.merge.as_ref());
    let heads: Vec<&str> = sections.iter().map(|(h, _)| h.as_str()).collect();
    assert!(
        heads.iter().any(|h| h.starts_with("設計図へ足した 1件")),
        "{heads:?}"
    );
    // 見出しは互いに違う（egui の ID 衝突を防ぐ条件）
    let mut sorted = heads.clone();
    sorted.sort_unstable();
    let total = sorted.len();
    sorted.dedup();
    assert_eq!(sorted.len(), total, "見出しが重複: {heads:?}");
}

#[test]
fn replacing_reports_no_merge() {
    // 置き換えたのに「足した」と出ては困る
    let out = import_template(
        REALISTIC,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    assert!(out.merge.is_none());
}

// =============================================================================
// 足しても損失の記録が消えない
// =============================================================================

/// 秘密（`MasterUserPassword`）を含むテンプレート。
const WITH_SECRET: &str = r#"{"Resources":{
    "Db1": {"Type":"AWS::RDS::DBInstance","Properties":{
        "DBInstanceClass":"db.t3.micro",
        "MasterUserPassword":"ひみつ"
    }}
}}"#;

/// 秘密を含まないテンプレート。
const WITHOUT_SECRET: &str = r#"{"Resources":{
    "Bucket9": {"Type":"AWS::S3::Bucket","Properties":{"BucketName":"logs"}}
}}"#;

#[test]
fn adding_a_clean_template_does_not_erase_the_earlier_loss() {
    // 本命: 秘密を含む A の後に安全な B を足しても、A で失った秘密の記録が消えず、書き出しは止まったまま
    let first = import_template(
        WITH_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    assert!(first.import.blocks_export(), "前提: Aで秘密を落としている");

    let second = import_template(
        WITHOUT_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap();

    assert!(
        second.import.blocks_export(),
        "安全なテンプレートを足したら書き出せるようになった: {:?}",
        second.import
    );
    assert_eq!(second.import.secrets_dropped.len(), 1);
    assert_eq!(
        second.import.secrets_dropped[0].property,
        "MasterUserPassword"
    );
}

#[test]
fn adding_the_same_secret_template_twice_does_not_duplicate_the_loss() {
    // 同じ行が2つ出ると「2件失った」と読める
    let first = import_template(
        WITH_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let again = import_template(
        WITH_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap();
    assert_eq!(again.import.secrets_dropped.len(), 1, "{:?}", again.import);
}

#[test]
fn adding_a_second_secret_template_reports_both() {
    // 別の秘密は足される（重複排除で消えない）
    let other_secret = r#"{"Resources":{
        "Db2": {"Type":"AWS::RDS::DBInstance","Properties":{
            "DBInstanceClass":"db.t3.micro",
            "MasterUserPassword":"べつのひみつ"
        }}
    }}"#;
    let first = import_template(
        WITH_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    let second = import_template(
        other_secret,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &first.document,
            board: &first.board,
            losses: &first.import,
        },
        &Default::default(),
    )
    .unwrap();
    assert_eq!(
        second.import.secrets_dropped.len(),
        2,
        "{:?}",
        second.import
    );
}

#[test]
fn replacing_does_forget_the_earlier_loss() {
    // 置き換えは忘れてよい——前の正本ごと捨てる
    let first = import_template(
        WITH_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    assert!(first.import.blocks_export());

    let replaced = import_template(
        WITHOUT_SECRET,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .unwrap();
    assert!(
        !replaced.import.blocks_export(),
        "置き換えたのに前の損失が残っている"
    );
}
