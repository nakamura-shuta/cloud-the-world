//! 配線の可否を文言でも出す（カーソル脇の小さな札）。
//!
//! 色だけでは意味を常時確かめられない（色覚の差もあり、覚えていないと「なぜ繋がらないのか」が
//! 分からない。docs/14）。
//!
//! 判定は読む側が取り出して消す——書く側の先頭で消す形は、早期 return が1つ増えるだけで
//! 前フレームの判定が残る（掴んでいないのに `CONNECT` が出たままになる）。

use bevy_egui::egui;

use crate::play::input::wiring::LinkHint;

/// カーソルの脇へ判定の札を出す。判定は取り出して消す（1フレームより長く残らない）。
pub(crate) fn tooltip(ctx: &egui::Context, hint: &mut LinkHint) {
    if let Some(action) = crate::play::input::wiring::take_hint(hint)
        && let Some(at) = ctx.pointer_latest_pos()
    {
        let [r, g, b] = action.rgb();
        let color =
            egui::Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
        egui::Area::new("link_hint".into())
            .order(egui::Order::Tooltip)
            .fixed_pos(at + egui::vec2(16.0, 16.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.colored_label(color, action.label());
                    ui.weak(action.hint());
                });
            });
    }
}
