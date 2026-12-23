//! コンテンツ層: アセットパスの解決と、カタログ/ミッションの読み込み。
//!
//! play と screens（ミッション選択など）の両方から使うので、どちらにも属さない層に置く。
//! ここは「データを読む」だけで、盤面の組み立ては play の責務。

use bevy::prelude::*;
use sim_core::{Catalog, Mission};

use crate::GameState;

/// カタログとミッション目次を起動時に読み込み、以後は共有する。
pub struct ContentPlugin;

impl Plugin for ContentPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MissionSlot>()
            .init_resource::<MissionIndex>()
            .init_resource::<PlaySource>()
            .add_systems(PreStartup, load_content);
    }
}

/// カタログを読み、ミッションを走査して目次を作る（起動時に1回）。
fn load_content(mut commands: Commands) {
    let catalog = load_catalog();
    let index = discover_missions(&catalog);
    info!("ミッションを{}本発見", index.len());
    commands.insert_resource(MissionIndex(index));
    commands.insert_resource(CatalogRes(catalog));
}

/// ミッション選択画面に入るたびに再走査する（RONを足して戻れば一覧に増えている）。
pub(crate) fn refresh_mission_index(catalog: Res<CatalogRes>, mut index: ResMut<MissionIndex>) {
    index.0 = discover_missions(&catalog.0);
}

/// プレイ画面が何を読んでいるか（docs/02 §1.3）。
///
/// サンドボックスをミッションの一種として持つ（`Mission` 型は同じで、制約を外しただけ）ので、
/// プレイ画面のシステムはこの区別をほとんど意識しなくてよい。
/// 意識するのは「★を記録しない」「クリア条件を出さない」ところだけ。
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaySource {
    #[default]
    Mission,
    /// 自由建設。全サービスが置けて設定変更でき、★は付かない
    Sandbox,
}

impl PlaySource {
    pub fn is_sandbox(self) -> bool {
        self == PlaySource::Sandbox
    }
}

/// ミッションを遊べるか。2026-09-02 に開けた（docs/14 項目13）。
///
/// チュートリアルは未実装で、バランスも暫定（どちらも docs/14 項目13 の残り）。
/// 閉じ直すときはここを `false` にするだけでよい（入口は [`enter_missions`] の1本）。
/// その日は番人 `the_gate_matches_what_the_docs_say_about_missions` が鳴るので、
/// docs/14 とこの説明も同じコミットで直す。
pub const fn missions_available() -> bool {
    true
}

/// ミッションへ入る唯一の入口。
///
/// ボタンは2つある（タイトルの `MISSIONS` と、プレイ中の `< MISSIONS`）ので、可否の判定を
/// ここへ寄せる——ボタンだけ隠すと、もう片方から素通りできる。無効ならタイトルへ返す
/// （画面を据え置くと「押しても何も起きない」に見える）。
///
/// `PlaySource` はここで触らない——立てるのは選択画面の1箇所。
pub fn enter_missions(next: &mut NextState<GameState>) {
    next.set(if missions_available() {
        GameState::MissionSelect
    } else {
        GameState::Title
    });
}

/// 遊びの画面から出る唯一の出口。
///
/// サンドボックスはミッション選択を経由せずタイトルへ返す——一覧から入る場ではないので、
/// 挟むと「なぜミッション？」になる。行き先の判断はここ1本で、画面側で `set` を書かない
/// （[`enter_missions`] と同じ規律・番人 `missions_are_entered_through_one_gate`）。
pub fn leave_play(next: &mut NextState<GameState>, is_sandbox: bool) {
    if is_sandbox {
        next.set(GameState::Title);
    } else {
        enter_missions(next);
    }
}

/// 読み込み済みミッション。
#[derive(Resource)]
pub struct MissionRes(pub Mission);

/// 読み込み済みサービスカタログ。
#[derive(Resource)]
pub struct CatalogRes(pub Catalog);

/// 現在選択中のミッション（`MissionIndex` の0基点インデックス）。
#[derive(Resource, Default)]
pub struct MissionSlot(pub usize);

/// 発見済みミッションの目次。1ファイル1ミッション（docs/06 §2）。
/// ファイルを置けば増え、消せば消える——中央レジストリは持たない。
#[derive(Resource, Default)]
pub struct MissionIndex(pub Vec<MissionEntry>);

/// 目次の1件（本体は選択時に読み直す＝RONを編集しながら遊べる）。
pub struct MissionEntry {
    /// 読み込み元。None は埋め込みフォールバック（assets/ が無い環境の非常口）
    pub path: Option<std::path::PathBuf>,
    pub id: String,
    pub title: String,
    pub chapter: u32,
    pub order: u32,
}

/// Bevy のアセットルート（`BEVY_ASSET_ROOT` か exe の隣）配下の assets/ 相対パスを実 FS パスへ
/// 解決する。AssetServer と同じ場所を fs API から見るために使う。
pub(crate) fn asset_fs_path(rel: &str) -> std::path::PathBuf {
    let base = std::env::var_os("BEVY_ASSET_ROOT")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        })
        .unwrap_or_default();
    base.join("assets").join(rel)
}

/// 非常口: assets/ が見つからない環境でも最低1本は遊べるようにするための埋め込み。
/// 通常はディレクトリ走査が正（埋め込みのミッション一覧は持たない）。
const EMBEDDED_FALLBACK: &str = include_str!("../../../../assets/missions/mission01.ron");

/// `assets/missions/*.ron` を走査してミッションの目次を作る（docs/06 §2・§6）。
///
/// 並び順は (chapter, order, ファイル名)。ファイル名は同値時の決定的なタイブレーク。
/// 壊れたファイルは一覧から外すが、警告に出す（黙って消えると取りこぼしに気づけない）。
pub fn discover_missions(catalog: &Catalog) -> Vec<MissionEntry> {
    discover_missions_in(&asset_fs_path("missions"), catalog)
}

/// [`discover_missions`] の場所を引数で受ける形。
///
/// 試験はこちらを呼ぶ——`BEVY_ASSET_ROOT` をプロセス全体に立てると、同じバイナリで並列に走る
/// 別の試験が読む場所まで変わる（`screens::ui_font_definitions` と同じ理由）。
pub fn discover_missions_in(dir: &std::path::Path, catalog: &Catalog) -> Vec<MissionEntry> {
    let mut entries = Vec::new();

    if let Ok(read_dir) = std::fs::read_dir(dir) {
        let mut paths: Vec<std::path::PathBuf> = read_dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("ron"))
            .collect();
        paths.sort();
        for path in paths {
            match load_and_validate(&path, catalog) {
                Ok(m) => entries.push(MissionEntry {
                    id: m.id,
                    title: m.title,
                    chapter: m.chapter,
                    order: m.order,
                    path: Some(path),
                }),
                Err(e) => warn!("{}: 読み込めないため一覧から除外\n{e}", path.display()),
            }
        }
    }

    if entries.is_empty() {
        warn!(
            "{} にミッションが見つからないため埋め込み版のみで起動する",
            dir.display()
        );
        if let Ok(m) = Mission::from_ron(EMBEDDED_FALLBACK) {
            entries.push(MissionEntry {
                id: m.id,
                title: m.title,
                chapter: m.chapter,
                order: m.order,
                path: None,
            });
        }
    }

    entries.sort_by(|a, b| {
        (a.chapter, a.order, a.path.clone()).cmp(&(b.chapter, b.order, b.path.clone()))
    });
    entries
}

/// 目次の1件を読み込む（選択のたびに読み直すので、RONを編集しながら遊べる）。
pub fn load_mission(entry: &MissionEntry, catalog: &Catalog) -> Mission {
    let loaded = match &entry.path {
        Some(path) => load_and_validate(path, catalog),
        None => Mission::from_ron(EMBEDDED_FALLBACK).map_err(|e| e.to_string()),
    };
    loaded.unwrap_or_else(|e| {
        warn!("{}: 読込に失敗したため埋め込み版を使用\n{e}", entry.id);
        Mission::from_ron(EMBEDDED_FALLBACK).expect("embedded mission ron must parse")
    })
}

/// 1ファイルを読み、カタログとの整合性まで検証する（未知サービス・未知リージョン・provider 不一致）。
fn load_and_validate(path: &std::path::Path, catalog: &Catalog) -> Result<Mission, String> {
    let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mission = Mission::from_ron(&src).map_err(|e| e.to_string())?;
    mission
        .validate_against(catalog)
        .map_err(|e| e.to_string())?;
    Ok(mission)
}

/// 非常口のミッション（`assets/` が見つからない・ミッションが1本も無い場合）。
///
/// プレイ画面のシステムは `MissionRes` の存在を前提にしているので、
/// 「読めなかったから何も入れない」は選べない（入れないとパニックする）。
pub(crate) fn embedded_fallback_mission() -> Mission {
    Mission::from_ron(EMBEDDED_FALLBACK).expect("embedded mission ron must parse")
}

/// サンドボックスのシナリオを読む。ミッションと同じ検証を通す——
/// 制約が緩いだけで、未知サービスや壊れた需要カーブを許す理由は無い。
pub fn load_sandbox(catalog: &Catalog) -> Mission {
    let path = asset_fs_path("sandbox.ron");
    match load_and_validate(&path, catalog) {
        Ok(m) => m,
        Err(e) => {
            warn!(
                "{}: サンドボックスを読めないため埋め込み版で代替\n{e}",
                path.display()
            );
            Mission::from_ron(EMBEDDED_FALLBACK).expect("embedded mission ron must parse")
        }
    }
}

/// サービスカタログを読む（実行時 assets/ 優先・失敗時は埋め込み）。
pub fn load_catalog() -> Catalog {
    let catalog = match std::fs::read_to_string(asset_fs_path("catalog.ron")) {
        Ok(src) => Catalog::from_ron(&src).unwrap_or_else(|e| {
            warn!("catalog.ron の実行時読込に失敗（{e}）。埋め込み版を使用");
            Catalog::slice_default()
        }),
        Err(_) => Catalog::slice_default(),
    };
    check_provenance(&catalog);
    catalog
}

/// `source_ref` が指す出典エントリが `assets/catalog-provenance.md` に実在するかを確認する。
///
/// ゲーム層で見る理由（docs/03 §1 分離原則）: sim_core は `source_ref` の形式しか検査しない。
/// 実ファイルを読ませると、sim_core がアセットの置き場所を知る層になる。
///
/// 欠落は警告にとどめる（起動は止めない）——出典が無くても遊べるし、
/// カタログを自分で編集して遊ぶ人を弾く理由もない。
fn check_provenance(catalog: &Catalog) {
    let refs: Vec<(String, String)> = catalog
        .services
        .iter()
        .flat_map(|def| {
            def.variants.iter().flat_map(move |v| {
                v.pricing.iter().filter_map(move |p| {
                    p.source_ref
                        .as_ref()
                        .map(|s| (format!("{}/{}", def.id, v.id), s.clone()))
                })
            })
        })
        .collect();
    if refs.is_empty() {
        return;
    }
    let Ok(doc) = std::fs::read_to_string(asset_fs_path(sim_core::PROVENANCE_FILE)) else {
        warn!(
            "{} が見つからないため料金の出典を確認できない（{}件の source_ref が未検証）",
            sim_core::PROVENANCE_FILE,
            refs.len()
        );
        return;
    };
    // 見出し（`## <id>`）として在るかを見る。本文中に同じ文字列があるだけでは出典にならない
    let headings: Vec<&str> = doc
        .lines()
        .filter(|l| l.starts_with('#'))
        .map(|l| l.trim_start_matches('#').trim())
        .collect();
    let mut missing = Vec::new();
    for (owner, sref) in &refs {
        let Some(anchor) = sref.split('#').nth(1) else {
            continue; // 形式違反は sim_core::validate が弾く
        };
        if !headings.contains(&anchor) {
            missing.push(format!("{owner} -> {sref}"));
        }
    }
    if missing.is_empty() {
        info!(
            "料金の出典 {}件を {} で確認",
            refs.len(),
            sim_core::PROVENANCE_FILE
        );
    } else {
        warn!(
            "{} に出典エントリが無い明細が{}件: {}",
            sim_core::PROVENANCE_FILE,
            missing.len(),
            missing.join(", ")
        );
    }
}
