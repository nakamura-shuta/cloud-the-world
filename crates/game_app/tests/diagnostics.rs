//! 診断の表示モデル（docs/24 §3〜§6）。
//!
//! 画面に出る前の3つを固定する: 文言が変わらないこと（段2）・並びが決定的なこと（§5）・
//! どの枠に何が出るか（§6）。置き場所の契約（折りたたみ・スクロールで隠さない）は
//! egui を起動しないと通らないので、`tests/structure.rs` の番人が持つ。

use bevy_egui::egui;
use game_app::iac::build::Layout;
use game_app::iac::import_pipeline::{Existing, import_template};
use game_app::iac::projection::apply_document_to_board;
use game_app::play::design::document::IaCState;
use game_app::play::diagnostics::style::DiagnosticStyle;
use game_app::play::diagnostics::{
    self, Diagnostic, DiagnosticCode, Scope, Severity, for_node, heading, summary,
};
use game_app::play::ui::windows::import::summarize;
use iac_core::UnplacedReason;
use sim_core::NodeId;
use sim_core::catalog::Catalog;

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// 2種類の診断が同時に出るテンプレート。
///
/// | リソース | 何が起きるか | scope |
/// |---|---|---|
/// | `Web1` | `t3.micro` は再現できるので置ける（報告なし） | — |
/// | `Batch1` | `p4d.24xlarge` は置けないので建物が無い | `Resource` |
/// | `Fn1` | 参照式の `ReservedConcurrentExecutions` は上限へ解決できない | `Node` |
///
/// `Web1` を混ぜてある——盤面が空でも通る試験は「何も報告しない」実装を捕まえられない。
const MIXED: &str = r#"{"Resources":{
    "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
    "Batch1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}},
    "Fn1":{"Type":"AWS::Lambda::Function","Properties":{
        "MemorySize":128,"Handler":"index.handler","Role":"arn:aws:iam::1:role/r",
        "Code":{"ZipFile":"x"},"Runtime":"nodejs20.x",
        "ReservedConcurrentExecutions":{"Ref":"Cap"}}}
}}"#;

/// 取り込み → 射影（`apply_document_to_board`）まで本番の道を通して診断を作る。
/// 報告を手で組まない——射影の `node == None` / `Some(..)` の作り分けごと見たい。
/// 取り込み直後（`Imported::reservations`）の診断は、下の「二重の解消」の節が見る。
fn imported() -> (IaCState, Vec<Diagnostic>) {
    let out = import_template(
        MIXED,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let mut graph = out.board.graph;
    let report = apply_document_to_board(
        &out.document,
        &catalog(),
        &out.board.bindings,
        &Default::default(),
        &mut graph,
    );
    let state = IaCState {
        reservations: report,
        ..Default::default()
    };
    let diagnostics = diagnostics::collect(&state, None);
    (state, diagnostics)
}

/// 試験用の1件。文言は見ない（並びと絞り込みだけを見る）。
fn diag(code: DiagnosticCode, scope: Scope) -> Diagnostic {
    Diagnostic {
        code,
        scope,
        message: format!("{code:?}"),
        source: "tests/diagnostics.rs",
    }
}

/// 文言は `UnresolvedReservation::line` と1字も違わない（docs/24 §9 段2）。
/// 落ちたら、表示の層が自分で文を組み立て始めた。件数も見る（1件落ちると画面から消える）。
#[test]
fn the_message_is_the_report_line_word_for_word() {
    let (state, diagnostics) = imported();
    let mut want = state.reservations.lines();
    let mut got: Vec<String> = diagnostics.iter().map(|d| d.message.clone()).collect();
    assert_eq!(want.len(), 2, "前提の2件が作れていない: {want:?}");
    want.sort();
    got.sort();
    assert_eq!(got, want, "報告と画面が別のことを言い出している");
}

/// どの scope に載るか（docs/24 §3）。置けなかった `Batch1` には `NodeId` が無い
/// ——適当なノードを充てると、無関係な建物を指す。
#[test]
fn a_resource_with_no_building_is_scoped_to_the_resource() {
    let (_, diagnostics) = imported();
    let scopes: Vec<&Scope> = diagnostics.iter().map(|d| &d.scope).collect();
    assert!(
        scopes
            .iter()
            .any(|s| matches!(s, Scope::Resource(id) if id.as_str() == "Batch1")),
        "盤面に出なかったリソースが指せていない: {scopes:?}"
    );
    assert!(
        scopes.iter().any(|s| matches!(s, Scope::Node(_))),
        "建物が在るぶんまで Resource にしている: {scopes:?}"
    );
}

/// 並びは決定的（docs/24 §5）——同じ severity ならコード表の掲載順で、報告の並び順に依らない。
#[test]
fn the_codes_come_out_in_the_order_of_the_table() {
    let (_, diagnostics) = imported();
    let codes: Vec<DiagnosticCode> = diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(
        codes,
        vec![
            DiagnosticCode::VariantUndecidable,
            DiagnosticCode::ReservedNotProjected
        ],
        "コード表の順で出ていない"
    );
}

/// 同じノードなら `rank()` だけが並びを決める（docs/24 §9 段2(c)）。
///
/// 上の `the_codes_come_out_in_the_order_of_the_table` は scope も違うので、scope で並べる
/// 実装でも通りうる。ここは scope を揃えて rank だけを見る。variant のずれは盤面の見た目
/// そのものが違うので、予約の射影漏れより先に出す（docs/24 §5）。
#[test]
fn the_variant_comes_before_the_reservation_on_the_same_node() {
    let node = Scope::Node(NodeId(3));
    // わざと逆に入れる——並べ直していない実装はここで落ちる
    let mut items = vec![
        diag(DiagnosticCode::ReservedNotProjected, node.clone()),
        diag(DiagnosticCode::VariantUndecidable, node.clone()),
    ];
    diagnostics::sort(&mut items);
    let codes: Vec<DiagnosticCode> = items.iter().map(|d| d.code).collect();
    assert_eq!(
        codes,
        vec![
            DiagnosticCode::VariantUndecidable,
            DiagnosticCode::ReservedNotProjected
        ],
        "同じノードなのに variant が先に来ていない（scope が同じなので rank だけが決め手）"
    );
}

/// severity → rank → 対象の昇順（docs/24 §5）。取り込みの道は Affects しか出さないので、
/// 規則そのものをここで固定する。
#[test]
fn the_order_is_severity_then_rank_then_target() {
    let id = |s: &str| iac_core::cfn::LogicalId::parse(s).unwrap();
    // わざと逆に並べる——並べ直していない実装はここで落ちる
    let mut items = vec![
        diag(DiagnosticCode::PublicAccessOpen, Scope::Node(NodeId(0))),
        diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(9))),
        diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(2))),
        diag(
            DiagnosticCode::MissingRequired,
            Scope::Property(id("Fn1"), "Runtime".into()),
        ),
        diag(DiagnosticCode::ActivationBlocked, Scope::Resource(id("Q1"))),
        diag(DiagnosticCode::ExportBlockedBySecrets, Scope::Global),
    ];
    diagnostics::sort(&mut items);
    let order: Vec<(Severity, DiagnosticCode)> =
        items.iter().map(|d| (d.severity(), d.code)).collect();
    assert_eq!(
        order,
        vec![
            // ① severity が先（止まるものが上）
            (Severity::Blocking, DiagnosticCode::ExportBlockedBySecrets),
            // ② 同じ severity の中はコード表の掲載順
            (Severity::Affects, DiagnosticCode::ActivationBlocked),
            (Severity::Affects, DiagnosticCode::MissingRequired),
            (Severity::Affects, DiagnosticCode::NotConnected),
            (Severity::Affects, DiagnosticCode::NotConnected),
            // ③ Info は最後
            (Severity::Info, DiagnosticCode::PublicAccessOpen),
        ],
        "severity → コード表の順になっていない"
    );
    // ④ 同じ code の中は対象の昇順（列挙順に依らない）
    assert_eq!(
        items[3].scope,
        Scope::Node(NodeId(2)),
        "同じ code の中でノードが昇順に並んでいない"
    );
}

/// コード表（掲載順＝`rank`）が severity で区切られていること（docs/24 §5）。
/// 新しい code を「とりあえず末尾へ」足すと落ちる。
#[test]
fn the_code_table_is_grouped_by_severity() {
    let all = [
        DiagnosticCode::ReservationOverAccount,
        DiagnosticCode::ExportBlockedBySecrets,
        DiagnosticCode::ExportBlockedByOmitted,
        // `VariantUndecidable` より上（docs/25 §8.4）——上書きを選び直せば variant も消える（逆は無い）
        DiagnosticCode::SimOverrideRejected,
        DiagnosticCode::VariantUndecidable,
        DiagnosticCode::ReservedNotProjected,
        DiagnosticCode::ProvisionedNotProjected,
        DiagnosticCode::TimeoutNotProjected,
        DiagnosticCode::EphemeralStorageNotProjected,
        DiagnosticCode::ActivationBlocked,
        DiagnosticCode::MissingRequired,
        DiagnosticCode::NotConnected,
        DiagnosticCode::PublicAccessOpen,
    ];
    for pair in all.windows(2) {
        assert!(
            pair[0].rank() < pair[1].rank(),
            "{:?} と {:?} の順位が入れ替わっている（表の掲載順が rank）",
            pair[0],
            pair[1]
        );
        assert!(
            pair[0].severity() <= pair[1].severity(),
            "{:?}（{:?}）の後ろに、より重い {:?}（{:?}）が居る",
            pair[0],
            pair[0].severity(),
            pair[1],
            pair[1].severity()
        );
    }
}

/// 要約枠は Info を出さず、Blocking を1件も畳まない（docs/24 §6 規則3・5）。
/// 畳むと止まっている理由が消え、Info を混ぜると Affects が薄まる。
#[test]
fn the_summary_drops_info_and_folds_no_blocking() {
    let mut items: Vec<Diagnostic> = (0..5)
        .map(|_| diag(DiagnosticCode::ExportBlockedBySecrets, Scope::Global))
        .collect();
    items.push(diag(
        DiagnosticCode::PublicAccessOpen,
        Scope::Node(NodeId(1)),
    ));
    items.push(diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(1))));
    diagnostics::sort(&mut items);

    let shown = summary(&items);
    assert_eq!(shown.len(), 6, "要約が件数を間引いている（畳んでいる）");
    assert!(
        shown.iter().all(|d| d.severity() != Severity::Info),
        "Info が要約枠に出ている"
    );
    assert_eq!(
        shown
            .iter()
            .filter(|d| d.severity() == Severity::Blocking)
            .count(),
        5,
        "Blocking を要約に畳んでいる"
    );
}

/// ノード枠はそのノードぶんだけ（docs/24 §6「インスペクタ」）。`Resource` は要約枠の仕事。
/// Info はここに出る（要約枠に出さないぶん、対象のそばで見える）。
#[test]
fn the_node_frame_shows_that_node_including_info() {
    let id = |s: &str| iac_core::cfn::LogicalId::parse(s).unwrap();
    let items = vec![
        diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(1))),
        diag(DiagnosticCode::PublicAccessOpen, Scope::Node(NodeId(1))),
        diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(2))),
        diag(
            DiagnosticCode::VariantUndecidable,
            Scope::Resource(id("Batch1")),
        ),
    ];
    let shown = for_node(&items, NodeId(1));
    assert_eq!(shown.len(), 2, "他のノードぶんまで出している: {shown:?}");
    assert!(
        shown.iter().any(|d| d.severity() == Severity::Info),
        "Info が対象のそばにも出ていない（要約枠にも出さないので、どこにも出なくなる）"
    );
    assert!(
        for_node(&items, NodeId(3)).is_empty(),
        "関係の無いノードに診断を出している"
    );
}

/// 取り込んだ盤面でも、ノード枠は建物ぶんだけ。
#[test]
fn the_node_frame_leaves_out_what_has_no_building() {
    let (_, diagnostics) = imported();
    let node = diagnostics
        .iter()
        .find_map(|d| match d.scope {
            Scope::Node(id) => Some(id),
            _ => None,
        })
        .expect("建物ぶんの診断が無い");
    let shown = for_node(&diagnostics, node);
    assert_eq!(shown.len(), 1, "建物の無いぶんまで出している: {shown:?}");
    assert_eq!(
        shown[0].code,
        DiagnosticCode::ReservedNotProjected,
        "別の診断を出している"
    );
}

/// 見出しは件数を常に言う（docs/24 §6 規則2）——中身がスクロールしても何件在るかは残る。
/// 0件の段は出さない（「実行できません 0件」を毎回出すと、本当に止まったときに埋もれる）。
#[test]
fn the_heading_always_says_how_many() {
    let mut items = vec![
        diag(DiagnosticCode::ExportBlockedBySecrets, Scope::Global),
        diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(1))),
        diag(DiagnosticCode::NotConnected, Scope::Node(NodeId(2))),
        diag(DiagnosticCode::PublicAccessOpen, Scope::Node(NodeId(1))),
    ];
    diagnostics::sort(&mut items);
    assert_eq!(
        heading(&summary(&items)),
        "書き出せません 1件 ・ 予測への影響 2件",
        "要約枠の見出しが件数を言っていない（Info を数えていないことも見る）"
    );
    assert_eq!(
        heading(&for_node(&items, NodeId(1))),
        "予測への影響 1件 ・ 参考 1件",
        "ノード枠の見出しが件数を言っていない"
    );
    assert_eq!(heading(&[]), "", "空なのに見出しが出ている");
}

/// 何も起きていなければ1件も作らない（docs/24 §6 規則6）。空なら枠ごと描かない。
#[test]
fn nothing_is_reported_when_nothing_is_wrong() {
    let state = IaCState::default();
    assert!(
        diagnostics::collect(&state, None).is_empty(),
        "何も取り込んでいないのに診断が出ている"
    );
}

/// 重さが色を決める（docs/24 §8 の対応表・段4）。
///
/// 表の値を書き写しているのは意図——起動せずに「集約であって変更ではない」を示せるのはこれだけ。
/// `Affects` の橙は旧 `RESERVATION_COLOR` と同じ。在り処が1箇所であることは
/// `the_diagnostic_colors_come_from_one_token`（`tests/architecture/ui.rs`）が見る。
#[test]
fn the_severity_decides_the_color() {
    // ① 止まっているものは赤（構成エラー・書き出し失敗と同じ色）
    assert_eq!(
        DiagnosticStyle::of(Severity::Blocking),
        DiagnosticStyle::Colored(egui::Color32::from_rgb(220, 90, 90)),
        "止まっている診断の赤が変わっている"
    );
    // ② シムとの相違は橙（旧 `RESERVATION_COLOR` そのもの）
    assert_eq!(
        DiagnosticStyle::of(Severity::Affects),
        DiagnosticStyle::Colored(egui::Color32::from_rgb(220, 170, 90)),
        "シムとの相違の橙が変わっている——集約が変更になっている"
    );
    // ③ 知っておくだけのものに警告色を使わない（使うと Affects が薄まる）
    assert_eq!(
        DiagnosticStyle::of(Severity::Info),
        DiagnosticStyle::Weak,
        "Info に色を足している"
    );
    // ④ 取り込みの診断は全部 Affects なので、この集約で画面の色は変わらない
    let (_, diagnostics) = imported();
    assert!(!diagnostics.is_empty(), "前提の診断が作れていない");
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity() == Severity::Affects),
        "Affects 以外の診断が出るようになった——色が変わるので docs/24 §8 と併せて確認すること"
    );
}

// =============================================================================
// 二重の解消（docs/24 §9 段3）
// =============================================================================

/// 診断へ移すぶんと、取り込み節に残すぶんが同居するテンプレート。
///
/// | リソース | `not_placed` の理由 | 段3でどうなるか |
/// |---|---|---|
/// | `Web1` | （置ける） | — |
/// | `Batch1` | `VariantNotInCatalog` | 診断が言う。取り込み節からは現在形を下ろす |
/// | `Policy1` | `NotPrimary`（主リソースでない） | 盤面に出ないのが正常。取り込み節に理由ごと残す |
///
/// `Policy1` を混ぜてあるのが要点——`not_placed` の明細を丸ごと消した実装は、
/// `Batch1` だけのテンプレートでは通ってしまう。
const MIXED_WITH_PARTS: &str = r#"{"Resources":{
    "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
    "Batch1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}},
    "Policy1":{"Type":"AWS::SNS::TopicPolicy","Properties":{"PolicyDocument":{},"Topics":[]}}
}}"#;

/// `Batch1` が置けなかった理由の字面（`UnplacedReason` の `Display`）。書き写さない
/// ——文言が変われば、この試験も一緒に動く。
fn the_present_tense_claim() -> String {
    UnplacedReason::VariantNotInCatalog {
        property: "InstanceType",
        value: "p4d.24xlarge".to_string(),
    }
    .to_string()
}

/// 取り込んだ直後にも診断が出る（docs/24 §9 段3）。
///
/// 取り込み節から現在形を下ろしたので、ここが出ないと取り込み直後だけ何も言わない。
/// `build_board` は報告だけを足し、盤面の `variant` は当て直さない——当て直すと渡された
/// 計画を無視し、`ExistingBindingDiffersFromPlan` の検査が意味を失う（`iac/build.rs`）。
#[test]
fn the_import_itself_reports_the_undecidable_variant() {
    let out = import_template(
        MIXED,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let state = IaCState {
        reservations: out.reservations,
        ..Default::default()
    };
    let variants: Vec<Diagnostic> = diagnostics::collect(&state, None)
        .into_iter()
        .filter(|d| d.code == DiagnosticCode::VariantUndecidable)
        .collect();
    assert_eq!(
        variants.len(),
        1,
        "取り込んだ直後に variant の診断が出ていない（出入りするまで黙る）: {variants:?}"
    );
    assert!(
        matches!(&variants[0].scope, Scope::Resource(id) if id.as_str() == "Batch1"),
        "建物が無いのに `Resource` で指していない: {:?}",
        variants[0].scope
    );
}

/// 同じ事実は、取り込み直後も射影後も1件（docs/24 §5 の同一性）。
/// 射影が上書きでなく積み増しだと2件になる。
#[test]
fn the_same_fact_stays_one_diagnostic_across_both_paths() {
    let out = import_template(
        MIXED,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let just_imported = IaCState {
        reservations: out.reservations.clone(),
        ..Default::default()
    };
    let mut graph = out.board.graph.clone();
    // 射影は作り直す（HUD・復元と同じ形）
    let projected = IaCState {
        reservations: apply_document_to_board(
            &out.document,
            &catalog(),
            &out.board.bindings,
            &Default::default(),
            &mut graph,
        ),
        ..Default::default()
    };
    for (what, state) in [("取り込み直後", &just_imported), ("射影後", &projected)] {
        let shown: Vec<Diagnostic> = diagnostics::collect(state, None)
            .into_iter()
            .filter(|d| d.code == DiagnosticCode::VariantUndecidable)
            .collect();
        assert_eq!(
            shown.len(),
            1,
            "{what}: 同じ事実が{}件出ている: {shown:?}",
            shown.len()
        );
    }
}

/// 取り込み節の明細に現在形の行が残らない（docs/24 §2・§9 段3）。
///
/// 基準は時制——「〜は未対応です」は今の状態の主張なので診断が言う（取り込み節も言うと二重）。
/// 消しすぎも悪い——「N件は置けませんでした」は操作の結果報告なので、件数・過去形の記録・
/// 正常な理由が残ることも同じ試験で見る。
#[test]
fn the_import_details_keep_the_record_but_drop_the_present_tense() {
    let out = import_template(
        MIXED_WITH_PARTS,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let sections = summarize(&out.build, &out.import, None);
    let (head, lines) = sections
        .iter()
        .find(|(h, _)| h.starts_with("盤面に出なかった"))
        .expect("置かなかった節が無い");

    // ① 件数は残る
    assert!(
        head.contains("2件"),
        "件数まで落としている（取り込みの結果が読めない）: {head}"
    );
    // ② 過去形の記録（どのリソースが盤面に出なかったか）は残る
    assert!(
        lines.iter().any(|l| l.contains("Batch1")),
        "置かなかったリソースを名指ししていない（消しすぎ）: {lines:?}"
    );
    // ③ 正常な理由は理由ごと残る（診断へ移っていないので、消すと理由が消える）。
    // `SNS::TopicPolicy` は台帳に在るが主でない型（docs/57）
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Policy1") && l.contains("主リソースではありません")),
        "盤面に出ないのが正常なぶんまで理由を落としている: {lines:?}"
    );
    // ④ 現在形の主張だけが消える
    let claim = the_present_tense_claim();
    assert!(
        !lines.iter().any(|l| l.contains(&claim)),
        "取り込み節が現在形で主張している（診断と二重）: {claim} / {lines:?}"
    );
}

/// 恒等式は変えない（docs/24 §9 段3）。現在形を下ろすのは表示の話で、`not_placed` を
/// 空にすると3区分の合計が崩れる。
#[test]
fn the_build_report_still_accounts_for_every_resource() {
    let out = import_template(
        MIXED_WITH_PARTS,
        &catalog(),
        BOARD,
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    assert_eq!(
        out.build.accounted(),
        out.document.resources.len(),
        "3区分の合計が正本と合わない（どこにも入らないリソースがある）"
    );
    assert_eq!(
        out.build.not_placed.len(),
        2,
        "置かなかったぶんが報告から消えている: {:?}",
        out.build.not_placed
    );
}

// =============================================================================
// VPC を決められない（docs/28 §4.9）
// =============================================================================

/// 取り込んで `IaCState` を作る（`collect` が読む形そのもの）。
fn state_from(json: &str) -> IaCState {
    let doc = game_app::iac::import::import_cfn_template(json)
        .expect("取り込めない")
        .document;
    let catalog = catalog();
    let plan = iac_core::plan_import(&doc.resources, &catalog).expect("同梱カタログはAWS");
    let built = game_app::iac::build::build_board(
        &plan,
        &doc,
        &game_app::board::Board::default(),
        BOARD,
        game_app::iac::build::WiringPolicy {
            catalog: &catalog,
            default_region: None,
        },
        &Default::default(),
    )
    .expect("盤面を組めない");
    let mut city = game_app::play::design::city::CityGraph::default();
    let bindings = city.apply_board(built.board);
    IaCState {
        document: Some(doc),
        bindings,
        ..Default::default()
    }
}

/// 書いてあるのに追えないものだけを報せる（§4.9）。VPC に属さないのが正常なもの
/// （素の Lambda・S3）は報せない——正常な構成に警告が出続けると本物の欠落が埋もれる。
#[test]
fn an_unresolvable_vpc_is_reported_but_a_plain_resource_is_not() {
    let state = state_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "Sub":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "Web":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"Sub"}}},
          "Orphan":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SomeParameter"}}},
          "Bucket":{"Type":"AWS::S3::Bucket"},
          "Plain":{"Type":"AWS::Lambda::Function","Properties":{}}
        }}"#,
    );
    let got = diagnostics::collect(&state, None);
    let vpc: Vec<&Diagnostic> = got
        .iter()
        .filter(|d| d.code == DiagnosticCode::VpcUnresolved)
        .collect();

    assert_eq!(vpc.len(), 1, "報せる件数が違う: {vpc:?}");
    // 所属も到達判定も決まらないので `Affects`
    assert_eq!(vpc[0].severity(), Severity::Affects);
    // 出どころを持つ（一覧とインスペクタで別々の判定を作らない印）
    assert_eq!(vpc[0].source, "vpc_reach::unresolved");
    assert!(
        vpc[0].message.contains("Orphan"),
        "どのリソースか分からない文言: {}",
        vpc[0].message
    );
}

/// 一覧とインスペクタが同じ1件を読む（§4.9）。別々に判定すると片方にだけ出る。
#[test]
fn the_same_vpc_diagnostic_reaches_both_the_list_and_the_inspector() {
    let state = state_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "Sub":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "Web":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"Sub"}}},
          "Orphan":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"SomeParameter"}}}
        }}"#,
    );
    let got = diagnostics::collect(&state, None);
    let d = got
        .iter()
        .find(|d| d.code == DiagnosticCode::VpcUnresolved)
        .expect("一覧に出ていない");
    // 建物が在るので `Scope::Node`——インスペクタが絞れる形
    let Scope::Node(node) = d.scope else {
        panic!("建物が在るのに Node ではない: {:?}", d.scope);
    };
    let for_that_node = for_node(&got, node);
    assert!(
        for_that_node
            .iter()
            .any(|x| x.code == DiagnosticCode::VpcUnresolved),
        "インスペクタ側に届いていない"
    );
    // 同じ1件（文言まで一致）
    assert_eq!(
        for_that_node
            .iter()
            .find(|x| x.code == DiagnosticCode::VpcUnresolved)
            .map(|x| &x.message),
        Some(&d.message),
        "一覧とインスペクタで文言が違う（判定が2箇所に在る）"
    );
}

/// いまの正本から毎回導出する——直したら消える（§4.9）。溜めると古い警告が残る。
#[test]
fn the_vpc_diagnostic_disappears_once_the_reference_resolves() {
    let broken = state_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "Sub":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "Web":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"Nowhere"}}}
        }}"#,
    );
    let fixed = state_from(
        r#"{"Resources":{
          "Vpc":{"Type":"AWS::EC2::VPC","Properties":{}},
          "Sub":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc"}}},
          "Web":{"Type":"AWS::EC2::Instance","Properties":{"SubnetId":{"Ref":"Sub"}}}
        }}"#,
    );
    let has = |s: &IaCState| {
        diagnostics::collect(s, None)
            .iter()
            .any(|d| d.code == DiagnosticCode::VpcUnresolved)
    };
    assert!(has(&broken), "壊れているのに報せていない");
    assert!(!has(&fixed), "直したのに古い警告が残っている");
}

// =============================================================================
// DB へ到達する経路が無いことは、走らせる前に読める（docs/49 §4）
// =============================================================================

/// `ALB → EC2`（＋任意で `EC2 → RDS`）の盤面と、`require_db_path` を宣言したかどうか。
/// 正本は空のまま——この診断は盤面から出るので、取り込みの有無に依らない。
fn board_diagnostics(wire_db: bool, require_db_path: bool) -> (Vec<Diagnostic>, NodeId) {
    let c = catalog();
    let mut graph = sim_core::Graph::default();
    let lb = graph.add_node(sim_core::ServiceRef::new("alb", "default"));
    let worker = graph.add_node(sim_core::ServiceRef::new("ec2", "t3.micro"));
    graph.connect(lb, worker);
    if wire_db {
        let db = graph.add_node(sim_core::ServiceRef::new("rds", "db.t3.small"));
        graph.connect(worker, db);
    }
    let clear = sim_core::ClearConditions {
        budget_usd: 100.0,
        p95_ms: 500.0,
        availability_pct: 99.0,
        require_empty_queues: false,
        require_db_path,
    };
    let state = IaCState::default();
    let got = diagnostics::collect(
        &state,
        Some(diagnostics::BoardFacts {
            graph: &graph,
            catalog: &c,
            clear: &clear,
            jobs: &[],
        }),
    );
    (got, worker)
}

/// DB を求める依頼で DB へ繋いでいない建物は、そのそばで名指しされる（docs/49 §4）。
///
/// DB を無視しても可用性・P95・予算は基準内に出るので、「数値は4つとも ok なのに FAILED」
/// の理由は診断でしか読めない。
///
/// 壊して落ちることを見る: `from_board` の `require_db_path` の早期 return を外す。
/// `hud.rs` の `BoardFacts` を `None` へ戻した場合は、`collect` を直に呼ぶここではなく
/// `hud_navigation.rs` の `the_board_facts_reach_the_diagnostics_in_a_mission_that_asks_for_the_db`
/// が落ちる（2本で1組）。
#[test]
fn a_worker_that_cannot_reach_a_database_is_named_on_the_board() {
    let (got, worker) = board_diagnostics(false, true);
    let mine: Vec<&Diagnostic> = got
        .iter()
        .filter(|d| d.code == DiagnosticCode::DbPathMissing)
        .collect();
    assert_eq!(
        mine.len(),
        1,
        "⚠️ **DB へ届かないワーカーが1件も出ていない**（{got:?}）"
    );
    assert_eq!(
        mine[0].scope,
        Scope::Node(worker),
        "⚠️ **建物を名指ししていない**——どれを繋げばよいのか分からない"
    );
    assert_eq!(
        mine[0].severity(),
        Severity::Affects,
        "⚠️ **走行は止まらない**（進みはするが達成が変わる）"
    );
    // 要約枠に出る（`Info` は出さない規則に落ちていないこと）
    assert!(
        summary(&got)
            .iter()
            .any(|d| d.code == DiagnosticCode::DbPathMissing),
        "⚠️ **要約枠から漏れている**——対象を選ばないと読めない診断になっている"
    );
    // 選んだ建物のそばにも出る
    assert!(
        for_node(&got, worker)
            .iter()
            .any(|d| d.code == DiagnosticCode::DbPathMissing)
    );
}

/// 正常な構成には出さない（docs/49 §4・`VpcUnresolved` と同じ判断）——DB を使わない場
/// （サンドボックス・M3・M4）に警告が出続けると、本物の欠落が埋もれる。
///
/// 壊して落ちることを見る: `from_board` の早期 return を外す／
/// `workers_without_db_path` の DB 判定を反転させる。
#[test]
fn a_board_that_does_not_need_a_database_stays_quiet() {
    for (wire_db, require_db_path, why) in [
        (true, true, "繋いである（求めている）"),
        (false, false, "繋いでいないが求められていない"),
        (true, false, "繋いであり求められてもいない"),
    ] {
        let (got, _) = board_diagnostics(wire_db, require_db_path);
        assert!(
            !got.iter().any(|d| d.code == DiagnosticCode::DbPathMissing),
            "⚠️ **{why}のに DB 経路の診断が出ている**（{got:?}）"
        );
    }
}

// =============================================================================
// 思ったとおりに配らない規則（docs/56 §6）
// =============================================================================

/// 取り込んだ空の規則は、2つの理由をまとめて1件で言う。空の規則は必ず両方立つので、
/// code を分けると同じ建物に何行も並ぶ。
#[test]
fn an_imported_empty_rule_says_both_reasons_in_one_line() {
    let state = state_from(
        r#"{"Resources":{
          "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Description":"あとで書く"}}
        }}"#,
    );
    let all = diagnostics::collect(&state, None);
    let got: Vec<&Diagnostic> = all
        .iter()
        .filter(|d| d.code == DiagnosticCode::RuleDoesNotDeliver)
        .collect();
    assert_eq!(got.len(), 1, "件数が違う: {got:?}");
    assert_eq!(got[0].severity(), Severity::Affects);
    assert_eq!(got[0].source, "iac_core::rule::rule_problems");
    assert!(
        got[0].message.contains("何にも反応しません") && got[0].message.contains("配る先"),
        "⚠️ **1つ直しても次が在ることが読めない**: {}",
        got[0].message
    );
}

/// 置いた直後は言わない（docs/55 §5.2.3）。置いた瞬間は必ず空なので、鳴らすと常に鳴る
/// 警告になり読まれなくなる。
#[test]
fn a_rule_just_placed_in_game_is_not_scolded_for_being_empty() {
    let mut state =
        state_from(r#"{"Resources":{"Rule1":{"Type":"AWS::Events::Rule","Properties":{}}}}"#);
    // ゲーム内で置いた正本にする（取り込みではない）
    if let Some(doc) = state.document.as_mut() {
        doc.source = iac_core::ImportSource::InGame;
    }
    assert!(
        diagnostics::collect(&state, None)
            .iter()
            .all(|d| d.code != DiagnosticCode::RuleDoesNotDeliver),
        "⚠️ **置いた直後の空の規則に印が出ている**"
    );
}

/// 取り込んだ文書へ後から手で置いた規則にも出さない（docs/55 §8.2）。
/// `ImportSource` は文書単位なので、それだけでは後から置いたものにも出てしまう。
#[test]
fn a_rule_added_by_hand_to_an_imported_document_is_not_scolded_either() {
    let state = state_from(
        r#"{"Resources":{
          "Rule1":{"Type":"AWS::Events::Rule","Properties":{}},
          "Bucket1":{"Type":"AWS::S3::Bucket","Properties":{"BucketName":"b"}}
        }}"#,
    );
    // `Rule1` は `Properties` が空——まだ何も決めていない
    assert!(
        diagnostics::collect(&state, None)
            .iter()
            .all(|d| d.code != DiagnosticCode::RuleDoesNotDeliver),
        "⚠️ **何も書かれていない規則に印が出ている**"
    );
}

/// 「書いたから起きる」問題は、置いた直後でも言う。抑えるのは「書いていないこと」を
/// 咎める2つだけ。
#[test]
fn a_schedule_on_a_custom_bus_is_reported_even_in_game() {
    let mut state = state_from(
        r#"{"Resources":{
          "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "ScheduleExpression":"rate(1 minute)",
            "EventBusName":"my-bus",
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
          }},
          "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
        }}"#,
    );
    if let Some(doc) = state.document.as_mut() {
        doc.source = iac_core::ImportSource::InGame;
    }
    let got = diagnostics::collect(&state, None);
    let rule: Vec<&Diagnostic> = got
        .iter()
        .filter(|d| d.code == DiagnosticCode::RuleDoesNotDeliver)
        .collect();
    assert_eq!(rule.len(), 1, "{got:?}");
    assert!(
        rule[0].message.contains("既定バス"),
        "⚠️ **公式の制約を言っていない**: {}",
        rule[0].message
    );
}

/// 止まっているだけの規則は `Info`（誤りではない）。それでも言うのは、盤面では動いている
/// 規則と見分けが付かないから。
#[test]
fn a_disabled_rule_is_information_not_a_warning() {
    let state = state_from(
        r#"{"Resources":{
          "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "EventPattern":{"source":["aws.s3"]},
            "State":"DISABLED",
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
          }},
          "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
        }}"#,
    );
    let got = diagnostics::collect(&state, None);
    let disabled: Vec<&Diagnostic> = got
        .iter()
        .filter(|d| d.code == DiagnosticCode::RuleDisabled)
        .collect();
    assert_eq!(disabled.len(), 1, "{got:?}");
    assert_eq!(
        disabled[0].severity(),
        Severity::Info,
        "⚠️ **正当な設定を警告の色で出している**"
    );
    // 配れない側は立たない（パターンも配り先も在る）
    assert!(
        got.iter()
            .all(|d| d.code != DiagnosticCode::RuleDoesNotDeliver),
        "{got:?}"
    );
}

/// 正常な規則には何も出ない。
#[test]
fn a_healthy_rule_says_nothing() {
    let state = state_from(
        r#"{"Resources":{
          "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "ScheduleExpression":"rate(5 minutes)",
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
          }},
          "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
        }}"#,
    );
    let got = diagnostics::collect(&state, None);
    assert!(
        got.iter().all(|d| !matches!(
            d.code,
            DiagnosticCode::RuleDoesNotDeliver | DiagnosticCode::RuleDisabled
        )),
        "⚠️ **正常な規則に印が出ている**: {got:?}"
    );
}

// =============================================================================
// 何も配らないトピック（docs/57 §6）
// =============================================================================

/// 取り込んだ空のトピックは「配る先が無い」と言う（規則の `NoTargets` と同じ立場）。
#[test]
fn an_imported_topic_with_no_subscription_is_reported() {
    let state = state_from(
        r#"{"Resources":{
          "Topic1":{"Type":"AWS::SNS::Topic","Properties":{"DisplayName":"あとで書く"}}
        }}"#,
    );
    let got: Vec<Diagnostic> = diagnostics::collect(&state, None)
        .into_iter()
        .filter(|d| d.code == DiagnosticCode::TopicDoesNotDeliver)
        .collect();
    assert_eq!(got.len(), 1, "件数が違う: {got:?}");
    assert_eq!(got[0].severity(), Severity::Affects);
    assert_eq!(got[0].source, "iac_core::topic::topic_problems");
    assert!(got[0].message.contains("購読"), "{}", got[0].message);
}

/// 置いた直後は言わない——`Topic` には必須が無く、置いた瞬間は必ず「購読が無い」。
#[test]
fn a_topic_just_placed_in_game_is_not_scolded_for_being_empty() {
    let mut state =
        state_from(r#"{"Resources":{"Topic1":{"Type":"AWS::SNS::Topic","Properties":{}}}}"#);
    if let Some(doc) = state.document.as_mut() {
        doc.source = iac_core::ImportSource::InGame;
    }
    assert!(
        diagnostics::collect(&state, None)
            .iter()
            .all(|d| d.code != DiagnosticCode::TopicDoesNotDeliver),
        "⚠️ **置いた直後の空のトピックに印が出ている**"
    );
}

/// 「書いたから起きる」問題（FIFO から Lambda へ配る）は、置いた直後でも言う（規則と同じ規律）。
#[test]
fn a_fifo_topic_delivering_to_a_function_is_reported_even_in_game() {
    let mut state = state_from(
        r#"{"Resources":{
          "Topic1":{"Type":"AWS::SNS::Topic","Properties":{
            "FifoTopic":true,
            "Subscription":[{"Protocol":"lambda","Endpoint":"arn:aws:lambda:x"}]
          }}
        }}"#,
    );
    if let Some(doc) = state.document.as_mut() {
        doc.source = iac_core::ImportSource::InGame;
    }
    let got: Vec<Diagnostic> = diagnostics::collect(&state, None)
        .into_iter()
        .filter(|d| d.code == DiagnosticCode::TopicDoesNotDeliver)
        .collect();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].message.contains("SQS"), "{}", got[0].message);
}

/// 盤面の外だけへ配るのは `Info`（実物では正しく配信される）。正当な設定を警告の色で
/// 出さない（`RuleDisabled` と同じ分け方）。
#[test]
fn a_topic_that_only_delivers_off_the_board_is_only_information() {
    let state = state_from(
        r#"{"Resources":{
          "Topic1":{"Type":"AWS::SNS::Topic","Properties":{
            "Subscription":[{"Protocol":"email","Endpoint":"a@example.com"}]
          }}
        }}"#,
    );
    let all = diagnostics::collect(&state, None);
    let got: Vec<&Diagnostic> = all
        .iter()
        .filter(|d| d.code == DiagnosticCode::TopicDeliversOffBoard)
        .collect();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].severity(), Severity::Info);
    // 重い枠には入れない
    assert!(
        all.iter()
            .all(|d| d.code != DiagnosticCode::TopicDoesNotDeliver),
        "⚠️ **正当な設定を Affects で出している**"
    );
}

/// 規則とトピックは別の code——直す場所が違う（`Targets` を書く／購読を足す）。
#[test]
fn a_topic_and_a_rule_do_not_share_one_code() {
    let state = state_from(
        r#"{"Resources":{
          "Topic1":{"Type":"AWS::SNS::Topic","Properties":{"DisplayName":"x"}},
          "Rule1":{"Type":"AWS::Events::Rule","Properties":{"Description":"x"}}
        }}"#,
    );
    let all = diagnostics::collect(&state, None);
    assert_eq!(
        all.iter()
            .filter(|d| d.code == DiagnosticCode::TopicDoesNotDeliver)
            .count(),
        1
    );
    assert_eq!(
        all.iter()
            .filter(|d| d.code == DiagnosticCode::RuleDoesNotDeliver)
            .count(),
        1,
        "⚠️ **規則の診断がトピックに吸われている**"
    );
}

// =============================================================================
// Bedrock の診断（docs/60 段6）
// =============================================================================

/// モデルを呼んでいるのに料金が出ないなら、そう言う（docs/60 §3.1・段6）。
/// 黙っていると、いちばん高くつくはずのものがいちばん安く見える。0 は正当な入力なので
/// `Affects`（止めない）。
///
/// 崩れる変異: `from_board` の枝を消す／`require_db_path` の早期 return より後ろへ動かす
/// （サンドボックスで出なくなる）。
#[test]
fn a_model_that_charges_nothing_is_named_on_the_board() {
    use sim_core::TokenUsage;
    let build = |tokens: Option<TokenUsage>, require_db_path: bool| {
        let c = catalog();
        let mut graph = sim_core::Graph::default();
        let lb = graph.add_node(sim_core::ServiceRef::new("alb", "default"));
        let worker = graph.add_node(sim_core::ServiceRef::new("lambda", "mem-128"));
        let model = graph.add_node(sim_core::ServiceRef::new("bedrock", "standard"));
        graph.connect(lb, worker);
        graph.connect(worker, model);
        graph.set_tokens(model, tokens);
        let clear = sim_core::ClearConditions {
            budget_usd: 100.0,
            p95_ms: 500.0,
            availability_pct: 99.0,
            require_empty_queues: false,
            require_db_path,
        };
        let state = IaCState::default();
        let got = diagnostics::collect(
            &state,
            Some(diagnostics::BoardFacts {
                graph: &graph,
                catalog: &c,
                clear: &clear,
                jobs: &[],
            }),
        );
        (got, model)
    };
    let mine = |got: &[Diagnostic]| -> Vec<Diagnostic> {
        got.iter()
            .filter(|d| d.code == DiagnosticCode::ModelChargesNothing)
            .cloned()
            .collect()
    };

    // 置いた直後は言わない——未設定は既定（1,000 / 500）で動く
    let (got, _) = build(None, false);
    assert!(
        mine(&got).is_empty(),
        "⚠️ **置いた直後に鳴っている**（常に鳴る警告は読まれなくなる）: {got:?}"
    );
    // 打った値が 0 でなければ言わない
    let (got, _) = build(Some(TokenUsage::GAME_DEFAULT), false);
    assert!(mine(&got).is_empty(), "⚠️ **既定の値で鳴っている**");

    // 両方 0 のときだけ言う
    let (got, model) = build(
        Some(TokenUsage {
            input_per_request: 0.0,
            output_per_request: 0.0,
        }),
        false,
    );
    let d = mine(&got);
    assert_eq!(
        d.len(),
        1,
        "⚠️ **料金の出ないモデルが名指しされていない**: {got:?}"
    );
    assert_eq!(
        d[0].scope,
        Scope::Node(model),
        "⚠️ **建物を名指ししていない**——どれを直せばよいか分からない"
    );
    assert_eq!(
        d[0].severity(),
        Severity::Affects,
        "⚠️ **止まらない**（0 は正当な入力である）"
    );
    // どこで直すかを言う（内部の語を出さない）
    assert!(
        d[0].message.contains("トークン量") && d[0].message.contains("右パネル"),
        "⚠️ **直す場所が読めない**: {}",
        d[0].message
    );

    // 達成条件とは関係が無い——`require_db_path` の真偽に依らず出る
    // （早期 return に巻き込まれてはいけない）
    let (got, _) = build(
        Some(TokenUsage {
            input_per_request: 0.0,
            output_per_request: 0.0,
        }),
        true,
    );
    assert_eq!(
        mine(&got).len(),
        1,
        "⚠️ **依頼の種類で出たり出なかったりする**"
    );

    // 片方だけ 0 は言わない（出力だけ 0 の構成は正当）
    let (got, _) = build(
        Some(TokenUsage {
            input_per_request: 1000.0,
            output_per_request: 0.0,
        }),
        false,
    );
    assert!(
        mine(&got).is_empty(),
        "⚠️ **出力だけ 0 の構成に鳴っている**（分類・埋め込みは正当）"
    );
}

/// 表に無いモデルは、既定へ落とさず名指しで報せる（docs/60 §3.2・段6）。
/// 新しい code は作らず、既存の `VariantUndecidable` が当たる（二重に出さない・docs/24 §2）。
///
/// 崩れる変異: `variant_of_model` が `None` のとき既定へ落とす（値段が当てずっぽうになる）。
#[test]
fn a_model_outside_the_price_table_is_named_instead_of_silently_priced() {
    // 東京の価格表に入出力の行が無いモデル（`MODELS_NOT_PRICED`）
    let template = r#"{"Resources":{"Profile1":{
        "Type":"AWS::Bedrock::ApplicationInferenceProfile",
        "Properties":{
            "InferenceProfileName":"Chat",
            "ModelSource":{"CopyFrom":
                "arn:aws:bedrock:ap-northeast-1::foundation-model/anthropic.claude-3-haiku-20240307-v1:0"}
        }}}}"#;
    let imported = game_app::iac::import::import_cfn_template(template).expect("取り込める");
    let plan = iac_core::plan_import(&imported.document.resources, &catalog()).expect("計画が立つ");
    let entry = plan.entries.first().expect("1件在る");
    match &entry.placement {
        iac_core::Placement::Unplaced {
            reason: iac_core::plan::UnplacedReason::VariantNotInCatalog { property, value },
        } => {
            assert_eq!(
                *property, "ModelSource.CopyFrom",
                "⚠️ **どの欄か言っていない**"
            );
            assert!(
                value.contains("claude-3-haiku"),
                "⚠️ **何が書いてあったか言っていない**: {value}"
            );
        }
        other => panic!("⚠️ **表に無いモデルが黙って値段を持った**（既定へ落ちている）: {other:?}"),
    }

    // 前提: 表に在るモデルは置ける（「常に未配置」の実装でも通る、を避ける）
    let ok = template.replace("anthropic.claude-3-haiku-20240307-v1:0", "zai.glm-5");
    let imported = game_app::iac::import::import_cfn_template(&ok).expect("取り込める");
    let plan = iac_core::plan_import(&imported.document.resources, &catalog()).expect("計画が立つ");
    match &plan.entries[0].placement {
        iac_core::Placement::Placeable { variant, .. } => {
            assert_eq!(variant, "frontier", "⚠️ **価格帯が違う**")
        }
        other => panic!("前提: 表に在るモデルは置ける: {other:?}"),
    }
}

// =============================================================================
// 書き出しを止めている理由（docs/62 §2.4・14b ⓒ）
// =============================================================================

/// 秘密を落とすと、左パネルの1行が「書き出せません」になる（docs/62 §2.4）。
/// `blocks_export` が真を返す2つのコードが作られず、常に「書き出せます」だったことがある。
///
/// 崩れる変異: `collect` から `from_export` を外す。
#[test]
fn a_dropped_secret_makes_the_export_line_say_no() {
    use game_app::iac::import::{DroppedSecret, ImportReport};
    use game_app::play::diagnostics::export_line;

    // 前提: 何も失っていなければ「書き出せます」（常に止める実装でも通る、を避ける）
    let clean = IaCState::default();
    assert_eq!(
        export_line(&diagnostics::collect(&clean, None)),
        "ファイルに書き出せます"
    );

    let state = IaCState {
        losses: ImportReport {
            secrets_dropped: vec![DroppedSecret {
                logical_id: iac_core::cfn::LogicalId::parse("Db1").unwrap(),
                property: "MasterUserPassword".to_owned(),
                path: None,
            }],
        },
        ..Default::default()
    };
    let all = diagnostics::collect(&state, None);
    let mine: Vec<&Diagnostic> = all
        .iter()
        .filter(|d| d.code == DiagnosticCode::ExportBlockedBySecrets)
        .collect();
    assert_eq!(
        mine.len(),
        1,
        "⚠️ **秘密を落としたのに診断が出ていない**: {all:?}"
    );
    assert_eq!(mine[0].scope, Scope::Global, "⚠️ **盤面の1つの話ではない**");
    assert!(
        mine[0].message.contains("取り込み時に除外した機密値が1件")
            && mine[0].message.contains("復元できません"),
        "⚠️ **窓と同じ見出しになっていない**: {}",
        mine[0].message
    );
    // 本題: 左パネルの1行が変わること
    assert_eq!(export_line(&all), "書き出せません（1 件）");
    // 止める診断である（要約枠にも出る）
    assert_eq!(mine[0].code.severity(), Severity::Blocking);
}

/// セーブに入れなかった値でも同じ（docs/17 §6.1）。こちらは直す道が在る
/// （元テンプレートを読み直す）ので、文言でそう言う。
#[test]
fn a_value_left_out_of_the_save_makes_the_export_line_say_no() {
    use game_app::play::diagnostics::export_line;
    use iac_core::OmittedForSave;
    use iac_core::ledger::Sensitivity;

    let state = IaCState {
        omitted: vec![OmittedForSave {
            logical_id: iac_core::cfn::LogicalId::parse("Lb1").unwrap(),
            property: "Certificates".to_owned(),
            path: Some("[0].CertificateArn".to_owned()),
            why: Sensitivity::MaySecret,
        }],
        ..Default::default()
    };
    let all = diagnostics::collect(&state, None);
    let mine: Vec<&Diagnostic> = all
        .iter()
        .filter(|d| d.code == DiagnosticCode::ExportBlockedByOmitted)
        .collect();
    assert_eq!(
        mine.len(),
        1,
        "⚠️ **省いた値が在るのに診断が出ていない**: {all:?}"
    );
    assert!(
        mine[0]
            .message
            .contains("「元テンプレートを読み直す」で復元"),
        "⚠️ **直す道を言っていない**: {}",
        mine[0].message
    );
    assert_eq!(export_line(&all), "書き出せません（1 件）");
}

/// 窓と左パネルが同じ理由を出す（片方だけ直した日にずれない）。
/// `omitted` を先に見る——両方在るときに2件出すと「1つ直せば済む」と読めない。
#[test]
fn the_window_and_the_panel_agree_on_the_reason() {
    use game_app::iac::import::{DroppedSecret, ImportReport};
    use game_app::play::ui::windows::export::{Readiness, readiness};
    use iac_core::OmittedForSave;
    use iac_core::ledger::Sensitivity;

    let state = IaCState {
        document: Some(iac_core::IaCDocument::new(
            iac_core::ImportSource::CfnTemplate,
        )),
        losses: ImportReport {
            secrets_dropped: vec![DroppedSecret {
                logical_id: iac_core::cfn::LogicalId::parse("Db1").unwrap(),
                property: "MasterUserPassword".to_owned(),
                path: None,
            }],
        },
        omitted: vec![OmittedForSave {
            logical_id: iac_core::cfn::LogicalId::parse("Lb1").unwrap(),
            property: "Certificates".to_owned(),
            path: None,
            why: Sensitivity::MaySecret,
        }],
        ..Default::default()
    };
    // 窓は「省いた値」を先に言う
    assert!(matches!(
        readiness(&state),
        Readiness::BlockedByOmittedFromSave { .. }
    ));
    // 左パネルも同じ1件（2件出さない）
    let blocking: Vec<DiagnosticCode> = diagnostics::collect(&state, None)
        .into_iter()
        .map(|d| d.code)
        .filter(|c| diagnostics::blocks_export(*c))
        .collect();
    assert_eq!(blocking, vec![DiagnosticCode::ExportBlockedByOmitted]);
}

// =============================================================================
// 見張るものの経路（docs/68 §2 ⑦）
// =============================================================================

/// 正本を丸ごと取り込んで、`IaCState` を組む。
///
/// `imported()` と違い文書ごと持つ——見張るものの診断は正本を読む。
fn state_of(json: &str) -> Vec<Diagnostic> {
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
    let report = apply_document_to_board(
        &out.document,
        &catalog(),
        &out.board.bindings,
        &Default::default(),
        &mut graph,
    );
    let state = IaCState {
        reservations: report,
        bindings: out.board.bindings,
        document: Some(out.document),
        ..Default::default()
    };
    diagnostics::collect(&state, None)
}

const ALARM_FIXTURE: &str = include_str!("../../../assets/fixtures/cloudwatch-alarm-rule.json");

fn alarm_codes(diags: &[Diagnostic]) -> Vec<DiagnosticCode> {
    diags
        .iter()
        .map(|d| d.code)
        .filter(|c| {
            matches!(
                c,
                DiagnosticCode::AlarmNotDelivered | DiagnosticCode::AlarmPathOutOfScope
            )
        })
        .collect()
}

/// 5条件が揃った正本では、見張るものの診断は1件も出ない（対照）。
/// これが通らないと、以下の「欠けると出る」は全部空振りになる。
#[test]
fn a_complete_alarm_path_reports_nothing() {
    let diags = state_of(ALARM_FIXTURE);
    assert!(
        alarm_codes(&diags).is_empty(),
        "5条件が揃っているのに言っている: {:?}",
        alarm_codes(&diags)
    );
}

/// 規則を消すと「受け手なし」が `Affects` で出る。
#[test]
fn removing_the_rule_reports_that_nothing_delivers() {
    // 規則だけを抜く（アラームと関数は残す）
    let mut v: serde_json::Value = serde_json::from_str(ALARM_FIXTURE).expect("JSON");
    v["Resources"]
        .as_object_mut()
        .expect("Resources")
        .remove("OnAlarm");
    let diags = state_of(&v.to_string());

    assert_eq!(
        alarm_codes(&diags),
        vec![DiagnosticCode::AlarmNotDelivered],
        "全診断: {:?}",
        diags.iter().map(|d| d.code).collect::<Vec<_>>()
    );
    let d = diags
        .iter()
        .find(|d| d.code == DiagnosticCode::AlarmNotDelivered)
        .expect("在る");
    assert_eq!(
        d.message, "このAlarmの状態変更をLambdaへ届けるEventBridgeルールがありません",
        "文言が変わった"
    );
    assert_eq!(
        d.code.severity(),
        Severity::Affects,
        "受け手なしは Affects（走行も書き出しも止まらない）"
    );
    assert!(
        !diagnostics::blocks_export(d.code),
        "書き出しは止まらない（合格条件9）"
    );
}

/// `AlarmActions` を足すと「有効だが対象外」が `Info` で出る。
///
/// 規則は残したままなので「受け手なし」は出ない——2つが独立していることを見る。
#[test]
fn direct_actions_report_that_they_are_out_of_scope() {
    let mut v: serde_json::Value = serde_json::from_str(ALARM_FIXTURE).expect("JSON");
    v["Resources"]["HighErrors"]["Properties"]["AlarmActions"] =
        serde_json::json!([{ "Fn::GetAtt": ["Responder", "Arn"] }]);
    let diags = state_of(&v.to_string());

    assert_eq!(
        alarm_codes(&diags),
        vec![DiagnosticCode::AlarmPathOutOfScope],
        "全診断: {:?}",
        diags.iter().map(|d| d.code).collect::<Vec<_>>()
    );
    let d = diags
        .iter()
        .find(|d| d.code == DiagnosticCode::AlarmPathOutOfScope)
        .expect("在る");
    assert_eq!(
        d.message, "この設定は保持されますが、現在のシミュレーションには反映されません",
        "文言が変わった"
    );
    assert_eq!(
        d.code.severity(),
        Severity::Info,
        "有効だが対象外は Info（誤りではない）"
    );
}
