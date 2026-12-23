//! 設計状態の番人（docs/23 §4.2.2a）: 設計の更新が `play/project/mod.rs` に閉じていること
//! （docs/59 §18.11）。すべてが同じ enum を通ることではない。
//!
//! 置き場所は走査対象ではなく守っている境界で決める（2026-08-27 利用者指摘）——設計状態へ触れていても、
//! 守るのが UI 表示・入力操作・カメラなら `ui`（例: `the_import_runs_after_the_egui_pass` は
//! システムの実行順なので `ui`）。
//!
//! 並び（docs/23 の推奨順）: 1 Reset／Import／Recover／Load → 2 Place／Remove／Move →
//! 3 Edit／`ProjectWrite` → 4 Connect／Disconnect → 5 全体走査型の書き手・到達性

use super::helpers::{
    brace_body, code_only, crate_src, function_body, generic_args_after, mentions,
    names_with_aliases, production_sources, project_src, test_mod_at, type_name_of,
};

use std::path::PathBuf;

// ══════════════════════════════════════════════════════════════
// 1 Reset／Import／Recover／Load
// ══════════════════════════════════════════════════════════════

/// プレイ入場の掃除が登録されていること。
///
/// `enter_sandbox` は単体で試せるが、登録し忘れは起動しないと分からない——試験側で自前に登録すると、
/// 本番が外しても通る（変異で実際にそうなった）。入口は `enter_sandbox` の1本（設計状態・UI 一時状態・
/// Simulation の3処理を順に呼ぶ Coordinator）。
#[test]
fn the_play_state_reset_is_registered_on_entering_the_game() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let enter = src
        .find("OnEnter(GameState::InGame)")
        .expect("入場の登録が無い");
    let exit = src
        .find("OnExit(GameState::InGame)")
        .expect("退場の登録が無い");
    assert!(
        enter < exit,
        "入場より先に退場が書かれている（この検査の前提）"
    );
    let block = &src[enter..exit];
    assert!(
        block.contains("enter_sandbox"),
        "OnEnter(GameState::InGame) に enter_sandbox が無い——\
         前回の選択・取り込んだ正本・出したままの窓が次のプレイへ持ち越される"
    );
    // 入口を2本にしない——`enter_sandbox` の中の処理をスケジュールから直接呼ぶと、Coordinator を
    // 通らない道ができる。旧2本（`setup_city` / `seed_sandbox_network`）は Reset に畳んで消した
    for bypass in [
        "clear_design_state",
        "clear_transient_ui",
        "setup_city",
        "seed_sandbox_network",
    ] {
        assert!(
            !block.contains(bypass),
            "⚠️ **{bypass} をスケジュールから直接呼んでいる**——\
             入口は enter_sandbox の1本にすること（docs/59 §15.1）"
        );
    }
}
/// 入退場で勝手に保存・復元しないこと（2026-08-06 決定）。戻し禁止の番人。
///
/// 黙って保存する形は失敗を出す場所が無い（`capture` が拒んだ回に、その回の作業が全部消えた）。
/// 黙って復元する形は、盤面に在るものがいつ置いたものか読めない。
/// 読み書きは `SAVE` / `LOAD` を押したときだけ（`play/ui/windows/save.rs`）。
#[test]
fn the_sandbox_is_not_saved_or_restored_automatically() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let enter = src
        .find("OnEnter(GameState::InGame)")
        .expect("入場の登録が無い");
    let exit = src
        .find("OnExit(GameState::InGame)")
        .expect("退場の登録が無い");
    assert!(
        enter < exit,
        "入場より先に退場が書かれている（この検査の前提）"
    );
    // 登録の範囲だけを見る——ファイル全体だと下の関数定義まで拾う
    let after_exit = &src[exit..];
    let on_exit = &after_exit[..after_exit.find(".add_systems(").unwrap_or(after_exit.len())];
    for (block, when, why) in [
        (
            code_only(&src[enter..exit]),
            "入場",
            "入るたびに前回の続きが戻る（盤面に在るものが今日置いたものか分からない）",
        ),
        (
            code_only(on_exit),
            "退場",
            "黙って保存する形へ戻っている（拒まれた回に作業が全部消えるのに気付けない）",
        ),
    ] {
        // 旧名も見る——関数を作り直して同じことをする変更も止める
        for banned in [
            "run_load",
            "run_save",
            "restore_sandbox",
            "save_sandbox",
            "load_from_disk",
            "write_to_disk",
        ] {
            assert!(
                !block.contains(banned),
                "{when}の登録に `{banned}` が居る: {why}"
            );
        }
    }
}
/// 省いた記録を消すのは「置き換え」のときだけ。
///
/// v1 の復帰の道は「元テンプレートを読み直す」だけ。置き換えなら新しい値が来ているので消してよいが、
/// 「足す」は既存の正本を読み直していない——消すと、値の抜けたテンプレートを書き出せる。
/// 振る舞いは `tests/play_state_reset.rs` が本番の `apply` で見る。ここは消去が置き換えの枝の中に
/// 在ることを固定する。
#[test]
fn the_omissions_are_cleared_only_when_replacing() {
    // 判断は `play/project/mod.rs` の `apply_import` に在る（同じ判断を2箇所に置かない）
    let src = std::fs::read_to_string(crate_src().join("play/project/mod.rs"))
        .expect("play/project/mod.rs");
    let at = src
        .find("pub fn apply_import(")
        .expect("apply_import が無い");
    let body = &src[at..at + src[at..].find("\n}").expect("関数の終わりが無い")];
    // 枝の中に在ることを見る——位置の前後だけだと、枝の直後へ出す変異が通った
    let open = body
        .find("AppliedAs::Replace {")
        .expect("置き換えの枝が無い");
    let inside = brace_body(&body[open + "AppliedAs::Replace ".len()..]);
    // 受け手の名前で見ない——束の名前（`state` / `iac`）が変わっただけで鳴る
    assert!(
        inside.contains(".omitted.clear();"),
        "省いた記録を置き換えの枝の外で消している——足したときも消える:\n{inside}"
    );
}
/// 取り込みでも同じ射影を通ること（入口が3つあるので全部見る）。
#[test]
fn the_import_projects_the_reserved_concurrency_onto_the_board() {
    let src = std::fs::read_to_string(crate_src().join("iac/build.rs")).expect("iac/build.rs");
    assert!(
        src.contains("projection::apply_reserved_concurrency("),
        "取り込んだ並行実行の上限が盤面へ届かない"
    );
}
/// バリアント未解決の作り手は1本（docs/24 §5・段3）。
///
/// 同じ事実 `(VariantUndecidable, Resource(..))` を取り込みと射影の両方が出す。docs/24 §5 は
/// 「1つの code の作り手（owner）は1本の導出関数」と決めている——書き写すと、取り込み直後と編集後で
/// 同じ事実が別のことを言う。
///
/// 取り込みが盤面の `variant` を当て直していないことも見る——当て直すと渡された計画を無視し、
/// `ExistingBindingDiffersFromPlan` の食い違い検査が意味を失う（`iac/build.rs`）。
/// ソースを読む理由: 取り込みだけ別の関数で同じ報告を作っても、件数が同じなら実行時の試験を通る。
#[test]
fn the_undecidable_variants_come_from_one_producer() {
    const PRODUCER: &str = "report_variants_without_a_building(";
    let build = std::fs::read_to_string(crate_src().join("iac/build.rs")).expect("iac/build.rs");
    let project =
        std::fs::read_to_string(crate_src().join("iac/projection.rs")).expect("iac/projection.rs");

    // ① 作り手は1つだけ定義されている
    assert_eq!(
        project.matches(&format!("fn {PRODUCER}")).count(),
        1,
        "建物が無いぶんの報告を作る関数が1本でない"
    );
    // ② 取り込みがそれを呼ぶ——呼ばないと取り込み直後だけ診断が消える
    assert!(
        build.contains(PRODUCER),
        "取り込みが共通の作り手を通っていない——取り込んだ直後だけ診断が出ない"
    );
    // ③ 射影も同じ1本を通る（片方が自前の複製へ戻っていない）
    let at = project
        .find("fn apply_variants(")
        .expect("射影が無い——番人が対象を見失っている");
    let open = at + project[at..].find('{').expect("本体が無い");
    assert!(
        brace_body(&project[open..]).contains(PRODUCER),
        "射影が共通の作り手を通っていない（作り手が2本になっている）"
    );
    // ④ 取り込みは盤面のバリアントを触らない（報告だけを足す）
    for forbidden in [
        "set_variant(",
        "apply_variants(",
        "apply_document_to_board(",
    ] {
        assert!(
            !build.contains(forbidden),
            "取り込みが `{forbidden}` を呼んでいる——渡された計画を無視するので、\
             `ExistingBindingDiffersFromPlan` の食い違い検査が意味を失う"
        );
    }
}
/// 実効のバリアント（上書き ?? 導出）を決める関数は1本（docs/25 §2）。
///
/// 読むのは当て直し（`projection::apply_variants`）と配置の判断（`build::build_board`）の2経路。
/// 別々に書くと割れる——`InstanceType: p4d.24xlarge` は導出では `Unplaced` なので、上書きは
/// 「置けるようになる」まで含む。配置だけが導出を直に読むと、「型は変わるが建物が出ない」か
/// 「建物は出るが型は導出のまま」になる。実行時の試験は、両経路がたまたま同じ答えを出す入力を選べてしまう。
#[test]
fn the_effective_variant_is_decided_in_one_place() {
    const DECIDER: &str = "effective_variant(";
    let project =
        std::fs::read_to_string(crate_src().join("iac/projection.rs")).expect("iac/projection.rs");
    let build = std::fs::read_to_string(crate_src().join("iac/build.rs")).expect("iac/build.rs");

    // ① 決める関数は1つだけ定義されている
    assert_eq!(
        project.matches(&format!("fn {DECIDER}")).count(),
        1,
        "実効のバリアントを決める関数が1本でない"
    );
    // ② 導出（`Placement`）を直に読み分けるのはその関数の中だけ——外に出ると、上書きを見ない判断が生える
    let at = project
        .find(&format!("pub fn {DECIDER}"))
        .expect("決める関数が無い——番人が対象を見失っている");
    let open = at + project[at..].find('{').expect("本体が無い");
    let inside = brace_body(&project[open..]);
    for arm in ["Placement::Placeable", "Placement::Unplaced"] {
        assert_eq!(
            mentions(&project, arm),
            mentions(inside, arm),
            "`{arm}` を読む場所が実効のバリアントを決める関数の外にある（判断が2箇所になる）"
        );
        // ③ 配置の判断は導出を直に読まない（ここが本丸）
        assert_eq!(
            mentions(&build, arm),
            0,
            "取り込みの配置が `{arm}` を直に読んでいる——上書きで置けるようになる、が届かない"
        );
    }
    // ④ 両経路がその1本を実際に読んでいる（「関数はあるが誰も呼んでいない」を作らない）
    assert!(
        build.contains(DECIDER),
        "配置の判断が実効のバリアントを読んでいない"
    );
    let at = project.find("fn apply_variants(").expect("当て直しが無い");
    let open = at + project[at..].find('{').expect("本体が無い");
    assert!(
        brace_body(&project[open..]).contains(DECIDER),
        "当て直しが実効のバリアントを読んでいない（導出へ引き戻す経路が戻っている）"
    );
}
// ══════════════════════════════════════════════════════════════
// 2 Place／Remove／Move
// ══════════════════════════════════════════════════════════════

/// 配置が正本を作る入口を1本に保つこと（docs/20 §1.3）。
#[test]
fn placement_authors_the_document_through_one_entry() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    // `city.place_in` を直に呼ばない——盤面だけできて正本が置き去りになる
    assert!(
        !src.contains("city.place_in("),
        "配置が `CityGraph::place_in` を直に呼んでいる（正本を作らない道ができる）"
    );
    // 正本を作る／消すのは `play/project/mod.rs` の中だけ（`only_the_project_module_authors_the_document`）
    assert!(
        src.contains("project::apply_place("),
        "配置が `project::apply_place` を通っていない"
    );
    // 撤去の条項は外した（2026-12-20・docs/71 R3-2 まとまり C）——右クリックの撤去は
    // `placement::…::a_right_click_*` が本物の `place_or_remove` を回して見る
    // 採番をあちこちから呼ばない（docs/20 §1.3）
    assert!(
        !src.contains(".allocate("),
        "配置が採番を直に呼んでいる（入口が増える）"
    );
}

/// 「正本を作らない置き方」は型として存在しない（2026-09-02・docs/20 §1.8 の改訂）。
///
/// 改訂前は `iac::author::Authoring { Document, BoardOnly }` で分け、ミッションは `BoardOnly` だった
/// ——同じ盤面に正本を持つ建物と持たない建物が並び、ミッションを書き出すと初期構成も置いた建物も
/// 出てこなかった。ミッションも正本へ通すと決めて enum ごと消し、`place` は必ず主リソースを作る。
///
/// `play::placement::Authoring` は別物（Bevy の SystemParam 束）——字面で `Authoring` を禁じると空振りする。
#[test]
fn there_is_no_way_to_place_without_authoring() {
    let author = std::fs::read_to_string(crate_src().join("iac/author.rs")).expect("iac/author.rs");
    let code = code_only(&author);
    // enum が復活していない
    assert!(
        !code.contains("enum Authoring"),
        "⚠️ **`iac::author::Authoring` が戻っている**——\
         **「正本を作らない置き方」が型として作れる状態に戻った**（docs/20 §1.8 の改訂）"
    );
    // `place` が必ず `prepare` を通ること（0箇所なら上は空振り）。
    // `function_body` は `fn ` を自分で付けるので、`"pub fn place("` を渡すと見失う
    let body = function_body(&author, "place").expect("place が無い");
    assert!(
        body.contains("prepare(document, allocator"),
        "⚠️ **`place` が主リソースを用意していない**——入口ごと消えている"
    );
    // 条件付きにしていない——`if` で包むと元の形へ戻せる
    assert!(
        !body.contains("if source") && !body.contains("is_sandbox"),
        "⚠️ **`place` が「どこで遊んでいるか」を見ている**——\
         **正本の作否は置き場所だけで決まる**"
    );
    // 配置側にも戻り道が無いこと
    let placement = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    assert!(
        !code_only(&placement).contains("author::Authoring"),
        "⚠️ **配置が `iac::author::Authoring` を使っている**——**分岐が戻っている**"
    );
}

/// RDS を VPC の中へ置く道が、画面から正本まで繋がっている（docs/52 段1〜3）——
/// 「置けるが正本に何も書かれない」状態を作らない（docs/52 §2.1・docs/43 の往復断絶と同型）。
#[test]
fn placing_a_database_in_a_vpc_reaches_the_template() {
    // 段1: 帯に落ちたとき何を訊くかは純関数の1本（`play::band_ask`）。判断そのものは
    // `tests/drop_target.rs` が RDS / EC2 / S3 で固定する
    let placement = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let code = code_only(&placement[..test_mod_at(&placement)]);
    assert!(
        code.contains("play::band_ask("),
        "帯に落ちたときの判断が純関数を通っていない"
    );
    // 型名を並べない——判断は `iac_core` の1本から引く
    assert!(
        !code.contains("\"AWS::RDS::DBInstance\""),
        "画面側で型名を並べている（サービスを足すたびに表が伸びる）"
    );

    // 段2: 窓が「既存を選ぶ」と「作る」の両方を出し、AZ の但し書きを出す
    let ui = std::fs::read_to_string(crate_src().join("play/placement/place_into_window.rs"))
        .expect("play/placement/place_into_window.rs");
    let ui = code_only(&ui[..test_mod_at(&ui)]);
    for (mark, why) in [
        ("Answer::ExistingGroup", "既存の Group を選べない"),
        ("Answer::NewGroup", "Subnet から Group を作れない"),
        ("AZ_NOT_CHECKED", "AZ を見ていないことを窓で言っていない"),
    ] {
        assert!(ui.contains(mark), "{why}");
    }

    // 段3: 正本へ書く側が在る
    let author = std::fs::read_to_string(crate_src().join("iac/author.rs")).expect("iac/author.rs");
    let author = code_only(&author[..test_mod_at(&author)]);
    assert!(
        author.contains("companion"),
        "付属リソース（Group）を正本へ入れていない"
    );
    // Group をノードに結ばない——結ぶと2台目が置けず、1台目の撤去で共有中の Group まで消える
    let bind = author
        .find("bindings\n")
        .or_else(|| author.find("bindings."));
    assert!(
        bind.is_some(),
        "対応表を触る場所が無い——番人が対象を見失っている"
    );
    assert!(
        !author.contains("vec![prepared.logical_id.clone(), "),
        "Group をノードに結んでいる（共有できるものを1ノードの持ち物にしている）"
    );
}

/// 走らせている間は置けない（2026-08-19 実機判断・docs/02 §1.2）。
///
/// docs/02 は「停止中は部品追加が可能→再開」「通常実行中は不可」と決めている。自動配線を廃止した
/// （docs/47）ので、走行中に置いた建物は線が無く、動かないまま固定費だけ掛かる。
#[test]
fn nothing_is_placed_while_the_clock_runs() {
    let src = code_only(
        &std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
            .expect("play/placement/mod.rs"),
    );
    let at = src
        .find("pub fn select_during_run(")
        .expect("走行中のシステムが無い");
    let body = &src[at..];
    let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
    let body = &body[..end];
    // 字で見るので、`let _ = author_place;` のように呼び出しの形を取らない書き方は捕まらない
    // （変異で確認）。うっかり呼び出しを足す形は止まる
    for forbidden in [
        "author_place(",
        "placement::name_window::open(",
        "decide_into(",
    ] {
        assert!(
            !body.contains(forbidden),
            "⚠️ **走行中に `{forbidden}` を通している**——\
             走らせたまま置いた建物は線が無く、動かないまま課金される"
        );
    }
    // システムの引数からも見る——正本と盤面を書ける形で受け取らなければ、そもそも置けない（字より強い）
    assert!(
        !body.contains("mut authoring: Authoring") && !body.contains("mut city: ResMut<CityGraph>"),
        "⚠️ **走行中のシステムが正本か盤面を書ける形で受け取っている**——\
         受け取らなければ置きようがない"
    );
    // 建物を選ぶのは残す——走らせているときこそ、どれが詰まっているかを見たい
    assert!(
        body.contains("selected_node.0 = Some("),
        "⚠️ **走行中に建物を選べない**——右パネルが開かない"
    );
    // 建物の選択は押した瞬間（`just_pressed`）を直に見る——`gesture` は建物の上でジェスチャを始めない
    // （`PressContext::starts_board_gesture` が `on_node` で断る）ので、建物を押しても `BoardClick` は
    // `None` のまま。かつて走行中だけ `BoardClick` を見ていて右パネルが開かなかった。
    // 入れ子の内側の `if` を拾わないよう、選ぶ前の範囲全体を見る
    let selects = body
        .find("selected_node.0 = Some(")
        .expect("上で在ることを確かめてある");
    let head = &body[..selects];
    assert!(
        head.contains("if buttons.just_pressed(MouseButton::Left)"),
        "⚠️ **走行中の選択が「押した瞬間」を見ていない**——\
         `BoardClick` は建物の上では立たない（`gesture` が `on_node` で断る）ので、\
         これだと選べない"
    );
    // 選ぶ前に `BoardClick` で門を閉めていないこと——閉めると建物が選べない
    assert!(
        !head.contains("board_click.0.is_none()") && !head.contains("board_click.0.is_some()"),
        "⚠️ **建物を選ぶ前に `BoardClick` を見ている**——\
         建物の上では立たないので、そこで必ず止まる"
    );
    // 空きマスを押しても黙らない——何も起きないと「壊れている」と読まれる
    assert!(
        body.contains("RUNNING_CANNOT_PLACE"),
        "⚠️ **置けない理由を言っていない**"
    );
}

/// 複数 Subnet の型を、単一 `SubnetId` の道へ流さない。
///
/// 枠へ落としたときも書き先の形で分ける——`Into::Subnet` は `can_move` に弾かれて何も書かないので、
/// 正本では枠の外・マスは枠の中という食い違いが生まれ、幾何の門（`placing_clash`）が拒否する
/// （「落とせない」に見えた）。直接書かずに窓を通す——awsvpc も `VpcConfig` も Security Group が要る
/// （`check_nested` が0件を断る）ので、訊かずに書くと成立しない構成になる。
#[test]
fn a_subnet_drop_uses_the_shape_of_the_write_target() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let code = code_only(&src[..test_mod_at(&src)]);
    // 関数を先に絞る——同じ腕が拒否プレビューにも在り、ファイル全体で探すとそちらを拾う
    let body = {
        let fat = code
            .find("fn decide_into(")
            .expect("入り先を決める1本が無い");
        brace_body(&code[fat + code[fat..].find('{').expect("本体")..])
    };
    let at = body
        .find("DropTarget::Subnet(id) =>")
        .expect("枠へ落としたときの腕が無い（消したなら番人の宛先も直すこと）");
    let arm = brace_body(&body[at + body[at..].find('{').expect("本体")..]);
    // 形で分けている（型名を並べていない）
    assert!(
        arm.contains("band_ask("),
        "⚠️ **枠へ落としたとき、書き先の形を見ていない**——         複数 Subnet の型が単一 `SubnetId` の道へ流れる"
    );
    // 窓を通す（直に書かない）
    assert!(
        arm.contains("open_choose_subnets("),
        "⚠️ **窓を開かずに書いている**——Security Group を訊かずに awsvpc は成立しない"
    );
    // 窓を組み立てる場所は1つ——帯からと枠からで中身が食い違わない
    assert_eq!(
        code.matches("crate::play::placement::place_into_window::open(")
            .count(),
        1,
        "⚠️ **窓を2箇所で組み立てている**——片方だけ `groups` を渡し忘れると黙って消える"
    );
    // 拒否プレビューも同じ判断をする（`the_refusal_preview_reads_the_same_judgement_as_the_real_one`）——
    // 本番が窓を開くのにプレビューが赤くすると、置けるマスが「置けない顔」になる
    let preview = {
        let fat = code
            .find("pub fn watch_refused_cell(")
            .expect("拒否プレビューが無い");
        brace_body(&code[fat + code[fat..].find('{').expect("本体")..])
    };
    assert!(
        preview.contains("band_ask("),
        "⚠️ **プレビューが書き先の形を見ていない**——\
         本番は窓を開くのに、マスだけ拒否の顔になる"
    );
}

// ══════════════════════════════════════════════════════════════
// 3 Edit／`ProjectWrite`
// ══════════════════════════════════════════════════════════════

/// リクエスト元の地域を書くのは `play/project/mod.rs` の入口だけ（docs/42 §2.6・docs/71 R3-2 まとまり D3）。
///
/// 届け先は3つ（画面の状態・次のシムの `Mission`・走行中の `Simulation`）。「同じ値を3か所へ代入する」を
/// 書き写すと、必ずどれかが漏れる（走行中のシムへの届けが実際に漏れていた）。3つへ届くことは
/// `tests/hud_apply.rs` の `the_demand_region_reaches_all_three_places` が押して見る。
///
/// # これは書き込みの境界（振る舞いでは見分けられない）
///
/// 入口の外で同じ3つを書いても、書いた直後の状態は同じに見える。そこで書ける場所を見る
/// （`game_app` の中で、`demand_region` への代入と `set_demand_region(` の呼び出し）。
#[test]
fn only_the_project_writes_the_demand_region() {
    let mut writers = Vec::new();
    let mut offenders = Vec::new();
    for (path, src) in production_sources() {
        if !path.contains("game_app/src/") {
            continue;
        }
        let code = code_only(&src);
        let assigns = code.lines().any(|l| {
            l.find("demand_region")
                .map(|at| l[at + "demand_region".len()..].trim_start())
                .is_some_and(|rest| rest.starts_with('=') && !rest.starts_with("=="))
        });
        if !(assigns || code.contains("set_demand_region(")) {
            continue;
        }
        if path.ends_with("game_app/src/play/project/mod.rs") {
            writers.push(path);
        } else {
            offenders.push(path);
        }
    }
    assert!(
        !writers.is_empty(),
        "⚠️ **入口が地域を書いていない**——番人が対象を見失っている"
    );
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "⛔ **リクエスト元の地域を入口の外で書いている**——`project::apply_demand_region` を通すこと: {offenders:?}"
    );
}

/// 「読むだけ」と宣言した節が、本当に何も書かない（docs/42 §2.5）。
///
/// `&` しか受け取らないことが契約——`&mut` が1つ増えると「読むだけの節」が嘘になる。
/// 正本（`IaCDocument`）へも触れない（panels が IaC を直接操作する依存を作らない。docs/42 §2 の群分け）。
#[test]
fn the_read_only_sections_take_nothing_mutable() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/left_readonly.rs"))
        .expect("play/ui/panels/left_readonly.rs");
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    // `&mut` は描き先の `ui` だけ——行で数えない（1行に複数の引数が並ぶ）
    let all_muts = code.matches("&mut ").count();
    let ui_muts = code.matches("ui: &mut egui::Ui").count();
    assert!(
        ui_muts > 0,
        "この検査の前提が崩れている（`ui` を受けていない）"
    );
    assert_eq!(
        all_muts, ui_muts,
        "⚠️ **読むだけの節が `ui` 以外の `&mut` を受けている**\n{code}"
    );
    // 正本にも保存にも触らない
    for forbidden in ["IaCDocument", "iac_core::", "crate::iac::", "SaveState"] {
        assert!(
            !code.contains(forbidden),
            "⚠️ **読むだけの節が `{forbidden}` に触れている**（panels は正本を操作しない）"
        );
    }
}

/// プロパティ編集の部品は、打ちかけの状態と意図の箱しか触らない（docs/42 §2.11）。
///
/// 触ってよいのは編集セッション（`edit::Editing`。打ちかけの字はここにしか無い）と意図の箱
/// （`edit::EditAction`）だけ。正本・盤面・選択・シムには手を伸ばさない——描いている最中に正本を
/// `&mut` で触ると、同じフレームの他の行が書き換わった後の値を読む。箱を当てるのは描き終えた後
/// （`play::project::hud_requests::apply_hud_requests`）。
#[test]
fn the_property_edit_widgets_touch_only_the_editing_session_and_the_intent_box() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/property_edit.rs"))
        .expect("play/ui/panels/property_edit.rs");
    let code = code_only(&src);
    for forbidden in [
        "IaCDocument",
        "CityGraph",
        "apply_action(",
        "apply_to(",
        "remove_from(",
        "get_mut(",
        "crate::iac::",
    ] {
        assert!(
            !code.contains(forbidden),
            "⚠️ **編集の部品が `{forbidden}` を触っている**——箱へ積み、当てるのは `project::hud_requests::apply_hud_requests`"
        );
    }
    // 触ってよい2つは受け取る
    for needed in ["EditAction", "edit::"] {
        assert!(
            code.contains(needed),
            "⚠️ **`{needed}` を受け取っていない**（打っても何も起きない）"
        );
    }
    // 組み立て役が呼んでいる——行を描くのは `panels/inspector/iac.rs`（docs/42 §2.14）
    let iac = code_only(
        &std::fs::read_to_string(crate_src().join("play/ui/panels/inspector/iac.rs"))
            .expect("play/ui/panels/inspector/iac.rs"),
    );
    assert!(
        iac.contains("iac_property_row("),
        "⚠️ **IaC の節が行を描いていない**——切り出した先が在っても画面には出ない"
    );
}

/// 左パネルの入力を持つ節も、正本・保存・シムへ直接書かない（docs/42 §2.8）。
///
/// 「押されたこと」（`skip_to` / `Picked` / 地域）を返し、当てるのは外（地域は
/// `play::project::apply_demand_region` の1本）。`&mut` で受けてよいのは描き先の `ui` と、
/// 絞り込みの文字列（節自身の見た目）だけ。
#[test]
fn the_left_input_sections_do_not_write_the_state_they_report() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/left_input.rs"))
        .expect("play/ui/panels/left_input.rs");
    let code = code_only(&src);
    // 正本・保存・走行中のシムへ書かない
    for forbidden in [
        "IaCDocument",
        "crate::iac::",
        "set_demand_region(",
        "apply_demand_region(",
        ".skip_to =",
        "sel.service",
        "SaveState",
    ] {
        assert!(
            !code.contains(forbidden),
            "⚠️ **入力の節が `{forbidden}` を触っている**——押されたことを返し、当てるのは `project::hud_requests::apply_hud_requests`"
        );
    }
    // `&mut` は `ui` と絞り込みだけ（`&mut demand` はコンボボックスの一時値）
    for l in code.lines().filter(|l| l.contains("&mut ")) {
        let l = l.trim();
        assert!(
            l.starts_with("ui: &mut egui::Ui")
                || l.starts_with("pub(crate) fn meter(ui: &mut egui::Ui")
                // 報せを描くだけの節（docs/50 §4.2 判断9）——1行に収まるので上の「引数が行頭」の形に当たらない
                || l.starts_with("pub(crate) fn board_notices<'a>(ui: &mut egui::Ui")
                || l.starts_with("filter: &mut String")
                || l.starts_with("&mut demand"),
            "⚠️ **入力の節が想定外の `&mut` を持っている**: {l}"
        );
    }
}

/// セーブで省いた値が書き出しを止めること（docs/17 §6.1）。
#[test]
fn the_omitted_values_block_the_export() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/windows/export.rs"))
        .expect("play/ui/windows/export.rs");
    assert!(
        src.contains("redact::blocks_export(&state.omitted)"),
        "省いた値を見ていない——欠けたテンプレートを書き出す"
    );
}

/// 盤面の型を書くのは、正本からの射影だけ（docs/22 §4.2 決定7・docs/25 §8・docs/71 R3-2 まとまり D1）。
///
/// 2026-08-05 まで、インスペクタ上部の `type:` コンボが正本を通さず盤面の型だけ差し替えていた
/// （`CityGraph::change_variant`）——シムは `mem-1024` で走るのに、書き出す CFn は `MemorySize: 128` のまま。
///
/// # これは書き込みの境界（振る舞いでは見分けられない）
///
/// 近道で盤面の型を変えても、変えた直後の盤面は射影で当てたときと同じになり、食い違いは書き出しや
/// 次の取り込みまで表に出ない。そこで書ける場所を見る:
///
/// - `Graph::set_variant` を呼ぶのは射影（`iac/projection.rs`）と、上書きの宣言（`iac/sim_override.rs` の
///   `SimOverrides::set_variant`）だけ
/// - 型の欄（`service.variant`）へ直に代入するのは定義（`sim_core` の `graph.rs`）だけ
///
/// 受け手の変数名には依存しない（`.set_variant(` を全部数える）。
#[test]
fn only_the_projection_writes_the_board_variant() {
    const CALLERS: [&str; 2] = [
        "game_app/src/iac/projection.rs",
        "game_app/src/iac/sim_override.rs",
    ];
    const FIELD: [&str; 1] = ["sim_core/src/graph.rs"];
    let mut offenders = Vec::new();
    let mut seen = Vec::new();
    for (path, src) in production_sources() {
        let code = code_only(&src);
        let calls = code.contains(".set_variant(");
        let field = code.lines().any(|l| {
            l.find(".variant")
                .map(|at| l[at + ".variant".len()..].trim_start())
                .is_some_and(|rest| rest.starts_with('=') && !rest.starts_with("=="))
        });
        if calls {
            if CALLERS.iter().any(|a| path.ends_with(a)) {
                seen.push(path.clone());
            } else {
                offenders.push(format!("{path}: .set_variant("));
            }
        }
        if field && !FIELD.iter().any(|a| path.ends_with(a)) {
            offenders.push(format!("{path}: .variant ="));
        }
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "⛔ **盤面の型を射影の外で書いている**——正本を書き換え、射影（`apply_document_to_board`）で当てること: {offenders:?}"
    );
    // 対にする——書き手が見つからなければ、上の禁止は空振り
    for caller in CALLERS {
        assert!(
            seen.iter().any(|p| p.ends_with(caller)),
            "⚠️ **{caller} が型を書いていない**——番人が対象を見失っている"
        );
    }
}
/// 上書きの宣言を書くのは、上書きの入口 `sim_override::apply_change` だけ（docs/25 §2・§8・docs/71 R3-2 まとまり D2）。
///
/// 入口の外で宣言を書くと、射影を伴わない道ができる——盤面の型が古いまま残り、
/// 次の併合取り込みが `ExistingBindingDiffersFromPlan` で止まる。設定と解除を別の道にすると、
/// 上書きで出した建物を降ろす経路がそこにしか無くなり、対応表に置き去りが残る。
///
/// # これは書き込みの境界（振る舞いでは見分けられない）
///
/// 宣言を書いた直後の状態は、入口を通しても通さなくても同じに見える。そこで書ける場所を見る:
///
/// - `SimOverrides` の宣言を書く・消すのは `iac/sim_override.rs` の `apply_change` の中だけ
///   （例外: 正本からリソースを消すとき、その宣言も一緒に消す `iac/author.rs`）
/// - `apply_change` の中の `.set_variant(` は宣言の1回だけ——盤面の型は射影が当てる
///
/// `apply_change` を呼ぶのが Mutation API（`play/project/mod.rs`）だけであることは
/// `only_the_project_module_authors_the_document` が見る（同じ契約を2本で持たない）。
///
/// 押した結果（盤面の型が変わり正本は変わらない・解除で戻る・降りた後も保存できる）は
/// `tests/hud_apply.rs` が見る。
#[test]
fn only_the_override_entry_writes_the_declarations() {
    const ENTRY: &str = "game_app/src/iac/sim_override.rs";
    const CLEANUP: &str = "game_app/src/iac/author.rs";
    let mut offenders = Vec::new();
    let mut entry_seen = false;
    for (path, src) in production_sources() {
        let code = code_only(&src);
        if path.ends_with(ENTRY) {
            entry_seen = true;
            let body = function_body(&src, "apply_change")
                .expect("apply_change が無い——番人が対象を見失っている");
            for write in [".set_variant(", ".clear_variant("] {
                if code.matches(write).count() != body.matches(write).count() {
                    offenders.push(format!("{path}: 入口の外で `{write}`"));
                }
            }
            assert_eq!(
                body.matches(".set_variant(").count(),
                1,
                "⛔ **入口が盤面の型を射影を通さず当てている**（`.set_variant(` が宣言の1回でない）"
            );
            assert!(
                body.contains(".clear_variant("),
                "⚠️ **解除が入口を通っていない**（設定と解除で経路が割れる）"
            );
            continue;
        }
        if code.contains(".clear_variant(") && !path.ends_with(CLEANUP) {
            offenders.push(format!("{path}: .clear_variant("));
        }
    }
    assert!(entry_seen, "{ENTRY} が無い——番人が対象を見失っている");
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "⛔ **上書きの宣言を入口の外で書いている**——`sim_override::apply_change` を通すこと: {offenders:?}"
    );
}

/// 編集した予約が盤面へ射影されること（docs/19 §7・手順3）——射影とテストが揃っていても、
/// 編集の確定が呼ばなければ盤面は変わらない（純関数はあるが本番が呼んでいない、の形）。
#[test]
fn the_hud_projects_the_reserved_concurrency_onto_the_board() {
    // 編集の適用と射影は `play/project/mod.rs` の `apply_edits` の中
    let src = std::fs::read_to_string(crate_src().join("play/project/mod.rs"))
        .expect("play/project/mod.rs");
    // 報告ごと受け取る（射影できなかった値は画面へ出す）。呼ばなければこの文字列も無い
    assert!(
        src.contains("iac.reservations = crate::iac::projection::apply_document_to_board("),
        "射影できなかった設定の報告を捨てている（「設定したのに効かない」が消える）"
    );
    // 編集の分岐にぶら下げない——`ReservedConcurrentExecutions` は建物の絵を変えないので、
    // 「絵が変わる編集のときだけ射影する」形では永久に届かない。`for action in …` を閉じた後に
    // 射影があることを、`apply_edits` の本体だけで見る（`apply_load` にも射影が在るので、ファイル全体だと
    // 先に在る読み込みのほうを拾って順序が逆に見える）
    let fn_at = src
        .find("pub fn apply_edits(")
        .expect("編集の確定が無い——番人が対象を見失っている");
    let tail = &src[fn_at..];
    let end = tail.find("\n}\n").map(|i| i + 3).unwrap_or(tail.len());
    let src = &tail[..end];
    let loop_at = src
        .find("for action in edits {")
        .expect("確定した操作を当てる繰り返しが無い");
    let project = src
        .find("projection::apply_document_to_board(")
        .expect("射影が無い");
    assert!(
        project > loop_at,
        "射影が編集1件ごとの繰り返しの中に入っている（当て漏れの余地ができる）"
    );
    let loop_body = brace_body(&src[src[loop_at..].find('{').expect("本体が無い") + loop_at..]);
    assert!(
        !loop_body.contains("projection::apply_document_to_board("),
        "1件ごとに全ノードを射影している（同じ答えを何度も作る）"
    );
}

/// 掴んだ移動の書き込みを、新規配置と共有しない（2026-08-28 利用者指定）。
///
/// `place_properties` は新規リソースの `Properties` 全体を作るので、既存へ当てると `AssignPublicIp` や
/// 既存 SG が消える。移動は `apply_multi_subnet_move` の1本を通る。
/// 窓の描画は共有してよい（`placement::place_into_window::window`）——荷物と書き込みだけが別。
#[test]
fn the_grabbed_move_does_not_share_the_write_with_a_new_placement() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    // 道具の1本で切り出す（利用者指定）——`function_body` はコメントを落とすので、doc の語を拾わない
    let code = &src[..test_mod_at(&src)];
    let body = function_body(code, "apply_move_answer")
        .expect("掴んだ移動の答えを当てる1本が無い（消したなら番人の宛先も直すこと）");
    // 移動の入口はこれだけ
    assert!(
        body.contains("apply_multi_subnet_move("),
        "⚠️ **移動が専用の入口を通っていない**"
    );
    // 新規配置の書き込みへ流さない——兄弟プロパティが消える
    for forbidden in ["Into::Nested", "author_place(", "place_properties("] {
        assert!(
            !body.contains(forbidden),
            "⚠️ **移動が新規配置の書き込み（{forbidden}）を使っている**——\
             `AssignPublicIp` や既存 Security Group が消える"
        );
    }
    // 窓の答えは、跨いでいなくてもそのまま当てる。かつて `crossing` で `Preserve` と分け、同じ VPC では
    // 窓で選び直した SG が無視されていた。保持は `open_move_into` がいまの SG を選択済みにすることで実現する
    assert!(
        body.contains("SecurityGroupUpdate::Replace"),
        "⚠️ **窓の答えた Security Group を当てていない**"
    );
    assert!(
        !body.contains("SecurityGroupUpdate::Preserve"),
        "⚠️ **同じ VPC で `Preserve` へ倒している**——\
         **窓で選び直した Security Group が無視される**（2026-08-31 に直した形へ戻っている）"
    );
    // 取消では書かない（利用者指定）——答えの種類を見てから書く
    let writes = body.find("apply_multi_subnet_move(").expect("上で見た");
    let arm = body.find("Answer::Nested").expect("答えの腕が無い");
    assert!(
        arm < writes,
        "⚠️ **答えの種類を見る前に書いている**——取消でも正本が動く"
    );
    // 逆向きも見る——窓を1本に畳んだので、新規配置が移動の入口を通る形もあり得る
    let place = function_body(code, "apply_placement_answer")
        .expect("新規配置の答えを当てる1本が無い（消したなら番人の宛先も直すこと）");
    assert!(
        place.contains("author_place("),
        "⚠️ **新規配置が `author_place` を通っていない**"
    );
    assert!(
        !place.contains("apply_multi_subnet_move("),
        "⚠️ **新規配置が移動の入口を使っている**——\
         **既存の入れ子が前提の書き込み**なので、新しく置くものには当たらない"
    );
}

/// 同じ VPC の中なら、いま付いている SG を選択済みにする（2026-08-28 利用者指定）。
///
/// 跨ぐときは選ばない（SG は VPC に属し、持ち越すと移動先で不正）。`open` が空にした後で入れる（逆だと消える）。
#[test]
fn the_move_window_preselects_the_current_security_groups_only_inside_one_vpc() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/place_into_window.rs"))
        .expect("play/placement/place_into_window.rs");
    let body = function_body(&src[..test_mod_at(&src)], "open_move_into")
        .expect("移動の窓を開く1本が無い（消したなら番人の宛先も直すこと）");
    // 跨ぐかどうかで分ける——いつも選ぶ形に戻さない
    assert!(
        body.contains("if !p.crossing"),
        "⚠️ **跨ぐときにも既存 SG を選んでいる**——移動先の VPC では不正になる"
    );
    // 落とした枠は選択済み
    assert!(
        body.contains("picked.subnets.insert(p.dropped"),
        "⚠️ **落とした枠を選択済みにしていない**"
    );
    // 順番——空にしてから入れる
    let clear = body
        .find("picked.clear()")
        .expect("開くたびに空にしていない");
    let insert = body
        .find("picked.subnets.insert(")
        .expect("選択済みにしていない");
    assert!(
        clear < insert,
        "⚠️ **空にする前に入れている**——`open` の直後に消える"
    );
}

// ══════════════════════════════════════════════════════════════
// 4 Connect／Disconnect
// ══════════════════════════════════════════════════════════════

/// `Graph::connect` の拒否理由を全部先に検査していること。
///
/// `persistence::sandbox::restore` は自己ループ・重複・両端の不在を事前に弾くので、`connect` の失敗は
/// 到達しない（変異で確認）。理由が増えるとその辺が黙って落ちるので、増えたことをここで気付く
/// （`BadEdge::Rejected` は残してある）。
#[test]
fn the_connect_rejections_are_all_pre_checked() {
    let src = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sim_core/src/graph.rs"),
    )
    .expect("graph.rs");
    let at = src.find("pub fn connect(").expect("connect が無い");
    let body = &src[at..at + src[at..].find("\n    }").expect("関数の終わりが無い")];
    let head = &body[..body.find("return false;").expect("拒否が無い")];

    // いまの4つ: 自己ループ / from が居ない / to が居ない / 重複
    let conditions = head.matches("||").count() + 1;
    assert_eq!(
        conditions, 4,
        "connect の拒否理由が変わった（{conditions}件）——\
         sandbox_save::restore の事前検査も見直すこと:\n{head}"
    );
    for expected in ["from == to", "node(from).is_none()", "self.edges.contains"] {
        assert!(head.contains(expected), "{expected} が無い:\n{head}");
    }
}

/// 検索は索引を持たず、設計も書かない（[docs/65 §8](../../../../docs/history/65-finding-things-on-the-board.md)・2026-09-02）。
///
/// 索引を持つと、盤面を変えたのに結果が前のままになる——毎回 `CityGraph`／`IaCState`／
/// `diagnostics::collect` から導出する。`ProjectWrite` を受け取れる限り `project::` を通さず書けるので
/// （docs/59 §18.12 と同じ理屈）、読むだけの検索は束ごと受け取らない。
#[test]
fn the_search_keeps_no_index_and_writes_nothing() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/board_search.rs"))
        .expect("play/ui/board_search.rs");
    let code = code_only(&src);
    let body = &code[..test_mod_at(&code).max(1)];

    // 溜め込む型を持たない——Resource にすると盤面と別の寿命を持つ
    for kept in ["#[derive(Resource", "Resource)]", "static ", "lazy_static"] {
        assert!(
            !body.contains(kept),
            "⚠️ **検索が索引を持っている**（`{kept}`）——\
             **毎回 `CityGraph`／`IaCState`／`diagnostics::collect` から導出すること**（docs/65 §2）"
        );
    }
    // 設計を書かない
    for writes in ["ProjectWrite", "ResMut<", "project::apply", "author::"] {
        assert!(
            !body.contains(writes),
            "⚠️ **検索が設計へ手を伸ばしている**（`{writes}`）——\
             **選択とカメラだけにすること**（docs/65 §7-8）"
        );
    }
    // 対にする——実際に3つの出どころから作っている（0箇所なら上は空振り）
    for from in ["city.graph", "state.resources()", "diagnostics"] {
        assert!(
            body.contains(from),
            "⚠️ **検索が `{from}` を読んでいない**——出どころが消えている"
        );
    }
}

// ══════════════════════════════════════════════════════════════
// 5 全体走査型の書き手・到達性番人
// ══════════════════════════════════════════════════════════════

/// 設計（正本）を書く入口の一覧。①外が呼んでいない／②Command の中では呼んでいる、の2つの向きで
/// 同じ表を使う——表を2つ書くと、片方だけ足したとき空振りする（入口ごと消えても鳴らない）。
const AUTHORING_ENTRIES: [&str; 6] = [
    "author::place(",
    "author::remove(",
    "author::apply_network(",
    "edit::apply_action(",
    "projection::apply_document_to_board(",
    "sim_override::apply_change(",
];

/// 設計を書くのは `play/project/mod.rs` だけ（docs/59 §18.5）。
///
/// 不変条件は「関数1本」ではなく「モジュール1つ」——`Place` / `Remove` は結果（置けなかった理由）を
/// 返すので、戻り値の無い `ProjectCommand::apply` には乗らない。そこで外が [`AUTHORING_ENTRIES`] を
/// 呼ばないことを見る（`ResMut<CityGraph>` を受ける system 全体は `no_production_system_takes_the_raw_design_state`）。
#[test]
fn only_the_project_module_authors_the_document() {
    let files = production_sources();
    // 編集の適用・正本→盤面の射影・シムの上書き・ネットワーク操作も「設計を書く」入口（docs/59 §18.7・§18.8）
    for entry in AUTHORING_ENTRIES {
        let callers: Vec<&String> = files
            .iter()
            .filter(|(path, src)| {
                // 定義そのもの（`iac/author.rs`）と、Command の中は除く
                !path.ends_with("iac/author.rs")
                    && !path.ends_with("play/project/mod.rs")
                    && code_only(src).contains(entry)
            })
            .map(|(path, _)| path)
            .collect();
        assert!(
            callers.is_empty(),
            "⚠️ **`play/project/mod.rs` の外が正本を作っている**（`{entry}`）——\
             `project::apply_place` / `apply_remove` を通すこと（docs/59 §18.5）: {callers:?}"
        );
    }
    // 対にする——Command の中から呼んでいる（0箇所なら上は空振り）
    let project = files
        .iter()
        .find(|(path, _)| path.ends_with("play/project/mod.rs"))
        .map(|(_, src)| code_only(src))
        .expect("play/project/mod.rs が無い");
    for entry in AUTHORING_ENTRIES {
        assert!(
            project.contains(entry),
            "⚠️ **Command が正本を作っていない**（`{entry}`）——入口ごと消えている"
        );
    }
}

/// 設計全体を置き換える `ProjectCommand::Reset` を組むのは、入場（`play/mod.rs`）だけ
/// （docs/59 §7.1・§16）——別の系統が組むと、プレイの途中で設計が丸ごと消える。
///
/// 書き込みの境界の番人（docs/71 §5.3 の決定で「残す」類）。振る舞いの試験へ置き換えた
/// `the_design_is_replaced_only_through_the_reset_command` から、振る舞いでは見られない
/// 「他の場所で組まない」だけを残した（docs/71 R3-2 まとまり B）。Reset が4つを置き換えること・
/// 欄を落とすことは `play_state_reset` が見る。
#[test]
fn only_the_entry_builds_a_reset() {
    let builders: Vec<String> = production_sources()
        .into_iter()
        .filter(|(path, _)| !path.ends_with("play/project/mod.rs"))
        .filter(|(_, src)| code_only(src).contains("ProjectCommand::Reset("))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(
        builders.len(),
        1,
        "⚠️ **Reset を組む場所が入場の1つでない**（docs/59 §7.1）: {builders:?}"
    );
    assert!(
        builders[0].ends_with("play/mod.rs"),
        "⚠️ **入場が Reset を組んでいない**: {builders:?}"
    );
}

/// 段5: 本番の system は生の設計状態を直に受けない（docs/59 §18.12）。
///
/// 守るのは「設計の更新が `play/project/mod.rs` に閉じている」こと（§18.11）で、enum への統一は手段。
/// `ResMut<CityGraph>` を引数に書ける限り `project::` を通さず書けるので、束（`ProjectWrite`）でしか
/// 受け取れなくする（かつて配線入力の2系統が `ResMut<CityGraph>` を直に受けたまま残っていた）。
#[test]
fn no_production_system_takes_the_raw_design_state() {
    // `play/project/mod.rs` は束を定義する側なので対象外
    let mut offenders = Vec::new();
    for (path, src) in production_sources() {
        if path.ends_with("play/project/mod.rs") {
            continue;
        }
        let code = code_only(&src);
        for raw in [
            "ResMut<CityGraph>",
            "ResMut<MissionRes>",
            "ResMut<crate::play::design::document::IaCState>",
            "ResMut<'w, crate::play::design::document::IaCState>",
            "ResMut<SimOverrides>",
            "ResMut<crate::sim_overrides::SimOverrides>",
            "ResMut<'w, SimOverrides>",
        ] {
            if code.contains(raw) {
                offenders.push(format!("{path}: {raw}"));
            }
        }
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "⚠️ **本番の system が生の設計状態を直に受けている**——\
         `ProjectWrite` で受け、書くのは `project::` の入口に通すこと（docs/59 §18.12）: {offenders:?}"
    );
}

/// 生の設計状態を直に受けない——どう綴っても（docs/71 R3-3。上の番人に積む）。
///
/// 上の番人は字の表で見るので、`ResMut<crate::play::design::city::CityGraph>` のような完全なパス、
/// `use … CityGraph as Board` の別名、改行の入った書き方を見逃した。ここでは `ResMut<…>` の型引数を
/// 切り出し、最後の名前で判定する。束（`ProjectWrite`）を受けていない系統に足しても鳴る。
#[test]
fn no_production_system_takes_the_raw_design_state_by_any_spelling() {
    const RAW: [&str; 4] = ["CityGraph", "MissionRes", "IaCState", "SimOverrides"];
    let mut offenders = Vec::new();
    let mut seen = 0;
    for (path, src) in production_sources() {
        // 束を定義する側
        if path.ends_with("play/project/mod.rs") {
            continue;
        }
        let code = code_only(&src);
        let names: Vec<String> = RAW
            .iter()
            .flat_map(|raw| names_with_aliases(&code, raw))
            .collect();
        for (_, arg) in generic_args_after(&code, "ResMut<") {
            seen += 1;
            if names.contains(&type_name_of(&arg)) {
                offenders.push(format!("{path}: ResMut<{arg}>"));
            }
        }
    }
    // 0件で緑にしない（切り出しが壊れたら何も見ずに通る）
    assert!(
        seen >= 20,
        "`ResMut<…>` を {seen} 件しか見つけていない——切り出しが壊れている"
    );
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "本番の system が生の設計状態を直に受けている——`ProjectWrite` で受けること（docs/59 §18.12）: {offenders:?}"
    );
}

/// 段5: 設計を変える操作を、束の欄から直に呼ばない（docs/59 §18.13）。
///
/// `ProjectWrite` の欄はすべて `pub` なので、束で受けた側は `city.toggle_gate()` のように中身を直接
/// 変えられる（実際に HUD が `toggle_gate` を直に呼んでいた）。型で防ぐには欄を非公開にして
/// `&mut CityGraph` を出さない必要があり、Mutation API 全部の署名が変わる（費用は §18.13）。
/// いまは既知の書き込み操作が外に無いことを字で見るので、新しい書き込みメソッドが増えたら表に足すこと。
#[test]
fn the_design_changing_calls_stay_inside_the_project_module() {
    // 許す場所: `city.rs` は定義そのもの、`iac/author.rs` は `project::apply_place` が委譲する実装、
    // `play/project/initial.rs` は初期設計を組み立てる値の側
    const ALLOWED: [&str; 5] = [
        "play/project/mod.rs",
        "play/design/city.rs",
        "iac/author.rs",
        "play/project/initial.rs",
        // 取り込みから盤面の値（`Board`）を組み立てる純関数——生きた `CityGraph` の更新ではない
        "iac/build.rs",
    ];
    // `CityGraph` を変える操作——増えたらここに足す
    const WRITES: [&str; 6] = [
        ".toggle_gate(",
        ".place_in(",
        ".pos.insert(",
        ".pos.remove(",
        ".graph.connect(",
        ".graph.disconnect(",
    ];
    let mut offenders = Vec::new();
    for (path, src) in production_sources() {
        if ALLOWED.iter().any(|a| path.ends_with(a)) {
            continue;
        }
        let code = code_only(&src);
        for w in WRITES {
            if code.contains(w) {
                offenders.push(format!("{path}: {w}"));
            }
        }
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "⚠️ **束の欄から設計を直に変えている**——`project::apply_*` を通すこと（docs/59 §18.13）: {offenders:?}"
    );
}

/// 段5: どの Mutation API も、実際の呼び手から到達している（docs/59 §18.12）。
///
/// 上の番人は「外が直に受けない」しか見ないので、入口だけ在って誰も通らない状態を見逃す
/// （`SetTokens` で実際に踏んだ。docs/59 §18.7）。`project.rs` の外に呼び出しが1つ以上在ることを見る。
/// 使われなくなった入口は消すか、消せない理由を書く——残すと「通っているつもり」になる。
#[test]
fn every_mutation_api_is_reached_from_a_real_caller() {
    // 2入口を混ぜない（§18.11 で分けたので番人も分ける）。自動抽出（`pub fn apply_` を拾う）では
    // 混ざるので表を明示し、表へ書き忘れたら下の「総数が合う」検査が鳴る

    // Command の腕から呼ばれる内部ハンドラ——外から呼ばれなくてよい
    const COMMAND_HANDLERS: [&str; 3] = ["apply_import", "apply_recover", "apply_load"];
    // 呼び手が型付き結果を必要とする個別変更——`project.rs` の外から呼ばれる
    const MUTATION_ENTRIES: [&str; 16] = [
        "apply_place",
        // 盤面に出ないリソースを消す（docs/64 段A）
        "apply_remove_resource",
        // 欠けた既定ネットワークを戻す（docs/63 §2）
        "apply_restore_default_network",
        "apply_remove",
        "apply_move",
        "apply_edits",
        "apply_traffic",
        "apply_tokens",
        "apply_sim_override",
        "apply_connect",
        "apply_disconnect",
        "apply_network_op",
        "apply_demand_region",
        // シナリオの需要カーブ（docs/61 §5.2a）——サンドボックスの設計中だけ（走行中は届かない）
        "apply_demand",
        "apply_toggle_gate",
        // 掴んだ移動の入口——新規配置とは別
        "apply_multi_subnet_move",
    ];
    let project = code_only(&project_src());

    // 表と実物が合っていること——足して書き忘れたらここで鳴る
    let defined: Vec<String> = project
        .lines()
        .filter_map(|l| l.strip_prefix("pub fn apply_"))
        .filter_map(|l| l.split('(').next())
        .map(|n| format!("apply_{n}"))
        .collect();
    let mut listed: Vec<&str> = COMMAND_HANDLERS
        .iter()
        .chain(MUTATION_ENTRIES.iter())
        .copied()
        .collect();
    listed.sort_unstable();
    let mut found: Vec<&str> = defined.iter().map(String::as_str).collect();
    found.sort_unstable();
    assert_eq!(
        found, listed,
        "⚠️ **`project.rs` の `pub fn apply_*` と番人の表が食い違う**——\
         **足したら `COMMAND_HANDLERS` か `MUTATION_ENTRIES` へ書くこと**（docs/59 §18.11 の2入口）"
    );

    // ① Command の内部ハンドラは、対応する腕から到達している
    let mut unreached = Vec::new();
    for name in COMMAND_HANDLERS {
        let call = format!("{name}(");
        let calls = project.matches(&call).count();
        let defs = project.matches(&format!("pub fn {call}")).count();
        if calls <= defs {
            unreached.push(format!("{name}（Command の腕から呼ばれていない）"));
        }
    }
    // ② Mutation API は、実際の外部呼び手から到達している
    for name in MUTATION_ENTRIES {
        let call = format!("{name}(");
        let called = production_sources().iter().any(|(path, src)| {
            !path.ends_with("play/project/mod.rs") && code_only(src).contains(&call)
        });
        if !called {
            unreached.push(format!("{name}（外の呼び手が居ない）"));
        }
    }
    unreached.sort();
    assert!(
        unreached.is_empty(),
        "⚠️ **到達していない入口がある**——**消すか、消せない理由を書くこと**\
         （残すと「通っているつもり」になる）: {unreached:?}"
    );
}
