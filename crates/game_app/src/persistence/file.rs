//! ファイルの書き込み（docs/71 R1-2）。
//!
//! 原本をその場で書き換えない——同じディレクトリの一時ファイルへ書き、
//! ディスクへ落としてから名前の付け替え（`rename`）で置き換える。
//! 書き込みの途中で失敗・異常終了しても、元のファイルは元の中身のまま残る。
//!
//! | OS | 置き換え |
//! |---|---|
//! | macOS・Linux | `rename(2)`。同じファイルシステム内なら原子的 |
//! | Windows | 標準ライブラリの `rename`（`MoveFileExW` で既存を置き換える）。置き換え先を他のプロセスが開いていると失敗する——失敗を返し、原本は残る |
//!
//! 一時ファイルを同じディレクトリに作るのは、ファイルシステムをまたぐと `rename` で置き換えられないため。
//!
//! 元のファイルより緩い権限で中身を晒さない（docs/71 R1-2b）——macOS・Linux では
//! 一時ファイルを作る時点から元の権限以下にし、書く前に元の権限へそろえる。
//! 元のファイルが無ければ既定の権限（従来の `fs::write` と同じ）。
//! Windows はディレクトリの ACL を引き継ぐので、ここでは何もしない。

use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 一時ファイルの名前を、同じプロセスの中で重ねないための番号
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// `bytes` で `path` を置き換える。失敗したら `path` は元のまま残る。
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_with(path, |f| f.write_all(bytes))
}

/// `write` が書いた中身で `path` を置き換える。
///
/// 失敗したら一時ファイルを消す——書き込み・同期・置き換えのどこで失敗しても、
/// 同じディレクトリにゴミを残さない。
fn replace_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("ファイル名がありません: {}", path.display()),
        )
    })?;
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    // 元のファイルの権限（無ければ既定のまま）
    let original = std::fs::metadata(path).ok().map(|m| m.permissions());
    let (temp, mut file) = create_temp(dir, &name.to_string_lossy(), original.as_ref())?;
    let written = write(&mut file).and_then(|()| file.sync_all());
    // 閉じてから付け替える——Windows では開いたままのファイルを rename できない
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// `dir` に新しい一時ファイルを作る。既存のファイルは開かない（`create_new`）。
/// `original` が在れば、作った時点からそれより緩い権限にしない。
fn create_temp(
    dir: &Path,
    name: &str,
    original: Option<&Permissions>,
) -> io::Result<(PathBuf, File)> {
    for _ in 0..16 {
        let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!(".{name}.tmp-{}-{n}", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        no_looser_than(&mut options, original);
        match options.open(&temp) {
            Ok(file) => {
                if let Err(e) = same_as(&file, original) {
                    drop(file);
                    let _ = std::fs::remove_file(&temp);
                    return Err(e);
                }
                return Ok((temp, file));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("一時ファイルの名前を決められません: {}", dir.display()),
    ))
}

/// 作るときの権限を元の権限以下にする（umask でさらに狭まることはある）
#[cfg(unix)]
fn no_looser_than(options: &mut OpenOptions, original: Option<&Permissions>) {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(p) = original {
        options.mode(p.mode() & 0o777);
    }
}

#[cfg(not(unix))]
fn no_looser_than(_options: &mut OpenOptions, _original: Option<&Permissions>) {}

/// umask で狭まった分を、元の権限へそろえる（緩める上限は元の権限）
#[cfg(unix)]
fn same_as(file: &File, original: Option<&Permissions>) -> io::Result<()> {
    match original {
        Some(p) => file.set_permissions(p.clone()),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
fn same_as(_file: &File, _original: Option<&Permissions>) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 試験ごとの空のディレクトリ
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ctw-fw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("試験用ディレクトリを作れない");
        dir
    }

    /// ディレクトリに在る名前（並べ替え済み）。一時ファイルの取り残しを見る
    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_new_file_is_written_and_nothing_else_is_left() {
        let dir = scratch_dir("new");
        let path = dir.join("save.ron");
        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(names_in(&dir), ["save.ron"], "一時ファイルが残った");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_file_is_replaced() {
        let dir = scratch_dir("replace");
        let path = dir.join("save.ron");
        std::fs::write(&path, b"OLD").unwrap();
        write_atomic(&path, b"NEW").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"NEW");
        assert_eq!(names_in(&dir), ["save.ron"], "一時ファイルが残った");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_that_fails_halfway_keeps_the_original() {
        let dir = scratch_dir("halfway");
        let path = dir.join("save.ron");
        std::fs::write(&path, b"OLD").unwrap();
        // 途中まで書いてから失敗する——容量不足や異常終了と同じ形
        let result = replace_with(&path, |f| {
            f.write_all(b"NEW-PART")?;
            Err(io::Error::other("ディスクがいっぱい"))
        });
        assert!(result.is_err(), "失敗を返していない");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"OLD",
            "書き込みの途中で失敗したら、原本まで壊れた"
        );
        assert_eq!(names_in(&dir), ["save.ron"], "一時ファイルが残った");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replace_that_fails_keeps_what_was_there() {
        let dir = scratch_dir("cannot-replace");
        // 置き換え先がディレクトリ——ファイルで置き換えることはできない
        let target = dir.join("save.ron");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("inner.txt"), b"keep").unwrap();
        assert!(write_atomic(&target, b"x").is_err(), "失敗を返していない");
        assert_eq!(std::fs::read(target.join("inner.txt")).unwrap(), b"keep");
        assert_eq!(names_in(&dir), ["save.ron"], "一時ファイルが残った");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 元のファイルより緩い権限で中身を晒さない（docs/71 R1-2b）。
    ///
    /// 書いている最中の一時ファイルも、置き換えた後のファイルも、元の権限のまま。
    #[cfg(unix)]
    #[test]
    fn the_original_permissions_hold_while_writing_and_after() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch_dir("perms");
        let path = dir.join("save.ron");
        std::fs::write(&path, b"OLD").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

        replace_with(&path, |f| {
            let mode = f.metadata()?.permissions().mode() & 0o777;
            assert_eq!(
                mode, 0o600,
                "書いている最中の一時ファイルが {mode:o} で読める"
            );
            f.write_all(b"NEW")
        })
        .unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "置き換えた後の権限が {mode:o} に緩んだ");
        assert_eq!(std::fs::read(&path).unwrap(), b"NEW");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
