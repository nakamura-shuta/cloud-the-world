//! 地面の絵（マスのタイルと昼夜の色）。

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::content::MissionRes;
use crate::play::design::city::{GRID_H, GRID_W, TILE_H, TILE_W, cell_to_world};
use crate::play::simulation::run::SimRes;

/// ダイヤ型タイル画像をコード生成する（アセット導入までのプレースホルダ）。
fn diamond_image(rgb: [u8; 3]) -> Image {
    let (w, h) = (TILE_W as u32, TILE_H as u32);
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 + 0.5) / (TILE_W / 2.0) - 1.0;
            let dy = (y as f32 + 0.5) / (TILE_H / 2.0) - 1.0;
            let inside = dx.abs() + dy.abs() <= 1.0;
            let i = ((y * w + x) * 4) as usize;
            if inside {
                data[i] = rgb[0];
                data[i + 1] = rgb[1];
                data[i + 2] = rgb[2];
                data[i + 3] = 255;
            }
        }
    }
    Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

pub(crate) fn spawn_grid(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    asset_server: Res<AssetServer>,
) {
    // アセットがあればテクスチャタイル、無ければコード生成ダイヤにフォールバック。
    // tile_dark 未提供の間は tile_light を暗めにティントして市松にする
    let tex_light = crate::content::asset_fs_path("sprites/tile_light.png")
        .exists()
        .then(|| asset_server.load("sprites/tile_light.png"));
    let tex_dark = crate::content::asset_fs_path("sprites/tile_dark.png")
        .exists()
        .then(|| asset_server.load("sprites/tile_dark.png"));
    let (gen_light, gen_dark) = if tex_light.is_none() {
        (
            Some(images.add(diamond_image([46, 58, 44]))),
            Some(images.add(diamond_image([40, 51, 39]))),
        )
    } else {
        (None, None)
    };
    // `GLOBAL` 帯も地面として敷く（docs/28 §1.8）——敷かないと帯の建物が宙に浮いて見える。
    // 色は青寄りの暗い面にする（地面と同じ色だと「盤面の続き」に見える）
    let strip = images.add(diamond_image([38, 40, 58]));
    for gx in 0..GRID_W {
        commands.spawn((
            crate::play::PlayScene,
            GridTile { base: Color::WHITE },
            Sprite {
                image: strip.clone(),
                color: Color::WHITE,
                ..default()
            },
            Transform::from_translation(
                cell_to_world((gx, crate::play::rendering::board_view::GLOBAL_ROW)).extend(0.0),
            ),
        ));
    }
    for gx in 0..GRID_W {
        for gy in 0..GRID_H {
            let is_light = (gx + gy) % 2 == 0;
            let (handle, color) = match (&tex_light, &tex_dark) {
                (Some(l), Some(d)) => (if is_light { l } else { d }.clone(), Color::WHITE),
                (Some(l), None) => (
                    l.clone(),
                    if is_light {
                        Color::WHITE
                    } else {
                        Color::srgb(0.84, 0.84, 0.84)
                    },
                ),
                _ => (
                    if is_light {
                        gen_light.clone().unwrap()
                    } else {
                        gen_dark.clone().unwrap()
                    },
                    Color::WHITE,
                ),
            };
            commands.spawn((
                crate::play::PlayScene,
                GridTile { base: color },
                Sprite {
                    image: handle,
                    color,
                    ..default()
                },
                Transform::from_translation(cell_to_world((gx, gy)).extend(0.0)),
            ));
        }
    }
}

/// 地面タイル（昼夜ティント用に基本色を保持）。
#[derive(Component)]
pub(crate) struct GridTile {
    pub base: Color,
}

/// 壁時計から地面の明るさ（夜0.62〜昼1.0、5-7時/18-20時でなめらかに遷移）。
fn daylight_factor(wall_min: u32) -> f32 {
    let h = (wall_min % 1440) as f32 / 60.0;
    if !(5.0..20.0).contains(&h) {
        0.62
    } else if h < 7.0 {
        0.62 + (h - 5.0) / 2.0 * 0.38
    } else if h < 18.0 {
        1.0
    } else {
        1.0 - (h - 18.0) / 2.0 * 0.38
    }
}

/// 実行中はゲーム内時刻に合わせて地面を暗くする（「夜」が見えるように）。設計中は昼固定。
pub(crate) fn day_night_tint(
    sim: Option<Res<SimRes>>,
    mission: Res<MissionRes>,
    mut tiles: Query<(&GridTile, &mut Sprite)>,
) {
    let factor = match sim.as_ref().and_then(|s| s.last.as_ref()) {
        Some(r) => daylight_factor(mission.0.start_min + r.t_min),
        None => 1.0,
    };
    for (tile, mut sprite) in &mut tiles {
        let b = tile.base.to_srgba();
        let target = Color::srgb(b.red * factor, b.green * factor, b.blue * factor);
        if sprite.color != target {
            sprite.color = target;
        }
    }
}
