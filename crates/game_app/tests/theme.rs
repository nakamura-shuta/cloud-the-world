//! 画面の文字が読める明るさか。
//!
//! 「明るくした」で終わらせず、WCAG の比を数で見る（実機の目視に頼ると、次に色を触ったとき
//! 同じ指摘がもう一度出る）。
//!
//! # 実測（背景 `#1B1B1B`・2026-08-19）
//!
//! | | 既定 | いま |
//! |---|---|---|
//! | 本文 | `140` = 5.12:1 | `190` = 9.27:1 |
//! | 弱い字 | **`84` = 2.27:1** | `148` = 5.68:1 |
//! | 押せる字 | `180` = 8.31:1 | `215` = 11.97:1 |
//! | 強調 | `255` = 17.22:1 | 変えていない |
//!
//! 弱い字だけが下限（4.5:1）を割っていた。

use bevy_egui::egui::{Color32, Visuals};
use game_app::play::ui::theme::{contrast_ratio, visuals};

/// WCAG 2.1 の下限（通常の文字）。
const MIN_RATIO: f32 = 4.5;

/// パネルの地の色（`Visuals::window_fill`）。
fn background(v: &Visuals) -> Color32 {
    v.window_fill
}

/// 3段とも読める明るさが在る（docs/14 UI/UX⑤）。
///
/// 弱い字を落としてはいけない——注記も、右パネルの論理IDも、ここに載る。
#[test]
fn every_kind_of_text_is_readable_against_the_panel() {
    let v = visuals();
    let bg = background(&v);
    for (what, fg) in [
        ("本文", v.text_color()),
        ("弱い字", v.weak_text_color()),
        ("強調", v.strong_text_color()),
        ("押せる字", v.widgets.inactive.fg_stroke.color),
    ] {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= MIN_RATIO,
            "⚠️ **{what}が暗すぎる**: {ratio:.2}:1（{MIN_RATIO}:1 以上が要る・{fg:?} 対 {bg:?}）"
        );
    }
}

/// 既定より本当に良くなっている（既定の弱い字は約 2:1 で、下限の半分以下だった）。
#[test]
fn the_defaults_really_were_below_the_line() {
    let d = Visuals::dark();
    let bg = background(&d);
    let before = contrast_ratio(d.weak_text_color(), bg);
    assert!(
        before < MIN_RATIO,
        "⚠️ **既定でも足りていたことになる**（{before:.2}:1）——\
         それならこのテーマは要らない"
    );
    let after = contrast_ratio(visuals().weak_text_color(), bg);
    assert!(
        after > before,
        "⚠️ **明るくなっていない**（{before:.2}:1 → {after:.2}:1）"
    );
}

/// 3段の階層は潰さない（docs/14 UI/UX⑤）。
///
/// 全部を白にすると、プロパティが同じ密度で並び、「いま効いている値」と「注記」が
/// 見分けられなくなる。
#[test]
fn the_three_levels_are_still_told_apart() {
    let v = visuals();
    let bg = background(&v);
    let (weak, text, strong) = (
        contrast_ratio(v.weak_text_color(), bg),
        contrast_ratio(v.text_color(), bg),
        contrast_ratio(v.strong_text_color(), bg),
    );
    assert!(
        weak < text && text < strong,
        "⚠️ **階層が潰れている**: 弱 {weak:.2} / 本文 {text:.2} / 強調 {strong:.2}"
    );
    // 差が小さすぎても意味が無い——並べたときに読み分けられること
    assert!(
        text / weak >= 1.2,
        "⚠️ **弱い字と本文が近すぎる**: {weak:.2} 対 {text:.2}"
    );
}

/// 計算が WCAG のとおり（番人自身が壊れていないこと）。
#[test]
fn the_ratio_itself_is_computed_the_way_wcag_says() {
    // 黒と白は 21:1
    assert!((contrast_ratio(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
    // 向きに依らない
    let (a, b) = (Color32::from_gray(190), Color32::from_gray(27));
    assert!((contrast_ratio(a, b) - contrast_ratio(b, a)).abs() < 0.001);
    // 明るくすれば必ず上がる（暗い背景に対して）
    assert!(
        contrast_ratio(Color32::from_gray(200), b) > contrast_ratio(Color32::from_gray(150), b)
    );
}

/// 決めた色が画面に当たっている。
///
/// 純関数と番人だけ作って画面へ繋がない形を何度も踏んでいる（docs/38・docs/30）。
/// 色は特に気付きにくい——落としても何も壊れず、ただ暗いまま。
#[test]
fn the_colours_are_actually_applied_to_the_screen() {
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/screens/mod.rs"),
    )
    .expect("screens/mod.rs");
    assert!(
        src.contains("set_visuals(crate::play::ui::theme::visuals())"),
        "⚠️ **決めた色を当てていない**——純関数は在るが、画面は既定のまま"
    );
    // 登録まで見る——関数が在っても、システムに載っていなければ1度も走らない
    assert!(
        src.contains("install_ui_theme"),
        "⚠️ **色を当てるシステムが登録されていない**"
    );
    let at = src.find("add_systems").expect("システムの登録が在る");
    let block = &src[at..(at + 200).min(src.len())];
    assert!(
        block.contains("install_ui_theme"),
        "⚠️ **`add_systems` に載っていない**（関数は在るが誰も呼ばない）: {block}"
    );
}

// =============================================================================
// 字幅の見積り（試験と番人が使う。docs/71 R8-2 で1本にした）
// =============================================================================

/// 全角は半角の2倍で数え、半角1字を渡した幅で見る。
///
/// 見積りが狭いと、試験が通ったのに画面では切れる・重なる。数え方を1本にしたので、
/// 左パネル・パレット・囲いの名札の試験は、すべてここに乗っている
#[test]
fn the_width_guess_counts_wide_characters_twice() {
    use game_app::play::ui::theme::wide_guess;
    assert_eq!(wide_guess("ab", 7.0), 14.0, "半角2字");
    assert_eq!(wide_guess("あ", 7.0), 14.0, "全角1字は半角2字ぶん");
    assert_eq!(wide_guess("DBへ", 6.5), 26.0, "混ざっていても1字ずつ数える");
    assert_eq!(wide_guess("", 7.5), 0.0);
}
