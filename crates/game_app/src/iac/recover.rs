//! セーブで省いた値を取り戻す（docs/17 §6.1・§9.6）。
//!
//! `may-secret` の値はセーブに入れていないので、ロード後に元の値は手元に無い。
//! 復帰の道は「元テンプレートを読み直す」だけ（2026-08-02 利用者決定）。
//!
//! - 履歴ぜんぶを同じ順・同じ規則で辿り直す——いまの正本は A→B→C と足した結果なので、
//!   A だけ読み直しても戻らない。`ImportedFrom` を記録された `applied_as` のまま辿り、
//!   復元専用の別経路は作らない（作ると取り込みと復帰で結果が違う）。
//! - 変わっていたら黙って復元しない——取り込んだ時点の指紋（SHA-256）と合わなければ止めて、
//!   どのファイルが変わったかを伝える（docs/17 §7 と同じ規律）。
//! - 先に全部確かめてから当てる——1本ずつ進めると、途中で止まったとき半分だけ
//!   入れ替わった正本が残る。
//! - 同じファイルを二度読まない——確かめた後に読み直すと、その間に書き換わった中身を
//!   「安全」として復元する。1回だけ読み、その中身をそのまま使う。

use sim_core::catalog::Catalog;

use crate::iac::build::Layout;
use crate::iac::import::ImportReport;
use crate::iac::import_pipeline::{Existing, ImportFlowError, Imported, import_template};
use crate::persistence::sandbox::{AppliedAs, ImportedFrom, digest_of};
use crate::sim_overrides::SimOverrides;

/// 取り込み元がいまどうなっているか（純関数の判断）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    /// 取り込んだときと同じ
    Same,
    /// 中身が変わった。読み直すと違うものが入る
    Changed,
    /// ファイルが無い（消された・移された）
    Missing,
    /// 文字として読めない。指紋が合っていれば起こらないはずだが、推測で進めない
    NotText,
}

/// 指紋を突き合わせる。`actual` が `None` は「読めなかった」。
pub fn source_status(expected: &str, actual: Option<&str>) -> SourceStatus {
    match actual {
        None => SourceStatus::Missing,
        Some(now) if now == expected => SourceStatus::Same,
        Some(_) => SourceStatus::Changed,
    }
}

/// 読み直せなかった理由。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoverError {
    /// 取り込みの履歴が無い（ゲーム内で組んだ構成など）
    NoHistory,
    /// 取り込み元が変わっている／無い。どれかを伝えて止める
    SourcesUnusable { problems: Vec<UnusableSource> },
    /// 読み直しの途中で取り込みが失敗した（一度は通ったファイルなので、起こらないはず）
    Import(ImportFlowError),
}

/// 使えない取り込み元1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableSource {
    pub path: String,
    pub status: SourceStatus,
}

impl std::fmt::Display for RecoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecoverError::NoHistory => {
                write!(f, "読み直せる取り込み元がありません")
            }
            RecoverError::SourcesUnusable { problems } => {
                write!(f, "取り込み元が使えません（{}件）", problems.len())
            }
            RecoverError::Import(e) => write!(f, "読み直しに失敗しました: {e}"),
        }
    }
}

impl std::error::Error for RecoverError {}

impl UnusableSource {
    /// 人がすべきこと。
    pub fn advice(&self) -> &'static str {
        match self.status {
            // 同じ場所へ戻せば読める
            SourceStatus::Missing => "ファイルが見つかりません（移動・削除された）",
            SourceStatus::Changed => "取り込んだときから中身が変わっています",
            SourceStatus::NotText => "文字として読めません",
            SourceStatus::Same => "",
        }
    }
}

/// 確かめ終わった中身。ここから先はもう読まない。
///
/// 指紋を確かめた中身そのものを持つ——パスを持ち回って読み直すと、
/// 確かめた後に書き換わったものを使ってしまう。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSource {
    pub path: String,
    pub applied_as: AppliedAs,
    /// 指紋が一致した中身
    pub text: String,
}

/// ファイルを読む手段。試験から差し替えられる——
/// 「確かめた後に書き換わった」状況は、実ファイルでは狙って作れない。
type ReadSource<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// 実ファイルから読む（本番の既定）。
fn read_from_file(path: &str) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// 取り込み元を全部確かめ、中身ごと返す（先に全部見る理由はモジュールの説明）。
///
/// 読むのはここだけ。使えないものが1つでもあれば、その一覧を返す。
pub fn verify_sources(
    history: &[ImportedFrom],
    read: ReadSource,
) -> Result<Vec<VerifiedSource>, Vec<UnusableSource>> {
    let mut verified = Vec::with_capacity(history.len());
    let mut problems = Vec::new();
    for entry in history {
        let bytes = read(&entry.path);
        let status = source_status(&entry.sha256, bytes.as_deref().map(digest_of).as_deref());
        if status != SourceStatus::Same {
            problems.push(UnusableSource {
                path: entry.path.clone(),
                status,
            });
            continue;
        }
        // 指紋が合う＝一度は取り込めたファイルなので文字列のはずだが、
        // 推測しない——読めなければ使えない元として挙げる
        match String::from_utf8(bytes.expect("Same なら読めている")) {
            Ok(text) => verified.push(VerifiedSource {
                path: entry.path.clone(),
                applied_as: entry.applied_as,
                text,
            }),
            Err(_) => problems.push(UnusableSource {
                path: entry.path.clone(),
                status: SourceStatus::NotText,
            }),
        }
    }
    if problems.is_empty() {
        Ok(verified)
    } else {
        Err(problems)
    }
}

/// 取り込み元のうち使えないもの（画面に出すため）。
pub fn unusable_sources(history: &[ImportedFrom]) -> Vec<UnusableSource> {
    verify_sources(history, &read_from_file)
        .err()
        .unwrap_or_default()
}

/// 履歴を辿り直して正本を作り直す（実ファイルから）。
pub fn recover_from_sources(
    history: &[ImportedFrom],
    catalog: &Catalog,
    layout: Layout,
    default_region: Option<&str>,
    overrides: &SimOverrides,
) -> Result<Imported, RecoverError> {
    recover_with(
        history,
        catalog,
        layout,
        default_region,
        overrides,
        &read_from_file,
    )
}

/// 読み方を指定して辿り直す。読むのは `verify_sources` の1回だけ。
pub fn recover_with(
    history: &[ImportedFrom],
    catalog: &Catalog,
    layout: Layout,
    default_region: Option<&str>,
    overrides: &SimOverrides,
    read: ReadSource,
) -> Result<Imported, RecoverError> {
    if history.is_empty() {
        return Err(RecoverError::NoHistory);
    }
    let sources = verify_sources(history, read)
        .map_err(|problems| RecoverError::SourcesUnusable { problems })?;
    replay(&sources, catalog, layout, default_region, overrides)
}

/// 確かめ終わった中身を順に当てる。ファイルには触らない。
fn replay(
    sources: &[VerifiedSource],
    catalog: &Catalog,
    layout: Layout,
    default_region: Option<&str>,
    overrides: &SimOverrides,
) -> Result<Imported, RecoverError> {
    let mut current: Option<Imported> = None;
    for source in sources {
        // 記録された当て方のまま辿る。先頭は置き換えのはずだが、
        // 履歴が壊れていても、正本が無いのに足そうとしない
        let previous = current.take();
        let existing = match (&source.applied_as, &previous) {
            (AppliedAs::Merge, Some(prev)) => Existing::MergeInto {
                document: &prev.document,
                board: &prev.board,
                losses: &prev.import,
            },
            _ => Existing::Replace,
        };
        let next = import_template(
            &source.text,
            catalog,
            layout,
            default_region,
            existing,
            overrides,
        )
        .map_err(RecoverError::Import)?;
        current = Some(next);
    }
    current.ok_or(RecoverError::NoHistory)
}

/// 読み直しても取り戻せないもの（秘密の本文）が在るか。
///
/// `may-secret` は元テンプレートに在るので戻るが、`secret` は取り込みの時点で捨てている
/// ——読み直しても同じところで捨てられる。
pub fn still_lost_after_recovery(report: &ImportReport) -> bool {
    report.blocks_export()
}
