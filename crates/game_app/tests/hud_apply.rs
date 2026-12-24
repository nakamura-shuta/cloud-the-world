//! 画面で押した結果が、正本・盤面・走行中のシムへ届く（docs/71 R3-2 まとまり D）。
//!
//! 見るのは押した後の状態だけ——どこで当てているか（`hud_requests::apply_hud_requests` など）
//! の字面には依存させない。「描いている最中に書かない」は型が守る: インスペクタは
//! `&CityGraph`・`&IaCState`・`Option<&SimRes>` しか受けず、意図を返り値で返す。

use super::hud_frame::Hud;
use bevy_egui::egui;
use game_app::dialogs::{FrontDialog, FrontWindow};
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::input::wiring::SelectedEdge;
use game_app::play::placement::SelectedNode;
use game_app::play::simulation::run::SimRes;
use iac_core::LogicalId;
use sim_core::NodeId;

/// 右のインスペクタの左端より右
const RIGHT: f32 = 1150.0;

// =============================================================================
// 道具
// =============================================================================

pub(crate) fn imported() -> Hud {
    let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
    hud.import("apply", crate::hud_inspector::TEMPLATE);
    hud
}

pub(crate) fn in_right(hud: &Hud, pred: impl Fn(&str) -> bool) -> super::hud_frame::Drawn {
    hud.drawn()
        .into_iter()
        .find(|d| d.rect.min.x > RIGHT && pred(&d.text))
        .unwrap_or_else(|| panic!("インスペクタに目当ての字が無い: {:?}", hud.texts()))
}

/// `Web1` を選び、プロパティの欄を開く
pub(crate) fn open_web1_properties(hud: &mut Hud) {
    let node = hud.node_of("Web1");
    hud.select(Some(node));
    let heading = in_right(hud, |t| t.starts_with("プロパティ (")).text;
    hud.toggle(&heading);
    let instance = in_right(hud, |t| t.starts_with("Instance (")).text;
    hud.toggle(&instance);
    // 見出しの「(Web1)」と取り違えないよう、字が完全に一致する行の矢印を押す
    let web = in_right(hud, |t| t == "Web1").rect;
    hud.click_at(egui::pos2(web.min.x - 7.0, web.center().y));
    in_right(hud, |t| t == "インスタンスプロファイル");
}

/// 正本の `Web1` のプロパティ（無ければ `None`）
pub(crate) fn web1_prop(hud: &Hud, name: &str) -> Option<String> {
    let id = LogicalId::parse("Web1").expect("論理ID");
    hud.world()
        .resource::<IaCState>()
        .resources()
        .get(&id)
        .and_then(|r| r.props())
        .and_then(|bag| bag.get(name))
        .map(|v| format!("{v:?}"))
}

/// 名前の行の下にある入力欄（空の欄は字の無い矩形として描かれる）
fn field_below(hud: &Hud, label: &str) -> egui::Rect {
    let row = in_right(hud, |t| t == label).rect;
    hud.drawn()
        .into_iter()
        .filter(|d| d.text.is_empty() && d.rect.min.x > RIGHT && d.rect.min.y > row.max.y)
        .min_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y))
        .unwrap_or_else(|| panic!("「{label}」の欄が無い"))
        .rect
}

/// 名前の行と同じ段にある部品（チェックボックスの字の無い札）
fn widget_beside(hud: &Hud, label: &str) -> egui::Rect {
    let row = in_right(hud, |t| t == label).rect;
    hud.drawn()
        .into_iter()
        .find(|d| {
            d.text.is_empty()
                && d.rect.min.x > row.max.x
                && (d.rect.center().y - row.center().y).abs() < 6.0
        })
        .unwrap_or_else(|| panic!("「{label}」の段に部品が無い"))
        .rect
}

fn type_text(hud: &mut Hud, text: &str) {
    hud.frame(vec![egui::Event::Text(text.into())]);
}

fn press(hud: &mut Hud, key: egui::Key) {
    hud.frame(vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    }]);
    hud.settle();
}

fn selected(hud: &Hud) -> Option<NodeId> {
    hud.world().resource::<SelectedNode>().0
}

fn sim_graph_gate(hud: &Hud, id: NodeId) -> bool {
    hud.world()
        .resource::<SimRes>()
        .sim
        .graph()
        .node(id)
        .expect("シムに建物が居る")
        .gate_open
}

/// 走らせて一時停止する（門の開閉も線の切断も、ここでシムへ届くかが要）
/// 押して離す2フレームだけ回す（描き直さない）
fn press_and_release(hud: &mut Hud, at: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    hud.frame(vec![egui::Event::PointerMoved(at), button(true)]);
    hud.frame(vec![button(false)]);
}

fn run_and_pause(hud: &mut Hud) {
    hud.click("▶ 実行");
    hud.click("∥ 一時停止");
    assert!(
        hud.world().resource::<SimRes>().paused,
        "前提: 一時停止した"
    );
}

// =============================================================================
// 撤去（C の暫定 `the_hud_demolishes_through_the_same_entry_as_the_board` の置き換え）
// =============================================================================

/// インスペクタの「取り外す」は、盤面の右クリックと同じ入口を通る（docs/50 §4.2 判断6）。
///
/// 正本を持つ建物は訊いてから消し、消すときは盤面・正本・対応表から一緒に消す
/// （盤面だけ消すと、対応表に置き去りが残り退場時の保存が丸ごと拒まれる）。
#[test]
fn the_remove_button_asks_then_removes_the_building_and_its_resource() {
    let mut hud = imported();
    let node = hud.node_of("Web1");
    hud.select(Some(node));
    hud.click_exact("取り外す");

    assert!(
        hud.world()
            .resource::<FrontDialog>()
            .is_open(FrontWindow::ConfirmRemove),
        "正本を持つ建物を訊かずに消そうとした"
    );
    hud.must_show("を設計図から削除しますか？");
    assert!(
        hud.world()
            .resource::<CityGraph>()
            .graph
            .node(node)
            .is_some(),
        "訊いている間に盤面から消えた"
    );
    assert!(
        web1_prop(&hud, "InstanceType").is_some(),
        "訊いている間に正本から消えた"
    );

    hud.click_exact("設計図から削除");
    assert!(
        hud.world()
            .resource::<CityGraph>()
            .graph
            .node(node)
            .is_none(),
        "「取り外す」を押しても盤面に残っている"
    );
    let state = hud.world().resource::<IaCState>();
    let id = LogicalId::parse("Web1").expect("論理ID");
    assert!(
        !state.resources().contains(&id),
        "盤面だけ消え、正本にリソースが残っている"
    );
    assert!(
        state.resources_of(node).is_empty(),
        "対応表に消した建物が残っている（退場時の保存が拒まれる）"
    );
    assert_eq!(selected(&hud), None, "消した建物を選んだまま");
}

/// 訊いて「取消」なら、何も消さない
#[test]
fn cancelling_the_remove_keeps_everything() {
    let mut hud = imported();
    let node = hud.node_of("Web1");
    hud.select(Some(node));
    hud.click_exact("取り外す");
    hud.click_exact("取消");
    assert!(
        hud.world()
            .resource::<CityGraph>()
            .graph
            .node(node)
            .is_some()
    );
    assert!(web1_prop(&hud, "InstanceType").is_some());
}

// =============================================================================
// 門・閉じる（`the_node_inspector_returns_its_intents` の置き換え）
// =============================================================================

/// 門を押すと、盤面と走行中のシムの両方が変わる——片方だけだと盤面とシムがずれる
#[test]
fn the_gate_button_flips_the_board_and_the_running_simulation() {
    let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
    let id = {
        let city = hud.world().resource::<CityGraph>();
        city.graph
            .nodes()
            .iter()
            .find(|n| n.service.service != "s3" && n.gate_open)
            .expect("前提: 門のある建物が在る")
            .id
    };
    run_and_pause(&mut hud);
    assert!(sim_graph_gate(&hud, id), "前提: シムでも門が開いている");
    hud.select(Some(id));
    hud.toggle("セキュリティ");
    hud.click_exact("門を閉じる");

    assert!(
        !hud.world()
            .resource::<CityGraph>()
            .graph
            .node(id)
            .expect("建物")
            .gate_open,
        "「門を閉じる」で盤面の門が閉じない"
    );
    assert!(
        !sim_graph_gate(&hud, id),
        "盤面の門は閉じたが、走行中のシムには届いていない"
    );
    assert_eq!(selected(&hud), Some(id), "門を押しただけで選択が外れた");
}

/// 「閉じる」で選択が外れる
#[test]
fn the_close_button_clears_the_selection() {
    let mut hud = imported();
    let node = hud.node_of("Web1");
    hud.select(Some(node));
    let close = in_right(&hud, |t| t == "閉じる").rect;
    hud.click_at(close.center());
    assert_eq!(selected(&hud), None, "「閉じる」を押しても選んだまま");
    assert!(
        hud.world()
            .resource::<CityGraph>()
            .graph
            .node(node)
            .is_some()
    );
}

// =============================================================================
// 線（`the_edge_inspector_does_not_cut_the_board` の置き換え）
// =============================================================================

/// 線を切ると、盤面と走行中のシムの両方から消える
#[test]
fn the_cut_button_removes_the_line_from_the_board_and_the_running_simulation() {
    let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
    let edge = *hud
        .world()
        .resource::<CityGraph>()
        .graph
        .edges()
        .first()
        .expect("前提: 線が在る");
    run_and_pause(&mut hud);
    hud.world_mut().resource_mut::<SelectedEdge>().0 = Some(edge);
    hud.settle();
    hud.click_exact("線を切る（Delete）");

    assert!(
        !hud.world()
            .resource::<CityGraph>()
            .graph
            .edges()
            .contains(&edge),
        "「線を切る」で盤面から消えない"
    );
    assert!(
        !hud.world()
            .resource::<SimRes>()
            .sim
            .graph()
            .edges()
            .contains(&edge),
        "盤面からは消えたが、走行中のシムには残っている"
    );
    assert_eq!(
        hud.world().resource::<SelectedEdge>().0,
        None,
        "切った線を選んだまま"
    );
}

// =============================================================================
// プロパティの行（`the_property_rows_only_emit_edit_actions` の置き換え）
// =============================================================================

/// 打って Enter で正本に入り、Esc なら入らない——確定するまで正本は変えない
#[test]
fn a_typed_value_reaches_the_document_on_enter_and_not_on_escape() {
    let mut hud = imported();
    open_web1_properties(&mut hud);
    assert_eq!(web1_prop(&hud, "IamInstanceProfile"), None, "前提: 空");

    let field = field_below(&hud, "インスタンスプロファイル");
    hud.click_at(field.center());
    type_text(&mut hud, "prof-esc");
    assert_eq!(
        web1_prop(&hud, "IamInstanceProfile"),
        None,
        "打っている途中で正本に入った"
    );
    press(&mut hud, egui::Key::Escape);
    assert_eq!(
        web1_prop(&hud, "IamInstanceProfile"),
        None,
        "Esc で取り消したのに正本に入った"
    );

    let field = field_below(&hud, "インスタンスプロファイル");
    hud.click_at(field.center());
    type_text(&mut hud, "prof-1");
    press(&mut hud, egui::Key::Enter);
    let got = web1_prop(&hud, "IamInstanceProfile").expect("Enter で正本に入らない");
    assert!(got.contains("prof-1"), "入った値が打った値でない: {got}");
}

/// 同じフレームに決まった2件を、両方とも正本へ当てる——打っていた欄から
/// フォーカスが外れるのと、別の行のトグルが押されるのは同じフレームに起きる
#[test]
fn two_edits_decided_in_one_frame_both_reach_the_document() {
    let mut hud = imported();
    open_web1_properties(&mut hud);
    assert_eq!(web1_prop(&hud, "IamInstanceProfile"), None, "前提: 空");
    assert_eq!(web1_prop(&hud, "DisableApiTermination"), None, "前提: 空");

    let field = field_below(&hud, "インスタンスプロファイル");
    hud.click_at(field.center());
    type_text(&mut hud, "prof-2");
    let toggle = widget_beside(&hud, "誤終了の防止");
    hud.click_at(egui::pos2(toggle.min.x - 8.0, toggle.center().y));

    let profile = web1_prop(&hud, "IamInstanceProfile");
    let guard = web1_prop(&hud, "DisableApiTermination");
    assert!(
        profile.as_deref().is_some_and(|v| v.contains("prof-2")),
        "フォーカスが外れた欄の値が正本に入っていない: {profile:?}"
    );
    assert!(
        guard.as_deref().is_some_and(|v| v.contains("true")),
        "同じフレームに押したトグルが正本に入っていない: {guard:?}"
    );
}

/// 打っていた欄から別の欄へ移っても、打った値を落とさない——別の行が編集の対象を
/// 取る前に、開いていた行を確定する
#[test]
fn moving_to_another_field_keeps_what_was_typed() {
    let mut hud = imported();
    open_web1_properties(&mut hud);
    let field = field_below(&hud, "インスタンスプロファイル");
    hud.click_at(field.center());
    type_text(&mut hud, "prof-3");
    let next = in_right(&hud, |t| t == "t3.micro").rect;
    hud.click_at(next.center());
    let profile = web1_prop(&hud, "IamInstanceProfile");
    assert!(
        profile.as_deref().is_some_and(|v| v.contains("prof-3")),
        "別の欄へ移ったら、打った値が消えた: {profile:?}"
    );
    assert!(
        web1_prop(&hud, "InstanceType").is_some_and(|v| v.contains("t3.micro")),
        "移った先の欄の値が変わった"
    );
}

/// 別の欄へ移ったフレームの後も、移った先の欄は開いたまま、続けて打って Enter で確定できる
/// （docs/71 S6 の残り——編集を当てた後に開いている欄を閉じる処理を消してよいかの判断材料）。
///
/// 移った先の欄を押し直さない——押し直すと欄が開き直るので、閉じられていても通ってしまう
#[test]
fn after_moving_to_another_field_the_new_field_stays_open_for_typing() {
    use game_app::play::project::edit::EditTarget;
    let mut hud = imported();
    open_web1_properties(&mut hud);
    let field = field_below(&hud, "インスタンスプロファイル");
    hud.click_at(field.center());
    type_text(&mut hud, "prof-5");
    let next = in_right(&hud, |t| t == "t3.micro").rect;
    hud.click_at(next.center());
    assert!(
        web1_prop(&hud, "IamInstanceProfile").is_some_and(|v| v.contains("prof-5")),
        "前提: 移った時点で、打っていた欄が確定する"
    );
    let open = hud
        .world()
        .resource::<EditTarget>()
        .0
        .as_ref()
        .map(|e| e.property);
    assert_eq!(
        open,
        Some("InstanceType"),
        "⚠️ **移った先の欄が開いていない**——確定と同じフレームに、移った先まで閉じた"
    );
    hud.frame(vec![egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]);
    type_text(&mut hud, "t3.small");
    press(&mut hud, egui::Key::Enter);
    let got = web1_prop(&hud, "InstanceType");
    assert!(
        got.as_deref().is_some_and(|v| v.contains("t3.small")),
        "移った先の欄で続けて打った値が正本に入らない: {got:?}"
    );
}

// =============================================================================
// 上部の型の行（`the_variant_row_is_display_only` の置き換え）
// =============================================================================

/// インスペクタ上部の型の行は表示だけ——押しても正本も盤面の型も変わらない
/// （書ける場所は残す番人 `only_the_projection_writes_the_board_variant` が見る）
#[test]
fn the_variant_summary_is_shown_and_changes_nothing() {
    let mut hud = imported();
    let node = hud.node_of("Web1");
    hud.select(Some(node));
    let summary = in_right(&hud, |t| t.starts_with("処理能力の目安 ")).rect;
    let before = hud.texts();
    let variant = |hud: &Hud| {
        hud.world()
            .resource::<CityGraph>()
            .graph
            .node(node)
            .expect("建物")
            .service
            .variant
            .clone()
    };
    let was = variant(&hud);
    hud.click_at(summary.center());
    assert_eq!(
        hud.texts(),
        before,
        "型の行を押したら画面が変わった（選ぶ窓が開いた）"
    );
    assert_eq!(variant(&hud), was, "型の行を押したら盤面の型が変わった");
    assert!(
        web1_prop(&hud, "InstanceType").is_some_and(|v| v.contains("t3.micro")),
        "型の行を押したら正本の型が変わった"
    );
}

// =============================================================================
// D2 正本と上書きの確定経路（`the_hud_applies_the_edit_to_the_document`・
// `the_hud_updates_the_board_after_a_variant_edit`・
// `the_simulation_override_goes_through_one_reprojection` の置き換え）
// =============================================================================

fn board_variant(hud: &Hud, node: NodeId) -> String {
    hud.world()
        .resource::<CityGraph>()
        .graph
        .node(node)
        .expect("盤面に建物が居る")
        .service
        .variant
        .clone()
}

fn change_count(hud: &Hud) -> u32 {
    hud.world().resource::<CityGraph>().change_count
}

fn declared(hud: &Hud, logical: &str) -> Option<String> {
    let id = LogicalId::parse(logical).expect("論理ID");
    hud.world()
        .resource::<game_app::sim_overrides::SimOverrides>()
        .variant_of(&id)
        .map(str::to_string)
}

fn owner_of(hud: &Hud, logical: &str) -> Option<NodeId> {
    let id = LogicalId::parse(logical).expect("論理ID");
    hud.world().resource::<IaCState>().bindings.owner_of(&id)
}

/// 欄の中身を全部選んで打ち直し、Enter で確定する
pub(crate) fn retype_field(hud: &mut Hud, field: egui::Rect, text: &str) {
    hud.click_at(field.center());
    hud.frame(vec![egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]);
    type_text(hud, text);
    press(hud, egui::Key::Enter);
}

/// 欄で型を変えると、正本・盤面の型・変更回数が一緒に変わる——盤面は正本から射影し直す
/// （1件ずつ盤面へ当てる近道は残す番人 `only_the_projection_writes_the_board_variant` が見る）
#[test]
fn editing_the_instance_type_retypes_the_building_and_counts_one_change() {
    let mut hud = imported();
    let node = hud.node_of("Web1");
    open_web1_properties(&mut hud);
    assert_eq!(board_variant(&hud, node), "t3.micro", "前提");
    let before = change_count(&hud);

    let field = in_right(&hud, |t| t == "t3.micro").rect;
    retype_field(&mut hud, field, "t3.small");
    assert!(
        web1_prop(&hud, "InstanceType").is_some_and(|v| v.contains("t3.small")),
        "欄の値が正本に入っていない: {:?}",
        web1_prop(&hud, "InstanceType")
    );
    assert_eq!(
        board_variant(&hud, node),
        "t3.small",
        "正本は変わったが盤面の型が古いまま"
    );
    assert_eq!(
        change_count(&hud),
        before + 1,
        "型の変更を1回と数えていない"
    );
    assert_eq!(declared(&hud, "Web1"), None, "正本の編集が上書きに入った");

    // 同じ値の打ち直しは数えない
    let field = in_right(&hud, |t| t == "t3.small").rect;
    retype_field(&mut hud, field, "t3.small");
    assert_eq!(
        change_count(&hud),
        before + 1,
        "同じ値の打ち直しを変更と数えた"
    );
}

/// 上書きは盤面の型だけを変え、正本（書き出すもの）は変えない。解除で正本の型へ戻る
#[test]
fn an_override_retypes_the_building_but_not_the_document_and_clears_back() {
    let mut hud = imported();
    let node = hud.node_of("Web1");
    hud.select(Some(node));
    hud.toggle_exact("予測に使うタイプ");
    hud.click_exact("m5.large");

    assert_eq!(
        declared(&hud, "Web1").as_deref(),
        Some("m5.large"),
        "選んだ型が上書きに入らない"
    );
    assert_eq!(
        board_variant(&hud, node),
        "m5.large",
        "上書きしても盤面の型が変わらない"
    );
    assert!(
        web1_prop(&hud, "InstanceType").is_some_and(|v| v.contains("t3.micro")),
        "上書きが正本（書き出すもの）を書き換えた"
    );

    hud.click_exact("設計図の値を使う");
    assert_eq!(
        declared(&hud, "Web1"),
        None,
        "「設計図の値を使う」で上書きが消えない"
    );
    assert_eq!(
        board_variant(&hud, node),
        "t3.micro",
        "解除しても盤面の型が戻らない"
    );
}

/// 上書きで建物が出て、解除で降りる。降りた後も保存できる——降ろす経路が別だと、
/// 対応表に置き去りが残り、次の保存が `BindingToMissingNode` で丸ごと拒まれる
#[test]
fn an_override_brings_a_building_and_withdraws_it_and_the_board_still_saves() {
    let mut hud = imported();
    assert_eq!(
        owner_of(&hud, "Batch1"),
        None,
        "前提: Batch1 は建物にならない型"
    );

    hud.click("Batch1 の予測に使うタイプを選ぶ…");
    hud.click_exact("m5.large");
    let node = owner_of(&hud, "Batch1").expect("上書きで建物が出ない");
    assert_eq!(board_variant(&hud, node), "m5.large");
    hud.click_exact("閉じる");

    hud.select(Some(node));
    hud.toggle_exact("予測に使うタイプ");
    // 押して離したそのフレームで見る——HUD は次のフレームで盤面に無い選択を掃除するので、
    // 描き直してから見ると「降ろした側が選択を外さない」を見逃す
    let back = in_right(&hud, |t| t == "設計図の値を使う").rect.center();
    press_and_release(&mut hud, back);
    assert_eq!(selected(&hud), None, "降りた建物を選んだまま");
    hud.settle();
    assert!(
        hud.world()
            .resource::<CityGraph>()
            .graph
            .node(node)
            .is_none(),
        "解除しても建物が盤面に残っている"
    );
    assert_eq!(
        owner_of(&hud, "Batch1"),
        None,
        "降りた建物が対応表に残っている"
    );

    let at = std::env::temp_dir()
        .join("cloud-universe-hud-apply")
        .join("withdrawn.ron");
    std::fs::create_dir_all(at.parent().expect("親")).expect("置き場");
    std::fs::remove_file(&at).ok();
    hud.world_mut()
        .insert_resource(game_app::persistence::sandbox::SandboxSaveFile(Some(
            at.clone(),
        )));
    hud.open(FrontWindow::File);
    hud.click("盤面を保存");
    hud.run(game_app::play::ui::windows::save::run_save);
    assert!(
        at.exists() && !hud.is_visible("保存できませんでした"),
        "降ろした後の盤面を保存できない: {:?}",
        hud.texts()
    );
}

// =============================================================================
// D3 走行中のシムへ届く（`the_entrance_reaches_the_running_simulation`・
// `the_demand_region_is_applied_through_one_entry` の置き換え）
// =============================================================================

/// 名前の札と同じ段の、右にある入力欄（中身があってもなくても）
pub(crate) fn field_right_of(hud: &Hud, label: &str) -> egui::Rect {
    let row = in_right(hud, |t| t == label).rect;
    hud.drawn()
        .into_iter()
        .filter(|d| d.rect.min.x > row.max.x && (d.rect.center().y - row.center().y).abs() < 6.0)
        .min_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x))
        .unwrap_or_else(|| panic!("「{label}」の段に欄が無い"))
        .rect
}

/// 欄を全部選んで打ち直す（確定はしない）
pub(crate) fn overwrite(hud: &mut Hud, field: egui::Rect, text: &str) {
    hud.click_at(field.center());
    hud.frame(vec![egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]);
    type_text(hud, text);
}

fn node_of_service(hud: &Hud, service: &str) -> NodeId {
    hud.world()
        .resource::<CityGraph>()
        .graph
        .nodes()
        .iter()
        .find(|n| n.service.service == service)
        .unwrap_or_else(|| panic!("前提: {service} がある"))
        .id
}

fn in_sim(hud: &Hud, id: NodeId) -> sim_core::Node {
    hud.world()
        .resource::<SimRes>()
        .sim
        .graph()
        .node(id)
        .expect("シムに建物が居る")
        .clone()
}

pub(crate) fn on_board(hud: &Hud, id: NodeId) -> sim_core::Node {
    hud.world()
        .resource::<CityGraph>()
        .graph
        .node(id)
        .expect("盤面に建物が居る")
        .clone()
}

/// 名前の札と同じ段の、右にある入力欄の字
pub(crate) fn field_text_right_of(hud: &Hud, label: &str) -> String {
    let row = in_right(hud, |t| t == label).rect;
    hud.drawn()
        .into_iter()
        .filter(|d| d.rect.min.x > row.max.x && (d.rect.center().y - row.center().y).abs() < 6.0)
        .min_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x))
        .unwrap_or_else(|| panic!("「{label}」の段に欄が無い"))
        .text
}

/// 入り直すと、トークン量の欄は前回打った値ではなく、いまの盤面の値を出す。
///
/// 入り直すと `NodeId` は 0 から振り直されるので、同じテンプレートなら同じ建物が同じ ID を持つ。
/// 欄が ID だけで「同じ欄か」を決めると、前回の数字が残る（`TrafficInput` と同じ理由・docs/25 §7）
#[test]
fn reentering_shows_the_new_board_tokens_not_the_last_typed_ones() {
    let mut hud = imported();
    let before = hud.node_of("Profile1");
    hud.select(Some(before));
    let field = field_right_of(&hud, "入力");
    overwrite(&mut hud, field, "900");
    hud.click_exact("決定");
    assert_eq!(
        on_board(&hud, before).tokens.map(|t| t.input_per_request),
        Some(900.0),
        "前提: 1回目のプレイで 900 が入った"
    );

    for state in [game_app::GameState::Title, game_app::GameState::InGame] {
        hud.world_mut()
            .resource_mut::<bevy::prelude::NextState<game_app::GameState>>()
            .set(state);
        hud.settle();
    }
    hud.import("apply", crate::hud_inspector::TEMPLATE);
    let after = hud.node_of("Profile1");
    assert_eq!(
        after, before,
        "前提: 入り直しても同じ建物は同じ NodeId を持つ（違うならこの試験は何も見ていない）"
    );
    let now = on_board(&hud, after).tokens;
    assert_eq!(now, None, "前提: 入り直した盤面のトークン量は既定");
    hud.select(Some(after));
    hud.settle();
    let expected = sim_core::TokenUsage::GAME_DEFAULT
        .input_per_request
        .to_string();
    assert_eq!(
        field_text_right_of(&hud, "入力"),
        expected,
        "⚠️ **入り直したのに、トークン量の欄が前回打った値のまま**"
    );
}

/// 一時停止中に入口の量を決めると、走行中のシムまで届く——`Simulation` は生成時に
/// 盤面を写して持つので、盤面だけ直しても走っているシムは変わらない
#[test]
fn the_entrance_set_while_paused_reaches_the_running_simulation() {
    let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
    let alb = node_of_service(&hud, "alb");
    run_and_pause(&mut hud);
    hud.select(Some(alb));
    hud.toggle("想定の入口");
    let field = field_right_of(&hud, "毎秒のリクエスト数");
    overwrite(&mut hud, field, "77");
    hud.click_exact("入力を上乗せ");

    let board = on_board(&hud, alb).traffic.map(|t| t.rps);
    let sim = in_sim(&hud, alb).traffic.map(|t| t.rps);
    assert_eq!(board, Some(77.0), "「入力を上乗せ」で盤面に入らない");
    assert_eq!(
        sim,
        Some(77.0),
        "盤面には入ったが、走行中のシムに届いていない"
    );
}

/// トークン量も同じく走行中のシムまで届く——Bedrock の課金の本体（docs/60 §3.1）
#[test]
fn the_tokens_set_while_paused_reach_the_running_simulation() {
    let mut hud = imported();
    let profile = hud.node_of("Profile1");
    run_and_pause(&mut hud);
    hud.select(Some(profile));
    let field = field_right_of(&hud, "入力");
    overwrite(&mut hud, field, "900");
    hud.click_exact("決定");

    let board = on_board(&hud, profile).tokens.map(|t| t.input_per_request);
    let sim = in_sim(&hud, profile).tokens.map(|t| t.input_per_request);
    assert_eq!(board, Some(900.0), "「決定」で盤面にトークン量が入らない");
    assert_eq!(
        sim,
        Some(900.0),
        "盤面には入ったが、走行中のシムに届いていない"
    );
}

/// リクエスト元の地域は、画面の状態・次のシムの `Mission`・走行中のシムの3つへ届く
/// （走行中のシムへの届けが漏れたことがある）
#[test]
fn the_demand_region_reaches_all_three_places() {
    let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
    run_and_pause(&mut hud);
    let from = hud
        .world()
        .resource::<game_app::play::SandboxSetup>()
        .demand_region
        .clone();
    let to = hud
        .world()
        .resource::<game_app::content::CatalogRes>()
        .0
        .regions
        .iter()
        .map(|r| r.id.clone())
        .find(|id| *id != from)
        .expect("前提: 地域が2つ以上ある");

    let combo = hud
        .drawn()
        .into_iter()
        .find(|d| d.rect.min.x < 320.0 && d.text.ends_with(&format!("({from})")))
        .unwrap_or_else(|| panic!("リクエスト元の選択が無い: {:?}", hud.texts()))
        .rect;
    hud.click_at(combo.center());
    let pick = hud
        .drawn()
        .into_iter()
        .find(|d| d.text.ends_with(&format!("({to})")))
        .unwrap_or_else(|| panic!("選択肢に {to} が無い: {:?}", hud.texts()))
        .rect;
    hud.click_at(pick.center());

    let setup = hud
        .world()
        .resource::<game_app::play::SandboxSetup>()
        .demand_region
        .clone();
    let mission = hud
        .world()
        .resource::<game_app::content::MissionRes>()
        .0
        .demand_region
        .clone();
    let running = hud
        .world()
        .resource::<SimRes>()
        .sim
        .mission()
        .demand_region
        .clone();
    assert_eq!(setup, to, "画面の状態に届いていない");
    assert_eq!(
        mission.as_deref(),
        Some(to.as_str()),
        "次のシムの Mission に届いていない"
    );
    assert_eq!(
        running.as_deref(),
        Some(to.as_str()),
        "走行中のシムに届いていない"
    );
}

// =============================================================================
// D4 同じフレームの全件（`the_simulation_edits_are_applied_after_the_panels_are_drawn` の置き換え）
// =============================================================================

/// 同じフレームに決まった SIMULATION の操作を、全部当てる——トークン量の欄は
/// フォーカスが外れたときに確定するので、「予測に使うタイプ」の候補のクリックと同じフレームに
/// 2件決まる。1件しか当てないと、後ろが黙って消える
#[test]
fn two_simulation_edits_decided_in_one_frame_both_apply() {
    let mut hud = imported();
    let profile = hud.node_of("Profile1");
    hud.select(Some(profile));
    hud.toggle_exact("予測に使うタイプ");
    let field = field_right_of(&hud, "入力");
    overwrite(&mut hud, field, "900");
    let at = in_right(&hud, |t| t == "standard").rect.center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // 1フレームに全部送る——分けると2件が別のフレームに決まり、1件しか当てない実装でも通る
    hud.frame(vec![
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerMoved(at),
        button(true),
        button(false),
    ]);
    // そのフレームの直後に見る（settle しない）——捨てたトークン量は欄に残っているので
    // 次のフレームでもう一度確定され、描き直してから見ると1件しか当てない実装でも通る

    assert_eq!(
        declared(&hud, "Profile1").as_deref(),
        Some("standard"),
        "押した候補が上書きに入っていない"
    );
    assert_eq!(
        on_board(&hud, profile).tokens.map(|t| t.input_per_request),
        Some(900.0),
        "同じフレームに確定したトークン量が、そのフレームで当たっていない（捨てている）"
    );
}

// =============================================================================
// ネットワークの確認窓（docs/71 R6-1d で足した）
//
// 確認窓の答えは HUD が頼みごととして積み、`hud_requests::apply_hud_requests` が正本へ当てる。
// 窓で押してから正本が変わるまでを通しで見る（HUD の中だけ・当てる系統の中だけ、の
// どちらが抜けても落ちる）。
// =============================================================================

fn count_of_type(hud: &Hud, cfn_type: &str) -> usize {
    hud.world()
        .resource::<IaCState>()
        .resources()
        .iter()
        .filter(|(_, r)| r.cfn_type == cfn_type)
        .count()
}

fn front_open(hud: &Hud, window: FrontWindow) -> bool {
    hud.world().resource::<FrontDialog>().is_open(window)
}

/// 「Route Table を作る」は確認を経て正本に入る。取消なら何も作らない
#[test]
fn a_network_operation_reaches_the_document_after_the_confirmation() {
    for (button, made) in [("作る", 1), ("取消", 0)] {
        let mut hud = imported();
        let web = hud.node_of("Web1");
        hud.select(Some(web));
        let before = count_of_type(&hud, "AWS::EC2::RouteTable");
        // 節は畳んで始まる
        hud.toggle("ネットワーク");
        hud.click("Route Table を作る");
        assert!(
            front_open(&hud, FrontWindow::ConfirmNetworkOp),
            "作る前に訊いていない"
        );
        assert_eq!(
            count_of_type(&hud, "AWS::EC2::RouteTable"),
            before,
            "訊いている間に作った"
        );
        hud.click_exact(button);
        assert_eq!(
            count_of_type(&hud, "AWS::EC2::RouteTable"),
            before + made,
            "「{button}」を押した後の Route Table の数が違う"
        );
        assert!(
            !front_open(&hud, FrontWindow::ConfirmNetworkOp),
            "「{button}」を押しても窓が閉じない"
        );
    }
}

/// 欠けた既定ネットワークは、確認を経て正本へ戻る（サンドボックスだけ）。取消なら戻さない
#[test]
fn the_default_network_comes_back_after_the_confirmation() {
    let private = LogicalId::parse(game_app::iac::author::SANDBOX_PRIVATE_SUBNET).expect("論理ID");
    for (button, back) in [("追加する", true), ("取消", false)] {
        let mut hud = Hud::sandbox();
        assert!(
            hud.world()
                .resource::<IaCState>()
                .resources()
                .get(&private)
                .is_some(),
            "前提: サンドボックスは既定ネットワークを持って始まる"
        );
        hud.world_mut()
            .resource_mut::<IaCState>()
            .document
            .as_mut()
            .expect("サンドボックスの正本")
            .resources
            .remove(&private);
        hud.settle();
        hud.click("不足しているネットワーク部品を追加（1件）");
        assert!(
            front_open(&hud, FrontWindow::ConfirmRestoreNetwork),
            "戻す前に訊いていない"
        );
        hud.click_exact(button);
        assert_eq!(
            hud.world()
                .resource::<IaCState>()
                .resources()
                .get(&private)
                .is_some(),
            back,
            "「{button}」を押した後の既定ネットワークが違う"
        );
        assert!(
            !front_open(&hud, FrontWindow::ConfirmRestoreNetwork),
            "「{button}」を押しても窓が閉じない"
        );
    }
}

// =============================================================================
// 欄の編集と Subnet の移動を当てる（docs/71 R6-1e で足した）
//
// 確定した編集は HUD が頼みごととして積み、`hud_requests::apply_hud_requests` が正本へ当てる。
// =============================================================================

const TWO_SUBNETS: &str = r#"{"Resources":{
 "Vpc1":{"Type":"AWS::EC2::VPC","Properties":{"CidrBlock":"10.0.0.0/16"}},
 "SubA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc1"},"CidrBlock":"10.0.1.0/24"}},
 "SubB":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc1"},"CidrBlock":"10.0.2.0/24"}},
 "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro","SubnetId":{"Ref":"SubA"}}}
}}"#;

fn subnet_of(hud: &Hud, logical: &str) -> Option<String> {
    let id = LogicalId::parse(logical).expect("論理ID");
    iac_core::enclosure::subnet_of(hud.world().resource::<IaCState>().resources(), &id)
        .map(|s| s.as_str().to_string())
}

/// Subnet の移動は、確認窓で「移す」を押すと正本と盤面へ届く。取消なら何も変えない
#[test]
fn a_subnet_move_confirmed_in_the_window_rewrites_the_document() {
    use game_app::play::placement::subnet_move_window::{PendingMove, PendingSubnetMove};
    for (button, moved) in [("移す", true), ("取消", false)] {
        let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
        hud.import("subnets", TWO_SUBNETS);
        assert_eq!(subnet_of(&hud, "Web1").as_deref(), Some("SubA"), "前提");
        let web = hud.node_of("Web1");
        let from = hud.world().resource::<CityGraph>().pos[&web];
        let to_cell = (from.0 + 1, from.1);
        let iac_core::subnet_move::DropOutcome::Confirm(mv) = iac_core::subnet_move::decide(
            hud.world().resource::<IaCState>().resources(),
            &LogicalId::parse("Web1").expect("論理ID"),
            Some(&LogicalId::parse("SubB").expect("論理ID")),
        ) else {
            panic!("前提: SubA から SubB へは確認を経て移せる");
        };
        hud.world_mut().resource_mut::<PendingSubnetMove>().0 = Some(PendingMove {
            node: web,
            to_cell,
            mv,
        });
        hud.world_mut()
            .resource_mut::<FrontDialog>()
            .open(FrontWindow::ConfirmSubnetMove);
        hud.settle();
        hud.click_exact(button);
        assert_eq!(
            subnet_of(&hud, "Web1").as_deref(),
            Some(if moved { "SubB" } else { "SubA" }),
            "「{button}」を押した後の正本の Subnet が違う"
        );
        assert_eq!(
            hud.world().resource::<CityGraph>().pos[&web],
            if moved { to_cell } else { from },
            "「{button}」を押した後の盤面の位置が違う"
        );
        assert!(
            !front_open(&hud, FrontWindow::ConfirmSubnetMove),
            "「{button}」を押しても窓が閉じない"
        );
    }
}

/// ミッションで型を変えさせない編集は、正本へ入れずに報せる（docs/71 R2-4）。
///
/// 画面では欄を止めているので押しては届かない——当てる系統の契約として、頼みごとへ直に積む
#[test]
fn a_refused_edit_is_not_applied_and_is_told() {
    let mut hud = imported_under_a_mission_that_tunes_nothing();
    hud.world_mut()
        .resource_mut::<game_app::play::project::hud_requests::HudRequests>()
        .edits
        .push(game_app::play::project::edit::EditAction::Commit {
            logical_id: LogicalId::parse("Web1").expect("論理ID"),
            property: "InstanceType",
            committed: game_app::play::project::edit::Committed::Set(iac_core::cfn::CfnValue::Str(
                "t3.small".into(),
            )),
            replan: true,
        });
    hud.settle();
    let written = hud
        .world()
        .resource::<IaCState>()
        .resources()
        .get(&LogicalId::parse("Web1").expect("論理ID"))
        .and_then(|r| r.properties.as_ref())
        .and_then(|p| p.get("InstanceType"))
        .cloned();
    assert_eq!(
        written,
        Some(iac_core::cfn::CfnValue::Str("t3.micro".into())),
        "断るはずの型の変更が正本に入った"
    );
    let told = hud
        .world()
        .resource::<game_app::play::diagnostics::notice::Notices>()
        .get(game_app::play::diagnostics::notice::Topic::Board)
        .cloned();
    assert!(
        told.as_ref()
            .is_some_and(|n| n.style == game_app::play::diagnostics::notice::NoticeStyle::Failure),
        "断った編集を報せていない: {told:?}"
    );
}

/// 取り込んだ盤面を、何の型も変えさせないミッションの決まりで扱う。
/// 取り込みはサンドボックスでしかできないので、取り込んだ後で切り替える
fn imported_under_a_mission_that_tunes_nothing() -> Hud {
    let mut hud = imported();
    *hud.world_mut()
        .resource_mut::<game_app::content::PlaySource>() = game_app::content::PlaySource::Mission;
    {
        let mut mission = hud
            .world_mut()
            .resource_mut::<game_app::content::MissionRes>();
        mission.0.placeable.clear();
        mission.0.editable_variants.clear();
    }
    hud.world_mut()
        .resource_mut::<game_app::play::diagnostics::notice::Notices>()
        .clear_all();
    hud
}

/// ミッションで型を変えさせない上書きは、当てずに報せる（docs/71 R2-4・R6-1h）。
///
/// 画面では「予測に使うタイプ」を止めているので押しては届かない——当てる系統の契約として、頼みごとへ直に積む
#[test]
fn a_refused_override_is_not_applied_and_is_told() {
    let mut hud = imported_under_a_mission_that_tunes_nothing();
    hud.world_mut()
        .resource_mut::<game_app::play::project::hud_requests::HudRequests>()
        .sim_edits
        .push(game_app::play::ui::sim_section::SimEdit::SetVariant {
            logical_id: LogicalId::parse("Web1").expect("論理ID"),
            variant: "t3.small".into(),
        });
    hud.settle();
    assert_eq!(declared(&hud, "Web1"), None, "断るはずの上書きが入った");
    let told = hud
        .world()
        .resource::<game_app::play::diagnostics::notice::Notices>()
        .get(game_app::play::diagnostics::notice::Topic::Board)
        .cloned();
    assert!(
        told.as_ref()
            .is_some_and(|n| n.style == game_app::play::diagnostics::notice::NoticeStyle::Failure),
        "断った上書きを報せていない: {told:?}"
    );
}
