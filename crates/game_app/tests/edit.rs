//! プロパティの編集（docs/18 §5.5・2026-08-02）。
//!
//! 守るのは3つ:
//!
//! 1. 編集できないものを編集させない（`readOnly` / 秘密）
//! 2. 必要以上に値を書き換えない（`1.50` を `1.5` にしない）
//! 3. 秘密の値を画面へ出さない（`may-secret` の欄は空から始まる）

use game_app::play::project::edit::{
    Committed, EditError, NotEditable, begin, changes_the_board, clearable, edit_widget, editable,
    parse_as,
};

/// `commit` の結果から値を取り出す（変えないなら失敗させる）。
fn value_of(committed: Committed) -> CfnValue {
    match committed {
        Committed::Set(v) => v,
        Committed::Unchanged => panic!("変えないことになっている"),
    }
}
use game_app::play::ui::inspector::Widget;
use iac_core::cfn::{CfnValue, NumLexeme};
use sim_core::catalog::Catalog;

/// 候補を引くためのカタログ（本番と同じ埋め込み・1度だけ読む）。
///
/// 手で組まないのは、`InstanceType` の候補が実際に出荷するカタログのバリアントIDだから
/// （`plan::variant_spellings`）。
fn catalog() -> &'static Catalog {
    static CATALOG: std::sync::LazyLock<Catalog> = std::sync::LazyLock::new(Catalog::slice_default);
    &CATALOG
}
use iac_core::ledger::{
    PropFlags, PropType, PropertyDef, ScalarType, Sensitivity, SimEffect, State,
};

/// 台帳の1行を組み立てる（実物の行と同じ形）。
fn def(ty: PropType, flags: PropFlags, sensitivity: Sensitivity) -> PropertyDef {
    PropertyDef {
        cfn_type: "AWS::EC2::Instance",
        service: "ec2",
        name: "Test",
        ty,
        flags,
        state: State::Modeled,
        sim_effect: SimEffect::Effective,
        sensitivity,
        cdk_prop: "",
        cli_flag: "",
        note: "",
    }
}

/// 制約なしのフラグ（台帳で最多の形）。
const NO_FLAGS: PropFlags = PropFlags {
    required: false,
    create_only: false,
    read_only: false,
    write_only: false,
    deprecated: false,
};

fn plain(ty: PropType) -> PropertyDef {
    def(ty, NO_FLAGS, Sensitivity::Normal)
}

fn text() -> PropertyDef {
    plain(PropType::Scalar(ScalarType::Str))
}

// =============================================================================
// 本命1: 編集できないものを編集させない
// =============================================================================

#[test]
fn a_read_only_property_cannot_be_edited() {
    // 実物でも設定できない出力値（`Arn` など）
    let d = def(
        PropType::Scalar(ScalarType::Str),
        PropFlags {
            read_only: true,
            ..NO_FLAGS
        },
        Sensitivity::Normal,
    );
    assert_eq!(editable(&d), Err(NotEditable::ReadOnly));
    assert_eq!(
        begin(&d, None, catalog()).unwrap_err(),
        NotEditable::ReadOnly
    );
    // 置く前でも編集できない（`createOnly` と違う）
    assert_eq!(editable(&d), Err(NotEditable::ReadOnly));
}

/// `createOnly` でも止めない（docs/54 §11）。
///
/// 止めると `ProtocolType` が変えられず、`websocket` の API Gateway が手では二度と作れない。
/// ここで編むのはテンプレートであって動いている実物ではない——代償（デプロイ時の置き換え）は
/// バッジが言う（`inspector::Badge::CreateOnly` の文言を `tests/held_only.rs` が固定している）。
#[test]
fn a_create_only_property_can_still_be_edited() {
    let d = def(
        PropType::Scalar(ScalarType::Str),
        PropFlags {
            create_only: true,
            ..NO_FLAGS
        },
        Sensitivity::Normal,
    );
    assert!(editable(&d).is_ok(), "createOnly を止めている");
    // 消すこともできる——止める理由が同じなので、片方だけ残さない
    assert!(clearable(&d).is_ok(), "createOnly の削除を止めている");
}

#[test]
fn a_secret_cannot_be_edited_because_it_is_not_held() {
    // `MasterUserPassword` は取り込みで捨てている——入れる先が正本に無い
    let d = def(
        PropType::Scalar(ScalarType::Str),
        NO_FLAGS,
        Sensitivity::Secret,
    );
    assert_eq!(editable(&d), Err(NotEditable::SecretNotHeld));
}

#[test]
fn a_may_secret_can_be_edited() {
    // `UserData` は保持しているので編集できる（感度は編集可否と別の軸・docs/18 §5.5）
    let d = def(
        PropType::Scalar(ScalarType::Str),
        NO_FLAGS,
        Sensitivity::MaySecret,
    );
    assert!(editable(&d).is_ok());
}

#[test]
fn deprecated_and_required_do_not_stop_the_edit() {
    // 直交する軸——非推奨でも設定はできる（docs/15）。required は空にできないだけ
    for flags in [
        PropFlags {
            deprecated: true,
            ..NO_FLAGS
        },
        PropFlags {
            required: true,
            ..NO_FLAGS
        },
    ] {
        let d = def(
            PropType::Scalar(ScalarType::Str),
            flags,
            Sensitivity::Normal,
        );
        assert!(editable(&d).is_ok(), "{flags:?}");
    }
}

#[test]
fn a_required_property_cannot_be_emptied() {
    // 消したテンプレートは実物でデプロイできない
    let d = def(
        PropType::Scalar(ScalarType::Str),
        PropFlags {
            required: true,
            ..NO_FLAGS
        },
        Sensitivity::Normal,
    );
    assert_eq!(clearable(&d), Err(EditError::RequiredCannotBeEmpty));
    // 編集はできる（消せないだけ）
    assert!(begin(&d, None, catalog()).unwrap().commit("x").is_ok());
    // 必須でなければ消せる
    assert!(clearable(&text()).is_ok());
}

#[test]
fn an_uneditable_property_cannot_be_cleared_either() {
    let d = def(
        PropType::Scalar(ScalarType::Str),
        PropFlags {
            read_only: true,
            ..NO_FLAGS
        },
        Sensitivity::Normal,
    );
    assert_eq!(
        clearable(&d),
        Err(EditError::NotEditable {
            why: NotEditable::ReadOnly
        })
    );
}

// =============================================================================
// 本命2: 必要以上に値を書き換えない
// =============================================================================

#[test]
fn a_number_keeps_the_typed_lexeme() {
    // `f64` を経由すると `1.50` が `1.5` になり、往復で値が変わる
    let d = plain(PropType::Scalar(ScalarType::Num));
    let CfnValue::Num(n) = value_of(begin(&d, None, catalog()).unwrap().commit("1.50").unwrap())
    else {
        panic!("数になっていない");
    };
    assert_eq!(n.as_str(), "1.50");

    // 指数・符号もそのまま
    for raw in ["1E10", "-0", "0.0000001"] {
        let CfnValue::Num(n) = value_of(begin(&d, None, catalog()).unwrap().commit(raw).unwrap())
        else {
            panic!("{raw}");
        };
        assert_eq!(n.as_str(), raw);
    }
}

#[test]
fn a_bad_number_is_refused() {
    let d = plain(PropType::Scalar(ScalarType::Int));
    assert_eq!(
        begin(&d, None, catalog()).unwrap().commit("たくさん"),
        Err(EditError::NotANumber {
            input: "たくさん".into()
        })
    );
}

#[test]
fn a_text_value_keeps_its_spaces() {
    // 前後の空白まで落とすと、意図した書式が壊れる（`UserData` のスクリプト等）
    let d = text();
    assert_eq!(
        value_of(
            begin(&d, None, catalog())
                .unwrap()
                .commit("  a b  ")
                .unwrap()
        ),
        CfnValue::Str("  a b  ".into())
    );
}

// =============================================================================
// ウィジェットごとの読み方
// =============================================================================

#[test]
fn a_checkbox_takes_only_true_or_false() {
    assert_eq!(
        parse_as(&Widget::Checkbox, "true").unwrap(),
        CfnValue::Bool(true)
    );
    assert_eq!(
        parse_as(&Widget::Checkbox, " false ").unwrap(),
        CfnValue::Bool(false)
    );
    assert!(matches!(
        parse_as(&Widget::Checkbox, "yes"),
        Err(EditError::NotABool { .. })
    ));
}

#[test]
fn a_select_refuses_anything_outside_the_list() {
    // 候補は台帳から（手で並べない）。外れた値を通すと実物でデプロイが落ちる
    let allowed = || Widget::Select(vec!["gp3".to_string(), "io2".to_string()]);
    assert_eq!(
        parse_as(&allowed(), "gp3").unwrap(),
        CfnValue::Str("gp3".into())
    );
    let err = parse_as(&allowed(), "gp9").unwrap_err();
    assert!(matches!(err, EditError::NotInList { .. }));
    // 候補を文面に出す（何を入れればよいか分かる）
    assert!(err.to_string().contains("gp3 / io2"), "{err}");
}

#[test]
fn a_scalar_list_takes_one_item_per_line() {
    let v = parse_as(&Widget::ScalarList(ScalarType::Str), "a\nb\nc").unwrap();
    assert_eq!(
        v,
        CfnValue::List(vec![
            CfnValue::Str("a".into()),
            CfnValue::Str("b".into()),
            CfnValue::Str("c".into()),
        ])
    );
}

#[test]
fn empty_lines_do_not_become_empty_items() {
    // 末尾の改行で空の要素を作らない
    let v = parse_as(&Widget::ScalarList(ScalarType::Str), "a\n\nb\n").unwrap();
    let CfnValue::List(items) = v else {
        panic!("並びになっていない");
    };
    assert_eq!(items.len(), 2);
}

#[test]
fn a_number_list_keeps_each_lexeme() {
    let v = parse_as(&Widget::ScalarList(ScalarType::Num), "1.50\n2").unwrap();
    assert_eq!(
        v,
        CfnValue::List(vec![
            CfnValue::Num(NumLexeme::parse("1.50").unwrap()),
            CfnValue::Num(NumLexeme::parse("2").unwrap()),
        ])
    );
}

#[test]
fn raw_json_goes_through_the_import_path() {
    // 取り込みと同じ経路で読む——`Ref` のような組み込み関数も同じに扱われる
    let v = parse_as(&Widget::RawJson, r#"{"Ref":"Bucket1"}"#).unwrap();
    assert!(
        matches!(v, CfnValue::Expr(_)),
        "組み込み関数として読めていない: {v:?}"
    );
}

#[test]
fn broken_json_is_refused_with_the_reason() {
    let err = parse_as(&Widget::RawJson, "{ぐちゃ").unwrap_err();
    let EditError::BadJson { detail } = &err else {
        panic!("{err:?}");
    };
    assert!(!detail.is_empty(), "理由が空");
}

// =============================================================================
// 本命3: 秘密の値を画面へ出さない
// =============================================================================

#[test]
fn a_may_secret_field_starts_empty() {
    // 既存の値を欄に出すとマスクの意味が無い
    let d = def(
        PropType::Scalar(ScalarType::Str),
        NO_FLAGS,
        Sensitivity::MaySecret,
    );
    let value = CfnValue::Str("TOKEN=ひみつ".into());
    assert_eq!(begin(&d, Some(&value), catalog()).unwrap().initial, "");
}

#[test]
fn a_normal_field_starts_with_its_value() {
    let value = CfnValue::Str("data".into());
    assert_eq!(
        begin(&text(), Some(&value), catalog()).unwrap().initial,
        "data"
    );
    assert_eq!(
        begin(&text(), None, catalog()).unwrap().initial,
        "",
        "未設定は空"
    );
}

#[test]
fn a_number_field_starts_with_the_stored_lexeme() {
    let d = plain(PropType::Scalar(ScalarType::Num));
    let v = CfnValue::Num(NumLexeme::parse("1.50").unwrap());
    assert_eq!(begin(&d, Some(&v), catalog()).unwrap().initial, "1.50");
}

#[test]
fn a_list_field_starts_with_one_item_per_line() {
    let d = plain(PropType::List(&PropType::Scalar(ScalarType::Str)));
    let v = CfnValue::List(vec![CfnValue::Str("a".into()), CfnValue::Str("b".into())]);
    assert_eq!(begin(&d, Some(&v), catalog()).unwrap().initial, "a\nb");
}

#[test]
fn the_initial_input_round_trips_through_parse() {
    // 出したものが読み直せること——読めないと、触っていないのに保存で落ちる
    for (d, value) in [
        (text(), CfnValue::Str("data".into())),
        (
            plain(PropType::Scalar(ScalarType::Num)),
            CfnValue::Num(NumLexeme::parse("1.50").unwrap()),
        ),
        (
            plain(PropType::Scalar(ScalarType::Bool)),
            CfnValue::Bool(true),
        ),
        (
            plain(PropType::List(&PropType::Scalar(ScalarType::Str))),
            CfnValue::List(vec![CfnValue::Str("a".into())]),
        ),
    ] {
        let session = begin(&d, Some(&value), catalog()).unwrap();
        assert_eq!(
            value_of(session.commit(&session.initial).unwrap()),
            value,
            "{}",
            session.initial
        );
    }
}

// =============================================================================
// 盤面が変わる編集
// =============================================================================

#[test]
fn changing_the_variant_property_changes_the_board() {
    // `InstanceType` を変えると建物の絵と容量が変わる——再計画が要る
    assert!(changes_the_board("ec2", "InstanceType"));
    assert!(changes_the_board("lambda", "MemorySize"));
    assert!(changes_the_board("rds", "DBInstanceClass"));
}

#[test]
fn changing_anything_else_does_not_change_the_board() {
    assert!(!changes_the_board("ec2", "Tags"));
    assert!(!changes_the_board("s3", "BucketName"));
    // サービスも見る——プロパティ名だけで決めない
    assert!(!changes_the_board("s3", "InstanceType"));
}

#[test]
fn the_board_rule_comes_from_the_plan_table() {
    // 書き写さない——`variant_rules` が変わったらここも変わる。
    // 列の全パーツを見る（バリアントを決める設定は1つとは限らない）
    for (service, properties) in iac_core::plan::variant_rules() {
        for property in properties {
            assert!(
                changes_the_board(service, property),
                "{service}.{property} が漏れている"
            );
        }
    }
}

// =============================================================================
// 参照式・Null が往復する
// =============================================================================

use iac_core::cfn::CfnExpr;

/// `{"Ref":"X"}`。
fn a_ref() -> CfnValue {
    CfnValue::Expr(Box::new(CfnExpr::Ref(
        iac_core::cfn::RefName::parse("InstanceTypeParameter").unwrap(),
    )))
}

/// `{"Fn::GetAtt":["A","B"]}`。
fn a_get_att() -> CfnValue {
    CfnValue::Expr(Box::new(CfnExpr::GetAtt {
        logical_id: iac_core::cfn::LogicalId::parse("Bucket1").unwrap(),
        attribute: "Arn".into(),
    }))
}

/// 出した初期値を読み直して同じ値に戻ること。
fn round_trips(d: &PropertyDef, value: &CfnValue) {
    let session = begin(d, Some(value), catalog()).unwrap();
    let back = session
        .commit(&session.initial)
        .unwrap_or_else(|e| panic!("読み直せない（{}）: {e}", session.initial));
    assert_eq!(&value_of(back), value, "欄の中身: {}", session.initial);
}

#[test]
fn a_ref_in_a_string_property_survives_the_round_trip() {
    // 台帳が `string` と言っていても参照式は来る。型どおりの欄に出すと、`Ref` がただの文字列へ潰れる
    round_trips(&text(), &a_ref());
}

#[test]
fn a_ref_in_a_number_property_survives_the_round_trip() {
    // 数の欄に出すと「数として読めません」で保存できなくなる
    round_trips(&plain(PropType::Scalar(ScalarType::Num)), &a_ref());
}

#[test]
fn a_get_att_survives_the_round_trip() {
    round_trips(&text(), &a_get_att());
}

#[test]
fn a_null_survives_the_round_trip() {
    // 文字の欄に出すと `"null"` という文字列になる
    round_trips(&text(), &CfnValue::Null);
}

#[test]
fn a_ref_in_a_bool_property_survives_the_round_trip() {
    round_trips(&plain(PropType::Scalar(ScalarType::Bool)), &a_ref());
}

#[test]
fn a_ref_inside_a_scalar_list_survives_the_round_trip() {
    // 並びの要素が参照式のこともある
    let d = plain(PropType::List(&PropType::Scalar(ScalarType::Str)));
    round_trips(
        &d,
        &CfnValue::List(vec![CfnValue::Str("a".into()), a_ref()]),
    );
}

#[test]
fn a_value_outside_the_enum_survives_the_round_trip() {
    // 候補の外の値がすでに入っていることがある（台帳が古い・新しいタイプが出た）。
    // 型どおりの欄だと触っていないのに保存できない
    const ALLOWED: &[&str] = &["gp3", "io2"];
    let d = plain(PropType::Enum(ALLOWED));
    round_trips(&d, &CfnValue::Str("gp9".into()));
}

// =============================================================================
// どの欄になるか
// =============================================================================

#[test]
fn a_non_literal_value_switches_the_widget_to_raw_json() {
    // 型ではなく、いまの値で決まる
    assert_eq!(
        edit_widget(&text(), Some(&a_ref()), catalog()),
        Widget::RawJson
    );
    assert_eq!(
        edit_widget(&text(), Some(&CfnValue::Null), catalog()),
        Widget::RawJson
    );
    // 往復する値なら型どおり
    assert_eq!(
        edit_widget(&text(), Some(&CfnValue::Str("a".into())), catalog()),
        Widget::Text
    );
    // 未設定は往復するものが無いので型どおり
    assert_eq!(edit_widget(&text(), None, catalog()), Widget::Text);
}

#[test]
fn the_session_says_when_it_fell_back_to_raw_json() {
    // 画面で説明できるようにする——「文字の欄のはずなのに JSON が出ている」理由が分からないと、
    // 壊れたように見える
    let session = begin(&text(), Some(&a_ref()), catalog()).unwrap();
    assert!(session.as_raw_json, "落ちたことが分からない");

    let plain_text = begin(&text(), Some(&CfnValue::Str("a".into())), catalog()).unwrap();
    assert!(!plain_text.as_raw_json);

    // 元から生の JSON の型は「落ちた」ではない
    let opaque = begin(&plain(PropType::Opaque), Some(&a_ref()), catalog()).unwrap();
    assert!(!opaque.as_raw_json, "元から生のJSONなのに落ちた扱い");
}

#[test]
fn a_may_secret_field_is_still_empty_even_when_it_holds_an_expression() {
    // 感度が優先——参照式でも中身を出さない
    let d = def(
        PropType::Scalar(ScalarType::Str),
        NO_FLAGS,
        Sensitivity::MaySecret,
    );
    assert_eq!(begin(&d, Some(&a_ref()), catalog()).unwrap().initial, "");
}

// =============================================================================
// 隠した値を空文字で潰さない
// =============================================================================

fn may_secret() -> PropertyDef {
    def(
        PropType::Scalar(ScalarType::Str),
        NO_FLAGS,
        Sensitivity::MaySecret,
    )
}

#[test]
fn committing_an_untouched_masked_field_changes_nothing() {
    // UI が「適用」で全欄をまとめて確定したとき、触っていない `UserData` が空文字へ潰れてはいけない
    let existing = CfnValue::Str("TOKEN=ひみつ".into());
    let session = begin(&may_secret(), Some(&existing), catalog()).unwrap();

    assert!(session.masked, "隠したことが分からない");
    assert_eq!(session.initial, "", "既存の値が見えている");
    assert_eq!(
        session.commit(&session.initial).unwrap(),
        Committed::Unchanged,
        "空のまま確定したのに値が変わる"
    );
}

#[test]
fn typing_into_a_masked_field_replaces_the_value() {
    // 入れたら置き換える（対になる側）
    let existing = CfnValue::Str("TOKEN=ふるい".into());
    let session = begin(&may_secret(), Some(&existing), catalog()).unwrap();

    assert_eq!(
        session.commit("TOKEN=あたらしい").unwrap(),
        Committed::Set(CfnValue::Str("TOKEN=あたらしい".into()))
    );
}

#[test]
fn whitespace_only_is_still_untouched() {
    // 欄に空白だけ残っている状態も「入れていない」
    let existing = CfnValue::Str("x".into());
    let session = begin(&may_secret(), Some(&existing), catalog()).unwrap();
    assert_eq!(session.commit("   \n  ").unwrap(), Committed::Unchanged);
}

#[test]
fn a_masked_field_without_a_value_is_also_untouched_when_empty() {
    // 値が無いときに空で確定して、空文字のプロパティを作らない
    let session = begin(&may_secret(), None, catalog()).unwrap();
    assert!(session.masked);
    assert_eq!(session.commit("").unwrap(), Committed::Unchanged);
}

#[test]
fn an_ordinary_field_can_be_set_to_an_empty_string() {
    // 隠していない欄では空文字は正当な値——`Unchanged` にすると、空にする操作ができなくなる
    let session = begin(&text(), Some(&CfnValue::Str("a".into())), catalog()).unwrap();
    assert!(!session.masked);
    assert_eq!(
        session.commit("").unwrap(),
        Committed::Set(CfnValue::Str(String::new()))
    );
}

#[test]
fn deleting_still_goes_through_the_clear_path() {
    // 「消す」は別の道（`clearable`）。空欄と混ぜない
    assert!(clearable(&may_secret()).is_ok());
    let required = def(
        PropType::Scalar(ScalarType::Str),
        PropFlags {
            required: true,
            ..NO_FLAGS
        },
        Sensitivity::MaySecret,
    );
    assert_eq!(clearable(&required), Err(EditError::RequiredCannotBeEmpty));
}

// =============================================================================
// 正本へ書き戻す
// =============================================================================

use game_app::play::project::edit::{EditAction, apply_action, apply_to, remove_from};
use iac_core::{IaCDocument, IaCResource, ImportSource};

fn lid(s: &str) -> iac_core::cfn::LogicalId {
    iac_core::cfn::LogicalId::parse(s).unwrap()
}

fn a_document() -> IaCDocument {
    let mut d = IaCDocument::new(ImportSource::CfnTemplate);
    let mut bag = iac_core::cfn::PropertyBag::new();
    bag.insert("InstanceType".into(), CfnValue::Str("t3.micro".into()));
    d.resources
        .insert(
            lid("Instance1"),
            IaCResource::with_properties("AWS::EC2::Instance", bag),
        )
        .unwrap();
    // `Properties` を持たないリソースにも書けること
    d.resources
        .insert(lid("Q"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    d
}

fn value_at(d: &IaCDocument, id: &str, name: &str) -> Option<CfnValue> {
    d.resources.get(&lid(id))?.props()?.get(name).cloned()
}

#[test]
fn an_unchanged_commit_does_not_touch_the_document() {
    // `Unchanged` を渡しても正本は変わらない——呼び側が `Set` だけ取り出す形にすると、
    // 忘れた実装が通る
    let mut doc = a_document();
    assert!(!apply_to(
        &mut doc,
        &lid("Instance1"),
        "InstanceType",
        Committed::Unchanged
    ));
    assert_eq!(
        value_at(&doc, "Instance1", "InstanceType"),
        Some(CfnValue::Str("t3.micro".into()))
    );
}

#[test]
fn a_set_commit_replaces_the_value() {
    let mut doc = a_document();
    assert!(apply_to(
        &mut doc,
        &lid("Instance1"),
        "InstanceType",
        Committed::Set(CfnValue::Str("t3.small".into()))
    ));
    assert_eq!(
        value_at(&doc, "Instance1", "InstanceType"),
        Some(CfnValue::Str("t3.small".into()))
    );
}

#[test]
fn a_value_can_be_added_to_a_resource_without_properties() {
    let mut doc = a_document();
    assert!(apply_to(
        &mut doc,
        &lid("Q"),
        "QueueName",
        Committed::Set(CfnValue::Str("jobs".into()))
    ));
    assert_eq!(
        value_at(&doc, "Q", "QueueName"),
        Some(CfnValue::Str("jobs".into()))
    );
}

#[test]
fn writing_to_a_missing_resource_does_nothing() {
    let mut doc = a_document();
    assert!(!apply_to(
        &mut doc,
        &lid("Ghost"),
        "X",
        Committed::Set(CfnValue::Null)
    ));
    assert!(!doc.resources.contains(&lid("Ghost")));
}

#[test]
fn clearing_removes_the_property() {
    let mut doc = a_document();
    assert!(remove_from(&mut doc, &lid("Instance1"), "InstanceType"));
    assert_eq!(value_at(&doc, "Instance1", "InstanceType"), None);
    // リソースそのものは残る
    assert!(doc.resources.contains(&lid("Instance1")));
}

// =============================================================================
// 決まった操作を正本へ当てる
//
// 盤面はここに出てこない（docs/22 §4.2）——`apply_action` は正本を書き換えるだけで、盤面の
// `variant` は `iac::projection::apply_document_to_board` が全ノードへ当て直す。
// 盤面まで見るのは `tests/variant_projection.rs`。
// =============================================================================

#[test]
fn an_edit_writes_the_value_into_the_document() {
    let mut doc = a_document();
    let action = EditAction::Commit {
        logical_id: lid("Instance1"),
        property: "Tags",
        committed: Committed::Set(CfnValue::Str("x".into())),
        replan: false,
    };
    assert!(apply_action(&mut doc, action), "書けたと言っていない");
    assert!(value_at(&doc, "Instance1", "Tags").is_some());
}

#[test]
fn an_unchanged_commit_writes_nothing_even_when_replan_is_set() {
    // `Unchanged` は何も変えていないので、正本も動かない
    let mut doc = a_document();
    let action = EditAction::Commit {
        logical_id: lid("Instance1"),
        property: "InstanceType",
        committed: Committed::Unchanged,
        replan: true,
    };
    assert!(
        !apply_action(&mut doc, action),
        "変えていないのに変えたと言う"
    );
    assert_eq!(
        value_at(&doc, "Instance1", "InstanceType"),
        Some(CfnValue::Str("t3.micro".into())),
        "変わっていないはず"
    );
}

#[test]
fn a_variant_outside_the_catalog_is_still_written_to_the_document() {
    // カタログに無いタイプでも正本には入る（保持する・置けるかは別の話）
    let mut doc = a_document();
    let action = EditAction::Commit {
        logical_id: lid("Instance1"),
        property: "InstanceType",
        committed: Committed::Set(CfnValue::Str("x9.enormous".into())),
        replan: true,
    };
    assert!(apply_action(&mut doc, action));
    assert_eq!(
        value_at(&doc, "Instance1", "InstanceType"),
        Some(CfnValue::Str("x9.enormous".into()))
    );
}

#[test]
fn clearing_a_variant_property_removes_it_from_the_document() {
    let mut doc = a_document();
    let action = EditAction::Clear {
        logical_id: lid("Instance1"),
        property: "InstanceType",
        replan: true,
    };
    assert!(apply_action(&mut doc, action), "消したと言っていない");
    assert_eq!(value_at(&doc, "Instance1", "InstanceType"), None);
}

#[test]
fn clearing_a_missing_property_changes_nothing() {
    // 消すものが無ければ何も起きない
    let mut doc = a_document();
    let before = doc.clone();
    let action = EditAction::Clear {
        logical_id: lid("Instance1"),
        property: "NotThere",
        replan: true,
    };
    assert!(
        !apply_action(&mut doc, action),
        "消していないのに消したと言う"
    );
    assert_eq!(doc, before, "無いものを消して正本が動いている");
}

// ============================================================
// `Tags` のフォーム（docs/27 §3）
// ============================================================

/// `array<Tag>` を持つ実在のプロパティの1つ。
fn tags_def() -> &'static iac_core::ledger::PropertyDef {
    iac_core::ledger::find("AWS::Lambda::Function", "Tags").expect("Tags が台帳に無い")
}

fn tag(key: &str, value: &str) -> CfnValue {
    CfnValue::Map(
        [
            ("Key".to_string(), CfnValue::Str(key.into())),
            ("Value".to_string(), CfnValue::Str(value.into())),
        ]
        .into_iter()
        .collect(),
    )
}

/// `Key`/`Value` だけの `Tags` はフォームになる（docs/27 §3.0）。
#[test]
fn plain_tags_get_the_form() {
    let value = CfnValue::List(vec![tag("env", "prod")]);
    assert_eq!(
        edit_widget(tags_def(), Some(&value), catalog()),
        Widget::TagList
    );
    // 未設定でもフォーム——足せなければ始められない
    assert_eq!(edit_widget(tags_def(), None, catalog()), Widget::TagList);
}

/// 未知フィールドを持つ要素が1つでも在れば、フォームにしない（docs/27 §3.1）。
///
/// フォームは `Key`/`Value` しか書き戻せないので、開いた時点で未知フィールドを失う道ができる。
/// 開かなければ壊しようがない。
#[test]
fn a_tag_with_an_unknown_field_never_reaches_the_form() {
    let odd = CfnValue::Map(
        [
            ("Key".to_string(), CfnValue::Str("env".into())),
            ("Value".to_string(), CfnValue::Str("prod".into())),
            ("MadeUpField".to_string(), CfnValue::Str("keep me".into())),
        ]
        .into_iter()
        .collect(),
    );
    // 1つでも混ざれば全体が落ちる——要素ごとに形を変えると、「フォームで開けたぶんだけ壊す」が
    // できてしまう
    let value = CfnValue::List(vec![tag("a", "1"), odd]);
    assert_eq!(
        edit_widget(tags_def(), Some(&value), catalog()),
        Widget::RawJson
    );
}

/// 参照式の入った `Tags` もフォームにしない（`{"Ref": …}` は行に描けない）。
///
/// `Key` 側と `Value` 側の両方を見る——文字の欄へ丸めると `{"Ref": "TagKey"}` がただの文字列へ
/// 潰れて、テンプレートの意味が変わる。
#[test]
fn a_tag_built_from_a_reference_never_reaches_the_form() {
    let reference = || CfnValue::reference("TagKey").expect("ref");
    // ① `Value` の中に式
    let in_value = CfnValue::List(vec![CfnValue::Map(
        [
            ("Key".to_string(), CfnValue::Str("env".into())),
            ("Value".to_string(), reference()),
        ]
        .into_iter()
        .collect(),
    )]);
    // ② `Key` の中に式——`Value` だけ見ていると素通りする
    let in_key = CfnValue::List(vec![CfnValue::Map(
        [
            ("Key".to_string(), reference()),
            ("Value".to_string(), CfnValue::Str("prod".into())),
        ]
        .into_iter()
        .collect(),
    )]);
    // ③ 要素まるごとが式
    let whole = CfnValue::List(vec![reference()]);
    // ④ 普通の行に1つ混ざるだけでも落ちる（要素ごとに形を変えない）
    let mixed = CfnValue::List(vec![
        tag("a", "1"),
        CfnValue::Map(
            [
                ("Key".to_string(), reference()),
                ("Value".to_string(), CfnValue::Str("prod".into())),
            ]
            .into_iter()
            .collect(),
        ),
    ]);
    for (what, value) in [
        ("Value の中に式", in_value),
        ("Key の中に式", in_key),
        ("要素まるごとが式", whole),
        ("普通の行に1つ混ざる", mixed),
    ] {
        assert_eq!(
            edit_widget(tags_def(), Some(&value), catalog()),
            Widget::RawJson,
            "{what}: フォームへ通っている（文字の欄へ丸めると式が潰れる）"
        );
    }
}

/// 未知フィールドは生 JSON で編集しても残る（docs/27 §3.1）。
///
/// 「開いて保存」では足りない——何も変えない経路は元の値をそのまま書き戻して通り、書き戻しの
/// 組み立てが未知フィールドを落とす変異を捕まえられない。値を実際に書き換えて保存する。
#[test]
fn editing_a_value_keeps_the_unknown_field() {
    let input = r#"[{"Key":"env","Value":"prod","MadeUpField":"keep me"}]"#;
    let edited = r#"[{"Key":"env","Value":"staging","MadeUpField":"keep me"}]"#;
    let parsed = parse_as(&Widget::RawJson, edited).expect("読めるはず");
    let CfnValue::List(items) = &parsed else {
        panic!("並びのはず");
    };
    let CfnValue::Map(m) = &items[0] else {
        panic!("地図のはず");
    };
    // 書き換えた値が入っている
    assert_eq!(m.get("Value"), Some(&CfnValue::Str("staging".into())));
    // 未知フィールドが残っている
    assert_eq!(m.get("MadeUpField"), Some(&CfnValue::Str("keep me".into())));
    // 念のため、元の字面もフォームへ落ちないことを見る
    let before = parse_as(&Widget::RawJson, input).expect("読めるはず");
    assert_eq!(
        edit_widget(tags_def(), Some(&before), catalog()),
        Widget::RawJson
    );
}

/// 同じ `Key` の行を畳まない・並べ替えない（docs/27 §3.0.1）。
///
/// `Tags` は正本では順序を持つ並び。地図へ写して戻すと、重複が消え順序が並び替わる——
/// 見た目のために正本を書き換えることになり、往復契約に反する。
#[test]
fn the_tag_rows_keep_their_order_and_their_duplicates() {
    use game_app::play::project::edit::{TagRow, tag_rows, tags_json};

    let json = r#"[
      {"Key":"z","Value":"1"},
      {"Key":"a","Value":"2"},
      {"Key":"z","Value":"3"}
    ]"#;
    let rows = tag_rows(json).expect("読めるはず");
    // 並べ替えない（`z` が先頭のまま）
    assert_eq!(
        rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        ["z", "a", "z"]
    );
    // 重複する `z` の値が両方残っている
    assert_eq!(
        rows.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(),
        ["1", "2", "3"]
    );
    // 書き戻しでも同じ——1往復して行が変わらない
    assert_eq!(tag_rows(&tags_json(&rows)).expect("読めるはず"), rows);

    // 空の行も落とさない——打っている途中の行が消えると入力できない
    let with_blank = vec![
        TagRow::default(),
        TagRow {
            key: "a".into(),
            value: "1".into(),
        },
    ];
    assert_eq!(
        tag_rows(&tags_json(&with_blank)).expect("読めるはず"),
        with_blank
    );
}

/// 未知フィールドを持つ字面は行にしない（`tag_rows` の側でも塞ぐ）。
///
/// `edit_widget` が生 JSON へ落とすので本番では届かないが、純関数を直接呼ぶ道でも同じ判断になること。
#[test]
fn the_row_reader_refuses_a_tag_it_cannot_write_back() {
    use game_app::play::project::edit::tag_rows;

    assert!(tag_rows(r#"[{"Key":"a","Value":"1","Extra":"x"}]"#).is_none());
    assert!(tag_rows(r#"[{"Key":"a"}]"#).is_none());
    assert!(tag_rows(r#"[{"Key":"a","Value":{"Ref":"S"}}]"#).is_none());
    // `Key` 側の式も（`Value` だけ見ていると素通りする）
    assert!(tag_rows(r#"[{"Key":{"Ref":"TagKey"},"Value":"prod"}]"#).is_none());
    assert!(tag_rows(r#"{"Key":"a","Value":"1"}"#).is_none());
    // 空の並びは読める（未設定から足していける）
    assert_eq!(tag_rows("[]").expect("読めるはず"), vec![]);
}
