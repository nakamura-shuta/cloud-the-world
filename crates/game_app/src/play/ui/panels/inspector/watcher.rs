//! 見張るものの節（docs/68 §2 ⑥）。`node.rs` は薄い組み立て役に保つので1節1ファイル（docs/42 §2.14）。

use bevy_egui::egui;

/// 見張るものの節（docs/68 §2 ⑥）。組むのは [`crate::play::ui::watcher::watcher_view`] の1本で、
/// ここは描くだけ（egui の中で数字を作ると、起動しないと確かめられない）。
pub(crate) fn detail_watcher(ui: &mut egui::Ui, v: &crate::play::ui::watcher::WatcherView) {
    use crate::play::ui::watcher::{StateLabel, TargetLabel, Watching};
    egui::CollapsingHeader::new("見張るもの")
        .id_salt("sec_watcher")
        .default_open(true)
        .show(ui, |ui| {
            // 何を見張っているか——既定へ倒さない（「決めていない」と「門を見張っている」は別）。
            // 決まっているときは言わない——同じ「見張る原因」が下の「プロパティ」（編集できる正本の欄）
            // にも出て、2つ並ぶとどちらを直すか分からない。まだ決まっていないときだけ直し方を言う
            match &v.watching {
                Watching::Decided(_) => {}
                Watching::Unset => {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 180, 90),
                        "⚠ 何を見張るか決めていません",
                    );
                    ui.label("下の「プロパティ」を開き、「見張る原因」の欄に入れます");
                    ui.label(format!("入れる値: {}", crate::play::ui::watcher::choices()));
                }
                Watching::Unknown(name) => {
                    // 「決めていません」で済ませない——値は入っている（実 AWS の名前 `Errors` など）
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 180, 90),
                        format!("⚠ 「{name}」はこのゲームが見張れる原因ではありません"),
                    );
                    ui.label("下の「プロパティ」の「見張る原因」の欄を、次のどれかに変えます");
                    ui.label(format!("入れる値: {}", crate::play::ui::watcher::choices()));
                }
            }
            ui.label(format!(
                "地域: {}",
                v.region.as_deref().unwrap_or("（既定）")
            ));
            // 未実行を OK と混ぜない（2026-09-08 利用者指定）——まだ評価していないものを正常と断定しない
            let color = match v.state {
                StateLabel::NotEvaluated => egui::Color32::GRAY,
                StateLabel::Ok => egui::Color32::from_rgb(120, 200, 120),
                StateLabel::Alarm => egui::Color32::from_rgb(255, 140, 60),
            };
            ui.horizontal(|ui| {
                ui.label("状態:");
                ui.colored_label(color, v.state.text());
            });
            ui.label(format!("届け先: {}", v.target.text()));
            // 「置いても何も起きない建物」を分ける1行（docs/68 §2 ①。負荷は 0.004% で読めない）。
            // `0 回` も出す——「まだ鳴っていない」と「表示が無い」を混ぜない
            ui.label(format!("これまで {} 回鳴りました", v.fired));
            // 「対象外」だけは、なぜかを添える（無いと「書いたのに何も起きない」と読まれる。docs/68 §2 ⑦）
            if matches!(v.target, TargetLabel::OutOfScope) {
                ui.label("※ この設定は保持されますが、現在のシミュレーションには反映されません");
            }
        });
}

/// 警報イベントを受けている建物の節（docs/68 §2 ①「警報イベントを処理したことを表示する」）。
///
/// 流量を数え直したものではなく、出来事の件数という別の事実。1件も処理していない建物には出さない。
pub(crate) fn detail_alarm_sink(ui: &mut egui::Ui, handled: u32) {
    if handled == 0 {
        return;
    }
    egui::CollapsingHeader::new("監視イベント")
        .id_salt("sec_alarm_sink")
        .default_open(true)
        .show(ui, |ui| {
            ui.label(format!("警報イベントを {handled} 件処理しました"));
            // 負荷に出ないことを先に言う（1回/分は容量の 0.004%。黙ると「効いていない」と読まれる）
            ui.weak("※ 1件は1分に1回の呼び出しです（負荷にはほとんど出ません）");
        });
}
