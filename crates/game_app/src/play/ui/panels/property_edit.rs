//! プロパティ編集の部品（行の描画・インライン欄・入力の受け取り。docs/42 §2.11）。
//!
//! 呼び出し元は `detail_iac` の1本だけだが、変える理由が違う——あちらは「何を出すか」、
//! こちらは「どう打たせて、どう受け取るか」。
//!
//! 正本は書かない——確定したことは [`EditAction`](crate::play::project::edit::EditAction) の箱へ
//! 積むだけで、当てるのは `play::project::hud_requests::apply_hud_requests`（`project::apply_edits`）。
//! いつ確定するか（打った字が CFn の正本へ届くか）は `edit::respond` / `edit::trigger_of` が決める（docs/18 §5.8）。

use bevy_egui::egui;
use sim_core::Catalog;

use crate::play::project::edit;

use crate::play::ui::inspector;

/// 入力欄の幅。コンボも同じ幅を宣言する——揃えないと片方だけ右端で切れる。
///
/// パネル幅から計算しない——折り返しはバッジ・名前の長さでも変わるので、計算しても
/// 「必ず収まる」にはならない。固定値ならどのサービスでも同じ幅になる。
const FIELD_WIDTH: f32 = 200.0;

/// `Tags` の1マスの幅。`Key` と `Value` と `×` が右パネルに並ぶ幅——
/// 宣言しないと最初の欄が全部取り、残りがパネルの外へ出て押せなくなる。
const TAG_CELL_WIDTH: f32 = 120.0;

#[allow(clippy::too_many_arguments)] // 行の描画に要るものの列挙
pub(crate) fn iac_property_row(
    ui: &mut egui::Ui,
    row: &inspector::PropertyRow,
    logical_id: Option<&iac_core::LogicalId>,
    props: &iac_core::IaCProperties,
    in_design: bool,
    editing: &mut crate::play::project::edit::EditTarget,
    action: &mut Vec<crate::play::project::edit::EditAction>,
    catalog: &Catalog,
    // 変更処理（`project::apply_edits`）と同じ規則を見る（docs/71 R2-4）
    tune: crate::play::project::TuneRule<'_>,
) {
    // このミッションで型を変えられないなら、型を決める行は編集させない（他の行は編集できる）
    let refused = logical_id
        .and_then(|id| props.get(id))
        .zip(row.def)
        .and_then(|(res, def)| crate::play::project::edit_refusal(tune, &res.cfn_type, def.name));
    let editable_now = row.editable_now && refused.is_none();
    ui.horizontal_wrapped(|ui| {
        // 状態バッジが先頭——何百行並べても「どう扱われているか」が読める。
        // 括弧で囲む——表示名も日本語なので、囲まないと名前と1つの文に見える。
        // `mark()` の字は変えず、囲むのは描くときだけ
        for b in &row.badges {
            ui.label(format!("［{}］", b.mark()))
                .on_hover_text(b.tooltip());
        }
        // 意味の名前で出す（docs/58 §3.6）。正本は CFn のままで、ホバーに `AWS::…::… の …` が出る
        let shown = row.shown_name();
        // 理由と正本の名前は `PropertyRow::name_hover` に束ねてある。編集できないものを編集できそうに
        // 見せず（docs/18 §5.5）、理由も出す——保持のみ / 読み取り専用 / 作成後は変更不可は別の話で、
        // 区別できないと壊れて見える（docs/18 §5.5.1）
        let label = if editable_now {
            ui.strong(shown)
        } else {
            ui.weak(shown)
        };
        match (&refused, row.name_hover()) {
            (Some(why), _) => {
                label.on_hover_text(why.as_str());
            }
            (None, Some(hover)) => {
                label.on_hover_text(hover);
            }
            (None, None) => {}
        }
        // 実体があり、設計フェーズで、定義が分かっているものだけ編集できる。未知プロパティは
        // 触らせない（docs/17 §4）。ここで返る行には入力欄が出ない（docs/18 §5.8 受入8）
        let (Some(id), Some(def)) = (logical_id, row.def) else {
            show_value(ui, row);
            return;
        };
        // 行を組むところと同じ1つを通る（docs/60）——別の読み方をすると、行には値が出ているのに
        // 欄を開くと空になる（`tests/hud_inspector.rs` が見る）
        let current = props
            .get(id)
            .and_then(|r| r.props())
            .and_then(|b| inspector::current_value(b, def));
        // 開いている行は始めたときの欄で読む（`EditSession` の契約。組み直すと出した字と読み方がずれる）
        let open = editing.0.as_ref().is_some_and(|e| e.is(id, def.name));
        let session = match &editing.0 {
            Some(e) if open => Some(e.session.clone()),
            // 欄を出すかの判断は純関数（docs/18 §5.8 受入8）
            _ => edit::inline_session(def, in_design, editable_now, current, catalog),
        };
        let Some(session) = session else {
            // 編集できない理由は名前の脇（上）に出してある
            show_value(ui, row);
            return;
        };
        // 隠した欄は空から始まるので、値が在ることは字で見せる（`••••`）
        if session.masked {
            show_value(ui, row);
        }
        inline_field(ui, id, def, &session, open, editing, action, catalog);
        // 消すのは別の操作（docs/18 §5.5）——空文字での確定は削除ではない。`×`（U+00D7。豆腐に
        // ならない字）だけでは何を消すのか読めないので、ホバーで説明する
        if edit::clearable(def).is_ok()
            && refused.is_none()
            && current.is_some()
            && ui
                .small_button("×")
                .on_hover_text("この項目をテンプレートから消す")
                .clicked()
        {
            action.push(edit::EditAction::Clear {
                logical_id: id.clone(),
                property: def.name,
                replan: edit::changes_the_board(def.service, def.name),
            });
        }
    });
    // 行の下に出す（`horizontal_wrapped` の外）——生の JSON と同じ行に並べると折り返して読めない
    policy_note(ui, row, logical_id, props);
    pattern_note(ui, row, logical_id, props);
    filter_note(ui, row, logical_id, props);
    permission_note(ui, row, logical_id, props);
}

/// 権限の印が出ている理由（docs/55 §6.1）。印は色と形しか持てず、「無い」のか「間違っている」のかは
/// ここでしか言えない。
///
/// 盤面の印とは条件が違う——盤面は `ImportSource` で `Missing` を抑えるが、ここは行を選んで
/// 見ているので抑えない。「印が出ていないのに理由が出る」ことは起こるが、それで正しい。
fn permission_note(
    ui: &mut egui::Ui,
    row: &inspector::PropertyRow,
    logical_id: Option<&iac_core::LogicalId>,
    props: &iac_core::IaCProperties,
) {
    let (Some(def), Some(id)) = (row.def, logical_id) else {
        return;
    };
    let Some(res) = props.get(id) else { return };
    for problem in iac_core::relation::permission_problems(props, id, &res.cfn_type) {
        if problem.property == def.name {
            ui.weak(problem.note());
        }
    }
}

/// 値をそのまま出す（入力欄を出さない行）。
fn show_value(ui: &mut egui::Ui, row: &inspector::PropertyRow) {
    match &row.value {
        Some(v) => {
            ui.label("=");
            // 長い値（ARN など）は真ん中を省き、全文をホバーで出す
            match inspector::ellipsize(v, VALUE_CHARS) {
                Some(short) => {
                    ui.label(short).on_hover_text(v);
                }
                None => {
                    ui.label(v);
                }
            }
        }
        None => {
            ui.weak("(未設定)");
        }
    }
}

/// 1行に出す値の長さ。右パネルの幅から決めた見積もりで、測った値ではない（egui は等幅ではない）。
const VALUE_CHARS: usize = 44;

/// ポリシー本文の1行要約（docs/55 §7）——何文あり、許可と拒否がいくつかを先に言う。
/// 判断は `iac_core::policy` の純関数で、読めなければ「読めませんでした」と出る（0 と数えない）。
fn policy_note(
    ui: &mut egui::Ui,
    row: &inspector::PropertyRow,
    logical_id: Option<&iac_core::LogicalId>,
    props: &iac_core::IaCProperties,
) {
    let Some(def) = row.def else { return };
    if !iac_core::policy::is_policy_document(def.name) {
        return;
    }
    let Some(value) = logical_id
        .and_then(|id| props.get(id))
        .and_then(|r| r.props())
        .and_then(|b| inspector::current_value(b, def))
    else {
        return;
    };
    ui.weak(iac_core::policy::summarize(value).line());
}

/// `EventPattern` の1行要約（docs/56 §7）——何で絞り込んでいるかだけ先に言う。
/// `policy_note` と同じ関数にしない（文法が別物）。合致判定はしない（docs/56 §10）。
fn pattern_note(
    ui: &mut egui::Ui,
    row: &inspector::PropertyRow,
    logical_id: Option<&iac_core::LogicalId>,
    props: &iac_core::IaCProperties,
) {
    let Some(def) = row.def else { return };
    // 型とプロパティの両方で見る——名前だけだと、同名の別物が来たときに嘘の要約が出る
    if def.cfn_type != "AWS::Events::Rule" || def.name != "EventPattern" {
        return;
    }
    let Some(value) = logical_id
        .and_then(|id| props.get(id))
        .and_then(|r| r.props())
        .and_then(|b| inspector::current_value(b, def))
    else {
        return;
    };
    ui.weak(iac_core::rule::summarize_pattern(value).line());
}

/// `FilterPolicy` の1行要約（docs/57 §4.4）。`pattern_note` と別の関数（あちらは入れ子、
/// こちらは平たい表）。合致判定はしない（発火は最大1倍のまま）。
///
/// 同じ名前の欄が `Topic.Subscription[*]` の中と `AWS::SNS::Subscription` に在るが、
/// 台帳の行として立つのは後者だけなので、ここで見るのも後者。
fn filter_note(
    ui: &mut egui::Ui,
    row: &inspector::PropertyRow,
    logical_id: Option<&iac_core::LogicalId>,
    props: &iac_core::IaCProperties,
) {
    let Some(def) = row.def else { return };
    if def.cfn_type != iac_core::topic::SUBSCRIPTION_TYPE || def.name != "FilterPolicy" {
        return;
    }
    let value = logical_id
        .and_then(|id| props.get(id))
        .and_then(|r| r.props())
        .and_then(|b| inspector::current_value(b, def));
    // 書かれていないときも出す——「フィルタが無い＝全部配る」を言わないと、
    // 予測が絞り込みを見ていないことに気づけない
    ui.weak(iac_core::topic::summarize_filter(value).line());
}

#[allow(clippy::too_many_arguments)] // 欄を描くのに要るものの列挙（候補とヒントにカタログが要る）
fn inline_field(
    ui: &mut egui::Ui,
    id: &iac_core::LogicalId,
    def: &'static iac_core::ledger::PropertyDef,
    session: &crate::play::project::edit::EditSession,
    open: bool,
    editing: &mut crate::play::project::edit::EditTarget,
    action: &mut Vec<crate::play::project::edit::EditAction>,
    // ヒントを引くために要る。判断は `edit::hint_for` の1か所で、ここは渡すだけ
    catalog: &Catalog,
) {
    use crate::play::ui::inspector::Widget;

    let replan = edit::changes_the_board(def.service, def.name);
    // 行ごとに固定の id——欄を開いた瞬間に buf の持ち主が入れ替わるので、id が動くと
    // フォーカスが外れて1文字も打てなくなる
    let field_id = ui.make_persistent_id(("iac_inline", id.as_str(), def.name));
    let mut event = None;
    match &session.widget {
        Widget::Checkbox => {
            let mut on = session.initial == "true";
            if ui.checkbox(&mut on, "").changed() {
                if let Some(decided) = edit::take_over(
                    editing,
                    edit::Editing::picked(
                        id.clone(),
                        def.name,
                        session.clone(),
                        replan,
                        on.to_string(),
                    ),
                ) {
                    action.push(decided);
                }
                event = Some(edit::EditInput::Picked);
            }
        }
        // どちらも「候補から1つ選ぶ」——違うのは正本へ書く形だけ（`Select` は文字列・
        // `SelectList` は要素1のリスト。`parse_as` が分ける）。描画を分けると候補の出し方が2か所になる
        Widget::Select(allowed) | Widget::SelectList(allowed) => {
            let mut picked = session.initial.clone();
            // 幅を宣言する——宣言しないと `horizontal_wrapped` が折り返せず、右端で切れて押せなくなる
            egui::ComboBox::from_id_salt(field_id)
                .width(FIELD_WIDTH)
                .selected_text(if picked.is_empty() {
                    "(未設定)"
                } else {
                    picked.as_str()
                })
                .show_ui(ui, |ui| {
                    for v in allowed {
                        ui.selectable_value(&mut picked, v.clone(), v);
                    }
                });
            if picked != session.initial {
                if let Some(decided) = edit::take_over(
                    editing,
                    edit::Editing::picked(id.clone(), def.name, session.clone(), replan, picked),
                ) {
                    action.push(decided);
                }
                event = Some(edit::EditInput::Picked);
            }
        }
        // Key/Value の行の並び（`array<Tag>` だけ・docs/27 §3）。
        //
        // 欄の字面は JSON（`edit::tags_json`）で、行はそこから `edit::tag_rows` が作る——
        // 編集の経路は「文字列1本 → `parse_as`」のまま1つで、変わるのは描き方だけ。
        // 未知フィールドを持つ `Tags` はここへ来ない（`round_trips` が偽になって生 JSON へ落ちる。
        // docs/27 §3.1）
        Widget::TagList => {
            // 縦の器で包む——この関数は `ui.horizontal_wrapped` の中で呼ばれるので、包まずに
            // `ui.horizontal` を並べると行が横へ並ぶ（幅の宣言とは別の穴）
            ui.vertical(|ui| {
                let buf = match editing.0.as_ref() {
                    Some(e) if open => e.input.clone(),
                    _ => session.initial.clone(),
                };
                // 未設定は空の行の並び（`initial_input` が空文字を返す）
                let rows = if buf.trim().is_empty() {
                    Some(Vec::new())
                } else {
                    edit::tag_rows(&buf)
                };
                match rows {
                    Some(mut rows) => {
                        let before = rows.clone();
                        let mut remove = None;
                        for (i, row) in rows.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                // 幅を宣言する（しないと隣の欄と `×` がパネルの外へ押し出される）
                                ui.add(
                                    egui::TextEdit::singleline(&mut row.key)
                                        .id(field_id.with(("k", i)))
                                        .desired_width(TAG_CELL_WIDTH)
                                        .hint_text("キー"),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut row.value)
                                        .id(field_id.with(("v", i)))
                                        .desired_width(TAG_CELL_WIDTH)
                                        .hint_text("値"),
                                );
                                if ui.small_button("×").on_hover_text("この行を消す").clicked()
                                {
                                    remove = Some(i);
                                }
                            });
                        }
                        // 描き終えてから消す——描画の最中に縮めると、後続の行が別の要素を指す
                        if let Some(i) = remove {
                            rows.remove(i);
                        }
                        let added = ui.button("＋ 行を追加").clicked();
                        if added {
                            rows.push(edit::TagRow::default());
                        }
                        if rows != before {
                            if let Some(decided) = edit::take_over(
                                editing,
                                edit::Editing::picked(
                                    id.clone(),
                                    def.name,
                                    session.clone(),
                                    replan,
                                    edit::tags_json(&rows),
                                ),
                            ) {
                                action.push(decided);
                            }
                            // 1行打つたびに確定しない（`Trigger::Keep`）——空の `Key` が正本へ入る。
                            // 確定は下の「決定」で
                            event = Some(edit::EditInput::Typed);
                        }
                        // 押せる「決定」を出す（`RawJson` と同じ。欄が複数あり Enter の持ち主が決まらない）
                        if ui.small_button("決定").clicked() {
                            event = Some(edit::EditInput::Saved);
                        }
                    }
                    // 読めない字面は生の JSON で出す（形を決めつけると、読めなかったぶんが消える）
                    None => {
                        let resp = match editing.0.as_mut() {
                            Some(e) if open => text_field(ui, field_id, true, &mut e.input, None),
                            _ => {
                                let mut scratch = session.initial.clone();
                                let resp = text_field(ui, field_id, true, &mut scratch, None);
                                if (resp.gained_focus() || resp.changed())
                                    && let Some(decided) = edit::take_over(
                                        editing,
                                        edit::Editing::picked(
                                            id.clone(),
                                            def.name,
                                            session.clone(),
                                            replan,
                                            scratch,
                                        ),
                                    )
                                {
                                    action.push(decided);
                                }
                                resp
                            }
                        };
                        event = field_input(ui, &resp);
                        if ui.small_button("決定").clicked() {
                            event = Some(edit::EditInput::Saved);
                        }
                    }
                }
            });
        }
        widget => {
            // 並びと JSON は複数行（並びは1行1要素）
            let multiline = matches!(widget, Widget::ScalarList(_) | Widget::RawJson);
            // 形が分からない欄と、シムが再現できる値のある欄に薄字を出す（表示だけ・`buf` に書かない）
            let hint = edit::hint_for(def, widget);
            let hint = hint.as_deref();
            let resp = match editing.0.as_mut() {
                Some(e) if open => text_field(ui, field_id, multiline, &mut e.input, hint),
                _ => {
                    // まだ誰も触っていない行。いまの値を出し、触られたらこの行が編集の対象になる
                    let mut scratch = session.initial.clone();
                    let resp = text_field(ui, field_id, multiline, &mut scratch, hint);
                    if (resp.gained_focus() || resp.changed())
                        && let Some(decided) = edit::take_over(
                            editing,
                            edit::Editing::picked(
                                id.clone(),
                                def.name,
                                session.clone(),
                                replan,
                                // 同じフレームに打った字を落とさない
                                scratch,
                            ),
                        )
                    {
                        action.push(decided);
                    }
                    resp
                }
            };
            event = field_input(ui, &resp);
            // JSON は Enter で確定しないので、押せる「決定」を出す（docs/18 §5.8）
            if matches!(widget, Widget::RawJson) && ui.small_button("決定").clicked() {
                event = Some(edit::EditInput::Saved);
            }
            // 中身の形を欄の下に出す（docs/38 §5.3）——薄字（`hint_for`）の中だと欄幅で切れる。
            // 要素スキーマが無ければ何も出さない——名前付きなのに実物が文字列なもの
            // （`ConnectionMode`）が在り、推測で形を出すと間違える（docs/38 §3.4）
            if let Some(shape) = edit::element_shape(def) {
                ui.weak(shape);
            }
        }
    }
    // 自分の行が開いているときだけ応える——他の行の編集を巻き添えにしない
    if editing.0.as_ref().is_some_and(|e| e.is(id, def.name))
        && let Some(input) = event
        && let Some(decided) = edit::respond(editing, input)
    {
        action.push(decided);
    }
    // 開いたままの行にだけ、理由とエラーを添える
    let Some(open) = editing.0.as_ref().filter(|e| e.is(id, def.name)) else {
        return;
    };
    if open.session.masked {
        // 見えていない値を空文字で潰さない（docs/18 §5.5）
        ui.weak("入力時のみ置換（保存しない）");
    } else if matches!(
        def.sensitivity,
        iac_core::ledger::Sensitivity::HasSensitiveChild
    ) {
        // 子だけ省かれることを言う（docs/27 §3.2 ③）——`Code` のように中の一部だけが秘密な型は
        // マスクされないが、`redact_for_save` は保存時にその子だけ省く（docs/17 §6.1a）。
        // 言わないと「書いて保存 → 読み直すと消えている」になる。どの子かは書かない
        // （省かれた事実は `OmittedForSave` として書き出しの節が件数付きで出す）
        ui.weak("機密値の項目は保存時に省きます");
    }
    if open.session.as_raw_json {
        // 理由を言う——「文字の欄のはずなのに JSON」は壊れて見える
        ui.weak("参照式のため JSON で編集");
    }
    // 候補で欄を閉じない代わりに字で言う（docs/22 §4.2）。制限ではない（`p4d.24xlarge` はそのまま
    // 正本に入る）ので赤字にしない。欄の中（`hint_text`）に入れない——欄幅で切れ、空欄のときしか出ない
    if let Some(note) = edit::reproducible_note(def, &open.session.widget, catalog) {
        ui.weak(note);
    }
    if let Some(err) = &open.error {
        ui.colored_label(egui::Color32::from_rgb(220, 90, 90), err);
    }
}

fn text_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    multiline: bool,
    buf: &mut String,
    hint: Option<&str>,
) -> egui::Response {
    let field = if multiline {
        // 中身に合わせて伸びる。1行から始める（複数行の欄が並ぶと他の項目が押し出される）
        egui::TextEdit::multiline(buf).desired_rows(1)
    } else {
        egui::TextEdit::singleline(buf)
    };
    // ヒントは表示だけ——`buf` に書くと、触っていないのに確定してしまう
    let field = match hint {
        Some(h) => field.hint_text(h),
        None => field,
    };
    ui.add(field.id(id).desired_width(FIELD_WIDTH))
}

/// egui の出来事を [`edit::EditInput`] に翻訳するだけ。
///
/// 確定するかの判断はここに書かない（`edit::trigger_of` が持つ）——書くと、ゲームを起動しないと
/// 確かめられない規則ができる。
fn field_input(
    ui: &egui::Ui,
    resp: &egui::Response,
) -> Option<crate::play::project::edit::EditInput> {
    use crate::play::project::edit::EditInput;

    let (enter, esc, mods) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
            i.modifiers,
        )
    });
    // 単行の欄は Enter でフォーカスが外れるので、外れた同じフレームも見る
    if resp.has_focus() || resp.lost_focus() {
        if esc {
            return Some(EditInput::Escape);
        }
        if enter {
            return Some(if mods.command {
                EditInput::ModEnter
            } else if mods.shift {
                EditInput::ShiftEnter
            } else {
                EditInput::Enter
            });
        }
    }
    if resp.lost_focus() {
        return Some(EditInput::FocusLost);
    }
    resp.changed().then_some(EditInput::Typed)
}
