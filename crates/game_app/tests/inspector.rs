//! B4: インスペクタの表示の判断を固定する（docs/18 §7・docs/14 UI/UX⑤）。
//!
//! 台帳の状態がそのままUIの情報設計になっているかを見る。何をどう出すかの判断は純関数に
//! してあるので、egui を通さずに試せる。

use game_app::play::ui::inspector::{
    self, Badge, DetailSection, PublicAccess, SecurityModel, Widget, badges, display_value,
    is_editable_now, public_access, security_model, widget_for,
};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::ledger::{self, PropType, ScalarType, Sensitivity, SimEffect, State};
use iac_core::{IaCProperties, IaCResource};
use std::collections::BTreeSet;

fn def(cfn_type: &str, name: &str) -> &'static ledger::PropertyDef {
    ledger::find(cfn_type, name).unwrap_or_else(|| panic!("台帳に無い: {cfn_type} {name}"))
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn bag(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

/// 定義だけ（値を持たない）を組み立てる近道。
fn defs_only(service: &str) -> Vec<inspector::ResourceGroup> {
    inspector::iac_details(service, &IaCProperties::new(), &[])
}

// =============================================================================
// バッジ（台帳の状態がそのまま情報設計）
// =============================================================================

#[test]
fn the_ledger_state_becomes_the_first_badge() {
    // 印を付けるのは、欄を見ても分からない2状態だけ（利用者指摘）。
    // `✅設定できる` と `📦表示のみ` は欄の有無で分かるので付けない。
    // `📥` は値の出どころ（実状態）、`➖` は値を持っていないこと（秘密）を言う
    for d in ledger::all() {
        let first = badges(d).first().copied();
        match d.state {
            State::ImportOnly => assert_eq!(
                first,
                Some(Badge::ImportOnly),
                "{} {} の出どころが読めない",
                d.cfn_type,
                d.name
            ),
            State::NotHeld => assert_eq!(
                first,
                Some(Badge::NotHeld),
                "{} {} が「値を持たない」と言っていない",
                d.cfn_type,
                d.name
            ),
            // 欄の有無で分かるので、状態の印は付けない
            State::Modeled | State::HeldOnly => assert_ne!(
                first,
                Some(Badge::ImportOnly),
                "{} {} に別の状態の印が付いている",
                d.cfn_type,
                d.name
            ),
        }
    }
}

#[test]
fn not_implemented_is_shown_because_held_only_does_not_say_it() {
    // 📦だけでは「実物では効くが未実装」と「実物でも効かない」が区別できない
    let pending = ledger::all()
        .iter()
        .find(|d| d.sim_effect == SimEffect::NotImplemented && d.state == State::HeldOnly)
        .expect("📦かつ🔨の行");
    assert!(badges(pending).contains(&Badge::NotImplemented));

    let dead = ledger::all()
        .iter()
        .find(|d| d.sim_effect == SimEffect::NoEffect && d.state == State::HeldOnly)
        .expect("📦かつ➖の行");
    assert!(
        !badges(dead).contains(&Badge::NotImplemented),
        "実物でも効かない項目に「未実装」と出している"
    );

    // ✅モデル化 には 🔨 を付けない（効いているので意味が無い）
    for d in ledger::all().iter().filter(|d| d.state == State::Modeled) {
        assert!(!badges(d).contains(&Badge::NotImplemented));
    }
}

#[test]
fn the_flags_that_change_what_you_can_do_are_shown() {
    // `createOnly` は実物では作り直しになるので、出さないとUIが嘘になる。
    // ✅ の行で見る——「作成時のみ」は「設計フェーズなら設定できる」の意味なので、
    // 📦 の行には出さない（§5.5.1）
    let create_only = ledger::all()
        .iter()
        .find(|d| {
            d.state == State::Modeled
                && d.flags.create_only
                && !d.flags.read_only
                && !d.flags.write_only
        })
        .expect("✅ かつ createOnly だけの行");
    assert!(badges(create_only).contains(&Badge::CreateOnly));

    // `createOnly|writeOnly` はいま全部 📦 なので、「作成時のみ」は出ず読み戻し不可だけが出る。
    // docs/18 §5.5 の「両方の注記が要る」は ✅ の行が現れたときの話（現れたら下が落ちる）
    let both = ledger::all()
        .iter()
        .find(|d| d.flags.create_only && d.flags.write_only)
        .expect("createOnly|writeOnly の行");
    assert_eq!(
        both.state,
        State::HeldOnly,
        "✅ の createOnly|writeOnly が現れた（{} {}）。\n\
         **昇格したら表示方針を見直すこと**——📦 のあいだは「作成時のみ」を出さないが、\n\
         ✅ になると**設計フェーズでは本当に設定できる**ので、\n\
         「作成時のみ」＋「読み戻し不可」の両方を出す形へ戻す必要がある（docs/18 §5.5）。\n\
         このテストは**その見直しを忘れないための番人**で、落ちたら直すのは実装側",
        both.cfn_type,
        both.name
    );
    let marks = badges(both);
    assert!(
        !marks.contains(&Badge::CreateOnly),
        "📦 なのに「作成時のみ」を出している"
    );
    assert!(marks.contains(&Badge::NotReadableBack));

    // `readOnly` に `createOnly` を重ねない——📥のバッジが既に伝えている
    for d in ledger::all().iter().filter(|d| d.flags.read_only) {
        assert!(
            !badges(d).contains(&Badge::CreateOnly),
            "{} に重複した注記を出している",
            d.name
        );
    }
}

#[test]
fn read_only_beats_create_only_even_though_no_row_has_both_today() {
    // 台帳の実データでは検証できない規則。`readOnly` は他と組み合わさらない（docs/18 §5.5）
    // ので、現データでは「優先順位を持っている」と「たまたま組が無い」を区別できない。
    // 合成した定義で規則を固定する
    let both = ledger::PropertyDef {
        cfn_type: "AWS::Test::Thing",
        name: "Hypothetical",
        service: "test",
        ty: PropType::Scalar(ScalarType::Str),
        flags: ledger::PropFlags {
            required: false,
            create_only: true,
            read_only: true,
            write_only: false,
            deprecated: false,
        },
        state: State::ImportOnly,
        sim_effect: SimEffect::NoEffect,
        sensitivity: Sensitivity::Normal,
        cdk_prop: "",
        cli_flag: "",
        note: "",
    };
    let marks = badges(&both);
    assert!(
        !marks.contains(&Badge::CreateOnly),
        "readOnly なのに「作成時のみ」を重ねている: {marks:?}"
    );
    assert!(marks.contains(&Badge::ImportOnly));
    assert!(
        !is_editable_now(&both),
        "readOnly なのに配置前は編集できることにしている"
    );
}

#[test]
fn deprecated_says_so_but_does_not_stop_editing() {
    // docs/15: 非推奨でも設定はできる
    let d = ledger::all()
        .iter()
        .find(|d| d.flags.deprecated && !d.flags.read_only && !d.flags.create_only)
        .expect("deprecated だけの行");
    assert!(badges(d).contains(&Badge::Deprecated));

    // 編集可否は合成した定義で見る——台帳の非推奨行は 📦 か ➖ で、📦 は `state` を理由に
    // 編集不可（§5.5.1）。実データでは「非推奨で止めている」と区別できないので、
    // ✅ の非推奨を作って deprecated が編集可否を変えないことだけを見る
    let modeled_deprecated = ledger::PropertyDef {
        cfn_type: "AWS::Test::Thing",
        name: "Hypothetical",
        service: "test",
        ty: PropType::Scalar(ScalarType::Str),
        flags: ledger::PropFlags {
            required: false,
            create_only: false,
            read_only: false,
            write_only: false,
            deprecated: true,
        },
        state: State::Modeled,
        sim_effect: SimEffect::Effective,
        sensitivity: Sensitivity::Normal,
        cdk_prop: "",
        cli_flag: "",
        note: "",
    };
    assert!(
        is_editable_now(&modeled_deprecated),
        "非推奨を理由に編集を止めている"
    );
}

#[test]
fn a_property_that_can_hide_a_secret_is_marked_and_masked() {
    // docs/17 §6.1: UI・ログ・スクリーンショットに出さない
    let d = ledger::all()
        .iter()
        .find(|d| d.sensitivity == Sensitivity::MaySecret)
        .expect("may-secret の行");
    assert!(badges(d).contains(&Badge::MayContainSecret));

    let masked = display_value(d, Some(&CfnValue::Str("AWS_SECRET=abc".to_string())));
    let masked = masked.expect("値が在るのに None");
    assert!(!masked.contains("abc"), "秘密が画面に出ている: {masked}");

    // 「未設定」と「マスク」を混ぜない
    assert_eq!(display_value(d, None), None);

    let normal = def("AWS::EC2::Instance", "InstanceType");
    assert_eq!(
        display_value(normal, Some(&CfnValue::Str("t3.micro".to_string()))),
        Some("t3.micro".to_string())
    );
}

// =============================================================================
// 編集可否（docs/18 §5.5）
// =============================================================================

/// `createOnly` は編集を止めない（docs/54 §11）。止めるのは `readOnly` と `📦保持のみ` と秘密だけ。
#[test]
fn create_only_is_editable_but_read_only_is_not() {
    // ✅の行で見る——📦 なら `flags` に関わらず編集不可（docs/18 §5.5.1）なので、
    // 📦の行では `createOnly` の規則を観測できない
    let d = ledger::all()
        .iter()
        .find(|d| d.flags.create_only && !d.flags.read_only && d.state == State::Modeled)
        .expect("✅ かつ createOnly の行");
    assert!(is_editable_now(d), "createOnly を止めている");

    let ro = ledger::all().iter().find(|d| d.flags.read_only).unwrap();
    assert!(!is_editable_now(ro));

    let free = ledger::all()
        .iter()
        .find(|d| {
            d.state == State::Modeled
                && !d.flags.read_only
                && !d.flags.create_only
                && !d.flags.write_only
                && !d.flags.required
        })
        .unwrap();
    assert!(is_editable_now(free));
}

// 📦保持のみ の編集可否は `tests/held_only.rs` が固定する（docs/18 §5.5.1）。
// 📦はシムに効かないので、触らせると「設定した効果がある」と嘘を教える。

// =============================================================================
// 編集UIの形（docs/18 §5.5）
// =============================================================================

#[test]
fn the_widget_comes_from_the_type() {
    assert_eq!(
        widget_for(&PropType::Scalar(ScalarType::Bool)),
        Widget::Checkbox
    );
    assert_eq!(
        widget_for(&PropType::Scalar(ScalarType::Int)),
        Widget::Number
    );
    assert_eq!(
        widget_for(&PropType::Scalar(ScalarType::Num)),
        Widget::Number
    );
    assert_eq!(widget_for(&PropType::Scalar(ScalarType::Str)), Widget::Text);
    assert_eq!(
        widget_for(&PropType::List(&PropType::Scalar(ScalarType::Str))),
        Widget::ScalarList(ScalarType::Str)
    );
    // 構造は解釈しないので生のJSON（docs/18 §4.1）
    assert_eq!(widget_for(&PropType::Named("VpcConfig")), Widget::RawJson);
    assert_eq!(widget_for(&PropType::Opaque), Widget::RawJson);
    assert_eq!(widget_for(&PropType::Union), Widget::RawJson);
    // `array<Tag>` だけフォームになる（docs/27 §3.0）。台帳で同じ形が繰り返し出る
    // 唯一の複合型で、共通化の価値があるのはここだけ
    assert_eq!(
        widget_for(&PropType::List(&PropType::Named("Tag"))),
        Widget::TagList
    );
    // `TagProperty` は含めない——`Key`/`Value` に加えて `PropagateAtLaunch` を持つ。
    // 1件のためにフォームを広げると、`Tag` のほうが緩い前提の実装になる
    assert_eq!(
        widget_for(&PropType::List(&PropType::Named("TagProperty"))),
        Widget::RawJson
    );
    // 他の構造の並びは生JSON（ほぼ1件1種・docs/27 §1.1）
    assert_eq!(
        widget_for(&PropType::List(&PropType::Named("Origin"))),
        Widget::RawJson
    );
}

#[test]
fn a_select_takes_its_choices_from_the_ledger() {
    // 手で並べない（docs/18 §5.5）
    let d = def("AWS::ECS::Service", "LaunchType");
    let Widget::Select(values) = widget_for(&d.ty) else {
        panic!("列挙がセレクトボックスになっていない: {:?}", d.ty)
    };
    assert_eq!(values, ["EC2", "FARGATE", "EXTERNAL"]);
}

#[test]
fn every_ledger_row_has_some_widget() {
    // 台帳の全行に出し方が在ること。無いと画面に穴が空く
    for d in ledger::all() {
        let w = widget_for(&d.ty);
        // 型が付いていないものは生JSONへ落ちる——それでも「出せない」にはならない
        assert!(
            matches!(
                w,
                Widget::Text
                    | Widget::Number
                    | Widget::Checkbox
                    | Widget::Select(_)
                    | Widget::ScalarList(_)
                    | Widget::TagList
                    | Widget::RawJson
            ),
            "{} {} の出し方が決まらない",
            d.cfn_type,
            d.name
        );
    }
}

// =============================================================================
// IaC DETAILS の組み立て
// =============================================================================

#[test]
fn one_node_can_show_several_resource_types() {
    // ALBは4リソース型（docs/17 §5）。1つのノードに畳んで見せない
    let groups = defs_only("alb");
    let names: Vec<&str> = groups.iter().map(|g| g.short_name.as_str()).collect();
    assert_eq!(
        names,
        ["Listener", "ListenerRule", "LoadBalancer", "TargetGroup"]
    );
    assert!(
        groups
            .iter()
            .all(|g| g.instances.iter().all(|i| !i.rows.is_empty()))
    );

    let sqs = defs_only("sqs");
    assert_eq!(sqs.len(), 1);
    assert_eq!(sqs[0].short_name, "Queue");
}

#[test]
fn the_rows_are_ordered_so_the_modeled_ones_come_first() {
    // 前面に出すべきものが上（✅ → 📦 → 📥 → ➖）
    let groups = defs_only("sqs");
    let order: Vec<u8> = groups[0].instances[0]
        .rows
        .iter()
        .map(|r| match r.def.expect("定義だけの並び").state {
            State::Modeled => 0,
            State::HeldOnly => 1,
            State::ImportOnly => 2,
            State::NotHeld => 3,
        })
        .collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "状態の順に並んでいない");
    assert!(
        order.contains(&0) && order.contains(&1),
        "SQSに✅と📦が在る前提"
    );
}

#[test]
fn the_choices_are_listed_even_when_nothing_is_set() {
    // どういう選択肢があるかが見えること自体が目的。値が無いからといって隠すと、
    // 設定できることが分からない
    let groups = defs_only("sqs");
    let rows = &groups[0].instances[0].rows;
    assert!(rows.len() > 10, "台帳のSQS行が出ていない: {}", rows.len());
    assert!(
        rows.iter().all(|r| r.value.is_none()),
        "値が無いのに何か表示している"
    );
    assert!(rows.iter().any(|r| r.name == "FifoQueue"));
    // 印が0個の行は在ってよい——欄の有無で分かることは書かない
}

#[test]
fn a_set_value_is_shown_next_to_its_definition() {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Queue1"),
            IaCResource::with_properties(
                "AWS::SQS::Queue",
                bag(&[
                    ("FifoQueue", CfnValue::Bool(true)),
                    ("QueueName", CfnValue::Str("orders.fifo".to_string())),
                    // 参照式は解決しない（docs/17 §5）——形が見えることが大事
                    ("KmsMasterKeyId", CfnValue::reference("QueueKey").unwrap()),
                ]),
            ),
        )
        .unwrap();

    let groups = inspector::iac_details("sqs", &props, &[id("Queue1")]);
    let inst = &groups[0].instances[0];
    assert_eq!(inst.logical_id.as_ref(), Some(&id("Queue1")));

    let get = |name: &str| {
        inst.rows
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("{name} が無い"))
    };
    assert_eq!(get("FifoQueue").value.as_deref(), Some("true"));
    assert_eq!(get("QueueName").value.as_deref(), Some("orders.fifo"));
    assert_eq!(get("KmsMasterKeyId").value.as_deref(), Some("→ QueueKey"));
    assert_eq!(get("DelaySeconds").value, None);
}

#[test]
fn two_listeners_are_both_shown() {
    // B3で潰した衝突を表示層で作り直さない。型で畳むと `Listener` が1つになり、片方の設定が消える
    let mut props = IaCProperties::new();
    for (lid, port) in [("Listener2", "80"), ("Listener3", "443")] {
        props
            .insert(
                id(lid),
                IaCResource::with_properties(
                    "AWS::ElasticLoadBalancingV2::Listener",
                    bag(&[("Port", CfnValue::num(port).unwrap())]),
                ),
            )
            .unwrap();
    }
    props
        .insert(
            id("LoadBalancer1"),
            IaCResource::with_properties(
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
                bag(&[("Name", CfnValue::Str("front".to_string()))]),
            ),
        )
        .unwrap();

    let bound = [id("LoadBalancer1"), id("Listener2"), id("Listener3")];
    let groups = inspector::iac_details("alb", &props, &bound);

    let listener = groups
        .iter()
        .find(|g| g.short_name == "Listener")
        .expect("Listener のグループ");
    assert_eq!(
        listener.instances.len(),
        2,
        "同じ型のリソースが1つに畳まれている"
    );
    let ports: Vec<Option<&str>> = listener
        .instances
        .iter()
        .map(|i| {
            i.rows
                .iter()
                .find(|r| r.name == "Port")
                .and_then(|r| r.value.as_deref())
        })
        .collect();
    assert_eq!(ports, [Some("80"), Some("443")], "片方の値が消えている");
    let ids: Vec<&LogicalId> = listener
        .instances
        .iter()
        .filter_map(|i| i.logical_id.as_ref())
        .collect();
    assert_eq!(ids, [&id("Listener2"), &id("Listener3")]);

    // 並びは `bound` の順ではなく `LogicalId` 順で安定させる——渡る順で行が入れ替わると読めない
    let reversed = [id("Listener3"), id("Listener2"), id("LoadBalancer1")];
    let groups = inspector::iac_details("alb", &props, &reversed);
    let listener = groups
        .iter()
        .find(|g| g.short_name == "Listener")
        .expect("Listener のグループ");
    let ids: Vec<&LogicalId> = listener
        .instances
        .iter()
        .filter_map(|i| i.logical_id.as_ref())
        .collect();
    assert_eq!(
        ids,
        [&id("Listener2"), &id("Listener3")],
        "渡した順に引きずられて並びが変わっている"
    );

    // 結ばれていない型（TargetGroup / ListenerRule）は定義だけ出る
    let tg = groups
        .iter()
        .find(|g| g.short_name == "TargetGroup")
        .expect("TargetGroup のグループ");
    assert_eq!(tg.instances.len(), 1);
    assert_eq!(tg.instances[0].logical_id, None);
    assert!(tg.instances[0].rows.iter().all(|r| r.value.is_none()));
}

#[test]
fn an_unknown_property_is_shown_but_not_editable() {
    // docs/17 §4: 落とさない。ただし意味が分かっていないので編集させない
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Queue1"),
            IaCResource::with_properties(
                "AWS::SQS::Queue",
                bag(&[
                    ("FifoQueue", CfnValue::Bool(true)),
                    (
                        "BrandNewProperty",
                        CfnValue::Str("from the future".to_string()),
                    ),
                ]),
            ),
        )
        .unwrap();

    let groups = inspector::iac_details("sqs", &props, &[id("Queue1")]);
    let row = groups[0].instances[0]
        .rows
        .iter()
        .find(|r| r.name == "BrandNewProperty")
        .expect("未知プロパティが落ちている");
    assert!(row.def.is_none());
    assert_eq!(row.value.as_deref(), Some("from the future"));
    assert_eq!(row.badges, vec![Badge::Unknown]);
    assert!(!row.editable_now, "意味の分からない項目を編集させている");
}

#[test]
fn a_resource_of_a_type_the_ledger_does_not_know_still_shows_up() {
    // 台帳に無い型のリソースが結ばれていても落とさない。代表には、台帳へ入れる予定の
    // 無い型を選ぶ（入れると代表でなくなる。SNS で一度起きた）
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Machine1"),
            IaCResource::with_properties(
                "AWS::StepFunctions::StateMachine",
                bag(&[("StateMachineName", CfnValue::Str("flow".to_string()))]),
            ),
        )
        .unwrap();
    let groups = inspector::iac_details("sqs", &props, &[id("Machine1")]);
    let unknown = groups
        .iter()
        .find(|g| g.short_name == "StateMachine")
        .expect("台帳に無い型が消えている");
    assert_eq!(
        unknown.instances[0].logical_id.as_ref(),
        Some(&id("Machine1"))
    );
    assert_eq!(unknown.instances[0].rows.len(), 1);
    assert_eq!(unknown.instances[0].rows[0].badges, vec![Badge::Unknown]);
}

#[test]
fn related_resources_are_reached_from_the_primary_one() {
    // `NodeBinding` は主リソースしか持たない（docs/17 §9-1）。
    // Listener / TargetGroup は参照から辿って詳細に出す
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            IaCResource::with_properties(
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
                PropertyBag::new(),
            ),
        )
        .unwrap();
    props
        .insert(
            id("TargetGroup4"),
            IaCResource::with_properties(
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                bag(&[("Port", CfnValue::num("8080").unwrap())]),
            ),
        )
        .unwrap();
    for lid in ["Listener2", "Listener3"] {
        props
            .insert(
                id(lid),
                IaCResource::with_properties(
                    "AWS::ElasticLoadBalancingV2::Listener",
                    bag(&[
                        (
                            "LoadBalancerArn",
                            CfnValue::reference("LoadBalancer1").unwrap(),
                        ),
                        (
                            "TargetGroupArn",
                            CfnValue::reference("TargetGroup4").unwrap(),
                        ),
                    ]),
                ),
            )
            .unwrap();
    }

    let bound = [id("LoadBalancer1")];
    let related = inspector::related_of(&props, &bound);
    let names: BTreeSet<String> = related.iter().map(|i| i.to_string()).collect();
    assert_eq!(
        names,
        [
            "LoadBalancer1".to_string(),
            "Listener2".to_string(),
            "Listener3".to_string(),
            // 2段目（LB ← Listener → TargetGroup）まで辿る
            "TargetGroup4".to_string(),
        ]
        .into_iter()
        .collect(),
        "関連リソースを辿れていない: {names:?}"
    );

    // なぜ関連しているかを説明できる——`LogicalId` だけへ畳むと画面で理由が言えない
    let reasons = inspector::related_with_reason(&props, &bound);
    let tg = reasons
        .iter()
        .find(|r| r.logical_id == id("TargetGroup4"))
        .expect("TargetGroup が辿れていない");
    assert_eq!(tg.hops, 2, "最短の歩数になっていない");
    let via = tg.via.as_ref().expect("理由が無い");
    assert_eq!(via.property_path, "TargetGroupArn");
    assert!(via.outgoing, "向きが逆");
    assert!(
        via.describe().contains("TargetGroupArn"),
        "説明にプロパティ名が出ない: {}",
        via.describe()
    );
    // 主リソース自身には理由が無い
    let lb = reasons
        .iter()
        .find(|r| r.logical_id == id("LoadBalancer1"))
        .unwrap();
    assert_eq!(lb.hops, 0);
    assert!(lb.via.is_none());
    // Listener は指している側から辿る（LBから見ると逆向き）
    let listener = reasons
        .iter()
        .find(|r| r.logical_id == id("Listener2"))
        .unwrap();
    assert_eq!(listener.hops, 1);
    assert!(!listener.via.as_ref().unwrap().outgoing, "向きが逆");

    // インスペクタにも出る——共有リソースの値がUIから見える（Cの受入条件）
    let groups = inspector::iac_details("alb", &props, &bound);
    let tg = groups
        .iter()
        .find(|g| g.short_name == "TargetGroup")
        .expect("TargetGroup が出ていない");
    assert_eq!(
        tg.instances[0].logical_id.as_ref(),
        Some(&id("TargetGroup4"))
    );
    let port = tg.instances[0]
        .rows
        .iter()
        .find(|r| r.name == "Port")
        .unwrap();
    assert_eq!(
        port.value.as_deref(),
        Some("8080"),
        "共有リソースの値が見えない"
    );
}

#[test]
fn a_parameter_reference_is_not_walked_as_a_related_resource() {
    // Parameter・擬似パラメータはリソースではない（docs/17 §9-1）
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            IaCResource::with_properties(
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
                bag(&[(
                    "Subnets",
                    CfnValue::List(vec![CfnValue::reference("SubnetIds").unwrap()]),
                )]),
            ),
        )
        .unwrap();
    let related = inspector::related_of(&props, &[id("LoadBalancer1")]);
    assert_eq!(related, vec![id("LoadBalancer1")], "Parameter を辿っている");
}

// =============================================================================
// SECURITY（サービスの安全モデル）
// =============================================================================

#[test]
fn s3_public_access_is_not_a_gate() {
    // docs/18 §5.1: 4値が正本、`gate_open` は導出。
    // 直接トグルさせると派生値を書き換えることになり、export が元の4値と食い違う
    assert_eq!(security_model("s3"), SecurityModel::PublicAccessBlock);
    for other in ["ec2", "rds", "alb", "lambda", "sqs", "cloudfront"] {
        assert_eq!(
            security_model(other),
            SecurityModel::SecurityGroupGate,
            "{other} の安全モデルを取り違えている"
        );
    }
}

#[test]
fn the_public_access_state_needs_all_four_values() {
    // 一部だけで判断しない——設定していない項目を「ブロックしている」と誤表示する
    let all = |v: bool| {
        let mut conf = std::collections::BTreeMap::new();
        for k in inspector::PUBLIC_ACCESS_KEYS {
            conf.insert(k.to_string(), CfnValue::Bool(v));
        }
        bag(&[("PublicAccessBlockConfiguration", CfnValue::Map(conf))])
    };
    assert_eq!(public_access(Some(&all(true))), PublicAccess::FullyBlocked);
    assert_eq!(public_access(Some(&all(false))), PublicAccess::Open);

    let mut mixed = std::collections::BTreeMap::new();
    for k in inspector::PUBLIC_ACCESS_KEYS {
        mixed.insert(k.to_string(), CfnValue::Bool(true));
    }
    mixed.insert("BlockPublicAcls".to_string(), CfnValue::Bool(false));
    let partial_open = bag(&[("PublicAccessBlockConfiguration", CfnValue::Map(mixed))]);
    assert_eq!(public_access(Some(&partial_open)), PublicAccess::Open);

    let mut three = std::collections::BTreeMap::new();
    for k in &inspector::PUBLIC_ACCESS_KEYS[..3] {
        three.insert(k.to_string(), CfnValue::Bool(true));
    }
    let short = bag(&[("PublicAccessBlockConfiguration", CfnValue::Map(three))]);
    assert_eq!(public_access(Some(&short)), PublicAccess::Unknown);

    // 参照式は決められない（`iac_core` の deps.rs と同じ規律）
    let mut by_ref = std::collections::BTreeMap::new();
    for k in inspector::PUBLIC_ACCESS_KEYS {
        by_ref.insert(k.to_string(), CfnValue::Bool(true));
    }
    by_ref.insert(
        "BlockPublicAcls".to_string(),
        CfnValue::reference("BlockAcls").unwrap(),
    );
    let expr = bag(&[("PublicAccessBlockConfiguration", CfnValue::Map(by_ref))]);
    assert_eq!(public_access(Some(&expr)), PublicAccess::Unknown);

    assert_eq!(public_access(None), PublicAccess::Unknown);
    assert_eq!(
        public_access(Some(&PropertyBag::new())),
        PublicAccess::Unknown
    );
}

#[test]
fn the_sections_have_a_stable_order_with_iac_last() {
    // IaC DETAILS を最後に置く——項目数が桁違いなので先頭だと他が埋もれる
    assert_eq!(DetailSection::ALL.last(), Some(&DetailSection::IacDetails));
    assert_eq!(DetailSection::ALL.len(), 5);
    let labels: Vec<&str> = DetailSection::ALL.iter().map(|s| s.label()).collect();
    // 見出しは中身を言う字にした。列挙子の名前は docs/18 §5.6 の節に合わせたまま
    assert_eq!(
        labels,
        ["性能", "料金", "ネットワーク", "セキュリティ", "プロパティ"]
    );
}

#[test]
fn an_unknown_service_shows_nothing_rather_than_guessing() {
    assert!(defs_only("nonexistent").is_empty());
}

// =============================================================================
// 並行実行の枠の説明（docs/19 §11-B・手順4）
// =============================================================================
//
// 警報とインスペクタで同じ1本（`concurrency_detail`）を使う。
// 「この関数の値」と「リージョンの共有資源」の分け方を2か所に書くと食い違う。

use sim_core::RegionConcurrency;

fn tokyo_pool(nodes: &[u32]) -> RegionConcurrency {
    RegionConcurrency {
        region: Some("ap-northeast-1".into()),
        account: 1000,
        reserved_total: 12,
        unreserved_pool: 988.0,
        unreserved_used: 980.0,
        provisioned_total: 0,
        allocated_total: 12,
        nodes: nodes.iter().map(|n| sim_core::NodeId(*n)).collect(),
    }
}

/// 未予約の分母は共有プール（アカウント枠ではない）。
///
/// `980 / 1000` と書くと、他の関数が予約した枠まで未予約側が使えるように読める
/// ——「予約は他から取り置く」（docs/19 §2）と矛盾する。
#[test]
fn an_unreserved_function_is_measured_against_the_shared_pool_not_the_account_limit() {
    let detail = inspector::concurrency_detail(sim_core::NodeId(0), None, 9.0, &[tokyo_pool(&[0])]);
    assert!(
        detail.contains("この関数: 9 slots"),
        "関数自身の値が出ていない: {detail}"
    );
    assert!(
        detail.contains("使用 980 / 988 slots"),
        "分母が unreserved_pool になっていない: {detail}"
    );
    assert!(
        !detail.contains("1000"),
        "アカウント枠を分母にしている: {detail}"
    );
    assert!(
        detail.contains("ap-northeast-1"),
        "どのリージョンのプールか分からない: {detail}"
    );
}

/// 予約済みは個別上限で閉じる（共有プールを持ち出さない）。
#[test]
fn a_reserved_function_is_measured_against_its_own_reservation() {
    let detail =
        inspector::concurrency_detail(sim_core::NodeId(0), Some(12), 9.0, &[tokyo_pool(&[0])]);
    assert_eq!(detail, "この関数: 9 / 12 slots");
}

/// 観測が無いときは数を作らない（撤去済みのノードなど）。
#[test]
fn a_function_without_a_pool_observation_shows_only_its_own_value() {
    let detail = inspector::concurrency_detail(sim_core::NodeId(9), None, 3.0, &[tokyo_pool(&[0])]);
    assert_eq!(detail, "この関数: 3 slots");
}

// =============================================================================
// 「走っていない」と「流れていない」を分ける（docs/50 §4.1 B-5）
//
// `edge_flows` は流量0の線を積まないので、`find` の `None` には理由が2つある
// ——混ぜると、繋いだ線が走っているのに「走っていない」と言う。
// =============================================================================

/// 走らせていないときだけ「走っていない」と言える。
#[test]
fn a_link_only_says_not_running_when_the_sim_has_not_run() {
    let a = sim_core::NodeId(1);
    let b = sim_core::NodeId(2);

    // 観測が無い——唯一「走っていない」と言ってよい場合
    let not_run = inspector::edge_flow(None, a, b);
    assert!(!not_run.ran, "観測が無いのに走ったことになっている");
    assert!(
        !not_run.is_idle(),
        "走っていないものを「流れていない」と言わない"
    );

    // 観測は在るが、この線は積まれていない＝流量0
    let idle = inspector::edge_flow_of(&[], &[], a, b);
    assert!(idle.ran, "観測が在るのに走っていないことになっている");
    assert_eq!(idle.flowing, None);
    assert!(
        idle.is_idle(),
        "⚠️ ここが defect の正体——走っているのに「走っていない」と言っていた"
    );
}

/// 流れている線は量を出す。逆向きは拾わない。
#[test]
fn a_link_reads_only_its_own_direction() {
    let a = sim_core::NodeId(1);
    let b = sim_core::NodeId(2);
    let flows = [(a, b, 12.5)];

    let fwd = inspector::edge_flow_of(&flows, &[], a, b);
    assert_eq!(fwd.flowing, Some(12.5));
    assert!(!fwd.is_idle());

    // 逆向きは別の線——同じ2点でも量を借りてこない
    let rev = inspector::edge_flow_of(&flows, &[], b, a);
    assert_eq!(rev.flowing, None, "逆向きの量を拾っている");
    assert!(rev.is_idle());
}

/// 門で止められた量は `edge_flows` に出ないが、可用性には効いている。
/// 「0 rps」だけ出すと、止められていることが画面から消える。
#[test]
fn a_link_shows_what_the_gate_stopped() {
    let a = sim_core::NodeId(1);
    let b = sim_core::NodeId(2);

    let blocked = inspector::edge_flow_of(&[], &[(a, b, 20.0)], a, b);
    assert_eq!(blocked.flowing, None, "止められたぶんを流量に足していない");
    assert_eq!(blocked.blocked, Some(20.0));
    assert!(
        !blocked.is_idle(),
        "⚠️ 門で止まっているものを「流れていません」で済ませない"
    );

    // 一部だけ止まる線が在りうるので片方に畳まない
    let both = inspector::edge_flow_of(&[(a, b, 5.0)], &[(a, b, 15.0)], a, b);
    assert_eq!(both.flowing, Some(5.0));
    assert_eq!(both.blocked, Some(15.0));
}

/// 積まれた 0 は「流れている」と言わない（`edge_flows` は積まない前提だが、崩れたときの備え）。
#[test]
fn a_zero_in_the_report_is_not_called_flowing() {
    let a = sim_core::NodeId(1);
    let b = sim_core::NodeId(2);
    let z = inspector::edge_flow_of(&[(a, b, 0.0)], &[], a, b);
    assert_eq!(z.flowing, None);
    assert!(z.is_idle());
}

// =============================================================================
// 利用率の桁は1本の規則から出る（docs/50 §4.2 判断3）
//
// 場所ごとに書式を書くと、警報が `1%` で右パネルが `0.8%` になる。
// =============================================================================

/// キャッシュの帯（0〜1%）が潰れない——`{:.0}%` だと、動いているのに `0%` と出る
/// （docs/48 §7.2）。
#[test]
fn a_small_utilization_does_not_collapse_to_zero() {
    assert_eq!(inspector::utilization(0.0).text, "0%");
    // 止まっているときだけ `0%`——動いていれば必ず別の字
    for u in [0.000_01, 0.000_4, 0.003_1, 0.009_9] {
        let t = inspector::utilization(u).text;
        assert_ne!(t, "0%", "u={u} が止まっているように見える");
    }
    assert_eq!(inspector::utilization(0.003_1).text, "0.3%");
    assert_eq!(inspector::utilization(0.009_9).text, "1.0%");
    // `0.0%` は出さない——0 なのか 0 でないのかを潰す
    assert_eq!(inspector::utilization(0.000_01).text, "0.1%未満");
}

/// `100%` 付近が潰れない（docs/50 §3.2）——`0.999` と `1.004` が同じ数字だと、
/// 色を見ないと超過か分からない。
#[test]
fn the_number_alone_tells_full_from_over() {
    let almost = inspector::utilization(0.999);
    let over = inspector::utilization(1.004);
    assert!(!almost.over);
    assert!(over.over);
    // 切り上げない——`99.9%` を `100%` と出すと超過と同じ数字になる
    assert_eq!(almost.text, "99%");
    assert_eq!(over.text, "100%");
    assert_ne!(almost.text, over.text, "数字だけでは見分けられない");
    // 「超過」の字は桁の規則には入れない——足すのは呼び側
    assert!(!over.text.contains("超過"));
    let exact = inspector::utilization(1.0);
    assert!(!exact.over);
    assert_eq!(exact.text, "100%");
}

/// 壊れた観測から数字を作らない。
#[test]
fn a_broken_observation_shows_no_number() {
    for broken in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let t = inspector::utilization(broken);
        // `+∞` は `i64` へ落とすと桁だけ巨大な数になる——数を作らない
        assert_eq!(t.text, "-", "{broken} が数になっている");
        assert!(!t.over, "{broken} を超過扱いにしない");
    }
    // 負の利用率も `-3%` とは出さない
    assert_eq!(inspector::utilization(-0.5).text, "0%");
    assert!(!inspector::utilization(-0.5).over);
}

/// ふつうの帯は整数——小数を出すと読みにくい。
#[test]
fn the_usual_range_stays_an_integer() {
    for (u, want) in [(0.05, "5%"), (0.2, "20%"), (0.699, "69%"), (0.7, "70%")] {
        assert_eq!(inspector::utilization(u).text, want, "u={u}");
    }
}

// =============================================================================
// どの建物のことか
// =============================================================================

/// サービス名だけでは、EC2 が3台在ると3つとも同じ——論理IDが唯一の見分け。
#[test]
fn the_title_names_which_building_it_is() {
    use game_app::play::ui::inspector::NodeTitle;
    let bound = [id("Web1")];
    let title = NodeTitle::new("Amazon EC2", &bound);
    assert_eq!(title.service, "Amazon EC2");
    assert_eq!(title.logical_id.as_deref(), Some("Web1"));
    assert_eq!(title.one_line(), "Amazon EC2 (Web1)");
}

/// 主リソースだけを出す（docs/17 §9-1）——ALB は3つ結ばれている。
#[test]
fn only_the_primary_resource_appears_in_the_title() {
    use game_app::play::ui::inspector::NodeTitle;
    let bound = [id("Alb1"), id("Listener1"), id("TargetGroup1")];
    let title = NodeTitle::new("Application Load Balancer", &bound);
    assert_eq!(
        title.logical_id.as_deref(),
        Some("Alb1"),
        "⚠️ **関連リソースまで見出しに並べている**"
    );
}

/// 結ばれていない建物では何も出さない——「（不明）」と書かない。
#[test]
fn a_building_with_no_source_says_only_its_service() {
    use game_app::play::ui::inspector::NodeTitle;
    let title = NodeTitle::new("Amazon EC2", &[]);
    assert_eq!(title.logical_id, None);
    assert_eq!(
        title.one_line(),
        "Amazon EC2",
        "⚠️ **空の括弧や「不明」を出している**"
    );
}

// =============================================================================
// 意味の名前で出す（docs/58 §3.6・順位22 段2'）
// =============================================================================

/// 表示名が在る行は、意味の名前で出る（docs/58）。CFn の名前は人には読めない。
#[test]
fn a_row_with_a_display_name_shows_the_meaning_not_the_cfn_name() {
    let groups = defs_only("ec2");
    let row = groups
        .iter()
        .flat_map(|g| &g.instances)
        .flat_map(|i| &i.rows)
        .find(|r| r.name == "InstanceType")
        .expect("EC2 に InstanceType が在る");
    assert_eq!(row.shown_name(), "インスタンスの型");
    // `name` は CFn のまま——正本の鍵を書き換えない（docs/58 §3.1）
    assert_eq!(row.name, "InstanceType");
}

/// 意味の名前を出したら、必ず正本へ戻れる（docs/58「CFn を隠すのではない」）。
/// 指の下に `AWS::…::… の …` が出る。
#[test]
fn showing_a_meaning_always_keeps_a_way_back_to_the_source() {
    let groups = defs_only("ec2");
    for row in groups
        .iter()
        .flat_map(|g| &g.instances)
        .flat_map(|i| &i.rows)
    {
        let Some(def) = row.def else { continue };
        let renamed = iac_core::display::display_name(def.cfn_type, def.name).is_some();
        let hover = row.name_hover().unwrap_or_default();
        if renamed {
            assert!(
                hover.contains(def.cfn_type) && hover.contains(def.name),
                "⚠️ **意味の名前を出したのに正本へ戻れない**: {} / {hover}",
                def.name
            );
        } else {
            // 同じ字を2度出さない——名前を変えていないなら添えない
            assert!(
                !hover.contains(def.cfn_type),
                "⚠️ **名前を変えていないのに CFn 名を重ねている**: {} / {hover}",
                def.name
            );
        }
    }
}

/// 表示名が無い行は CFn の名前のまま（📦 の行はこれ）。件数は書かない（古くなる）。
/// 埋めない——名前の有無で、指の下に出すものが変わる（同じ字を2度出さないため）。
#[test]
fn a_row_without_a_display_name_keeps_the_cfn_name() {
    let groups = defs_only("ec2");
    let row = groups
        .iter()
        .flat_map(|g| &g.instances)
        .flat_map(|i| &i.rows)
        .find(|r| r.name == "ImageId")
        .expect("EC2 に ImageId が在る");
    assert!(
        iac_core::display::display_name("AWS::EC2::Instance", "ImageId").is_none(),
        "前提: 名前を付けていない行である"
    );
    assert_eq!(row.shown_name(), "ImageId");
}

/// 未知プロパティは必ず CFn の名前（docs/17 §4）。意味が分かっていないものに意味の名前を出さない。
#[test]
fn an_unknown_property_is_never_given_a_meaning() {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Instance1"),
            IaCResource::with_properties(
                "AWS::EC2::Instance",
                bag(&[
                    ("InstanceType", CfnValue::Str("t3.micro".to_string())),
                    ("MadeUpField", CfnValue::Str("keep me".to_string())),
                    // 他の型でだけ名前が付いている綴り——`AWS::SNS::Subscription.Protocol` には
                    // 表示名が在るが、EC2 の `Protocol` は台帳に無い未知プロパティ
                    ("Protocol", CfnValue::Str("tcp".to_string())),
                ]),
            ),
        )
        .unwrap();
    let groups = inspector::iac_details("ec2", &props, &[id("Instance1")]);
    let rows: Vec<&inspector::PropertyRow> = groups
        .iter()
        .flat_map(|g| &g.instances)
        .flat_map(|i| &i.rows)
        .collect();
    let unknown = rows
        .iter()
        .find(|r| r.name == "MadeUpField")
        .expect("⚠️ **未知プロパティを落としている**");
    assert!(unknown.def.is_none(), "前提: 台帳に無い");
    assert_eq!(unknown.shown_name(), "MadeUpField");
    assert_eq!(
        unknown.name_hover(),
        None,
        "⚠️ **付けようのない名前を添えている**"
    );
    // 綴りが他の型の表示名と重なっていても引かない——表の鍵は `(CFn型, 経路)`
    // （docs/58 §3.1）。名前だけで引くと、別の設定に別の意味の名前が付く
    let borrowed = rows
        .iter()
        .find(|r| r.name == "Protocol")
        .expect("⚠️ **未知プロパティを落としている**");
    assert!(borrowed.def.is_none(), "前提: EC2 の Protocol は台帳に無い");
    assert_eq!(
        borrowed.shown_name(),
        "Protocol",
        "⚠️ **別の型の表示名を借りている**（表の鍵は型を含む）"
    );
    // 知っている行のほうは意味で出る——対にしないと「全部そのまま」でも通る
    let known = rows
        .iter()
        .find(|r| r.name == "InstanceType")
        .expect("在る行");
    assert_eq!(known.shown_name(), "インスタンスの型");
}

/// 触れない理由は、名前を変えても消えない（docs/18 §5.5.1）。
/// 正本の名前と理由を1つの吹き出しに束ねたので、束ねて理由が落ちていないことを見る。
#[test]
fn the_reason_you_cannot_edit_survives_being_bundled_with_the_source_name() {
    let groups = defs_only("rds");
    let rows: Vec<&inspector::PropertyRow> = groups
        .iter()
        .flat_map(|g| &g.instances)
        .flat_map(|i| &i.rows)
        .collect();
    // 📦 の行——触れない理由が在り、名前は付けていない
    let held = rows
        .iter()
        .find(|r| r.def.is_some_and(|d| d.state == State::HeldOnly))
        .expect("RDS に 📦 の行が在る");
    let hover = held.name_hover().expect("⚠️ **理由が消えた**");
    assert!(
        hover.contains("編集できません"),
        "⚠️ **理由が出ていない**: {hover}"
    );
    // `readOnly` の行にも理由が出る
    let ro = rows
        .iter()
        .find(|r| r.def.is_some_and(|d| d.state == State::ImportOnly))
        .expect("RDS に 📥 の行が在る");
    assert!(ro.name_hover().is_some(), "⚠️ **理由が消えた**");
}

/// 出す字が空にならない（空だと画面から項目が消え、触れなくなる）。台帳のサービスを広く通す。
#[test]
fn no_row_is_ever_shown_with_an_empty_name() {
    for service in [
        "ec2",
        "rds",
        "lambda",
        "s3",
        "sqs",
        "alb",
        "asg",
        "fargate",
        "dynamodb",
        "cloudfront",
        "elasticache",
        "apigateway",
        "eventbridge",
        "sns",
        "vpc",
    ] {
        for row in defs_only(service)
            .iter()
            .flat_map(|g| &g.instances)
            .flat_map(|i| &i.rows)
        {
            assert!(
                !row.shown_name().trim().is_empty(),
                "⚠️ **空の名前**: {service} / {}",
                row.name
            );
        }
    }
}

/// 長い値は真ん中を省き、末尾を残す——右パネルが狭く、ARN でいちばん要るのは末尾のモデルID。
///
/// 候補で閉じる（セレクトボックス）道は採らない（docs/22 §4.2）——正本は実AWSで有効な値を
/// 何でも持てなければならない。
#[test]
fn a_long_value_keeps_both_ends_so_the_model_id_stays_readable() {
    use game_app::play::ui::inspector::ellipsize;

    assert_eq!(ellipsize("t3.micro", 44), None);
    assert_eq!(ellipsize(&"a".repeat(44), 44), None);

    let arn =
        "arn:aws:bedrock:ap-northeast-1::foundation-model/anthropic.claude-3-haiku-20240307-v1:0";
    let short = ellipsize(arn, 44).expect("⚠️ **88字が省かれていない**");
    assert!(
        short.chars().count() <= 44,
        "⚠️ **省いたのに長い**（{}字）: {short}",
        short.chars().count()
    );
    // 末尾のモデルIDが残る——ここが見分けの要
    assert!(
        short.ends_with("v1:0"),
        "⚠️ **後ろを切っている**（何のモデルか読めない）: {short}"
    );
    // 頭も残る——何の ARN かが分かる
    assert!(short.starts_with("arn:"), "⚠️ **頭が消えている**: {short}");
    assert!(short.contains('…'), "省いた印が無い: {short}");

    // 日本語でも文字の境目で壊れない（`char` で数える）
    let ja = "あ".repeat(80);
    let short = ellipsize(&ja, 20).expect("省かれる");
    assert!(short.chars().count() <= 20, "{short}");
}
