//! HUD を窓なしで描く試験の土台（docs/71 R3-2・S4 の egui の土台）。
//!
//! 本物の `PlayPlugin` を載せた `App` でサンドボックスへ入り、描画のパス
//! （`EguiPrimaryContextPass`）を egui の1フレームの中で回す。描かれた字・その場所・
//! 押した結果を見る。
//!
//! - 窓・GPU は使わない——`Startup`（絵の読み込み）は回さず、中身の読み込み（`load_content`）の
//!   代わりに同梱の中身を直接入れる。
//! - `Area`（盤面のバッジ・窓）は初回フレームを測るだけに使い、何も塗らない——状態を変えたら
//!   [`Hud::settle`] で2フレーム回してから見る。
//! - `Update` は回さない。`Update` の系統が要る試験は、その系統を自分で回す。

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy_egui::egui;
use bevy_egui::{EguiContext, EguiPrimaryContextPass, PrimaryEguiContext};
use game_app::dialogs::{FrontDialog, FrontWindow};
use sim_core::NodeId;

/// 描かれた字1つ: 中身・矩形・切り抜き
#[derive(Debug, Clone)]
pub struct Drawn {
    pub text: String,
    pub rect: egui::Rect,
    pub clip: egui::Rect,
    /// 字の色（最初の区切りの色。区切りが色を持たなければ既定の色）
    pub color: egui::Color32,
}

pub struct Hud {
    /// 当てたUIフォントのファイル（本番と同じ `assets/fonts/` の最初のもの）
    pub font_path: std::path::PathBuf,
    pub app: App,
    pub ctx: egui::Context,
    pub screen: egui::Rect,
    /// 直前に描いたフレーム
    pub last: Option<egui::FullOutput>,
    /// egui の時計（秒）。進めないと、畳む・開くの動きが終わらない（中身が描かれ続ける）
    pub time: f64,
}

impl Hud {
    /// サンドボックスへ入った直後の HUD（1600×900）
    pub fn sandbox() -> Self {
        Self::sandbox_sized(1600.0, 900.0)
    }

    /// 画面の大きさを指定してサンドボックスへ入る
    pub fn sandbox_sized(width: f32, height: f32) -> Self {
        Self::enter(game_app::content::PlaySource::Sandbox, width, height)
    }

    /// ミッションへ入った直後の HUD（1600×900）。試験では目次が空なので、埋め込みの M1 に入る
    pub fn mission() -> Self {
        Self::mission_sized(1600.0, 900.0)
    }

    /// 画面の大きさを指定してミッションへ入る
    pub fn mission_sized(width: f32, height: f32) -> Self {
        Self::enter(game_app::content::PlaySource::Mission, width, height)
    }

    fn enter(source: game_app::content::PlaySource, width: f32, height: f32) -> Self {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(bevy::ecs::error::FallbackErrorHandler(
                bevy::ecs::error::panic,
            ))
            .init_state::<game_app::GameState>()
            .add_plugins((game_app::content::ContentPlugin, game_app::play::PlayPlugin))
            .insert_resource(bevy_egui::EguiUserTextures::default())
            .insert_resource(game_app::play::rendering::buildings::SpriteAssets::default());
        // 地面のタイルは絵を作って持ち、絵の読み込みを頼む（GPU へは送らない・読めなくても描くのは続く）
        app.add_plugins(bevy::asset::AssetPlugin::default())
            .init_asset::<Image>();
        // 画面の窓の排他と設定（本番では画面の切り替えの側が持つ）
        app.init_resource::<FrontDialog>();
        app.insert_resource(game_app::screens::settings::Settings::default());
        // 取り込みはファイルの落とし込みも読む（本番では窓の側が登録する）
        app.add_message::<bevy::window::FileDragAndDrop>();
        // 試験では本物のセーブの置き場を使わない
        app.insert_resource(game_app::persistence::sandbox::SandboxSaveFile(None));
        app.insert_resource(game_app::content::MissionIndex(Vec::new()));
        app.insert_resource(game_app::content::CatalogRes(
            sim_core::Catalog::slice_default(),
        ));
        app.insert_resource(source);
        let entity = app
            .world_mut()
            .spawn((EguiContext::default(), PrimaryEguiContext))
            .id();
        let ctx = app
            .world_mut()
            .entity_mut(entity)
            .get_mut::<EguiContext>()
            .expect("egui の文脈")
            .get_mut()
            .clone();
        // 本番と同じ字と色で描く——既定フォントでは字幅が違い、はみ出しの検査が外れる。
        // 本番は画面の側（`screens`）が起動時に1回当てる。同じ関数から組む
        let fonts_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let (fonts, font_path) = game_app::screens::ui_font_definitions(&fonts_dir)
            .unwrap_or_else(|why| panic!("試験の土台に本番のフォントを当てられない: {why}"));
        ctx.set_fonts(fonts);
        ctx.set_visuals(game_app::play::ui::theme::visuals());
        app.world_mut()
            .resource_mut::<NextState<game_app::GameState>>()
            .set(game_app::GameState::InGame);
        app.world_mut().run_schedule(StateTransition);
        let mut hud = Self {
            font_path,
            app,
            ctx,
            screen: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height)),
            last: None,
            time: 0.0,
        };
        hud.settle();
        hud
    }

    /// 描画のパスを egui の1フレームで回す（描き直しを求められている間は回し直す）
    pub fn frame(&mut self, events: Vec<egui::Event>) -> &egui::FullOutput {
        // 1フレーム 0.25 秒——動きは終わり、押して離す2フレームはクリックの時間に収まる
        self.time += 0.25;
        let mut input = egui::RawInput {
            screen_rect: Some(self.screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        // 本番は毎フレームの `Update` で見ている地域を落ち着かせる（起動直後は `Unset`）。
        // `Update` 全体は回さないので、描画に要るこれだけを先に当てる
        {
            use bevy::ecs::system::RunSystemOnce;
            self.app
                .world_mut()
                .run_system_once(game_app::play::rendering::board_view::settle)
                .expect("見ている地域を落ち着かせられる");
        }
        // 本番の bevy_egui（`run_egui_context_pass_loop_system`）と同じく `run_ui` で回す。
        // `begin_pass` と `end_pass` で回すと、egui は盤面の上でも「UI の上」と答え、
        // パネルを押したクリックが盤面へ抜けることを見つけられない
        let mut last = None;
        for _ in 0..4 {
            let world = self.app.world_mut();
            let mut out = self.ctx.run_ui(input.take(), |_| {
                world.run_schedule(EguiPrimaryContextPass);
            });
            out.textures_delta.clear();
            let again = out.platform_output.requested_discard();
            last = Some(out);
            if !again {
                break;
            }
        }
        // フェーズの遷移などは次の `StateTransition` で効く
        self.app.world_mut().run_schedule(StateTransition);
        self.last = last;
        self.last.as_ref().expect("1回は回る")
    }

    /// 入力なしで2フレーム回す——`Area` は初回を測るだけに使い、何も塗らない
    pub fn settle(&mut self) -> &egui::FullOutput {
        self.frame(Vec::new());
        self.frame(Vec::new())
    }

    /// 直前のフレームに描かれた字すべて
    pub fn drawn(&self) -> Vec<Drawn> {
        fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<Drawn>) {
            match shape {
                egui::Shape::Text(t) => out.push(Drawn {
                    text: t.galley.job.text.clone(),
                    rect: egui::Rect::from_min_size(t.pos, t.galley.size()),
                    clip,
                    color: t
                        .override_text_color
                        .or_else(|| {
                            t.galley
                                .job
                                .sections
                                .first()
                                .map(|s| s.format.color)
                                .filter(|c| *c != egui::Color32::PLACEHOLDER)
                        })
                        .unwrap_or(t.fallback_color),
                }),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for c in &self.last.as_ref().expect("描いてから見る").shapes {
            walk(&c.shape, c.clip_rect, &mut found);
        }
        found
    }

    /// 直前のフレームに描かれた字の中身（落ちたときに何が出ていたかを言うため）
    pub fn texts(&self) -> Vec<String> {
        self.drawn().into_iter().map(|d| d.text).collect()
    }

    /// `label` を含む字のうち最初の1つ
    pub fn find(&self, label: &str) -> Option<Drawn> {
        self.drawn().into_iter().find(|d| d.text.contains(label))
    }

    /// `label` が描かれていることを確かめて返す
    pub fn must_show(&self, label: &str) -> Drawn {
        self.find(label).unwrap_or_else(|| {
            panic!(
                "⚠️ **「{label}」が描かれていない**——この試験は何も見ていない\n出ていた字 {:?}",
                self.texts()
            )
        })
    }

    /// `label` が見える——描かれ、切り抜きにも画面にも収まっている（1px の誤差は許す）
    pub fn is_visible(&self, label: &str) -> bool {
        self.find(label).is_some_and(|d| {
            let inside = |r: egui::Rect| r.expand(1.0).contains_rect(d.rect);
            inside(d.clip) && inside(self.screen)
        })
    }

    /// `label` が `area` の中に見える（同じ字が別のパネルにも出るときに場所で分ける）
    pub fn is_visible_in(&self, label: &str, area: egui::Rect) -> bool {
        self.drawn().into_iter().any(|d| {
            let inside = |r: egui::Rect| r.expand(1.0).contains_rect(d.rect);
            d.text.contains(label)
                && area.contains(d.rect.center())
                && inside(d.clip)
                && inside(self.screen)
        })
    }

    /// `at` の上で縦にスクロールする（負の値で下へ送る）
    pub fn scroll(&mut self, at: egui::Pos2, dy: f32) {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.settle();
    }

    /// `at` を押して離す（押して離す2フレーム）
    pub fn click_at(&mut self, at: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(at), press(true)]);
        self.frame(vec![press(false)]);
        self.settle();
    }

    /// `label` の上にポインタを置いたまま、説明（tooltip）が出るまで回す
    pub fn hover(&mut self, label: &str) {
        let at = self.must_show(label).rect.center();
        self.hover_at(at);
    }

    /// `at` にポインタを置いたまま、説明（tooltip）が出るまで回す。
    /// 折り返した字は矩形の真ん中が別の部品に掛かることがあるので、置く点を選ぶときに使う
    pub fn hover_at(&mut self, at: egui::Pos2) {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        for _ in 0..4 {
            self.frame(Vec::new());
        }
    }

    /// 折りたたみの見出し `label` の左の三角を押す（開く・畳む）
    pub fn toggle(&mut self, label: &str) {
        let head = self.must_show(label).rect;
        self.click_at(egui::pos2(head.min.x - 7.0, head.center().y));
    }

    /// 字がちょうど `label` の見出しを開け閉めする（同じ語を含む釦が別の所に在るとき）
    pub fn toggle_exact(&mut self, label: &str) {
        let head = (self.drawn().into_iter())
            .find(|d| d.text == label)
            .unwrap_or_else(|| panic!("見出し「{label}」が無い: {:?}", self.texts()))
            .rect;
        self.click_at(egui::pos2(head.min.x - 7.0, head.center().y));
    }

    /// 本番の系統を1回だけ回し、描き直す（`Update`・`PostUpdate` の系統を押した後に当てる）
    pub fn run<M>(&mut self, system: impl IntoSystem<(), (), M>) {
        use bevy::ecs::system::RunSystemOnce;
        self.world_mut()
            .run_system_once(system)
            .expect("系統を回せる");
        self.settle();
    }

    /// テンプレートを本番の取り込みの道で入れる（`ImportPathInput` へ要求を置き、
    /// `ui::windows::import::run_import` を1回回す）。ファイルは一時置き場に書く（本物のセーブ・資産は触らない）
    pub fn import(&mut self, name: &str, template: &str) {
        let dir = std::env::temp_dir().join("cloud-universe-hud-import");
        std::fs::create_dir_all(&dir).expect("一時置き場を作れる");
        // 試験は並んで走るので、呼ぶたびに別の名前にする（書きかけを別の試験が読まない）
        static SERIAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = dir.join(format!("{name}-{}-{serial}.json", std::process::id()));
        std::fs::write(&path, template).expect("テンプレートを書ける");
        self.world_mut()
            .resource_mut::<game_app::play::ui::windows::import::ImportPathInput>()
            .requested = Some(path);
        self.run(game_app::play::ui::windows::import::run_import);
    }

    /// 字がちょうど `label` のものを押す（「書き出す」と「設計図を書き出す」のように、
    /// 押したいボタンの字が別の字の一部になっているとき）
    pub fn click_exact(&mut self, label: &str) {
        let at = self
            .drawn()
            .into_iter()
            .find(|d| d.text == label)
            .unwrap_or_else(|| {
                panic!(
                    "⚠️ **「{label}」ちょうどの字が描かれていない**\n出ていた字 {:?}",
                    self.texts()
                )
            })
            .rect
            .center();
        self.click_at(at);
    }

    /// `label` を押す
    pub fn click(&mut self, label: &str) {
        let at = self.must_show(label).rect.center();
        self.click_at(at);
    }

    /// パネルの地の塗り（画面の端に付いた、`panel_fill` の不透明な矩形）
    pub fn panel_fills(&self) -> Vec<egui::Rect> {
        let fill = self.ctx.global_style().visuals.panel_fill;
        let edge = |r: &egui::Rect| {
            r.min.x <= self.screen.min.x + 1.0
                || r.min.y <= self.screen.min.y + 1.0
                || r.max.x >= self.screen.max.x - 1.0
                || r.max.y >= self.screen.max.y - 1.0
        };
        self.last
            .as_ref()
            .expect("描いてから見る")
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == fill && edge(&r.rect) => Some(r.rect),
                _ => None,
            })
            .collect()
    }

    /// 直前のフレームに塗られた矩形（位置と塗りの色）——字ではなく絵で描くもの（需要カーブの棒など）を見る
    pub fn filled_rects(&self) -> Vec<(egui::Rect, egui::Color32)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(egui::Rect, egui::Color32)>) {
            match shape {
                egui::Shape::Rect(r) => out.push((r.rect, r.fill)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for c in &self.last.as_ref().expect("描いてから見る").shapes {
            walk(&c.shape, &mut found);
        }
        found
    }

    /// 盤面の操作から除く領域として、HUD が記録したもの（`UiPanels`）
    pub fn recorded_panels(&self) -> Vec<egui::Rect> {
        self.world()
            .resource::<game_app::play::input::gesture::UiPanels>()
            .0
            .iter()
            .map(|r| {
                egui::Rect::from_min_max(egui::pos2(r.min.x, r.min.y), egui::pos2(r.max.x, r.max.y))
            })
            .collect()
    }

    /// 窓を開く
    pub fn open(&mut self, window: FrontWindow) {
        self.world_mut().resource_mut::<FrontDialog>().open(window);
        self.settle();
    }

    /// 建物を選ぶ（インスペクタが開く）——`None` で外す
    pub fn select(&mut self, node: Option<NodeId>) {
        self.world_mut()
            .resource_mut::<game_app::play::placement::SelectedNode>()
            .0 = node;
        self.settle();
    }

    /// 正本の論理IDから盤面の建物を引く
    pub fn node_of(&self, logical: &str) -> NodeId {
        self.world()
            .resource::<game_app::play::design::document::IaCState>()
            .bindings
            .owner_of(&iac_core::cfn::LogicalId::parse(logical).expect("論理ID"))
            .unwrap_or_else(|| panic!("{logical} が盤面に無い"))
    }

    pub fn world(&self) -> &World {
        self.app.world()
    }

    pub fn world_mut(&mut self) -> &mut World {
        self.app.world_mut()
    }
}

/// 土台そのものが動く——サンドボックスへ入った HUD が、上の帯と左パネルと盤面のバッジを描く
#[test]
fn the_hud_draws_in_a_headless_frame() {
    let hud = Hud::sandbox();
    // 本番と同じフォントで描いている（egui の既定フォントには日本語の字が無い）
    assert!(
        hud.font_path.to_string_lossy().contains("PixelMplus"),
        "本番のフォントではない: {}",
        hud.font_path.display()
    );
    assert!(
        hud.ctx
            .fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), "絞り込み未保存")),
        "日本語の字が描けない——本番のフォントが当たっていない"
    );
    for label in ["▶ 実行", "ファイル", "サービス", "リクエスト元  "] {
        assert!(
            hud.is_visible(label),
            "「{label}」が見えない: {:?}",
            hud.texts()
        );
    }
    assert!(
        hud.panel_fills().len() >= 2,
        "上の帯と左パネルの地が見つからない: {:?}",
        hud.panel_fills()
    );
}
