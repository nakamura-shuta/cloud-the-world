//! 盤面の `variant` は正本からの導出値（docs/22 §4.2）。
//!
//! セーブは `CityGraph` をそのまま持つので、`variant` は古くなりうる写し。復元のたびに
//! 正本から当て直す。固定するのはその収束と、収束のために正本を書き換えないこと（規則2）。
//! `variant` から `MemorySize` 等を逆算しない——利用者が書いていない値が書き出しに出る
//! （docs/17 §3）。`iac_core::plan::variant_properties`（逆変換）は本番では通らない。

use game_app::iac::author::place;
use game_app::iac::build::Layout;
use game_app::iac::import_pipeline::{Existing, import_template};
use game_app::iac::projection::{
    ReservationKind, ReservationReport, SimVariantNow, UnresolvedReason, UnresolvedReservation,
    apply_document_to_board,
};
use game_app::play::design::city::CityGraph;
use game_app::play::project::edit::{self, EditInput, EditTarget, Editing};
use game_app::play::ui::inspector;
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::ledger;
use iac_core::{IaCDocument, LogicalIdAllocator, NodeBindings, UnplacedReason};
use sim_core::NodeId;
use sim_core::catalog::{Catalog, ServiceRef};

/// 盤面の広さ。取り込みの本番と同じ（`GRID_W` × `GRID_H`）。
const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// ゲーム内で置いた盤面＋正本（`tests/author.rs` と同じ形）。
///
/// 手で `IaCDocument` を組まない——`ImportSource` も `Properties` の有無も本番と違えられる。
struct Sandbox {
    city: CityGraph,
    document: Option<IaCDocument>,
    bindings: NodeBindings,
    allocator: LogicalIdAllocator,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            city: CityGraph::default(),
            document: None,
            bindings: NodeBindings::new(),
            allocator: LogicalIdAllocator::new(),
        }
    }

    fn place(&mut self, service: &str, variant: &str) -> (NodeId, LogicalId) {
        let out = place(
            &mut self.city,
            &mut self.document,
            &mut self.bindings,
            &mut self.allocator,
            ServiceRef::new(service, variant),
            (0, 0),
            None,
            // 選ばない経路（docs/33 段3）——正本に何も書かれない
            game_app::iac::author::Into::Nowhere,
            &Default::default(),
        )
        .expect("置ける");
        (out.node, out.logical_id)
    }

    /// テンプレートを取り込んだ直後の状態（`play::project::apply_import` と同じ形）。
    ///
    /// 盤面への当て方も本番の [`CityGraph::apply_board`] を通す（手で写すと、本番が写し忘れても
    /// 気付けない）。取り込みの報告も返す——保存前に出ていたかを突き合わせないと、
    /// 「出入りで消えた」のか「はじめから出ていない」のかが分からない。
    fn from_import(json: &str) -> (Self, game_app::iac::build::BuildReport) {
        let out = import_template(
            json,
            &catalog(),
            BOARD,
            None,
            Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");
        let mut city = CityGraph::default();
        let bindings = city.apply_board(out.board);
        let sandbox = Self {
            city,
            document: Some(out.document),
            bindings,
            allocator: LogicalIdAllocator::new(),
        };
        (sandbox, out.build)
    }

    fn variant_of(&self, node: NodeId) -> String {
        self.city
            .graph
            .node(node)
            .expect("ノードがある")
            .service
            .variant
            .clone()
    }

    fn document(&self) -> &IaCDocument {
        self.document.as_ref().expect("正本がある")
    }
}

/// 読み込み（`ui::windows::save::run_load`）と同じ順——保存 → 復元 → 正本から射影。
/// 射影だけを単体で呼ぶと、本番が通っていない形を見逃すので、保存と復元を実際に通す。
fn save_restore_and_project(
    sandbox: &Sandbox,
) -> (
    CityGraph,
    IaCDocument,
    game_app::iac::projection::ReservationReport,
) {
    let save = game_app::persistence::sandbox::capture(
        &sandbox.city,
        sandbox.document.as_ref(),
        &sandbox.bindings,
        &Default::default(),
        &[],
        &[],
        sandbox.allocator.next_serial(),
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できる");
    let restored = game_app::persistence::sandbox::restore(&save).expect("復元できる");
    let mut city = restored.city;
    let document = restored.document.expect("正本が戻る");
    let report = apply_document_to_board(
        &document,
        &catalog(),
        &restored.bindings,
        &Default::default(),
        &mut city.graph,
    );
    (city, document, report)
}

/// インスペクタでその行を触っている状態（`ui/panels/property_edit.rs` の `inline_field` と同じ組み立て）。
/// 手で `EditSession` を作らない——別に決めると、画面と違う欄で確定する試験になる。
fn editing_row(
    sandbox: &Sandbox,
    logical: &LogicalId,
    cfn_type: &str,
    property: &str,
) -> EditTarget {
    let def = ledger::find(cfn_type, property).expect("台帳にある");
    let current = sandbox
        .document()
        .resources
        .get(logical)
        .and_then(|r| r.props()?.get(def.name));
    let session = inspector::is_editable_now(def)
        .then(|| edit::inline_session(def, true, true, current, &catalog()))
        .flatten()
        .expect("編集できる行のはず");
    EditTarget(Some(Editing::start(
        logical.clone(),
        def.name,
        session,
        edit::changes_the_board(def.service, def.name),
    )))
}

/// HUD の1フレームと同じ順——応える → 正本へ当てる → 盤面へ射影する
/// （`edit::respond` → `edit::apply_action` → `apply_document_to_board`。本番は
/// `play::project::hud_requests::apply_hud_requests` が当てる）。射影だけを呼ぶと、
/// 編集の確定が射影まで届いていない形を見逃す。
fn commit_and_project(
    sandbox: &mut Sandbox,
    target: &mut EditTarget,
    input: EditInput,
) -> ReservationReport {
    let action = edit::respond(target, input).expect("確定する");
    let document = sandbox.document.as_mut().expect("正本がある");
    edit::apply_action(document, action);
    apply_document_to_board(
        document,
        &catalog(),
        &sandbox.bindings,
        &Default::default(),
        &mut sandbox.city.graph,
    )
}

// =============================================================================
// 保存された導出値より正本が勝つ
// =============================================================================

/// 盤面に残っていた `variant` が正本と食い違っていたら、正本へ収束する。
/// 盤面は `mem-1024`・正本は `MemorySize` 未設定（既定）という食い違いを作る。
#[test]
fn a_saved_variant_that_disagrees_with_the_document_converges_to_the_document() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("lambda", "mem-128");
    let default_variant = sandbox.variant_of(node);
    assert!(
        sandbox
            .document()
            .resources
            .get(&id)
            .and_then(|r| r.props())
            .is_none(),
        "前提: 置いただけの正本はプロパティを持たない（docs/20 §2.1）"
    );
    // 導出値だけを動かす（正本は触らない）——保存された盤面が古くなった状態
    sandbox.city.graph.set_variant(node, "mem-1024");
    assert_ne!(
        sandbox.variant_of(node),
        default_variant,
        "前提が作れていない"
    );

    let (city, _, report) = save_restore_and_project(&sandbox);
    assert_eq!(
        city.graph.node(node).expect("ノードが戻る").service.variant,
        default_variant,
        "保存された導出値が正本より優先されている（書き出す CFn と盤面が食い違ったまま）"
    );
    assert!(
        report.is_empty(),
        "決められたのに報告が出ている: {report:?}"
    );
}

/// 正本に書いてある値は、そのまま盤面になる（上の試験だけだと「既定へ倒す」実装でも通る）。
#[test]
fn a_variant_written_in_the_document_survives_the_restore() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("lambda", "mem-128");
    // 画面で `MemorySize` を編集したときと同じ操作（正本だけが動く）
    assert!(
        game_app::play::project::edit::apply_action(
            sandbox.document.as_mut().expect("正本がある"),
            game_app::play::project::edit::EditAction::Commit {
                logical_id: id,
                property: "MemorySize",
                committed: game_app::play::project::edit::Committed::Set(
                    CfnValue::num("1024").unwrap()
                ),
                replan: true,
            },
        ),
        "前提: 正本へ書けている"
    );

    let (city, _, report) = save_restore_and_project(&sandbox);
    assert_eq!(
        city.graph.node(node).expect("ノードが戻る").service.variant,
        "mem-1024",
        "正本に書いた値が盤面へ届いていない（既定へ倒している）"
    );
    assert!(
        report.is_empty(),
        "決められたのに報告が出ている: {report:?}"
    );
}

/// 収束のために正本を書き換えない（規則2・docs/17 §3）。落ちたら、逆変換
/// （`variant_properties`）が本番に入り込んでいる。
#[test]
fn the_restore_never_writes_a_property_back_into_the_document() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("lambda", "mem-128");
    sandbox.city.graph.set_variant(node, "mem-1024");
    let before = sandbox.document().clone();

    let (_, document, _) = save_restore_and_project(&sandbox);
    assert_eq!(
        document, before,
        "復元が正本を書き換えている（誰も書いていない CFn 値が生えた）"
    );
    assert!(
        document
            .resources
            .get(&id)
            .and_then(|r| r.props())
            .is_none(),
        "盤面のバリアントから CFn プロパティを捏造している"
    );
}

// =============================================================================
// 正本から決められないとき
// =============================================================================

/// 決められなければ盤面は触らず、報告に載せる（規則4）。カタログに無いタイプ（`x9.enormous`）
/// も正本としては正しいので消さず、盤面も既定へ倒さない（倒すと書き間違いが黙って消える）。
#[test]
fn an_undecidable_variant_keeps_the_board_and_is_reported() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("ec2", "t3.micro");
    assert!(
        game_app::play::project::edit::apply_action(
            sandbox.document.as_mut().expect("正本がある"),
            game_app::play::project::edit::EditAction::Commit {
                logical_id: id.clone(),
                property: "InstanceType",
                committed: game_app::play::project::edit::Committed::Set(CfnValue::Str(
                    "x9.enormous".into()
                )),
                replan: true,
            },
        ),
        "前提: 正本へ書けている"
    );

    let (city, document, report) = save_restore_and_project(&sandbox);
    assert_eq!(
        city.graph.node(node).expect("ノードが戻る").service.variant,
        "t3.micro",
        "決められないのに盤面を動かしている（推測で既定へ倒した）"
    );
    // 正本にも残る（往復で失われない）
    assert_eq!(
        document
            .resources
            .get(&id)
            .and_then(|r| r.props()?.get("InstanceType")),
        Some(&CfnValue::Str("x9.enormous".into())),
        "正本から書いた値が消えている"
    );
    // 黙らない——既にある解決不能の報告に載る
    let lines = report.lines().join("\n");
    assert!(
        lines.contains(id.as_str()) && lines.contains("x9.enormous"),
        "決められなかったことが画面へ届かない: {lines}"
    );
}

/// 画面で確定した値が決められないときも、その場で報告に載る（`MemorySize` に `999`）。
///
/// 上の `an_undecidable_variant_keeps_the_board_and_is_reported` は保存 → 復元の道、
/// こちらは編集の確定の道——射影の入口は1本でも、届くまでの経路が別なので両方を固定する。
#[test]
fn an_undecidable_variant_from_an_inline_edit_is_reported_right_away() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("lambda", "mem-128");
    let before = sandbox.variant_of(node);

    let mut mem = editing_row(&sandbox, &id, "AWS::Lambda::Function", "MemorySize");
    // 欄に字を入れる（確定ではない）
    mem.0.as_mut().expect("開いている").input = "999".to_string();
    let report = commit_and_project(&mut sandbox, &mut mem, EditInput::Enter);

    // 正本には入る——決められないからと書かせないのは、値を黙って捨てること
    assert_eq!(
        sandbox
            .document()
            .resources
            .get(&id)
            .and_then(|r| r.props()?.get("MemorySize")),
        Some(&CfnValue::num("999").expect("数として読める")),
        "確定した値が正本へ届いていない"
    );
    // 盤面は保持——推測で既定へ倒すと、書き間違いが黙って消える
    assert_eq!(
        sandbox.variant_of(node),
        before,
        "決められないのに盤面を動かしている（推測で既定へ倒した）"
    );
    // 黙らない
    let variants: Vec<&UnresolvedReservation> = report
        .unresolved
        .iter()
        .filter(|u| u.kind == ReservationKind::Variant)
        .collect();
    assert_eq!(
        variants.len(),
        1,
        "確定しても何も出ない（実機の症状そのもの）: {report:?}"
    );
    assert_eq!(variants[0].logical_id, id);
    let UnresolvedReason::VariantUndecidable {
        reason,
        now,
        reproducible,
    } = &variants[0].reason
    else {
        panic!("バリアントの報告になっていない: {:?}", variants[0].reason);
    };
    assert_eq!(
        *reason,
        UnplacedReason::VariantNotInCatalog {
            property: "MemorySize",
            value: "999".to_string()
        },
        "理由を書き写している（取り込みの一覧と違うことを言い出す）"
    );
    // いまシムが何で動いているか——`before` は `mem-128`
    assert_eq!(
        *now,
        SimVariantNow::Properties("MemorySize=128".to_string()),
        "シムが何で動いているかを言っていない（盤面が変わらないので何も起きていないように見える）"
    );
    assert_eq!(reproducible, &["128", "1024"], "再現できる値が出ていない");
    // 画面まで届く形になっている
    let lines = report.lines().join("\n");
    assert!(
        lines.contains(id.as_str()) && lines.contains("999"),
        "報告はあるが画面に出る形になっていない: {lines}"
    );
}

/// 「いまシムが何で動いているか」は盤面の実際の型から来る。
///
/// 上の試験だけだと `mem-128` と決め打った実装でも通る。`1024` にしてから `999` を入れると
/// 盤面は `mem-1024` のままなので、報告は 1024 と言わなければならない（落ちたら既定を読んでいる）。
#[test]
fn the_report_says_which_variant_the_board_is_actually_running() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("lambda", "mem-128");

    // ① まず `1024` へ——これは再現できるので盤面が動く
    let mut mem = editing_row(&sandbox, &id, "AWS::Lambda::Function", "MemorySize");
    mem.0.as_mut().expect("開いている").input = "1024".to_string();
    let report = commit_and_project(&mut sandbox, &mut mem, EditInput::Enter);
    assert_eq!(sandbox.variant_of(node), "mem-1024", "前提が作れていない");
    assert!(
        report.is_empty(),
        "決められたのに報告が出ている: {report:?}"
    );

    // ② 次に `999`——決められないので盤面は `mem-1024` のまま
    let mut mem = editing_row(&sandbox, &id, "AWS::Lambda::Function", "MemorySize");
    mem.0.as_mut().expect("開いている").input = "999".to_string();
    let report = commit_and_project(&mut sandbox, &mut mem, EditInput::Enter);
    assert_eq!(sandbox.variant_of(node), "mem-1024", "盤面を動かしている");

    let variants: Vec<&UnresolvedReservation> = report
        .unresolved
        .iter()
        .filter(|u| u.kind == ReservationKind::Variant)
        .collect();
    assert_eq!(variants.len(), 1, "報告が出ていない: {report:?}");
    let UnresolvedReason::VariantUndecidable { now, .. } = &variants[0].reason else {
        panic!("バリアントの報告になっていない: {:?}", variants[0].reason);
    };
    assert_eq!(
        *now,
        SimVariantNow::Properties("MemorySize=1024".to_string()),
        "いま動いている型を決め打っている（盤面から読んでいない）"
    );

    // 画面に出る事実（docs/22 §4.2）
    let line = report.lines().join("\n");
    for fact in [
        id.as_str(),        // どの設定か
        "MemorySize=999",   // 打った値
        "MemorySize=1024",  // いま何で動いているか
        "128 / 1024",       // 再現できる値
        "999 のまま保たれ", // 正本は保たれる
    ] {
        assert!(line.contains(fact), "`{fact}` が画面の1行に無い: {line}");
    }
    // AWS 側の有効・無効を判定する根拠が無い（台帳は値域を持っていない）
    for lie in ["AWSでは", "AWSに", "未対応"] {
        assert!(
            !line.contains(lie),
            "`{lie}` と言っている（判定の根拠が無い）: {line}"
        );
    }
}

// =============================================================================
// 取り込んだものは、出入りしても黙らない
// =============================================================================

/// 未対応の `InstanceType` を1つ混ぜたテンプレート。`Web1` は置ける——全部置けないと、
/// 盤面が空でも通り「何も報告しない」実装を捕まえられない。
const MIXED_INSTANCE_TYPES: &str = r#"{"Resources":{
    "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
    "Batch1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}}
}}"#;

/// 取り込んだ未対応の `InstanceType` は、保存して入り直しても報告に残る。
///
/// `BuildReport::not_placed` は保存されないので、出入りすると盤面に無い理由が消える。
/// 併せて正本が変わっていないことを見る——既定へ倒すと、利用者が書いた値が捏造した値に
/// 置き換わり、実 AWS との往復が壊れる。
#[test]
fn an_unsupported_instance_type_still_reports_after_a_save_and_restore() {
    let (sandbox, build) = Sandbox::from_import(MIXED_INSTANCE_TYPES);
    assert_eq!(
        sandbox.city.graph.nodes().len(),
        1,
        "前提: 置けるのは t3.micro の1つだけ"
    );
    // 前提: 保存前は出ている（後段が落ちたら「消えた」と言い切れる）
    assert!(
        build
            .not_placed
            .iter()
            .any(|u| u.logical_id.as_str() == "Batch1"),
        "前提: 取り込みの時点では『置けなかった』と出ている: {:?}",
        build.not_placed
    );
    let before = sandbox.document().clone();

    let (city, document, report) = save_restore_and_project(&sandbox);

    // 黙らない——`ReservationKind::Variant` の報告が残っている
    let variants: Vec<&UnresolvedReservation> = report
        .unresolved
        .iter()
        .filter(|u| u.kind == ReservationKind::Variant)
        .collect();
    assert_eq!(
        variants.len(),
        1,
        "未対応のタイプが出入りで黙っている（保存前は出ていた）: {report:?}"
    );
    assert_eq!(variants[0].logical_id.as_str(), "Batch1");
    let UnresolvedReason::VariantUndecidable {
        reason,
        now,
        reproducible,
    } = &variants[0].reason
    else {
        panic!("バリアントの報告になっていない: {:?}", variants[0].reason);
    };
    assert_eq!(
        *reason,
        UnplacedReason::VariantNotInCatalog {
            property: "InstanceType",
            value: "p4d.24xlarge".to_string()
        },
        "理由を書き写している（取り込みの一覧と違うことを言い出す）"
    );
    // 建物が無いので「何で動いているか」も無い——在るふりをしない
    assert_eq!(
        *now,
        SimVariantNow::NoBuilding,
        "盤面に出ていないリソースに、動いている型があることにしている"
    );
    // カタログの全バリアントが並ぶ
    assert_eq!(
        reproducible,
        &["t3.micro", "t3.small", "t3.medium", "c5.large", "m5.large"]
    );
    // 画面まで届く
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("Batch1") && lines.contains("p4d.24xlarge"),
        "報告はあるが画面に出る形になっていない: {lines}"
    );

    // 正本は1文字も変わらない
    assert_eq!(
        document, before,
        "復元が正本を書き換えている（ユーザーが書いた値が消えた）"
    );
    assert_eq!(
        document
            .resources
            .get(&LogicalId::parse("Batch1").unwrap())
            .and_then(|r| r.props()?.get("InstanceType")),
        Some(&CfnValue::Str("p4d.24xlarge".into())),
        "未対応のタイプが正本から書き換わっている"
    );
    // 置けたほうは巻き添えにならない
    let web = city.graph.nodes()[0].id;
    assert_eq!(
        city.graph.node(web).expect("ノードが戻る").service.variant,
        "t3.micro",
        "置けたノードまで動かしている"
    );
}

// =============================================================================
// CFnに決め手が無いサービス（docs/22 §4.2）
// =============================================================================

/// CFn に対応する設定が無いサービスは、必ずカタログの既定になる。
///
/// `cloudfront` の `basic` / `tuned` はゲーム側の刻み（`iac_core::plan` の `NoSuchSetting`）
/// なので、盤面の `tuned` は復元で既定へ戻る（規則1の帰結）。落ちたら、CFn から決まらない
/// バリアントを誰かが盤面側に持たせ直した。
#[test]
fn a_service_without_a_cfn_rule_falls_back_to_the_catalog_default() {
    let mut sandbox = Sandbox::new();
    let (node, _) = sandbox.place("cloudfront", "basic");
    let default_variant = sandbox.variant_of(node);
    sandbox.city.graph.set_variant(node, "tuned");
    assert_ne!(default_variant, "tuned", "前提: 既定ではないものを選んだ");

    let (city, _, report) = save_restore_and_project(&sandbox);
    assert_eq!(
        city.graph.node(node).expect("ノードが戻る").service.variant,
        default_variant,
        "CFnから決まらないバリアントが盤面に居残っている"
    );
    // 決められなかったのではない（既定と決まった）ので、報告は出ない
    assert!(
        report.is_empty(),
        "既定と決まったのに解決不能として報告している: {report:?}"
    );
}

// =============================================================================
// `createOnly` を配置後に変える（docs/54 §11）
// =============================================================================

/// 画面から `ProtocolType` を変えると、盤面の型も正本も追いてくる。
///
/// 「型を2行に分けない」ことの土台——分けない代わりに、置いた後に変えられなければならない。
/// 欄が出ること（`is_editable_now`）から盤面へ届くことまで1本で見る（`editing_row` →
/// `commit_and_project`）。欄だけ出て射影が来なければ、盤面と正本が食い違う。
#[test]
fn changing_the_protocol_after_placement_moves_the_board_and_the_document() {
    let mut sandbox = Sandbox::new();
    let (node, id) = sandbox.place("apigateway", "http");
    assert_eq!(sandbox.variant_of(node), "http", "前提: 既定は http");

    let mut target = editing_row(&sandbox, &id, "AWS::ApiGatewayV2::Api", "ProtocolType");
    // 欄に AWS の字面を入れて確定する（画面と同じ経路）
    target.0.as_mut().expect("開いている").input = "WEBSOCKET".to_string();
    commit_and_project(&mut sandbox, &mut target, EditInput::Enter);

    assert_eq!(
        sandbox.variant_of(node),
        "websocket",
        "⚠️ **正本を変えたのに盤面の型が追いてこない**"
    );
    assert_eq!(
        sandbox
            .document()
            .resources
            .get(&id)
            .and_then(|r| r.props()?.get("ProtocolType")),
        Some(&CfnValue::Str("WEBSOCKET".into())),
        "⚠️ **AWS の字面で正本に残っていない**（書き出すと別物になる）"
    );
}

// =============================================================================
// IAM を指すプロパティを手で書ける（docs/55 §8.2 段2）
// =============================================================================

/// 取り込んだ Role を Lambda に手で指せる（段2 の目的——📦 では付け替えられなかった）。
///
/// 本番と同じ経路（`is_editable_now` → `inline_session` → `respond` → `apply_action`）を通し、
/// 欄が出るだけで終わらせない（docs/54 §11.4）。`Role` は variant の出どころではないので、
/// 見るのは正本に残ったかどうか。
#[test]
fn an_imported_role_can_be_pointed_at_by_hand() {
    let mut sandbox = Sandbox::new();
    let (_, id) = sandbox.place("lambda", "mem-128");
    assert!(
        sandbox
            .document()
            .resources
            .get(&id)
            .and_then(|r| r.props()?.get("Role"))
            .is_none(),
        "前提: 置いただけでは Role を書かない"
    );

    let mut target = editing_row(&sandbox, &id, "AWS::Lambda::Function", "Role");
    target.0.as_mut().expect("開いている").input =
        "arn:aws:iam::123456789012:role/service-role/imported".to_string();
    commit_and_project(&mut sandbox, &mut target, EditInput::Enter);

    assert_eq!(
        sandbox
            .document()
            .resources
            .get(&id)
            .and_then(|r| r.props()?.get("Role")),
        Some(&CfnValue::Str(
            "arn:aws:iam::123456789012:role/service-role/imported".into()
        )),
        "⚠️ **手で指した Role が正本に残っていない**"
    );
}
