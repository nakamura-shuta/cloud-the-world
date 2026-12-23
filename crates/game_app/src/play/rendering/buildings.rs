//! 建物の絵（スプライト・未接続と権限のバッジ・門・配置のゴースト・映さない建物を隠す）。
//! 盤面の状態（`design::city`）を読んで描くだけで、盤面は書かない。
//! 位置は `BoardProjection::is_shown` / `display_pos` を通す（当たり判定と同じ答え・docs/28 §1）。
//! 系統は入力（盤面・射影・掴み）が変わったときだけ走る（docs/71 R4-1）。

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::sprite::Anchor;
use sim_core::{Catalog, NodeId, Role, ServiceRef};

use crate::content::CatalogRes;
use crate::play::design::city::{
    CityGraph, TILE_H, TILE_W, cell_to_world, depth_z, is_unconnected,
};

/// サービスごとの表示色（未知サービスは灰色）。絵が無いときに出る姿。
///
/// カタログへ足したら、ここにも足す（docs/14 §4）——腕が無いと未対応サービスと同じ灰色で建つ。
/// 番人は `every_service_in_the_catalog_has_its_own_colour`。
///
/// 同じ `Role` のサービスも色を分ける——役割で決めると同じ色が並び、どちらを置いたか読めない。
/// 赤は使わない（過負荷の赤いビルと混ざる・docs/02 §1.2）。
pub(crate) fn service_color(service_id: &str) -> Color {
    match service_id {
        "alb" => Color::srgb(0.95, 0.60, 0.20),
        // ALB と同じ Role（docs/54）。橙（ALB）・紫（RDS）・水色（Cache）から離した赤紫
        "apigateway" => Color::srgb(0.80, 0.30, 0.45),
        "ec2" => Color::srgb(0.35, 0.55, 0.95),
        "asg" => Color::srgb(0.45, 0.62, 0.88),
        "fargate" => Color::srgb(0.25, 0.65, 0.60),
        "lambda" => Color::srgb(0.85, 0.45, 0.62),
        "rds" => Color::srgb(0.60, 0.40, 0.85),
        // RDS と同じ Role（docs/51）。紫（RDS）・水色（Cache）から離した深緑寄り
        "dynamodb" => Color::srgb(0.20, 0.48, 0.38),
        // 青紫（docs/56）——RDS の紫より青く暗く、EC2/ASG の青より紫寄り。絵の色とも揃う
        "eventbridge" => Color::srgb(0.48, 0.38, 0.82),
        // EventBridge と同じ Role（docs/57）。空いていた黄緑で、EventBridge の青紫と正反対
        "sns" => Color::srgb(0.55, 0.80, 0.32),
        "sqs" => Color::srgb(0.85, 0.75, 0.25),
        "s3" => Color::srgb(0.72, 0.58, 0.28),
        "cloudfront" => Color::srgb(0.30, 0.72, 0.85),
        // CloudFront と同じ Role。絵（白＋アイスブルー）に揃えた明るい氷色——絵と違う色だと、
        // 絵を外して撤去可能性を確かめた盤面が別物になる（docs/45）。CloudFront の水色より明るい
        "elasticache" => Color::srgb(0.80, 0.88, 0.95),
        // 藍（docs/60）——絵の船体の色。EC2/ASG の青と色相が近いが、暗さと浮いた輪郭で分かれる
        // （色相を空けきれないのは許容・2026-08-20 利用者判断）
        "bedrock" => Color::srgb(0.30, 0.34, 0.62),
        // 明るい黄土（docs/68）——空いた色相が無いので、S3 の茶・SQS の黄より淡くして明度で分ける。
        // 警報を出す建物でも赤にしない（過負荷の赤と混ざる）
        "cloudwatch" => Color::srgb(0.78, 0.72, 0.52),
        _ => Color::srgb(0.55, 0.55, 0.55),
    }
}

/// プレースホルダ建物の寸法（アセット差し替え時はPNGサイズをこれに合わせる）。
/// アンカーは底辺中央=タイル中心。
fn building_size(role: Role) -> Vec2 {
    match role {
        Role::LoadBalancer => Vec2::new(46.0, 22.0), // ロータリー/ゲート: 平たい
        Role::Compute => Vec2::new(34.0, 62.0),      // オフィスビル: 縦長
        Role::Database => Vec2::new(44.0, 46.0),     // 銀行/金庫: どっしり
        Role::Cache => Vec2::new(52.0, 30.0),        // 高速の出張所: 幅広
        Role::Queue => Vec2::new(58.0, 16.0),        // ベルトコンベア: 平たく長い
        Role::Storage => Vec2::new(50.0, 40.0),      // 倉庫
        Role::Serverless => Vec2::new(26.0, 34.0),   // 屋台: 小さい
        // 配る台（docs/56）——低く横に広い。`Queue` より高く、`LoadBalancer` より広い
        Role::EventRouter => Vec2::new(54.0, 24.0),
        // 浮いているもの（docs/60）——`Compute` より細く高い
        Role::Inference => Vec2::new(30.0, 70.0),
        // 見張り塔（docs/68）——いちばん細く、`Inference` より低い
        Role::Observability => Vec2::new(20.0, 58.0),
    }
}

/// サービスIDごとの外観テクスチャ。`assets/sprites/<id>.png` が存在すれば起動時に読み込む。
/// 無いサービスは色付き矩形のプレースホルダで描画される（段階的なアセット差し替えに対応）。
#[derive(Resource, Default)]
pub struct SpriteAssets(pub HashMap<String, Handle<Image>>);

pub(crate) fn load_sprite_assets(mut commands: Commands, asset_server: Res<AssetServer>) {
    // sprites/ 配下の全PNGをステム名で登録する。
    // 命名規約: "<service>.png"=共通外観、"<service>_<variant>.png"=タイプ専用外観（あれば優先）
    let mut map = HashMap::new();
    if let Ok(entries) = std::fs::read_dir(crate::content::asset_fs_path("sprites")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("png")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                map.insert(
                    stem.to_string(),
                    asset_server.load(format!("sprites/{stem}.png")),
                );
            }
        }
    }
    commands.insert_resource(SpriteAssets(map));
}

/// ServiceRef に対応する外観テクスチャ。タイプ専用（ec2_t3.small.png等）→ 共通（ec2.png）の順で解決。
///
/// 外観の選び方を決める唯一の入口で、公式素材の利用条件が求める
/// 撤去可能性（`assets/sprites/` を入れ替えるだけで外観が変わる）を担う。
/// `SpriteAssets` を直に `get` する場所を作らない——選び方が2つになり、片方だけ差し替わる。
///
/// `pub` なのは、この境界を外から確かめられるようにするため（docs/45 §3.4）。
/// 役割を降りるなら `pub` も一緒に降ろす。
pub fn sprite_handle<'a>(assets: &'a SpriteAssets, sref: &ServiceRef) -> Option<&'a Handle<Image>> {
    assets
        .0
        .get(&format!("{}_{}", sref.service, sref.variant))
        .or_else(|| assets.0.get(&sref.service))
}

/// テクスチャの設計サイズ（`sprite_prep` の `SPECS` と一致させる）。
///
/// 絵の縦横比は変えない——元絵が合わないときは引き伸ばさず、底辺中央のアンカーに合わせて
/// 透明な余白を足す（中身の寸法は腕ごとに書く）。宣言と実物の一致は
/// `every_sprite_declares_the_size_it_actually_is` が見る。
fn texture_px(service_id: &str) -> Option<Vec2> {
    match service_id {
        "alb" => Some(Vec2::new(64.0, 48.0)),
        // ALB と同じ Role（docs/54）。窓口なので ALB(48) より高く、高さでも見分けが付く。
        // 中身は 64×59 で上5px は透明
        "apigateway" => Some(Vec2::new(64.0, 64.0)),
        "ec2" => Some(Vec2::new(64.0, 96.0)),
        "rds" => Some(Vec2::new(64.0, 80.0)),
        // RDS と同じ Role（docs/51）。RDS(80) と 48 の族の中間の背丈。中身は 64×56 で上8px は透明
        "dynamodb" => Some(Vec2::new(64.0, 64.0)),
        // 盤面でいちばん低く横に広い（docs/56・`building_size` と揃えた）。中身は 64×31 で上9px は透明
        "eventbridge" => Some(Vec2::new(64.0, 40.0)),
        // 盤面でいちばん高い塔（docs/57）——同じ Role の EventBridge とは高さで分かれる。
        // 中身は 39×112 で左右に余白。96 では格子が潰れた
        "sns" => Some(Vec2::new(64.0, 112.0)),
        // 中身は上の 64×68 だけで、下の 36px は透明（docs/60）——これだけ余白を下に置き、
        // 飛行船をマスの上に浮かせる。どのマスか読みにくいのは許容（2026-08-20 利用者判断）
        "bedrock" => Some(Vec2::new(64.0, 104.0)),
        "s3" => Some(Vec2::new(64.0, 64.0)),
        "cloudfront" => Some(Vec2::new(64.0, 48.0)),
        // CloudFront と同じ寸法・同じ Role——見分けは絵の輪郭で付ける。中身は 64×46 で上2px は透明
        "elasticache" => Some(Vec2::new(64.0, 48.0)),
        // 64×32 では何の機械か読めなかったので、絵を作り直して高さを出した（壁も屋根も無い機械のまま）。
        // 中身は 57×64 で左右に余白
        "sqs" => Some(Vec2::new(64.0, 64.0)),
        "lambda" => Some(Vec2::new(48.0, 48.0)),
        "asg" => Some(Vec2::new(64.0, 96.0)),
        "fargate" => Some(Vec2::new(64.0, 72.0)),
        // 見張り塔（docs/68）——元絵の比のまま縮めた。幅48・高さ84 は他に無い。
        // 代役（`building_size`）とは寸法が違ってよい（代役は絵を外したときだけ出る）
        "cloudwatch" => Some(Vec2::new(48.0, 84.0)),
        "construction" => Some(Vec2::new(64.0, 96.0)),
        _ => None,
    }
}

/// 表示・当たり判定に使う見た目サイズ。バリアントの scale（大きいタイプ=大きいビル）を反映する。
pub(crate) fn appearance_size(sref: &ServiceRef, catalog: &Catalog, assets: &SpriteAssets) -> Vec2 {
    let role = catalog.role_of(sref).unwrap_or(Role::Compute);
    let scale = catalog
        .resolve(sref)
        .map(|(_, v)| v.scale as f32)
        .unwrap_or(1.0);
    let base = if sprite_handle(assets, sref).is_some() {
        texture_px(&sref.service).unwrap_or_else(|| building_size(role))
    } else {
        building_size(role)
    };
    base * scale
}

/// カーソル位置（ワールド座標）に建物スプライトがあれば、そのノードを返す。
/// 建物は底辺中央アンカーで上に伸びるため、マス判定ではなく矩形判定が必要
/// （「ビルの上半分をクリックしても反応しない」問題への対処）。重なりは手前（奥行きZ大）優先。
pub(crate) fn node_at_world(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    catalog: &Catalog,
    assets: &SpriteAssets,
    world: Vec2,
) -> Option<NodeId> {
    let mut best: Option<(NodeId, f32)> = None;
    for node in city.graph.nodes() {
        // 映していないノードは掴めない（docs/28 §1.3）
        if !proj.is_shown(node.id) {
            continue;
        }
        // 射影を通した位置で当たりを見る（docs/28 §1.8）——正本の座標で見ると、帯へ射影した
        // Global の見えている場所と掴める場所がずれる
        let Some(cell) = proj.display_pos(city, node.id) else {
            continue;
        };
        let size = appearance_size(&node.service, catalog, assets);
        let base = cell_to_world(cell);
        let hit = (world.x - base.x).abs() <= size.x / 2.0
            && world.y >= base.y
            && world.y <= base.y + size.y;
        if hit {
            let z = depth_z(cell);
            if best.is_none_or(|(_, bz)| z > bz) {
                best = Some((node.id, z));
            }
        }
    }
    best.map(|(id, _)| id)
}

/// グラフ上のノードとスプライトを同期する（追加分をspawn、削除分をdespawn）。
#[derive(Component)]
pub struct NodeSprite(pub NodeId);

pub fn sync_node_sprites(
    mut commands: Commands,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<CatalogRes>,
    assets: Res<SpriteAssets>,
    existing: Query<(Entity, &NodeSprite)>,
) {
    if !city.is_changed() {
        return;
    }
    for (entity, marker) in &existing {
        if city.graph.node(marker.0).is_none() {
            commands.entity(entity).despawn();
        }
    }
    for node in city.graph.nodes() {
        let already = existing.iter().any(|(_, m)| m.0 == node.id);
        if !already {
            // 射影を通す（docs/28 §1.8）——Global は帯へ出す
            let Some(cell) = proj.display_pos(&city, node.id) else {
                continue;
            };
            let size = Some(appearance_size(&node.service, &catalog.0, &assets));
            let sprite = match sprite_handle(&assets, &node.service) {
                Some(handle) => Sprite {
                    image: handle.clone(),
                    custom_size: size,
                    ..default()
                },
                None => Sprite {
                    color: service_color(&node.service.service),
                    custom_size: size,
                    ..default()
                },
            };
            commands.spawn((
                crate::play::PlayScene,
                NodeSprite(node.id),
                sprite,
                Anchor::BOTTOM_CENTER,
                Transform::from_translation(cell_to_world(cell).extend(depth_z(cell))),
            ));
        }
    }
}

/// 掴んでいる建物だけ、少し持ち上げる（docs/62 §2.1）——ゴーストは掴んでいる間は出ないので、
/// これが無いと運んでいる間に画面が何も変わらない。
///
/// - 半透明（番人 `a_building_sprite_is_never_made_see_through`）も色（`UnconnectedBadge` の理由）も
///   使えない。位置なら毎回絶対値で置き直すので、何度当てても同じ所に来る。
/// - 持ち上げるのは自分のマスの上で、指しているマスへは動かさない——正本（`city.pos`）は離すまで
///   変わらないので、先に動かすと画面と正本が食い違う（`an_open_dialog_blocks_the_board_and_drops_the_grab`）。
/// - z は変えない——上げると自分の印（未接続・権限・門）を覆う。上へ動かすのは手前の建物から
///   離れる向きなので、前後関係は壊れない。
fn grab_lift(drag: &crate::play::placement::DragState, id: NodeId) -> f32 {
    // `dragging` が立つまでは上げない——押しただけで上げると、クリックのたびに建物が跳ねる
    match drag.0.as_ref() {
        Some(info) if info.dragging && info.id == id => TILE_H * 0.25,
        _ => 0.0,
    }
}

/// 位置・外観の変更（ドラッグ移動・バリアント変更・盤面の作り直し）をスプライトへ反映する。
///
/// 建物の絵の位置を書くのはこの系統だけ（docs/71 R2-1）——掴みの系統は `DragState` を変えるだけ。
///
/// 盤面・射影・掴みのどれかが変わったときだけ走る（docs/71 R4-1）。掴みを見ないと、
/// 離した後も建物が持ち上がったまま残る。
pub fn refresh_node_appearance(
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    catalog: Res<CatalogRes>,
    assets: Res<SpriteAssets>,
    drag: Res<crate::play::placement::DragState>,
    mut nodes: Query<(&NodeSprite, &mut Sprite, &mut Transform)>,
) {
    if !city.is_changed() && !drag.is_changed() && !proj.is_changed() {
        return;
    }
    for (marker, mut sprite, mut transform) in &mut nodes {
        let Some(node) = city.graph.node(marker.0) else {
            continue;
        };
        if let Some(cell) = proj.display_pos(&city, marker.0) {
            let pos = cell_to_world(cell) + Vec2::Y * grab_lift(&drag, marker.0);
            transform.translation = pos.extend(depth_z(cell));
        }
        sprite.custom_size = Some(appearance_size(&node.service, &catalog.0, &assets));
        // ミッション切替ではNodeIdが再利用されスプライトが別サービスに変わるため、
        // 画像だけでなく色も必ず再設定する（白い矩形が残るバグの対策）
        match sprite_handle(&assets, &node.service) {
            Some(handle) => {
                sprite.image = handle.clone();
                sprite.color = Color::WHITE;
            }
            None => {
                sprite.image = Handle::default();
                sprite.color = service_color(&node.service.service);
            }
        }
    }
}

/// 未接続の印（入力も出力も無い建物に付ける小さなバッジ）。
///
/// 「置いたのに繋いでいない」＝稼働しないが固定費だけかかる状態を、見れば分かるようにする
/// （docs/06 §3）。文字の説明はインスペクタが持つので、ここは在り処を指すだけ。
///
/// 建物の見た目には触らず、別のスプライトを添える:
/// - 半透明にしない——枠線が建物を透けて、枠が建物を突き抜けて見える（docs/28）。
/// - 色でも示さない——`refresh_node_appearance` は変化したときしか走らず色を入れ直さないので、
///   その場で暗くすると走るたびに掛け合わさって真っ黒になる。
///
/// 診断（`DiagnosticCode::NotConnected`）は出さない（docs/50 §4.2.3）——サンドボックスでは置いた
/// 直後に必ず増えてノイズになる。代わりにこの印と、未接続の建物の配線ハンドルの常時表示で伝える。
#[derive(Component)]
pub struct UnconnectedBadge(pub NodeId);

/// バッジの色と大きさ。門（`gate_visual`・赤／緑で「通れるか」）と紛れない黄にする。
fn unconnected_badge_visual() -> (Color, Vec2) {
    (Color::srgb(0.95, 0.78, 0.20), Vec2::new(7.0, 7.0))
}

/// 建物の右肩に置く（門＝タイル前端の下側と重ならない）。
fn unconnected_badge_transform(cell: (i32, i32)) -> Transform {
    let pos = cell_to_world(cell) + Vec2::new(TILE_W * 0.24, TILE_H * 0.62);
    // 建物（`depth_z(cell)`）より手前——後ろに置くと隠れる
    Transform::from_translation(pos.extend(depth_z(cell) + 0.02))
}

/// このノードにいまバッジが要るか（純関数）。
///
/// 生成と撤去の両方がここを読む——片方だけに条件を書くと、「作らないが消えない」か
/// 「消すのに作り直す」になる。`is_shown` を見る（docs/50 §4.1 D-3）。
fn badge_wanted(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    id: NodeId,
) -> bool {
    city.graph.node(id).is_some() && proj.is_shown(id) && is_unconnected(city, id)
}

/// バッジの生成・更新・撤去（`sync_gate_sprites` と同じ形）。繋いだら消え、切ったら出る。
/// 盤面か射影が変わったときだけ走る（docs/71 R4-1）。
///
/// 映していないノードのバッジは持たない（docs/50 §4.1 D-3）。`display_pos` は映していなくても
/// `Some` を返すので「映しているか」には使えず、`hide_nodes_outside_the_view` はバッジを隠さない。
/// 隠すのではなく持たない側で直す（`update_queue_bars` と同じ形で、システムの順序に依存しない）。
pub fn sync_unconnected_badges(
    mut commands: Commands,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut existing: Query<(Entity, &UnconnectedBadge, &mut Sprite, &mut Transform)>,
) {
    if !city.is_changed() && !proj.is_changed() {
        return;
    }
    let mut seen: Vec<NodeId> = Vec::new();
    for (entity, marker, mut sprite, mut transform) in &mut existing {
        // 消す条件は3つ——居なくなった／映していない／繋がった（`badge_wanted`）
        match proj.display_pos(&city, marker.0) {
            Some(cell) if badge_wanted(&city, &proj, marker.0) => {
                seen.push(marker.0);
                let (color, size) = unconnected_badge_visual();
                sprite.color = color;
                sprite.custom_size = Some(size);
                *transform = unconnected_badge_transform(cell);
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    for node in city.graph.nodes() {
        // 映していないノードには作らない（D-3）
        if seen.contains(&node.id) || !badge_wanted(&city, &proj, node.id) {
            continue;
        }
        let Some(cell) = proj.display_pos(&city, node.id) else {
            continue;
        };
        let (color, size) = unconnected_badge_visual();
        commands.spawn((
            crate::play::PlayScene,
            UnconnectedBadge(node.id),
            Sprite {
                color,
                custom_size: Some(size),
                ..default()
            },
            unconnected_badge_transform(cell),
        ));
    }
}

// =============================================================================
// 権限の印（docs/55 §5.2）
// =============================================================================

/// 権限が要るのに付いていない建物に添える印（docs/55 §5.2）。
///
/// 未接続の印（黄の点・右肩）とは別物で、左肩に置く——新しく置いた Lambda のように両方出ても重ならない。
#[derive(Component)]
pub struct PermissionBadge(pub NodeId);

/// 絵が無いときの姿（docs/45 の撤去可能性）。
///
/// 強さで色を分けない（§5.2.2c）——灰色が「OK」に読まれた。印は「権限に問題がある」の1種類で、
/// 強さは選んだときの文言が言う。
fn permission_badge_visual() -> (Color, Vec2) {
    // 門の赤とは別の赤——同じ赤にすると「同じ意味」に見える
    (Color::srgb(0.88, 0.23, 0.18), Vec2::new(9.0, 9.0))
}

/// 絵のファイル名（`assets/sprites/` のステム）。強さで分けないので1枚だけ（§5.2.2c）。
const PERMISSION_BADGE_SPRITE: &str = "badge_key_blocked";

/// 建物の左肩に置く（未接続の印の反対側）。
///
/// 絵は建物に食い込む大きさなので、未接続の点より外へ寄せる。建物の高さはまちまちなので
/// タイル基準で横に半タイル近く出す（どの背丈でも輪郭から外れ、隣のマスには入らない）。
fn permission_badge_transform(cell: (i32, i32)) -> Transform {
    let pos = cell_to_world(cell) + Vec2::new(-TILE_W * 0.46, TILE_H * 0.95);
    // 建物より手前（未接続の印と同じ理由）
    Transform::from_translation(pos.extend(depth_z(cell) + 0.02))
}

/// このノードにいま印が要るか（純関数）。
///
/// 生成と撤去の両方がここを読み（`badge_wanted` と同じ規律）、`is_shown` も見る（docs/50 §4.1 D-3）。
///
/// | `Missing` | 取り込んだ構成で、かつその資源に人が何か書いているときだけ |
/// |---|---|
/// | `WrongTarget` | いつでも——人が書いた値が間違っている（書かなければ出ない） |
///
/// - ゲーム内で置いた直後の未設定には出さない——必須プロパティでも誰も選んでいない値は書かない
///   （docs/20 §1.2）ので、出すと置くたびに必ず出る印になる。
///   [`crate::play::ui::inspector::missing_required`] と同じ関所（`ImportSource`）を通す。
/// - `ImportSource` は文書ごとに1つなので、取り込んだ後に足した建物も「取り込んだもの」に見える。
///   `Properties` がまったく無い資源（`author::place` は1つも書かない）には「欠けている」と言わない
///   ——新しい状態を持たないので、保存・読み直し・併合のどれでも同じ答えになる。
/// - `ImportSource` の関所も残す——外すと、まっさらな盤で `MemorySize` を触っただけで鍵が出る。
pub(crate) fn permission_badge_wanted(
    city: &CityGraph,
    proj: &crate::play::rendering::board_view::BoardProjection,
    iac: &crate::play::design::document::IaCState,
    id: NodeId,
) -> bool {
    use iac_core::relation::IamRefState;
    if city.graph.node(id).is_none() || !proj.is_shown(id) {
        return false;
    }
    // `missing_required` と同じ関所——取り込んだ正本にだけ「欠けている」と言う
    let imported = matches!(
        iac.document.as_ref().map(|d| &d.source),
        Some(iac_core::ImportSource::CfnTemplate | iac_core::ImportSource::LiveAccount { .. })
    );
    let props = iac.resources();
    // 主リソースは1つ（`NodeBindings` の契約）だが付属リソースも結ばれうるので、結ばれている全部を見る
    let problems: Vec<_> = iac
        .resources_of(id)
        .iter()
        .filter_map(|logical| {
            let res = props.get(logical)?;
            // 人が書いた形跡が在るか（§5.2.3c）。`Properties` が無い＝誰も何も書いていない
            let wrote_something = res.props().is_some_and(|b| !b.is_empty());
            let problems = iac_core::relation::permission_problems(props, logical, &res.cfn_type);
            Some(
                problems
                    .into_iter()
                    // 抑制はここ（判定の側ではない）——事実と方針を混ぜない
                    .filter(move |p| {
                        // 指し先が違うのは、いつでも人が書いた間違い
                        p.reason == IamRefState::WrongTarget
                            // 「欠けている」は、取り込んだ正本で人が何か書いた資源だけ
                            || (imported && wrote_something)
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .flatten()
        .collect();
    // 強さは返さない（印は1種類・§5.2.2c）——返すと、使われない枝を呼び側に書かせる
    !problems.is_empty()
}

/// 印の生成・更新・撤去（`sync_unconnected_badges` と同じ形）。絵が在れば絵、無ければ四角（docs/45）。
pub fn sync_permission_badges(
    mut commands: Commands,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    iac: Res<crate::play::design::document::IaCState>,
    assets: Res<SpriteAssets>,
    mut existing: Query<(Entity, &PermissionBadge, &mut Sprite, &mut Transform)>,
) {
    if !city.is_changed() && !iac.is_changed() && !proj.is_changed() {
        return;
    }
    let dress = |sprite: &mut Sprite| match assets.0.get(PERMISSION_BADGE_SPRITE) {
        Some(handle) => {
            sprite.image = handle.clone();
            sprite.color = Color::WHITE;
            sprite.custom_size = None;
        }
        // 絵を外しても意味が消えない（docs/45）
        None => {
            let (color, size) = permission_badge_visual();
            sprite.image = Handle::default();
            sprite.color = color;
            sprite.custom_size = Some(size);
        }
    };
    let mut seen: Vec<NodeId> = Vec::new();
    for (entity, marker, mut sprite, mut transform) in &mut existing {
        match proj.display_pos(&city, marker.0) {
            Some(cell) if permission_badge_wanted(&city, &proj, &iac, marker.0) => {
                seen.push(marker.0);
                dress(&mut sprite);
                *transform = permission_badge_transform(cell);
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    for node in city.graph.nodes() {
        if seen.contains(&node.id) {
            continue;
        }
        if !permission_badge_wanted(&city, &proj, &iac, node.id) {
            continue;
        }
        let Some(cell) = proj.display_pos(&city, node.id) else {
            continue;
        };
        let mut sprite = Sprite::default();
        dress(&mut sprite);
        commands.spawn((
            crate::play::PlayScene,
            PermissionBadge(node.id),
            sprite,
            permission_badge_transform(cell),
        ));
    }
}

/// 門（SG）の表示。建物の手前（タイル前端）に置く小さなバー。
#[derive(Component)]
pub struct GateSprite(pub NodeId);

fn gate_visual(open: bool) -> (Color, Vec2) {
    if open {
        // 開: 目立たない緑のくさび
        (Color::srgb(0.30, 0.62, 0.34), Vec2::new(10.0, 4.0))
    } else {
        // 閉: 赤い遮断バー（Blockedの原因がここだと分かる強い視覚）
        (Color::srgb(0.96, 0.15, 0.10), Vec2::new(18.0, 6.0))
    }
}

fn gate_transform(cell: (i32, i32)) -> Transform {
    let pos = cell_to_world(cell) + Vec2::new(0.0, -TILE_H * 0.38);
    Transform::from_translation(pos.extend(depth_z(cell) + 0.005))
}

pub fn sync_gate_sprites(
    mut commands: Commands,
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut existing: Query<(Entity, &GateSprite, &mut Sprite, &mut Transform)>,
) {
    if !city.is_changed() && !proj.is_changed() {
        return;
    }
    let mut seen: Vec<NodeId> = Vec::new();
    for (entity, marker, mut sprite, mut transform) in &mut existing {
        match (city.graph.node(marker.0), proj.display_pos(&city, marker.0)) {
            (Some(node), Some(cell)) => {
                seen.push(marker.0);
                let (color, size) = gate_visual(node.gate_open);
                sprite.color = color;
                sprite.custom_size = Some(size);
                *transform = gate_transform(cell);
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    for node in city.graph.nodes() {
        if seen.contains(&node.id) {
            continue;
        }
        let Some(cell) = proj.display_pos(&city, node.id) else {
            continue;
        };
        let (color, size) = gate_visual(node.gate_open);
        commands.spawn((
            crate::play::PlayScene,
            GateSprite(node.id),
            Sprite {
                color,
                custom_size: Some(size),
                ..default()
            },
            gate_transform(cell),
        ));
    }
}

/// 配置プレビュー（ゴースト）: ホバー中のセルに半透明で選択サービスを表示。
#[derive(Component)]
pub struct Ghost;

pub(crate) fn spawn_ghost(mut commands: Commands) {
    commands.spawn((
        crate::play::PlayScene,
        Ghost,
        Sprite {
            color: Color::NONE,
            custom_size: Some(Vec2::ONE),
            ..default()
        },
        Anchor::BOTTOM_CENTER,
        Transform::from_translation(Vec3::new(0.0, 0.0, 9.0)),
        Visibility::Hidden,
    ));
}

/// 映していないノードのスプライト（建物と門）を隠す（docs/28 §1）。
///
/// 消さずに見せるかどうかだけ変える——消すと、層を行き来するたびに `sync_node_sprites` が作り直す。
/// 当たり判定は別に塞いである（`node_at` / `node_at_world` が
/// [`BoardProjection::is_shown`](crate::play::rendering::board_view::BoardProjection::is_shown) を読む）。
pub(crate) fn hide_nodes_outside_the_view(
    city: Res<CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    mut nodes: Query<(&NodeSprite, &mut Visibility)>,
    mut gates: Query<(&GateSprite, &mut Visibility), Without<NodeSprite>>,
) {
    if !city.is_changed() && !proj.is_changed() {
        return;
    }
    for (marker, mut vis) in &mut nodes {
        *vis = if proj.is_shown(marker.0) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
    // 門も一緒に隠す——建物だけ消すと、門だけが宙に浮く
    for (marker, mut vis) in &mut gates {
        *vis = if proj.is_shown(marker.0) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::design::city::tests::every_service_once;

    /// 映していないノードにはバッジを持たない（D-3）——`display_pos` は映していなくても `Some` を
    /// 返すので、位置だけ見ると、リージョンを切り替えてもバッジが地面に残る。
    #[test]
    fn a_badge_is_not_wanted_for_a_node_we_are_not_showing() {
        let catalog = Catalog::slice_default();
        let city = every_service_once(&catalog);
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
        assert!(ids.len() >= 2, "前提: 2台以上居る（実際 {}）", ids.len());

        // 全部映しているうちは、全部が未接続なのでバッジが要る
        for id in &ids {
            assert!(
                badge_wanted(&city, &proj, *id),
                "全部映しているのにバッジが要らない: {id:?}"
            );
            // 位置は引ける——`display_pos` では区別できない
            assert!(proj.display_pos(&city, *id).is_some());
        }

        // 1台だけ映す（別リージョンへ切り替えたときの形）
        proj.shown = Some(std::collections::BTreeSet::from([ids[0]]));
        assert!(badge_wanted(&city, &proj, ids[0]), "映しているものには要る");
        for id in &ids[1..] {
            assert!(
                !badge_wanted(&city, &proj, *id),
                "映していないのにバッジが要ると言っている: {id:?}"
            );
            // 位置は引けるので、位置だけ見ると通ってしまう
            assert!(
                proj.display_pos(&city, *id).is_some(),
                "前提: 映していなくても位置は引ける（だから display_pos では判定できない）"
            );
        }
    }

    /// 繋がったらバッジは要らない（映していても）。
    #[test]
    fn a_badge_is_not_wanted_once_the_node_has_a_link() {
        let catalog = Catalog::slice_default();
        let mut city = every_service_once(&catalog);
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
        // `Graph::connect` は重複と自己ループしか見ない（役割の可否は `can_connect` の側）ので、
        // 別の2台なら必ず張れる
        assert!(city.graph.connect(ids[0], ids[1]), "前提: 1本は張れる");
        let linked = city
            .graph
            .edges()
            .iter()
            .flat_map(|(a, b)| [*a, *b])
            .collect::<Vec<_>>();
        assert!(!linked.is_empty(), "前提: 1本は張れた");
        for id in linked {
            assert!(
                !badge_wanted(&city, &proj, id),
                "繋がっているのに要る: {id:?}"
            );
        }
    }

    // =========================================================================
    // 配線は人手だけ（docs/47）。自動配線を消したぶんの試験を、ここで受け直している（docs/47 §5）
    // =========================================================================

    /// カタログに在るサービスが「未知の灰色」で建たず、同じ色を2つのサービスへ配らない
    /// （サービス追加の手順は [docs/14](../../../../../docs/14-feature-backlog.md) §4）。
    ///
    /// 灰色の値は写さず、在りえない id を引いて既定の色を取る。見ているのは「同じ値か」だけで、
    /// 近い色は止められない。
    #[test]
    fn every_service_in_the_catalog_has_its_own_colour() {
        const CATALOG: &str = include_str!("../../../../../assets/catalog.ron");
        let catalog = Catalog::from_ron(CATALOG).expect("assets/catalog.ron");
        // 未知サービスの色（＝これに落ちたら「外観が無い」）
        let unknown = service_color("この id のサービスはカタログに無い");

        let mut given: Vec<(&str, Color)> = Vec::new();
        for def in &catalog.services {
            let color = service_color(&def.id);
            assert_ne!(
                color, unknown,
                "{}（{}）が未知サービスの灰色で建っている——`service_color` に腕が無い",
                def.id, def.name
            );
            if let Some((other, _)) = given.iter().find(|(_, c)| *c == color) {
                panic!(
                    "{} と {other} が同じ色で建っている（盤面で見分けが付かない）",
                    def.id
                );
            }
            given.push((&def.id, color));
        }
        assert!(
            given.len() >= catalog.services.len(),
            "カタログのサービスを見落としている"
        );
    }

    /// 映していない建物には権限の印を出さない（docs/55 §5.2。未接続の印・配線ハンドルと同じ穴）。
    #[test]
    fn a_permission_badge_is_not_wanted_for_a_node_we_are_not_showing() {
        use crate::play::design::document::IaCState;
        let catalog = Catalog::slice_default();
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: None,
        };
        let mut proj = crate::play::rendering::board_view::BoardProjection::default();
        let node = city.graph.add_node(ServiceRef::new("lambda", "mem-128"));
        city.pos.insert(node, (1, 1));
        let _ = &catalog;

        // 正本: Role の無い Lambda（＝印が要る）
        let mut props = iac_core::IaCProperties::new();
        let logical = iac_core::LogicalId::parse("Fn1").expect("論理ID");
        // 人が何か書いている形にする（`Properties` が無い資源には「欠けている」と言わない）
        let mut bag = iac_core::cfn::PropertyBag::new();
        bag.insert(
            "MemorySize".into(),
            iac_core::cfn::CfnValue::Str("128".into()),
        );
        props
            .insert(
                logical.clone(),
                iac_core::IaCResource::with_properties("AWS::Lambda::Function", bag),
            )
            .expect("重複しない");
        let mut bindings = iac_core::NodeBindings::new();
        bindings.bind(node, vec![logical]).expect("結べる");
        let iac = IaCState {
            document: Some(iac_core::IaCDocument {
                resources: props,
                // 取り込んだ構成にする（`InGame` の未設定には印を出さない）
                ..iac_core::IaCDocument::new(iac_core::ImportSource::CfnTemplate)
            }),
            bindings,
            ..Default::default()
        };

        assert!(
            permission_badge_wanted(&city, &proj, &iac, node),
            "前提: 印が要る"
        );
        // 映さなくする（リージョンの切り替えがやること）
        proj.shown = Some(Default::default());
        assert!(
            !permission_badge_wanted(&city, &proj, &iac, node),
            "⚠️ **映していない建物に印が出ている**"
        );
    }

    /// 1リソース分の指定（論理ID・CFn型・プロパティ）。
    type ResourceSpec<'a> = (&'a str, &'a str, &'a [(&'a str, iac_core::cfn::CfnValue)]);

    /// 印の試験用の盤面と正本を1組作る。`source`（ゲーム内か取り込みか）が争点なので引数に取る。
    fn board_with(
        source: iac_core::ImportSource,
        resources: &[ResourceSpec<'_>],
        bound: &str,
    ) -> (CityGraph, crate::play::design::document::IaCState, NodeId) {
        let mut city = CityGraph {
            graph: sim_core::Graph::new(),
            pos: default(),
            change_count: 0,
            default_region: None,
        };
        let node = city.graph.add_node(ServiceRef::new("lambda", "mem-128"));
        city.pos.insert(node, (1, 1));

        let mut props = iac_core::IaCProperties::new();
        for (logical, cfn_type, bag) in resources {
            let mut b = iac_core::cfn::PropertyBag::new();
            for (k, v) in bag.iter() {
                b.insert(k.to_string(), v.clone());
            }
            props
                .insert(
                    iac_core::LogicalId::parse(logical).expect("論理ID"),
                    iac_core::IaCResource::with_properties(*cfn_type, b),
                )
                .expect("重複しない");
        }
        let mut bindings = iac_core::NodeBindings::new();
        bindings
            .bind(
                node,
                vec![iac_core::LogicalId::parse(bound).expect("論理ID")],
            )
            .expect("結べる");
        let iac = crate::play::design::document::IaCState {
            document: Some(iac_core::IaCDocument {
                resources: props,
                ..iac_core::IaCDocument::new(source)
            }),
            bindings,
            ..Default::default()
        };
        (city, iac, node)
    }

    fn get_att(logical: &str, attribute: &str) -> iac_core::cfn::CfnValue {
        iac_core::cfn::CfnValue::Expr(Box::new(iac_core::cfn::CfnExpr::GetAtt {
            logical_id: iac_core::LogicalId::parse(logical).expect("論理ID"),
            attribute: attribute.to_string(),
        }))
    }

    /// ゲーム内で置いた直後の「未設定」には印を出さない——置くたび必ず出る印は読まれなくなる
    /// （`inspector::missing_required` と同じ理由）。
    #[test]
    fn a_freshly_placed_building_gets_no_badge_for_a_missing_role() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, iac, node) = board_with(
            iac_core::ImportSource::InGame,
            &[("Fn1", "AWS::Lambda::Function", &[])],
            "Fn1",
        );
        assert!(
            !permission_badge_wanted(&city, &proj, &iac, node),
            "⚠️ **置いた直後の Lambda に印が出ている**（常に鳴る警告になる）"
        );
        // EC2 の `Expected` も同じ——置いただけで鍵が付かない
        let (city, iac, node) = board_with(
            iac_core::ImportSource::InGame,
            &[("Ec1", "AWS::EC2::Instance", &[])],
            "Ec1",
        );
        assert!(!permission_badge_wanted(&city, &proj, &iac, node));
    }

    /// 取り込んだ文書へ足した建物にも印を出さない——`ImportSource` は文書ごとなので、
    /// 取り込んだ後に置いた建物も「取り込んだもの」に見える（実際の遊び方ではこちらが普通）。
    #[test]
    fn a_building_added_to_an_imported_document_still_gets_no_badge() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, iac, node) = board_with(
            iac_core::ImportSource::CfnTemplate,
            &[
                // 取り込んだ側（`Properties` が在る）——こちらには出る
                (
                    "Imported",
                    "AWS::Lambda::Function",
                    &[("MemorySize", iac_core::cfn::CfnValue::Str("128".into()))],
                ),
                // あとから置いた側（`author::place` は1つも書かない）
                ("Placed", "AWS::Lambda::Function", &[]),
            ],
            "Placed",
        );
        assert!(
            !permission_badge_wanted(&city, &proj, &iac, node),
            "⚠️ **取り込んだ文書へ足した建物に鍵が出ている**（誰も何も書いていない）"
        );
    }

    /// まっさらな盤で、関係のない編集（`MemorySize`）で鍵が出ない——`ImportSource` の関所を外せない理由。
    #[test]
    fn an_unrelated_edit_in_a_fresh_sandbox_does_not_wake_the_badge() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, iac, node) = board_with(
            iac_core::ImportSource::InGame,
            &[(
                "Fn1",
                "AWS::Lambda::Function",
                &[("MemorySize", iac_core::cfn::CfnValue::Str("256".into()))],
            )],
            "Fn1",
        );
        assert!(
            !permission_badge_wanted(&city, &proj, &iac, node),
            "⚠️ **関係のない編集で鍵が起きている**（常に鳴る警告へ戻っている）"
        );
    }

    /// 取り込んだ構成の「未設定」には出す——人が書いたのに欠けている。
    #[test]
    fn an_imported_building_still_gets_a_badge_for_a_missing_role() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, iac, node) = board_with(
            iac_core::ImportSource::CfnTemplate,
            // 人が何か書いている（`MemorySize`）ので、`Role` の欠落は問題
            &[(
                "Fn1",
                "AWS::Lambda::Function",
                &[("MemorySize", iac_core::cfn::CfnValue::Str("128".into()))],
            )],
            "Fn1",
        );
        assert!(
            permission_badge_wanted(&city, &proj, &iac, node),
            "取り込んだ構成の欠陥に印が出ていない"
        );
    }

    /// ゲーム内でも「指し先が違う」なら出す——人が書いた値が間違っている（書かなければ出ない）。
    #[test]
    fn a_wrong_target_shows_even_in_game() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, iac, node) = board_with(
            iac_core::ImportSource::InGame,
            &[
                ("Role1", "AWS::IAM::Role", &[]),
                (
                    "Fn1",
                    "AWS::Lambda::Function",
                    // `Ref` はロール名——ARN が要る欄に名前（docs/55 §6.1.1）
                    &[(
                        "Role",
                        iac_core::cfn::CfnValue::reference("Role1").expect("組める"),
                    )],
                ),
            ],
            "Fn1",
        );
        assert!(
            permission_badge_wanted(&city, &proj, &iac, node),
            "⚠️ **ゲーム内の誤参照に印が出ていない**"
        );
    }

    /// 外部 ARN には出さない——テンプレートの外に在るだけで正当。
    #[test]
    fn an_external_arn_gets_no_badge_in_either_source() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        for source in [
            iac_core::ImportSource::InGame,
            iac_core::ImportSource::CfnTemplate,
        ] {
            let (city, iac, node) = board_with(
                source.clone(),
                &[(
                    "Fn1",
                    "AWS::Lambda::Function",
                    &[(
                        "Role",
                        iac_core::cfn::CfnValue::Str(
                            "arn:aws:iam::123456789012:role/outside".into(),
                        ),
                    )],
                )],
                "Fn1",
            );
            assert!(
                !permission_badge_wanted(&city, &proj, &iac, node),
                "外部 ARN に印が出ている: {source:?}"
            );
        }
    }

    /// 取り込んだあと ARN を入れると消える——直せないと「消せない警告」になる（docs/55 §12）。
    #[test]
    fn filling_in_the_role_clears_an_imported_badge() {
        let proj = crate::play::rendering::board_view::BoardProjection::default();
        let (city, mut iac, node) = board_with(
            iac_core::ImportSource::CfnTemplate,
            &[
                ("Role1", "AWS::IAM::Role", &[]),
                // 人が何か書いている（`MemorySize`）ので、`Role` の欠落は問題
                (
                    "Fn1",
                    "AWS::Lambda::Function",
                    &[("MemorySize", iac_core::cfn::CfnValue::Str("128".into()))],
                ),
            ],
            "Fn1",
        );
        assert!(
            permission_badge_wanted(&city, &proj, &iac, node),
            "前提: 印が出ている"
        );
        // 正しい形で書き込む（`GetAtt(Arn)`）
        let doc = iac.document.as_mut().expect("正本がある");
        let id = iac_core::LogicalId::parse("Fn1").expect("論理ID");
        let res = doc.resources.get_mut(&id).expect("居る");
        res.properties
            .get_or_insert_with(Default::default)
            .insert("Role".into(), get_att("Role1", "Arn"));
        assert!(
            !permission_badge_wanted(&city, &proj, &iac, node),
            "⚠️ **ARN を入れても印が消えない**（盤面の中で直せない）"
        );
    }

    /// 絵が無いときの四角は、未接続の印（黄）と違う色——同じだと「線が無い」と読める（docs/45）。
    #[test]
    fn the_square_fallback_is_one_look_and_not_the_unconnected_yellow() {
        let (problem, _) = permission_badge_visual();
        let (unconnected, _) = unconnected_badge_visual();
        assert_ne!(problem, unconnected, "未接続の印と同じ色になっている");
    }

    /// 未接続の印と重ならない（docs/55 §5.2.2）——右肩と左肩。新しく置いた Lambda は両方出る。
    #[test]
    fn the_two_badges_sit_on_opposite_shoulders() {
        let cell = (3, 4);
        let permission = permission_badge_transform(cell).translation.x;
        let unconnected = unconnected_badge_transform(cell).translation.x;
        let base = cell_to_world(cell).x;
        assert!(permission < base, "権限の印が左肩に無い");
        assert!(unconnected > base, "未接続の印が右肩に無い");
        assert!(
            (permission - unconnected).abs() > 20.0,
            "2つの印が近すぎる（重なって読めない）"
        );
        // 未接続の点より遠くへ置く——印が大きいので、同じ寄せ幅では建物に食い込む
        assert!(
            (permission - base).abs() > (unconnected - base).abs(),
            "権限の印が未接続の点より内側に在る（建物に食い込む）"
        );
        // 上へも寄せる——横だけでは背の低い建物（Lambda 48）で重なる
        let permission_y = permission_badge_transform(cell).translation.y;
        let unconnected_y = unconnected_badge_transform(cell).translation.y;
        assert!(
            permission_y > unconnected_y,
            "権限の印が未接続の点より下に在る（建物に食い込む）"
        );
    }

    /// 絵を足したら `texture_px` にも腕を足す——無いと `building_size(role)` に落ち、絵が箱の寸法へ
    /// 潰れて建つ。宣言と実物の一致まで見る——絵を作り直して寸法だけ直し忘れると、縦横比が狂う。
    #[test]
    fn every_sprite_declares_the_size_it_actually_is() {
        const CATALOG: &str = include_str!("../../../../../assets/catalog.ron");
        let catalog = Catalog::from_ron(CATALOG).expect("assets/catalog.ron");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/sprites");

        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("assets/sprites が読めない") {
            let path = entry.expect("読めない要素").path();
            if path.extension().and_then(|e| e.to_str()) != Some("png") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("ファイル名が読めない")
                .to_string();
            // カタログに居るサービスの絵だけを見る（タイル・歩行者・工事中は別枠）
            if !catalog.services.iter().any(|d| d.id == stem) {
                continue;
            }
            let declared = texture_px(&stem).unwrap_or_else(|| {
                panic!("{stem}.png が在るのに `texture_px` に腕が無い（箱の寸法へ潰れて建つ）")
            });
            // PNG は 8バイトの署名＋長さ4＋`IHDR`4 のあとに 幅4・高さ4（ビッグエンディアン）
            let bytes = std::fs::read(&path).expect("PNG が読めない");
            let actual = Vec2::new(
                u32::from_be_bytes(bytes[16..20].try_into().unwrap()) as f32,
                u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as f32,
            );
            assert_eq!(
                declared, actual,
                "{stem}.png は実物が {actual:?} なのに `texture_px` は {declared:?} と言っている"
            );
            checked += 1;
        }
        // 1枚も見ずに通らない——絵の置き場所を変えたら鳴る
        assert!(
            checked >= 10,
            "見た絵が {checked} 枚しかない（置き場所が変わった？）"
        );
    }

    // =========================================================================
    // 掴んでいることが見た目で分かる（docs/62 §2.1）
    // =========================================================================

    use crate::play::placement::{DragInfo, DragState};

    fn grabbing(id: NodeId, dragging: bool) -> DragState {
        DragState(Some(DragInfo {
            id,
            from_cell: (3, 3),
            press_world: Vec2::ZERO,
            dragging,
            hover: Some((5, 5)),
        }))
    }

    /// 上がるのは掴んでいる1台だけ。押しただけ（`DRAG_THRESHOLD` 未満で `dragging` が立たない）
    /// では上げない——上げると、クリックのたびに建物が跳ねる。
    #[test]
    fn only_the_building_in_hand_is_lifted() {
        let a = NodeId(1);
        let b = NodeId(2);

        // 誰も掴んでいない
        let idle = DragState(None);
        assert_eq!(grab_lift(&idle, a), 0.0, "掴んでいないのに上がっている");

        // 押しただけ（しきい値未満）
        let pressed = grabbing(a, false);
        assert_eq!(
            grab_lift(&pressed, a),
            0.0,
            "押しただけで上がった——クリックのたびに建物が跳ねる"
        );

        // 掴んで動かしている
        let held = grabbing(a, true);
        assert!(
            grab_lift(&held, a) > 0.0,
            "掴んでいるのに上がらない——画面で見分けが付かない（docs/62 §2.1）"
        );
        assert_eq!(
            grab_lift(&held, b),
            0.0,
            "掴んでいない建物まで上がった——どれを持っているか分からない"
        );
    }

    /// 本物の `World` で、上げて・戻すところまで回す（docs/62 §2.1）——`refresh_node_appearance` は
    /// 変化が無いと早期 return するので、掴みの変化を見ていないと盤面を触るまで浮いたまま戻らない。
    #[test]
    fn the_building_comes_back_down_when_it_is_let_go() {
        let mut world = World::new();
        world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::panic,
        ));
        let mut city = CityGraph::default();
        let id = city.graph.add_node(ServiceRef::new("ec2", "t3.micro"));
        city.pos.insert(id, (3, 3));
        world.insert_resource(city);
        world.insert_resource(crate::play::rendering::board_view::BoardProjection::default());
        world.insert_resource(CatalogRes(Catalog::slice_default()));
        world.insert_resource(SpriteAssets::default());
        world.insert_resource(DragState(None));
        world.spawn((NodeSprite(id), Sprite::default(), Transform::default()));

        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(refresh_node_appearance);

        let y_of = |w: &mut World| {
            w.query::<(&NodeSprite, &Transform)>()
                .iter(w)
                .find(|(m, _)| m.0 == id)
                .map(|(_, t)| t.translation.y)
                .expect("建物のスプライトが居る")
        };

        // ① 置いてあるだけ——ここが基準
        schedule.run(&mut world);
        let resting = y_of(&mut world);

        // ② 掴む——盤面（正本）は変えない
        world.insert_resource(grabbing(id, true));
        schedule.run(&mut world);
        let lifted = y_of(&mut world);
        assert!(
            lifted > resting,
            "掴んでも建物が動かない（{resting} → {lifted}）——\
             ⛔ **盤面が変わっていないと早期 return していないか**"
        );

        // ③ 離す——ここでも盤面は変えない（同じマスへ戻した場合）
        world.insert_resource(DragState(None));
        schedule.run(&mut world);
        let dropped = y_of(&mut world);
        assert_eq!(
            dropped, resting,
            "離したのに建物が浮いたまま——盤面を触るまで戻らない"
        );
    }
}
