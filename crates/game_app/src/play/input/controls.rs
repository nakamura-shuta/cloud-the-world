//! 実行操作（実行・一時停止・速度・中断）を誰が決めるかを1か所に置く（docs/14「実行操作をボタン化」）。
//!
//! キーとボタンは同じ [`Command`] を作り、`play::apply_command` を通る。押せるかどうかは
//! 純関数 [`controls`] 1本で決め、`hud` はそれを描くだけ——入口ごとに判断を書くとずれる。
//! キーボード（SPACE / TAB / ESC）は残す（2026-08-02 利用者指定）。

use crate::play::Phase;

/// 主ボタンの文言の長さの上限（文字数）。
///
/// 上部バーの主ボタンは幅が固定なので（`ui::panels::top_bar::PRIMARY_WIDTH`）、
/// 長い文言は溢れて隣を押す。超えると `tests/controls.rs` が落ちる——幅も一緒に見直す。
pub const MAX_PRIMARY_LABEL_CHARS: usize = 8;

/// 実行に関わる操作の1つ。**キーとボタンが同じものを作る**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// 設計 → 実行
    Start,
    /// 実行中の一時停止／再開
    TogglePause,
    /// 速度を変える
    SetFast(bool),
    /// 実行をやめて設計へ（結果表示中の「設計へ戻る」も同じ）
    BackToDesign,
}

/// シムの様子を**画面に必要なぶんだけ**写したもの。
///
/// `SimRes` を直に渡さないのは、判断をクレートの外からも試せるようにするため。
/// 写すのは [`crate::play::simulation::run::SimRes::snapshot`] の1か所だけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunState {
    pub paused: bool,
    pub fast: bool,
    /// 判定が出た（成功・失敗どちらも）
    pub finished: bool,
    /// 直近のtickの経過分。まだ1tickも回っていなければ `None`
    pub t_min: Option<u32>,
}

/// 押したときに何が起きるか付きのボタン。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub label: &'static str,
    pub command: Command,
}

/// いまの状態を一言で。色ではなく言葉で出す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    /// 設計中。走らせるまで料金も負荷も出ない
    Design,
    /// 走っている。編集は次のtickから効く
    Running,
    /// 止まっている。いま直したものは再開後の最初のtickから効く
    Paused,
    /// 判定が出た
    Finished,
}

impl Hint {
    pub fn text(self) -> &'static str {
        match self {
            Hint::Design => "設計中——走らせると料金と負荷が出ます",
            // いつ効くかを書く（2026-08-02 利用者指定）——書かないと「変えたのに数字が動かない」と見える
            Hint::Running => "実行中——盤面を変えると次のtickから反映されます",
            Hint::Paused => "一時停止——いま直すと、再開後の最初のtickから反映されます",
            Hint::Finished => "判定が出ました",
        }
    }
}

/// 画面に出す実行操作ぜんぶ。ここで決めて `hud` は描くだけにする
/// （egui の中で決めると、起動しないと確かめられない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controls {
    /// いちばん大きいボタン。常に1つだけ——▶と⏸が同時に出ると何を押すか迷う。
    /// `None` は概要（docs/28 §1.3）で、実行操作をそもそも出さない（押せないボタンは置かない）
    pub primary: Option<Action>,
    /// 速度。実行中だけ出す（設計中に出しても効かない）
    pub speed: Option<Speed>,
    /// 現在時刻。`None` は「まだ1tickも回っていない」
    pub clock: Option<Clock>,
    pub hint: Hint,
    /// 中断ボタンを出すか。判定が出た後は出さない（主ボタンが設計へ戻る）
    pub abort: bool,
}

impl Controls {
    /// 操作をすべて取り除く（概要・docs/28 §1.3）。押せなくするのではなく出さない——
    /// 押せないボタンには「なぜ押せないか」がどこにも無い。
    ///
    /// 見るもの（`clock` と `hint`）は残す。`hint` は概要でも真で、消すとシムが止まったように読める。
    pub(crate) fn without_commands(self) -> Self {
        Self {
            primary: None,
            speed: None,
            abort: false,
            ..self
        }
    }
}

/// 速度の選択肢。いまどちらかが分かる形で持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speed {
    pub fast: bool,
}

/// 時刻（ミッションの開始時刻＋経過）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub hour: u32,
    pub minute: u32,
}

impl std::fmt::Display for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

/// いま出すべき操作を決める。
///
/// `start_min` はミッションの開始時刻（分）。
pub fn controls(phase: Phase, run: Option<RunState>, start_min: u32) -> Controls {
    match (phase, run) {
        // 実行フェーズで `SimRes` が無いのは、開始した直後の1フレーム
        (Phase::Design, _) | (Phase::Run, None) => Controls {
            primary: Some(Action {
                label: "▶ 実行",
                command: Command::Start,
            }),
            speed: None,
            clock: None,
            hint: Hint::Design,
            abort: false,
        },
        (Phase::Run, Some(run)) => Controls {
            primary: Some(if run.finished {
                Action {
                    label: "設計へ戻る",
                    command: Command::BackToDesign,
                }
            } else if run.paused {
                Action {
                    label: "▶ 再開",
                    command: Command::TogglePause,
                }
            } else {
                Action {
                    label: "∥ 一時停止",
                    command: Command::TogglePause,
                }
            }),
            // 判定が出たら速度は出さない（もう進まない）
            speed: (!run.finished).then_some(Speed { fast: run.fast }),
            clock: run.t_min.map(|t| {
                let wall = start_min + t;
                Clock {
                    hour: (wall / 60) % 24,
                    minute: wall % 60,
                }
            }),
            hint: match (run.finished, run.paused) {
                (true, _) => Hint::Finished,
                (false, true) => Hint::Paused,
                (false, false) => Hint::Running,
            },
            abort: !run.finished,
        },
    }
}

/// このフレームに押されたキー（純関数に渡すために写す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyPress {
    pub space: bool,
    pub tab: bool,
    pub escape: bool,
}

/// キーから操作を決める。ボタンと同じ [`Command`] を作る。
///
/// SPACE は主ボタンの規則を書き写さず [`controls`] から取る——写すとボタンと違うことが起きる。
pub fn command_from_keys(phase: Phase, run: Option<RunState>, keys: KeyPress) -> Option<Command> {
    // ESC が先——両方押されたら中断が勝つほうが安全
    if keys.escape && phase == Phase::Run {
        return Some(Command::BackToDesign);
    }
    if keys.tab
        && let Some(run) = run
        && phase == Phase::Run
    {
        return Some(Command::SetFast(!run.fast));
    }
    if keys.space {
        // `primary` が `None` なのは概要だけで、そこではこの関数は呼ばれない（`run_if(not(is_overview))`）
        return controls(phase, run, 0).primary.map(|a| a.command);
    }
    None
}

/// ⌘ / Ctrl とキー1つで窓を開くか（⌘F 検索・⌘L 処理能力・⌘K 負荷）。
///
/// - macOS は ⌘、その他は Ctrl——どちらでも開く（環境で覚え直させない）。
/// - 修飾キーとキーの両方が要る——キーだけで開くと、字を打てなくなる。
/// - ほかの窓が開いている間は開かない——確認の窓に答えている最中に割り込むと、
///   どちらに答えているのか分からなくなる。開いている窓自身も開き直さない（打ちかけの字が消える）。
pub fn command_shortcut(
    keys: &bevy::input::ButtonInput<bevy::input::keyboard::KeyCode>,
    key: bevy::input::keyboard::KeyCode,
    any_dialog_open: bool,
) -> bool {
    use bevy::input::keyboard::KeyCode;
    keys.any_pressed([
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]) && keys.just_pressed(key)
        && !any_dialog_open
}
