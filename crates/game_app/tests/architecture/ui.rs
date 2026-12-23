//! 画面の番人（docs/23 §4.2.2a）: 見せ方・入力・登録。設計状態へ触れていても、守るのが UI 表示・
//! 入力操作・カメラならここ。設計更新の境界を守る番人は `project`（2026-08-27 利用者指摘）。
//!
//! 並び: A レイアウト・パネルの組み立て・領域 → B 入力・実行順・登録 →
//! C 盤面の描画・スプライト・幾何 → D 文言・フォント・記号・色 → E 節の中身が正本・純関数から出ること

use super::helpers::{
    brace_body, code_only, crate_src, enclosing_fn, function_body, generic_args_after,
    inspector_src, names_with_aliases, production_sources, registration_of, test_mod_at,
    type_name_of, visit_rs, walk,
};

use std::path::{Path, PathBuf};

// =============================================================================
// 画面が嘘を言わない（docs/50 §4.1）——見た目の粗さではなく、画面が事実と違うことを言う形を止める
// =============================================================================

// ══════════════════════════════════════════════════════════════
// A レイアウト・パネルの組み立て・領域
// ══════════════════════════════════════════════════════════════

/// 節の ID を行数で作らない——`id_salt(lines.len())` だと行数が同じ節どうしが同じ ID になり、egui が
/// 「First/Second use of widget ID」を画面に出す。見出しが互いに違うことは `tests/iac_flow.rs` が
/// 固定しているので、ここは見出しを塩にしていることだけを見る。
#[test]
fn the_summary_sections_are_salted_by_their_heading() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/windows/import.rs"))
        .expect("play/ui/windows/import.rs");
    assert!(
        !src.contains("id_salt(lines.len())"),
        "節のIDを行数で作っている——行数が同じ節どうしが衝突する"
    );
    assert!(
        src.contains(".id_salt(&head)"),
        "節のIDを見出しで作っていない"
    );
}

/// 横に並ぶ器の中で、行を積む描画をしない。
///
/// `iac_property_row` は `ui.horizontal_wrapped` の中でプロパティ1行を描く。そこで `ui.horizontal` を
/// 繰り返すと行が縦に積まれず横へ並ぶ（`Tags` の2行目が1行目の右へ出て読めなくなった）。幅を宣言しても、
/// 器が横並びなら横へ流れる（1行に収まるかを見る `hud_layout::no_text_is_pushed_out_sideways_on_any_screen`
/// とは別の穴）。塞ぎ方は `ui.vertical` で包むこと——外がどんな器でも縦に積まれる。
#[test]
fn rows_are_stacked_vertically_even_inside_a_horizontal_parent() {
    // 行と欄は `panels/property_edit.rs`（docs/42 §2.11）——節の中の構造を見るので、ファイルを名指しする
    let hud = std::fs::read_to_string(crate_src().join("play/ui/panels/property_edit.rs"))
        .expect("play/ui/panels/property_edit.rs");
    // `horizontal_wrapped` の中で呼ばれていることを確かめてから中身を見る（外の器が変われば前提ごと変わる）
    let row = hud
        .find("fn inline_field(")
        .expect("欄を描く関数が無い——番人が対象を見失っている");
    let caller = hud
        .find("fn iac_property_row(")
        .expect("行を描く関数が無い——番人が対象を見失っている");
    let caller_body = brace_body(&hud[caller + hud[caller..].find('{').expect("本体が無い")..]);
    assert!(
        caller_body.contains("ui.horizontal_wrapped("),
        "行の器が `horizontal_wrapped` でなくなっている——この番人の前提が変わった"
    );

    // 行を繰り返す欄は、自分を縦の器で包む
    let body = brace_body(&hud[row + hud[row..].find('{').expect("本体が無い")..]);
    let at = body
        .find("Widget::TagList => {")
        .expect("`TagList` の腕が無い——番人が対象を見失っている");
    let arm = brace_body(&body[at + body[at..].find('{').expect("腕の本体が無い")..]);
    let vertical = arm
        .find("ui.vertical(")
        .expect("`TagList` が縦の器で包まれていない（2行目が横へ並ぶ・2026-08-07実機）");
    let horizontal = arm
        .find("ui.horizontal(")
        .expect("行を `ui.horizontal` で描いていない——番人が対象を見失っている");
    assert!(
        vertical < horizontal,
        "縦の器が行より後にある（包めていない）"
    );
}

/// FILE ダイアログの幅は1箇所で決める（420 では絶対パスがはみ出し、横スクロールしないと読めなかった）。
/// パスを省略表示にしない——「取り込む前に確かめる」役目と衝突する。
#[test]
fn the_file_dialog_is_wide_enough_to_read_a_path() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/windows/file.rs"))
        .expect("play/ui/windows/file.rs");
    let src = &src[..test_mod_at(&src)];
    assert!(
        src.contains("ui.set_min_width(FILE_DIALOG_WIDTH)"),
        "幅を定数から取っていない（数値が散らばる）"
    );
    // 定数の値そのものを読む（`assert!` に定数比較を直に書くと clippy が「常に真」と言う）
    let w = game_app::play::ui::windows::file::FILE_DIALOG_WIDTH;
    assert!(w >= 600.0, "絶対パスが読めない幅に戻っている: {w}");
}

/// 報せは診断と別の器（docs/24 §2）——混ぜると、やり直せば消える失敗が「いまの状態」の顔をして残る。
#[test]
fn notices_are_not_mixed_into_the_diagnostics() {
    let src = std::fs::read_to_string(crate_src().join("play/diagnostics/mod.rs"))
        .expect("play/diagnostics/mod.rs");
    let src = &src[..test_mod_at(&src)];
    // 診断を作る側が報せを混ぜていない
    assert!(
        !src.contains("Notices"),
        "診断の中で報せを作っている（一過性の失敗が状態として残る）"
    );
    // 報せ側も、いまの事実からの導出をしていない
    let notice = std::fs::read_to_string(crate_src().join("play/diagnostics/notice.rs"))
        .expect("play/diagnostics/notice.rs");
    let notice = &notice[..test_mod_at(&notice)];
    // コメントは見ない
    let code: String = notice
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains("Diagnostic"),
        "報せの中で診断を作っている（毎回導出されるものが上書きで消える）"
    );
    // 時計で消さない（読む速さを仮定しない・ゲームは一時停止できる）
    assert!(
        !code.contains("Time") && !code.contains("Duration"),
        "報せを時間で消している（読む速さを仮定している）"
    );
}

/// UI に隠れずに描ける領域（`gesture::board_area` の純関数）。
///
/// 左右のパネルは上バーの下から始まるので、「画面の上端に触れている」を条件にすると1つも削れない。
/// 端かどうかは「いま残っている領域」に対して見る。
#[test]
fn the_board_area_excludes_only_edge_docked_panels() {
    use bevy::math::Rect;
    use game_app::play::input::gesture::board_area;

    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    // 本番と同じ形——上バーが全幅、左右のパネルはその下から始まる
    let top = Rect::new(0.0, 0.0, 1000.0, 40.0);
    let left = Rect::new(0.0, 40.0, 320.0, 800.0);
    let right = Rect::new(700.0, 40.0, 1000.0, 800.0);

    let got = board_area(&[top, left, right], screen);
    assert_eq!(got.min.y, 40.0, "上バーを削っていない");
    assert_eq!(
        got.min.x, 320.0,
        "左パネルを削っていない（上端に触れていないため）"
    );
    assert_eq!(got.max.x, 700.0, "右パネルを削っていない");

    // 並び順に依らない——記録された順で結果が変わってはいけない
    assert_eq!(
        board_area(&[left, right, top], screen),
        got,
        "順序で結果が変わる"
    );
    assert_eq!(
        board_area(&[right, top, left], screen),
        got,
        "順序で結果が変わる"
    );

    // 真ん中に浮いた窓は削らない——削ると盤面に穴が空いて字が消える
    let modal = Rect::new(400.0, 300.0, 600.0, 500.0);
    assert_eq!(
        board_area(&[modal], screen),
        screen,
        "浮いた窓で盤面を削っている"
    );
    // 全画面を覆うものも削らない——削ると何も残らない
    assert_eq!(board_area(&[screen], screen), screen, "全画面で潰している");
    // 記録が空なら画面いっぱい
    assert_eq!(board_area(&[], screen), screen);
}

/// 選ぶ余地が無いものは選んでおく（2026-08-28 利用者判断）——落とした枠と、SG が1つしか無いときの
/// その SG。2つ以上あるときは選ばない（勝手に決めることになる）。`open` は開くたびに選択を空にする
/// ので、入れるのはその後。
#[test]
fn the_window_preselects_what_has_no_alternative() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let code = code_only(&src[..test_mod_at(&src)]);
    let at = code
        .find("fn open_choose_subnets(")
        .expect("窓を開く1本が無い（消したなら番人の宛先も直すこと）");
    let body = brace_body(&code[at + code[at..].find('{').expect("本体")..]);
    // 1つのときだけ——`first()` や `[0]` で先頭を取っていない
    assert!(
        body.contains("[one] => Some(one.clone())"),
        "⚠️ **SG が2つ以上でも選んでいる**——利用者が選んでいない設定を書くことになる"
    );
    // 順番——`open` の後で入れる
    let open_at = body
        .find("placement::place_into_window::open(")
        .expect("窓を開いていない");
    let sg_at = body
        .find("picked.security_groups.insert(")
        .expect("SG を選択済みにしていない");
    assert!(
        open_at < sg_at,
        "⚠️ **`open` より前に入れている**——`open` が空にするので消える"
    );
    let subnet_at = body
        .find("picked.subnets.insert(")
        .expect("落とした枠を選択済みにしていない");
    assert!(
        open_at < subnet_at,
        "⚠️ **落とした枠も `open` より前に入れている**"
    );
}

/// Subnet を選ぶ窓の持ち主は1つ、読み手も1本（2026-08-28 利用者指定）。
///
/// 配置と移動が同じ窓を使いながら荷物を2つの資源に分け、読む系統も2本あった。`window` は荷物が空だと
/// `Cancel` を返すので、荷物を持たない側が相手の窓を閉じた（名前を決めた直後に建物が消えた）。
/// 各系統に「自分の荷物か」を確かめさせるだけでは3本目の読み手で再発するので、持ち主を1つの enum
/// （`PendingSubnetWindow`）にし、読み手を1本に畳んだ。
///
/// この番人は字面しか見ない——実際に1フレーム走らせる回帰試験は `play/placement/mod.rs` の `mod tests`
/// に在る（`pub(crate)` なのでそちら）。
#[test]
fn the_subnet_window_has_exactly_one_owner_and_one_reader() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/place_into_window.rs"))
        .expect("play/placement/place_into_window.rs");
    let ui = code_only(&src[..test_mod_at(&src)]);
    // ① 持ち主は1つの enum——腕として持つ
    assert!(
        ui.contains("pub enum PendingSubnetWindow {"),
        "⚠️ **窓の持ち主が enum で無い**——2本の資源に戻すと、両方が同時に待てる"
    );
    for arm in ["Place(PendingPlacement)", "Move(MovingInto)"] {
        assert!(
            ui.contains(arm),
            "⚠️ **持ち主の腕 `{arm}` が無い**（消したなら番人の宛先も直すこと）"
        );
    }
    // 荷物を持つ資源をもう一度分けない——分けた形の名前が戻ったら鳴る
    for gone in ["struct PendingPlace(", "struct PendingMoveInto("] {
        assert!(
            !ui.contains(gone),
            "⚠️ **`{gone}` が戻っている**——持ち主が2つに割れ、窓の取り合いが再発する"
        );
    }
    // ② 窓は持ち主が居るときしか描けない——`Option` で受けない
    let at = ui.find("pub fn window(").expect("窓を描く1本が無い");
    let sig = &ui[at..at + ui[at..].find("-> Answer {").expect("window の返り値")];
    assert!(
        !sig.contains("choice: Option<Choice"),
        "⚠️ **窓が荷物を `Option` で受けている**——\
         **「空なら `Cancel`」という受け皿が、他人の窓を閉じる道になる**"
    );
    let win = function_body(&src[..test_mod_at(&src)], "window").expect("window が無い");
    assert!(
        !win.contains("return Answer::Cancel"),
        "⚠️ **窓が自分から `Cancel` を返している**——荷物の有無で答えを作らないこと"
    );
    // ③ 読み手は1本——crate 全体で、窓を読む場所を数える
    let mut readers: Vec<String> = Vec::new();
    for path in walk(&crate_src()) {
        let text = std::fs::read_to_string(&path).expect("読めない");
        let code = code_only(&text[..test_mod_at(&text)]);
        // `window(` を呼ぶ場所を数える。定義のファイルも数える——自分の中でもう一度読む形も捕まえる
        // （以前の除外は S7 の前の名前 `place_into_ui.rs` のままで何も除いていなかった・docs/71 R3-3）
        let n = code
            .matches("placement::place_into_window::window(")
            .count()
            + code.matches("= window(").count();
        for _ in 0..n {
            readers.push(path.display().to_string());
        }
    }
    assert_eq!(
        readers.len(),
        1,
        "⚠️ **Subnet の窓を読む場所が {} 箇所ある**——**1本に畳むこと**\n{readers:#?}",
        readers.len()
    );
}

/// 盤面が答えられない指定先は、描き方と同じ1本から導く（docs/62）。
///
/// 複数の Subnet を指す型（Fargate・Lambda・RDS）は VPC 直下に描く（`Subnets` は配列で、1つの枠に描くと
/// 嘘になる）。その結果、盤面のどこを見ても「どれを指定したか」が分からず、`NetworkConfiguration` は
/// 台帳で 📦 なので置いた後に確かめる道が他に無かった。そこで字で補うが、別に導かない——
/// `subnet_membership` は「枠に入れるか」を決めている当人で、表示側が独自に配列を漁ると、描き方を
/// 変えた日に「枠にも居ないし字にも出ない」建物が生まれる。
#[test]
fn the_words_that_replace_the_frame_come_from_the_same_judgement() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/network_panel.rs"))
        .expect("play/ui/network_panel.rs");
    let body = function_body(&src[..test_mod_at(&src)], "network_of").expect("network_of が無い");
    // 描き方を決めている当人を読む
    assert!(
        body.contains("subnet_membership("),
        "⚠️ **指定先を別の道で導いている**——\
         枠に入れるかを決めているのは `subnet_membership` である"
    );
    // 枠が答えている腕では出さない（重複は食い違いの余地）。腕は全部見る
    for arm in [
        "SubnetMembership::Multi",
        "SubnetMembership::Single",
        "SubnetMembership::None",
    ] {
        assert!(
            body.contains(arm),
            "⚠️ **腕 `{arm}` を見ていない**——既定へ倒すと、増えた腕が黙って通る"
        );
    }
    // 操作の主語と混ぜない——1つに絞れないものを代表に選ばない
    let ui = code_only(&src[..test_mod_at(&src)]);
    assert!(
        ui.contains("pub across_subnets:") && ui.contains("pub subnet:"),
        "⚠️ **指定先と操作の主語を1つの欄にまとめている**——\
         **選ばなかったほうへ黙って操作が当たる**"
    );
    // 画面が本当に出していること——欄だけ在って誰も読まない形にしない
    let panel = std::fs::read_to_string(crate_src().join("play/ui/panels/inspector/network.rs"))
        .expect("play/ui/panels/inspector/network.rs");
    let panel = code_only(&panel[..test_mod_at(&panel)]);
    assert!(
        panel.contains("across_subnets"),
        "⚠️ **読む側が居ない**——指定先を導いても画面に出ていない"
    );
    // 畳まない——畳まれたほうを確かめる道がまた無くなる
    assert!(
        !panel.contains("across_subnets.iter().take("),
        "⚠️ **一部しか出していない**——畳まれたほうは、どこからも読めない"
    );
}

// ══════════════════════════════════════════════════════════════
// B 入力・実行順・登録
// ══════════════════════════════════════════════════════════════

/// 取り込みは egui のパスが終わった後に走ること。
///
/// `EguiPrimaryContextPass` は `PostUpdate` の `EguiPostUpdateSet::EndPass` で走る。`run_import` を
/// `Update` に置くと常に前フレームの受け皿を読むので、ソース上の順序が実行では保証にならない。
/// 登録位置を固定する。
#[test]
fn the_import_runs_after_the_egui_pass() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let at = src
        .find("ui::windows::import::run_import")
        .expect("取り込みが登録されていない");
    // 直前の `add_systems(` がどのスケジュールか
    let head = &src[..at];
    let call = head.rfind("add_systems(").expect("add_systems が無い");
    let schedule = &src[call..at];
    assert!(
        schedule.contains("PostUpdate"),
        "run_import が PostUpdate 以外に登録されている——前フレームの受け皿を読む"
    );
    let tail = &src[at..];
    let end = tail.find(",\n            )").unwrap_or(tail.len());
    assert!(
        tail[..end].contains("EguiPostUpdateSet::EndPass"),
        "egui のパス完了後という順序が書かれていない"
    );
}

/// 入場時にカメラを中心へ戻すシステムが登録されていること——定義だけで `OnEnter` へ足し忘れると、
/// 前のプレイで端まで送ったカメラを持ち越し、新しい盤面が画面外から始まる。
#[test]
fn the_camera_is_recentered_when_entering_the_game() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let at = src
        .find("camera_pan::recenter_on_enter")
        .expect("recenter_on_enter が登録されていない——定義しただけでは動かない");
    let head = &src[..at];
    let call = head.rfind("add_systems(").expect("add_systems が無い");
    assert!(
        src[call..at].contains("OnEnter(GameState::InGame)"),
        "入場時ではないところに登録されている"
    );
    // 盤面を作った後に戻す（盤面を作るのは `enter_sandbox` の Reset）。`board_rect` はグリッドから出すので
    // 順序はいまは効かないが、盤面の広さが変わると効く
    let setup = head.rfind("enter_sandbox").expect("enter_sandbox が無い");
    assert!(setup < at, "盤面を作る前にカメラを戻している");
}

/// 掴んでいる印をパンより先に更新すること——同じ `Update` でもソース順は保証ではなく、ファイルを掴んだ
/// フレームに古い `FileHovering=false` を読んで盤面のジェスチャを始めうる。
#[test]
fn the_file_hover_is_tracked_before_panning() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let at = src
        .find("ui::windows::import::track_file_hover")
        .expect("track_file_hover が登録されていない");
    let tail = &src[at..];
    let end = tail.find('\n').unwrap_or(tail.len());
    assert!(
        tail[..end].contains(".before(input::camera_pan::pan_input)"),
        "パンより先という順序が書かれていない: {}",
        &tail[..end]
    );
}

/// 書き出しも egui のパス完了後に走ること——押した要求は egui のパス（`PostUpdate` の `EndPass`）で
/// 立つので、`Update` に置くと同じフレームの要求を拾えない。
#[test]
fn the_export_runs_after_the_egui_pass() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let at = src
        .find("ui::windows::export::run_export")
        .expect("run_export が登録されていない");
    let head = &src[..at];
    let call = head.rfind("add_systems(").expect("add_systems が無い");
    assert!(
        src[call..at].contains("PostUpdate"),
        "run_export が PostUpdate 以外に登録されている"
    );
    let tail = &src[at..];
    let end = tail.find(",\n            )").unwrap_or(tail.len());
    assert!(
        tail[..end].contains("EguiPostUpdateSet::EndPass"),
        "egui のパス完了後という順序が書かれていない"
    );
}

/// 読み直しがボタンから通っていること——`recover` に純関数と試験が揃っていても、押せなければ直せない。
#[test]
fn the_recovery_is_reachable_from_the_export_panel() {
    let panel = std::fs::read_to_string(crate_src().join("play/ui/windows/export.rs"))
        .expect("play/ui/windows/export.rs");
    assert!(
        panel.contains("input.recover_requested = true;"),
        "読み直しのボタンが無い——止まったまま直せない"
    );
    let play = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    assert!(
        play.contains("ui::windows::import::run_recover"),
        "読み直しが登録されていない"
    );
    // 取り込みと同じスケジュール（egui のパス完了後）
    let at = play
        .find("ui::windows::import::run_recover")
        .expect("run_recover が無い");
    let head = &play[..at];
    let call = head.rfind("add_systems(").expect("add_systems が無い");
    assert!(
        play[call..at].contains("PostUpdate"),
        "run_recover が PostUpdate 以外に登録されている"
    );
}

/// 置いた最初のフレームから射影が効いていること（docs/28 §1.8）。
///
/// `board_view::settle` は入力より前に走る必要がある（`is_overview` が入力を止めるので、後ろへ回すと
/// 概要でも置けるフレームができる）。だが射影まで `settle` で済ませると、置いたフレームには新しいノードを
/// 知らず、1フレームだけ元のマスに出てから帯へ飛ぶ。そこで当てる時機だけを分けた（`board_view::project`）。
/// 規則は純関数1本のまま（`shown_nodes` / `global_strip`）——2本に割ると、置いた直後とそれ以外で絵が違う。
#[test]
fn the_projection_is_applied_after_placing_and_before_drawing() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let registered = registration_of(&src, "rendering::board_view::project");
    // 置く道は設計フェーズの1本だけ（走行中は選ぶだけ）。走行中も置けるように戻すなら、
    // ここにも `.after(...)` を足すこと
    let (after, why) = (
        "placement::place_or_remove",
        "置いた直後の1フレームが元のマスに出る",
    );
    assert!(
        registered.contains(&format!(".after({after})")),
        "`project` が {after} より前に走る（{why}）"
    );
    for before in [
        "rendering::buildings::refresh_node_appearance",
        "rendering::buildings::sync_node_sprites",
        "rendering::buildings::sync_gate_sprites",
    ] {
        assert!(
            registered.contains(&format!(".before({before})")),
            "`project` が {before} より後に走る（射影する前に描いてしまう）"
        );
    }

    // 規則は1本のまま——`project` は純関数を呼ぶだけ（判断を書くと `settle` 側と食い違う）
    let bv = std::fs::read_to_string(crate_src().join("play/rendering/board_view.rs"))
        .expect("play/rendering/board_view.rs");
    let at = bv.find("pub fn project(").expect("`project` が無い");
    let open = at + bv[at..].find('{').expect("本体が無い");
    let body = brace_body(&bv[open..]);
    for f in ["shown_nodes(", "global_strip("] {
        assert!(
            body.contains(f),
            "`project` が {f} を通っていない（規則が二重になる）"
        );
    }
}

/// 同じクリックを2つの操作が食べない（docs/42 §3.1）。
///
/// 優先順位は「順序」と「消費の1状態」の組で守る——配線を先に見る（`link_input` → 配置・パン。先に
/// 見た側が消費を立てる）ことと、`LinkDrag::blocks_pointer()` の1つ（後続はそれを問い合わせて手を
/// 出さない）。どちらか欠けると、同じ左ボタンを共有しているので、ハンドルを掴んだつもりで建物を掴む。
#[test]
fn the_wiring_sees_the_click_first_and_the_others_ask_before_acting() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    // 配線が先——`before` で明示していること（ファイル順に頼らない）
    let wiring = registration_of(&src, "input::wiring::link_input");
    for later in [
        "placement::drag_and_select",
        "placement::place_or_remove",
        "placement::select_during_run",
    ] {
        assert!(
            wiring.contains(&format!("before({later})")),
            "⚠️ **配線が `{later}` より先だと宣言されていない**\n{wiring}"
        );
    }
    // パンも配線の後
    let pan = registration_of(&src, "input::camera_pan::pan_input");
    assert!(
        pan.contains("after(input::wiring::link_input)"),
        "⚠️ **パンが配線より先に動きうる**\n{pan}"
    );

    // 後続は必ず問い合わせてから動く（消費を無視すると同じクリックを2度食べる）。ファイル単位では
    // 見ない——関数の本体ごとに、盤面を触る前に問い合わせているかまで見る
    for (rel, func, act, what) in [
        (
            "play/placement/mod.rs",
            "pub fn drag_and_select(",
            "drag.0 = Some(",
            "掴む",
        ),
        (
            "play/placement/mod.rs",
            "pub fn place_or_remove(",
            "selected_node.0 = Some(",
            "置く・撤去する",
        ),
        (
            "play/placement/mod.rs",
            "pub fn select_during_run(",
            "selected_node.0 = Some(",
            "実行中に選ぶ",
        ),
        (
            "play/input/camera_pan.rs",
            "pub fn pan_input(",
            "apply_pan_with_ui(",
            "カメラを動かす",
        ),
    ] {
        let src = std::fs::read_to_string(crate_src().join(rel)).expect(rel);
        let at = src
            .find(func)
            .unwrap_or_else(|| panic!("{func} が無い——番人が対象を見失っている"));
        let open = at + src[at..].find('{').expect("本体が無い");
        let body = code_only(brace_body(&src[open..]));
        let ask = body.find("blocks_pointer()").unwrap_or_else(|| {
            panic!("⚠️ **{func} が消費を問い合わせていない**——配線が食べたクリックにも手を出す")
        });
        let acts = body
            .find(act)
            .unwrap_or_else(|| panic!("`{act}` が無い——番人が {what} の実行点を見失っている"));
        assert!(
            ask < acts,
            "⚠️ **{func} が{what}前に消費を確かめていない**——\
             同じクリックを配線と2度食べる"
        );
    }
}

/// 概要では盤面を触る入力が1つも効かないこと（docs/28 §1.3）。
///
/// 概要はリージョンを小さく描くので、建物1つの当たり判定が数ピクセルになり、配置・配線を許すと
/// 「押したつもりが隣」が常態になる。ボタンを隠すだけでは足りない——盤面操作はキーとドラッグからも
/// 入る（`1`〜`3` で選び、ドラッグで動かし、`Delete` で辺を切る）。塞ぎ方は
/// `run_if(not(board_view::is_overview))` を入力システム全部に付けること。付け忘れは黙って通るので、
/// ここで名前の一覧として固定する（入力を足したら表にも足す）。
///
/// | 入れる | 入れない |
/// |---|---|
/// | 盤面を変えるもの（配置・撤去・配線・選択・実行操作） | 描画（`sync_node_sprites` 等）——概要でも絵は要る |
/// | | 掃除（`prune_selected_edge` 等）——入力ではなく、止めると壊れた状態が残る |
/// | | シムの進行（`tick_sim`）——全リージョンを通して1本（docs/28 §1.4） |
/// | | カメラのパン——見るための操作で、盤面を変えない |
#[test]
fn nothing_that_touches_the_board_runs_in_the_overview() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    const GATE: &str = "not(rendering::board_view::is_overview)";

    // 盤面を変える入力。1つでも条件が抜けたら落ちる
    for system in [
        "placement::select_kind",
        "placement::update_ghost",
        "placement::drag_and_select",
        "placement::place_or_remove",
        "placement::select_during_run",
        "input::wiring::link_input",
        "input::wiring::cut_selected_edge",
        "phase_keys",
    ] {
        let registered = registration_of(&src, system);
        assert!(
            registered.contains(GATE),
            "{system} が概要でも走る（{GATE} が付いていない）\
             ——概要は見ることと入ることだけ（docs/28 §1.3）"
        );
    }

    // 描画・掃除・シムには付けない——付けると概要で絵が止まり、掃除が走らず壊れた状態が残り、
    // シムが片方の層でだけ進む
    for system in [
        "rendering::buildings::sync_node_sprites",
        "input::wiring::prune_selected_edge",
        "simulation::run::tick_sim",
    ] {
        let registered = registration_of(&src, system);
        assert!(
            !registered.contains(GATE),
            "{system} を概要で止めている——描画・掃除・シムは層に依らず走る（docs/28 §1.4）"
        );
    }
}

/// 開いたままの編集を持ち越さないこと。
#[test]
fn the_open_edit_is_dropped_on_entering() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    assert!(
        src.contains("*edit_target = project::edit::EditTarget::default();"),
        "開いたままの編集が次のプレイへ持ち越される"
    );
}

/// 入力欄にフォーカスがある間はキーボードのショートカットを取らない。
///
/// 欄が常時開くインライン編集（docs/18 §5.8）で、欄に空白を打つと `Command::Start` が走り、
/// `in_design` が偽になって欄が全部消えた（値に空白を含むプロパティが編集できない）。
/// ポインタ系は `not(egui_wants_any_pointer_input)` で絞ってあり、キーボードだけ抜けていた。
#[test]
fn keyboard_shortcuts_yield_to_the_focused_field() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    // 登録1件を括弧の対応で切り出す（`registration_of`）——1行だけ見ると、`run_if` が折り返した瞬間に読めない
    let registered = registration_of(&src, "phase_keys");
    assert!(
        registered.contains("not(egui_wants_any_keyboard_input)"),
        "phase_keys が入力欄より先にキーを取る（欄に空白を打つと実行が始まる）: {registered}"
    );
}

/// 配置の入り先は `DropTarget` の1本だけ（docs/36 §5.0）。
///
/// かつての左パネルの SUBNET 欄（`SubnetChoice`）を配置がフォールバックとして読むと、「盤面では Public を
/// 押したのに Private へ入る」が起きる——盤面の操作と画面の残り状態が食い違う、見つけにくい嘘。
#[test]
fn placing_reads_only_the_drop_target() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let src = &src[..test_mod_at(&src)];
    // `selected_subnet` を呼ばない（左パネルの選択を解決していた関数）
    assert!(
        !src.contains("selected_subnet("),
        "配置が左パネルの選択（SubnetChoice）を読んでいる——\
         盤面で選んだ枠と違う Subnet へ入る"
    );
    // 入り先は `drop_target` から（`decide_into` の1本）
    let at = src.find("fn decide_into").expect("入り先を決める1本が無い");
    let body = &src[at..src[at..].find("\n}\n").map_or(src.len(), |e| at + e)];
    assert!(
        body.contains("drop_target"),
        "入り先を drop_target から決めていない"
    );
    // 書けない種類には訊かない（S3・ALB・Lambda）。判断は `band_ask`（docs/52 §3.2）——「単一の Subnet を
    // 選べるか」しか答えない `subnet_picker` では、RDS のように複数を選んで別リソース経由で置く種類を落とす。
    // どの種類が何を訊かれるかは `tests/drop_target.rs` が固定する
    assert!(
        body.contains("band_ask("),
        "入り先を持てない種類にも帯の窓を出している（訊いても書けない）"
    );
}

/// 落とし先は「動かす前」に決める（docs/28 §4.2.2）。
///
/// `city.pos` を書き換えてから決め直すと、掴んだ建物の枠が一緒に動いて「自分の Subnet の中に居る」ことに
/// なり、確認が出ない（Public → Private のドラッグで枠が動くだけになった）。拒否・幾何・確認の3つの判定は
/// 同じ答えを読む。
#[test]
fn the_drop_target_is_decided_before_the_board_moves() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let src = &src[..test_mod_at(&src)];
    let at = src
        .find("if buttons.just_released(MouseButton::Left)")
        .expect("離したときの処理が無い");
    // その関数の中だけを見る——範囲が広すぎると、別のシステムが `subnet_at` を呼んだだけで落ちる
    // （`watch_refused_cell` は動かす前の盤面を見る予告で、この危険とは別物）
    let body = &src[at..];
    let end = body.find("\npub fn ").unwrap_or(body.len());
    let body = &body[..end];

    let decide_at = body.find("subnet_at(").expect("落とし先を決めていない");
    // 盤面を動かすのは `project::apply_move`（操作層は `pos` を直に書かない）
    let move_at = body
        .find("project::apply_move(")
        .expect("盤面を動かしていない");
    assert!(
        decide_at < move_at,
        "落とし先を、盤面を動かした後に決めている（掴んだ建物の枠が付いてくる）"
    );
    // 決めるのは1回だけ——2回引くと、片方が動かした後を見る
    assert_eq!(
        body.matches("subnet_at(").count(),
        1,
        "落とし先を2箇所で決めている（片方が動かした後の盤面を見る）"
    );
}

/// 警報から寄せるカメラは、映している位置を読む（docs/50 §4.1 D-10）。
///
/// 描画・矩形判定・マス判定は同じ（射影後の）位置を読む契約なのに、警報のカメラだけ `city.pos` を
/// 直読みし、`GLOBAL` 帯へ射影した Global サービスのとき元のマスへ寄った。`is_shown` も見る——
/// 別リージョンの建物は盤面に在るが描かれていないので、押させると何も無いマスへ寄る。
#[test]
fn the_alert_panel_moves_the_camera_to_the_cell_it_is_showing() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/alert.rs"))
        .expect("play/ui/panels/alert.rs");
    let code = &src[..test_mod_at(&src)];
    assert!(
        !code.contains("city.pos"),
        "警報が `city.pos` を直読みしている（射影前の座標へ寄る）"
    );
    assert!(
        // 引数の字面までは見ない（`&city` が `city` になっただけで鳴った）。直読みは上の `city.pos` が捕まえる
        code.contains("proj.display_pos("),
        "警報が `display_pos` を通っていない"
    );
    assert!(
        code.contains("proj.is_shown("),
        "映していない建物を押させている（何も無いマスへ寄る）"
    );
}

/// フェーズを書くのは `apply_command` の中だけ（docs/50 §4.4 C-1・docs/71 R3-2 まとまり G）。
///
/// 実行操作の入口は3本（キー・上部バー・`RESULT` の「設計へ戻る」）ある。かつて `RESULT` だけ
/// `next.set(Phase::Design)` を直に呼んでいた——`BackToDesign` に処理が増えたときだけ黙って抜ける道。
///
/// 書き込みの境界なので字面で見る（R3-1 で「残す」と決めた類）。全ファイルを走査するので、
/// ファイルを移しても空振りしない。型を完全なパスで書いても拾う（`crate::play::Phase::Run`）。
/// キーが同じ経路を通ることは `play::phase_keys_tests` が本物の `phase_keys` を回して見る。
#[test]
fn only_apply_command_sets_the_phase() {
    let mut writers = Vec::new();
    for (path, src) in production_sources() {
        let mut code = code_only(&src);
        if path.ends_with("play/mod.rs") {
            let body = function_body(&src, "apply_command")
                .expect("apply_command が無い——番人が対象を見失っている");
            assert!(code.contains(&body));
            code = code.replace(&body, "");
        }
        let mut from = 0;
        while let Some(rel) = code[from..].find("Phase::") {
            let at = from + rel;
            from = at + "Phase::".len();
            // `Phase::` の前の経路（`crate::play::` など）と空白を飛ばし、その前が書き込みの呼び出しか
            let head =
                code[..at].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == ':');
            let head = head.trim_end();
            if [".set(", ".set_if_neq(", "Pending("]
                .iter()
                .any(|w| head.ends_with(w))
            {
                let line = code[..at].lines().last().unwrap_or("").trim().to_string();
                writers.push(format!("{path}: {line}"));
            }
        }
    }
    assert!(
        writers.is_empty(),
        "⚠️ **`apply_command` の外でフェーズを書いている**（`Command` を通らない道ができる）: {writers:?}"
    );
}

/// フェーズの書き手（`NextState<Phase>`）を受けてよいのは3つだけ（docs/71 R3-3。上の番人に積む）。
///
/// 上の番人は `.set(Phase::…)` の字を探すので、値を変数に入れてから `next.set(x)` と書く形と、
/// `use … Phase as P` の別名を見逃す。書き手を受け取れる場所を `phase_keys`・`apply_command`・
/// `ui::hud::ui` に限り、受けた2系統はそれを `apply_command` へ渡すだけ（自分で書かない）ことを見る。
#[test]
fn only_the_command_entries_take_the_phase_writer() {
    const ALLOWED: [(&str, &str); 3] = [
        ("play/mod.rs", "phase_keys"),
        ("play/mod.rs", "apply_command"),
        ("play/ui/hud.rs", "ui"),
    ];
    let mut takers: Vec<(String, String, String)> = Vec::new();
    for (path, src) in production_sources() {
        let code = code_only(&src);
        let phase = names_with_aliases(&code, "Phase");
        for (at, arg) in generic_args_after(&code, "NextState<") {
            if !phase.contains(&type_name_of(&arg)) {
                continue;
            }
            let f = enclosing_fn(&code, at).unwrap_or_default();
            // 受けている引数の名前（`mut next: ResMut<NextState<Phase>>` の `next`）
            let line_start = code[..at].rfind(['(', ',', '\n']).map_or(0, |i| i + 1);
            let param: String = code[line_start..at]
                .trim_start()
                .trim_start_matches("mut ")
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            takers.push((path.clone(), f, param));
        }
    }
    for (file, f) in ALLOWED {
        assert!(
            takers.iter().any(|(p, n, _)| p.ends_with(file) && n == f),
            "{file} の `{f}` が書き手を受けていない——番人が対象を見失っている: {takers:?}"
        );
    }
    let extra: Vec<_> = takers
        .iter()
        .filter(|(p, n, _)| !ALLOWED.iter().any(|(file, f)| p.ends_with(file) && n == f))
        .collect();
    assert!(
        extra.is_empty(),
        "フェーズの書き手を受ける場所が増えた——`Command` を作って `apply_command` へ渡すこと: {extra:?}"
    );
    // 受けた2系統は渡すだけ
    for (file, f) in [("play/mod.rs", "phase_keys"), ("play/ui/hud.rs", "ui")] {
        let (_, _, param) = takers
            .iter()
            .find(|(p, n, _)| p.ends_with(file) && n == f)
            .expect("上で確かめた");
        assert!(!param.is_empty(), "{f} の引数名を取れない: {takers:?}");
        let src = std::fs::read_to_string(crate_src().join(file)).expect("読めない");
        let body: String = function_body(&src[..test_mod_at(&src)], f)
            .expect("本体が無い")
            .split_whitespace()
            .collect();
        for w in [".set(", ".set_if_neq(", ".reset("] {
            assert!(
                !body.contains(&format!("{param}{w}")),
                "{file} の `{f}` が `{param}{w}…)` でフェーズを直に書いている——`apply_command` へ渡すこと"
            );
        }
        assert!(
            !body.contains(&format!("*{param}=")),
            "{file} の `{f}` が書き手を丸ごと差し替えている"
        );
    }
}

/// キーを読む系統は、欄に字を打っている間は走らない——表に無い系統も（docs/71 R3-3。下の番人に積む）。
///
/// 下の番人は名前の表を見るので、表に無い新しいキー読みに気付けない。本番の全ファイルで
/// `Res<ButtonInput<KeyCode>>` を受ける関数を探し、その登録に `not(egui_wants_any_keyboard_input)` があることを見る。
#[test]
fn every_key_reading_system_is_registered_behind_the_text_field() {
    let sources = production_sources();
    let mut readers: Vec<String> = Vec::new();
    for (_, src) in &sources {
        let code = code_only(src);
        for (at, arg) in generic_args_after(&code, "Res<") {
            if type_name_of(&arg) == "ButtonInput" && arg.contains("KeyCode") {
                readers.extend(enclosing_fn(&code, at));
            }
        }
    }
    // 0件で緑にしない
    assert!(
        readers.len() >= 4,
        "キーを読む系統を {} 件しか見つけていない: {readers:?}",
        readers.len()
    );
    let all: Vec<String> = sources.iter().map(|(_, s)| code_only(s)).collect();
    let mut open = Vec::new();
    for name in &readers {
        // 登録の行: 行頭が空白と `mod::` の経路だけで、その後に名前が来る
        let reg = all.iter().find_map(|code| {
            code.match_indices(name.as_str()).find_map(|(at, _)| {
                let line_start = code[..at].rfind('\n').map_or(0, |i| i + 1);
                let lead = code[line_start..at].trim_start();
                let after = code[at + name.len()..].chars().next();
                let is_registration = (lead.is_empty() || lead.ends_with("::"))
                    && lead
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == ':')
                    && after.is_some_and(|c| c == '.' || c == ',' || c.is_whitespace());
                is_registration.then(|| registration_from(&code[at - lead.len()..]))
            })
        });
        match reg {
            Some(r) if r.contains("not(egui_wants_any_keyboard_input)") => {}
            Some(r) => open.push(format!(
                "{name}: {}",
                r.split_whitespace().collect::<Vec<_>>().join(" ")
            )),
            None => open.push(format!("{name}: 登録が見つからない")),
        }
    }
    assert!(
        open.is_empty(),
        "キーを読む系統が欄の入力を横取りする——登録に `not(egui_wants_any_keyboard_input)` を付けること: {open:?}"
    );
}

/// 登録1件（先頭から、括弧の外の最初の `,` まで）。複数行の `run_if(...)` を取りこぼさない。
fn registration_from(tail: &str) -> String {
    let mut depth = 0i32;
    for (i, c) in tail.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return tail[..i].to_string();
                }
                depth -= 1;
            }
            ',' if depth == 0 => return tail[..i].to_string(),
            _ => {}
        }
    }
    tail.to_string()
}

/// 名前を訊く窓が、置く前に必ず出る（2026-08-19 実機要望）。
///
/// パレットに欄を出す形は、置くときに何も起きないので気付きようがなかった（実機で「非常に分かりづらい」）。
/// 置いた瞬間に訊く形にした（既定名が入っているので OK を押すだけ）。クリック側は窓を開くだけ。
#[test]
fn placing_always_asks_for_the_name_first() {
    let whole = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    // 本番の道だけを見る——ほかの番人と同じ `test_mod_at` で切る（`mod tests {` の字に頼らない・docs/71 R3-3）
    let code = code_only(&whole[..test_mod_at(&whole)]);
    let src = code.as_str();

    // クリック経路は窓を開くだけ——そこで正本を作らない
    assert!(
        src.contains("placement::name_window::open("),
        "⚠️ **クリックしても名前の窓が開かない**——\
         パレットの欄に戻すなら、実機で分かりづらかった理由を先に読むこと"
    );
    // 正本を作る道は必ず名前の窓を先に通る。走行中は置けないので、窓が開くのは設計フェーズの1本。
    // `decide_into` の数では見ない（同じ関数を通る別の道で、本物の抜けが埋もれる）。
    // 走行中も置けるように戻すなら、そちらにも窓を通すこと
    let opens = src.matches("placement::name_window::open(").count();
    assert_eq!(
        opens, 1,
        "⚠️ **名前を訊く道が {opens} 本**——**設計フェーズの1本**のはず"
    );
    // 決めた名前を使う場所は2つ（窓の答えを受けて置く所と、Subnet の窓を越える所）
    assert_eq!(
        src.matches("        &name,\n").count(),
        2,
        "⚠️ **決めた名前を使う場所の数が変わった**（窓の答え → 置く／Subnet の窓を越える）"
    );
    // 名前は窓から来る（パレットからは来ない）
    assert!(
        !src.contains("palette_ui"),
        "⚠️ **配置がパレットの状態を読んでいる**——名前は窓が持つ"
    );
    // Subnet の窓へ持ち回す（そこで訊き直さない）
    assert!(
        src.contains("name,") && src.contains("p.name.clone()"),
        "⚠️ **決めた名前が Subnet の窓を越えていない**——\
         VPC の中へ置いたときだけ名前が無視される"
    );
}

/// キーを読むシステムは、全部同じ門を通る。
///
/// 入口の欄に `100` と打つと `1` が `Digit1` として拾われ ALB が選ばれた（`phase_keys` で塞いだ穴を
/// `select_kind` だけ取りこぼしていた）。1つずつ塞ぐと次にキーを読むシステムを足した人がまた踏むので、表で見る。
#[test]
fn every_system_that_reads_keys_yields_to_the_text_field() {
    let src = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    // キーを読むシステム——足したらここへ書く（書かないと下で落ちる）
    for system in ["phase_keys", "placement::select_kind"] {
        let registered = registration_of(&src, system);
        assert!(
            registered.contains("not(egui_wants_any_keyboard_input)"),
            "⚠️ **{system} が欄の入力を横取りする**——\
             欄に打った字がキーとして走る（`100` の `1` で ALB が選ばれた）"
        );
    }
    // 上の2つが登録に在ることを数える（`ButtonInput<KeyCode>` を走査してはいないので、
    // 表に無い新しいキー読みには気付けない）
    let readers: Vec<&str> = ["phase_keys", "select_kind"]
        .into_iter()
        .filter(|n| src.contains(n))
        .collect();
    assert_eq!(
        readers.len(),
        2,
        "⚠️ **キーを読むシステムの数が変わった**——上の表も直すこと"
    );
}

// ══════════════════════════════════════════════════════════════
// C 盤面の描画・スプライト・幾何
// ══════════════════════════════════════════════════════════════

/// 光る枠と、実際に入る囲いが同じ答えを読む（docs/28 §4.2.2）——別々に決めると、光った枠と違う所へ入る。
#[test]
fn the_highlighted_rect_is_the_one_you_drop_into() {
    // 試験モジュールより前だけを見る——試験側にも同じ呼び出しが並ぶので、全体を見ると本番が
    // 使っていなくても通る（この番人自身が最初は空振りした）
    let view = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    let view = &view[..test_mod_at(&view)];
    let place = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    assert!(
        view.contains("subnet_at(&shown,"),
        "枠を光らせる側が落とし先の判定を通っていない"
    );
    assert!(
        place.contains("rendering::enclosures::subnet_at("),
        "落とす側が別の判定を使っている"
    );
}

/// 幾何の判定は1本（docs/32 §3・段3）。
///
/// かつてドラッグの可否（`overlaps_count`）と空の囲いの席決め（`misreadings`）が別々の規則を持ち、
/// 同じ盤面に別の答えを出していた。矩形どうしの重なりを見る関数を増やさない——見る範囲が場面で
/// 変わるのは構わない（`Reading`）が、数え方は1箇所に置く。
#[test]
fn the_geometry_rule_is_written_in_one_place() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    // 試験モジュールより前だけを見る（試験側にも同じ呼び出しが並ぶ）
    let src = &src[..test_mod_at(&src)];

    // 関数ごとに切って、矩形の重なりを見ているものを集める。個数で数えない
    // （1つ消しても閾値を超えたまま空振りする）
    let mut uses_overlaps: Vec<String> = Vec::new();
    for chunk in src.split("\nfn ").skip(1) {
        let name = chunk
            .split(['(', '<'])
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        let body = chunk.split("\n}\n").next().unwrap_or(chunk);
        if body.contains("overlaps(") {
            uses_overlaps.push(name);
        }
    }
    uses_overlaps.sort();
    assert_eq!(
        uses_overlaps,
        vec!["clashing_pairs".to_string(), "overlaps".to_string()],
        "矩形の重なりを見る関数が増えている（幾何の判定は `clashing_pairs` の1本に置くこと）"
    );

    // ドラッグの可否も席決めも、同じ `misreadings` を通る
    for (fun, what) in [
        ("pub fn worsening_clash(", "ドラッグの可否"),
        ("fn empty_seats(", "空の囲いの席決め"),
    ] {
        let at = src
            .find(fun)
            .unwrap_or_else(|| panic!("{fun} が無い（名前が変わった？）"));
        let body = &src[at..at + src[at..].find("\n}\n").unwrap_or(src.len() - at)];
        assert!(
            body.contains("misreadings("),
            "{what}が `misreadings` を通っていない（別の規則が生えている）"
        );
    }
}

/// ラベルの置き場所を描画側で計算しない（docs/28 §4.6）——画面座標の重なり判定を2箇所に書くと、片方だけ
/// 直したとき番人は通るのに画面では重なる。置き場所は `rendering::enclosure_labels::place` の1本。
#[test]
fn the_label_positions_come_from_one_place() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    let src = &src[..test_mod_at(&src)];
    assert!(
        src.contains("enclosure_labels::place("),
        "描画がラベル配置の1本を通っていない"
    );
    // 幅は実測を渡す——見積りで描くと字によってずれる
    assert!(
        src.contains("layout_no_wrap("),
        "字幅を実測していない（見積りで描いている）"
    );
    // 昔の「左上の角へ出す」書き方が残っていない
    assert!(
        !src.contains("corners(p.rect)[0]"),
        "矩形の左上へ直に出す書き方が残っている（縁で必ず重なる）"
    );
}

/// VPC は破線・Subnet は実線（docs/28 §4.7）。`Gizmos` は太さを直に指定できないので、線種とラベル位置で
/// 区別する。色だけに頼らない（色覚の差で区別できなくなる）。
#[test]
fn a_vpc_is_dashed_and_a_subnet_is_solid() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    let src = &src[..test_mod_at(&src)];
    let draw = src
        .find("pub fn draw_enclosures(")
        .expect("draw_enclosures が無い");
    let end = src[draw..]
        .find("\n}\n")
        .map(|i| draw + i)
        .unwrap_or(src.len());
    let body = &src[draw..end];

    assert!(
        body.contains("EnclosureKind::Vpc => dashed_segments("),
        "VPC を破線で描いていない"
    );
    assert!(
        body.contains("EnclosureKind::Subnet =>") && body.contains("line_sprite("),
        "Subnet を実線で描いていない"
    );
    // 二重線にしない——落とし先の強調と紛らわしい
    assert!(
        !body.contains("grown(-1)"),
        "内側にもう1本引いている（二重線は採用しない）"
    );
    // 刻みの長さは1箇所から読む（書き写すと線種が揃わない）
    assert!(
        src.contains("input::wiring::DASH"),
        "破線の刻みを自前で書いている（長さが2箇所になる）"
    );
    // 枠は建物より下に描く。Bevy の 2D ギズモは `sort_key: FloatOrd(f32::INFINITY)` で必ず最前面に来て
    // z も `depth_bias` も効かないので、スプライトで描き z を地面と建物の間に置く
    assert!(
        !body.contains("gizmos."),
        "囲いの枠をギズモで描いている（必ず最前面に来て建物の上に乗る）"
    );
    let z = src
        .lines()
        .find(|l| l.contains("const ENCLOSURE_Z"))
        .expect("枠の z を定数で持っていない");
    let z: f32 = z
        .split('=')
        .nth(1)
        .and_then(|v| v.trim().trim_end_matches(';').parse().ok())
        .expect("枠の z が読めない");
    assert!(
        z > 0.0 && z < 1.0,
        "枠の z が地面（0.0）と建物（1.0+）の間にない: {z}"
    );
    // 強調色が黄色でない（選択線と混同する）
    assert!(
        src.contains("const HIGHLIGHT: Color = Color::srgb(1.0, 1.0, 1.0)"),
        "落とし先の強調が既存の線と混同する色になっている"
    );
}

/// 枠のスプライトが毎フレーム増殖しない（docs/28 §4.7）——枠は毎フレーム作り直すので、作る前に消さないと
/// エンティティが積み上がって重くなる。見た目は同じなので気づかないまま増え続ける。
#[test]
fn the_enclosure_sprites_are_cleared_before_they_are_drawn() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    let src = &src[..test_mod_at(&src)];
    let draw = src
        .find("pub fn draw_enclosures(")
        .expect("draw_enclosures が無い");
    let end = src[draw..]
        .find("\n}\n")
        .map(|i| draw + i)
        .unwrap_or(src.len());
    let body = &src[draw..end];

    // 前のフレームぶんを消す
    let despawn = body
        .find("despawn()")
        .expect("前のフレームぶんを消していない");
    // 消すのが先——後だと、その場で作ったものまで消えて何も出ない
    let spawn = body.find("spawn(").expect("枠を作っていない");
    assert!(
        despawn < spawn,
        "作ってから消している（その場で作った枠まで消える）"
    );
    // 消す相手を絞っている（他のスプライトを巻き込まない）
    assert!(
        body.contains("With<EnclosureSprite>"),
        "消す相手を絞っていない（他のスプライトまで消える）"
    );
}

/// 建物のスプライトを半透明にしない（docs/28）。
///
/// 未接続の建物に `alpha = 0.4` を乗せていたため、枠線が建物を突き抜けて見えた（z の順は正しく、
/// 半透明そのものが前後関係を壊していた）。色でも示せない——`refresh_node_appearance` は盤面か掴みが
/// 変わったときしか走らず、その場で暗くすると走るたびに掛け合わさって真っ黒になる。未接続は別の
/// スプライト（`UnconnectedBadge`）で示す。掴んでいる印は位置で出す（`grab_lift`。絶対値で置き直すので
/// 何度当てても同じ所に来る）。
#[test]
fn a_building_sprite_is_never_made_see_through() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/buildings.rs"))
        .expect("play/rendering/buildings.rs");
    // コードの行だけを見る——経緯を書いたコメントを拾うと空振りする
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains("set_alpha"),
        "建物のスプライトに透明度を乗せている——\
         囲いの枠が建物を透けて見える（docs/28・2026-08-10実機）"
    );
    // 未接続の印そのものは残っていること——消えると、置いたのに繋いでいない建物が固定費だけ払い続ける
    assert!(
        code.contains("struct UnconnectedBadge"),
        "未接続の印が無い（稼働しないのに課金される状態が見えない・docs/06 §3）"
    );
}

/// 未接続バッジが毎フレーム増殖しない（`sync_gate_sprites` と同じ形）——消す側（`despawn`）が作る側より
/// 先に来ていること。逆だと、その回に作ったものを同じフレームで消す。
#[test]
fn the_unconnected_badges_are_cleaned_up_before_they_are_spawned() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/buildings.rs"))
        .expect("play/rendering/buildings.rs");
    // 関数の本体だけを見る——ファイル末尾まで見ると、後ろの別の関数の `despawn()` で通る（docs/71 R3-3）
    let body = function_body(&src[..test_mod_at(&src)], "sync_unconnected_badges")
        .expect("バッジの同期が無い——番人が対象を見失っている");
    let body = body.as_str();
    let despawn = body
        .find("despawn()")
        .expect("要らなくなったバッジを消していない");
    let spawn = body.find("commands.spawn((").expect("バッジを作っていない");
    assert!(
        despawn < spawn,
        "作ってから消している——同じフレームに作ったバッジを消してしまう"
    );
}

/// 囲いのラベルは背板の上に描く。
///
/// Subnet のラベルは下辺に出す（`enclosure_labels`・docs/28 §4.6）ので、手前の背高の建物と重なる。
/// 背板が無いと字と絵が混ざって「どの枠か」が読めない。描画は画面でしか確かめられないので、背板を
/// 敷いてから字を描くという順序をソースで固定する。
#[test]
fn the_enclosure_labels_are_drawn_on_a_backing_plate() {
    let src = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    let start = src
        .find("fn draw_enclosure_labels")
        .expect("ラベルを描く関数が無い");
    let block = &src[start..];
    let plate = block
        .find("rect_filled")
        .expect("囲いのラベルに背板が無い——建物のスプライトと混ざって枠の名前が読めなくなる");
    let text = block.find("Align2::LEFT_BOTTOM").expect("字を描いていない");
    assert!(plate < text, "背板を字より後に描いている——字が塗り潰される");
    // 矩形は `place` が決めたものを使う——ここで組み直すと、重なり判定（`enclosure_labels::place`）と
    // 描く場所が食い違う。境界は `find` が返した位置だけを使う（前後に足すと日本語の途中で切れる）
    assert!(
        block[plate..text].contains("p.rect"),
        "背板の矩形を place の結果から作っていない"
    );
}

/// 盤面に浮かせる字を、パネルの前へ出さない。
///
/// パネルは背景レイヤ（`LayerId::background()`）に描くので、`Order::Middle` の `Area` は必ずその上に来る
/// （囲いの名前と跨ぐ線の行き先名が右パネルの上に出ていた）。動かすのではなく切る——位置そのものが
/// 意味を持つ字なので、押し込むと指している場所とずれる。
#[test]
fn the_labels_over_the_board_are_clipped_away_from_the_panels() {
    for (file, area) in [
        ("play/rendering/enclosures.rs", "enclosure_labels"),
        ("play/rendering/board_view.rs", "crossing_labels"),
    ] {
        let src = std::fs::read_to_string(crate_src().join(file)).expect(file);
        let src = &src[..test_mod_at(&src)];
        let at = src
            .find(&format!("Area::new(\"{area}\""))
            .unwrap_or_else(|| panic!("{file}: {area} の Area が無い"));
        let body = &src[at..];
        let clip = body
            .find("set_clip_rect")
            .unwrap_or_else(|| panic!("{file}: {area} を切っていない（パネルの上に出る）"));
        // 領域はパネルを描いた側の記録から出す（幅を書き写さない）
        assert!(
            body[..clip].contains("Order::Middle"),
            "{file}: 切る前に描き始めている"
        );
        assert!(
            src.contains("gesture::board_area("),
            "{file}: 領域を board_area から引いていない（パネルの寸法を書き写している）"
        );
    }
}

/// 断られるマスでは、置ける顔をしない（docs/39 §4 の C）。
///
/// 振る舞いで固定する——「`refused` という字が在るか」だけを見ていた頃、`(!is_refused)` を `(true)` に
/// 変える変異を素通しした。文字列を見る番人は、文字列を残したまま壊す変異を捕まえない。
#[test]
fn a_refused_cell_never_looks_placeable() {
    use game_app::play::rendering::enclosures::allowed;

    // 断られていなければ、そのまま通す
    assert_eq!(allowed(false, Some(7)), Some(7));
    // 断られていれば、何も出さない——白い強調もラベルの字も
    assert_eq!(allowed(true, Some(7)), None);
    assert_eq!(allowed::<u8>(true, None), None);

    // 描く側が2箇所とも同じ1本を通ること（`if` を書き写さない）
    let src = std::fs::read_to_string(crate_src().join("play/rendering/enclosures.rs"))
        .expect("play/rendering/enclosures.rs");
    let src = &src[..test_mod_at(&src)];
    for (func, what) in [
        ("pub fn draw_enclosures(", "落とし先の白い強調"),
        ("pub fn draw_enclosure_labels(", "ラベルの「・ここに配置」"),
    ] {
        let at = src.find(func).unwrap_or_else(|| panic!("{func} が無い"));
        let body = &src[at..];
        let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
        let code: String = body[..end]
            .lines()
            .map(|l| l.split_once("//").map_or(l, |(b, _)| b))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            code.contains("allowed("),
            "{what}が `allowed` を通っていない（判断を書き写している）"
        );
    }
}

/// 未接続の建物には配線ハンドルを常時出す（docs/50 §4.2 判断8）。
///
/// 自動配線を消した（docs/47）ので置いた直後は必ず線ゼロなのに、繋ぐための丸は 30px 以内へ寄るまで
/// 見えなかった——最初の1本を引く導線である。「全建物に常時」にはしない。判定はバッジと同じ
/// `city::is_unconnected` の1本。
#[test]
fn an_unconnected_building_always_shows_its_handle() {
    let src = std::fs::read_to_string(crate_src().join("play/input/wiring.rs"))
        .expect("play/input/wiring.rs");
    let code = code_only(&src[..test_mod_at(&src)]);
    // 輪の中身で当てる——`HANDLE_REVEAL` は定数の定義が先に当たる
    let at = code
        // ハンドルを描く輪の位置（引数の並びまで焼き込んでいるので、引数が増えたらここも直す）
        .find("handle_pos(&city, &proj, &catalog.0, &assets, node.id)")
        .expect("ハンドルを描く輪が無い——番人が対象を見失っている");
    let body = &code[at..(at + 900).min(code.len())];
    assert!(
        body.contains("city::is_unconnected("),
        "未接続の判定を通していない（バッジと食い違う判定を書いている）"
    );
    // 「呼んでいる」だけでは足りない——`let unconnected = …` を残したまま `near` から外す変異が通った。
    // 出すかどうかを決める式そのものに入っていることを見る
    let near = body
        .find("let near = ")
        .map(|i| &body[i..body[i..].find(';').map(|j| i + j).unwrap_or(body.len())])
        .expect("ハンドルを出すかどうかの式が無い——番人が対象を見失っている");
    assert!(
        near.contains("unconnected"),
        "未接続かどうかがハンドルを出す判断に入っていない: {near}"
    );
    // 距離の条件を消していない——繋がっている建物まで常時出すと街のノイズになる
    assert!(
        body.contains("HANDLE_REVEAL"),
        "距離の条件が消えている（全建物に常時出している）"
    );
}

// ══════════════════════════════════════════════════════════════
// D 文言・フォント・記号・色
// ══════════════════════════════════════════════════════════════

/// HUD が併合の結果を出していること——足したのか置き換えたのかが出ないと、同じファイルを2度落としたときに
/// 何も起きていないように見える。
#[test]
fn the_hud_reports_what_the_merge_did() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/windows/import.rs"))
        .expect("play/ui/windows/import.rs");
    assert!(
        src.contains("state.last_merge.as_ref()"),
        "併合の結果を要約へ渡していない"
    );
    // 「足す」を選べること（選べないと2つ目のテンプレートを入れられない）
    assert!(
        src.contains("path_input.merge"),
        "足すか置き換えるかを選べない"
    );
}

/// 診断の色は1つのトークンから出ること（docs/24 §8・段4）。
///
/// 手打ち RGB は橙系だけで7種あり、意味の違いではなく書いた時期の違いだった（docs/24 §11.2）。診断は
/// 左右のパネルに同じ事実を描くので、ここが分かれると同じ事実が別物に見える。severity → 見た目の対応を
/// 1箇所に置き、レンダラが色を書ける場所を残さない。
///
/// わざと狭くしてある（全 `colored_label` の RGB は禁じない）——建物・盤面の状態色や負荷グラフなどは
/// アートと可視化の話で、severity の3段に潰すと情報が減る（docs/24 §8・§10）。範囲を広げた番人は
/// 誤検知で緩められ、結局何も守らなくなる。広げたくなったら、まずその色が診断かを docs/24 §5 のコード表で決める。
#[test]
fn the_diagnostic_colors_come_from_one_token() {
    // ① レンダラのモジュールに `from_rgb` が現れない（段4の完了条件）。注記は落として読む
    //    （「`from_rgb` を書かない」と書いた説明文で落ちると、番人が説明を読んでいるだけになる）
    let diag = code_only(
        &std::fs::read_to_string(crate_src().join("play/diagnostics/mod.rs"))
            .expect("play/diagnostics/mod.rs"),
    );
    assert!(
        !diag.contains("from_rgb"),
        "診断レンダラが色を手打ちしている（トークンを通すこと）"
    );

    // ② トークンを通って描いていること。①だけだと、他モジュールの色定数を借りる形
    //    （旧 `ui::windows::import::RESERVATION_COLOR`）が素通りする
    let at = diag.find("pub fn frame(").expect("共通レンダラが無い");
    let open = at + diag[at..].find('{').expect("本体が無い");
    let body = brace_body(&diag[open..]);
    assert!(
        body.contains("DiagnosticStyle::of("),
        "レンダラが severity から色を引いていない（枠ごとに違う色で出せる）"
    );
    for bad in ["colored_label", "Color32", "from_rgb"] {
        assert!(
            !body.contains(bad),
            "レンダラが `{bad}` で色を当てている——描き方はトークンの側に置くこと"
        );
    }

    // ③ `DiagnosticStyle` の定義は1箇所（2つ在れば、片方だけ直した実装が通る）
    let mut defined = Vec::new();
    visit_rs(&crate_src(), &mut |path, text| {
        if code_only(text).contains("enum DiagnosticStyle") {
            defined.push(path.display().to_string());
        }
    });
    assert_eq!(
        defined.len(),
        1,
        "`DiagnosticStyle` の定義が1箇所でない: {defined:?}"
    );

    // ④ 対応表は腕をまとめない（`DiagnosticCode::severity` と同じ規律）。`_ =>` で畳むと、
    //    severity を足したときに見た目を決めないまま既定へ倒れる
    let style = std::fs::read_to_string(crate_src().join("play/diagnostics/style.rs"))
        .expect("play/diagnostics/style.rs");
    let at = style
        .find("pub fn of(")
        .expect("severity から引く対応表が無い");
    let open = at + style[at..].find('{').expect("本体が無い");
    let table = code_only(brace_body(&style[open..]));
    assert!(
        !table.contains("_ =>"),
        "対応表が腕をまとめている（severity を足しても色を決めずに通る）"
    );
    for severity in ["Severity::Blocking", "Severity::Affects", "Severity::Info"] {
        assert!(
            table.contains(severity),
            "{severity} の見た目が決まっていない"
        );
    }

    // ⑤ 診断の色が診断の外へ戻っていない——取り込みの窓が持っていた `RESERVATION_COLOR` は、
    //    名前と理由ごとトークンへ移した
    let iac_ui = std::fs::read_to_string(crate_src().join("play/ui/windows/import.rs"))
        .expect("play/ui/windows/import.rs");
    assert!(
        !iac_ui.contains("RESERVATION_COLOR"),
        "診断の色が取り込みの窓（`ui/windows/import.rs`）に戻っている（severity ごとのトークンと2箇所になる）"
    );
}

/// 画面に出す字が、読み込むどれか1つのフォントに在る（docs/50 §4.1 C-12・判断10）——どこにも無い字は □ になる。
///
/// 同梱フォント（`PixelMplus12-Regular.ttf`）だけで見ると強すぎる: `bevy_egui` は `default_fonts` を
/// 既定で有効にし、`screens/mod.rs` は PixelMplus を先頭に挿すだけなので、欠けた字は既定フォントへ落ちる
/// （em dash `—` は同梱に無いが Ubuntu-Light に在り、広く使っている）。
/// この形で実際に見つかったのは `⚠️` の後ろの `U+FE0F`（異体字セレクタ）で、`⚠` 単体は NotoEmoji に在る。
#[test]
fn the_ui_only_uses_glyphs_some_loaded_font_has() {
    let mut have = std::collections::BTreeSet::new();
    // 同梱フォント——先頭に挿しているので、在ればこれが使われる
    have.extend(glyphs_of(
        &std::fs::read(font_path()).expect("同梱フォント"),
    ));
    // 既定フォント——`bevy_egui` の `default_fonts` が積む4本
    for bytes in [
        epaint_default_fonts::UBUNTU_LIGHT,
        epaint_default_fonts::HACK_REGULAR,
        epaint_default_fonts::NOTO_EMOJI_REGULAR,
        epaint_default_fonts::EMOJI_ICON,
    ] {
        have.extend(glyphs_of(bytes));
    }
    assert!(
        have.len() > 5_000,
        "cmap を読めていない（{}字）",
        have.len()
    );

    let mut found: Vec<String> = Vec::new();
    for entry in walk(&crate_src()) {
        let Ok(src) = std::fs::read_to_string(&entry) else {
            continue;
        };
        // 試験の中は見ない——`assert!` の文言は端末へ出る
        for (line, text) in string_literals(&src[..test_mod_at(&src)]) {
            for c in text.chars() {
                if (c as u32) < 128 || have.contains(&(c as u32)) {
                    continue;
                }
                found.push(format!(
                    "{}:{}: U+{:04X} ({c:?}) — {}",
                    entry.display(),
                    line,
                    c as u32,
                    text.chars().take(40).collect::<String>()
                ));
            }
        }
    }
    assert!(
        found.is_empty(),
        "どのフォントにも無い字を画面へ出している（□ になる）:\n{}",
        found.join("\n")
    );
}

/// 移動と新規配置で文言を分ける（docs/39 §4 の A）。「枠の内側へ」とは言わない——内側が全部埋まって
/// いると嘘になる（安く確かめられないことを断言しない）。
#[test]
fn the_refusal_wording_differs_by_what_you_are_doing() {
    use game_app::play::rendering::enclosures::{Clash, Doing};
    use iac_core::cfn::LogicalId;

    let id = |s: &str| LogicalId::parse(s).unwrap();
    let clash = Clash {
        between: (id("SubnetA"), id("VpcB")),
        across_vpcs: true,
    };
    let moving = clash.message(Doing::Moving);
    let placing = clash.message(Doing::Placing);
    assert_ne!(moving, placing, "移動と新規配置で同じ文言を使っている");
    // どちらも両方の名前を出す（docs/32 段2）
    for m in [&moving, &placing] {
        assert!(m.contains("SubnetA") && m.contains("VpcB"), "{m}");
        // 嘘を言わない——内側が埋まっていることがある
        assert!(
            !m.contains("内側"),
            "「内側へ」と言っている（埋まっていたら嘘になる）: {m}"
        );
    }
    assert!(
        moving.contains("動かす"),
        "移動の言葉になっていない: {moving}"
    );
    // 新規配置には逃げ道がもう1つある——VPC の外
    assert!(
        placing.contains("置く") && placing.contains("VPC の外"),
        "新規配置の逃げ道を出していない: {placing}"
    );
}

/// 画面に出す字が □ にならない（`〜` が □ になった）。
///
/// 同梱フォントは egui 既定フォントの前に挿しているので、無い字は既定へ落ちる（`—` U+2014 はそれで出る）。
/// ただし CJK 固有の記号は既定フォントにも無い。フォールバックの鎖を模す番人は模し損なうと嘘をつくので、
/// 全部の字は検査せず、実機で踏んだ字だけを名指しで禁じる（増えたらここへ足す）。
#[test]
fn the_screen_never_uses_a_glyph_that_falls_through_to_a_box() {
    // `〜` U+301C（波ダッシュ）——`～` U+FF5E（全角チルダ）を使う
    const BANNED: &[(char, &str)] = &[('\u{301C}', "波ダッシュ。`～`(U+FF5E) を使う")];
    let mut offenders = Vec::new();
    for rel in sources_of_the_screen() {
        let src = std::fs::read_to_string(crate_src().join(&rel)).expect(&rel);
        for (n, line) in code_only(&src).lines().enumerate() {
            // 文字列リテラルを含む行だけ（doc コメントは画面に出ない）
            if !line.contains('"') {
                continue;
            }
            for (ch, why) in BANNED {
                if line.contains(*ch) {
                    offenders.push(format!("{rel}:{} {why}", n + 1));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "⚠️ **同梱フォントに無い字を画面へ出している**（□ になる）:\n  {}",
        offenders.join("\n  ")
    );
}

/// rustfmt が文字列を折り返した跡を画面へ出さない（docs/50 §4.1 C-7）。
///
/// `\n` を含む1つの文字列に rustfmt が折り返しを入れ、行継続 `\` が無かったので空白が字面に入り、
/// 2行目だけ大きく右へずれて出ていた。見るのは [`string_literals`] が返すリテラルの中身（フォントの
/// 番人と同じ1本）で、「文字列の中に空白が6個以上続いていない」こと——折り返しの跡は改行の位置と
/// 関係なく入る（改行の直後だけを見ていた頃は `alert.rs` の1件を漏らした）。
///
/// 境界は空白6個: 意図した字下げは実測で最大5（`sim_core` の整合性エラー）、rustfmt の折り返しは
/// 式の桁まで下げるので20以上になる。
#[test]
fn no_string_carries_a_rustfmt_wrap_into_the_screen() {
    let mut found: Vec<String> = Vec::new();
    for entry in walk(&crate_src()) {
        let Ok(src) = std::fs::read_to_string(&entry) else {
            continue;
        };
        // 試験の中は見ない——`assert!` の文言は端末へ出る
        for (line, text) in string_literals(&src[..test_mod_at(&src)]) {
            if has_a_run_of_spaces(&text) {
                found.push(format!("{}:{}: {text}", entry.display(), line));
            }
        }
    }
    assert!(
        found.is_empty(),
        "文字列の中に空白が並んでいる（rustfmt の折り返しが字面に入っている）:\n{}",
        found.join("\n")
    );
}

/// 「置けば自動で繋がる」と言う画面が残っていない（docs/50 §4.1 D-16）。
///
/// docs/47 で自動配線を消した後も、警報だけが `it wires to the queue automatically` と教え、案内どおりに
/// 置いても何も繋がらなかった。消した機能を画面が約束していないことを、綴りで固定する。
#[test]
fn nothing_on_screen_promises_that_links_appear_by_themselves() {
    const CLAIMS: [&str; 3] = ["automatically", "自動で繋が", "自動配線"];
    let mut found: Vec<String> = Vec::new();
    for entry in walk(&crate_src()) {
        let Ok(src) = std::fs::read_to_string(&entry) else {
            continue;
        };
        let src = &src[..test_mod_at(&src)];
        for (i, line) in src.lines().enumerate() {
            // コメントは見ない——「自動配線を消した」という説明は残ってよい
            let code = line.split_once("//").map_or(line, |(b, _)| b);
            if !code.contains('"') {
                continue;
            }
            for c in CLAIMS {
                if code.contains(c) {
                    found.push(format!("{}:{}: {}", entry.display(), i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "自動で繋がると画面が言っている（docs/47 で消した機能）:\n{}",
        found.join("\n")
    );
}

/// 語のとなりに置く記号は、同梱フォントの字だけ（docs/50 §4.1 B-14・C-12）。
///
/// 豆腐にはならない（絵文字フォントへ落ちる）が書体が変わる——`▶ 実行` の `▶` は同梱に在り
/// `⏸ 一時停止` の `⏸` は無かったので、同じ幅のボタンで2つの書体が並んだ。バッジも同じ。見るのは
/// 主ボタンとバッジの2箇所だけ——説明文まで縛ると em dash（同梱に無いが Ubuntu-Light に在る）が使えなくなる。
#[test]
fn the_marks_beside_words_come_from_the_bundled_font() {
    let have = glyphs_of(&std::fs::read(font_path()).expect("同梱フォント"));
    let mut found: Vec<String> = Vec::new();
    // 主ボタンの文言だけ（`label:` の行）。状態の一言は説明文なので外す
    let controls = std::fs::read_to_string(crate_src().join("play/input/controls.rs"))
        .expect("play/input/controls.rs");
    let body = &controls[..test_mod_at(&controls)];
    let lines: Vec<&str> = body.lines().collect();
    let mut targets: Vec<(String, usize, String)> = string_literals(body)
        .into_iter()
        .filter(|(l, _)| lines.get(l - 1).is_some_and(|src| src.contains("label:")))
        .map(|(l, t)| ("play/input/controls.rs".to_string(), l, t))
        .collect();
    assert!(
        targets.len() >= 4,
        "主ボタンの文言が拾えていない（{}件）——番人が対象を見失っている",
        targets.len()
    );
    // バッジの印——`mark()` の中だけを見る（`tooltip()` は説明文なので対象外）
    let insp = std::fs::read_to_string(crate_src().join("play/ui/inspector.rs"))
        .expect("play/ui/inspector.rs");
    let at = insp.find("pub fn mark(&self)").expect("mark() が無い");
    let end = insp[at..].find("\n    }").expect("mark() の終わり") + at;
    targets.extend(
        string_literals(&insp[at..end])
            .into_iter()
            .map(|(l, t)| ("play/ui/inspector.rs::mark".to_string(), l, t)),
    );
    for (file, line, text) in targets {
        for c in text.chars() {
            if (c as u32) < 128 || have.contains(&(c as u32)) {
                continue;
            }
            found.push(format!(
                "{file}:{line}: U+{:04X} ({c:?}) — {text}",
                c as u32
            ));
        }
    }
    assert!(
        found.is_empty(),
        "同梱フォントに無い記号を語のとなりに置いている（書体が混ざる）:\n{}",
        found.join("\n")
    );
}

/// 配線の拒否も報せに残る（docs/50 §4.2 判断7）。
///
/// 掴んでいる間の札は離した瞬間に消え、他の盤面操作は `Notices` に残るのに配線だけ何も残らなかった
/// （自動配線を消した docs/47 以降、ここが最も踏まれる）。同じファイルに `notices.post(` が在るかでは、
/// 拒否の枝から報せを外す変異を捕まえない。判断を `DropResult` で返し、`Say` の腕の中でしか報せない
/// 形にしたので、報せる場所が `Say` の腕の中に在ることを見る。どの腕が `Say` かは
/// `tests/link_feedback.rs` が `ALL` を回して固定する。
#[test]
fn a_refused_link_leaves_a_reason() {
    let src = std::fs::read_to_string(crate_src().join("play/input/wiring.rs"))
        .expect("play/input/wiring.rs");
    let code = code_only(&src[..test_mod_at(&src)]);
    // 落としたときの扱いを `match` で受けている
    let at = code
        .find("match action.on_drop()")
        .expect("落としたときの扱いを純関数から受けていない");
    let body = &code[at..(at + 900).min(code.len())];
    let say = body
        .find("DropResult::Say =>")
        .expect("理由を残す腕が無い（拒否が黙って消える）");
    // 腕の終わりで切る（`brace_body`）——窓の端まで見ていた頃、報せを `match` の外へ出す変異が通った
    let open = body[say..].find('{').expect("理由を残す腕の中身が無い");
    let arm = brace_body(&body[say + open..]);
    let post = arm
        .find("notices.post(")
        .expect("理由を残す腕で報せていない（掴んで離しただけで戻る挙動に戻る）");
    // 文言は `hint()` の1本——札と食い違う字を書かない
    assert!(
        arm[post..].contains("action.hint()"),
        "断りの文言を別に書いている（掴んでいる間の札と食い違う）"
    );
    // 報せる場所は1つだけ——腕の外にもう1つ在ると、黙る腕でも出る
    assert_eq!(
        code.matches("notices.post(").count(),
        1,
        "配線が報せる場所を2つ以上持っている"
    );
}

/// AZ を見ていないことを、窓と書き出しの前の両方で言う（docs/52 §3.3）——取り込んだ Group をそのまま
/// 書き出す人は窓を1度も見ない。「2つ以上あるから作れる」とは言わない（このゲームは AZ を持たない）。
#[test]
fn not_checking_the_az_is_said_in_both_places() {
    // 文言は1本——2箇所で別の字にすると、同じ制限が違って見える
    let ui = std::fs::read_to_string(crate_src().join("play/placement/place_into_window.rs"))
        .expect("play/placement/place_into_window.rs");
    assert!(
        ui.contains("pub const AZ_NOT_CHECKED"),
        "AZ の但し書きが1箇所から出ていない"
    );
    let export = std::fs::read_to_string(crate_src().join("play/ui/windows/export.rs"))
        .expect("play/ui/windows/export.rs");
    let export = code_only(&export[..test_mod_at(&export)]);
    assert!(
        export.contains("AZ_NOT_CHECKED"),
        "書き出しの前に AZ の但し書きが出ない（窓を見ない経路がある）"
    );
    // 取り込んだ Group にも出す——ゲームで作ったものだけを見ない
    assert!(
        export.contains("has_subnet_group("),
        "書き出す中身に Group が在るかを見ていない"
    );
}

/// VPC の中へ動かしても所属は変わらないことを言う（docs/52 §3.4）。
///
/// 掴んで移す道は単一の `SubnetId` 前提なので、Group 経由で属す種類は動かしても正本に何も書かれない。
/// 黙って動くと VPC の中に居るように見えて中身が伴わない（docs/52 §2.1 で禁じた「画面だけが先行する形」）。
#[test]
fn moving_a_database_into_a_vpc_says_it_did_nothing() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let code = code_only(&src[..test_mod_at(&src)]);
    let at = code
        .find("fn moving_into_a_vpc_does_nothing")
        .expect("移動しても何も起きないことを言う関数が無い");
    let body = brace_body(&code[at + code[at..].find('{').expect("本体")..]);
    // 型名を並べない——判断は `iac_core` の1本から引く
    assert!(
        body.contains("subnet_move::many_subnets"),
        "Group 経由で属す種類かを見ていない（関係ない移動でも出る）"
    );
    // もう属しているなら黙る——本物の拒否が埋もれる
    assert!(
        body.contains("vpc_reach::vpc_of"),
        "もう VPC に属しているかを見ていない（毎回出る）"
    );
    // VPC の枠の中へ落ちたときだけ
    assert!(
        body.contains("DropTarget::Band"),
        "落ちた先を見ていない（VPC の外へ動かしても出る）"
    );
    // 移動のあとで呼ばれている（呼ばなければ黙ったまま）。引数の字面は焼き込まない——`&proj` が
    // 増えたときと `&city` が `city` になったときの2度、呼び出しは在るのに番人だけが鳴った。
    // 見るのは「掴んで動かす系統の本体から呼ばれていること」
    let drag = code
        .find("pub fn drag_and_select(")
        .expect("掴んで動かす系統が無い——番人が対象を見失っている");
    let drag = brace_body(&code[drag + code[drag..].find('{').expect("本体")..]);
    assert!(
        drag.contains("moving_into_a_vpc_does_nothing("),
        "移動のあとで呼んでいない（黙って動く）"
    );
}

/// 画面に「シム」と出さない——開発語（simulation の略）で、遊ぶ人の語彙ではない。
///
/// | | 何を指すか | 例 |
/// |---|---|---|
/// | 想定 | 人が置く前提 | `想定の型` / `想定の入口` / `※ 想定のみ（CFn には出ません）` |
/// | 予測 | 計算して出る側 | `予測と相違` / `予測に未反映` / `予測に効きません` |
///
/// 1語に統一しない——`予測の入口`（入口は人が決める）も `想定と相違`（相違するのは結果）も成り立たない。
/// `実物` と合わせて、実物 → 想定 → 予測の流れで読める。コメントと識別子（`SimEdit`・`sim_section` など
/// 内部の名前）は対象外で、見るのは文字列リテラルだけ。
#[test]
fn the_word_sim_never_reaches_the_screen() {
    fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect(&p, out);
            } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    collect(&crate_src(), &mut files);
    assert!(!files.is_empty(), "前提: ソースを1つも見ていない");

    let mut leaked: Vec<String> = Vec::new();
    for entry in files {
        let src = std::fs::read_to_string(&entry).expect("read");
        // 試験の中は見ない——番人の説明文に「シム」と書けなくなる
        let code = code_only(&src[..test_mod_at(&src)]);
        for line in code.lines() {
            // 文字列リテラルの中だけ（コメントも識別子も対象外）
            for piece in line.split('"').skip(1).step_by(2) {
                if piece.contains("シム") {
                    leaked.push(format!("{}: {}", entry.display(), line.trim()));
                }
            }
        }
    }
    assert!(
        leaked.is_empty(),
        "⚠️ **画面に出る文字列に「シム」が残っている**（{}件）——\n\
         ⚠️ **人が置く前提なら「想定」／計算して出る側なら「予測」**:\n  {}",
        leaked.len(),
        leaked.join("\n  ")
    );
}

/// どの建物のことかが、両方のパネルで言われている——`ec2` が3台在ると右パネルはどれも「Amazon EC2」、
/// 線のパネルはどれも `ec2 t3.micro` で、選び直したのかも読めなかった。片方だけ直すと、もう片方で
/// 同じことが起きる。
#[test]
fn both_inspectors_say_which_building_they_mean() {
    for (file, why) in [
        ("play/ui/panels/inspector/node.rs", "建物のパネル"),
        ("play/ui/panels/inspector_edge.rs", "線のパネル"),
    ] {
        let src = code_only(&std::fs::read_to_string(crate_src().join(file)).expect(file));
        assert!(
            src.contains("NodeTitle::new("),
            "⚠️ **{why}が論理IDを出していない**——\
             同じサービスの建物が並ぶと、どれのことか分からない"
        );
    }
    // 幅は両方で同じ——違うと、選択を切り替えるたびに盤面の見える範囲が動く
    let widths: Vec<String> = [
        "play/ui/panels/inspector/node.rs",
        "play/ui/panels/inspector_edge.rs",
    ]
    .iter()
    .map(|f| {
        let src = std::fs::read_to_string(crate_src().join(f)).expect(f);
        let at = src.find(".exact_size(").expect("幅の宣言が無い");
        src[at..]
            .split(')')
            .next()
            .expect("閉じ括弧が在る")
            .to_string()
    })
    .collect();
    assert_eq!(
        widths[0], widths[1],
        "⚠️ **建物と線でパネルの幅が違う**——切り替えるたびに盤面が動く"
    );
}

/// 同梱フォントの場所。
fn font_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/fonts/PixelMplus12-Regular.ttf")
}

/// TTF の `cmap` から、出せるコードポイントを読む（format 4 と 12）。字の一覧を手で持たない。
///
/// `startCode..endCode` に入っているだけでは出せると言えない——区間の中でも glyph ID が `0`（`.notdef`）
/// の字が在る。範囲だけを見ると番人が契約より弱くなるので、`idDelta` / `idRangeOffset` を辿り、
/// glyph ID が `0` でない字だけを入れる。
fn glyphs_of(f: &[u8]) -> std::collections::BTreeSet<u32> {
    let mut out = std::collections::BTreeSet::new();
    let u16at = |o: usize| -> u32 {
        if o + 2 > f.len() {
            return 0;
        }
        u32::from(u16::from_be_bytes([f[o], f[o + 1]]))
    };
    let u32at = |o: usize| -> u32 {
        if o + 4 > f.len() {
            return 0;
        }
        u32::from_be_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]])
    };
    // テーブル一覧から `cmap` を探す
    let num = u16at(4) as usize;
    let mut cmap = None;
    for i in 0..num {
        let o = 12 + i * 16;
        if f.get(o..o + 4) == Some(b"cmap") {
            cmap = Some(u32at(o + 8) as usize);
        }
    }
    let Some(cmap) = cmap else { return out };
    let subs = u16at(cmap + 2) as usize;
    for i in 0..subs {
        let o = cmap + 4 + i * 8;
        let sub = cmap + u32at(o + 4) as usize;
        match u16at(sub) {
            4 => {
                let seg = u16at(sub + 6) as usize / 2;
                // 配列の並びは endCode → pad → startCode → idDelta → idRangeOffset
                let ends = sub + 14;
                let starts = sub + 16 + seg * 2;
                let deltas = sub + 16 + seg * 4;
                let ranges = sub + 16 + seg * 6;
                for s in 0..seg {
                    let end = u16at(ends + s * 2);
                    let start = u16at(starts + s * 2);
                    // `idDelta` は i16——足してから 16bit で折り返す
                    let delta = u16at(deltas + s * 2);
                    let range = u16at(ranges + s * 2) as usize;
                    if start > end || end - start >= 70_000 {
                        continue;
                    }
                    for c in start..=end.min(0xFFFF) {
                        let gid = if range == 0 {
                            (c + delta) & 0xFFFF
                        } else {
                            // `idRangeOffset` はその要素自身の位置からの相対
                            let at = ranges + s * 2 + range + (c - start) as usize * 2;
                            let raw = u16at(at);
                            // `0` は「この字は無い」——`idDelta` を足さない
                            if raw == 0 { 0 } else { (raw + delta) & 0xFFFF }
                        };
                        if gid != 0 {
                            out.insert(c);
                        }
                    }
                }
            }
            12 => {
                let groups = u32at(sub + 12) as usize;
                for g in 0..groups.min(100_000) {
                    let go = sub + 16 + g * 12;
                    let (start, end, first_gid) = (u32at(go), u32at(go + 4), u32at(go + 8));
                    if start > end || end - start >= 70_000 {
                        continue;
                    }
                    for c in start..=end {
                        // format 12 も glyph ID を作って `0` を落とす
                        if first_gid + (c - start) != 0 {
                            out.insert(c);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// ソースの文字列リテラルだけを、行番号つきで取り出す。
///
/// 「引用符を含むコード行」を丸ごと見ると、桁揃えや、コメントの中の `"`・文字列の中の `//` で誤検知する。
/// 行コメント・ブロックコメント・生文字列（`r"…"` / `r#"…"#`）・エスケープを見て、リテラルの中身だけを
/// 返す。エスケープは展開しない（`\n` は2文字のまま）——見たいのは書いた字で、実行時の値ではない。
fn string_literals(src: &str) -> Vec<(usize, String)> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0usize, 1usize);
    while i < b.len() {
        match b[i] {
            '\n' => {
                line += 1;
                i += 1;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            '/' if b.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                    if b[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i = (i + 2).min(b.len());
            }
            // 生文字列——中の `\` も `"` も素のまま
            'r' if matches!(b.get(i + 1), Some('"') | Some('#')) => {
                let mut j = i + 1;
                let mut hashes = 0;
                while b.get(j) == Some(&'#') {
                    hashes += 1;
                    j += 1;
                }
                if b.get(j) != Some(&'"') {
                    i += 1;
                    continue;
                }
                j += 1;
                let start_line = line;
                let mut text = String::new();
                loop {
                    if j >= b.len() {
                        break;
                    }
                    if b[j] == '"' && (1..=hashes).all(|k| b.get(j + k) == Some(&'#')) {
                        j += 1 + hashes;
                        break;
                    }
                    if b[j] == '\n' {
                        line += 1;
                    }
                    text.push(b[j]);
                    j += 1;
                }
                out.push((start_line, text));
                i = j;
            }
            '"' => {
                let start_line = line;
                let mut j = i + 1;
                let mut text = String::new();
                while j < b.len() {
                    if b[j] == '\\' {
                        // 行末の `\` は改行と次の行の先頭の空白を消す（Rust の仕様）——
                        // 素通しにすると、ソースの字下げを字面に入った空白と読み違える
                        if b.get(j + 1) == Some(&'\n') {
                            line += 1;
                            j += 2;
                            while matches!(b.get(j), Some(' ') | Some('\t')) {
                                j += 1;
                            }
                            continue;
                        }
                        text.push(b[j]);
                        if let Some(c) = b.get(j + 1) {
                            text.push(*c);
                        }
                        j += 2;
                        continue;
                    }
                    if b[j] == '"' {
                        break;
                    }
                    if b[j] == '\n' {
                        line += 1;
                    }
                    text.push(b[j]);
                    j += 1;
                }
                out.push((start_line, text));
                i = j + 1;
            }
            // 文字リテラル `'x'` は飛ばす——`'"'` を文字列の始まりと取り違えない
            '\'' if matches!(b.get(i + 2), Some('\'')) || matches!(b.get(i + 3), Some('\'')) => {
                i += 1;
                while i < b.len() && b[i] != '\'' {
                    if b[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// 画面に出る文字列を持つソース（一覧を書き写さない）。
fn sources_of_the_screen() -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(
                    p.strip_prefix(base)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    let mut out = Vec::new();
    for top in ["play", "screens", "iac"] {
        walk(&crate_src().join(top), &crate_src(), &mut out);
    }
    assert!(out.len() > 20, "走査が壊れている: {}", out.len());
    out
}

/// 字と字のあいだに空白が6個以上続いているか。先頭の空白は数えない（意図した字下げで始まることは在る）。
fn has_a_run_of_spaces(code: &str) -> bool {
    let b = code.as_bytes();
    let mut run = 0usize;
    let mut seen_non_space = false;
    for (i, c) in b.iter().enumerate() {
        if *c == b' ' {
            if seen_non_space {
                run += 1;
                // 後ろにも字が要る——行末に流れた空白は折り返しの跡ではない
                if run >= 6 && b[i + 1..].iter().any(|c| *c != b' ') {
                    return true;
                }
            }
        } else {
            seen_non_space = true;
            run = 0;
        }
    }
    false
}

// ══════════════════════════════════════════════════════════════
// E 節の中身が正本・純関数から出ること
// ══════════════════════════════════════════════════════════════

/// 観測値の文言は `observed` の純関数から取る（docs/30 §2.1）。
///
/// 純関数が在っても、画面へ繋がなければ何も出ない——`play/simulation/observed.rs` は純関数も番人も
/// 揃っていたのに画面が1つも呼ばず、`format!` を直書きしていた。直書きへ戻ると、文言を試すのにシムを
/// 走らせる必要が出て、数字の意味づけ（分子と分母・通算といま）が2箇所に散る。
#[test]
fn the_observed_lines_come_from_the_pure_functions() {
    // 節は `panels/left_input.rs`（docs/42 §2.8）。見出し「実測値」（docs/62 §2.2）の字面が、この番人と
    // `the_observed_panel_asks_the_sim_state_not_just_the_option` の探索キーなので、直すときは同時に直す
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/left_input.rs"))
        .expect("play/ui/panels/left_input.rs");
    let src = &src[..test_mod_at(&src)];
    let lines: Vec<&str> = src.lines().collect();
    let at = lines
        .iter()
        // 閉じ引用符まで含めない——見出しに括弧書きが付いて外れた
        .position(|l| l.contains("\"実測値"))
        .expect("OBSERVED が無い");
    let body: Vec<&str> = lines[at..(at + 110).min(lines.len())].to_vec();
    let joined = body.join("\n");

    for (needle, what) in [
        ("observed::Observed::of(", "観測値の取り出し"),
        ("observed::availability_line(", "可用性の行"),
        ("observed::latency_line(", "レイテンシの行"),
        ("observed::backlog_line(", "滞留の行"),
        ("observed::not_observed_line(", "未観測のときの行"),
    ] {
        assert!(
            joined.contains(needle),
            "{what}が `observed` の純関数を通っていない（`hud.rs` に直書きされている）"
        );
    }
    // 同じ数字を `format!` で組み立て直していない——純関数と直書きが両方在ると、片方だけ直して食い違う
    for stale in ["avail {avail", "p95 {p95", "avail: need >=", "p95: need <="] {
        assert!(
            !joined.contains(stale),
            "観測値の文言が `hud.rs` に直書きのまま残っている: {stale}"
        );
    }
}

/// 観測値を出すかは `SimState` の1本で決める（docs/30 §3.1）——`sim.is_some()` だけを見ていた頃、
/// 設定の誤りで tick を1回も回していないのに「可用性100%・p95 0ms」が緑で出ていた。
#[test]
fn the_observed_panel_asks_the_sim_state_not_just_the_option() {
    // 探索キーは上の番人と同じ（見出し「実測値」。直すときは同時に直す）
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/left_input.rs"))
        .expect("play/ui/panels/left_input.rs");
    let src = &src[..test_mod_at(&src)];
    // 行で切る——バイト位置で切ると日本語の途中で割れる
    let lines: Vec<&str> = src.lines().collect();
    let at = lines
        .iter()
        // 閉じ引用符まで含めない——見出しに括弧書きが付いて外れた
        .position(|l| l.contains("\"実測値"))
        .expect("OBSERVED が無い");
    // 窓は次の関数の頭まで——行数で切ると、節に行を足すたびに番人が「無い」と言い出す
    let end = lines[at..]
        .iter()
        .position(|l| l.starts_with("pub(crate) fn ") || l.starts_with("pub fn "))
        .map(|i| at + i)
        .unwrap_or(lines.len());
    let body: Vec<&str> = lines[at..end].to_vec();
    let joined = body.join("\n");

    // 関数名が在るだけでは足りない——観測値を読む行そのものが判断を通っていることを見る
    let summary = body
        .iter()
        .position(|l| l.contains("s.sim.summary()") && l.contains("let sum"))
        .expect("要約を読む行が無い");
    let guard = body[summary.saturating_sub(3)..summary].join("\n");
    assert!(
        guard.contains("has_observations()"),
        "要約を `SimState` の判断なしに読んでいる（嘘の緑が戻る）: {guard}"
    );
    // 理由も状態から取る——「走らせていない」と「止まっている」を同じ言葉にしない
    assert!(
        joined.contains("why_not()"),
        "出せない理由を状態から取っていない"
    );
    // 課金内訳も同じ判断を通る（片方だけ出ると食い違う）
    let bill = body
        .iter()
        .position(|l| l.contains("bill_lines("))
        .expect("課金内訳が無い");
    let before = body[bill.saturating_sub(4)..bill].join("\n");
    assert!(
        before.contains("has_observations()"),
        "課金内訳だけが古い判断を使っている"
    );
}

/// NETWORK 節は正本から再導出する（docs/37 §6）——作ったものを UI の一時状態で補完すると、正本に無い
/// （保存も書き出しもされない）部品が画面に出る。
#[test]
fn the_network_panel_never_shows_what_is_not_in_the_document() {
    let hud = inspector_src();
    let hud = &hud[..test_mod_at(&hud)];
    let at = hud
        .find("fn detail_network(")
        .expect("NETWORK 節を描く関数が無い");
    // 関数の閉じ括弧（列0の `}`）まで——次の `fn ` を探すと、関数の外まで拾う
    let body = &hud[at..];
    let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
    let body = &body[..end];
    // 描くのは渡された `NetworkView` だけ——押した意図を足して出さない
    assert!(
        !body.contains("PendingNetworkOp") && !body.contains("pending_network"),
        "答え待ちの操作を画面へ足している（正本に無いものが出る）"
    );
    // コメントを除いてから見る——説明文に `apply_network` と書いただけで落ちていた
    let code: String = body
        .lines()
        .map(|l| l.split_once("//").map_or(l, |(before, _)| before))
        .collect::<Vec<_>>()
        .join("\n");
    // `op` は返すだけ——ここで正本を触らない
    for forbidden in ["apply_network", "resources_mut", "document.as_mut"] {
        assert!(
            !code.contains(forbidden),
            "NETWORK 節が正本を触っている: {forbidden}"
        );
    }
}

/// 断られるかの判定は、本番と同じ関数を呼ぶ（docs/39 §4 の C）——別に引くと「赤いのに置ける／赤くない
/// のに断られる」が起きる。全マス走査はしない（docs/39 §4 の B は見送り）。
#[test]
fn the_refusal_preview_reads_the_same_judgement_as_the_real_one() {
    let src = std::fs::read_to_string(crate_src().join("play/placement/mod.rs"))
        .expect("play/placement/mod.rs");
    let src = &src[..test_mod_at(&src)];
    let at = src
        .find("pub fn watch_refused_cell(")
        .expect("赤い縁取りの判定が無い");
    let body = &src[at..];
    let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
    let body = &body[..end];
    // コメントを除いてから見る——説明文に関数名を書いただけで通らない
    let code: String = body
        .lines()
        .map(|l| l.split_once("//").map_or(l, |(b, _)| b))
        .collect::<Vec<_>>()
        .join("\n");
    for same in [
        "refuses_overlap(",
        "policy_refusal(",
        "placing_clash(",
        "drop_target(",
    ] {
        assert!(
            code.contains(same),
            "本番と別の判定を書いている（{same} を通らない）"
        );
    }
    // 1マスぶんだけ——全マスを回す形になっていないこと
    assert!(
        !code.contains("GRID_W") && !code.contains("for x in"),
        "全マスを走査している（docs/39 §4 の B は見送りと決めた）"
    );
}

/// 要素スキーマの1行が、画面に繋がっている（docs/38 段3）——純関数と番人だけ作って画面へ繋がない形を
/// docs/30 で踏んだ。薄字（`hint_for`）の中に入れない——欄幅200pxで折り返せず切れた（docs/38 §5.3）。
/// 欄の下に出す。
#[test]
fn the_element_shape_line_is_wired_to_the_screen() {
    // 欄は `panels/property_edit.rs`（docs/42 §2.11）
    let hud = inspector_src();
    let code: String = hud
        .lines()
        .map(|l| l.split_once("//").map_or(l, |(b, _)| b))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        code.contains("element_shape("),
        "要素スキーマの1行を画面で呼んでいない（純関数だけ在って見えない）"
    );
    // 薄字の中に混ぜない——`hint_for` の戻りへ足していないこと
    let edit = std::fs::read_to_string(crate_src().join("play/project/edit.rs"))
        .expect("play/project/edit.rs");
    let edit = &edit[..test_mod_at(&edit)];
    let at = edit.find("pub fn hint_for(").expect("hint_for が無い");
    let body = &edit[at..];
    let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
    assert!(
        !body[..end].contains("element_shape"),
        "薄字の中に形を混ぜている（欄幅で切れる）"
    );
}

/// 台数の由来が画面へ繋がっている（docs/43 段3）——「作った」と「見える」は別。
#[test]
fn the_origin_of_the_unit_range_is_wired_to_the_screen() {
    let perf = code_only(
        &std::fs::read_to_string(crate_src().join("play/ui/panels/inspector/performance.rs"))
            .expect("play/ui/panels/inspector/performance.rs"),
    );
    for want in ["range_line()", "start_line()", "policy_line("] {
        assert!(
            perf.contains(want),
            "⚠️ **PERFORMANCE 節が {want} を呼んでいない**——\
             由来の1つが画面から消える（3つは別の事実である）"
        );
    }
    // 戻した理由は要約に出さない——診断へ送ってある
    assert!(
        !perf.contains("fallback_line("),
        "⚠️ **要約に「戻した理由」まで出している**——同じ事実が診断と2箇所に出る"
    );
    let diag = code_only(
        &std::fs::read_to_string(crate_src().join("play/diagnostics/mod.rs"))
            .expect("play/diagnostics/mod.rs"),
    );
    assert!(
        diag.contains("fallback_line()"),
        "⚠️ **診断が「戻した理由」を出していない**——なぜカタログ既定なのかが読めない"
    );
    // 報告を渡している（画面で導出をやり直していない）
    let node = code_only(
        &std::fs::read_to_string(crate_src().join("play/ui/panels/inspector/node.rs"))
            .expect("play/ui/panels/inspector/node.rs"),
    );
    assert!(
        node.contains("derived_units"),
        "⚠️ **組み立て役が台数の報告を渡していない**——節は何も出せない"
    );
}

/// `LINK` の節は流量の判断を自分で書かない（docs/50 §4.1 B-5）——`edge_flows` は流量0を積まないので、
/// 直に `find` すると「走っていない」と「この線には流れていない」が同じ字になる。判断は
/// `inspector::edge_flow` の1本。
#[test]
fn the_link_panel_asks_one_function_what_the_flow_is() {
    let path = crate_src().join("play/ui/panels/inspector_edge.rs");
    let src = std::fs::read_to_string(&path).expect("inspector_edge.rs");
    let src = &src[..test_mod_at(src.as_str())];
    // コメントは見ない——なぜ直に読まないかの説明は残ってよい
    let code: String = src
        .lines()
        .map(|l| l.split_once("//").map_or(l, |(b, _)| b))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains("edge_flows") && !code.contains("blocked_flows"),
        "`LINK` の節が観測を直に読んでいる（流量0と未実行が混ざる）"
    );
    assert!(
        code.contains("inspector::edge_flow("),
        "`LINK` の節が `inspector::edge_flow` を通っていない"
    );
}

/// 利用率を数字で出す3箇所（右パネルの `負荷:`・軸ごとのミニバー・警報の原因）が、同じ純関数を通る
/// （docs/50 §4.2 判断3）——各自で `{:.0}%` と書くと、片方だけ直したとき警報が `1%` で右パネルが
/// `0.8%` になる。
#[test]
fn every_place_that_prints_a_utilization_asks_the_same_function() {
    for (file, what) in [
        ("play/ui/panels/inspector/node.rs", "右パネルの負荷"),
        (
            "play/ui/panels/inspector/performance.rs",
            "軸ごとのミニバー",
        ),
        ("play/simulation/alarm.rs", "警報の原因"),
    ] {
        let src = std::fs::read_to_string(crate_src().join(file)).expect(file);
        let code = code_only(&src[..test_mod_at(&src)]);
        assert!(
            code.contains("inspector::utilization("),
            "{what}（{file}）が利用率の純関数を通っていない"
        );
        // 自分で百分率を作っていない——作れる場所に書式が戻る
        assert!(
            !code.contains("utilization * 100.0") && !code.contains("u * 100.0"),
            "{what}（{file}）が自分で百分率を作っている"
        );
    }
}

/// 規則の事実が画面へ繋がっている（docs/56 §6・§7）——「作った」と「見える」は別
/// （撤去の報告で、`unwired_stale` を積むだけで `summarize` が読まなかった）。
#[test]
fn what_a_rule_says_about_itself_is_wired_to_the_screen() {
    let diag = code_only(
        &std::fs::read_to_string(crate_src().join("play/diagnostics/mod.rs"))
            .expect("play/diagnostics/mod.rs"),
    );
    assert!(
        diag.contains("rule::rule_problems("),
        "⚠️ **診断が規則の事実を読んでいない**——\
         何にも反応しない規則が盤面に建ったまま、画面には何も出ない"
    );
    // 呼ぶだけでなく、集める側から呼ばれていること（関数が浮いていない）
    assert!(
        diag.contains("from_rules(state"),
        "⚠️ **`from_rules` が `collect` から呼ばれていない**（純関数はあるが誰も呼ばない）"
    );
    let edit = code_only(
        &std::fs::read_to_string(crate_src().join("play/ui/panels/property_edit.rs"))
            .expect("play/ui/panels/property_edit.rs"),
    );
    assert!(
        edit.contains("rule::summarize_pattern("),
        "⚠️ **`EventPattern` の要約が画面に出ていない**——\
         生の JSON だけが並び、何に反応するのか読めない"
    );
    // ポリシー本文と同じ関数にしていない（docs/56 §7——文法が別物）
    assert!(
        edit.contains("policy::summarize("),
        "⚠️ **ポリシー本文の要約まで消えている**"
    );
}

/// `TransientUiReset` に足した器は、入り直しの試験世界（`tests/play_state_reset.rs`）にも登録する。
///
/// 試験世界は `PlayPlugin` を使わず、必要な器を手で並べている（あちらの登録し忘れも捕まえるため）。
/// その代償として、器を足して試験世界へ登録し忘れると `enter_sandbox` が `Resource does not exist` で
/// 落ちる（`SearchInput` で実際に落ちた）。`TransientUiReset` の各欄の型名が試験世界の `init_resource` に
/// 在ることを突き合わせる。件数は書かない（足すたびに書き換え忘れる）。
#[test]
fn the_reset_test_world_registers_every_transient() {
    let play = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    let at = play
        .find("pub struct TransientUiReset")
        .expect("TransientUiReset が無い");
    let fields = code_only(brace_body(&play[at..]));

    let world = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/play_state_reset.rs"),
    )
    .expect("play_state_reset.rs");

    let mut missing = Vec::new();
    for line in fields.lines() {
        // `pub name: ResMut<'w, some::path::Type>,` から `Type` だけを取る
        let Some(rest) = line.split_once("ResMut<'w,").map(|(_, r)| r) else {
            continue;
        };
        let ty = rest
            .trim()
            .trim_end_matches([',', '>', ' '])
            .rsplit("::")
            .next()
            .unwrap_or_default()
            .trim();
        assert!(!ty.is_empty(), "型名を取り出せなかった: {line}");
        if !world.contains(&format!("{ty}>()")) {
            missing.push(ty.to_owned());
        }
    }
    assert!(
        missing.is_empty(),
        "⛔ **入り直しの試験世界に登録されていない器がある**\
         （`enter_sandbox` が `Resource does not exist` で落ちる）: {missing:?}"
    );
}

// =============================================================================
// 処理能力の総覧（docs/66 §6・14c 段2）
// =============================================================================

/// 総覧の窓は並べるだけで、自分で数えない（docs/66 §4）。
///
/// 中身は `play::simulation::capacity::overview` が組み、窓は受け取ったものを並べる。窓が `tightest` や
/// `node_stats` を直接読み始めると、画面の数字とシムの数字が食い違う。逆向きも見る——組み立てる側が
/// egui を知ると、ゲームを起動しないと確かめられない。
#[test]
fn the_capacity_window_only_shows_what_the_pure_function_built() {
    let ui = code_only(
        &std::fs::read_to_string(crate_src().join("play/ui/windows/capacity.rs")).unwrap(),
    );
    for banned in [
        "effective_resources",
        "tightest",
        "node_stats",
        "job_overflow",
        "job_flows",
        "utilization",
    ] {
        assert!(
            !ui.contains(banned),
            "⛔ **窓が `{banned}` を直に読んでいる**——**数えるのは `capacity::overview` の仕事**"
        );
    }
    let pure = code_only(
        &std::fs::read_to_string(crate_src().join("play/simulation/capacity.rs")).unwrap(),
    );
    assert!(
        !pure.contains("egui"),
        "⛔ **組み立てる側が egui を知っている**——**起動しないと確かめられなくなる**"
    );
}

/// 一覧の行の呼び名は1箇所で組む（docs/50 §3.1）。
///
/// 同じ建物が警報では `ec2 t3.micro`、処理能力の総覧では `Instance1` と出ていた——どちらも押すとその
/// 建物を選ぶ行なのに、別の建物に見える。探すための一覧（警報と総覧）は
/// `play::placement::naming::building` を通し、自分で型を綴らない（`service.variant`）。
/// インスペクタは選んだ1棟の詳細なので対象外。
#[test]
fn the_lists_that_jump_to_a_building_share_one_name() {
    for file in ["play/simulation/alarm.rs", "play/simulation/capacity.rs"] {
        let src = code_only(&std::fs::read_to_string(crate_src().join(file)).unwrap());
        assert!(
            src.contains("naming::building("),
            "⛔ **{file} が呼び名を自前で持っている**——**`naming::building` を通すこと**"
        );
        assert!(
            !src.contains("service.variant"),
            "⛔ **{file} が型を綴っている**——**綴る場所は `naming.rs` の1箇所**"
        );
    }
}

/// 宣言した診断コードには、作る側が居る（docs/62 §2.3）。
///
/// `PublicAccessOpen` は宣言と網羅 `match` の腕にしか無く、一度も作られていなかった——在ると思って
/// 探す人が出る（文書の表にも載る）。`diagnostics/mod.rs` から宣言と分類の `match` を取り除き、残りに
/// 全部の腕が出てくることを見る（分類の関数は腕を全部並べるので、数えると「作られている」と誤読する）。
/// わざと作らないものは理由つきで除く——理由の無い除外は、この番人を飾りにする。
#[test]
fn every_diagnostic_code_has_a_producer() {
    /// 作らないと決めたもの。足すときは理由も書く。
    const ON_PURPOSE: [(&str, &str); 1] = [(
        "NotConnected",
        "サンドボックスでは置いた直後に必ず増え、診断一覧をノイズにする\
         （docs/50 §4.2.3）。代わりに黄バッジと配線ハンドルで伝える",
    )];
    /// まだ作っていないもの（docs/62 §2.4）——器は在るのに `Diagnostic` へ変える一手が無い。
    ///
    /// ちょうど一致を求める——増えても減っても鳴るので、負債が静かに育たず、直したら必ず気づく。
    const NOT_YET: [&str; 3] = [
        // 器: `ReservationReport`——アカウント枠を超えた宣言
        "ReservationOverAccount",
        // 器: `ExportReport::blocks_activation`
        "ActivationBlocked",
        // 器: `inspector::missing_required`
        "MissingRequired",
    ];
    /// 腕を全部並べる「分類」の関数——ここに在っても作られたことにならない。
    const CLASSIFIERS: [&str; 4] = [
        "severity",
        "override_entry",
        "remove_entry",
        "blocks_export",
    ];

    // `#[cfg(test)]` の中は数えない——試験は見本として全部の腕を並べるので、切らないと生産者を消しても鳴らない
    let whole = std::fs::read_to_string(crate_src().join("play/diagnostics/mod.rs")).unwrap();
    let src = code_only(&whole[..test_mod_at(&whole)]);

    // 宣言の本文（腕の名前の出どころ）を切り出す
    let at = src
        .find("pub enum DiagnosticCode")
        .expect("DiagnosticCode の宣言が無い");
    let open = src[at..].find('{').expect("宣言の本文が無い");
    let decl = brace_body(&src[at + open..]).to_owned();
    let variants: Vec<String> = decl
        .lines()
        .map(|l| l.trim().trim_end_matches(',').to_owned())
        .filter(|l| {
            !l.is_empty()
                && l.chars().next().is_some_and(char::is_uppercase)
                && l.chars().all(|c| c.is_alphanumeric())
        })
        .collect();
    assert!(
        variants.len() > 10,
        "腕を取り出せていない（{}件）: {variants:?}",
        variants.len()
    );

    // 本体が在るだけでは「作られている」に数えない——`collect` から呼び出しを1行消すと、診断は出ないのに
    // 番人は緑だった。`diagnostics/mod.rs` の生産者は、すべて `collect` から呼ばれることを先に求める
    {
        let collect_body = function_body(&src, "collect").expect("collect が無い");
        let defined: Vec<String> = src
            .lines()
            .filter_map(|l| l.strip_prefix("fn from_"))
            .filter_map(|l| l.split('(').next())
            .map(|n| format!("from_{n}"))
            .collect();
        assert!(
            defined.len() > 5,
            "生産者を取り出せていない（{}件）: {defined:?}",
            defined.len()
        );
        let orphans: Vec<&String> = defined
            .iter()
            .filter(|f| !collect_body.contains(&format!("{f}(")))
            .collect();
        assert!(
            orphans.is_empty(),
            "⛔ **`collect` から呼ばれていない生産者が在る**——\
             **本体は在るのに診断は出ない**: {orphans:?}"
        );
    }

    // 宣言と分類を取り除いた残り——ここに出てくれば「作られている」
    let mut rest = src.replacen(&decl, "", 1);
    for f in CLASSIFIERS {
        let body = function_body(&src, f).unwrap_or_else(|| panic!("{f} が無い"));
        rest = rest.replacen(&body, "", 1);
    }
    // `diagnostics/mod.rs` の外で作られるものも在る（1ファイルだけ見ると誤って「作られていない」と言う）。
    // 試験モジュールは切る（見本として腕を並べるだけ）
    visit_rs(&crate_src(), &mut |path, text| {
        if path.ends_with("play/diagnostics/mod.rs") {
            return;
        }
        rest.push_str(&code_only(&text[..test_mod_at(text)]));
    });

    let mut never_made = Vec::new();
    for v in &variants {
        if ON_PURPOSE.iter().any(|(name, _)| name == v) {
            continue;
        }
        if !rest.contains(&format!("DiagnosticCode::{v}")) {
            never_made.push(v.clone());
        }
    }
    never_made.sort();
    let mut expected: Vec<String> = NOT_YET.iter().map(|s| (*s).to_owned()).collect();
    expected.sort();
    // ちょうど一致を求める——増えたら新しい穴、減ったら一覧が古い。`is_empty()` にすると、既知の負債で
    // 永久に赤くなり、番人ごと無効化される
    assert_eq!(
        never_made, expected,
        "⛔ **宣言だけで一度も作られない診断コードの一覧が変わった**\
         ——**作る側を足したなら `NOT_YET` から外し、増えたなら理由を書いて足すこと**\
         （docs/62 §2.4）"
    );
}

/// 添字は初期化のところで止める（docs/66 の決めること3・14c 段1-A）。
///
/// `Job` の宛先は3つの器に分かれている——RON は添字（`JobSpec`）／実行は `NodeId`（`ResolvedJob`）／
/// 正本は `LogicalId`（`ProjectJob`）。型を分けても、走行のところで `jobs_by_index()` を呼べば添字が
/// 戻り、1棟撤去しただけでジョブが別の建物を指す。
///
/// | `jobs_by_index` を呼んでよい場所 | `play/project/initial.rs`（ミッションを読んだときだけ）と定義の `play/design/jobs.rs` |
/// |---|---|
/// | 走行は毎回解き直す | `play/simulation/run.rs` が `jobs::resolve` を通ること |
#[test]
fn the_index_of_a_job_never_reaches_the_run() {
    let mut offenders = Vec::new();
    visit_rs(&crate_src(), &mut |path, text| {
        if path.ends_with("play/project/initial.rs") || path.ends_with("play/design/jobs.rs") {
            return;
        }
        if code_only(text).contains("jobs_by_index(") {
            offenders.push(path.display().to_string());
        }
    });
    assert!(
        offenders.is_empty(),
        "⛔ **添字が初期化の外へ出ている**——**走行の宛先は `LogicalId` から解くこと**: {offenders:?}"
    );

    let run =
        code_only(&std::fs::read_to_string(crate_src().join("play/simulation/run.rs")).unwrap());
    assert!(
        run.contains("jobs::resolve("),
        "⛔ **走行がジョブを解き直していない**——**`NodeId` を覚えると、撤去と配置で別の建物を指す**"
    );
}

// =============================================================================
// 負荷の窓（docs/66 の決めること8・9・14c 段1-B）
// =============================================================================

/// 入口の量（`Node.traffic`）を書くのは `play/project/mod.rs` の Mutation API だけ
/// （docs/59 §18.7・docs/66 の決めること8）。
///
/// 書き込みの境界なので、全ファイルを走査する番人として残す（docs/71 R3-1 の決定）——
/// `project::apply_traffic` は `graph.set_traffic` を1行呼ぶだけで、直に書いても振る舞いは同じになり、
/// 試験では見分けられない。負荷の窓・SIMULATION の欄が直に書き始めると、原子性（1つでも通らなければ
/// 1つも当てない）が窓の書き順に化ける。振る舞いの側（全部か無しか・倍率も当たる）は `tests/hud_load.rs`
/// が見る（docs/71 R3-2 まとまり F5 で `the_load_window_does_not_write_the_board` から切り出した）。
#[test]
fn only_the_project_writes_the_entrance_rps() {
    // 盤面になる前のグラフを組むところ（保存からの復元）だけは許す
    const ALLOWED: [&str; 2] = ["play/project/mod.rs", "persistence/sandbox.rs"];
    let mut writers = Vec::new();
    let mut offenders = Vec::new();
    visit_rs(&crate_src(), &mut |path, text| {
        if !code_only(&text[..test_mod_at(text)]).contains("set_traffic(") {
            return;
        }
        let shown = path.display().to_string();
        if ALLOWED.iter().any(|a| path.ends_with(a)) {
            writers.push(shown);
        } else {
            offenders.push(shown);
        }
    });
    assert!(
        writers.iter().any(|w| w.ends_with("play/project/mod.rs")),
        "⚠️ **Mutation API が入口を書いていない**——番人が対象を見失っている: {writers:?}"
    );
    assert!(
        offenders.is_empty(),
        "⛔ **入口の量を `play/project/mod.rs` の外で書いている**——\
         **`project::apply_traffic` を通すこと**: {offenders:?}"
    );
}

/// 負荷の検証（`play/design/load.rs`）は egui を知らない——知ると、起動しないと確かめられなくなる。
///
/// 依存の向きの番人として残す（docs/71 R3-1 の決定。まとまり F5 で
/// `the_load_window_does_not_write_the_board` から切り出した）。
#[test]
fn the_load_rules_do_not_know_egui() {
    let pure =
        code_only(&std::fs::read_to_string(crate_src().join("play/design/load.rs")).unwrap());
    assert!(
        pure.contains("pub fn settle("),
        "⚠️ **検証の関数を見失っている**——番人が対象を見失っている"
    );
    assert!(
        !pure.contains("egui"),
        "⛔ **検証する側が egui を知っている**——**起動しないと確かめられなくなる**"
    );
}

/// 「倍率を効かせない」の判断は `load::effective` の1本（docs/66 の決めること4・9）。
///
/// 走行と絵が別々に「サンドボックスなら」を書くと、「絵は倍率こみ・走行は等倍」がありうる。いまの
/// 2箇所（走行・需要カーブ）が同じ判断を通ることは `tests/hud_load.rs` が振る舞いで見る。ここは
/// 3箇所目の判断が生まれた時点で鳴らすために残す（まとまり F5 で
/// `the_load_scale_only_bites_in_the_sandbox` から切り出した）。
#[test]
fn only_load_effective_turns_the_scale_off() {
    let mut offenders = Vec::new();
    let mut owner = false;
    visit_rs(&crate_src(), &mut |path, text| {
        if !code_only(&text[..test_mod_at(text)]).contains("LoadScale::none()") {
            return;
        }
        if path.ends_with("play/design/load.rs") {
            owner = true;
        } else {
            offenders.push(path.display().to_string());
        }
    });
    assert!(
        owner,
        "⚠️ **`load::effective` が等倍へ倒していない**——番人が対象を見失っている"
    );
    assert!(
        offenders.is_empty(),
        "⛔ **「倍率を効かせない」の判断が増えている**——\
         **`load::effective` の1本に寄せること**: {offenders:?}"
    );
}

/// 入口の rps の正本は1つだけ（docs/66 の決めること8・2026-09-04 利用者指摘）。
///
/// 入口の rps は `sim_core::Node.traffic` が持ち、保存の対象でもある。窓のために `LoadSetting.entries`
/// のような器を作ると、同じ値を2つが持つ（開発規約「状態は持ち主を1つ」。実際に作りかけた）。
/// `Resource` を導出する型が `sim_core::TrafficSource` を抱えていないことを見る。打ちかけ（`LoadDraft`）は
/// 字で、当てたいもの（`Settled`）は `Resource` ではない——どちらも持ち主にならない。
#[test]
fn the_entrance_rps_has_one_owner() {
    let mut offenders = Vec::new();
    visit_rs(&crate_src(), &mut |path, text| {
        let code = code_only(&text[..test_mod_at(text)]);
        for decl in declarations_deriving_resource(&code) {
            if decl.contains("TrafficSource") {
                offenders.push(format!("{}: {}", path.display(), decl.trim()));
            }
        }
    });
    assert!(
        offenders.is_empty(),
        "⛔ **入口の rps を持つ器が増えている**——**正本は `Graph::Node.traffic` だけ**: {offenders:?}"
    );
}

/// `Resource` を導出している型の宣言本体（波括弧でもタプルでも取る）。`#[derive(...)]` の中に
/// `Resource` が在るものだけを見る——型名に `Resource` を含むだけのもの（`PendingRemoveResource`）は拾わない。
fn declarations_deriving_resource(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = code[from..].find("#[derive(") {
        let at = from + rel;
        let Some(close) = code[at..].find(")]") else {
            break;
        };
        let close = at + close + 2;
        let derives = &code[at..close];
        from = close;
        if !derives.contains("Resource") {
            continue;
        }
        let rest = &code[close..];
        let brace = rest.find('{');
        let semi = rest.find(';');
        let decl = match (brace, semi) {
            // 波括弧の型——本体を取る
            (Some(b), s) if s.is_none_or(|s| b < s) => brace_body(&rest[b..]).to_string(),
            // タプル型・型別名——`;` まで
            (_, Some(s)) => rest[..s].to_string(),
            _ => continue,
        };
        out.push(decl);
    }
    out
}

/// 総覧は台数を数に入れる（docs/66 受入4）。
///
/// elastic（ASG／Fargate）は複数台で捌くので、1台ぶんで出すと `min 2 / max 10` の構成が実際の
/// 1/2〜1/10 に見える。上限も台数も `sim_core::design_capacity` の1本から出し、画面が `elastic` /
/// `min_units` / `start_units` を読み始めたら鳴る。
#[test]
fn the_capacity_overview_counts_the_units() {
    let pure = code_only(
        &std::fs::read_to_string(crate_src().join("play/simulation/capacity.rs")).unwrap(),
    );
    assert!(
        pure.contains("design_capacity("),
        "⛔ **総覧が台数こみの上限を通っていない**——**elastic が1台ぶんで出る**"
    );
    for banned in [
        ".elastic",
        "min_units",
        "max_units",
        "start_units",
        "effective_resources(",
    ] {
        assert!(
            !pure.contains(banned),
            "⛔ **画面が台数・容量の規則を綴り直している**（`{banned}`）——\
             **`sim_core::design_capacity` の1本を通すこと**"
        );
    }
    // シム側も同じ選び方を通ることは、振る舞いの試験
    // `capacity_sim::the_overview_and_the_simulation_grow_to_the_same_limit`（play_ui）が見る
    // （docs/71 R3-1・S5 で置き換え。シムのファイル分割で字面の検査が外れるため）
}

/// 「書き出せません」の見出しは1本から出す（docs/62 §2.4 の修正）。
///
/// 窓（`play/ui/windows/export.rs`）と左パネルの診断が同じ状態について別の字を出すと、片方だけ直した日に
/// 食い違う。判定も同じ——診断が `secrets_dropped` を自分で数え始めると、窓が「書き出せません」で
/// 診断が沈黙する状態が作れる。
#[test]
fn the_reason_the_export_is_blocked_is_spelled_once() {
    let window =
        code_only(&std::fs::read_to_string(crate_src().join("play/ui/windows/export.rs")).unwrap());
    // 見出しの綴りは `ExportBlock::line` の中だけ
    let line = function_body(&window, "line").expect("⛔ **`ExportBlock::line` が無い**");
    for word in ["秘密の本文を", "セーブに入れなかった値が"] {
        assert_eq!(
            window.matches(word).count(),
            line.matches(word).count(),
            "⛔ **見出しを `ExportBlock::line` の外でも綴っている**（`{word}`）"
        );
    }
    // 診断は判定も文言も借りる——自分で数えない
    let diag =
        code_only(&std::fs::read_to_string(crate_src().join("play/diagnostics/mod.rs")).unwrap());
    assert!(
        diag.contains("ui::windows::export::blocking_export("),
        "⛔ **診断が書き出しの止め判定を通っていない**——**「書き出せます」しか出ない状態へ戻る**"
    );
    for banned in [
        "secrets_dropped",
        "redact::blocks_export",
        "losses.blocks_export",
    ] {
        assert!(
            !diag.contains(banned),
            "⛔ **診断が止め判定を書き直している**（`{banned}`）——**窓と食い違う**"
        );
    }
    // 毎フレーム走るので、テンプレートを組む道は通らない
    let body = function_body(&diag, "from_export").expect("⛔ **`from_export` が無い**");
    assert!(
        !body.contains("readiness("),
        "⛔ **診断が `readiness()` を呼んでいる**——**毎フレーム `preflight` がテンプレートを組む**"
    );
}
