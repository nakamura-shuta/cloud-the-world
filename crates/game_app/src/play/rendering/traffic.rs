//! 配線の描画とリクエスト（ドット）の流れ・混雑の色表現。

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use sim_core::NodeId;

use crate::play::design::city::{CityGraph, cell_to_world};
use crate::play::rendering::buildings::{NodeSprite, SpriteAssets, service_color};
use crate::play::simulation::run::SimRes;

/// 演出システムの登録。順序（`tick_sim` の後）と実行条件をここに閉じ込め、本番とテストで同じ構成を使う。
///
/// 順序指定の書き忘れはテストでは落ちない——`.after()` を外しても Bevy は登録順で動く
/// （変異テストで確認）。担保は `.after(tick_sim)` が書かれていることだけである。
pub(crate) fn add_effect_systems(app: &mut App) {
    use crate::GameState;
    use crate::play::Phase;
    use crate::play::simulation::run::tick_sim;
    app.add_systems(
        Update,
        (
            // 演出はそのフレームの観測（`last` と `skipped_this_frame`）を読むので、`tick_sim` より後
            spawn_dots.run_if(in_state(Phase::Run)).after(tick_sim),
            // コインは一時停止中も走らせる（警報 tick の変換を取りこぼさない）。湧かせの抑止は関数の中
            spawn_coins.run_if(in_state(Phase::Run)).after(tick_sim),
            move_coins,
        )
            // プレイ中以外とモーダル表示中は動かさない（他の Update システムと同じゲート）
            .run_if(in_state(GameState::InGame).and_then(not(crate::dialogs::dialog_blocks_input))),
    );
}

/// 1 rps・1秒あたりに湧かせるドット数（見た目の密度調整用）
const DOT_RATE: f32 = 0.06;
const DOT_TRAVEL_SEC: f32 = 0.6;

/// 元画像の1辺（px）。PNG そのものと突き合わせる（テスト `dots_are_not_drawn_smaller_than_their_art`）
const DOT_ART_PX: f32 = 16.0;

/// 街ゆく人・車を描く大きさ（px）。元画像より小さく描くと潰れる（2026-08-03 利用者指摘）。
/// 建物（最小 26×34）より小さく、元画像より大きい 1.5 倍。倍率で書くのは、絵を差し替えても古くならないため。
const DOT_PX: f32 = DOT_ART_PX * 1.5;

/// アセットが無いときの代替（ただの光る点）。人や車より小さく、同じ比率で上げる。
const DOT_FALLBACK_PX: f32 = 10.0;

/// 街ゆく人・車のスプライトを作る。本番もテストもこの1本を通る——湧かせる側を回すテストは
/// `SpriteAssets` が空で画像側の枝を通らないので、枝ごとにここで試す。
fn dot_sprite(handle: Option<&Handle<Image>>) -> Sprite {
    match handle {
        Some(h) => Sprite {
            image: h.clone(),
            custom_size: Some(Vec2::splat(DOT_PX)),
            ..default()
        },
        None => Sprite {
            color: Color::srgb(1.0, 0.95, 0.6),
            custom_size: Some(Vec2::splat(DOT_FALLBACK_PX)),
            ..default()
        },
    }
}

#[derive(Component)]
pub struct EdgeSprite(pub NodeId, pub NodeId);

/// ドット1つの結末（docs/07 §9.3: 遅い=帰りが遅い / drop=途中で消える）。
#[derive(Clone, Copy, PartialEq)]
enum DotFate {
    /// 往って還る（正常系）。応答が返るところまで見せる
    RoundTrip,
    /// 閉じた門の手前で弾かれて赤くなり戻る（SG拒否）
    Bounce,
    /// 過負荷で捨てられる——行き道の途中で赤くなって消える（応答が返らない）
    Dropped,
}

#[derive(Component)]
pub(crate) struct Dot {
    start: Vec2,
    end: Vec2,
    /// 0.0〜1.0 が行き、1.0〜2.0 が帰り（`Bounce`/`Dropped` は帰らない）
    t: f32,
    fate: DotFate,
    /// 帰り道にかかる秒数。混雑した建物ほど長い（遅さを「帰りの遅さ」で見せる）
    return_secs: f32,
    /// 色を1度だけ変えるためのフラグ（毎フレーム代入して変更検知を無駄に起こさない）
    recolored: bool,
}

#[derive(Resource, Default)]
pub struct DotSpawnAcc {
    acc: HashMap<(u32, u32), f32>,
    spawned: u64,
}

impl DotSpawnAcc {
    /// 走行を始めるたびに、端数と湧いた数の両方を捨てる——`spawned` は取りこぼしドットの
    /// 間引きにも使うので、持ち越すと走行ごとに演出が変わる
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// 辺の見た目（docs/41 §5-4）。発火の辺を同じ線で描くと「待っていない」ことが見えないので、
/// 色だけに頼らず（docs/28 §4.7）形（破線）で分ける。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeLook {
    /// 需要駆動——リクエストが通る道
    Solid,
    /// 発火——通り道ではなく、置いたことをきっかけに下流へ負荷が生まれる
    Dashed,
}

/// 破線1本ぶんの長さと、次の破線までの間隔（ワールド座標）。
const DASH_LEN: f32 = 10.0;
const DASH_GAP: f32 = 7.0;

/// 1本の辺の描き方（[`edge_draw`] の答え）。
pub struct EdgeDraw {
    pub color: Color,
    /// 各片の `(中心, 長さ)`。実線は1片・破線は複数
    pub pieces: Vec<(Vec2, f32)>,
}

/// 辺の基本の太さ。流量で太くする側もここを起点にする。
pub const EDGE_W: f32 = 3.0;

/// 走行中の辺の見え方（docs/50 §4.2 判断4）。設計中は変えない——前の走行の値が残ると
/// docs/24 §2「診断は現在形」に反する。
///
/// | いま | 見え方 | なぜ |
/// |---|---|---|
/// | 走らせていない | そのまま | 古い事実を残さない |
/// | 少しでも門で止まっている | 門の色（橙） | `edge_flows` に出ないので、ふつうの色だと「素通り」に見える |
/// | 流れている | 基本色 | 太さで主経路が読める |
/// | 走っているが流れていない | 暗くする | 繋いだが通っていないことを言う |
///
/// 色は「止まったぶん」を `flowing` より先に見る（一部だけ止まる辺も橙にする）。
/// 太さは「試した量」（通ったぶん ＋ 止まったぶん）の平方根——止まったぶんを外すと門を閉じた瞬間に
/// 細くなって「使わなくなった」に見え、線形だと小さい流量の辺が同じ細さに潰れる。
pub fn edge_live(
    base: Color,
    flow: &crate::play::ui::inspector::EdgeFlow,
    max_rps: f64,
) -> (Color, f32) {
    if !flow.ran {
        return (base, EDGE_W);
    }
    // 試した量——通ったぶんと止まったぶんの合計
    let tried = flow.flowing.unwrap_or(0.0) + flow.blocked.unwrap_or(0.0);
    let width = if tried > 0.0 && max_rps > 0.0 {
        let share = (tried / max_rps).clamp(0.0, 1.0);
        EDGE_W + 4.0 * (share as f32).sqrt()
    } else {
        EDGE_W
    };
    if flow.blocked.is_some() {
        // 門の警報（`ui::panels::alert`）と同じ橙。`flowing` より先に見る
        return (Color::srgb(1.0, 0.63, 0.24), width);
    }
    if flow.flowing.is_some() {
        return (base, width);
    }
    // 繋いだが通っていない——暗くするだけで、消しはしない
    let c = base.to_linear();
    (
        Color::srgb(c.red * 0.55, c.green * 0.55, c.blue * 0.55),
        EDGE_W,
    )
}

/// 建物の灯り（docs/50 §4.2 判断4）。`0%` と `69%` を同じ見た目にしないため段を分ける
/// （利用者指定・動きは足さない）:
///
/// | 段 | テクスチャ | 矩形 |
/// |---|---|---|
/// | 止まっている | 暗くする（消灯） | 暗い緑 |
/// | 働いている | 白（無着色） | 緑→黄 |
/// | 高負荷（70%〜） | 白→橙 | 黄 |
/// | 容量ごえ | 赤 | 赤 |
///
/// 「止まっている」の境目は利用率の桁の規則と同じ（`Utilization::idle`）——境目を2箇所で決めない。
pub fn node_tint(u: &crate::play::ui::inspector::Utilization, raw: f64, textured: bool) -> Color {
    if u.over {
        return Color::srgb(1.0, 0.25, 0.20);
    }
    let x = (raw as f32).clamp(0.0, 1.0);
    if textured {
        if u.idle {
            // 消灯——青みを残して「夜の建物」に見せる（灰にすると壊れて見える）
            Color::srgb(0.42, 0.44, 0.52)
        } else if x < 0.7 {
            Color::WHITE
        } else {
            // 白→オレンジ（テクスチャの絵柄を活かしたまま警告色を乗せる）
            Color::srgb(1.0, 1.0 - (x - 0.7) * 1.5, 0.85 - (x - 0.7) * 2.0)
        }
    } else if u.idle {
        Color::srgb(0.16, 0.30, 0.16)
    } else if x < 0.7 {
        Color::srgb(0.25 + x * 0.9, 0.80, 0.25)
    } else {
        Color::srgb(0.88, 0.80 - (x - 0.7) * 2.0, 0.20)
    }
}

/// 辺1本をどう描くか（純関数・docs/41 §5-4）。描く側に判断を書き写さない——
/// 切り出す前は「発火の辺も実線で描く」変異が生き残った。
pub fn edge_draw(look: EdgeLook, crossing: bool, from: Vec2, delta: Vec2) -> EdgeDraw {
    EdgeDraw {
        // 跨ぐ線は色を変える——同じ色だと「途中で切れた線」に見える
        color: match (crossing, look) {
            (true, _) => Color::srgb(0.55, 0.50, 0.30),
            // 発火は色も変えるが、見分けの拠り所は破線のほう
            (false, EdgeLook::Dashed) => Color::srgb(0.45, 0.55, 0.45),
            (false, EdgeLook::Solid) => Color::srgb(0.35, 0.38, 0.35),
        },
        pieces: match look {
            EdgeLook::Solid => vec![(from + delta / 2.0, delta.length())],
            EdgeLook::Dashed => dashes(from, delta),
        },
    }
}

/// 破線の刻み——各片の `(中心, 長さ)` を返す。短い辺でも必ず1片は出し（消えると「繋がっていない」に
/// 見える）、線からはみ出さない（最後の片は残りに合わせて縮める）。
pub fn dashes(from: Vec2, delta: Vec2) -> Vec<(Vec2, f32)> {
    let total = delta.length();
    if total <= 0.0 {
        return Vec::new();
    }
    let dir = delta / total;
    let mut out = Vec::new();
    let mut at = 0.0_f32;
    while at < total {
        let len = DASH_LEN.min(total - at);
        out.push((from + dir * (at + len / 2.0), len));
        at += DASH_LEN + DASH_GAP;
    }
    out
}

/// 線の1片（[`rebuild_edges`] が出す絵の中身）。前回と同じなら作り直さない（docs/71 R4-2）。
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePiece {
    pub a: NodeId,
    pub b: NodeId,
    pub color: Color,
    pub center: Vec2,
    pub len: f32,
    pub rotation: Quat,
}

/// 盤面と映し方から、描く線の片を全部並べる（純関数・docs/71 R4-2）。
///
/// 線の絵を決めるのはここだけ。[`rebuild_edges`] は、これが前回と変わったときだけ作り直す——
/// 門の開け閉めや型の変更のような外観だけの変更では、ここの答えは変わらない
pub fn edge_plan(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &sim_core::catalog::Catalog,
) -> Vec<EdgePiece> {
    let mut out = Vec::new();
    for (a, b) in city.graph.edges() {
        // 射影を通す（docs/28 §1.8）——Global は帯へ出るので、正本の座標だと建物と線がずれる
        let (Some(pa), Some(pb)) = (proj.display_pos(city, *a), proj.display_pos(city, *b)) else {
            continue;
        };
        // 映していない側へ伸びる線は「端」で止める（docs/28 §1.5）——消すと「外と繋がっていない」に見え、
        // 画面外へ引くと何の線か読めない。端の位置は `board_view::crossing_stub` の1本から取り、
        // 行き先の名前は `board_view::draw_crossing_labels` が同じ端へ出す
        let (shown_a, shown_b) = (proj.is_shown(*a), proj.is_shown(*b));
        if !shown_a && !shown_b {
            // どちらも映していない＝別のリージョンの中の線。出さない
            continue;
        }
        let crossing = shown_a != shown_b;
        let (from, delta) =
            match crate::play::rendering::board_view::crossing_stub(city, proj, catalog, *a, *b) {
                Some((stub, _)) => (stub.from, stub.tip - stub.from),
                None => {
                    let (wa, wb) = (cell_to_world(pa), cell_to_world(pb));
                    (wa, wb - wa)
                }
            };
        // 判断は `wiring::is_event_edge` の1本（docs/41 §5-4）——組を書き写すと破線にならない辺ができる
        let look = match (
            city.graph
                .node(*a)
                .and_then(|n| catalog.role_of(&n.service)),
            city.graph
                .node(*b)
                .and_then(|n| catalog.role_of(&n.service)),
        ) {
            (Some(ra), Some(rb)) if crate::board::wiring::is_event_edge(ra, rb) => EdgeLook::Dashed,
            _ => EdgeLook::Solid,
        };
        let rotation = Quat::from_rotation_z(delta.y.atan2(delta.x));
        let draw = edge_draw(look, crossing, from, delta);
        for (center, len) in draw.pieces {
            out.push(EdgePiece {
                a: *a,
                b: *b,
                color: draw.color,
                center,
                len,
                rotation,
            });
        }
    }
    out
}

/// 配線スプライトを引き直す。盤面か射影が変わったときだけ計画を立て（docs/71 R4-1）、
/// 計画が前回と同じなら作り直さない（R4-2）。
pub fn rebuild_edges(
    mut commands: Commands,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    existing: Query<Entity, With<EdgeSprite>>,
    // 前回描いた中身（docs/71 R4-2）
    mut drawn: Local<Vec<EdgePiece>>,
) {
    if !city.is_changed() && !proj.is_changed() {
        return;
    }
    let plan = edge_plan(&city, &proj, &catalog.0);
    // 数も見る——シーンの片付けなどで線が外から消えていたら、中身が同じでも描き直す
    if plan == *drawn && existing.iter().count() == plan.len() {
        return;
    }
    for e in &existing {
        commands.entity(e).despawn();
    }
    for piece in &plan {
        commands.spawn((
            crate::play::PlayScene,
            EdgeSprite(piece.a, piece.b),
            Sprite {
                color: piece.color,
                custom_size: Some(Vec2::new(piece.len, EDGE_W)),
                ..default()
            },
            Transform::from_translation(piece.center.extend(0.5)).with_rotation(piece.rotation),
        ));
    }
    *drawn = plan;
}

/// 過負荷の建物にボトルネック軸の印を重ねる（docs/05 §4「絵で出すのはボトルネック軸だけ」）。
/// 全軸同率（Generic）では出さない——赤いビルだけで足り、意味の無い印は情報過多になる。
///
/// 印は軸ごとの小さな図形（同梱フォントに絵文字が無いため）:
/// CPU=四角 / メモリ=横二本線 / IO=縦二本線 / ネット=三角。
pub fn draw_bottleneck_marks(
    mut gizmos: Gizmos,
    sim: Option<Res<SimRes>>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    assets: Res<SpriteAssets>,
) {
    let Some(report) = sim.as_ref().and_then(|s| s.last.as_ref()) else {
        return;
    };
    for (at, axis) in bottleneck_marks(report, &city, &proj, &catalog.0, &assets) {
        let c = Color::srgb(1.0, 0.85, 0.3);
        let r = 5.0;
        match axis {
            sim_core::Axis::Cpu => {
                gizmos.rect_2d(Isometry2d::from_translation(at), Vec2::splat(r * 1.6), c);
            }
            sim_core::Axis::Mem => {
                for dy in [-2.5, 2.5] {
                    gizmos.line_2d(at + Vec2::new(-r, dy), at + Vec2::new(r, dy), c);
                }
            }
            sim_core::Axis::DiskIo => {
                for dx in [-2.5, 2.5] {
                    gizmos.line_2d(at + Vec2::new(dx, -r), at + Vec2::new(dx, r), c);
                }
            }
            sim_core::Axis::Net => {
                let (a, b, d) = (
                    at + Vec2::new(0.0, r),
                    at + Vec2::new(-r, -r),
                    at + Vec2::new(r, -r),
                );
                gizmos.line_2d(a, b, c);
                gizmos.line_2d(b, d, c);
                gizmos.line_2d(d, a, c);
            }
        }
    }
}

/// ボトルネックの印を置く場所と軸（docs/71 R3-2 まとまり H）。過負荷かつ軸が特定できているものだけ。
///
/// 射影を通す（docs/30 §3.2）——描画・当たり判定・マス判定は同じ位置を読む（`board_view` の契約）。
/// `pos` を直読みすると `GLOBAL` 帯へ射影した建物の印が元の位置に出る。
pub(crate) fn bottleneck_marks(
    report: &sim_core::TickReport,
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &sim_core::catalog::Catalog,
    assets: &SpriteAssets,
) -> Vec<(Vec2, sim_core::Axis)> {
    report
        .node_stats
        .iter()
        .filter_map(|st| {
            let (true, Some(axis)) = (st.overloaded, st.bottleneck) else {
                return None;
            };
            let node = city.graph.node(st.id).filter(|_| proj.is_shown(st.id))?;
            let cell = proj.display_pos(city, st.id)?;
            let size =
                crate::play::rendering::buildings::appearance_size(&node.service, catalog, assets);
            let base = cell_to_world(cell);
            // 建物の頭の上（スプライトの上端よりさらに上）
            Some((Vec2::new(base.x, base.y + size.y + 9.0), axis))
        })
        .collect()
}

/// 直近tickのエッジ流量に比例してドットを湧かせる。
pub fn spawn_dots(
    mut commands: Commands,
    time: Res<Time>,
    sim: Option<Res<SimRes>>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    assets: Res<SpriteAssets>,
    mut acc: ResMut<DotSpawnAcc>,
) {
    let Some(sim) = sim.as_ref() else { return };
    // スキップ中・停止中は出さない。ドットは流量の瞬間表示なので積まない
    // （金額のコインは待ち行列へ積む）。捨てる処理は `tick_sim` 側にある
    if sim.paused || sim.skipped_this_frame {
        return;
    }
    let Some(report) = sim.last.as_ref() else {
        return;
    };
    // この tick の取りこぼし率を「行き道で消えるドット」で見せる。シムは辺ごとの drop を持たないので、
    // 全体比を各辺へ一様に当てる（描画層の近似）。
    // 基準は `requested`（docs/25 §5・入口 `TrafficSource` を足した要求量）——`demand_rps` で割ると、
    // 需要カーブ0のサンドボックスでは分母が0になり、取りこぼしが演出されない
    let drop_ratio = if report.requested_rps > 0.0 {
        (report.dropped_rps / report.requested_rps).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    // 混雑度（利用率）をノード別に引けるようにする。帰りの遅さに使う
    let util_of = |id: &NodeId| -> f32 {
        report
            .node_stats
            .iter()
            .find(|s| s.id == *id)
            .map(|s| s.utilization as f32)
            .unwrap_or(0.0)
    };
    let flows = report
        .edge_flows
        .iter()
        .map(|f| (f, false))
        .chain(report.blocked_flows.iter().map(|f| (f, true)));
    for ((from, to, rps), bounce) in flows {
        // 射影を通す（同上）。映していない側の辺には湧かせない
        let (Some(pa), Some(pb)) = (
            proj.display_pos(&city, *from)
                .filter(|_| proj.is_shown(*from)),
            proj.display_pos(&city, *to).filter(|_| proj.is_shown(*to)),
        ) else {
            continue;
        };
        let slot = acc.acc.entry((from.0, to.0)).or_insert(0.0);
        *slot += *rps as f32 * DOT_RATE * time.delta_secs();
        let count = slot.floor() as u32;
        *slot -= count as f32;
        let (wa, wb) = (cell_to_world(pa), cell_to_world(pb));
        // 帰りは行きの1倍〜（混雑で伸びる）。`congestion_factor` と同じ「利用率で伸びる」形にそろえる
        let return_secs = DOT_TRAVEL_SEC * (1.0 + util_of(to).min(3.0));
        for _ in 0..count {
            acc.spawned += 1;
            // リクエスト=街ゆく人（ときどき車）。アセットが無ければ光る点
            let person = assets.0.get("dot_person");
            let car = assets.0.get("dot_car");
            let handle = if acc.spawned.is_multiple_of(6) {
                car.or(person)
            } else {
                person
            };
            let sprite = dot_sprite(handle);
            // 取りこぼし率ぶんを決定的に間引いて「消えるドット」にする
            // （乱数を使わないのは、同じ観測から同じ絵が出るようにしたいため）
            let fate = if bounce {
                DotFate::Bounce
            } else if drop_ratio > 0.0 && (acc.spawned as f32 * drop_ratio).fract() < drop_ratio {
                DotFate::Dropped
            } else {
                DotFate::RoundTrip
            };
            commands.spawn((
                crate::play::PlayScene,
                Dot {
                    start: wa,
                    end: wb,
                    t: 0.0,
                    fate,
                    return_secs,
                    recolored: false,
                },
                sprite,
                Transform::from_translation(wa.extend(5.0)),
            ));
        }
    }
}

/// 拒否・失敗を示す赤。
const FAIL_RED: Color = Color::srgb(1.0, 0.2, 0.15);

/// ドットを進める。往復（docs/07 §9.3）: `t` は 0→1 が行き、1→2 が帰り。
/// 「遅い」を帰りの遅さで見せる——行きの速さは同じで、混雑した建物からの応答だけが遅れて返る。
pub(crate) fn move_dots(
    mut commands: Commands,
    time: Res<Time>,
    mut dots: Query<(Entity, &mut Dot, &mut Sprite, &mut Transform)>,
) {
    for (entity, mut dot, mut sprite, mut transform) in &mut dots {
        let outbound = dot.t < 1.0;
        // 行きは一定速度、帰りは混雑ぶん遅い
        let secs = if outbound {
            DOT_TRAVEL_SEC
        } else {
            dot.return_secs
        };
        dot.t += time.delta_secs() / secs;

        match dot.fate {
            // 門の手前(75%)で弾かれ、赤くなって戻る
            DotFate::Bounce => {
                if dot.t >= 1.0 {
                    commands.entity(entity).despawn();
                    continue;
                }
                let progress = if dot.t > 0.75 {
                    if !dot.recolored {
                        sprite.color = FAIL_RED;
                        dot.recolored = true;
                    }
                    0.75 - (dot.t - 0.75) * 0.6
                } else {
                    dot.t
                };
                transform.translation = dot.start.lerp(dot.end, progress).extend(5.0);
            }
            // 行き道の途中(60%)で赤くなり、そのまま消える（応答が返らない）
            DotFate::Dropped => {
                if dot.t >= 0.85 {
                    commands.entity(entity).despawn();
                    continue;
                }
                if dot.t > 0.6 && !dot.recolored {
                    sprite.color = FAIL_RED;
                    dot.recolored = true;
                }
                transform.translation = dot.start.lerp(dot.end, dot.t).extend(5.0);
            }
            // 往って還る。帰りは少し薄くして「応答」だと分かるようにする
            DotFate::RoundTrip => {
                if dot.t >= 2.0 {
                    commands.entity(entity).despawn();
                    continue;
                }
                let progress = if outbound { dot.t } else { 2.0 - dot.t };
                if !outbound && !dot.recolored {
                    sprite.color = Color::srgba(0.7, 0.9, 1.0, 0.85);
                    dot.recolored = true;
                }
                transform.translation = dot.start.lerp(dot.end, progress).extend(5.0);
            }
        }
    }
}

/// 課金の発生を示すコイン（docs/07 §9.4「建物単位の課金発生演出」）。請求カーブは合計しか見せないので、
/// ノード別コスト（`TickReport.node_costs`）を発生源にして、どの建物が金を食っているかを盤面で見せる。
#[derive(Component)]
pub(crate) struct Coin {
    from: Vec2,
    t: f32,
}

/// コインが浮き上がって消えるまでの秒数。
const COIN_RISE_SEC: f32 = 1.1;
/// コインの湧き量。$0.001 あたり1枚。
const COIN_PER_USD: f64 = 1000.0;
/// 1フレームに出す枚数の上限（見た目のため。溜まった分は次フレームへ回る）。
const COIN_PER_FRAME: usize = 4;
/// 待ち行列の上限。時間スキップの後に演出だけが何十秒も湧き続けるのを防ぐ。請求の正は請求カーブと
/// リザルトなので、演出は切り捨ててよい（切り捨てた数は `dropped`）。
const COIN_QUEUE_CAP: usize = 24;

/// コインの待ち行列と端数。1 tick のコストを1度だけ枚数へ変換する——フレームごとに積算すると、
/// FPS・再生速度で総枚数が変わる（請求額は決定的なのに演出だけが環境依存になる）。
#[derive(Resource, Default)]
pub struct CoinSpawnAcc {
    /// 最後に枚数へ変換した tick。同じ tick を二度消費しないための番号
    last_tick: Option<u32>,
    /// ノードごとの端数（1枚に届かなかった分は次tickへ繰り越す）
    carry: HashMap<u32, f64>,
    /// 湧かせ待ちのコイン（ノードごとの残り枚数）。先頭から1枚ずつ出し、出した建物は後ろへ回す
    /// （[`Self::take`]）——決定的で、どの建物にも順番が来る
    queue: std::collections::VecDeque<(NodeId, usize)>,
    /// 上限で切り捨てた枚数（テスト・デバッグ用）
    dropped: usize,
}

impl CoinSpawnAcc {
    /// この tick のノード別コストを枚数へ変換して待ち行列へ積む。
    /// 同じ `t_min` で二度呼ばれても2回目は何もしない（`false` を返す）。
    fn ingest(&mut self, t_min: u32, node_costs: &[(NodeId, f64)]) -> bool {
        if self.last_tick == Some(t_min) {
            return false;
        }
        self.last_tick = Some(t_min);
        for (id, usd) in node_costs {
            let carry = self.carry.entry(id.0).or_insert(0.0);
            *carry += *usd * COIN_PER_USD;
            let count = carry.floor().max(0.0) as usize;
            *carry -= count as f64;
            if count == 0 {
                continue;
            }
            match self.queue.iter_mut().find(|(qid, _)| qid == id) {
                Some((_, n)) => *n += count,
                None => self.queue.push_back((*id, count)),
            }
        }
        // 溜まりすぎた分は捨てる（時間スキップ対策）
        for (_, n) in self.queue.iter_mut() {
            if *n > COIN_QUEUE_CAP {
                self.dropped += *n - COIN_QUEUE_CAP;
                *n = COIN_QUEUE_CAP;
            }
        }
        true
    }

    /// 待ち行列から最大 `COIN_PER_FRAME` 枚を、建物ごとに1枚ずつ順番に取り出す。
    ///
    /// 出した建物は列の後ろへ回す。先頭の建物から上限まで取ると、待ち行列が溜まったまま（x5 では
    /// 毎 tick 補充される）先頭の建物だけが枠を取り続け、ほかの建物にはいつまでも出ない
    /// （2026-12-22 実機指摘「x5 にすると黄色い縦棒が出ない」）。
    fn take(&mut self) -> Vec<NodeId> {
        let mut out = Vec::new();
        while out.len() < COIN_PER_FRAME {
            let Some((id, n)) = self.queue.pop_front() else {
                break;
            };
            out.push(id);
            if n > 1 {
                self.queue.push_back((id, n - 1));
            }
        }
        out
    }

    /// `keep` が通さない建物の分を待ち行列から外す（映していない建物）。
    ///
    /// 取り出してから描かずに捨てると、その分だけ1フレームの枠が空振りになる。端数は残す——
    /// 映し直したときに、費用と枚数の比が崩れない。
    fn keep_only(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.queue.retain(|(id, _)| keep(*id));
    }

    /// `final_t` までを捨てて、処理済みとして記録する（時間スキップ用）。
    ///
    /// 待ち行列と端数は捨てるが `last_tick` は残す——`clear()` だと、スキップ後も `last` が最終 tick の
    /// ままなので、次のフレームで同じ tick をもう一度変換してしまう。捨てるのと忘れるのは別の操作。
    pub(crate) fn discard_through(&mut self, final_t: u32) {
        self.queue.clear();
        self.carry.clear();
        self.last_tick = Some(final_t);
    }

    /// 走行を始めるたびに端数まで含めて捨てる——残すと、前の走行のコストが次の走行の1枚目になる。
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// ノード別コストに応じてコインを湧かせる。変換（tick→枚数）は1 tick につき1回、
/// 湧かせ（枚数→実体）は見た目のために数フレームへ分散する。
pub fn spawn_coins(
    mut commands: Commands,
    sim: Option<Res<SimRes>>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    assets: Res<SpriteAssets>,
    mut acc: ResMut<CoinSpawnAcc>,
) {
    let Some(sim) = sim.as_ref() else { return };
    let Some(report) = sim.last.as_ref() else {
        return;
    };
    // 時間スキップ中は演出を省略する（docs/07 §1）。判定は `skip_to` ではなく `skipped_this_frame`
    // （`tick_sim` が `take()` で消費した後に来るので `skip_to` は必ず None）。
    // ここで `clear()` しない——捨てる処理は `tick_sim` の `discard_through` が済ませている
    if sim.skipped_this_frame {
        return;
    }
    // 変換は停止中でも行う——警報の tick は `last` の更新と同時に `paused = true` になるので、
    // 変換しないとその tick のコストが次 tick で上書きされ、請求と食い違う
    acc.ingest(report.t_min, &report.node_costs);
    // 湧かせだけ停止中は止める。待ち行列に残るので、再開すれば続きから出る
    if sim.paused {
        return;
    }
    // 映していない建物の分は先に外す——取り出してから捨てると、映している建物の枠が減る
    let visible = |id: NodeId| proj.display_pos(&city, id).filter(|_| proj.is_shown(id));
    acc.keep_only(|id| visible(id).is_some());
    for (i, id) in acc.take().into_iter().enumerate() {
        // 射影を通す（同上）
        let Some(cell) = visible(id) else {
            continue;
        };
        let base = cell_to_world(cell);
        // 建物の上あたりから、少し横にばらして出す（重なって1枚に見えないように）
        let offset = Vec2::new((i as f32 - 1.5) * 6.0, 18.0);
        let sprite = match assets.0.get("coin") {
            Some(h) => Sprite {
                image: h.clone(),
                custom_size: Some(Vec2::splat(10.0)),
                ..default()
            },
            None => Sprite {
                color: Color::srgb(1.0, 0.85, 0.3),
                custom_size: Some(Vec2::splat(4.0)),
                ..default()
            },
        };
        commands.spawn((
            crate::play::PlayScene,
            Coin {
                from: base + offset,
                t: 0.0,
            },
            sprite,
            Transform::from_translation((base + offset).extend(6.0)),
        ));
    }
}

/// コインを浮き上がらせて薄くしながら消す。
fn move_coins(
    mut commands: Commands,
    time: Res<Time>,
    mut coins: Query<(Entity, &mut Coin, &mut Sprite, &mut Transform)>,
) {
    for (entity, mut coin, mut sprite, mut transform) in &mut coins {
        coin.t += time.delta_secs() / COIN_RISE_SEC;
        if coin.t >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        transform.translation = (coin.from + Vec2::new(0.0, coin.t * 22.0)).extend(6.0);
        sprite.color = sprite.color.with_alpha(1.0 - coin.t);
    }
}

/// キューの滞留バー（SQS の上に表示。積むほど伸びて赤くなる）。
#[derive(Component)]
pub struct QueueBar(pub NodeId);

fn queue_bar_visual(len: f64) -> (Vec2, Color) {
    let fill = ((len / 3000.0).clamp(0.05, 1.0)) as f32;
    let size = Vec2::new(6.0 + fill * 44.0, 5.0);
    let color = Color::srgb(0.95, 0.75 - fill * 0.55, 0.15);
    (size, color)
}

pub fn update_queue_bars(
    mut commands: Commands,
    sim: Option<Res<SimRes>>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut bars: Query<(Entity, &QueueBar, &mut Sprite, &mut Transform)>,
) {
    let stats = sim
        .as_ref()
        .and_then(|s| s.last.as_ref())
        .map(|r| r.node_stats.clone())
        .unwrap_or_default();
    let mut seen: Vec<NodeId> = Vec::new();
    for (entity, bar, mut sprite, mut transform) in &mut bars {
        let stat = stats.iter().find(|n| n.id == bar.0);
        // 射影を通す（同上）
        match (
            stat,
            proj.display_pos(&city, bar.0)
                .filter(|_| proj.is_shown(bar.0)),
        ) {
            (Some(ns), Some(cell)) if ns.queue_len > 0.5 => {
                seen.push(bar.0);
                let (size, color) = queue_bar_visual(ns.queue_len);
                sprite.custom_size = Some(size);
                sprite.color = color;
                transform.translation = (cell_to_world(cell) + Vec2::new(0.0, 26.0)).extend(8.0);
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    for ns in &stats {
        if ns.queue_len > 0.5
            && !seen.contains(&ns.id)
            && let Some(cell) = proj
                .display_pos(&city, ns.id)
                .filter(|_| proj.is_shown(ns.id))
        {
            let (size, color) = queue_bar_visual(ns.queue_len);
            commands.spawn((
                crate::play::PlayScene,
                QueueBar(ns.id),
                Sprite {
                    color,
                    custom_size: Some(size),
                    ..default()
                },
                Transform::from_translation(
                    (cell_to_world(cell) + Vec2::new(0.0, 26.0)).extend(8.0),
                ),
            ));
        }
    }
}

/// 実行中: 利用率でノードを着色。
/// 矩形プレースホルダは緑→黄→赤、テクスチャ建物は白（無着色）→黄→赤のティントで表現する。
pub(crate) fn tint_nodes_by_load(
    sim: Option<Res<SimRes>>,
    city: Res<CityGraph>,
    assets: Res<SpriteAssets>,
    mut nodes: Query<(&NodeSprite, &mut Sprite)>,
) {
    let Some(report) = sim.as_ref().and_then(|s| s.last.as_ref()) else {
        return;
    };
    let utils: HashMap<NodeId, (f64, bool)> = report
        .node_stats
        .iter()
        .map(|s| (s.id, (s.utilization, s.overloaded)))
        .collect();
    for (marker, mut sprite) in &mut nodes {
        let Some((util, overloaded)) = utils.get(&marker.0) else {
            continue;
        };
        let textured = city
            .graph
            .node(marker.0)
            .is_some_and(|n| assets.0.contains_key(&n.service.service));
        // 判断は `node_tint` の1本（docs/50 §4.2 判断4）。境目は利用率の桁の規則と同じものを使う
        let mut u = crate::play::ui::inspector::utilization(*util);
        u.over = *overloaded;
        sprite.color = node_tint(&u, *util, textured);
    }
}

/// 実行中: 流れている辺を太く、門で止まっている辺を橙に、通っていない辺を暗くする。
///
/// [`rebuild_edges`] は盤面・射影が変わったときしか作り直さないので、tick ごとに変わるものはここが持つ。
/// 判断は [`edge_live`] の1本——ここに書き写すと試験が届かない。
pub(crate) fn light_edges_by_flow(
    sim: Option<Res<SimRes>>,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    mut edges: Query<(&EdgeSprite, &mut Sprite)>,
) {
    let last = sim.as_ref().and_then(|s| s.last.as_ref());
    // 基準は「この tick でいちばん試した量の多い辺」——絶対値だと需要の小さいミッションで全部細くなる。
    // 止まったぶんも数える（`edge_flows` だけだと、門を閉じた辺が最大の太さに張り付く）
    let max_rps = last
        .map(|r| {
            r.edge_flows
                .iter()
                .chain(r.blocked_flows.iter())
                .map(|(_, _, v)| *v)
                .fold(0.0, f64::max)
        })
        .unwrap_or(0.0);
    for (marker, mut sprite) in &mut edges {
        // 基本色は `edge_draw` から取り直す——2箇所で色を決めない
        let look = match (
            city.graph
                .node(marker.0)
                .and_then(|n| catalog.0.role_of(&n.service)),
            city.graph
                .node(marker.1)
                .and_then(|n| catalog.0.role_of(&n.service)),
        ) {
            (Some(ra), Some(rb)) if crate::board::wiring::is_event_edge(ra, rb) => EdgeLook::Dashed,
            _ => EdgeLook::Solid,
        };
        let crossing = proj.is_shown(marker.0) != proj.is_shown(marker.1);
        let base = edge_draw(look, crossing, Vec2::ZERO, Vec2::X).color;
        let flow = crate::play::ui::inspector::edge_flow(last, marker.0, marker.1);
        let (color, width) = edge_live(base, &flow, max_rps);
        sprite.color = color;
        if let Some(size) = sprite.custom_size.as_mut() {
            size.y = width;
        }
    }
}

/// 設計フェーズ: 辺を基本の姿へ戻す（docs/50 束4）——戻さないと前の走行の太さと色が残る
/// （docs/24 §2「診断は現在形」）。`reset_visuals` とまとめると引数が増えすぎるので別のシステムにする。
pub(crate) fn reset_edge_visuals(
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<crate::content::CatalogRes>,
    mut edges: Query<(&EdgeSprite, &mut Sprite)>,
) {
    for (marker, mut sprite) in &mut edges {
        let look = match (
            city.graph
                .node(marker.0)
                .and_then(|n| catalog.0.role_of(&n.service)),
            city.graph
                .node(marker.1)
                .and_then(|n| catalog.0.role_of(&n.service)),
        ) {
            (Some(ra), Some(rb)) if crate::board::wiring::is_event_edge(ra, rb) => EdgeLook::Dashed,
            _ => EdgeLook::Solid,
        };
        let crossing = proj.is_shown(marker.0) != proj.is_shown(marker.1);
        sprite.color = edge_draw(look, crossing, Vec2::ZERO, Vec2::X).color;
        if let Some(size) = sprite.custom_size.as_mut() {
            size.y = EDGE_W;
        }
    }
}

/// 設計フェーズ: 基本色（テクスチャ=白、矩形=サービス色）に戻し、残ったドットを掃除する。
pub(crate) fn reset_visuals(
    mut commands: Commands,
    city: Res<CityGraph>,
    assets: Res<SpriteAssets>,
    mut nodes: Query<(&NodeSprite, &mut Sprite)>,
    dots: Query<Entity, With<Dot>>,
    coins: Query<Entity, With<Coin>>,
) {
    for (marker, mut sprite) in &mut nodes {
        if let Some(node) = city.graph.node(marker.0) {
            sprite.color = if assets.0.contains_key(&node.service.service) {
                Color::WHITE
            } else {
                service_color(&node.service.service)
            };
        }
    }
    for e in &dots {
        commands.entity(e).despawn();
    }
    for e in &coins {
        commands.entity(e).despawn();
    }
}

#[cfg(test)]
mod tests {

    use crate::play::ui::inspector::{EdgeFlow, utilization};

    // =========================================================================
    // 止まっている建物と、よく働いている建物を見分ける（docs/50 §4.2 判断4）
    // =========================================================================

    /// `0%` と `69%` を同じ見た目にしない（70% 未満を一律に無着色にしていた）。
    #[test]
    fn a_stopped_building_does_not_look_like_a_busy_one() {
        let stopped = node_tint(&utilization(0.0), 0.0, true);
        let busy = node_tint(&utilization(0.69), 0.69, true);
        assert_ne!(stopped, busy, "⚠️ 止まっている建物と 69% が同じ色");
        // 消灯は暗い
        let l = stopped.to_linear();
        assert!(l.red < 0.6 && l.green < 0.6, "消灯が暗くない: {stopped:?}");
        // 矩形の側でも同じ（絵を外したときの姿）
        assert_ne!(
            node_tint(&utilization(0.0), 0.0, false),
            node_tint(&utilization(0.69), 0.69, false)
        );
    }

    /// 「止まっている」の境目は利用率の桁の規則と同じ——2箇所で決めると、表示と灯りが食い違う。
    #[test]
    fn the_light_and_the_number_use_the_same_boundary() {
        let stopped = node_tint(&utilization(0.0), 0.0, true);
        for u in [0.000_01, 0.002, 0.3, 0.69] {
            // 数字が `0%` でないなら、灯りも消灯ではない
            assert_ne!(utilization(u).text, "0%", "u={u}");
            assert_ne!(node_tint(&utilization(u), u, true), stopped, "u={u} が消灯");
        }
    }

    /// 容量ごえは赤（桁の規則の `over` から来る）。
    #[test]
    fn an_overloaded_building_is_red() {
        let mut u = utilization(1.4);
        u.over = true;
        let c = node_tint(&u, 1.4, true).to_linear();
        assert!(c.red > c.green && c.red > c.blue, "赤くない");
    }

    // =========================================================================
    // 辺は走行中だけ姿を変える（docs/50 §4.2 判断4）
    // =========================================================================

    fn base() -> Color {
        Color::srgb(0.35, 0.38, 0.35)
    }

    /// 走らせていない辺は触らない（docs/24 §2「診断は現在形」）。
    #[test]
    fn a_link_keeps_its_look_until_the_sim_runs() {
        let flow = EdgeFlow {
            ran: false,
            flowing: None,
            blocked: None,
        };
        let (c, w) = edge_live(base(), &flow, 100.0);
        assert_eq!(c, base());
        assert_eq!(w, EDGE_W);
    }

    /// 流れている辺は太くなり、通っていない辺は暗くなる。
    #[test]
    fn a_flowing_link_is_thicker_than_an_idle_one() {
        let flowing = EdgeFlow {
            ran: true,
            flowing: Some(100.0),
            blocked: None,
        };
        let idle = EdgeFlow {
            ran: true,
            flowing: None,
            blocked: None,
        };
        let (_, wf) = edge_live(base(), &flowing, 100.0);
        let (ci, wi) = edge_live(base(), &idle, 100.0);
        assert!(wf > wi, "流れている辺が太くない: {wf} 対 {wi}");
        assert_ne!(ci, base(), "通っていない辺が基本色のまま");
        // 小さい流量も細さで潰れない（平方根で効かせている）
        let small = EdgeFlow {
            ran: true,
            flowing: Some(1.0),
            blocked: None,
        };
        let (_, ws) = edge_live(base(), &small, 100.0);
        assert!(ws > wi, "小さい流量が「流れていない」と同じ太さ");
        assert!(ws < wf, "小さい流量が最大と同じ太さ");
    }

    /// 門で止まっている辺は、流れていない辺と別の姿にする——`blocked_flows` は `edge_flows` に出ないので、
    /// 暗いままだと「使っていない線」に見える。
    #[test]
    fn a_blocked_link_does_not_look_unused() {
        let blocked = EdgeFlow {
            ran: true,
            flowing: None,
            blocked: Some(20.0),
        };
        let idle = EdgeFlow {
            ran: true,
            flowing: None,
            blocked: None,
        };
        let (cb, _) = edge_live(base(), &blocked, 100.0);
        let (ci, _) = edge_live(base(), &idle, 100.0);
        assert_ne!(cb, ci, "門で止まっている辺が「通っていない」と同じ色");
        // 警報と同じ橙
        let l = cb.to_linear();
        assert!(
            l.red > l.green && l.green > l.blue,
            "門の色ではない: {cb:?}"
        );
    }

    /// 一部だけ門で止まる辺も橙にする（`edge_live` が `flowing` を先に返すと、ふつうの色になる）。
    #[test]
    fn a_partly_blocked_link_is_still_orange() {
        let both = EdgeFlow {
            ran: true,
            flowing: Some(5.0),
            blocked: Some(15.0),
        };
        let flowing = EdgeFlow {
            ran: true,
            flowing: Some(5.0),
            blocked: None,
        };
        let (cb, wb) = edge_live(base(), &both, 100.0);
        let (cf, wf) = edge_live(base(), &flowing, 100.0);
        assert_ne!(cb, cf, "⚠️ 一部だけ止まっている辺がふつうの色");
        let l = cb.to_linear();
        assert!(
            l.red > l.green && l.green > l.blue,
            "門の色ではない: {cb:?}"
        );
        // 太さは「試した量」——止まったぶんを外すと、門を閉じた瞬間に細くなる
        assert!(wb > wf, "止まったぶんが太さに入っていない: {wb} 対 {wf}");
    }

    /// 発火の辺は破線（docs/41 §5-4）——色だけに頼らない（docs/28 §4.7）。
    #[test]
    fn a_fire_edge_is_drawn_as_more_than_one_piece() {
        let d = Vec2::new(100.0, 0.0);
        assert!(
            edge_draw(EdgeLook::Dashed, false, Vec2::ZERO, d)
                .pieces
                .len()
                > 1,
            "1本の線のまま"
        );
        // 需要駆動は1本のまま
        assert_eq!(
            edge_draw(EdgeLook::Solid, false, Vec2::ZERO, d)
                .pieces
                .len(),
            1
        );
        // 色も違うが、拠り所は形のほう
        assert_ne!(
            edge_draw(EdgeLook::Dashed, false, Vec2::ZERO, d).color,
            edge_draw(EdgeLook::Solid, false, Vec2::ZERO, d).color
        );
    }

    /// 短い辺でも消えない——消えると「繋がっていない」に見える。
    #[test]
    fn a_very_short_fire_edge_still_shows_something() {
        for len in [0.5, 1.0, 3.0, DASH_LEN - 0.1] {
            let pieces = dashes(Vec2::ZERO, Vec2::new(len, 0.0));
            assert_eq!(pieces.len(), 1, "長さ {len} で {pieces:?}");
            assert!((pieces[0].1 - len).abs() < 1e-5, "長さ {len}: {pieces:?}");
        }
        assert!(
            dashes(Vec2::ZERO, Vec2::ZERO).is_empty(),
            "長さ0で片を出した"
        );
    }

    /// 線からはみ出さない——最後の片は残りに合わせて縮む。
    #[test]
    fn the_dashes_stay_inside_the_line() {
        let (from, delta) = (Vec2::new(10.0, 20.0), Vec2::new(63.0, 0.0));
        let total = delta.length();
        for (center, len) in dashes(from, delta) {
            let start = center.x - len / 2.0 - from.x;
            assert!(start >= -1e-5, "手前へはみ出した: {start}");
            assert!(
                start + len <= total + 1e-5,
                "先へはみ出した: {}",
                start + len
            );
        }
    }

    /// 隙間が在る——合計が線の長さと同じなら実線と見分けが付かない。
    #[test]
    fn the_dashes_leave_gaps() {
        let delta = Vec2::new(100.0, 0.0);
        let drawn: f32 = dashes(Vec2::ZERO, delta).iter().map(|(_, l)| *l).sum();
        assert!(drawn < delta.length() * 0.8, "隙間が足りない: {drawn}");
    }

    /// 斜めでも線の上に乗る（アイソ投影の辺は必ず斜め）。
    #[test]
    fn the_dashes_follow_a_diagonal_line() {
        let (from, delta) = (Vec2::new(-5.0, 7.0), Vec2::new(40.0, 30.0));
        let dir = delta.normalize();
        for (center, _) in dashes(from, delta) {
            let along = (center - from).dot(dir);
            let off = (center - from) - dir * along;
            assert!(off.length() < 1e-4, "線から外れた: {off:?}");
        }
    }
    use super::*;
    use crate::play::simulation::run::SimRes;
    use sim_core::{Catalog, Mission, Simulation};

    const M1: &str = include_str!("../../../../../assets/missions/mission01.ron");

    fn n(i: u32) -> NodeId {
        NodeId(i)
    }

    /// 実システム相当の最小App（`tick_sim` → 演出 の順序込み）。
    ///
    /// 純関数のテストでは結線の間違い（停止中に変換しない・スキップ判定が消費済みの値を見る）を
    /// 捕まえられないので、実際のシステムを実際の順序で回す。
    fn test_app() -> App {
        let mission = Mission::from_ron(M1).expect("mission");
        let catalog = Catalog::slice_default();
        let graph = mission.initial.to_graph();
        let mut city = CityGraph {
            graph,
            pos: default(),
            change_count: 0,
            default_region: mission.default_region().map(|s| s.to_owned()),
            // 映す集合は `BoardProjection` が持つ（既定は「全部」）
        };
        let ids: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
        for (i, id) in ids.into_iter().enumerate() {
            city.pos.insert(id, (i as i32 * 3, 1));
        }
        let sim = Simulation::new(mission.clone(), catalog.clone(), city.graph.clone());

        let mut app = App::new();
        // 実時間を読ませない——`TimePlugin` を外して `Time` を自分で入れ、`delta` を 0 に保つ。
        // 実時間だと、負荷が高いときだけ通常 tick が進み `no_coins_appear_on_the_frame_after_a_skip` が
        // 揺れる。シムは試験が明示的に進める（`advance_one_tick` / `skip_to` / `paused`）
        app.add_plugins((
            MinimalPlugins.build().disable::<bevy::time::TimePlugin>(),
            bevy::state::app::StatesPlugin,
        ))
        .insert_resource(Time::<()>::default())
        .insert_state(crate::play::Phase::Run)
        // 本番と同じゲート（GameState と前面の窓）を通す
        .insert_state(crate::GameState::InGame)
        .init_resource::<crate::dialogs::FrontDialog>()
        .insert_resource(crate::content::MissionRes(mission))
        .insert_resource(crate::content::CatalogRes(catalog))
        .insert_resource(city)
        // 見せ方は盤面と別 Resource（docs/59 §17.4）
        .init_resource::<crate::play::rendering::board_view::BoardProjection>()
        .insert_resource(SpriteAssets::default())
        .insert_resource(SimRes::new(sim, false))
        .init_resource::<DotSpawnAcc>()
        .init_resource::<CoinSpawnAcc>()
        .add_systems(
            Update,
            crate::play::simulation::run::tick_sim.run_if(in_state(crate::play::Phase::Run)),
        );
        // 本番と同じ登録関数を使う——組み直すと順序の書き忘れを見逃す
        add_effect_systems(&mut app);
        app
    }

    fn coin_count(app: &mut App) -> usize {
        app.world_mut().query::<&Coin>().iter(app.world()).count()
    }

    fn dot_count(app: &mut App) -> usize {
        app.world_mut().query::<&Dot>().iter(app.world()).count()
    }

    /// PNG の IHDR から寸法を読む（画像デコーダを足さずに済ませる）。
    fn png_size(path: &str) -> (u32, u32) {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path} が読めない: {e}"));
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{path} がPNGでない");
        let at = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().expect("IHDR"));
        (at(16), at(20))
    }

    /// 建物ごとの色と、辺ごとの（色・太さ）
    type Looks = (Vec<(NodeId, Color)>, Vec<((NodeId, NodeId), Color, f32)>);

    /// 走行中の建物の灯りと辺の太さ・色は純関数から出て、設計へ戻すと元の姿に戻る
    /// （docs/50 §4.2 判断4・判断8・docs/71 R3-2 まとまり H）。
    ///
    /// 本物の `tint_nodes_by_load`・`light_edges_by_flow` と、戻す `reset_visuals`・`reset_edge_visuals` を回す。
    /// 期待値は純関数（`node_tint`・`utilization`・`edge_live`）から出す——系統が判断を書き写すと食い違う。
    /// 走行中だけ回ること・設計へ抜けるときに戻すことの登録は `tests/system_params.rs` が本物の `PlayPlugin` で見る
    #[test]
    fn the_running_look_comes_from_the_pure_functions_and_resets() {
        use bevy::ecs::system::RunSystemOnce;

        let mut app = test_app();
        app.world_mut()
            .resource_mut::<SimRes>()
            .advance_one_tick(&[]);
        let ids: Vec<NodeId> = app
            .world()
            .resource::<CityGraph>()
            .graph
            .nodes()
            .iter()
            .map(|n| n.id)
            .collect();
        assert!(ids.len() >= 3, "前提: 建物が3つ以上ある");
        let raws = [0.0, 0.5, 1.5];
        {
            let mut sim = app.world_mut().resource_mut::<SimRes>();
            let r = sim.last.as_mut().expect("1 tick 回した");
            for (i, st) in r.node_stats.iter_mut().enumerate() {
                st.utilization = raws[i % raws.len()];
                st.overloaded = st.utilization > 1.0;
            }
            r.edge_flows = ids
                .windows(2)
                .enumerate()
                .map(|(i, w)| (w[0], w[1], 100.0 * (i + 1) as f64))
                .collect();
            r.blocked_flows = vec![(ids[0], ids[2], 50.0)];
        }
        let world = app.world_mut();
        for id in &ids {
            world.spawn((
                crate::play::rendering::buildings::NodeSprite(*id),
                Sprite::from_color(Color::BLACK, Vec2::ONE),
            ));
        }
        for w in ids.windows(2) {
            world.spawn((
                EdgeSprite(w[0], w[1]),
                Sprite::from_color(Color::BLACK, Vec2::new(10.0, 1.0)),
            ));
        }
        let looks = |world: &mut World| -> Looks {
            let nodes = world
                .query::<(&crate::play::rendering::buildings::NodeSprite, &Sprite)>()
                .iter(world)
                .map(|(n, s)| (n.0, s.color))
                .collect();
            let edges = world
                .query::<(&EdgeSprite, &Sprite)>()
                .iter(world)
                .map(|(e, s)| ((e.0, e.1), s.color, s.custom_size.expect("大きさがある").y))
                .collect();
            (nodes, edges)
        };
        // 設計の姿（戻す系統が作る）
        world.run_system_once(reset_visuals).expect("回る");
        world.run_system_once(reset_edge_visuals).expect("回る");
        let at_rest = looks(world);
        for (_, _, width) in &at_rest.1 {
            assert_eq!(*width, EDGE_W, "設計の辺の太さが違う");
        }
        // 走行中の姿
        world.run_system_once(tint_nodes_by_load).expect("回る");
        world.run_system_once(light_edges_by_flow).expect("回る");
        let running = looks(world);
        let report = world.resource::<SimRes>().last.clone().expect("在る");
        for (id, color) in &running.0 {
            let st = report
                .node_stats
                .iter()
                .find(|s| s.id == *id)
                .expect("観測がある");
            let mut u = crate::play::ui::inspector::utilization(st.utilization);
            u.over = st.overloaded;
            assert_eq!(
                *color,
                node_tint(&u, st.utilization, false),
                "建物の灯りが純関数と違う"
            );
        }
        let max_rps = report
            .edge_flows
            .iter()
            .chain(report.blocked_flows.iter())
            .map(|(_, _, v)| *v)
            .fold(0.0, f64::max);
        for ((a, b), color, width) in &running.1 {
            let base = at_rest
                .1
                .iter()
                .find(|(e, _, _)| *e == (*a, *b))
                .expect("在る")
                .1;
            let flow = crate::play::ui::inspector::edge_flow(Some(&report), *a, *b);
            assert_eq!(
                (*color, *width),
                edge_live(base, &flow, max_rps),
                "辺の見え方が純関数と違う"
            );
        }
        // 前提: 走行中の姿が設計の姿と違う（同じなら、この試験は何も見ていない）
        assert_ne!(running.0, at_rest.0, "前提: 走行中に建物の灯りが変わる");
        assert_ne!(running.1, at_rest.1, "前提: 走行中に辺の見え方が変わる");
        // 設計へ戻す
        world.run_system_once(reset_visuals).expect("回る");
        world.run_system_once(reset_edge_visuals).expect("回る");
        assert_eq!(looks(world), at_rest, "設計へ戻しても走行中の姿が残った");
    }

    /// 盤面に描く印は、射影した位置に出て、映していない建物には出ない
    /// （docs/30 §3.2・docs/71 R3-2 まとまり H）。
    ///
    /// 建物を全部 `GLOBAL` 帯へ射影し、1つを映さず、本物の4系統（待ち行列・コイン・ドット・
    /// ボトルネックの印）を回す。`tick_sim` は回さない——ここで作った観測が上書きされる。
    #[test]
    fn every_effect_is_drawn_where_the_building_is_shown() {
        use crate::play::rendering::board_view::{BoardProjection, GLOBAL_ROW};
        use bevy::ecs::system::RunSystemOnce;

        let mut app = test_app();
        app.world_mut()
            .resource_mut::<SimRes>()
            .advance_one_tick(&[]);
        let ids: Vec<NodeId> = app
            .world()
            .resource::<CityGraph>()
            .graph
            .nodes()
            .iter()
            .map(|n| n.id)
            .collect();
        assert!(ids.len() >= 3, "前提: 建物が3つ以上ある");
        let hidden = *ids.last().expect("在る");
        let shown: Vec<NodeId> = ids.iter().copied().filter(|id| *id != hidden).collect();
        {
            let mut proj = app.world_mut().resource_mut::<BoardProjection>();
            proj.display = ids
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, (i as i32 * 2 + 1, GLOBAL_ROW)))
                .collect();
            proj.shown = Some(shown.iter().copied().collect());
        }
        let base = |app: &App, id: NodeId| {
            cell_to_world(app.world().resource::<BoardProjection>().display[&id])
        };
        // 前提: 射影した位置は元の位置と違う（同じなら射影を見分けられない）
        for id in &ids {
            let pos = app.world().resource::<CityGraph>().pos[id];
            assert_ne!(
                cell_to_world(pos),
                base(&app, *id),
                "前提: 射影で場所が変わる"
            );
        }
        {
            let mut sim = app.world_mut().resource_mut::<SimRes>();
            let r = sim.last.as_mut().expect("1 tick 回した");
            for st in &mut r.node_stats {
                st.queue_len = 100.0;
                st.overloaded = true;
                st.bottleneck = Some(sim_core::Axis::Cpu);
            }
            r.edge_flows = ids.windows(2).map(|w| (w[0], w[1], 1000.0)).collect();
            r.edge_flows.push((ids[0], hidden, 1000.0));
            r.blocked_flows.clear();
            r.node_costs = ids.iter().map(|id| (*id, 2.0 / COIN_PER_USD)).collect();
        }
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(100));
        let world = app.world_mut();
        world.run_system_once(update_queue_bars).expect("回る");
        world.run_system_once(spawn_dots).expect("回る");
        for _ in 0..ids.len() {
            world.run_system_once(spawn_coins).expect("回る");
        }

        // 待ち行列: 映した建物ごとに1本、射影した位置の上
        let bars: Vec<(NodeId, Vec2)> = world
            .query::<(&QueueBar, &Transform)>()
            .iter(world)
            .map(|(b, t)| (b.0, t.translation.truncate()))
            .collect();
        assert_eq!(
            bars.len(),
            shown.len(),
            "待ち行列の数が映した建物と違う: {bars:?}"
        );
        for (id, at) in &bars {
            assert_ne!(*id, hidden, "映していない建物に待ち行列が出た");
            assert_eq!(
                *at,
                base(&app, *id) + Vec2::new(0.0, 26.0),
                "待ち行列が射影の位置に無い"
            );
        }
        // コイン: 映した建物ごとに2枚、射影した位置から決まった間隔で
        let world = app.world_mut();
        let coins: Vec<Vec2> = world.query::<&Coin>().iter(world).map(|c| c.from).collect();
        assert_eq!(coins.len(), shown.len() * 2, "コインの数が違う: {coins:?}");
        for from in &coins {
            let fits = |id: NodeId| {
                (0..COIN_PER_FRAME)
                    .any(|i| *from == base(&app, id) + Vec2::new((i as f32 - 1.5) * 6.0, 18.0))
            };
            assert!(
                shown.iter().any(|id| fits(*id)),
                "コインが射影の位置に無い: {from}"
            );
            assert!(!fits(hidden), "映していない建物にコインが出た: {from}");
        }
        // ドット: 両端が映した建物の射影の位置
        let world = app.world_mut();
        let dots: Vec<(Vec2, Vec2)> = world
            .query::<&Dot>()
            .iter(world)
            .map(|d| (d.start, d.end))
            .collect();
        assert!(!dots.is_empty(), "前提: ドットが湧いている");
        let shown_bases: Vec<Vec2> = shown.iter().map(|id| base(&app, *id)).collect();
        for (start, end) in &dots {
            assert!(
                shown_bases.contains(start) && shown_bases.contains(end),
                "ドットの端が映した建物の射影の位置に無い（映していない建物へ流れた・元の位置を読んだ）: {start} → {end}"
            );
        }
        // ボトルネックの印: 映した建物ごとに1つ、射影した位置の真上
        let world = app.world();
        let marks = bottleneck_marks(
            world.resource::<SimRes>().last.as_ref().expect("在る"),
            world.resource::<CityGraph>(),
            world.resource::<BoardProjection>(),
            &world.resource::<crate::content::CatalogRes>().0,
            world.resource::<SpriteAssets>(),
        );
        assert_eq!(
            marks.len(),
            shown.len(),
            "印の数が映した建物と違う: {marks:?}"
        );
        for (at, _) in &marks {
            assert!(
                shown_bases.iter().any(|b| b.x == at.x && at.y > b.y),
                "印が射影した建物の真上に無い: {at}"
            );
            let h = base(&app, hidden);
            assert!(!(h.x == at.x && at.y > h.y), "映していない建物に印が出た");
        }
    }

    /// 元画像より小さく描かない（2026-08-03 利用者指摘）。`DOT_ART_PX` を PNG そのものと突き合わせる。
    #[test]
    fn dots_are_not_drawn_smaller_than_their_art() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/sprites/");
        for name in ["dot_person", "dot_car"] {
            let (w, h) = png_size(&format!("{dir}{name}.png"));
            assert_eq!((w, h), (w, w), "{name}.png が正方形でない（{w}×{h}）");
            assert_eq!(
                w as f32, DOT_ART_PX,
                "{name}.png の寸法が DOT_ART_PX と違う"
            );
            // PNG から読んだ値と比べる（定数同士だと畳み込まれて検査にならない）
            let art = w as f32;
            assert!(
                DOT_PX >= art,
                "{name} を元画像より小さく描いている（{DOT_PX} < {art}）"
            );
            assert!(
                DOT_FALLBACK_PX < art,
                "代替の点が元画像より大きい（{DOT_FALLBACK_PX} >= {art}）"
            );
        }
    }

    /// 画像がある枝と無い枝で、それぞれ決めた大きさになる。
    ///
    /// 画像側の枝はここでしか通らない（湧かせる側を回すテストは `SpriteAssets` が空）。
    #[test]
    fn both_branches_of_dot_sprite_have_the_size_we_chose() {
        let art = Handle::<Image>::default();
        assert_eq!(
            dot_sprite(Some(&art)).custom_size,
            Some(Vec2::splat(DOT_PX)),
            "画像があるときの大きさが違う"
        );
        assert_eq!(
            dot_sprite(None).custom_size,
            Some(Vec2::splat(DOT_FALLBACK_PX)),
            "代替の点の大きさが違う"
        );
    }

    /// 決めた大きさが実際に湧いたスプライトへ届いている——湧かせる側が `dot_sprite` を通さない
    /// 書き換えを捕まえる。画像あり／なしの両方を本番の系で回す。
    #[test]
    fn the_spawned_dot_goes_through_dot_sprite() {
        for with_art in [false, true] {
            check_spawned_dot_size(with_art);
        }
    }

    fn check_spawned_dot_size(with_art: bool) {
        let art = Handle::<Image>::default();
        let mut app = test_app();
        if with_art {
            // 実ファイルは要らない（描画系を積んでいないので、束ねる先だけあればよい）
            let map =
                HashMap::from_iter(["dot_person", "dot_car"].map(|k| (k.to_owned(), art.clone())));
            app.insert_resource(SpriteAssets(map));
        }
        app.world_mut()
            .resource_mut::<SimRes>()
            .advance_one_tick(&[]);
        app.update();
        // 試験の `delta` は 0 なので端数が1に届かない。端数だけを1に積んでからもう1フレーム進める
        {
            let mut acc = app.world_mut().resource_mut::<DotSpawnAcc>();
            assert!(!acc.acc.is_empty(), "前提: 流れている辺がある");
            for v in acc.acc.values_mut() {
                *v = 1.0;
            }
        }
        app.update();
        let sizes: Vec<Vec2> = app
            .world_mut()
            .query_filtered::<&Sprite, With<Dot>>()
            .iter(app.world())
            .filter_map(|s| s.custom_size)
            .collect();
        assert!(
            !sizes.is_empty(),
            "前提: ドットが湧いている（画像あり={with_art}）"
        );
        // 期待値も `dot_sprite` から取る——数字を書き写すと関数と食い違う
        let want = dot_sprite(with_art.then_some(&art)).custom_size;
        for size in sizes {
            assert_eq!(
                Some(size),
                want,
                "湧いたドットの大きさが違う（画像あり={with_art}）"
            );
        }
    }

    /// 警報で止まった tick のコストを取りこぼさない——警報の tick は `last` の更新と同時に
    /// `paused = true` になるので、変換（`ingest`）は停止中も行い、湧かせだけ止める。
    #[test]
    fn the_alarm_tick_cost_is_still_converted_while_paused() {
        let mut app = test_app();
        // 1tick進めて観測を作り、そのまま「警報で停止した」状態にする
        {
            let mut sim = app.world_mut().resource_mut::<SimRes>();
            sim.advance_one_tick(&[]);
            sim.paused = true;
            assert!(sim.last.is_some(), "前提: 観測がある");
            assert!(
                sim.last
                    .as_ref()
                    .unwrap()
                    .node_costs
                    .iter()
                    .any(|(_, c)| *c > 0.0),
                "前提: そのtickにコストが発生している"
            );
        }
        app.update();

        let acc = app.world().resource::<CoinSpawnAcc>();
        assert_eq!(acc.last_tick, Some(0), "停止中でも変換されること");
        assert!(
            acc.queue.iter().map(|(_, c)| *c).sum::<usize>() > 0
                || acc.carry.values().any(|v| *v > 0.0),
            "コストが枚数か端数として取り込まれていること"
        );
        assert_eq!(coin_count(&mut app), 0, "停止中は湧かせないこと");
        assert_eq!(dot_count(&mut app), 0, "停止中はドットも出さないこと");
    }

    /// 再開すると、停止中に積んだ分が続きから出る。
    #[test]
    fn the_queued_coins_appear_after_resuming() {
        let mut app = test_app();
        {
            let mut sim = app.world_mut().resource_mut::<SimRes>();
            sim.advance_one_tick(&[]);
            sim.paused = true;
        }
        app.update();
        assert_eq!(coin_count(&mut app), 0);
        let queued: usize = app
            .world()
            .resource::<CoinSpawnAcc>()
            .queue
            .iter()
            .map(|(_, c)| *c)
            .sum();
        if queued == 0 {
            return; // 1tickでは1枚に届かない構成なら確認しようがない
        }
        app.world_mut().resource_mut::<SimRes>().paused = false;
        app.update();
        assert!(coin_count(&mut app) > 0, "再開したら待ち行列から出ること");
    }

    /// 時間スキップ中は演出を出さない。`skip_to` は `tick_sim` が消費した後に読むと必ず None なので、
    /// `tick_sim` が立てる `skipped_this_frame` を演出がその後に読む。
    #[test]
    fn a_time_skip_produces_no_coins_or_dots() {
        let mut app = test_app();
        app.world_mut().resource_mut::<SimRes>().skip_to = Some(30);
        app.update();

        {
            let sim = app.world().resource::<SimRes>();
            assert!(
                sim.sim.t_min() > 1,
                "前提: スキップで時間が進んだ（t={}）",
                sim.sim.t_min()
            );
            assert!(
                sim.skipped_this_frame,
                "tick_sim がフレーム限定フラグを立てること"
            );
            assert!(
                sim.skip_to.is_none(),
                "要求は消費済み（だから skip_to では判定できない）"
            );
        }
        assert_eq!(coin_count(&mut app), 0, "スキップ中はコインを出さないこと");
        assert_eq!(dot_count(&mut app), 0, "スキップ中はドットも出さないこと");
        // 積み残しも無い（スキップは省略と決めた）
        let acc = app.world().resource::<CoinSpawnAcc>();
        assert!(acc.queue.is_empty(), "待ち行列に積み残さないこと");
    }

    /// `discard_through` の契約——待ち行列と端数は捨てるが `last_tick` は残す
    /// （全消しの `clear()` だと、次のフレームで同じ tick をもう一度変換する）。
    #[test]
    fn discard_through_drops_the_queue_but_remembers_the_tick() {
        let mission = Mission::from_ron(M1).expect("mission");
        let catalog = Catalog::slice_default();
        let graph = mission.initial.to_graph();
        let mut sim = SimRes::new(Simulation::new(mission, catalog, graph.clone()), false);
        let mut coin_acc = CoinSpawnAcc::default();
        let mut dot_acc = DotSpawnAcc::default();
        // 先に少しコインを積んでおく（スキップで捨てられることを見るため）
        coin_acc.ingest(0, &[(n(0), 0.005)]);
        assert!(queued(&coin_acc) > 0, "前提: 積まれている");

        sim.skip_until(30, &[]);
        let t = sim.last.as_ref().expect("観測がある").t_min;
        coin_acc.discard_through(t);
        dot_acc.clear();

        assert_eq!(queued(&coin_acc), 0, "飛ばした区間のコインは捨てる");
        assert!(coin_acc.carry.is_empty(), "端数も残さない");
        assert_eq!(coin_acc.last_tick, Some(t), "**処理済みの記録は残す**");
        assert!(
            !coin_acc.ingest(t, &[(n(0), 1.0)]),
            "同じtickが二度変換されないこと"
        );
        assert_eq!(queued(&coin_acc), 0);
    }

    /// スキップ直後、通常 tick がまだ進んでいない次フレームでもコインが出ない。
    /// 最終 tick は `last` に残り続けるので、`last_tick` を忘れる実装だと同じコストをもう一度変換する。
    #[test]
    fn no_coins_appear_on_the_frame_after_a_skip() {
        let mut app = test_app();
        app.world_mut().resource_mut::<SimRes>().skip_to = Some(30);
        app.update(); // スキップのフレーム
        assert_eq!(coin_count(&mut app), 0, "スキップのフレームでは出ない");

        let t_after_skip = {
            let sim = app.world().resource::<SimRes>();
            assert!(sim.sim.t_min() > 1, "前提: スキップで進んだ");
            sim.last.as_ref().expect("観測").t_min
        };

        app.update(); // 次のフレーム（通常tickはまだ進まない）
        {
            let sim = app.world().resource::<SimRes>();
            assert!(!sim.skipped_this_frame, "フラグは落ちている");
            assert_eq!(
                sim.last.as_ref().expect("観測").t_min,
                t_after_skip,
                "前提: 通常tickがまだ進んでいない（`last` が最終tickのまま）"
            );
        }
        assert_eq!(
            coin_count(&mut app),
            0,
            "飛ばした最終tickのコストが再度コインにならないこと"
        );
        assert_eq!(
            app.world().resource::<CoinSpawnAcc>().last_tick,
            Some(t_after_skip),
            "処理済みの記録が残っていること"
        );
    }

    /// フラグはそのフレームだけ。次のフレームでは演出が戻る。
    #[test]
    fn the_skip_flag_only_suppresses_one_frame() {
        let mut app = test_app();
        app.world_mut().resource_mut::<SimRes>().skip_to = Some(30);
        app.update();
        assert!(app.world().resource::<SimRes>().skipped_this_frame);
        app.update();
        assert!(
            !app.world().resource::<SimRes>().skipped_this_frame,
            "次のフレームではクリアされること（立てたままだと演出が止まり続ける）"
        );
    }

    /// 停止中のスキップ要求は無視されるので、演出も止めない
    /// （`skipped_this_frame` を立てると、停止中に押しただけで演出が消える）。
    #[test]
    fn a_rejected_skip_does_not_suppress_effects() {
        let mut app = test_app();
        {
            let mut sim = app.world_mut().resource_mut::<SimRes>();
            sim.advance_one_tick(&[]);
            sim.paused = true;
            sim.skip_to = Some(30);
        }
        app.update();
        let sim = app.world().resource::<SimRes>();
        assert!(
            !sim.skipped_this_frame,
            "停止中で無視された要求ではフラグを立てないこと"
        );
        assert_eq!(sim.sim.t_min(), 1, "実際に進んでいないこと");
    }

    /// 待ち行列に積まれた総枚数。
    fn queued(acc: &CoinSpawnAcc) -> usize {
        acc.queue.iter().map(|(_, c)| *c).sum()
    }

    /// 同じ tick を二度消費しない（フレームごとの積算だと、表示フレーム数で枚数が変わる）。
    #[test]
    fn the_same_tick_is_converted_only_once() {
        let mut acc = CoinSpawnAcc::default();
        let costs = vec![(n(0), 0.005)]; // $0.005 → 5枚
        assert!(acc.ingest(3, &costs), "初回は変換する");
        assert_eq!(queued(&acc), 5);
        // 同じtickで何度呼ばれても増えない（=フレーム数に依存しない）
        for _ in 0..100 {
            assert!(!acc.ingest(3, &costs), "同じtickは変換しない");
        }
        assert_eq!(queued(&acc), 5, "枚数が増えないこと");
    }

    /// FPS・再生速度で総枚数が変わらない（1 tick を2フレーム／8フレームで見せても同じ）。
    #[test]
    fn the_coin_count_does_not_depend_on_frame_rate() {
        let ticks: Vec<Vec<(NodeId, f64)>> = (0..10)
            .map(|i| vec![(n(0), 0.0012 + i as f64 * 0.0003)])
            .collect();

        let total_for = |frames_per_tick: usize| -> usize {
            let mut acc = CoinSpawnAcc::default();
            let mut emitted = 0usize;
            for (t, costs) in ticks.iter().enumerate() {
                for _ in 0..frames_per_tick {
                    acc.ingest(t as u32, costs);
                    emitted += acc.take().len();
                }
            }
            // 待ち行列に残った分も数える（湧かせ切る前に終わっただけ）
            emitted + queued(&acc)
        };

        let slow = total_for(2); // 低FPS
        let fast = total_for(8); // 高FPS
        assert_eq!(slow, fast, "総枚数がフレーム数に依存しないこと");
        assert!(slow > 0, "前提: コインが出ている");
    }

    /// 端数は次の tick へ繰り越す（切り捨てると総額と演出が食い違う）。
    #[test]
    fn fractions_carry_over_to_the_next_tick() {
        let mut acc = CoinSpawnAcc::default();
        // $0.0006 = 0.6枚。1tick目は0枚・2tick目で1.2枚→1枚
        acc.ingest(0, &[(n(0), 0.0006)]);
        assert_eq!(queued(&acc), 0, "1枚に届かない分は繰り越す");
        acc.ingest(1, &[(n(0), 0.0006)]);
        assert_eq!(queued(&acc), 1, "繰り越し分と合わせて1枚出る");
    }

    /// 走行を始め直しても端数を持ち越さない。`clear` 後は違う tick 番号で確かめる——同じ番号だと
    /// 変換自体が走らず0枚になり、端数が消えたのか区別できない（`clear` が `queue` だけ消す変異で落ちない）。
    #[test]
    fn clearing_drops_the_carry_not_just_the_queue() {
        let mut acc = CoinSpawnAcc::default();
        acc.ingest(0, &[(n(0), 0.0009)]); // 0.9枚ぶんの端数が残る
        assert_eq!(queued(&acc), 0);
        acc.clear();
        // 端数が生きていれば 0.9+0.9=1.8 → 1枚出てしまう。消えていれば0枚
        acc.ingest(7, &[(n(0), 0.0009)]);
        assert_eq!(queued(&acc), 0, "前の走行の端数を持ち越さないこと");
    }

    /// `clear` 後は同じ tick 番号でも変換できる（走行は t=0 から始まるため）。
    #[test]
    fn clearing_allows_the_same_tick_number_again() {
        let mut acc = CoinSpawnAcc::default();
        assert!(acc.ingest(0, &[(n(0), 0.003)]));
        acc.clear();
        assert!(
            acc.ingest(0, &[(n(0), 0.003)]),
            "始め直した t=0 が「同じtick」として無視されないこと"
        );
        assert_eq!(queued(&acc), 3);
    }

    /// 待ち行列は上限で切る（時間スキップ対策）。切った分は数えておく。
    #[test]
    fn a_huge_tick_is_capped_and_the_drop_is_counted() {
        let mut acc = CoinSpawnAcc::default();
        acc.ingest(0, &[(n(0), 1.0)]); // $1.0 = 1000枚
        assert_eq!(queued(&acc), COIN_QUEUE_CAP, "上限で切る");
        assert_eq!(acc.dropped, 1000 - COIN_QUEUE_CAP, "切った枚数を数えている");
    }

    /// `take` は1フレームの上限を守り、複数ノードに分けて出す。
    #[test]
    fn take_respects_the_per_frame_limit() {
        let mut acc = CoinSpawnAcc::default();
        acc.ingest(0, &[(n(0), 0.003), (n(1), 0.003)]); // 3枚 + 3枚
        let first = acc.take();
        assert_eq!(first.len(), COIN_PER_FRAME, "1フレームの上限を守る");
        let rest = acc.take();
        assert_eq!(first.len() + rest.len(), 6, "残りは次フレームで出る");
        assert!(acc.take().is_empty(), "出し切ったら空");
    }

    /// 1フレームに1 tick 進む速さ（x5）で、待ち行列が上限まで埋まり続けても、費用の出ている建物の
    /// どれにもコインが出る。
    ///
    /// 待ち行列の先頭から取り出すだけだと、先頭の建物が毎 tick 補充されて枠を取り続け、後ろの建物は
    /// いつまでも出ない（2026-12-22 実機指摘「x5 にすると黄色い縦棒が出ない」。計測では3棟とも
    /// 上限まで溜まったまま、毎フレーム4枚が先頭の1棟へ出ていた）。⚠️ 1 tick の枚数を小さくすると
    /// 毎回待ち行列が空になって順番が入れ替わり、この不具合を見逃す——上限ぶん積む。
    #[test]
    fn at_one_tick_per_frame_every_costly_building_still_gets_coins() {
        let mut app = test_app();
        app.world_mut()
            .resource_mut::<SimRes>()
            .advance_one_tick(&[]);
        assert!(
            !app.world().resource::<SimRes>().paused,
            "前提: 止まっていない（止まっていると湧かせない）"
        );
        let ids: Vec<NodeId> = app
            .world()
            .resource::<CityGraph>()
            .graph
            .nodes()
            .iter()
            .map(|n| n.id)
            .collect();
        assert!(ids.len() >= 2, "前提: 建物が2つ以上ある");
        let got = coins_by_building(&mut app, &ids, COIN_QUEUE_CAP, 30);
        let missing: Vec<NodeId> = ids
            .iter()
            .copied()
            .filter(|id| !got.iter().any(|frame| frame.contains(id)))
            .collect();
        assert!(
            missing.is_empty(),
            "コインが一度も出なかった建物: {missing:?}"
        );
    }

    /// 映していない建物の分で、映している建物の枠を使い切らない。
    ///
    /// 取り出してから「映していないので描かない」とすると、その枠は空振りになる。先頭の建物を
    /// 映さずにおくと、x5 では毎フレームその建物が枠を取り、画面にはその分だけ出ない。
    #[test]
    fn a_hidden_building_does_not_use_up_the_coins_of_shown_ones() {
        use crate::play::rendering::board_view::BoardProjection;

        let mut app = test_app();
        app.world_mut()
            .resource_mut::<SimRes>()
            .advance_one_tick(&[]);
        let ids: Vec<NodeId> = app
            .world()
            .resource::<CityGraph>()
            .graph
            .nodes()
            .iter()
            .map(|n| n.id)
            .collect();
        // 待ち行列の先頭（いちばん小さい番号）を映さない
        let hidden = *ids.iter().min().expect("在る");
        let shown: Vec<NodeId> = ids.iter().copied().filter(|id| *id != hidden).collect();
        assert!(
            shown.len() * 2 >= COIN_PER_FRAME,
            "前提: 映している建物だけで1フレームの上限を埋められる"
        );
        app.world_mut().resource_mut::<BoardProjection>().shown =
            Some(shown.iter().copied().collect());
        let got = coins_by_building(&mut app, &ids, 2, 10);
        for (k, frame) in got.iter().enumerate() {
            assert!(!frame.contains(&hidden), "映していない建物にコインが出た");
            assert_eq!(
                frame.len(),
                COIN_PER_FRAME,
                "{k} フレーム目: 映している建物の分が足りているのに上限まで出ない: {frame:?}"
            );
        }
    }

    /// 毎フレーム新しい tick を作り（x5 の「1フレームに1 tick」）、本物の `spawn_coins` を回して、
    /// フレームごとに出たコインの持ち主を返す。持ち主は出た位置から引く（建物の上・決まった間隔）。
    fn coins_by_building(
        app: &mut App,
        ids: &[NodeId],
        per_tick: usize,
        frames: u32,
    ) -> Vec<Vec<NodeId>> {
        use crate::play::rendering::board_view::BoardProjection;
        use bevy::ecs::system::RunSystemOnce;

        let bases: Vec<(NodeId, Vec2)> = {
            let city = app.world().resource::<CityGraph>();
            let proj = app.world().resource::<BoardProjection>();
            ids.iter()
                .map(|id| {
                    (
                        *id,
                        cell_to_world(proj.display_pos(city, *id).expect("置いてある")),
                    )
                })
                .collect()
        };
        let owner = |from: Vec2| -> NodeId {
            bases
                .iter()
                .find(|(_, base)| {
                    (0..COIN_PER_FRAME)
                        .any(|i| from == *base + Vec2::new((i as f32 - 1.5) * 6.0, 18.0))
                })
                .map(|(id, _)| *id)
                .unwrap_or_else(|| panic!("どの建物の上でもない位置に出た: {from:?}"))
        };
        let start = app
            .world()
            .resource::<SimRes>()
            .last
            .as_ref()
            .expect("1 tick 回した")
            .t_min;
        let mut out = Vec::new();
        for k in 1..=frames {
            {
                let mut sim = app.world_mut().resource_mut::<SimRes>();
                let r = sim.last.as_mut().expect("1 tick 回した");
                r.t_min = start + k;
                r.node_costs = ids
                    .iter()
                    .map(|id| (*id, per_tick as f64 / COIN_PER_USD))
                    .collect();
            }
            app.world_mut().run_system_once(spawn_coins).expect("回る");
            let world = app.world_mut();
            let coins: Vec<(Entity, Vec2)> = world
                .query::<(Entity, &Coin)>()
                .iter(world)
                .map(|(e, c)| (e, c.from))
                .collect();
            out.push(coins.iter().map(|(_, from)| owner(*from)).collect());
            for (e, _) in coins {
                world.despawn(e);
            }
        }
        out
    }

    /// ドット側のアキュムレータも `clear` で初期化される（同じ持ち越しの問題）。
    #[test]
    fn the_dot_accumulator_clears_too() {
        let mut acc = DotSpawnAcc::default();
        acc.acc.insert((0, 1), 0.9);
        acc.spawned = 123;
        acc.clear();
        assert!(acc.acc.is_empty());
        assert_eq!(acc.spawned, 0);
    }
}
