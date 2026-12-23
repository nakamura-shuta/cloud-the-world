//! ローカル検証の入口が、検査を取りこぼしていないこと（docs/42 段9）。
//!
//! `tools/test_*.py` は `cargo test` から走らず、`tools/check.sh all` が唯一の入口。
//! 足したのに呼ばれないと、緑のまま「書いたのに動いていない」が起きる。
//!
//! 成功条件は `check.sh` の中にあり、ここは網羅だけを見る。コマンド一覧を書き写さない
//! （正本が2つになる）。

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn check_sh() -> String {
    std::fs::read_to_string(repo_root().join("tools/check.sh")).expect("tools/check.sh が読める")
}

/// コード行だけ（`#` で始まる行を落とす）。
///
/// 字が在るかだけで見ると、実行する行を消してコメントに残したとき、走らないのに通る
/// （同じ穴: docs/42 §2.7・§2.11・§2.13・§3.2・§5.2）。
fn code_lines(src: &str) -> Vec<(usize, String)> {
    src.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim_start().starts_with('#'))
        .map(|(n, l)| (n, l.to_string()))
        .collect()
}

/// `if [ "$MODE" = all ]` の本体の行範囲（コード行の番号で）。
///
/// `all` の中に在ることまで見る——`min` 側へ移すと、速い入口の意味が消える。
fn all_block(src: &str) -> (usize, usize) {
    let lines = code_lines(src);
    let start = lines
        .iter()
        .find(|(_, l)| l.contains("$MODE") && l.contains("= all"))
        .map(|(n, _)| *n)
        .expect("⚠️ **`if [ \"$MODE\" = all ]` が無い**——`all` の枠が消えている");
    let mut depth = 0usize;
    for (n, l) in lines.iter().filter(|(n, _)| *n >= start) {
        let t = l.trim_start();
        if t.starts_with("if ") {
            depth += 1;
        }
        if t == "fi" || t.starts_with("fi ") {
            depth -= 1;
            if depth == 0 {
                return (start, *n);
            }
        }
    }
    panic!("⚠️ **`all` の枠が閉じていない**（`fi` が見つからない）");
}

/// `tools/` の Python テストを、完全検証が1つ残らず呼んでいる。
///
/// 名前を並べず、`tools/` を走査して実在するものと突き合わせる。
/// 呼び方は総当たり（`for t in tools/test_*.py`）でも、名指しでもよい。
#[test]
fn the_full_check_runs_every_python_test() {
    let src = check_sh();
    let (start, end) = all_block(&src);
    // 総当たりは実行する行として在ること——コメントの中の字では通さない
    let sweeps = code_lines(&src).iter().any(|(n, l)| {
        *n > start && *n < end && l.contains("for ") && l.contains("tools/test_*.py")
    });
    let named: String = code_lines(&src)
        .iter()
        .filter(|(n, _)| *n > start && *n < end)
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut missed = Vec::new();
    let mut found = 0usize;
    let mut paths: Vec<PathBuf> = std::fs::read_dir(repo_root().join("tools"))
        .expect("tools/")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    paths.sort();
    for p in paths {
        let name = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !(name.starts_with("test_") && name.ends_with(".py")) {
            continue;
        }
        found += 1;
        // 名指しの場合も `all` の枠の中だけを見る
        if !sweeps && !named.contains(&name) {
            missed.push(name);
        }
    }
    assert!(
        found >= 3,
        "⚠️ **`tools/` の Python テストが {found} 件しか見つからない**"
    );
    assert!(
        missed.is_empty(),
        "⚠️ **完全検証から漏れている**（`cargo test` からは走らないので、\
         これが唯一の入口）: {missed:?}"
    );
}

/// 入口がスコープを混ぜていない（docs/11 §2.3）。
///
/// `-p <crate>` と `--workspace` を行き来すると、切替のたびに全部組み直す（1回271秒）。
#[test]
fn the_entry_never_mixes_cargo_scopes() {
    let offenders: Vec<String> = check_sh()
        .lines()
        .enumerate()
        // コメント行は見ない（説明として `-p game_app` と書くのは正しい）
        .filter(|(_, l)| !l.trim_start().starts_with('#'))
        .filter(|(_, l)| l.contains("cargo ") && l.contains(" -p "))
        .map(|(n, l)| format!("{}: {}", n + 1, l.trim()))
        .collect();
    assert!(
        offenders.is_empty(),
        "⚠️ **入口が `-p <crate>` を使っている**——`--workspace` と混ぜると\
         切替のたびに全部組み直す（docs/11 §2.3）: {offenders:?}"
    );
}

/// 書き換える道具を検証の入口に混ぜない。
///
/// `mutate.py` は作業ツリーのソースを書き換える（docs/42 §8.2）。検証のつもりで走らせて、
/// 直っていないコードが残る形を作らない。
#[test]
fn the_entry_does_not_run_anything_that_rewrites_the_tree() {
    let offenders: Vec<String> = check_sh()
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim_start().starts_with('#'))
        .filter(|(_, l)| l.contains("mutate.py") || l.contains("fetch_schemas.sh"))
        .map(|(n, l)| format!("{}: {}", n + 1, l.trim()))
        .collect();
    assert!(
        offenders.is_empty(),
        "⚠️ **検証の入口が、ソースを書き換える／外部を叩く道具を呼んでいる**: {offenders:?}"
    );
}
