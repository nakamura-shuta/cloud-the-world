//! 診断表示の色（docs/24 §8）。severity → 見た目の対応を1か所で持つ。
//!
//! - レンダラと別のモジュールにしてあるのは、番人 `the_diagnostic_colors_come_from_one_token`
//!   （`tests/architecture/ui.rs`）が「レンダラに `from_rgb` が現れない」だけを見れば済むようにするため。
//!   同じモジュールに置くと、トークンの隣に手書きの色を足す実装が通る。
//! - 集めるのは診断の色だけ。建物・盤面の状態色、グラフ、予算やメーターの色、受け皿、ヒント色、
//!   パネルの背景は持ってこない——severity の3段に潰すと情報が減る。番人の範囲を広げないのも同じ理由
//!   （アートの変更のたびに誤検知して緩められ、結局守らなくなる）。

use bevy_egui::egui;

use crate::play::diagnostics::Severity;

/// 診断1件の見た目。色を主張するか、しないかの2択。
///
/// 太さ・字下げ・アイコンを足すならここへ（呼ぶ側で足すと、同じ重さの診断が枠ごとに違って見える）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticStyle {
    /// 色を主張する（`Blocking` の赤・`Affects` の橙）
    Colored(egui::Color32),
    /// 色を足さない（`ui.weak` 相当）
    Weak,
}

impl DiagnosticStyle {
    /// 重さから引く（docs/24 §8 の対応表）。診断の色を決める場所はここだけ。
    ///
    /// 腕をまとめない——`_ =>` で畳むと、severity を足したときに見た目を決めないまま既定へ倒れる。
    pub fn of(severity: Severity) -> Self {
        match severity {
            // 構成エラー・取り込み/書き出しの失敗がいま使っている赤（それらを診断へ移すのは docs/24 段5）
            Severity::Blocking => Self::Colored(egui::Color32::from_rgb(220, 90, 90)),
            // 旧 `ui::windows::import::RESERVATION_COLOR`。橙系のうち名前と理由を持っていた唯一の定数を採った
            // （出現数では選んでいない）。理由つきで決めた場所が1か所在ることに価値がある
            Severity::Affects => Self::Colored(egui::Color32::from_rgb(220, 170, 90)),
            // 知っておくだけのものに警告色を使わない——使うと `Affects` が薄まる
            Severity::Info => Self::Weak,
        }
    }

    /// 1行描く。呼ぶ側で `Colored` / `Weak` を場合分けしない——外へ出すと、
    /// 枠ごとに違う描き方をする実装がレンダラ側に書ける。
    pub fn label(self, ui: &mut egui::Ui, text: &str) {
        match self {
            Self::Colored(color) => {
                ui.colored_label(color, text);
            }
            Self::Weak => {
                ui.weak(text);
            }
        }
    }
}
