//! 盤面のカメラを動かす（docs/14「盤面カメラのパン」）。
//!
//! - 誰が操作を持つかは [`crate::play::input::gesture`] が決める。ここは結果をカメラへ当てるだけ
//!   ——配置と競合する条件をここに書かない（書くと見分け方が食い違う）。
//! - 可動範囲の規則は [`crate::play::input::gesture::clamp_center`] の1つだけ。
//! - 盤面の範囲は `GRID_W`/`GRID_H` と `cell_to_world` から出す（写すとグリッドを広げたとき古くなる）。
//!   盤面には地面の外の `GLOBAL` 帯も含む（[`board_rect`]・docs/28 §1.8）。
//! - 利用者が操作するズームと「中心に戻す」ボタンは置かない（2026-08-01・08-02 利用者判断）。
//!   ズームはドット絵が崩れ、当たり判定・原点・継ぎ目に響く。中心へ戻る手段は、
//!   画面のまん中に常に盤面がある（`clamp_center`）ので要らない。

use bevy::prelude::*;

use crate::play::design::city::{CityGraph, GRID_H, GRID_W, TILE_H, TILE_W, cell_to_world};
use crate::play::input::frame_grip::{FrameGrip, FrameLabels};
use crate::play::input::gesture::{Margins, UiPanels, clamp_center, pointer_is_over_ui};
use crate::play::rendering::board_view::{BoardProjection, GLOBAL_ROW};
use sim_core::NodeId;

/// 盤面の外側にどれだけ動かせるか（ワールド単位）。
///
/// 端の建物が画面の縁に貼り付くと掴みにくいので、1タイルぶんの余白を許す。
/// 軸ごとに持つ——タイルは横64・縦32で、`TILE_W` を両軸へ使うと縦だけ2タイルぶんになる。
pub fn pan_margin() -> Vec2 {
    Vec2::new(TILE_W, TILE_H)
}

/// `GLOBAL` 帯に立つ建物の絵のぶん（ワールド単位）。
///
/// 帯は盤面のいちばん上なので、[`board_rect`] がタイルの縁まで覆っても、そこに立つ建物の
/// 絵は上へはみ出す。これがないと上端が画面に入らず、掴めない。
///
/// 上限の宣言であって、いま在る絵の高さではない——`rendering::buildings::texture_px` の
/// いちばん高い絵（64×96）が帯に立っても入る。足りるかは
/// `the_top_of_a_building_on_the_global_strip_stays_in_view` がカタログの `Scope::Global` を
/// 全バリアント通して確かめる。背の高い Global サービスを足して落ちたら、ここを上げる。
const STRIP_HEADROOM: f32 = 96.0;

/// UI を織り込む前の四方の余白。上だけ [`STRIP_HEADROOM`] ぶん広い
/// ——下・左右も広げると、何も無い空を見に行ける。
pub fn pan_margins() -> Margins {
    let base = pan_margin();
    Margins {
        min: base,
        max: Vec2::new(base.x, base.y + STRIP_HEADROOM),
    }
}

/// UI が盤面に重なっているぶんを足した余白（docs/29）。
///
/// 足さないと、左パネルの裏に残った盤面の端の建物へ届かない。パネルの幅は `UiPanels`
/// （`pointer_is_over_ui` と同じ矩形）から取る——写すと、パネルを広げたとき足りなくなる。
///
/// `panels` は画面座標（下向きが正）、ワールドは上向きが正なので、上側の UI は `max.y` へ、
/// 下側は `min.y` へ足す。
pub fn pan_margin_with_ui(panels: &[bevy::math::Rect], window: Vec2, viewport: Vec2) -> Margins {
    // 辺ごとの土台に足す——1つの数へ潰すと、上の帯のぶんが上部バーの高さに置き換わって消える
    let base = pan_margins();
    let mut m = base;
    if window.x <= 0.0 || window.y <= 0.0 {
        return m;
    }
    // 画面座標 → ワールドの倍率（スケールを入れたときも追随する）
    let scale = viewport / window;
    for r in panels {
        // 左端に貼り付いている UI（左パネル）
        if r.min.x <= 0.5 {
            m.min.x = m.min.x.max(base.min.x + r.width() * scale.x);
        }
        // 右端に貼り付いている UI（右インスペクタ）
        if r.max.x >= window.x - 0.5 {
            m.max.x = m.max.x.max(base.max.x + r.width() * scale.x);
        }
        if r.min.y <= 0.5 {
            m.max.y = m.max.y.max(base.max.y + r.height() * scale.y);
        }
        if r.max.y >= window.y - 0.5 {
            m.min.y = m.min.y.max(base.min.y + r.height() * scale.y);
        }
    }
    m
}

/// 盤面全体を覆う矩形（端のタイルの縁まで）。
///
/// `cell_to_world` はタイルの中心を返すので、半タイル足す（1タイルだと余白と二重になる。
/// 余白は `pan_margin` が持つ）。
///
/// `GLOBAL` 帯（`GLOBAL_ROW`・地面の外に敷いた行・`rendering::ground::spawn_grid`）も覆う。
/// アイソメトリックなので帯は上だけでなく右へも出る（`(0, GLOBAL_ROW)` が上端・
/// `(GRID_W-1, GLOBAL_ROW)` が右端）。
///
/// 建物の高さは入れない（[`STRIP_HEADROOM`] が持つ）——混ぜると `recenter` の中心が動く。
pub fn board_rect() -> Rect {
    // 地面の四隅 ＋ 帯の両端
    let corners = [
        cell_to_world((0, 0)),
        cell_to_world((GRID_W - 1, GRID_H - 1)),
        cell_to_world((GRID_W - 1, 0)),
        cell_to_world((0, GRID_H - 1)),
        cell_to_world((0, GLOBAL_ROW)),
        cell_to_world((GRID_W - 1, GLOBAL_ROW)),
    ];
    let (mut min, mut max) = (corners[0], corners[0]);
    for c in corners {
        min = min.min(c);
        max = max.max(c);
    }
    let half = Vec2::new(TILE_W, TILE_H) / 2.0;
    Rect::from_corners(min - half, max + half)
}

/// カメラが見せている大きさ（ワールド単位）。
///
/// 投影から取る——ウィンドウの大きさを使うと、表示倍率（`main.rs` の 1.4 倍）の分ずれる。
fn viewport_size(projection: &Projection) -> Vec2 {
    match projection {
        Projection::Orthographic(o) => o.area.size(),
        // 2D ゲームなので通常ここへは来ない。推測せず 0 を返す
        _ => Vec2::ZERO,
    }
}

/// カメラを動かす。差分は画面座標なので、Y を反転してワールドへ写す。
///
/// `window` は画面の大きさ（論理 px）。表示範囲との比で、画面上の移動量をワールドへ換算する。
/// `margin` は UI が重なっている幅（本番は [`pan_margins`]）。
pub fn apply_pan_with_ui(
    camera: &mut Transform,
    projection: &Projection,
    screen_delta: Vec2,
    window: Vec2,
    margin: Margins,
) {
    // 画面 1px がワールド何単位か（docs/71 R2-2）——拡大していると 1 ではなく、
    // 換算しないと掴んだ点が指より先へ逃げる。大きさが分からなければ動かさない
    let view = viewport_size(projection);
    if window.x <= 0.0 || window.y <= 0.0 || view == Vec2::ZERO {
        return;
    }
    let world_per_px = view / window;
    // 掴んだ場所が指に付いてくるように、カメラは逆向きへ動かす
    let world_delta = Vec2::new(-screen_delta.x, screen_delta.y) * world_per_px;
    let next = camera.translation.truncate() + world_delta;
    let clamped = clamp_center(next, board_rect(), margin, viewport_size(projection));
    camera.translation.x = clamped.x;
    camera.translation.y = clamped.y;
}

/// 盤面の中心へ戻す。入場時にだけ使う。
pub fn recenter(camera: &mut Transform) {
    let center = board_rect().center();
    camera.translation.x = center.x;
    camera.translation.y = center.y;
}

/// いまのジェスチャ状態（フレームを跨いで持つ）。
#[derive(Resource, Default)]
pub struct GestureState(pub crate::play::input::gesture::Gesture);

/// 配置・選択をこのフレームに許すか。`gesture` が確定した結果を置き、`placement` はこれを見るだけ。
#[derive(Resource, Default)]
pub struct BoardClick(pub Option<Vec2>);

/// 空き地のドラッグでカメラを動かす。押下から解放までの所有権は `gesture` が決める。
///
/// 枠の名札を掴んだかもここで決め、[`FrameGrip`] で `drag_and_select` へ渡す（docs/72 §13.3）。
#[allow(clippy::too_many_arguments)]
pub fn pan_input(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    catalog: Res<crate::content::CatalogRes>,
    assets: Res<crate::play::rendering::buildings::SpriteAssets>,
    city: Res<crate::play::design::city::CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    link: Res<crate::play::input::wiring::LinkDrag>,
    hovering: Res<crate::play::ui::windows::import::FileHovering>,
    egui_wants: Res<bevy_egui::input::EguiWantsInput>,
    panels: Res<UiPanels>,
    phase: Res<State<crate::play::Phase>>,
    labels: Res<FrameLabels>,
    mut grip: ResMut<FrameGrip>,
    mut state: ResMut<GestureState>,
    mut click: ResMut<BoardClick>,
    mut camera: Query<(&Camera, &GlobalTransform, &mut Transform, &Projection), With<Camera2d>>,
) {
    use crate::play::input::gesture::{Gesture, Pointer, PressContext, step};

    let cursor = windows.iter().next().and_then(|w| w.cursor_position());
    // 押したときに誰が持つか。押していない間も見るのは、掴める所でカーソルの形を変えるため
    let context = |at: Vec2| {
        // 押した先に建物があれば、移動が持つ
        let world = camera
            .single()
            .ok()
            .and_then(|(cam, cam_tf, _, _)| cam.viewport_to_world_2d(cam_tf, at).ok());
        let on_node = world
            .and_then(|w| {
                crate::play::rendering::buildings::node_at_world(
                    &city, &proj, &catalog.0, &assets, w,
                )
            })
            .is_some();
        PressContext {
            // egui の判定だけでは足りない（`UiPanels` の説明を参照）
            over_ui: egui_wants.wants_any_pointer_input() || pointer_is_over_ui(&panels.0, cursor),
            wiring: link.blocks_pointer(),
            on_node,
            // 走らせている間は建物も動かせないので、名札も掴めない
            on_label: *phase.get() == crate::play::Phase::Design && labels.at(at).is_some(),
            file_hovering: hovering.0,
        }
    };
    let pointer = match cursor {
        None => Pointer::Nothing,
        Some(at) if buttons.just_pressed(MouseButton::Left) => Pointer::Pressed {
            at,
            ctx: context(at),
        },
        Some(at) if buttons.just_released(MouseButton::Left) => Pointer::Released { at },
        Some(at) if buttons.pressed(MouseButton::Left) => Pointer::Held { at },
        Some(_) => Pointer::Nothing,
    };

    let (next, outcome) = step(state.0, pointer);
    state.0 = next;
    click.0 = outcome.click;
    let next_grip = FrameGrip {
        hover: match (state.0, pointer) {
            (Gesture::PendingLift { .. }, _) => true,
            (_, Pointer::Nothing) => cursor.is_some_and(|at| context(at).lifts_a_frame()),
            _ => false,
        },
        lifted: (outcome.lift).and_then(|at| Some((labels.at(at)?.clone(), at))),
    };
    grip.set_if_neq(next_grip);
    if let Some(delta) = outcome.pan
        && let Ok((_, _, mut transform, projection)) = camera.single_mut()
    {
        let window = windows
            .single()
            .map(|w| Vec2::new(w.width(), w.height()))
            .unwrap_or(Vec2::ZERO);
        let margin = pan_margin_with_ui(&panels.0, window, viewport_size(projection));
        apply_pan_with_ui(&mut transform, projection, delta, window, margin);
    }
}

/// プレイに入るたびに中心へ戻す（前のプレイのカメラを持ち越すと、盤面が画面外から始まる）。
pub fn recenter_on_enter(mut camera: Query<&mut Transform, With<Camera2d>>) {
    if let Ok(mut transform) = camera.single_mut() {
        recenter(&mut transform);
    }
}

/// 「この建物を見せてほしい」という要求。検索や警報の行などを押したときに使う。
///
/// 座標では持たない——絵の位置は、見る地域を切り替えた次の `project` で決まる
/// （`GLOBAL` 帯の建物は設計の座標に描かれない）。
#[derive(Resource, Default)]
pub struct FocusRequest(pub Option<NodeId>);

/// 要求があればそこへカメラを寄せる。
///
/// 境界はパンと同じ（`clamp_center`）——盤面の外へ寄せると戻れなくなる。
pub(crate) fn run_focus(
    mut request: ResMut<FocusRequest>,
    city: Res<CityGraph>,
    board: Res<BoardProjection>,
    mut camera: Query<(&mut Transform, &Projection), With<Camera2d>>,
) {
    let Some(node) = request.0.take() else {
        return;
    };
    // 押した後に撤去された
    let Some(cell) = board.display_pos(&city, node) else {
        return;
    };
    let target = cell_to_world(cell);
    if let Ok((mut transform, projection)) = camera.single_mut() {
        let clamped = clamp_center(
            target,
            board_rect(),
            pan_margins(),
            viewport_size(projection),
        );
        transform.translation.x = clamped.x;
        transform.translation.y = clamped.y;
    }
}

/// プレイを跨いで持ち越してはいけないカメラ操作の状態。
///
/// 1つの束にしてある——ばらばらに並べると、新しく足したものだけ落とし忘れる。
#[derive(bevy::ecs::system::SystemParam)]
pub struct PointerState<'w> {
    pub gesture: ResMut<'w, GestureState>,
    pub click: ResMut<'w, BoardClick>,
    pub focus: ResMut<'w, FocusRequest>,
    pub panels: ResMut<'w, UiPanels>,
    pub labels: ResMut<'w, FrameLabels>,
    pub grip: ResMut<'w, FrameGrip>,
}

impl PointerState<'_> {
    /// 押下中の状態を落とす。
    ///
    /// メニューのボタンを押したまま入場すると、`BoardClick` に残った座標で1フレーム目に建物が置かれる。
    pub fn clear(&mut self) {
        *self.gesture = GestureState::default();
        *self.click = BoardClick::default();
        *self.focus = FocusRequest::default();
        // 前の画面のパネル位置を持ち越さない（消えたパネルの跡地で1フレーム操作が止まる）
        self.panels.0.clear();
        self.labels.0.clear();
        *self.grip = FrameGrip::default();
    }
}

/// HUDが盤面の見え方について書くもの。
///
/// 束にしてあるのは、Bevy のシステム引数が16までだから（hud は上限に近い）。
#[derive(bevy::ecs::system::SystemParam)]
pub struct BoardViewUi<'w> {
    pub focus: ResMut<'w, FocusRequest>,
    pub panels: ResMut<'w, UiPanels>,
}

impl BoardViewUi<'_> {
    /// 描いたパネルが覆った領域を記録する。記録し忘れたパネルは、押すと盤面が動く
    /// （`tests/hud_layout.rs` の `every_drawn_panel_is_recorded_and_a_closed_one_is_dropped`）。
    pub fn record_panel(&mut self, rect: bevy_egui::egui::Rect) {
        self.panels.0.push(bevy::math::Rect::new(
            rect.min.x, rect.min.y, rect.max.x, rect.max.y,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::rendering::buildings::{SpriteAssets, appearance_size};
    use sim_core::catalog::Scope;
    use sim_core::{Catalog, ServiceRef};

    /// 実物のカタログを読む——帯に立ちうるサービスを知っているのはカタログだけで、
    /// 抜粋を使うと、足したサービスがこの試験から漏れる。
    const CATALOG: &str = include_str!("../../../../../assets/catalog.ron");

    /// 既定の窓（1280×720）で上いっぱいまで送ったときの、視野の上端（ワールド座標）。
    /// 本番と同じ `clamp_center` を通す。
    fn top_of_view() -> f32 {
        let viewport = Vec2::new(1280.0, 720.0);
        let center = clamp_center(Vec2::new(0.0, 1.0e6), board_rect(), pan_margins(), viewport);
        center.y + viewport.y / 2.0
    }

    /// 絵が在るときの外観表。画像そのものは要らない——`appearance_size` は「在るか」だけを見る（docs/45 §3.2）。
    fn with_image(service: &str) -> SpriteAssets {
        let mut assets = SpriteAssets::default();
        let handle: Handle<Image> = Handle::Uuid(
            bevy::asset::uuid::Uuid::from_u128(0x5721),
            std::marker::PhantomData,
        );
        assets.0.insert(service.to_string(), handle);
        assets
    }

    /// `GLOBAL` 帯に立つ建物の絵の上端が、上いっぱいまで送った視野に入る
    /// （入らないと掴めない——掴むのは絵の矩形）。
    ///
    /// `board_rect` の数字は写さず、帯の座標と `appearance_size`（本番の当たり判定と同じ関数）
    /// から出す。絵が在るとき・無いときの両方を見る。
    #[test]
    fn the_top_of_a_building_on_the_global_strip_stays_in_view() {
        let catalog = Catalog::from_ron(CATALOG).expect("assets/catalog.ron");
        let top = top_of_view();
        let mut seen = 0;
        for def in catalog.services.iter().filter(|d| d.scope == Scope::Global) {
            for v in &def.variants {
                let sref = ServiceRef::new(&def.id, &v.id);
                for (look, assets) in [
                    ("絵あり", with_image(&def.id)),
                    ("絵なし", SpriteAssets::default()),
                ] {
                    let h = appearance_size(&sref, &catalog, &assets).y;
                    seen += 1;
                    // 帯は `board_view::global_strip` が gx=0 から並べる。
                    // アイソメトリックなので**gx=0 がいちばん上**＝最悪値だが、
                    // 並べ方が変わっても効くように**全部の列**を見る
                    for gx in 0..GRID_W {
                        let base = cell_to_world((gx, GLOBAL_ROW)).y;
                        assert!(
                            base + h <= top,
                            "{}({}) の{look}が帯の {gx} 列目で切れる: \
                             絵の上端 {} / 見えるのは {top} まで（{}px 足りない）",
                            def.id,
                            v.id,
                            base + h,
                            base + h - top
                        );
                    }
                }
            }
        }
        assert!(
            seen > 0,
            "帯に立つサービスを1つも見ていない（カタログの Scope::Global が読めていない）"
        );
    }

    /// 可動範囲が `GLOBAL` 帯を覆っている（帯は上だけでなく右へも出る）。
    #[test]
    fn the_board_rect_covers_the_global_strip() {
        let rect = board_rect();
        let half = Vec2::new(TILE_W, TILE_H) / 2.0;
        for gx in 0..GRID_W {
            let c = cell_to_world((gx, GLOBAL_ROW));
            assert!(rect.contains(c - half), "帯の {gx} 列目の左下がはみ出す");
            assert!(rect.contains(c + half), "帯の {gx} 列目の右上がはみ出す");
        }
        // 端は帯のマスが持つ（半タイルだけ外・地面と同じ規則）
        assert_eq!(
            rect.max.y,
            cell_to_world((0, GLOBAL_ROW)).y + half.y,
            "上端が帯のマスの縁になっていない"
        );
        assert_eq!(
            rect.max.x,
            cell_to_world((GRID_W - 1, GLOBAL_ROW)).x + half.x,
            "右端が帯のマスの縁になっていない"
        );
    }

    /// 上へ広げたぶんを、下や横へは配らない（帯は上にしか無い）。
    #[test]
    fn only_the_top_is_widened_for_the_strip() {
        let m = pan_margins();
        assert_eq!(m.min, pan_margin(), "下と左を広げている");
        assert_eq!(m.max.x, pan_margin().x, "右を広げている");
        assert!(
            m.max.y > pan_margin().y,
            "上が1タイルのまま（帯の建物のぶんが乗っていない）"
        );
    }
}
