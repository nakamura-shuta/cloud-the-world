//! セーブデータ（docs/02 §7・03 §5）。
//!
//! 保存対象は進行（クリア済みミッションと★）と設定の2つ。
//! 置き場はOSの標準ディレクトリ（Windowsなら `%APPDATA%`）を `directories` で解決する。
//!
//! 設計上の要点:
//! - 形式は RON + バージョン番号（スキーマが変わってもマイグレーションできるように）
//! - 読めないセーブでゲームを止めない。壊れていれば警告して初期状態で続行し、
//!   既存ファイルは `.bak` に退避する（黙って上書きして消さない）
//! - 「まだ無い」と「読めない」を混ぜない（docs/71 R1-1）。読めなかったセーブは
//!   そのセッション中は自動保存しない——退避もできないまま書くと原本を失う
//! - ★は下がらない（同じミッションを雑にクリアしても、以前の記録は保持する）

use std::collections::BTreeMap;
use std::path::PathBuf;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::screens::settings::{Language, Settings};

/// セーブ形式のバージョン。互換性を壊す変更をしたら上げる。
const SAVE_VERSION: u32 = 1;

const QUALIFIER: &str = "dev";
// 改称で置き場ごと変えた（2026-09-03・利用者判断）。旧 `cloud-the-universe/` のセーブは
// 消えないが読みに行かない（移行は入れない）。表示名（`crate::TITLE`）とは別に持つ
// ——パスは見た目の都合で動かさない。
const ORGANIZATION: &str = "cloud-the-world";
const APPLICATION: &str = "cloud-the-world";

/// ディスク上の表現。ゲーム内リソースとは分けてある——
/// 保存形式は互換性を守る対象で、内部表現の都合で変えないため。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SaveData {
    pub version: u32,
    /// ミッションid → 獲得した最高★（1〜3）
    #[serde(default)]
    pub stars: BTreeMap<String, u8>,
    #[serde(default)]
    pub settings: SavedSettings,
}

impl Default for SaveData {
    fn default() -> Self {
        Self {
            version: SAVE_VERSION,
            stars: BTreeMap::new(),
            settings: SavedSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedSettings {
    pub bgm_volume: f32,
    pub se_volume: f32,
    pub fullscreen: bool,
    pub fast_by_default: bool,
    /// "ja" | "en"（enumを直接持たず文字列にする＝将来の言語追加でセーブが壊れない）
    pub language: String,
}

impl Default for SavedSettings {
    fn default() -> Self {
        Self::from(&Settings::default())
    }
}

impl From<&Settings> for SavedSettings {
    fn from(s: &Settings) -> Self {
        Self {
            bgm_volume: s.bgm_volume,
            se_volume: s.se_volume,
            fullscreen: s.fullscreen,
            fast_by_default: s.fast_by_default,
            language: match s.language {
                Language::Japanese => "ja".into(),
                Language::English => "en".into(),
            },
        }
    }
}

/// 音量を安全な値へ直す。
/// NaN/±∞ は clamp では直らない（`NaN.clamp(0,1)` は NaN のまま）ため、
/// 有限性を先に確かめ、非有限なら既定値へ戻す——「壊れたセーブでも続行する」契約に必要。
fn sanitize_volume(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// ★を 1..=3 に正す。0や範囲外は「記録なし」として扱う。
/// 手編集で 255 のような値が入ると、表示側の `3 - n` が整数アンダーフローで破綻するため、
/// 読み込み時と記録時の両方でここを通す。
fn sanitize_stars(stars: u8) -> Option<u8> {
    (1..=3).contains(&stars).then_some(stars)
}

impl SavedSettings {
    fn to_settings(&self) -> Settings {
        let defaults = Settings::default();
        Settings {
            // 値域から外れたセーブ（手書き改変・旧版）でもUIが壊れないよう直す
            bgm_volume: sanitize_volume(self.bgm_volume, defaults.bgm_volume),
            se_volume: sanitize_volume(self.se_volume, defaults.se_volume),
            fullscreen: self.fullscreen,
            fast_by_default: self.fast_by_default,
            language: match self.language.as_str() {
                "en" => Language::English,
                _ => Language::Japanese,
            },
        }
    }
}

/// 進行状況（メモリ上の正）。★は下がらない。
#[derive(Resource, Default)]
pub struct Progress {
    pub stars: BTreeMap<String, u8>,
}

impl Progress {
    /// クリア記録を反映する。以前より低い★では上書きしない。
    /// 変化があったときだけ true を返す（無駄な保存を避けるため）。
    fn record(&mut self, mission_id: &str, stars: u8) -> bool {
        let Some(stars) = sanitize_stars(stars) else {
            return false;
        };
        if !self.would_improve(mission_id, stars) {
            return false;
        }
        self.stars.insert(mission_id.to_string(), stars);
        true
    }

    /// この★で記録が更新されるか（可変アクセスの前に判定するための問い合わせ）。
    /// Bevyの `ResMut` は可変参照を取った時点で「変更あり」と見なすため、
    /// 判定を可変アクセスの外に出さないと毎フレーム保存が走ってしまう。
    fn would_improve(&self, mission_id: &str, stars: u8) -> bool {
        match sanitize_stars(stars) {
            None => false,
            Some(stars) => self.stars.get(mission_id).is_none_or(|&best| best < stars),
        }
    }

    pub(crate) fn stars_of(&self, mission_id: &str) -> Option<u8> {
        self.stars.get(mission_id).copied()
    }
}

/// セーブファイルのパス（`%APPDATA%/cloud-the-world/save.ron` 相当）。
/// ディレクトリを解決できない環境では None（＝セーブせずに遊べる）。
fn save_path() -> Option<PathBuf> {
    save_dir().map(|dir| dir.join("save.ron"))
}

/// セーブの置き場。サンドボックスの作業状態も同じ場所へ別ファイルで置く
/// （docs/17 §9.6——壊れても★を失わないよう、ファイルは分ける）。
pub(crate) fn save_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
        .map(|dirs| dirs.data_dir().to_path_buf())
}

/// 進行セーブの置き場（docs/71 R1-1）。
///
/// 場所をリソースにしてあるのは、読み込みから自動保存までを
/// 本物のセーブ場所に触らずに試すため（テストが遊んでいる人のセーブを壊さない）。
#[derive(Resource, Debug, Clone)]
pub struct SaveFile {
    /// `None` は置き場を解決できない環境（＝セーブせずに遊べる）
    path: Option<PathBuf>,
    /// 自動保存してよいか。起動時の読み込みが決める——
    /// 原本を読めず、退避もできなかったら `false`（書くと原本を上書きする）
    writable: bool,
}

impl SaveFile {
    /// 読み込む前の状態。読むまでは書かない
    pub(crate) fn at(path: Option<PathBuf>) -> Self {
        Self {
            path,
            writable: false,
        }
    }
}

/// セーブを読み、このセッションで書いてよいかと一緒に返す。
///
/// | 読んだ結果 | 中身 | 書いてよいか |
/// |---|---|---|
/// | 無い（`NotFound`） | 初期状態 | 書く（初回起動） |
/// | 読めない（権限・他のプロセスが開いている等） | 初期状態 | **書かない** |
/// | 壊れている（UTF-8・RON）・版が新しい | 初期状態 | **退避できたときだけ**書く |
fn read_save_file(path: &PathBuf) -> (SaveData, bool) {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (SaveData::default(), true); // 初回起動
        }
        Err(e) => {
            warn!("セーブを読めないため、このセッションでは進行を保存しない（{e}）");
            return (SaveData::default(), false);
        }
    };
    let parsed = std::str::from_utf8(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|src| ron::from_str::<SaveData>(src).map_err(|e| e.to_string()));
    match parsed {
        Ok(d) if d.version <= SAVE_VERSION => (d, true),
        Ok(d) => {
            // 新しい版のセーブは読まない（未知フィールドを失って書き戻す事故を防ぐ）
            warn!(
                "セーブが新しい形式（v{} > v{SAVE_VERSION}）のため読み込まない",
                d.version
            );
            (SaveData::default(), backup(path).is_ok())
        }
        Err(e) => {
            warn!("セーブを読めないため初期状態で続行（{e}）");
            (SaveData::default(), backup(path).is_ok())
        }
    }
}

/// 起動時の読み込み。壊れていてもゲームは止めない（初期状態で続行し、原本は退避）。
pub fn load(mut commands: Commands, mut settings: ResMut<Settings>, mut file: ResMut<SaveFile>) {
    let Some(path) = file.path.clone() else {
        warn!("セーブ場所を解決できないため、進行は保存されない");
        commands.insert_resource(Progress::default());
        return;
    };
    let (data, writable) = read_save_file(&path);
    file.writable = writable;
    *settings = data.settings.to_settings();
    // 範囲外の★（手編集・破損）はここで落とす。表示側で毎回身構えずに済むよう、
    // 不正値はリソースへ入れない
    let stars = data
        .stars
        .into_iter()
        .filter_map(|(id, n)| sanitize_stars(n).map(|n| (id, n)))
        .collect();
    commands.insert_resource(Progress { stars });
}

/// 壊れた/読めないセーブを消さずに `.bak` へ退避する。
///
/// サンドボックスの作業状態も同じ扱い（`persistence::sandbox`）——読めないからといって
/// 黙って上書きして消さない。
///
/// 退避できたかを返す——できなかったら、呼び側は同じ場所へ書いてはいけない。
pub(crate) fn backup(path: &std::path::Path) -> std::io::Result<PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    backup_at(path, secs)
}

/// [`backup`] の本体。退避した先を返す（docs/71 R1-3）。
///
/// 退避先は `<元の名前>.<UNIX秒>.bak`。同じ名前が在れば `-2`・`-3`… を付ける——
/// 同じ秒に2回退避しても、前の退避を上書きしない。
pub(crate) fn backup_at(path: &std::path::Path, secs: u64) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("ファイル名がありません: {}", path.display()),
            )
        })?
        .to_string_lossy()
        .into_owned();
    let free = |candidate: &PathBuf| {
        matches!(std::fs::symlink_metadata(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    };
    let bak = (1..=1000u32)
        .map(|n| match n {
            1 => path.with_file_name(format!("{name}.{secs}.bak")),
            n => path.with_file_name(format!("{name}.{secs}-{n}.bak")),
        })
        .find(free)
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("退避先の名前を決められません: {}", path.display()),
            )
        })?;
    match std::fs::rename(path, &bak) {
        Ok(()) => {
            warn!("元のセーブを {} へ退避した", bak.display());
            Ok(bak)
        }
        Err(e) => {
            warn!("セーブの退避に失敗（{e}）");
            Err(e)
        }
    }
}

/// 進行・設定が変わったときだけ保存する（毎フレーム書かない）。
fn save_when_changed(progress: Res<Progress>, settings: Res<Settings>, file: Res<SaveFile>) {
    if !progress.is_changed() && !settings.is_changed() {
        return;
    }
    // 読めなかったセーブには書かない（docs/71 R1-1）
    if !file.writable {
        return;
    }
    let Some(path) = file.path.clone() else {
        return;
    };
    let data = SaveData {
        version: SAVE_VERSION,
        stars: progress.stars.clone(),
        settings: SavedSettings::from(&*settings),
    };
    if let Some(dir) = path.parent()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        warn!("セーブ先を作れない（{e}）");
        return;
    }
    match ron::ser::to_string_pretty(&data, ron::ser::PrettyConfig::default()) {
        Ok(text) => {
            if let Err(e) = crate::persistence::file::write_atomic(&path, text.as_bytes()) {
                warn!("セーブに失敗（{e}）");
            }
        }
        Err(e) => warn!("セーブの直列化に失敗（{e}）"),
    }
}

/// ミッションをクリアしたら★を記録する。
/// 判定は sim_core が出した `Evaluation` をそのまま使う（ゲーム側で再計算しない＝分離原則）。
fn record_clear_result(
    sim: Option<Res<crate::play::simulation::run::SimRes>>,
    mission: Option<Res<crate::content::MissionRes>>,
    mut progress: ResMut<Progress>,
    source: Res<crate::content::PlaySource>,
) {
    let (Some(sim), Some(mission)) = (sim, mission) else {
        return;
    };
    // サンドボックスでは★を記録しない（自由建設に進行上の意味を持たせない）。
    // 制約が無いので★3が無条件で取れてしまい、記録すると進行が壊れる
    if source.is_sandbox() {
        return;
    }
    let Some(outcome) = &sim.outcome else { return };
    if !outcome.cleared {
        return;
    }
    // 可変アクセスの前に「更新が要るか」を判定する——結果画面は表示され続けるので、
    // 素通しで record() を呼ぶと ResMut が毎フレーム「変更あり」になり、保存が毎フレーム走る。
    if !progress
        .bypass_change_detection()
        .would_improve(&mission.0.id, outcome.stars)
    {
        return;
    }
    progress.record(&mission.0.id, outcome.stars);
}

pub struct SavePlugin;

impl Plugin for SavePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Progress>()
            .insert_resource(SaveFile::at(save_path()))
            // 設定を上書きするので、設定リソース初期化のあと・画面表示の前に読む
            .add_systems(Startup, load)
            .add_systems(Update, (record_clear_result, save_when_changed).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_never_go_down() {
        let mut p = Progress::default();
        assert!(p.record("m01", 2), "初回は記録される");
        assert!(!p.record("m01", 1), "低い★では上書きしない");
        assert_eq!(p.stars_of("m01"), Some(2));
        assert!(p.record("m01", 3), "高い★なら更新する");
        assert_eq!(p.stars_of("m01"), Some(3));
        assert!(!p.record("m01", 0), "未クリア(0)は記録しない");
    }

    #[test]
    fn settings_round_trip_through_save_format() {
        let original = Settings {
            bgm_volume: 0.3,
            se_volume: 0.4,
            fullscreen: true,
            fast_by_default: true,
            language: Language::English,
        };
        let restored = SavedSettings::from(&original).to_settings();
        assert_eq!(restored, original);
    }

    #[test]
    fn out_of_range_saved_values_are_clamped() {
        let broken = SavedSettings {
            bgm_volume: 9.0,
            se_volume: -1.0,
            fullscreen: false,
            fast_by_default: false,
            language: "klingon".into(),
        };
        let s = broken.to_settings();
        assert_eq!(s.bgm_volume, 1.0, "上限へ丸める");
        assert_eq!(s.se_volume, 0.0, "下限へ丸める");
        assert_eq!(s.language, Language::Japanese, "未知の言語は既定へ");
    }

    #[test]
    fn non_finite_volumes_fall_back_to_defaults() {
        // NaN.clamp(0,1) は NaN のまま——clampだけでは直らないことの回帰テスト
        let defaults = Settings::default();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let s = SavedSettings {
                bgm_volume: bad,
                se_volume: bad,
                fullscreen: false,
                fast_by_default: false,
                language: "ja".into(),
            }
            .to_settings();
            assert_eq!(s.bgm_volume, defaults.bgm_volume, "{bad} は既定値へ戻る");
            assert_eq!(s.se_volume, defaults.se_volume, "{bad} は既定値へ戻る");
            assert!(s.bgm_volume.is_finite() && s.se_volume.is_finite());
        }
    }

    #[test]
    fn out_of_range_stars_are_rejected() {
        // 手編集で 255 が入ると、表示側の `3 - n` が整数アンダーフローで破綻する
        let mut p = Progress::default();
        assert!(!p.record("m01", 255), "範囲外の★は記録しない");
        assert!(!p.record("m01", 4), "4以上は記録しない");
        assert!(!p.record("m01", 0), "0（未クリア）は記録しない");
        assert_eq!(p.stars_of("m01"), None);
        assert!(p.record("m01", 3));
        // 保持している★は必ず 1..=3
        assert!(p.stars.values().all(|n| (1..=3).contains(n)));
    }

    #[test]
    fn loading_drops_out_of_range_stars() {
        let data: SaveData =
            ron::from_str(r#"(version: 1, stars: {"m01": 255, "m02": 2, "m03": 0})"#)
                .expect("読めること");
        let kept: BTreeMap<String, u8> = data
            .stars
            .into_iter()
            .filter_map(|(id, n)| sanitize_stars(n).map(|n| (id, n)))
            .collect();
        assert_eq!(kept.get("m02"), Some(&2), "正常値は残る");
        assert!(!kept.contains_key("m01"), "255は捨てる");
        assert!(!kept.contains_key("m03"), "0は捨てる");
    }

    #[test]
    fn would_improve_matches_record() {
        // 保存の発火判定（would_improve）と実際の更新（record）がずれないこと
        let mut p = Progress::default();
        for (id, stars) in [("m01", 2u8), ("m01", 1), ("m01", 3), ("m01", 255)] {
            let predicted = p.would_improve(id, stars);
            let actual = p.record(id, stars);
            assert_eq!(predicted, actual, "{id} に★{stars} を記録するときの判定");
        }
    }

    #[test]
    fn save_data_parses_with_missing_optional_fields() {
        // 旧版セーブ（starsやsettingsが無い）でも読めること
        let data: SaveData = ron::from_str("(version: 1)").expect("最小セーブが読めること");
        assert!(data.stars.is_empty());
        assert_eq!(data.settings.language, "ja");
    }

    // --- 読み込みから自動保存まで（docs/71 R1-1） ---------------------------------

    /// 起動を1回だけ再現する——本番の `SavePlugin` と同じ2つの system を、同じ順で回す
    /// （Startup の `load` → Update の `save_when_changed`）。
    fn launch_once(path: &std::path::Path) {
        let mut world = World::new();
        world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::panic,
        ));
        world.insert_resource(Settings::default());
        world.init_resource::<Progress>();
        world.insert_resource(SaveFile::at(Some(path.to_path_buf())));
        let mut startup = Schedule::default();
        startup.add_systems(load);
        startup.run(&mut world);
        let mut update = Schedule::default();
        update.add_systems(save_when_changed);
        update.run(&mut world);
    }

    /// 試験ごとの空のディレクトリ。本物のセーブ場所には触らない
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ctw-save-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("試験用ディレクトリを作れない");
        dir
    }

    #[test]
    fn a_missing_save_is_created_on_first_launch() {
        let dir = scratch_dir("missing");
        let path = dir.join("save.ron");
        launch_once(&path);
        let text = std::fs::read_to_string(&path).expect("初回起動なのに保存されていない");
        assert!(
            ron::from_str::<SaveData>(&text).is_ok(),
            "書いたセーブを読み戻せない: {text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_save_is_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch_dir("unreadable");
        let path = dir.join("save.ron");
        let original: &[u8] = b"(version: 1, stars: {\"m01\": 3})";
        std::fs::write(&path, original).unwrap();
        // 書けるが読めない——Windows で他のプロセスが開いているときと同じ形
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).unwrap();
        assert!(
            std::fs::read(&path).is_err(),
            "前提を作れない（書き込み専用なのに読めた——root で走らせている？）"
        );
        launch_once(&path);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            original,
            "読めなかったセーブを自動保存が上書きした——★を失う"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_is_not_utf8_is_backed_up_before_saving() {
        let dir = scratch_dir("not-utf8");
        let path = dir.join("save.ron");
        let original: &[u8] = &[0xff, 0xfe, b'(', 0x80, b')'];
        std::fs::write(&path, original).unwrap();
        launch_once(&path);
        let files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        let kept = files
            .iter()
            .filter(|p| **p != path)
            .any(|p| std::fs::read(p).is_ok_and(|b| b == original));
        assert!(
            kept,
            "壊れたセーブが退避されないまま消えた（在るファイル: {files:?}）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 原本をその場で書き換えない（docs/71 R1-2）。
    ///
    /// 原本へのハードリンクで見分ける——その場で書き換えるとリンク側も新しい中身になり、
    /// 新しいファイルで置き換えればリンク側には原本が残る。
    /// その場で書き換えると、途中で止まったとき原本ごと壊れる。
    #[test]
    fn the_save_is_replaced_instead_of_rewritten_in_place() {
        let dir = scratch_dir("replace");
        let path = dir.join("save.ron");
        let original: &[u8] = b"(version: 1, stars: {\"m01\": 3})";
        std::fs::write(&path, original).unwrap();
        let link = dir.join("save.link");
        std::fs::hard_link(&path, &link).unwrap();
        launch_once(&path);
        let saved: SaveData = ron::from_str(&std::fs::read_to_string(&path).unwrap())
            .expect("書いたセーブが読めない");
        assert_eq!(
            saved.stars.get("m01"),
            Some(&3),
            "読んだ★を書き戻していない"
        );
        assert_eq!(
            std::fs::read(&link).unwrap(),
            original,
            "セーブをその場で書き換えた——途中で止まると原本ごと壊れる"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- 退避（docs/71 R1-3） ------------------------------------------------------

    /// 退避先以外の、元の場所に無いファイル（並べ替え済み）
    fn backups_in(dir: &std::path::Path, original: &std::path::Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p != original)
            .collect();
        found.sort();
        found
    }

    #[test]
    fn backing_up_twice_in_the_same_second_keeps_both() {
        let dir = scratch_dir("bak-twice");
        let path = dir.join("save.ron");
        std::fs::write(&path, b"FIRST").unwrap();
        let first = backup_at(&path, 100).expect("1回目を退避できない");
        std::fs::write(&path, b"SECOND").unwrap();
        let second = backup_at(&path, 100).expect("2回目を退避できない");
        assert_ne!(first, second, "同じ名前へ退避した——前の退避を上書きする");
        assert_eq!(
            std::fs::read(&first).unwrap(),
            b"FIRST",
            "1回目の退避が消えた"
        );
        assert_eq!(std::fs::read(&second).unwrap(), b"SECOND");
        assert!(!path.exists(), "原本が元の場所に残っている");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launching_twice_with_broken_saves_keeps_both_backups() {
        let dir = scratch_dir("bak-launch");
        let path = dir.join("save.ron");
        let broken: [&[u8]; 2] = [b"(broken one", b"(broken two"];
        for bytes in broken {
            // 起動のたびに、壊れたセーブが置いてある
            std::fs::write(&path, bytes).unwrap();
            launch_once(&path);
        }
        let kept: Vec<Vec<u8>> = backups_in(&dir, &path)
            .iter()
            .map(|p| std::fs::read(p).unwrap())
            .collect();
        for bytes in broken {
            assert!(
                kept.iter().any(|k| k == bytes),
                "退避が上書きされて消えた: {:?}（在る退避: {}件）",
                String::from_utf8_lossy(bytes),
                kept.len()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
