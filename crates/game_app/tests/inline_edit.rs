//! インスペクタのインライン編集（docs/18 §5.8 の受入条件1〜8）。
//!
//! 編集ボタンを押さずに欄を開く。確定・取消・検証は既存の延長。
//!
//! 見るのは `Editing` の状態遷移と `EditAction` の発行——egui は通さない（docs/18 §5.8
//! 「テストの境界」）。「キーを押した」は [`EditInput`] で表す。
//!
//! 要は「確定前は正本もシムも変えない」。受入2・3は `IaCProperties` の等値と盤面の
//! variant・容量で確かめる——「`respond` が `None` を返した」だけでは、画面側が別経路で
//! 書いていても通る。

use game_app::iac::author::place;
use game_app::iac::export::{ExportSource, export_cfn_template};
use game_app::iac::import::{ImportReport, import_cfn_template};
use game_app::play::design::city::CityGraph;
use game_app::play::project::edit::{
    self, EditAction, EditInput, EditTarget, Editing, Trigger, respond, trigger_of,
};
use game_app::play::ui::inspector::{self, Widget};
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::ledger::{
    self, PropFlags, PropType, PropertyDef, ScalarType, Sensitivity, SimEffect, State,
};
use iac_core::{IaCDocument, IaCProperties, LogicalIdAllocator, NodeBindings};
use sim_core::NodeId;
use sim_core::catalog::{Catalog, ServiceRef};

// =============================================================================
// 台帳の行を手で組む（`tests/edit.rs` と同じ形）
// =============================================================================

const NO_FLAGS: PropFlags = PropFlags {
    required: false,
    create_only: false,
    read_only: false,
    write_only: false,
    deprecated: false,
};

/// 台帳の1行を組む。`static` に置く——`PropertyDef` は台帳の静的データを
/// 指す `&'static` で扱われるので、テストでも同じ寿命で用意する。
const fn base(ty: PropType, sensitivity: Sensitivity) -> PropertyDef {
    PropertyDef {
        cfn_type: "AWS::EC2::Instance",
        service: "ec2",
        name: "Test",
        ty,
        flags: NO_FLAGS,
        state: State::Modeled,
        sim_effect: SimEffect::Effective,
        sensitivity,
        cdk_prop: "",
        cli_flag: "",
        note: "",
    }
}

const fn def_text() -> PropertyDef {
    base(PropType::Scalar(ScalarType::Str), Sensitivity::Normal)
}

const fn def_number() -> PropertyDef {
    base(PropType::Scalar(ScalarType::Int), Sensitivity::Normal)
}

const fn def_bool() -> PropertyDef {
    base(PropType::Scalar(ScalarType::Bool), Sensitivity::Normal)
}

const fn def_select() -> PropertyDef {
    base(PropType::Enum(&["default", "host"]), Sensitivity::Normal)
}

const fn def_list() -> PropertyDef {
    base(
        PropType::List(&PropType::Scalar(ScalarType::Str)),
        Sensitivity::Normal,
    )
}

const fn def_json() -> PropertyDef {
    base(PropType::Opaque, Sensitivity::Normal)
}

const fn def_masked() -> PropertyDef {
    base(PropType::Scalar(ScalarType::Str), Sensitivity::MaySecret)
}

fn lid(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// 候補を引くためのカタログ（本番と同じ埋め込み・`tests/edit.rs` と同じ形）。
///
/// `Board` も同じものを持つが、盤面を作らない試験からも要るのでここに置く。
fn catalog() -> &'static Catalog {
    static CATALOG: std::sync::LazyLock<Catalog> = std::sync::LazyLock::new(Catalog::slice_default);
    &CATALOG
}

/// 候補にその字面が在るか。候補は `Vec<String>`（カタログから来るので `&'static` でない）。
fn spelled(allowed: &[String], text: &str) -> bool {
    allowed.iter().any(|a| a == text)
}

/// 画面がその行を触った状態を作る（`panels::property_edit::inline_field` が作るのと同じ `Editing`）。
///
/// `replan` は始めるときに1度だけ決まる——確定のたびに引き直さない。
fn opened(d: &'static PropertyDef, value: Option<&CfnValue>) -> EditTarget {
    let session = edit::inline_session(d, true, inspector::is_editable_now(d), value, catalog())
        .expect("編集できる行のはず");
    EditTarget(Some(Editing::start(
        lid("Instance1"),
        d.name,
        session,
        edit::changes_the_board(d.service, d.name),
    )))
}

/// 欄に字を入れる（確定ではない）。
fn type_into(target: &mut EditTarget, s: &str) {
    target.0.as_mut().expect("開いている").input = s.to_string();
}

fn committed_value(action: &EditAction) -> Option<&CfnValue> {
    match action {
        EditAction::Commit { committed, .. } => match committed {
            edit::Committed::Set(v) => Some(v),
            edit::Committed::Unchanged => None,
        },
        EditAction::Clear { .. } => None,
    }
}

// =============================================================================
// 盤面つきの土台（受入2・3・7）
// =============================================================================

/// ゲーム内で置いた盤面＋正本。手で `IaCDocument` を組むと
/// `ImportSource` も `Properties` の有無も本番と違うものを作れてしまう。
struct Board {
    city: CityGraph,
    document: Option<IaCDocument>,
    bindings: NodeBindings,
    allocator: LogicalIdAllocator,
    catalog: Catalog,
}

impl Board {
    fn placed(service: &str, variant: &str) -> (Self, NodeId, LogicalId) {
        let mut board = Self {
            city: CityGraph::default(),
            document: None,
            bindings: NodeBindings::new(),
            allocator: LogicalIdAllocator::new(),
            catalog: Catalog::slice_default(),
        };
        let out = place(
            &mut board.city,
            &mut board.document,
            &mut board.bindings,
            &mut board.allocator,
            ServiceRef::new(service, variant),
            (0, 0),
            None,
            // 選ばない経路（docs/33 段3）——正本に何も書かれない
            game_app::iac::author::Into::Nowhere,
            &Default::default(),
        )
        .expect("置ける");
        let logical = out.logical_id;
        (board, out.node, logical)
    }

    /// 画面が1フレームでやることと同じ順序——応える → 正本へ当てる → 盤面へ。
    ///
    /// 本番の並び（`panels::property_edit` の `edit::respond` → `project::apply_edits` の
    /// `edit::apply_action` → `iac::projection::apply_document_to_board`）を写してある。
    /// 短絡させると、受入2・3が「純関数が `None` を返した」だけの話になる。
    ///
    /// 盤面は丸ごと当て直す（docs/22 §4.2）——1件ずつ当てる形は本番に無い経路。
    fn feed(&mut self, target: &mut EditTarget, input: EditInput) -> Option<EditAction> {
        let action = respond(target, input)?;
        let document = self.document.as_mut().expect("正本がある");
        edit::apply_action(document, action.clone());
        let _ = game_app::iac::projection::apply_document_to_board(
            document,
            &self.catalog,
            &self.bindings,
            &Default::default(),
            &mut self.city.graph,
        );
        Some(action)
    }

    /// 正本まるごと（等値で突き合わせるため）。
    fn properties(&self) -> IaCProperties {
        self.document
            .as_ref()
            .map(|d| d.resources.clone())
            .unwrap_or_default()
    }

    fn property(&self, id: &LogicalId, name: &str) -> Option<&CfnValue> {
        self.document
            .as_ref()?
            .resources
            .get(id)?
            .props()?
            .get(name)
    }

    /// `property_edit` が欄を開くときと同じ読み方（docs/60）——経路で読む。上の `property` は
    /// 「トップレベルにその名前が在るか」を見る別の問い（入れ子を平らに書いた壊れ方を捕まえる）。
    fn property_at(&self, id: &LogicalId, path: &str) -> Option<&CfnValue> {
        iac_core::cfn::value_at(self.document.as_ref()?.resources.get(id)?.props()?, path)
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

    /// 盤面のノードの容量。シムが読む値なので、ここが動けば挙動が動いている。
    fn capacity_of(&self, node: NodeId) -> f64 {
        let sref = &self.city.graph.node(node).expect("ノードがある").service;
        self.catalog
            .service(&sref.service)
            .and_then(|d| d.variant(&sref.variant))
            .expect("カタログにある")
            .capacity_rps
    }
}

/// ゲーム内で置いた EC2 の `InstanceType` を触っている状態。
///
/// 変えると variant も容量も動く（受入3がここに懸かる）。
fn ec2_instance_type() -> (Board, NodeId, EditTarget) {
    let (board, node, logical) = Board::placed("ec2", "t3.micro");
    let d = ledger::find("AWS::EC2::Instance", "InstanceType").expect("台帳にある");
    let current = board.property(&logical, "InstanceType");
    let session = edit::inline_session(d, true, inspector::is_editable_now(d), current, catalog())
        .expect("編集できる");
    let target = EditTarget(Some(Editing::start(
        logical,
        d.name,
        session,
        edit::changes_the_board(d.service, d.name),
    )));
    (board, node, target)
}

/// ゲーム内で置いた Lambda の `MemorySize` を触っている状態。
///
/// 数値の欄なので不正な入力を作れる（`InstanceType` は文字列で何でも通る）。
/// こちらも variant を決めるプロパティなので、盤面まで見られる。
fn lambda_memory_size() -> (Board, NodeId, EditTarget) {
    let (board, node, logical) = Board::placed("lambda", "mem-128");
    let d = ledger::find("AWS::Lambda::Function", "MemorySize").expect("台帳にある");
    let current = board.property(&logical, "MemorySize");
    let session = edit::inline_session(d, true, inspector::is_editable_now(d), current, catalog())
        .expect("編集できる");
    let target = EditTarget(Some(Editing::start(
        logical,
        d.name,
        session,
        edit::changes_the_board(d.service, d.name),
    )));
    (board, node, target)
}

// =============================================================================
// 受入1: 編集ボタンを押さずに値を変えられる
// =============================================================================

/// 選択肢は即時——押した時点で値が決まっているので、確定を待たせる理由が無い。
#[test]
fn a_choice_commits_the_moment_it_is_picked() {
    static D: PropertyDef = def_select();
    let session = edit::begin(&D, None, catalog()).expect("編集できる");
    let mut target = EditTarget(Some(Editing::picked(
        lid("Instance1"),
        D.name,
        session,
        false,
        "host".to_string(),
    )));
    let action = respond(&mut target, EditInput::Picked).expect("即時に確定する");
    assert_eq!(
        committed_value(&action),
        Some(&CfnValue::Str("host".into()))
    );
    // 確定したら閉じる（欄が開きっぱなしだと古い初期値が残る）
    assert!(target.0.is_none());
}

/// トグルも即時。
#[test]
fn a_toggle_commits_the_moment_it_is_flipped() {
    static D: PropertyDef = def_bool();
    let session = edit::begin(&D, Some(&CfnValue::Bool(false)), catalog()).expect("編集できる");
    let mut target = EditTarget(Some(Editing::picked(
        lid("Instance1"),
        D.name,
        session,
        false,
        "true".to_string(),
    )));
    let action = respond(&mut target, EditInput::Picked).expect("即時に確定する");
    assert_eq!(committed_value(&action), Some(&CfnValue::Bool(true)));
}

/// 単行の欄は Enter。
#[test]
fn a_single_line_field_commits_on_enter() {
    static D: PropertyDef = def_text();
    let mut target = opened(&D, Some(&CfnValue::Str("t3.micro".into())));
    type_into(&mut target, "t3.small");
    // 打っただけでは確定しない
    assert!(respond(&mut target, EditInput::Typed).is_none());
    assert!(target.0.is_some(), "打っただけで欄が閉じている");
    let action = respond(&mut target, EditInput::Enter).expect("Enterで確定する");
    assert_eq!(
        committed_value(&action),
        Some(&CfnValue::Str("t3.small".into()))
    );
}

/// 数値も Enter。字面は入力のまま（`1.50` を `1.5` にしない）。
#[test]
fn a_number_field_commits_on_enter_without_rewriting_the_digits() {
    static D: PropertyDef = def_number();
    let mut target = opened(&D, None);
    type_into(&mut target, "1.50");
    let action = respond(&mut target, EditInput::Enter).expect("Enterで確定する");
    let CfnValue::Num(n) = committed_value(&action).expect("値が入る") else {
        panic!("数として確定していない");
    };
    assert_eq!(n.as_str(), "1.50", "字面が書き換わっている");
}

/// 並びは Enter で確定・Shift+Enter で改行。
///
/// 並びは1行1要素なので、Shift+Enter まで確定にすると2件目を足す手立てが無くなる。
#[test]
fn a_scalar_list_commits_on_enter_and_takes_a_new_line_on_shift_enter() {
    static D: PropertyDef = def_list();
    let mut target = opened(&D, None);
    type_into(&mut target, "sg-1");
    assert!(
        respond(&mut target, EditInput::ShiftEnter).is_none(),
        "Shift+Enter で確定してしまうと2件目を足せない"
    );
    type_into(&mut target, "sg-1\nsg-2");
    let action = respond(&mut target, EditInput::Enter).expect("Enterで確定する");
    assert_eq!(
        committed_value(&action),
        Some(&CfnValue::List(vec![
            CfnValue::Str("sg-1".into()),
            CfnValue::Str("sg-2".into()),
        ]))
    );
}

/// JSONだけ Enter を奪わない——改行を入力するので、奪うと1行しか書けない。
#[test]
fn json_does_not_commit_on_plain_enter() {
    static D: PropertyDef = def_json();
    let mut target = opened(&D, None);
    type_into(&mut target, "{\"SubnetIds\": [\"subnet-1\"]}");
    assert!(
        respond(&mut target, EditInput::Enter).is_none(),
        "JSONが Enter で確定している（改行が打てなくなる）"
    );
    assert!(target.0.is_some(), "編集が閉じている");
}

/// JSONは Cmd/Ctrl+Enter で確定する。
#[test]
fn json_commits_on_the_modifier_enter() {
    static D: PropertyDef = def_json();
    let mut target = opened(&D, None);
    type_into(&mut target, "{\"SubnetIds\": [\"subnet-1\"]}");
    let action = respond(&mut target, EditInput::ModEnter).expect("Cmd/Ctrl+Enterで確定する");
    assert!(committed_value(&action).is_some());
}

/// JSONは 保存ボタンでも確定する（押す手立てを残す）。
#[test]
fn json_commits_on_the_save_button() {
    static D: PropertyDef = def_json();
    let mut target = opened(&D, None);
    type_into(&mut target, "[]");
    let action = respond(&mut target, EditInput::Saved).expect("保存で確定する");
    assert_eq!(committed_value(&action), Some(&CfnValue::List(vec![])));
}

/// 確定の規則そのものを1枚で固定する（表が崩れたらここで落ちる）。
#[test]
fn the_commit_rules_hold_for_every_widget() {
    let widgets = [
        Widget::Text,
        Widget::Number,
        Widget::Checkbox,
        Widget::Select(vec!["a".to_string(), "b".to_string()]),
        Widget::ScalarList(ScalarType::Str),
        Widget::RawJson,
    ];
    for w in &widgets {
        // Esc はどの欄でも取消
        assert_eq!(trigger_of(w, EditInput::Escape), Trigger::Cancel, "{w:?}");
        // 打っただけ・改行を入れただけではどの欄でも確定しない
        assert_eq!(trigger_of(w, EditInput::Typed), Trigger::Keep, "{w:?}");
        assert_eq!(trigger_of(w, EditInput::ShiftEnter), Trigger::Keep, "{w:?}");
        // フォーカスアウト・保存・Cmd+Enter はどの欄でも確定を試みる
        for input in [EditInput::FocusLost, EditInput::Saved, EditInput::ModEnter] {
            assert_eq!(trigger_of(w, input), Trigger::Commit, "{w:?} / {input:?}");
        }
        // 即時なのは選択肢とトグルだけ
        let immediate = matches!(w, Widget::Select(_) | Widget::Checkbox);
        assert_eq!(
            trigger_of(w, EditInput::Picked) == Trigger::Commit,
            immediate,
            "即時確定の対象が違う: {w:?}"
        );
        // Enter を奪わないのはJSONだけ
        assert_eq!(
            trigger_of(w, EditInput::Enter) == Trigger::Commit,
            *w != Widget::RawJson,
            "Enterの扱いが違う: {w:?}"
        );
    }
}

// =============================================================================
// 受入2・3: 確定するまで正本もシムも変わらない
// =============================================================================

/// 入力中は正本が1文字も動かない（受入2）。
///
/// `IaCProperties` をまるごと等値で比べる——「そのプロパティだけ見る」だと、
/// 途中で別のリソースへ書いていても通ってしまう。
#[test]
fn nothing_reaches_the_document_until_the_edit_is_committed() {
    let (mut board, _node, mut target) = ec2_instance_type();
    let before = board.properties();
    for step in ["", "t", "t3", "t3.", "t3.sm", "t3.small"] {
        type_into(&mut target, step);
        assert!(
            board.feed(&mut target, EditInput::Typed).is_none(),
            "打っただけで操作が飛んでいる: {step:?}"
        );
        assert_eq!(
            board.properties(),
            before,
            "確定前に正本が変わった: {step:?}"
        );
    }
    // 確定したら入る（ここが動かないと上の検査は空回り）
    board
        .feed(&mut target, EditInput::Enter)
        .expect("Enterで確定する");
    assert_ne!(board.properties(), before, "確定しても正本が変わっていない");
}

/// 入力中は盤面も動かない（受入3）——variant も容量も。
#[test]
fn nothing_reaches_the_board_until_the_edit_is_committed() {
    let (mut board, node, mut target) = ec2_instance_type();
    let variant_before = board.variant_of(node);
    let capacity_before = board.capacity_of(node);
    for step in ["t3", "t3.s", "t3.small"] {
        type_into(&mut target, step);
        board.feed(&mut target, EditInput::Typed);
        assert_eq!(board.variant_of(node), variant_before, "{step:?}");
        assert_eq!(board.capacity_of(node), capacity_before, "{step:?}");
    }
    // 確定したら動く——動かないなら上の検査は何も守っていない
    board
        .feed(&mut target, EditInput::Enter)
        .expect("Enterで確定する");
    assert_eq!(board.variant_of(node), "t3.small");
    assert_ne!(
        board.capacity_of(node),
        capacity_before,
        "容量が動いていない（シムへ届いていない）"
    );
}

/// 欄を通り過ぎただけでは何も起きない。
///
/// 抜けるたびに正本へ書き直すと、同じ値でも再計画が走る。
#[test]
fn passing_through_a_field_without_typing_changes_nothing() {
    let (mut board, node, mut target) = ec2_instance_type();
    let before = board.properties();
    assert!(
        board.feed(&mut target, EditInput::FocusLost).is_none(),
        "触っていない欄が操作を飛ばしている"
    );
    assert_eq!(board.properties(), before);
    assert_eq!(board.variant_of(node), "t3.micro");
    // 欄は閉じる（もう編集していない）
    assert!(target.0.is_none());
}

// =============================================================================
// 受入4: Esc で取消
// =============================================================================

#[test]
fn escape_throws_the_input_away_and_leaves_the_document_alone() {
    let (mut board, node, mut target) = ec2_instance_type();
    let before = board.properties();
    type_into(&mut target, "t3.small");
    assert!(
        board.feed(&mut target, EditInput::Escape).is_none(),
        "Escで確定している"
    );
    assert!(target.0.is_none(), "Escで欄が閉じていない");
    assert_eq!(board.properties(), before, "Escなのに正本が変わった");
    assert_eq!(board.variant_of(node), "t3.micro");
}

/// 不正な値でも Esc は取消（エラーを残して居座らない）。
#[test]
fn escape_cancels_even_when_the_input_is_invalid() {
    static D: PropertyDef = def_number();
    let mut target = opened(&D, None);
    type_into(&mut target, "abc");
    assert!(respond(&mut target, EditInput::Escape).is_none());
    assert!(target.0.is_none(), "Escで閉じていない");
}

// =============================================================================
// 受入5・6: フォーカスアウト
// =============================================================================

/// 不正な値でフォーカスアウトしても、入力とエラーが残る（受入5）。
///
/// 無条件確定にすると「不正な値を黙って捨てる」か「黙って書く」のどちらかになる。
#[test]
fn a_bad_value_survives_the_focus_out_with_its_reason() {
    // 盤面つきで見る（理由はファイル冒頭）
    let (mut board, node, mut target) = lambda_memory_size();
    let before = board.properties();
    let variant_before = board.variant_of(node);
    type_into(&mut target, "1024MB");
    assert!(
        board.feed(&mut target, EditInput::FocusLost).is_none(),
        "不正な値を黙って書いている"
    );
    let open = target
        .0
        .as_ref()
        .expect("編集状態が残っていない（黙って捨てた）");
    assert_eq!(open.input, "1024MB", "入れた字が消えている");
    let reason = open.error.as_deref().expect("理由が出ていない");
    // 入力値は文言に混ぜない——打った字は欄に残っている（`open.input`）。文言は次にすることを言う
    assert_eq!(reason, "数字を入れてください", "直し方が分からない文言");
    assert!(
        !reason.contains("1024MB"),
        "入力値を読み上げている: {reason}"
    );
    assert_eq!(board.properties(), before, "不正な値が正本へ入った");
    assert_eq!(board.variant_of(node), variant_before, "盤面が動いた");
}

/// もう一度直せば確定する（居座って直せなくならない）。
#[test]
fn a_corrected_value_commits_after_the_error() {
    static D: PropertyDef = def_number();
    let mut target = opened(&D, None);
    type_into(&mut target, "abc");
    respond(&mut target, EditInput::FocusLost);
    assert!(target.0.as_ref().unwrap().error.is_some());
    type_into(&mut target, "512");
    let action = respond(&mut target, EditInput::Enter).expect("直したら確定する");
    assert!(committed_value(&action).is_some());
    assert!(target.0.is_none());
}

/// 妥当な値でフォーカスアウトしたら確定する（受入6）。
#[test]
fn a_good_value_commits_on_focus_out() {
    let (mut board, node, mut target) = ec2_instance_type();
    type_into(&mut target, "t3.small");
    let action = board
        .feed(&mut target, EditInput::FocusLost)
        .expect("妥当な値なので確定する");
    assert_eq!(
        committed_value(&action),
        Some(&CfnValue::Str("t3.small".into()))
    );
    assert!(target.0.is_none(), "確定したのに欄が開いたまま");
    assert_eq!(board.variant_of(node), "t3.small");
}

// =============================================================================
// 受入7: 再計画は確定時だけ
// =============================================================================

/// 入力中に `Commit { replan: true }` が飛ばない。
///
/// 1キーごとに再計画すると `1` → `10` → `102` → `1024` の途中で建物と容量を作り直す。
/// 「打っている最中」を見たいので、数を打つ `MemorySize` で見る。
#[test]
fn no_replan_is_asked_for_while_typing() {
    let (mut board, _node, mut target) = lambda_memory_size();
    for step in ["1", "10", "102", "1024"] {
        type_into(&mut target, step);
        for input in [
            EditInput::Typed,
            EditInput::ShiftEnter,
            EditInput::Picked, // 数の欄には来ないが、来ても確定しない
        ] {
            assert!(
                board.feed(&mut target, input).is_none(),
                "入力中に操作が飛んでいる: {step:?} / {input:?}"
            );
        }
    }
    // 確定のときは `replan: true`（`MemorySize` は建物の絵が変わる）
    let action = board
        .feed(&mut target, EditInput::Enter)
        .expect("Enterで確定する");
    assert!(
        matches!(action, EditAction::Commit { replan: true, .. }),
        "確定なのに再計画を頼んでいない: {action:?}"
    );
}

/// 絵が変わらないプロパティは、確定しても再計画を頼まない。
#[test]
fn a_property_that_does_not_change_the_board_never_asks_for_a_replan() {
    let (_board, _node, logical) = Board::placed("ec2", "t3.micro");
    let d = ledger::find("AWS::EC2::Instance", "SecurityGroupIds").expect("台帳にある");
    let session = edit::inline_session(d, true, inspector::is_editable_now(d), None, catalog())
        .expect("編集できる");
    let mut target = EditTarget(Some(Editing::start(
        logical,
        d.name,
        session,
        edit::changes_the_board(d.service, d.name),
    )));
    type_into(&mut target, "sg-1");
    let action = respond(&mut target, EditInput::Enter).expect("Enterで確定する");
    assert!(
        matches!(action, EditAction::Commit { replan: false, .. }),
        "再計画が要らないのに頼んでいる: {action:?}"
    );
}

// =============================================================================
// 受入8: 編集できない行は入力欄を出さない
// =============================================================================

/// `📦保持のみ` に欄を出さない（§5.5.1 と矛盾しない）。
#[test]
fn a_held_only_row_gets_no_field() {
    let d = ledger::find("AWS::EC2::Instance", "Monitoring").expect("台帳にある");
    assert_eq!(d.editability(), ledger::Editability::HeldOnly);
    assert!(
        edit::inline_session(d, true, inspector::is_editable_now(d), None, catalog()).is_none(),
        "📦保持のみ に入力欄が出ている"
    );
}

/// `readOnly` に欄を出さない。
#[test]
fn a_read_only_row_gets_no_field() {
    let d =
        ledger::find("AWS::ElasticLoadBalancingV2::LoadBalancer", "DNSName").expect("台帳にある");
    assert_eq!(d.editability(), ledger::Editability::ReadOnly);
    assert!(
        edit::inline_session(d, true, inspector::is_editable_now(d), None, catalog()).is_none(),
        "readOnly に入力欄が出ている"
    );
}

/// `createOnly` にも欄を出す（docs/54 §11）。
///
/// 欄を消すと `ProtocolType` を変えられず、`websocket` の API Gateway が手では作れない。
/// 代償（デプロイ時の置き換え）はバッジが言う。
#[test]
fn a_create_only_row_still_gets_a_field() {
    let d =
        ledger::find("AWS::ElasticLoadBalancingV2::LoadBalancer", "Scheme").expect("台帳にある");
    assert_eq!(d.editability(), ledger::Editability::CreateOnly);
    assert!(
        edit::inline_session(d, true, inspector::is_editable_now(d), None, catalog()).is_some(),
        "createOnly に入力欄が出ていない"
    );
}

/// 紐付く実体が無い定義にも欄を出さない（docs/18 §5.7 の `bound`）。
#[test]
fn an_unbound_definition_gets_no_field() {
    let d = ledger::find("AWS::EC2::Instance", "InstanceType").expect("台帳にある");
    assert!(
        edit::inline_session(d, true, false, None, catalog()).is_none(),
        "設定先の無い定義に入力欄が出ている"
    );
}

/// 実行フェーズでは欄を出さない（設計フェーズだけ触れる）。
#[test]
fn no_field_outside_the_design_phase() {
    let d = ledger::find("AWS::EC2::Instance", "InstanceType").expect("台帳にある");
    assert!(
        edit::inline_session(d, false, true, None, catalog()).is_none(),
        "実行中に入力欄が出ている"
    );
    assert!(
        edit::inline_session(d, true, true, None, catalog()).is_some(),
        "設計フェーズで欄が出ない（この検査が空回りしている）"
    );
}

// =============================================================================
// 隠した値（`may-secret`）
// =============================================================================

/// 空のまま抜けても、隠した値を潰さない（docs/18 §5.5）。
#[test]
fn leaving_a_masked_field_empty_writes_nothing() {
    static D: PropertyDef = def_masked();
    let mut target = opened(&D, Some(&CfnValue::Str("秘密".into())));
    assert_eq!(
        target.0.as_ref().unwrap().input,
        "",
        "隠した欄が空から始まらない"
    );
    assert!(
        respond(&mut target, EditInput::FocusLost).is_none(),
        "空のまま抜けて操作が飛んでいる（見えていない値を潰す）"
    );
}

// =============================================================================
// 文言・ヒント・候補
// =============================================================================

/// エラーは入力値も内部の詳細も混ぜない——打った値は欄に見えており、serde の
/// `expected value at line 1 column 3` は直し方を教えない。次にすることを言う。
#[test]
fn the_reasons_say_what_to_do_not_what_happened() {
    use game_app::play::project::edit::EditError;

    let cases = [
        (
            EditError::NotANumber {
                input: "1MB".into(),
            },
            "数字を入れてください",
        ),
        (
            EditError::BadJson {
                detail: "expected value at line 1 column 3".into(),
            },
            "JSONの形が違います",
        ),
        (EditError::RequiredCannotBeEmpty, "空にできません"),
    ];
    for (err, want) in cases {
        let text = err.to_string();
        assert_eq!(text, want, "文言が変わった");
        // 打った値を混ぜない——欄に見えている
        assert!(!text.contains("1MB"), "入力値を読み上げている: {text}");
        // 内部の詳細を出さない
        assert!(!text.contains("line 1"), "serde の詳細が漏れている: {text}");
    }
    // 候補は出す——選べるものが分からないと直せない
    let listed = EditError::NotInList {
        input: "x".into(),
        allowed: vec!["Zip".to_string(), "Image".to_string()],
    }
    .to_string();
    assert_eq!(listed, "候補から選んでください: Zip / Image");
    assert!(!listed.contains('x'), "入力値を読み上げている: {listed}");
}

/// ヒントは表示だけ——正本には何も書かない。
///
/// 欄に既定値を入れると、フォーカスアウトで `input != initial` になり、誰も選んでいない値が
/// 正本へ書かれる（docs/20 §1.2 に反する）。
#[test]
fn the_hint_is_only_shown_and_never_written() {
    use game_app::play::project::edit::hint_for;
    use game_app::play::ui::inspector::Widget;
    use iac_core::ledger::ScalarType;

    // `Tags` には具体例を出す
    let tags = ledger::find("AWS::Lambda::Function", "Tags").expect("台帳にある");
    let tags_hint = hint_for(tags, &Widget::RawJson).expect("Tags に例が出ない");
    assert!(tags_hint.contains("Key"), "Tags の例が Key/Value でない");

    // `Key`/`Value` は `Tags` の形。`List(Named)` 一般に出すと嘘になる——
    // `FileSystemConfigs` は `{Arn, LocalMountPath}` で、`Key` も `Value` も無い
    for (ty, name) in [
        ("AWS::Lambda::Function", "FileSystemConfigs"),
        ("AWS::Lambda::Function", "Layers"),
    ] {
        let d = ledger::find(ty, name).expect("台帳にある");
        if let Some(h) = hint_for(d, &Widget::RawJson) {
            assert!(
                !h.contains("Key") && !h.contains("Value"),
                "{name} に Tags の形を見せている: {h}"
            );
        }
    }

    // 並びの欄には打ち方を出す
    let layers = ledger::find("AWS::Lambda::Function", "Layers").expect("台帳にある");
    assert!(
        hint_for(layers, &Widget::ScalarList(ScalarType::Str)).is_some(),
        "並びの欄に打ち方が出ない"
    );
    // バリアントを決めない単純な欄には要らない（`MemorySize` は決め手なので案内が出る。
    // 見たいのは「何でもない欄にヒントを出さない」こと）
    let timeout = ledger::find("AWS::Lambda::Function", "Timeout").expect("台帳にある");
    for w in [Widget::Text, Widget::Number, Widget::Checkbox] {
        assert_eq!(hint_for(timeout, &w), None, "単純な欄にヒントを出している");
    }

    // 触らなければ正本は変わらない——ヒントが見えていても書かれない
    let (mut board, node, _) = Board::placed("lambda", "mem-128");
    let before = board.properties();
    let d = ledger::find("AWS::Lambda::Function", "Tags").expect("台帳にある");
    let mut target = opened(d, None);
    assert!(
        board.feed(&mut target, EditInput::FocusLost).is_none(),
        "ヒントを見ただけで確定した"
    );
    assert_eq!(board.properties(), before, "正本が変わった");
    assert_eq!(board.variant_of(node), "mem-128", "盤面まで変わった");
}

/// `Architectures` は候補から選ぶ。
///
/// 台帳は `array<string>` としか持たない（要素側の候補が生成で落ちる）が、`VARIANT_RULES` が
/// `x86_64` / `arm64` を宣言しているので、新しいリストを作らずにそこから引く。
/// ID や ARN の並びは自由入力のまま。台帳の生成器で `array<enum>` を保つ案は、
/// 得られるのがこの1件だけなので見送った。
#[test]
fn the_architecture_is_picked_from_the_declared_spellings() {
    use game_app::play::ui::inspector::Widget;

    let arch = ledger::find("AWS::Lambda::Function", "Architectures").expect("台帳にある");
    assert!(
        matches!(arch.ty, iac_core::ledger::PropType::List(_)),
        "台帳の型が array でなくなった"
    );

    // 候補つきの欄になる（自由入力ではない）
    let Widget::SelectList(allowed) = edit::edit_widget(arch, None, catalog()) else {
        panic!("候補の欄になっていない（自由入力のまま）");
    };
    assert!(spelled(&allowed, "x86_64"), "既定の字面が候補に無い");
    assert!(spelled(&allowed, "arm64"), "接尾辞の字面が候補に無い");

    // 要素1のリストで書く（docs/22 §4.2 決定4——読むのも要素1だけ）
    let widget = Widget::SelectList(allowed.clone());
    assert_eq!(
        edit::parse_as(&widget, "arm64"),
        Ok(CfnValue::List(vec![CfnValue::Str("arm64".into())])),
        "リストで書いていない"
    );
    // 候補の外は拒む
    assert!(edit::parse_as(&widget, "mips").is_err(), "未対応値を通した");

    // 既にある値は中身だけ出す（`["arm64"]` ではなく `arm64`）
    let current = CfnValue::List(vec![CfnValue::Str("arm64".into())]);
    assert_eq!(edit::initial_input(arch, &widget, Some(&current)), "arm64");

    // 選んだら確定する——`trigger_of` の `Picked` の腕が `_ => Keep` に落ちると、選んでも何も起きない。
    // 置いた Lambda の論理IDを使う——`opened` は `Instance1` 決め打ちなので、
    // そのままだと在りもしないリソースへ書いて盤面が動かない
    let (mut board, node, logical) = Board::placed("lambda", "mem-128");
    let session = edit::inline_session(arch, true, true, None, catalog()).expect("編集できる");
    let mut target = EditTarget(Some(Editing::start(
        logical,
        arch.name,
        session,
        edit::changes_the_board(arch.service, arch.name),
    )));
    target.0.as_mut().expect("開いている").input = "arm64".into();
    let action = board
        .feed(&mut target, EditInput::Picked)
        .expect("選んでも確定しない（Picked が Keep へ落ちている）");
    assert!(
        matches!(action, EditAction::Commit { .. }),
        "確定以外が飛んだ: {action:?}"
    );
    // 盤面まで届く——arm64 を選んだら variant が変わる
    assert_eq!(
        board.variant_of(node),
        "mem-128-arm64",
        "選んだのに盤面が変わらない"
    );

    // ID や ARN の並びは候補を持たない——自由入力のまま。
    // `Select` も見る——候補の欄は2種類あり、片方だけ見ると幹側で在りもしない候補を出しても通る
    for (ty, name) in [
        ("AWS::EC2::Instance", "SecurityGroupIds"),
        ("AWS::AutoScaling::AutoScalingGroup", "TargetGroupARNs"),
    ] {
        let d = ledger::find(ty, name).expect("台帳にある");
        assert!(
            !matches!(
                edit::edit_widget(d, None, catalog()),
                Widget::SelectList(_) | Widget::Select(_)
            ),
            "{name} に在りもしない候補を出している"
        );
    }
}

/// 幹（`InstanceType` / `DBInstanceClass`）は自由入力（2026-08-05 方針変更）。
///
/// カタログに在るのは「シムが再現できる値」であって「実AWSに書ける値」ではない——
/// セレクトにすると `p4d.24xlarge` を書けず、正本が実AWSの値を持てない（docs/22 §4.2）。
/// 代わりにシムが再現できる値は字で言う（`edit::reproducible_note`）。制限はしない。
///
/// `Architectures` はセレクト（実AWSでも2値だけ）。「候補があるから閉じる」ではなく
/// 「宣言した字面が実AWSの値域そのものだから閉じる」という線引きを、ここと
/// `the_architecture_is_picked_from_the_declared_spellings` で挟む。
#[test]
fn the_instance_type_is_free_text_with_a_hint() {
    use game_app::play::project::edit::reproducible_note;
    use game_app::play::ui::inspector::Widget;

    // ① EC2——自由入力（セレクトではない）
    let ec2 = ledger::find("AWS::EC2::Instance", "InstanceType").expect("台帳にある");
    assert_eq!(
        edit::edit_widget(ec2, None, catalog()),
        Widget::Text,
        "`InstanceType` が候補の欄になっている（実AWSの値を書けなくなる）"
    );

    // ② `p4d.24xlarge` を新規に打てる（本命）——候補の欄だと `NotInList` で拒まれる
    let typed = CfnValue::Str("p4d.24xlarge".into());
    assert_eq!(
        edit::parse_as(&Widget::Text, "p4d.24xlarge"),
        Ok(typed.clone()),
        "実AWSで有効な値を欄が拒んでいる"
    );
    // 取り込んだ `p4d.24xlarge` も文字の欄のまま編集できる（JSON欄へ落ちない）
    assert_eq!(
        edit::edit_widget(ec2, Some(&typed), catalog()),
        Widget::Text,
        "候補外の値がJSON欄へ落ちている（自由入力なら落ちる理由が無い）"
    );
    let session = edit::begin(ec2, Some(&typed), catalog()).expect("編集できる");
    assert_eq!(
        session.initial, "p4d.24xlarge",
        "欄に値がそのまま出ていない"
    );
    assert_eq!(
        session.commit(&session.initial),
        Ok(edit::Committed::Set(typed)),
        "出した字を読み直せない"
    );

    // ③ ヒントにカタログの値が出る——閉じない代わりの案内。1件でも欠けたら落とす
    // （一部だけ見ると、カタログを足しても案内が伸びていないことに気付けない）
    let hint = reproducible_note(ec2, &Widget::Text, catalog()).expect("ヒントが出ない");
    for spelling in ["t3.micro", "t3.small", "t3.medium", "c5.large", "m5.large"] {
        assert!(
            hint.contains(spelling),
            "シムが再現できる値 {spelling} がヒントに出ていない: {hint}"
        );
    }
    // 欄の中（`hint_text`）には出さない——欄は折り返せず切れる。長い案内は欄の下に
    // `ui.weak` で出し、欄の中には `[{…}]` のような短い形の見本だけ残す
    assert_eq!(
        edit::hint_for(ec2, &Widget::Text),
        None,
        "長い案内を欄の中へ戻している（幅200pxで切れて読めない）"
    );

    // ④ RDS——こちらも自由入力＋ヒント
    let rds = ledger::find("AWS::RDS::DBInstance", "DBInstanceClass").expect("台帳にある");
    assert_eq!(
        edit::edit_widget(rds, None, catalog()),
        Widget::Text,
        "`DBInstanceClass` が候補の欄になっている"
    );
    let rds_hint = reproducible_note(rds, &Widget::Text, catalog()).expect("ヒントが出ない");
    assert!(
        rds_hint.contains("db.t3.small"),
        "シムが再現できる値がヒントに出ていない: {rds_hint}"
    );

    // ⑤ `Architectures` はセレクトのまま（実AWSでも2値だけなので閉じてよい）
    let arch = ledger::find("AWS::Lambda::Function", "Architectures").expect("台帳にある");
    let Widget::SelectList(allowed) = edit::edit_widget(arch, None, catalog()) else {
        panic!("`Architectures` まで自由入力に戻している");
    };
    assert!(spelled(&allowed, "x86_64") && spelled(&allowed, "arm64"));

    // ⑥ `MemorySize` は数の欄のまま（`Widget::Select` にすると
    // `round_trips` の文字列の腕に当たらず、既存の値が全部JSON欄へ落ちる）。
    // ヒントは出る——欄の形と、字で言うことは別
    let mem = ledger::find("AWS::Lambda::Function", "MemorySize").expect("台帳にある");
    assert_eq!(
        edit::edit_widget(mem, None, catalog()),
        Widget::Number,
        "数の欄が候補の欄になっている"
    );
    let mem_hint = reproducible_note(mem, &Widget::Number, catalog()).expect("ヒントが出ない");
    assert!(
        mem_hint.contains("128") && mem_hint.contains("1024"),
        "数の欄にシムが再現できる値が出ていない: {mem_hint}"
    );
    // 打った 999 はそのまま正本の値になる（欄は拒まない）
    assert_eq!(
        edit::parse_as(&Widget::Number, "999"),
        Ok(CfnValue::num("999").expect("数として読める")),
        "再現できない数を欄が拒んでいる"
    );
}

// =============================================================================
// `variant` は導出値——変える入口は Properties だけ（docs/22 §4.2）
// =============================================================================

/// その行を触っている状態を作る（`ec2_instance_type` / `lambda_memory_size` と同じ組み立て）。
///
/// `chosen` が `Some` なら選択肢を押した状態（`Editing::picked`）——
/// 候補を持つ欄は押した時点で値が決まっている。
fn editing_row(
    board: &Board,
    logical: &LogicalId,
    cfn_type: &str,
    property: &str,
    chosen: Option<&str>,
) -> EditTarget {
    let d = ledger::find(cfn_type, property).expect("台帳にある");
    let session = edit::inline_session(
        d,
        true,
        inspector::is_editable_now(d),
        board.property(logical, d.name),
        catalog(),
    )
    .expect("編集できる");
    let replan = edit::changes_the_board(d.service, d.name);
    EditTarget(Some(match chosen {
        Some(v) => Editing::picked(logical.clone(), d.name, session, replan, v.to_string()),
        None => Editing::start(logical.clone(), d.name, session, replan),
    }))
}

/// 正本を編集すると variant が動く——2つのパーツが同じ1本の入口から届く。
///
/// Properties が唯一の入口——正本を書かずに `variant` だけ差し替える入口があると、
/// シムと書き出す CFn が食い違う。2つを続けて編集して合成されることはここでしか見ていない。
#[test]
fn editing_the_document_moves_the_variant_for_every_part() {
    let (mut board, node, logical) = Board::placed("lambda", "mem-128");
    assert_eq!(board.variant_of(node), "mem-128", "前提: 既定で置いた");

    // ① 幹（`MemorySize`）——数の欄なので Enter で確定
    let mut mem = editing_row(
        &board,
        &logical,
        "AWS::Lambda::Function",
        "MemorySize",
        None,
    );
    type_into(&mut mem, "1024");
    board
        .feed(&mut mem, EditInput::Enter)
        .expect("Enterで確定する");
    assert_eq!(
        board.variant_of(node),
        "mem-1024",
        "`MemorySize` が盤面の variant へ届いていない"
    );

    // ② 接尾辞（`Architectures`）——候補の欄なので押した時点で確定
    let mut arch = editing_row(
        &board,
        &logical,
        "AWS::Lambda::Function",
        "Architectures",
        Some("arm64"),
    );
    board
        .feed(&mut arch, EditInput::Picked)
        .expect("押した時点で確定する");
    assert_eq!(
        board.variant_of(node),
        "mem-1024-arm64",
        "2つのパーツが合成されていない（片方が消えている）"
    );

    // 正本には打った形のまま入る（要素1のリスト・docs/22 §4.2 決定4）
    assert_eq!(
        board.property(&logical, "MemorySize"),
        Some(&CfnValue::num("1024").expect("数として読める"))
    );
    assert_eq!(
        board.property(&logical, "Architectures"),
        Some(&CfnValue::List(vec![CfnValue::Str("arm64".into())]))
    );
}

/// 書き出したテンプレートが、シムを動かしている正本と同じことを言う。
///
/// 上の試験の続き——盤面だけ動いて書き出しが取り残される形を捕まえる。
/// 書き出しを読み直して再導出する——字面を見るだけだと「テンプレートには載っているが、
/// 取り込み直すと別の建物になる」形を見逃す。
#[test]
fn the_exported_template_says_what_the_simulation_is_running_on() {
    let (mut board, node, logical) = Board::placed("lambda", "mem-128");
    let mut mem = editing_row(
        &board,
        &logical,
        "AWS::Lambda::Function",
        "MemorySize",
        None,
    );
    type_into(&mut mem, "1024");
    board
        .feed(&mut mem, EditInput::Enter)
        .expect("Enterで確定する");
    let mut arch = editing_row(
        &board,
        &logical,
        "AWS::Lambda::Function",
        "Architectures",
        Some("arm64"),
    );
    board
        .feed(&mut arch, EditInput::Picked)
        .expect("押した時点で確定する");

    let exported = export_cfn_template(
        board.document.as_ref().expect("正本がある"),
        ExportSource::GameState(&board.bindings),
        &ImportReport::default(),
    )
    .expect("書き出せる");

    // ① 字面: 正本の値がそのまま載っている
    let top: serde_json::Value = serde_json::from_str(&exported.json).expect("JSONとして読める");
    let props = &top["Resources"][logical.as_str()]["Properties"];
    assert_eq!(props["MemorySize"], serde_json::json!(1024));
    assert_eq!(props["Architectures"], serde_json::json!(["arm64"]));

    // ② 意味: 取り込み直すと同じ建物になる（盤面とテンプレートが食い違わない）
    let back = import_cfn_template(&exported.json).expect("読み直せる");
    let plan = iac_core::plan_import(&back.document.resources, &board.catalog).expect("計画できる");
    let entry = plan
        .entries
        .iter()
        .find(|e| e.logical_id == logical)
        .expect("同じ論理IDがある");
    let iac_core::Placement::Placeable { variant, .. } = &entry.placement else {
        panic!("置けない扱いになった: {:?}", entry.placement);
    };
    assert_eq!(
        variant,
        &board.variant_of(node),
        "書き出しから戻すと別の建物になる（シムと書き出しが食い違っている）"
    );
}

// =============================================================================
// 入れ子のプロパティ（docs/60）
// =============================================================================

/// 入れ子の欄が、本番の経路で正しい形の正本になる。
///
/// `ModelSource.CopyFrom` は台帳では1行だが、CFn では入れ子——平らに書くと、トップレベルに
/// `"ModelSource.CopyFrom"` という名前のプロパティが生える（CFn として不正）。
///
/// これが崩れる変異:
///
/// | `edit::apply_to` が `bag.insert(property, …)` に戻る | 平らなキーが生える |
/// |---|---|
/// | `inspector::rows_for` が `bag.get(def.name)` に戻る | 書いてあるのに「未設定」に見える |
/// | `property_edit` が `bag.get(def.name)` に戻る | 行には出るが、欄を開くと空 |
///
/// `plan_import` まで通す——計画側が読めて variant が動くところまでが契約。
#[test]
fn a_nested_property_is_written_into_the_document_as_real_nesting() {
    let (mut board, node, logical) = Board::placed("bedrock", "standard");
    let d = ledger::find(
        "AWS::Bedrock::ApplicationInferenceProfile",
        "ModelSource.CopyFrom",
    )
    .expect("台帳にある");
    assert_eq!(d.name, "ModelSource.CopyFrom", "経路の行を引けている");

    // 置いた直後は未設定（配置は何も書かない）
    assert!(board.property(&logical, "ModelSource").is_none());

    let session = edit::inline_session(d, true, inspector::is_editable_now(d), None, catalog())
        .expect("編集できる");
    let mut target = EditTarget(Some(Editing::start(
        logical.clone(),
        d.name,
        session,
        edit::changes_the_board(d.service, d.name),
    )));
    // `frontier` に落ちる ARN——変化が variant に出るものを選ぶ
    let arn = "arn:aws:bedrock:ap-northeast-1::foundation-model/zai.glm-5";
    type_into(&mut target, arn);
    board.feed(&mut target, EditInput::Typed);
    board
        .feed(&mut target, EditInput::Enter)
        .expect("Enterで確定する");

    // ① 正本が入れ子になっている
    let model_source = board
        .property(&logical, "ModelSource")
        .expect("⚠️ **`ModelSource` が正本に無い**（平らなキーへ書いている）");
    let CfnValue::Map(m) = model_source else {
        panic!("⚠️ **`ModelSource` が入れ子になっていない**: {model_source:?}");
    };
    assert_eq!(
        m.get("CopyFrom"),
        Some(&CfnValue::Str(arn.to_string())),
        "⚠️ **`CopyFrom` が入れ子の中に無い**"
    );

    // ② トップレベルに経路の字面が生えていない
    assert!(
        board.property(&logical, "ModelSource.CopyFrom").is_none(),
        "⚠️ **トップレベルに `\"ModelSource.CopyFrom\"` という名前のプロパティが生えた**"
    );

    // ③ 計画側が読めて、盤面の variant が動く
    assert_eq!(
        board.variant_of(node),
        "frontier",
        "⚠️ **書けたのに計画が読めていない**（variant が既定のまま）"
    );

    // ④ 画面の行に値が出る——`value_at` を直に呼ぶと表示の道を通らないので、
    // 本番と同じ `inspector::iac_details` を通す
    let groups = inspector::iac_details(
        "bedrock",
        &board.properties(),
        std::slice::from_ref(&logical),
    );
    let rows = &groups
        .iter()
        .find(|g| g.short_name == "ApplicationInferenceProfile")
        .expect("推論プロファイルのグループ")
        .instances[0]
        .rows;
    let row = rows
        .iter()
        .find(|r| r.name == "ModelSource.CopyFrom")
        .expect("⚠️ **経路の行が画面に出ていない**");
    assert_eq!(
        row.value.as_deref(),
        Some(arn),
        "⚠️ **書いた値が画面の行に出ない**（「未設定」に見える）"
    );

    // ⑤ 欄を開いたときにも同じ値が入る——`property_edit` が読む道。
    // 行は出るのに欄が空、という壊れ方を止める
    let current = board.property_at(&logical, d.name);
    assert_eq!(
        current,
        Some(&CfnValue::Str(arn.to_string())),
        "⚠️ **欄を開くと空になる**（`property_edit` が平らな名前で読んでいる）"
    );
    assert!(
        edit::inline_session(d, true, inspector::is_editable_now(d), current, catalog()).is_some(),
        "⚠️ **入れ子の欄が開けない**"
    );
}

/// 入れ子を消すと、空になった親も消える。
///
/// `ModelSource: {}` が残ると CFn として不正（`oneOf` の枝が `CopyFrom` を必須にしている）。
///
/// 画面からは消せない（`required` なので `clearable` が断る）ので `remove_from` を直に呼ぶ。
/// 経路を渡されたときに黙って何もしない、という壊れ方を止める。
#[test]
fn removing_a_nested_property_also_removes_the_parent_it_emptied() {
    let (mut board, _node, logical) = Board::placed("bedrock", "standard");
    let document = board.document.as_mut().expect("正本がある");
    let arn = "arn:aws:bedrock:ap-northeast-1::foundation-model/zai.glm-5";
    assert!(edit::apply_to(
        document,
        &logical,
        "ModelSource.CopyFrom",
        edit::Committed::Set(CfnValue::Str(arn.to_string())),
    ));
    assert!(board.property(&logical, "ModelSource").is_some());

    let document = board.document.as_mut().expect("正本がある");
    assert!(
        edit::remove_from(document, &logical, "ModelSource.CopyFrom"),
        "⚠️ **経路を渡すと黙って何もしない**（消えたつもりになる）"
    );
    assert!(
        board.property(&logical, "ModelSource").is_none(),
        "⚠️ **空の `ModelSource: {{}}` が正本に残った**（CFn として不正）"
    );
}

// =============================================================================
// 候補が多いときの見せ方
// =============================================================================

/// 36本の ARN を1行に並べない（1本 70字 × 36 で 2,500字——画面からも診断からもはみ出す）。
///
/// 共通の頭を1度だけ出し、後ろを数本だけ並べて、残りは件数で言う。
/// 崩れる変異: `iac_core::plan::summarize_spellings` を `join(" / ")` に戻す。
#[test]
fn a_long_list_of_spellings_is_folded_so_it_can_be_read() {
    use iac_core::plan::summarize_spellings;

    // 少なければそのまま——畳むのは読めなくなるときだけ
    let few: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
    assert_eq!(summarize_spellings(&few), "a / b / c");

    // Bedrock の実物——共通の頭が `foundation-model/` まで揃う
    let arns: Vec<String> = [
        "zai.glm-5",
        "google.gemma-3-4b-it",
        "openai.gpt-oss-120b-1:0",
        "deepseek.v3-v1:0",
        "minimax.minimax-m2",
        "qwen.qwen3-32b-v1:0",
        "moonshotai.kimi-k2.5",
    ]
    .iter()
    .map(|m| format!("arn:aws:bedrock:ap-northeast-1::foundation-model/{m}"))
    .collect();
    let folded = summarize_spellings(&arns);

    // 短くなっている——元の1/3以下
    let raw = arns.join(" / ");
    assert!(
        folded.chars().count() * 3 < raw.chars().count(),
        "⚠️ **畳めていない**（{} 字 / 元 {} 字）",
        folded.chars().count(),
        raw.chars().count()
    );
    // 打つべき字面の頭が読める——モデルIDだけ出して ARN を隠さない
    assert!(
        folded.contains("arn:aws:bedrock:ap-northeast-1::foundation-model/"),
        "⚠️ **何を打てばよいか読めない**: {folded}"
    );
    // 途中で切らない——`qwen.qwen3-` のような読めない切り方をしない
    assert!(
        folded.contains("zai.glm-5"),
        "先頭の候補が出ていない: {folded}"
    );
    // 残りの件数を言う——「他に在る」ことが分かる
    assert!(
        folded.contains("ほか2件"),
        "⚠️ **残りの件数が出ていない**: {folded}"
    );

    // 共通の頭が無ければ、頭は出さない
    let mixed: Vec<String> = ["a1", "b2", "c3", "d4", "e5", "f6", "g7"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let folded = summarize_spellings(&mixed);
    assert!(
        !folded.contains("… の"),
        "⚠️ **無い頭を作っている**: {folded}"
    );
    assert!(folded.contains("ほか2件"));
}

/// 実機で出た診断が、そのまま読める長さになる（畳まないと 2,500字を超え、1行の診断にならない）。
#[test]
fn the_unsupported_model_diagnostic_fits_on_a_line() {
    let template = r#"{"Resources":{"ChatProfile":{
        "Type":"AWS::Bedrock::ApplicationInferenceProfile",
        "Properties":{
            "InferenceProfileName":"ChatProfile",
            "ModelSource":{"CopyFrom":
                "arn:aws:bedrock:ap-northeast-1::foundation-model/anthropic.claude-3-haiku-20240307-v1:0"}
        }}}}"#;
    let imported = import_cfn_template(template).expect("取り込める");
    let city = CityGraph::default();
    let report = game_app::iac::projection::apply_document_to_board(
        &imported.document,
        catalog(),
        &NodeBindings::new(),
        &Default::default(),
        &mut { city }.graph,
    );
    let line = report
        .unresolved
        .iter()
        .map(|u| u.line())
        .find(|l| l.contains("ModelSource.CopyFrom"))
        .expect("⚠️ **表に無いモデルの報告が無い**");
    // 実測 2,548字 → 337字——畳み方を変えたらここが動く
    assert!(
        line.chars().count() < 360,
        "⚠️ **1行の診断が {} 字ある**（読めない）:\n{line}",
        line.chars().count()
    );
    // 何が書いてあったかは出る
    assert!(
        line.contains("claude-3-haiku"),
        "書いてあった値が出ていない"
    );
    // 打つべき字面の頭も出る
    assert!(
        line.contains("foundation-model/"),
        "何を打てばよいか読めない:\n{line}"
    );
}
