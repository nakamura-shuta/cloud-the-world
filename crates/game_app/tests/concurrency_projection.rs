//! 台帳の値 → `Node` の上限 → シムの結果（docs/19 §7・手順3）。
//!
//! 「純関数はあるが本番が呼んでいない」を防ぐため、取り込みと編集の本番の道を通して、
//! 最後にシムの数字が変わることまで見る（射影だけの単体試験では、呼ばれていない実装が通る）。

use game_app::iac::build::Layout;
use game_app::iac::import_pipeline::{Existing, import_template};
use game_app::iac::projection::{
    Projected, UnresolvedReason, apply_document_to_board, apply_reserved_concurrency,
    project_reserved_concurrency,
};
use game_app::play::project::edit::{Committed, EditAction, apply_action};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use sim_core::catalog::Catalog;
use sim_core::{Mission, Simulation};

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

/// Lambda 1つだけのテンプレート。`reserved` を書くとその値が入る。
fn template(reserved: Option<&str>) -> String {
    let props = match reserved {
        Some(v) => format!(r#","ReservedConcurrentExecutions":{v}"#),
        None => String::new(),
    };
    format!(
        r#"{{"Resources":{{
            "Fn1":{{"Type":"AWS::Lambda::Function","Properties":{{
                "MemorySize":128,"Handler":"index.handler","Role":"arn:aws:iam::1:role/r",
                "Runtime":"python3.12"{props}}}}}}}}}"#
    )
}

/// 枠を絞ったミッション（教材ミッションの形）。
fn tight_mission(rps: f64, region: &str, quota: u32) -> Mission {
    let ron = format!(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           regions: ["{region}"],
           account_concurrency: {{"{region}": {quota}}},
           demand: [(t_min: 0, rps: {rps})],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#
    );
    Mission::from_ron(&ron).expect("ミッションが読める")
}

// =============================================================================
// 契約1: 射影は3つの事実を分ける（`Option<u32>` へ潰さない）
// =============================================================================

fn bag(value: CfnValue) -> PropertyBag {
    PropertyBag::from([("ReservedConcurrentExecutions".to_string(), value)])
}

#[test]
fn an_absent_property_is_unreserved_and_a_zero_is_not_the_same_thing() {
    assert_eq!(
        project_reserved_concurrency(None),
        Projected::Unreserved,
        "`Properties` が無いのに予約と読んでいる"
    );
    assert_eq!(
        project_reserved_concurrency(Some(&PropertyBag::new())),
        Projected::Unreserved,
        "キーが無いのに予約と読んでいる"
    );
    // 0 は「未設定」ではない——実物の「関数を止める」操作
    assert_eq!(
        project_reserved_concurrency(Some(&bag(CfnValue::num("0").unwrap()))),
        Projected::Reserved(0),
        "0 を未予約へ潰している（関数を止める操作が消える）"
    );
    assert_eq!(
        project_reserved_concurrency(Some(&bag(CfnValue::num("10").unwrap()))),
        Projected::Reserved(10)
    );
    assert_eq!(
        project_reserved_concurrency(Some(&bag(CfnValue::num("4294967295").unwrap()))),
        Projected::Reserved(u32::MAX),
        "u32 の上限が読めない"
    );
}

#[test]
fn a_reference_or_a_bad_value_is_unresolved_not_a_silent_default() {
    // 参照式——値はテンプレートのパラメータ次第。展開しない
    assert_eq!(
        project_reserved_concurrency(Some(&bag(CfnValue::reference("Param").unwrap()))),
        Projected::Unresolved(UnresolvedReason::Expression),
        "参照式を黙って未予約へ倒している"
    );
    // 負・小数・範囲外は丸めない
    for raw in ["-1", "1.5", "4294967296"] {
        assert_eq!(
            project_reserved_concurrency(Some(&bag(CfnValue::num(raw).unwrap()))),
            Projected::Unresolved(UnresolvedReason::NotACount { raw: raw.into() }),
            "{raw} を丸めて受け取っている"
        );
    }
    // 数でない書き方
    assert!(
        matches!(
            project_reserved_concurrency(Some(&bag(CfnValue::Str("10".into())))),
            Projected::Unresolved(UnresolvedReason::NotANumber { .. })
        ),
        "文字列の \"10\" を数として読んでいる"
    );
}

/// 射影できなかったことが画面まで届く（黙って未予約にしない）。
#[test]
fn an_unresolved_reservation_is_reported_with_a_reason() {
    let out = import_template(
        &template(Some(r#"{"Ref":"Cap"}"#)),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    assert!(
        !out.reservations.is_empty(),
        "参照式が黙って未予約になっている（報告が空）"
    );
    let line = out.reservations.lines().join("\n");
    assert!(
        line.contains("Fn1") && line.contains("効いていません"),
        "理由が画面に出る形になっていない: {line}"
    );
    // 正本は保持したまま——往復で失われない
    let value = out
        .document
        .resources
        .get(&id("Fn1"))
        .and_then(|r| r.properties.as_ref())
        .and_then(|p| p.get("ReservedConcurrentExecutions"));
    assert!(
        matches!(value, Some(CfnValue::Expr(_))),
        "正本から参照式が消えている: {value:?}"
    );
}

// =============================================================================
// 契約3-1: 取り込んだ値がシムの結果まで届く
// =============================================================================

/// 取り込み → 盤面 → シム。本番の道（`import_template`）を通す。
fn served_after_import(reserved: Option<&str>, quota: u32) -> (f64, f64) {
    let out = import_template(
        &template(reserved),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    // 需要を入れる入口。ALBは取り込みに含めず、盤面側で足して繋ぐ
    let lambda = graph.nodes()[0].id;
    let alb = graph.add_node(sim_core::catalog::ServiceRef::new("alb", "default"));
    graph.connect(alb, lambda);
    let mut sim = Simulation::new(
        tight_mission(300.0, "ap-northeast-1", quota),
        catalog(),
        graph,
    );
    let r = sim.tick();
    (r.served_rps, r.demand_rps)
}

#[test]
fn an_imported_reservation_changes_what_the_sim_serves() {
    // 枠15スロット（=333rps相当）。予約なしなら需要300は通る
    let (free, demand) = served_after_import(None, 15);
    assert!(
        (free - demand).abs() < 1e-6,
        "前提: 予約なしでも絞られている（served={free} demand={demand}）"
    );
    // 予約9スロット → 200rps で頭打ち（9 / 0.045）
    let (capped, _) = served_after_import(Some("9"), 15);
    assert!(
        (capped - 9.0 / 0.045).abs() < 1e-6,
        "取り込んだ予約がシムに届いていない: served={capped}（200rpsのはず）"
    );
    // 0 は止める
    let (stopped, _) = served_after_import(Some("0"), 15);
    assert_eq!(stopped, 0.0, "予約0なのに捌けている: served={stopped}");
}

// =============================================================================
// 契約3-1: 編集した値も同じ道でシムまで届く
// =============================================================================

/// 画面と同じ手順（`apply_action` → `apply_document_to_board`。本番は `play::project::apply_edits`）を通す。
#[test]
fn an_edited_reservation_reaches_the_board_through_the_same_path() {
    let mut out = import_template(
        &template(None),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let lambda = out.board.graph.nodes()[0].id;
    assert_eq!(
        out.board.graph.node(lambda).unwrap().reserved_concurrency,
        None,
        "前提: 最初から予約が入っている"
    );

    // 画面で 9 を入れて確定したときと同じ操作
    let action = EditAction::Commit {
        logical_id: id("Fn1"),
        property: "ReservedConcurrentExecutions",
        committed: Committed::Set(CfnValue::num("9").unwrap()),
        // 建物の絵は変わらない——`replan` にぶら下げると永久に届かない
        replan: false,
    };
    assert!(
        apply_action(&mut out.document, action),
        "前提: 正本へ書けている"
    );
    let report = apply_document_to_board(
        &out.document,
        &catalog(),
        &out.board.bindings,
        &Default::default(),
        &mut out.board.graph,
    );
    assert!(report.is_empty(), "整数を射影できていない: {report:?}");
    assert_eq!(
        out.board.graph.node(lambda).unwrap().reserved_concurrency,
        Some(9),
        "編集した予約が盤面へ届いていない"
    );

    // 消したら未予約へ戻る（設定と解除を別の道にしない）
    let cleared = EditAction::Clear {
        logical_id: id("Fn1"),
        property: "ReservedConcurrentExecutions",
        replan: false,
    };
    apply_action(&mut out.document, cleared);
    let report = apply_document_to_board(
        &out.document,
        &catalog(),
        &out.board.bindings,
        &Default::default(),
        &mut out.board.graph,
    );
    assert!(report.is_empty());
    assert_eq!(
        out.board.graph.node(lambda).unwrap().reserved_concurrency,
        None,
        "消したのに枠を取り置いたまま"
    );
}

/// Lambda 以外へ結び替えたら枠は消える（前の値を残さない）。
#[test]
fn replacing_the_function_with_another_service_drops_the_reservation() {
    let mut out = import_template(
        &template(Some("9")),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let lambda = out.board.graph.nodes()[0].id;
    assert_eq!(
        out.board.graph.node(lambda).unwrap().reserved_concurrency,
        Some(9)
    );
    // 正本のリソース型を差し替える（＝もう Lambda ではない）
    out.document.resources.get_mut(&id("Fn1")).unwrap().cfn_type = "AWS::SQS::Queue".into();
    let report =
        apply_reserved_concurrency(&out.document, &out.board.bindings, &mut out.board.graph);
    assert!(report.is_empty());
    assert_eq!(
        out.board.graph.node(lambda).unwrap().reserved_concurrency,
        None,
        "Lambda でなくなったのに枠が残っている"
    );
}

// =============================================================================
// 契約3-3: ゲームの都合で絞った枠を、実物の数だと誤解させない
// =============================================================================

/// 絞ったときだけ但し書きを出す（docs/19 §9）。
///
/// 既定どおり（AWS と同じ1000）のときに出しても情報が無い——出ていること自体が合図になる形にする。
#[test]
fn the_badge_says_the_account_quota_only_when_the_scenario_tightened_it() {
    let region = "ap-northeast-1";
    let tightened = game_app::play::ui::hud::region_badge_lines(
        &catalog(),
        region,
        &[region],
        false,
        &tight_mission(100.0, region, 12),
    );
    let account: Vec<&String> = tightened
        .iter()
        .filter(|l| l.starts_with("ACCOUNT"))
        .collect();
    assert_eq!(
        account.len(),
        1,
        "絞ってあるのに枠が出ていない: {tightened:?}"
    );
    assert!(
        account[0].contains("12") && account[0].contains("1000"),
        "ゲームの数と実物の既定が並んでいない: {}",
        account[0]
    );

    // 既定どおり（1000）なら出さない
    let default_quota = game_app::play::ui::hud::region_badge_lines(
        &catalog(),
        region,
        &[region],
        false,
        &tight_mission(100.0, region, 1000),
    );
    assert!(
        !default_quota.iter().any(|l| l.starts_with("ACCOUNT")),
        "既定どおりなのに但し書きが出ている: {default_quota:?}"
    );
}

// =============================================================================
// 復元の入口
// =============================================================================

/// 保存して戻したら射影が外れていた、を防ぐ。
///
/// `SandboxSave` は `reserved_concurrency` を持たない（同じ事実を正本と2箇所に持つと片方だけ
/// 古くなる）。代わりに復元後に射影し直す必要がある。`play::project::apply_load` がやっている
/// ことを、ここでは同じ順に手で行う。
fn capture_and_restore(
    document: &iac_core::model::IaCDocument,
    board: &game_app::board::Board,
) -> (
    sim_core::Graph,
    game_app::iac::projection::ReservationReport,
) {
    let city = game_app::play::design::city::CityGraph {
        graph: board.graph.clone(),
        pos: board.positions.iter().map(|(k, v)| (*k, *v)).collect(),
        change_count: 0,
        default_region: None,
    };
    let save = game_app::persistence::sandbox::capture(
        &city,
        Some(document),
        &board.bindings,
        &Default::default(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");
    let restored = game_app::persistence::sandbox::restore(&save).expect("復元できる");
    // ここが `apply_load` と同じ手順——正本と対応表から射影し直す
    let mut graph = restored.city.graph;
    let report = apply_document_to_board(
        &restored.document.expect("正本がある"),
        &catalog(),
        &restored.bindings,
        &Default::default(),
        &mut graph,
    );
    (graph, report)
}

#[test]
fn a_reservation_of_zero_survives_a_save_and_restore() {
    let out = import_template(
        &template(Some("0")),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let lambda = out.board.graph.nodes()[0].id;
    assert_eq!(
        out.board.graph.node(lambda).unwrap().reserved_concurrency,
        Some(0),
        "前提: 取り込みで 0 が入っている"
    );

    let (graph, report) = capture_and_restore(&out.document, &out.board);
    assert_eq!(
        graph.node(lambda).unwrap().reserved_concurrency,
        Some(0),
        "出入りしただけで 0 が未予約へ戻っている（射影の入口が復元に無い）"
    );
    assert!(report.is_empty(), "0 は解決できるはず: {report:?}");
}

#[test]
fn an_unresolvable_reservation_still_reports_after_a_save_and_restore() {
    let out = import_template(
        &template(Some(r#"{"Ref":"Cap"}"#)),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let lambda = out.board.graph.nodes()[0].id;

    let (graph, report) = capture_and_restore(&out.document, &out.board);
    assert_eq!(
        graph.node(lambda).unwrap().reserved_concurrency,
        None,
        "参照式は上限にならない（未予約として動く）"
    );
    assert!(
        !report.is_empty(),
        "出入りしたら『シムに効いていません』の報告が消えている"
    );
}

// =============================================================================
// Provisioned Concurrency の射影（docs/21 §2.5・受入6/10/11）
// =============================================================================

/// `Function` ＋ Alias（Provisioned 付き）のテンプレート。
fn template_with_alias(provisioned: Option<u32>, extra: &str) -> String {
    let config = match provisioned {
        Some(n) => {
            format!(r#","ProvisionedConcurrencyConfig":{{"ProvisionedConcurrentExecutions":{n}}}"#)
        }
        None => String::new(),
    };
    let alias = format!(
        r#"{{"Type":"AWS::Lambda::Alias","Properties":{{
                "FunctionName":{{"Ref":"Fn1"}},"FunctionVersion":"1","Name":"live"{config}}}}}"#
    );
    template_with_alias_body(&alias, extra)
}

/// `Alias1` の中身をそのまま差し込む（読めない書き方を試すため）。
fn template_with_alias_body(alias: &str, extra: &str) -> String {
    format!(
        r#"{{"Resources":{{
            "Fn1":{{"Type":"AWS::Lambda::Function","Properties":{{
                "MemorySize":128,"Handler":"index.handler","Role":"arn:aws:iam::1:role/r",
                "Runtime":"python3.12"}}}},
            "Alias1":{alias}
            {extra}}}}}"#
    )
}

/// Alias の Provisioned が盤面へ届く（受入6）。
#[test]
fn provisioned_on_a_single_alias_reaches_the_board() {
    let out = import_template(
        &template_with_alias(Some(20), ""),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    assert!(report.is_empty(), "射影できていない: {report:?}");
    let lambda = graph.nodes()[0].id;
    assert_eq!(
        graph.node(lambda).unwrap().provisioned_concurrency,
        Some(20),
        "Alias の Provisioned が届いていない"
    );
}

/// Qualifier が複数あると `Unresolved`（受入10）。止めない。
#[test]
fn several_qualifiers_are_reported_as_unresolved_without_stopping() {
    let second = r#","Alias2":{"Type":"AWS::Lambda::Alias","Properties":{
        "FunctionName":{"Ref":"Fn1"},"FunctionVersion":"2","Name":"beta",
        "ProvisionedConcurrencyConfig":{"ProvisionedConcurrentExecutions":5}}}"#;
    let out = import_template(
        &template_with_alias(Some(20), second),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    assert!(
        !report.is_empty(),
        "どれに効くか決められないのに黙って射影している"
    );
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("2個") || lines.contains("決められない"),
        "理由が読めない: {lines}"
    );
    let lambda = graph.nodes()[0].id;
    assert_eq!(
        graph.node(lambda).unwrap().provisioned_concurrency,
        None,
        "決められないのに数を作っている"
    );
    // 正本は保持したまま（止めない）
    assert!(
        out.document
            .resources
            .get(&id("Alias1"))
            .and_then(|r| r.props())
            .and_then(|b| b.get("ProvisionedConcurrencyConfig"))
            .is_some(),
        "正本から設定が消えている"
    );
}

/// どの Qualifier へ届く呼び出しか判定できないときは `Unresolved`（受入11）。
///
/// `$LATEST` 宛てと決めつけない——`AWS::Lambda::Permission` の `FunctionName` のように、
/// 呼び出しの流量ではない参照が普通に在る。シムは「どのリソースが流量源か」を持たないので、
/// 判定できないことをそのまま言う。
#[test]
fn an_invocation_whose_qualifier_cannot_be_determined_is_reported_as_unresolved() {
    // Function を直に指す参照（これだけでは到着かどうか分からない）
    let latest = r#","Esm1":{"Type":"AWS::Lambda::EventSourceMapping","Properties":{
        "FunctionName":{"Ref":"Fn1"},"EventSourceArn":"arn:aws:sqs:ap-northeast-1:1:q"}}"#;
    let out = import_template(
        &template_with_alias(Some(20), latest),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("判定できない"),
        "判定できないことを報告していない: {lines}"
    );
    // `$LATEST` と断定しない——推測を事実として出さない
    assert!(
        !lines.contains("$LATEST"),
        "到着とは限らない参照を $LATEST 宛てと断定している: {lines}"
    );
    // どの設定の話かが分かる（`ReservedConcurrentExecutions` と取り違えない）
    assert!(
        lines.contains("ProvisionedConcurrentExecutions"),
        "PC由来なのに別のプロパティ名で報告している: {lines}"
    );
    let lambda = graph.nodes()[0].id;
    assert_eq!(
        graph.node(lambda).unwrap().provisioned_concurrency,
        None,
        "効かないのに効くことにしている"
    );
}

/// ゲーム内で置いた Lambda には設定できない（docs/21 §2.5 A案）。
///
/// Alias も Version も無いので射影する先が無い。報告も出さない（設定していないだけで、何も壊れていない）。
#[test]
fn a_lambda_created_in_game_has_no_provisioned_concurrency() {
    let out = import_template(
        &template(None),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    assert!(
        report.is_empty(),
        "何も設定していないのに報告が出ている: {report:?}"
    );
    assert_eq!(graph.nodes()[0].provisioned_concurrency, None);
}

/// `Alias` / `Version` 以外に書かれた設定は読まない（docs/21 §2.5）。
///
/// 実物では `Function` 直下にもほかのリソースにも `ProvisionedConcurrencyConfig` は無い。
/// 実物に無い形を読むと、書き出したテンプレートが通らないのにゲームだけ効く（C案を却下した理由）。
#[test]
fn a_provisioned_config_on_a_non_qualifier_resource_is_ignored() {
    // `Function` を直に指すリソース（EventSourceMapping）に、実物には無い設定を書いても読まない
    let bogus = r#","Esm1":{"Type":"AWS::Lambda::EventSourceMapping","Properties":{
        "FunctionName":{"Ref":"Fn1"},"EventSourceArn":"arn:aws:sqs:ap-northeast-1:1:q",
        "ProvisionedConcurrencyConfig":{"ProvisionedConcurrentExecutions":77}}}"#;
    let out = import_template(
        &template_with_alias(None, bogus),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    let lambda = graph.nodes()[0].id;
    assert_eq!(
        graph.node(lambda).unwrap().provisioned_concurrency,
        None,
        "Alias / Version 以外に書かれた設定を読んでいる（実物に無い形）"
    );
    assert!(
        report.is_empty(),
        "読まないと決めたものを Unresolved として報告している: {report:?}"
    );
}

/// 読めない Provisioned を黙って消さない。
///
/// `None` は「設定が無い」だけであるべき——値は在るのに読めない場合を同じ扱いにすると、
/// 「設定なし」と見分けが付かず報告も出ない。
#[test]
fn an_unreadable_provisioned_value_is_reported_not_swallowed() {
    for (raw, want) in [
        (r#"{"Ref":"Cap"}"#, "参照式"),
        ("-1", "並行実行数にできない値"),
    ] {
        let body = format!(
            r#"{{"Type":"AWS::Lambda::Alias","Properties":{{
                "FunctionName":{{"Ref":"Fn1"}},"FunctionVersion":"1","Name":"live",
                "ProvisionedConcurrencyConfig":{{"ProvisionedConcurrentExecutions":{raw}}}}}}}"#
        );
        let tpl = template_with_alias_body(&body, "");
        let out = import_template(
            &tpl,
            &catalog(),
            BOARD,
            None,
            Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");
        let mut graph = out.board.graph;
        let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
        let lines = report.lines().join("\n");
        assert!(
            lines.contains(want),
            "{raw} が黙って消えている（報告: {lines:?}）"
        );
        assert!(
            lines.contains("ProvisionedConcurrentExecutions"),
            "{raw} の報告が別のプロパティ名になっている: {lines}"
        );
        let lambda = graph.nodes()[0].id;
        assert_eq!(
            graph.node(lambda).unwrap().provisioned_concurrency,
            None,
            "{raw} から数を作っている"
        );
    }
}

/// `ProvisionedConcurrentExecutions: 0` を取り込むと、tick 前検査で止まる。
///
/// 実物の最小は 1。0 を通すと「設定済みだが効果も課金も0」が黙って成立する。
/// `ReservedConcurrentExecutions: 0` とは別物——あちらは有効な設定なので止めてはいけない。
#[test]
fn a_provisioned_zero_stops_the_run_before_the_first_tick() {
    let out = import_template(
        &template_with_alias(Some(0), ""),
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    assert!(
        report.is_empty(),
        "0 は読める値なので射影の報告は出ない: {report:?}"
    );

    let sim = Simulation::new(
        tight_mission(100.0, "ap-northeast-1", 1000),
        catalog(),
        graph,
    );
    let problems = sim.reservation_problems();
    assert!(
        !problems.is_empty(),
        "Provisioned 0 のまま走れてしまう（効果も課金も0の設定が黙って通る）"
    );
    let text = problems
        .iter()
        .map(std::string::ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("0"), "理由に0が出ていない: {text}");
}

// =============================================================================
// Timeout / EphemeralStorage の射影（docs/22 §4.1・§2.3）
// =============================================================================

fn lambda_with(props: &str) -> String {
    format!(
        r#"{{"Resources":{{"Fn1":{{"Type":"AWS::Lambda::Function","Properties":{{
            "MemorySize":128,"Handler":"index.handler","Role":"arn:aws:iam::1:role/r",
            "Runtime":"python3.12"{props}}}}}}}}}"#
    )
}

fn project(
    json: &str,
) -> (
    sim_core::Graph,
    game_app::iac::projection::ReservationReport,
) {
    let out = import_template(
        json,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    (graph, report)
}

/// 未指定なら、導出のときだけ実物の既定3秒（docs/22 §4.1）。
///
/// 正本へは書き足さない——書き足すと取り込んだテンプレートを黙って書き換える。
#[test]
fn an_absent_timeout_derives_the_real_default_without_writing_it_back() {
    let json = lambda_with("");
    let out = import_template(
        &json,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_reserved_concurrency(&out.document, &out.board.bindings, &mut graph);
    assert!(report.is_empty(), "未指定は報告しない: {report:?}");
    assert_eq!(
        graph.nodes()[0].timeout_sec,
        Some(3.0),
        "導出の既定3秒が当たっていない"
    );
    // 正本は触らない
    assert!(
        out.document
            .resources
            .get(&id("Fn1"))
            .and_then(|r| r.props())
            .and_then(|b| b.get("Timeout"))
            .is_none(),
        "未指定の既定値を正本へ書き足している"
    );
}

/// `1..=900` の整数はそのまま使う。
#[test]
fn a_valid_timeout_is_projected_as_is() {
    let (graph, report) = project(&lambda_with(r#","Timeout":30"#));
    assert!(report.is_empty());
    assert_eq!(graph.nodes()[0].timeout_sec, Some(30.0));
}

/// 読めない値は `Unresolved` で、「効かない」側へ倒す（docs/22 §4.1）。
///
/// 値が決まらないのに失敗させると、盤面が嘘の理由で詰まる。
#[test]
fn an_unreadable_timeout_is_reported_and_does_not_fail_calls() {
    for props in [
        r#","Timeout":{"Ref":"T"}"#,
        r#","Timeout":0"#,
        r#","Timeout":901"#,
        r#","Timeout":1.5"#,
        r#","Timeout":-1"#,
    ] {
        let (graph, report) = project(&lambda_with(props));
        assert!(!report.is_empty(), "{props}: 読めない値を黙って使っている");
        assert_eq!(
            graph.nodes()[0].timeout_sec,
            None,
            "{props}: 上限なしへ倒していない（嘘の理由で失敗させる）"
        );
        let lines = report.lines().join("\n");
        assert!(
            lines.contains("Timeout"),
            "{props}: どの設定か分からない: {lines}"
        );
    }
}

/// `/tmp` の容量が盤面へ届く（docs/22 §2.3）。境界値も見る。
#[test]
fn the_ephemeral_storage_size_reaches_the_board() {
    let (graph, _) = project(&lambda_with(r#","EphemeralStorage":{"Size":2048}"#));
    assert_eq!(graph.nodes()[0].ephemeral_storage_mb, Some(2048));
    // 未指定だけが既定（＝追加課金なし）
    let (plain, report) = project(&lambda_with(""));
    assert_eq!(plain.nodes()[0].ephemeral_storage_mb, None);
    assert!(report.is_empty(), "未指定で報告が出ている: {report:?}");

    // 境界は通る（実物は 512〜10,240 MB）
    for mb in [512u32, 10_240] {
        let (g, r) = project(&lambda_with(&format!(
            r#","EphemeralStorage":{{"Size":{mb}}}"#
        )));
        assert_eq!(
            g.nodes()[0].ephemeral_storage_mb,
            Some(mb),
            "{mb} が通らない"
        );
        assert!(r.is_empty(), "{mb} で報告が出ている: {r:?}");
    }
}

/// 読めない・範囲外の `/tmp` 容量は、黙って既定にしない。
///
/// 既定512MB扱いにすると、`20480` のような実物では作れない値がそのまま課金対象になり、
/// 参照式は「追加課金なし」として通ってしまう。
#[test]
fn an_unreadable_or_out_of_range_ephemeral_storage_is_reported() {
    for (raw, want) in [
        (r#"{"Ref":"Size"}"#, "参照式"),
        // 範囲外——実物は 512〜10,240 MB
        ("511", "並行実行数にできない値"),
        ("10241", "並行実行数にできない値"),
        ("20480", "並行実行数にできない値"),
        ("0", "並行実行数にできない値"),
        // 数ですらない
        (r#""2048""#, "数ではない"),
    ] {
        let (graph, report) = project(&lambda_with(&format!(
            r#","EphemeralStorage":{{"Size":{raw}}}"#
        )));
        assert_eq!(
            graph.nodes()[0].ephemeral_storage_mb,
            None,
            "{raw} から容量を作っている（料金へ黙って反映される）"
        );
        let lines = report.lines().join("\n");
        assert!(lines.contains(want), "{raw} が黙って消えている: {lines:?}");
        assert!(
            lines.contains("EphemeralStorage.Size"),
            "{raw} の報告が別のプロパティ名になっている: {lines}"
        );
    }

    // 入れ物そのものが参照式でも同じ
    let (graph, report) = project(&lambda_with(r#","EphemeralStorage":{"Ref":"Cfg"}"#));
    assert_eq!(graph.nodes()[0].ephemeral_storage_mb, None);
    assert!(
        report.lines().join("\n").contains("参照式"),
        "入れ物が参照式のときに報告が出ていない: {report:?}"
    );

    // 入れ物は在るが `Size` が無い——`Size` は必須なので「未指定」ではない。
    // 既定へ倒すと壊れたテンプレートが「追加課金なし」として通る
    let (graph, report) = project(&lambda_with(r#","EphemeralStorage":{}"#));
    assert_eq!(
        graph.nodes()[0].ephemeral_storage_mb,
        None,
        "空の EphemeralStorage から容量を作っている"
    );
    assert!(
        !report.is_empty(),
        "EphemeralStorage: {{}} が黙って既定扱いになっている"
    );
    let text = report.lines().join("\n");
    assert!(
        text.contains("EphemeralStorage.Size"),
        "報告が別のプロパティ名になっている: {report:?}"
    );
    // 「数ではない」ではない——書き手は設定するつもりで中身を落としている。
    // 落ちているキー名まで見る（別のプロパティ名を出すと直す場所を間違える）
    assert!(
        text.contains("必須の Size"),
        "空の入れ物を『読めない値』と同じ文言で報告している: {report:?}"
    );
}
