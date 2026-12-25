//! 盤面のポインタ操作を誰が持つかを1か所で決める（docs/05）。
//!
//! 左ボタンは建物の移動・配線・配置・カメラのパンを兼ねる。押下から解放までを1つの
//! 状態機械にして所有者をここで確定し、各システムは「いま自分が持っているか」を訊くだけにする
//! ——各自が判定すると「ドラッグしたのに建物も置かれる」が起きる。
//!
//! # 規則（2026-08-01 利用者指定）
//!
//! | | |
//! |---|---|
//! | 空き地で左押下 | いったん**クリック候補**（まだ何もしない） |
//! | 閾値を超えて動いた | **パンへ確定**。離しても配置しない |
//! | 閾値未満で離した | **そこで初めて**配置・選択を実行 |
//! | 建物の上 | 既存の建物移動が優先 |
//! | 枠の名札の上 | 動かしたら**枠ごとの移動**。動かさなければ空き地と同じ（docs/72 §13.3） |
//! | 配線ハンドルの上 | 配線が優先 |
//! | UI・受け皿・ファイルを掴んでいる | **盤面操作を始めない** |
//!
//! 閾値を超えた瞬間に確定させる——解放時に「動いたか」を各所で見分けると、食い違って二重に効く。

use bevy::math::Vec2;

/// 画面上でこれだけ動いたらパンへ確定（論理ピクセル）。
///
/// 5〜8px の指定のうち6を採る——手の震えは拾わず、意図した小さな移動は拾う。
pub const PAN_THRESHOLD: f32 = 6.0;

/// いま盤面のポインタ操作を誰が持っているか。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Gesture {
    /// 誰も持っていない
    #[default]
    Idle,
    /// 空き地で押した。このまま離せば配置、動かせばパン
    PendingClick { press: Vec2 },
    /// 枠の名札を押した。このまま離せば下のマスのクリック、動かせば枠を持ち上げる。
    /// 持ち上げた後は `DragState` が持つので、ここは `Idle` へ戻る
    PendingLift { press: Vec2 },
    /// パンへ確定した。離しても配置しない
    Panning { last: Vec2 },
}

/// 押下したとき、盤面の下に何があったか。
///
/// 「空き地か」を呼び側で判断せず、ここへ全部渡して所有権はこの層で決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressContext {
    /// egui（パネル・ボタン・入力欄）がポインタを欲しがっている
    pub over_ui: bool,
    /// 配線ハンドルを掴んでいる／掴んだ
    pub wiring: bool,
    /// 押した先に建物がある
    pub on_node: bool,
    /// 押した先に、いま掴める枠の名札がある
    pub on_label: bool,
    /// ファイルを掴んで画面上に来ている
    pub file_hovering: bool,
}

impl PressContext {
    /// 盤面のジェスチャを始めてよいか。建物の上は移動が持つので始めない
    /// （始めると、移動しながらカメラも動く）。
    pub fn starts_board_gesture(&self) -> bool {
        !self.over_ui && !self.wiring && !self.on_node && !self.file_hovering
    }

    /// ここで押して動かすと、枠を持ち上げるか。名札より上にあるもの（建物の絵など）が先に受ける
    pub fn lifts_a_frame(&self) -> bool {
        self.on_label && self.starts_board_gesture()
    }
}

/// このフレームのポインタの出来事。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pointer {
    Pressed {
        at: Vec2,
        ctx: PressContext,
    },
    Held {
        at: Vec2,
    },
    Released {
        at: Vec2,
    },
    /// 押していない
    Nothing,
}

/// ジェスチャが確定させた、このフレームの結果。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Outcome {
    /// カメラをこれだけ動かす（画面座標の差）
    pub pan: Option<Vec2>,
    /// 配置・選択を実行してよい（閾値未満で離した）
    pub click: Option<Vec2>,
    /// 枠を持ち上げる。値は押した所
    pub lift: Option<Vec2>,
}

/// 次の状態と、このフレームにやること（純関数）。
pub fn step(state: Gesture, pointer: Pointer) -> (Gesture, Outcome) {
    match (state, pointer) {
        // --- 押した ---
        (_, Pointer::Pressed { at, ctx }) => {
            if ctx.lifts_a_frame() {
                (Gesture::PendingLift { press: at }, Outcome::default())
            } else if ctx.starts_board_gesture() {
                (Gesture::PendingClick { press: at }, Outcome::default())
            } else {
                (Gesture::Idle, Outcome::default())
            }
        }

        // --- 押したまま動かした ---
        (Gesture::PendingClick { press }, Pointer::Held { at }) => {
            if press.distance(at) > PAN_THRESHOLD {
                // 超えた瞬間に確定。以後この押下では配置しない
                (
                    Gesture::Panning { last: at },
                    Outcome {
                        pan: Some(at - press),
                        ..Outcome::default()
                    },
                )
            } else {
                (Gesture::PendingClick { press }, Outcome::default())
            }
        }
        (Gesture::PendingLift { press }, Pointer::Held { at })
            if press.distance(at) > PAN_THRESHOLD =>
        {
            (
                Gesture::Idle,
                Outcome {
                    lift: Some(press),
                    ..Outcome::default()
                },
            )
        }
        (Gesture::Panning { last }, Pointer::Held { at }) => (
            Gesture::Panning { last: at },
            Outcome {
                pan: Some(at - last),
                ..Outcome::default()
            },
        ),

        // --- 離した ---
        (
            Gesture::PendingClick { press } | Gesture::PendingLift { press },
            Pointer::Released { at },
        ) => {
            let moved = press.distance(at) > PAN_THRESHOLD;
            (
                Gesture::Idle,
                Outcome {
                    click: (!moved).then_some(at),
                    ..Outcome::default()
                },
            )
        }
        // パン中に離しても配置しない
        (Gesture::Panning { .. }, Pointer::Released { .. }) => (Gesture::Idle, Outcome::default()),

        // --- それ以外 ---
        (_, Pointer::Nothing) => (Gesture::Idle, Outcome::default()),
        (state, _) => (state, Outcome::default()),
    }
}

/// egui のパネルが覆っている領域（画面座標・論理ピクセル）。
///
/// パネルは `LayerId::background()` の手製 `Ui` へ描くので、egui はパネルの場所を知らない
/// ——乗っているだけだと、ボタンの上でも `EguiWantsInput` は false を返す。
/// ポインタが UI の上かは [`UiPointer`] で訊く（この矩形と egui の答えの両方を見る）。
///
/// `hud` が毎フレーム入れ直す。`pan_input` は egui のパスより前に走るので1フレーム古いが、
/// パネルの幅は固定なので実害が無い。
#[derive(bevy::prelude::Resource, Default)]
pub struct UiPanels(pub Vec<bevy::math::Rect>);

/// UI に隠れずに描ける画面領域（純関数）。
///
/// 囲いのラベルなど盤面に浮かせる字は `Order::Middle` の `Area` で描き、パネルは背景レイヤ
/// なので、そのままでは字がパネルの前に出る。その字を描く範囲をここで決める。
///
/// - 端に寄っているパネルだけ削る——中に浮く窓で削ると、盤面の真ん中に穴が空く。
/// - 矩形はパネルを描いた側の記録（`UiPanels`）を使う——幅を写すと片方だけ古くなる。
pub fn board_area(panels: &[bevy::math::Rect], screen: bevy::math::Rect) -> bevy::math::Rect {
    let mut area = screen;
    // 削れるものが無くなるまで繰り返す。端かどうかは「いま残っている領域」に対して見る
    // ——左右のパネルは上バーの下から始まるので、上バーを削った後でないと端に触れない
    let mut again = true;
    while again {
        again = false;
        for p in panels {
            // 残っている領域を丸ごと覆うもの（全画面のモーダル等）は削らない
            let covers_all = p.min.x <= area.min.x + EDGE
                && p.max.x >= area.max.x - EDGE
                && p.min.y <= area.min.y + EDGE
                && p.max.y >= area.max.y - EDGE;
            if covers_all {
                continue;
            }
            let spans_y = p.min.y <= area.min.y + EDGE && p.max.y >= area.max.y - EDGE;
            let spans_x = p.min.x <= area.min.x + EDGE && p.max.x >= area.max.x - EDGE;
            // 縦に貫いていて左端／右端に居る → 横を削る
            if spans_y && p.min.x <= area.min.x + EDGE && p.max.x > area.min.x {
                area.min.x = p.max.x;
                again = true;
            } else if spans_y && p.max.x >= area.max.x - EDGE && p.min.x < area.max.x {
                area.max.x = p.min.x;
                again = true;
            // 横に貫いていて上端／下端に居る → 縦を削る
            } else if spans_x && p.min.y <= area.min.y + EDGE && p.max.y > area.min.y {
                area.min.y = p.max.y;
                again = true;
            } else if spans_x && p.max.y >= area.max.y - EDGE && p.min.y < area.max.y {
                area.max.y = p.min.y;
                again = true;
            }
            if area.min.x >= area.max.x || area.min.y >= area.max.y {
                // 潰れたら空（負の幅を作らない）
                return bevy::math::Rect::new(area.min.x, area.min.y, area.min.x, area.min.y);
            }
        }
    }
    area
}

/// 「端に触れている」と見なす余裕（丸めのぶん）。
const EDGE: f32 = 1.0;

/// ポインタが UI の上か（純関数）。
///
/// 位置が分からないときは「UI の上」とみなす——盤面の操作は始めないほうが安全。
pub fn pointer_is_over_ui(panels: &[bevy::math::Rect], cursor: Option<Vec2>) -> bool {
    let Some(cursor) = cursor else {
        return true;
    };
    panels.iter().any(|r| r.contains(cursor))
}

/// UI がポインタを取っているか。盤面の入力は必ずこれで訊く。
///
/// `EguiWantsInput` だけで訊かない——パネルの上に乗っただけでは false なので、押した瞬間のクリックが
/// 盤面へ抜ける。線の選択が外れて「線を消す」がボタンごと消え、裏の建物が選ばれたり外されたりする。
#[derive(bevy::ecs::system::SystemParam)]
pub struct UiPointer<'w, 's> {
    wants: bevy::prelude::Res<'w, bevy_egui::input::EguiWantsInput>,
    panels: bevy::prelude::Res<'w, UiPanels>,
    windows: bevy::prelude::Query<'w, 's, &'static bevy::window::Window>,
}

impl UiPointer<'_, '_> {
    /// カーソルが窓の外なら、パネルの上とは言わない（窓の外をどう扱うかは、読む側がそれぞれ決める）
    pub fn taken(&self) -> bool {
        let cursor = (self.windows.iter().next()).and_then(|w| w.cursor_position());
        self.wants.wants_any_pointer_input()
            || cursor.is_some_and(|at| pointer_is_over_ui(&self.panels.0, Some(at)))
    }
}

/// [`UiPointer::taken`] を `run_if` で使う形
pub fn ui_has_pointer(ui: UiPointer) -> bool {
    ui.taken()
}

/// カメラの中心を盤面の有効領域＋余白へ収める（純関数）。
///
/// 端まで送ると盤面が画面から消えて戻れなくなるので、軸ごとに上限を置く。
/// 規則は「小さいほうが大きいほうから出ない」の1つだけ:
///
/// | | |
/// |---|---|
/// | 盤面（＋余白）が画面より大きい | 画面が盤面から出ない |
/// | 盤面（＋余白）が画面に収まる | 画面の中心が盤面から出ない |
///
/// 収まっていても動かせる（2026-08-01 利用者判断）——中心に固定すると、左パネルの裏に
/// 入った建物を出せない。中心は盤面から出ないので、画面のまん中には常に盤面がある。
///
/// `margin` は向きごとに渡す（[`Margins`]）。
/// `viewport` はカメラが見せている大きさ（ワールド単位）。
pub fn clamp_center(
    center: Vec2,
    board: bevy::math::Rect,
    margin: Margins,
    viewport: Vec2,
) -> Vec2 {
    let half = viewport / 2.0;
    let min = board.min - margin.min;
    let max = board.max + margin.max;
    Vec2::new(
        clamp_axis(center.x, min.x, max.x, half.x),
        clamp_axis(center.y, min.y, max.y, half.y),
    )
}

/// 向きごとの余白（docs/29）。
///
/// 左右で同じにできない——左パネルが盤面に重なるので、左だけパネルのぶん余分に動けないと
/// パネルの裏の建物が出せない。タイルは横64・縦32なので、軸ごとにも違う。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    /// 左下側（`board.min` から外へ）
    pub min: Vec2,
    /// 右上側（`board.max` から外へ）
    pub max: Vec2,
}

impl Margins {
    /// 四方に同じだけ。
    pub fn even(m: Vec2) -> Self {
        Self { min: m, max: m }
    }
}

/// 1軸ぶんの収め方。
fn clamp_axis(center: f32, min: f32, max: f32, half: f32) -> f32 {
    if min + half <= max - half {
        // 盤面のほうが広い: 画面がその中に収まるところまで
        center.clamp(min + half, max - half)
    } else {
        // 画面のほうが広い: 中心が盤面から出ないところまで。
        // `min <= max` は常に成り立つ（`board` は正規化された矩形・`margin >= 0`）
        center.clamp(min, max)
    }
}
