//! Cloud The World（仮題）— 実行可能ファイル。
//! アプリの組み立てだけを行い、中身は `game_app` ライブラリ（lib.rs）にある。

use bevy::prelude::*;
use bevy_egui::EguiPlugin;
use game_app::{GameState, TITLE, content, persistence, play, screens};

fn main() {
    // cargo実行時のBevy既定アセットルートはバイナリクレートのmanifest dir基準になり、
    // ワークスペース構成ではルートの assets/ を見つけられない。CWDに assets/ があればそれを使う。
    // （配布ビルドでは環境変数未設定のままexe隣の assets/ が使われる）
    if std::env::var_os("BEVY_ASSET_ROOT").is_none() && std::path::Path::new("assets").exists() {
        // SAFETY: main先頭・スレッド生成前の一度きりの環境変数設定
        unsafe {
            std::env::set_var("BEVY_ASSET_ROOT", std::env::current_dir().unwrap());
        }
    }
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        // 綴りは `game_app::TITLE` の1本（ここで書かない）
                        title: TITLE.into(),
                        resolution: (1280, 720).into(),
                        ..default()
                    }),
                    ..default()
                })
                .set(ImagePlugin::default_nearest()),
        )
        .add_plugins(EguiPlugin::default())
        .insert_resource(ClearColor(Color::srgb(0.09, 0.11, 0.09)))
        .init_state::<GameState>()
        .add_systems(Startup, setup_camera)
        .add_plugins((
            content::ContentPlugin,
            screens::ScreensPlugin,
            persistence::progress::SavePlugin,
            play::PlayPlugin,
        ))
        .run();
}

/// 盤面の表示倍率（固定）。等倍は小さすぎ、2倍は大きすぎたので、実機で見比べて 1.4 にした。
///
/// 整数倍ではないので、ドット絵（`default_nearest`）の1pxが2pxになる列と1pxのままの列が
/// 混じり、輪郭が場所によって太く見える——読みやすさを優先した。揃えたいなら 1.0 か 2.0 へ
/// （中間で滑らかにするには線形補間が要り、絵がぼやける）。
///
/// 利用者が操作するズームではない（`play::input::camera_pan` の「ズームは置かない」は覆さない）。
/// 当たり判定と可動域は自動で追従する——`cursor_world` は `viewport_to_world_2d` を通し、
/// 可動域は `viewport_size(projection)` を読むので、どちらも倍率を織り込んでいる
/// （この定数を直に読んでいる箇所は無い）。
const BOARD_ZOOM: f32 = 1.4;

fn setup_camera(mut commands: Commands) {
    commands.spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            // `scale` は「ワールド何単位を画面1pxに映すか」——倍率の逆数
            scale: 1.0 / BOARD_ZOOM,
            ..OrthographicProjection::default_2d()
        }),
    ));
}
