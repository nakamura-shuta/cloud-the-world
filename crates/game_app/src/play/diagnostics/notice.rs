//! 操作の結果を報せる（docs/24 §2・§4 の「一過性のイベント」の実装）。
//!
//! 診断（`diagnostics`）とは別の型——混ぜると、やり直せば消える失敗が「いまの状態」の顔をして残る（§2）。
//!
//! | | いつ作るか | いつ消えるか |
//! |---|---|---|
//! | 診断（`Diagnostic`） | いまの事実から毎回導出 | 事実が直れば消える |
//! | 報せ（ここ） | 操作した瞬間に1回 | 次の同種の操作で上書き |
//!
//! - 時計で消さない。読む速さを仮定しない（一時停止も、席を外すこともある・§4）。
//! - 出す場所は操作した場所のそば。診断の「外側で隠さない」契約（§7）は報せには課さない
//!   ——課すと、すべての操作結果が固定枠を奪い合う。ただし操作した場所が畳みの外なら、報せも外に出す
//!   （盤面のドラッグを断った報せが FILE の窓の中にしか無いと、建物が黙って元へ戻るように見える）。

use bevy::prelude::*;
use bevy_egui::egui;

pub use crate::play::diagnostics::NoticeStyle;

/// その報せが、どの操作の結果か（docs/24 §4）。
///
/// 上書きの単位——同じ `Topic` の報せは直近1件だけ残る。`Topic` を増やさずに文言だけ足すと、
/// 別の操作の結果が互いを消し合う（置いた報せが書き出しの報せで消える等）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    /// 盤面へ置く・撤去する・動かす・繋ぐ
    Board,
    /// 画面へファイルを落とした（docs/50 §4.4 C-3）。
    ///
    /// `Board` と分ける——建てながら落とすと互いを消し合う。ドロップは画面のどこへでもできるので、
    /// `FILE` の窓ではなく盤面のそばへ出す。
    Drop,
}

impl Topic {
    /// 全変種。番人がここから回すので、増やしたらここも増やす（下の `match` はコンパイルで
    /// 気付かせるが、この配列は気付かせない——`LinkAction::ALL` と同じ規律）。
    pub const ALL: [Topic; 2] = [Topic::Board, Topic::Drop];

    /// 盤面のそばに出すか（左パネルのスクロールの外・docs/24 §7.1）。
    ///
    /// 盤面の操作は画面のどこを見ていても起こりうるので、その結果も畳みの中に隠さない。
    /// 取り込み・書き出し・保存の「押した結果」は押した場所（`FILE` の窓の `state.last`）に残す
    /// ——そこを見ているから。それらの `Topic` は使われていなかったので消した（docs/50 §4.4 C-10）。
    fn shows_on_the_board(self) -> bool {
        matches!(self, Topic::Board | Topic::Drop)
    }
}

/// 直近の報せ（話題ごとに1件・§4）。保存しない——`SandboxSave` に入れると、
/// 読み込んだ瞬間に古い操作結果が出る。
#[derive(Resource, Default)]
pub struct Notices(Vec<Notice>);

/// 報せ1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub topic: Topic,
    pub style: NoticeStyle,
    pub text: String,
}

impl Notices {
    /// 報せを置く。同じ話題の前の1件を上書きする（積まない）。
    pub fn post(&mut self, topic: Topic, style: NoticeStyle, text: impl Into<String>) {
        let text = text.into();
        match self.0.iter_mut().find(|n| n.topic == topic) {
            Some(slot) => {
                slot.style = style;
                slot.text = text;
            }
            None => self.0.push(Notice { topic, style, text }),
        }
    }

    /// 全部消す。画面遷移で使う。
    ///
    /// `Topic` を足したときに消し漏れないよう [`Topic::ALL`] から回す（呼び側に列挙させない）。
    /// `Vec` を空にせず `clear(topic)` を通すのは、消し方を2通りにしないため。
    pub fn clear_all(&mut self) {
        for topic in Topic::ALL {
            self.clear(topic);
        }
    }

    /// その話題の報せを消す。操作が通ったら消す——消さないと、直した後も古い赤字が出続ける。
    pub fn clear(&mut self, topic: Topic) {
        self.0.retain(|n| n.topic != topic);
    }

    pub fn get(&self, topic: Topic) -> Option<&Notice> {
        self.0.iter().find(|n| n.topic == topic)
    }

    /// 盤面のそばに出すもの（`Topic::shows_on_the_board`）。
    pub fn on_the_board(&self) -> impl Iterator<Item = &Notice> {
        self.0.iter().filter(|n| n.topic.shows_on_the_board())
    }
}

/// 報せの色。診断の色（`diagnostics::style`）と分ける——診断は「いまの状態」、
/// 報せは「いましたこと」で、別の意味。
pub fn color(style: NoticeStyle) -> egui::Color32 {
    match style {
        NoticeStyle::Success => egui::Color32::from_rgb(120, 200, 130),
        NoticeStyle::Failure => egui::Color32::from_rgb(230, 120, 110),
    }
}

/// 1件を描く。描き方は1か所——場所ごとに色や飾りを変えない。
pub fn show(ui: &mut egui::Ui, n: &Notice) {
    // 同梱のフォント（PixelMplus12）に在る字だけ使う。`✓`（U+2713）・`⚠`（U+26A0）は無く、□ で出る。
    // 色だけに頼らない（docs/28 §4.7）——色覚の差で区別できなくなる。
    // 在ることを確かめた字: `●`(25CF) `○`(25CB) `★`(2605) `▶`(25B6)
    // `△`(25B3) `×`(00D7) `◆`(25C6) `■`(25A0)
    let mark = match n.style {
        NoticeStyle::Success => "●",
        NoticeStyle::Failure => "×",
    };
    ui.colored_label(color(n.style), format!("{mark} {}", n.text));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同じ話題は上書き——積むと、古い結果が新しい結果の上に残る。
    #[test]
    fn the_same_topic_keeps_only_the_latest() {
        let mut n = Notices::default();
        n.post(Topic::Board, NoticeStyle::Failure, "置けません");
        n.post(Topic::Board, NoticeStyle::Failure, "重なります");
        assert_eq!(n.on_the_board().count(), 1);
        assert_eq!(
            n.get(Topic::Board).map(|x| x.text.as_str()),
            Some("重なります")
        );
    }

    /// 話題が違えば消し合わない——建てながらファイルを落としても、片方がもう片方を消さない。
    #[test]
    fn different_topics_do_not_overwrite_each_other() {
        let mut n = Notices::default();
        n.post(Topic::Board, NoticeStyle::Failure, "置けません");
        n.post(Topic::Drop, NoticeStyle::Failure, "取り込めませんでした");
        assert_eq!(
            n.get(Topic::Board).map(|x| x.text.as_str()),
            Some("置けません")
        );
        assert_eq!(
            n.get(Topic::Drop).map(|x| x.text.as_str()),
            Some("取り込めませんでした")
        );
    }

    /// 通ったら消す——消さないと、直した後も古い赤字が出続ける。
    #[test]
    fn clearing_a_topic_removes_it() {
        let mut n = Notices::default();
        n.post(Topic::Board, NoticeStyle::Failure, "置けません");
        n.clear(Topic::Board);
        assert_eq!(n.get(Topic::Board), None);
    }

    /// 画面のどこででも起こる操作の報せが、盤面のそばへ出る（§4・docs/24 §7.1）。
    /// ドロップは押した場所が窓の中とは限らないので、盤面のそばへ出す。
    #[test]
    fn what_can_happen_anywhere_is_shown_next_to_the_board() {
        let mut n = Notices::default();
        n.post(Topic::Board, NoticeStyle::Failure, "置けません");
        n.post(Topic::Drop, NoticeStyle::Failure, "取り込めませんでした");
        let on_board: Vec<_> = n.on_the_board().map(|x| x.topic).collect();
        assert_eq!(on_board, vec![Topic::Board, Topic::Drop]);
    }
}
