//! 画面の文字の色（2026-08-19 実機指摘「文字の色が暗すぎてみにくい」）。
//!
//! egui 既定の暗色テーマは、背景 `gray(27)` に対して本文 `gray(140)` が約 4.2:1、
//! 弱い字（`ui.weak`・`gray(140) × 0.6`）が約 2.0:1 で、WCAG の下限（4.5:1）を大きく割る。
//! 弱い字は注記や論理IDなど多くの箇所で使う。
//!
//! - 上げるが、強調・本文・弱い字の3段は残す——「いま効いている値」と「注記」を
//!   見分けるために要る（docs/14 UI/UX⑤）。潰すと全プロパティが同じ密度で並ぶ。
//! - 比は番人が WCAG の式で計算して見張る（`tests/theme.rs`）。実機の目視に頼らない。

use bevy_egui::egui::{Color32, Visuals};

/// 本文の色。背景 `gray(27)` に対して約 8.6:1。
const TEXT: Color32 = Color32::from_gray(190);
/// ボタン等の文字。本文より少し明るくし、触れるものであることを示す。
const BUTTON_TEXT: Color32 = Color32::from_gray(215);
/// 弱い字の濃さ（`weak_text_color = text_color × これ`）。既定 0.6 から上げた。
/// `190 × 0.78 ≒ 148` で約 5.1:1、本文（190）とは 42 の差が残るので階層は読める。
const WEAK_ALPHA: f32 = 0.78;

/// 文字が切れない・重ならないと見なせる幅（保守的な見積り。試験と番人が使う）。
///
/// 全角は半角の2倍で数え、半角1字を `half_width_px` として実測より広く見る
/// ——狭く見ると、試験が通ったのに画面では切れる。同梱フォント（`PixelMplus12`）は等幅。
/// 左パネルと囲いの名札で共有する（docs/71 R8-2）。
pub fn wide_guess(text: &str, half_width_px: f32) -> f32 {
    let units: f32 = text
        .chars()
        .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
        .sum();
    units * half_width_px
}

/// 左パネルの字の、半角1字の見積り（[`wide_guess`] に渡す）
pub const PANEL_HALF_WIDTH_PX: f32 = 6.5;

/// 盤面の囲いの名札の、半角1字の見積り（[`wide_guess`] に渡す）
pub const BOARD_LABEL_HALF_WIDTH_PX: f32 = 7.5;

/// この画面の暗色テーマ（純関数）。
///
/// `egui::Visuals::dark()` を土台に文字の色だけ差し替える——枠・影・選択色まで自作すると、
/// egui の更新のたびに追随が要る。
pub fn visuals() -> Visuals {
    let mut v = Visuals::dark();
    // 本文（`noninteractive` の前景が egui の言う「通常の文字色」）
    v.widgets.noninteractive.fg_stroke.color = TEXT;
    // 押せる字が本文より暗いと、死んでいるように見える
    v.widgets.inactive.fg_stroke.color = BUTTON_TEXT;
    v.weak_text_alpha = WEAK_ALPHA;
    v
}

/// WCAG 2.1 のコントラスト比（純関数。番人が数で見るために持つ）。
/// 1.0（同じ色）〜 21.0（黒と白）。
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (x, y) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if x >= y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

/// 相対輝度（WCAG 2.1）。sRGB を線形へ戻してから重みを掛ける。
fn relative_luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 計算そのものを既知の2組で確かめる。
    #[test]
    fn the_ratio_matches_the_two_values_everybody_knows() {
        let bw = contrast_ratio(Color32::BLACK, Color32::WHITE);
        assert!((bw - 21.0).abs() < 0.01, "{bw}");
        let same = contrast_ratio(TEXT, TEXT);
        assert!((same - 1.0).abs() < 0.001, "{same}");
    }
}
