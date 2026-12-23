//! 結合テストの束ね方が壊れていないこと（docs/42 段1）。
//!
//! `autotests = false` にしたので、新しい `tests/*.rs` は放っておくと1件も走らない。
//! コンパイルも通り失敗もしないまま「書いたのに動いていない」が起きるので、番人で捕まえる。
//!
//! `Cargo.toml` が実際に実行するファイルを見る——`name` だけを読んで `tests/<name>.rs` を開くと、
//! `path` を別のファイルへ差し替えても番人が素通りし、束ねたテストが黙って落ちる。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// `autotests = false` で畳んであるクレート。`game_app` だけを見ると、ほかの2クレートで
/// 「テストを足したのに1件も走らない」が黙って起きる（docs/23 §4.2.3）。
const BUNDLED: [&str; 3] = ["game_app", "iac_core", "sim_core"];

fn repo_root() -> PathBuf {
    manifest_dir()
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn crate_dir(krate: &str) -> PathBuf {
    repo_root().join("crates").join(krate)
}

fn tests_dir(krate: &str) -> PathBuf {
    crate_dir(krate).join("tests")
}

/// 宣言された1つの結合テスト。
struct Root {
    name: String,
    /// `Cargo.toml` に書かれたまま（`tests/play_ui.rs` 等）
    path: String,
}

/// `Cargo.toml` の `[[test]]` を `name` と `path` の組で読む
/// （`path` を無視すると、Cargo が実行するファイルと番人が読むファイルがずれる）。
fn declared_roots(krate: &str) -> Vec<Root> {
    let manifest = std::fs::read_to_string(crate_dir(krate).join("Cargo.toml"))
        .unwrap_or_else(|e| panic!("{krate}/Cargo.toml が読める: {e}"));
    let mut out: Vec<Root> = Vec::new();
    let mut in_test = false;
    let (mut name, mut path) = (None, None);
    let flush = |name: &mut Option<String>, path: &mut Option<String>, out: &mut Vec<Root>| {
        if let Some(n) = name.take() {
            out.push(Root {
                name: n,
                path: path.take().unwrap_or_default(),
            });
        } else {
            *path = None;
        }
    };
    for line in manifest.lines() {
        let line = line.trim();
        if line == "[[test]]" {
            flush(&mut name, &mut path, &mut out);
            in_test = true;
            continue;
        }
        if line.starts_with('[') {
            flush(&mut name, &mut path, &mut out);
            in_test = false;
            continue;
        }
        if !in_test {
            continue;
        }
        if let Some(rest) = line.strip_prefix("name = ") {
            name = Some(rest.trim_matches('"').to_string());
        } else if let Some(rest) = line.strip_prefix("path = ") {
            path = Some(rest.trim_matches('"').to_string());
        }
    }
    flush(&mut name, &mut path, &mut out);
    out
}

/// `Cargo.toml` の `path` が指すファイルを読む（`name` から組み立てない）。
fn root_source(krate: &str, root: &Root) -> String {
    let file = crate_dir(krate).join(&root.path);
    std::fs::read_to_string(&file).unwrap_or_else(|e| {
        panic!(
            "{krate} の [[test]] name = \"{}\" の path = \"{}\" が読めない（{}）: {e}",
            root.name,
            root.path,
            file.display()
        )
    })
}

/// そのルートが `#[path]` で取り込んでいる、`tests/` からの相対パス（拡張子なし）。
fn included_by(krate: &str, root: &Root) -> Vec<String> {
    // 子モジュールも辿る——ルート直下の `#[path]` だけでは、`architecture/mod.rs` が
    // `mod helpers;` で持つ子が「どこからも取り込まれていない」に見える。
    // 基準ディレクトリを持ち回る——`architecture/project.rs` の `mod nested;` は
    // `architecture/project/nested.rs`。入れ子の `#[path]` も、そのファイルからの相対で解決する。
    included_by_in(&tests_dir(krate), &root_source(krate, root))
}

/// [`included_by`] の中身。`tests/` の場所を差し替えられるので、一時ディレクトリに作った
/// 小さな木で配線そのものを試せる。
fn included_by_in(base: &Path, root_src: &str) -> Vec<String> {
    let mut mods = Vec::new();
    // (このファイルの相対パス, 子モジュールを探す基準ディレクトリ)
    let mut queue: Vec<(String, String)> = Vec::new();
    for line in root_src.lines() {
        if let Some(name) = path_attr(line) {
            mods.push(name.clone());
            queue.push((name.clone(), child_dir(&name)));
        }
    }
    while let Some((m, dir)) = queue.pop() {
        let Ok(src) = std::fs::read_to_string(base.join(format!("{m}.rs"))) else {
            continue;
        };
        for line in src.lines() {
            let line = line.trim();
            // `#[path]` は「そのファイルの隣」からの相対
            let child = path_attr(line)
                .map(|rel| join_rel(&dir, &rel))
                // 素の `mod x;` は、そのファイル用のディレクトリの中
                .or_else(|| {
                    line.strip_prefix("mod ")
                        .and_then(|r| r.strip_suffix(';'))
                        .filter(|n| !n.contains(' '))
                        .map(|n| join_rel(&dir, n))
                });
            if let Some(c) = child
                && !mods.contains(&c)
            {
                mods.push(c.clone());
                queue.push((c.clone(), child_dir(&c)));
            }
        }
    }
    mods
}

/// そのファイルが子モジュールを置く場所。
///
/// `a/mod.rs` の子は `a/` の中（`mod.rs` はディレクトリを代表する）。`a/b.rs` の子は `a/b/` の中。
fn child_dir(module: &str) -> String {
    match module.rsplit_once('/') {
        Some((dir, "mod")) => dir.to_string(),
        _ => module.to_string(),
    }
}

/// 基準ディレクトリからの相対を、`tests/` からの相対へ畳む。
fn join_rel(dir: &str, rel: &str) -> String {
    if dir.is_empty() {
        rel.to_string()
    } else {
        format!("{dir}/{rel}")
    }
}

/// `#[path = "…​.rs"]` から拡張子なしの相対パスを取り出す。
fn path_attr(line: &str) -> Option<String> {
    let line = line.trim();
    line.strip_prefix("#[path = \"")?
        .strip_suffix(".rs\"]")
        .map(str::to_string)
}

/// `tests/` 配下すべての `.rs`（`tests/` からの相対パス・拡張子なし）。
///
/// 直下だけを見ない——`tests/foo/bar.rs` を足してルートへ入れ忘れても黙って走らない。
fn test_files(krate: &str) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && let Ok(rel) = p.strip_prefix(base)
            {
                out.push(rel.with_extension("").to_string_lossy().into_owned());
            }
        }
    }
    let mut out = Vec::new();
    walk(&tests_dir(krate), &tests_dir(krate), &mut out);
    out.sort();
    out
}

/// 自動検出が切れていること。
///
/// `autotests = false` を消すと各ファイルの target が復活する——性能改善の中核がこの1行なのに、
/// ほかの番人は全部通ってしまう。
#[test]
fn the_integration_tests_are_not_auto_discovered() {
    for krate in BUNDLED {
        let manifest = std::fs::read_to_string(crate_dir(krate).join("Cargo.toml"))
            .unwrap_or_else(|e| panic!("{krate}/Cargo.toml が読める: {e}"));
        let declared = manifest
            .lines()
            .map(str::trim)
            .any(|l| l == "autotests = false");
        assert!(
            declared,
            "⚠️ **{krate} の `autotests = false` が消えている**——`tests/*.rs` が1本ずつ\n\
             target に戻り、用途別ルートと**二重に**リンクされる（docs/42 §1.1）"
        );
    }
}

/// すべてのテストファイルが、ちょうど1つのルートから取り込まれている。
///
/// 「足したのに走らない」（どのルートにも入っていない）と「二重に走る」（2つのルートから
/// 取り込まれ、同じテストが2回リンクされる）の両方を捕まえる。
#[test]
fn the_test_roots_cover_every_test_file() {
    for krate in BUNDLED {
        cover_every_test_file(krate);
    }
}

/// `#[test]` を1件も持たないファイルは「道具」——複数のルートが取り込んでよい
/// （`sim_core/tests/common/mod.rs` は3つのルートが使う。テストが二重に走るわけではない）。
fn is_helper(krate: &str, rel: &str) -> bool {
    std::fs::read_to_string(tests_dir(krate).join(format!("{rel}.rs")))
        .map(|s| !s.contains("#[test]"))
        .unwrap_or(false)
}

fn cover_every_test_file(krate: &str) {
    let roots = declared_roots(krate);
    // ルート自身は「取り込まれる側」ではない——`path` から相対で持つ
    let root_rel: Vec<String> = roots
        .iter()
        .map(|r| {
            Path::new(&r.path)
                .strip_prefix("tests")
                .unwrap_or(Path::new(&r.path))
                .with_extension("")
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for root in &roots {
        for m in included_by(krate, root) {
            owners.entry(m).or_default().push(root.name.clone());
        }
    }

    let mut orphans = Vec::new();
    let mut doubled = Vec::new();
    for file in test_files(krate) {
        if root_rel.contains(&file) {
            continue;
        }
        match owners.get(&file).map(|v| v.len()).unwrap_or(0) {
            0 => orphans.push(file),
            1 => {}
            // 道具は共有してよい——テストを持つファイルだけを咎める
            _ if is_helper(krate, &file) => {}
            _ => doubled.push(format!("{file}（{:?}）", owners[&file])),
        }
    }
    assert!(
        orphans.is_empty(),
        "⚠️ **{krate}: どのルートからも取り込まれていない**（＝1件も走らない）: {orphans:?}\n\
         `crates/{krate}/tests/<用途>.rs` に `#[path = \"…\"] mod …;` を足すこと"
    );
    assert!(
        doubled.is_empty(),
        "⚠️ **{krate}: 2つ以上のルートが同じテストファイルを取り込んでいる**\n\
         （同じテストが二重に走る）: {doubled:?}"
    );
}

/// 宣言したルートが `tests/` の実在ファイルを指し、束ねるだけである。
///
/// `path` を別の既存ファイルへ向けても読めてしまうので、`tests/<name>.rs` を指していることまで
/// 見る——向け先がずれると、そのルートに束ねたつもりのテストが丸ごと走らない。
#[test]
fn every_declared_root_points_at_its_own_file_and_only_binds() {
    for krate in BUNDLED {
        for root in declared_roots(krate) {
            check_root(krate, &root);
        }
    }
}

fn check_root(krate: &str, root: &Root) {
    {
        let want = format!("tests/{}.rs", root.name);
        assert_eq!(
            root.path, want,
            "⚠️ **{krate} の [[test]] name = \"{}\" の path が別のファイルを指している**\n\
             （Cargo は `{}` を実行するので、束ねたはずのテストが走らない）",
            root.name, root.path
        );
        let src = root_source(krate, root);
        // ルートは束ねるだけ——ここにテストを書くと、用途の分類が崩れる
        assert!(
            !src.contains("#[test]"),
            "⚠️ **ルート {} にテストが直接書かれている**——束ねるだけに保つこと",
            root.path
        );
        assert!(
            !included_by(krate, root).is_empty(),
            "⚠️ **ルート {} が1つも取り込んでいない**（空の target）",
            root.path
        );
    }
}

/// 用途別の入口が消えていない（docs/42 段1 の受入条件・docs/23 §4.2.3）。
///
/// 1本に全部まとめると「速い確認の入口」が無くなる——作業中は用途で絞れることが要る。
#[test]
fn the_roots_stay_split_by_purpose() {
    let expected: [(&str, &[&str]); 3] = [
        (
            "game_app",
            &[
                "iac_document",
                "play_interaction",
                "play_ui",
                "persistence",
                "structure",
            ],
        ),
        ("iac_core", &["types", "template", "rules", "graph"]),
        ("sim_core", &["shape", "flows", "behaviour", "billing"]),
    ];
    for (krate, wants) in expected {
        let names: Vec<String> = declared_roots(krate).into_iter().map(|r| r.name).collect();
        for want in wants {
            assert!(
                names.contains(&want.to_string()),
                "{krate} の入口 {want} が無い: {names:?}"
            );
        }
    }
}

/// 宣言された1つの実行ファイル。
struct Bin {
    name: String,
    path: String,
    /// `test = …` が書かれていないときは Cargo の既定（`true`）
    test: bool,
}

/// `Cargo.toml` の `[[bin]]` を `name`・`path`・`test` の組で読む。
///
/// manifest 全体に字が在るかで見てはいけない——2本目の bin を足すと、`main.rs` の側から
/// `test = false` が消えても、もう1本の設定で緑になる。見るのはそのブロック自身。
fn declared_bins(manifest: &str) -> Vec<Bin> {
    let mut out: Vec<Bin> = Vec::new();
    let mut cur: Option<(Option<String>, Option<String>, bool)> = None;
    let flush = |cur: &mut Option<(Option<String>, Option<String>, bool)>, out: &mut Vec<Bin>| {
        if let Some((name, path, test)) = cur.take() {
            out.push(Bin {
                name: name.unwrap_or_default(),
                path: path.unwrap_or_default(),
                test,
            });
        }
    };
    for line in manifest.lines() {
        let line = line.trim();
        if line == "[[bin]]" {
            flush(&mut cur, &mut out);
            // 既定は `true`——書いていないブロックは「走らせる」設定
            cur = Some((None, None, true));
            continue;
        }
        if line.starts_with('[') {
            flush(&mut cur, &mut out);
            continue;
        }
        let Some(slot) = cur.as_mut() else { continue };
        if let Some(rest) = line.strip_prefix("name = ") {
            slot.0 = Some(rest.trim_matches('"').to_string());
        } else if let Some(rest) = line.strip_prefix("path = ") {
            slot.1 = Some(rest.trim_matches('"').to_string());
        } else if let Some(rest) = line.strip_prefix("test = ") {
            slot.2 = rest.trim() == "true";
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// `main.rs` に試験を書いても走らない（`[[bin]] test = false`・docs/42 §7.1）。
///
/// 黙って起きる——書いた本人には「緑」に見える。`test = false` にしたのは、0件のために
/// 大きな実行ファイルを組んでいたから。試験を書きたくなったら `lib.rs` 側へ置く。
#[test]
fn the_binaries_never_hide_a_test() {
    let root = manifest_dir()
        .join("../..")
        .canonicalize()
        .expect("repo root");
    for krate in ["game_app", "sprite_prep"] {
        let dir = root.join("crates").join(krate);
        let manifest = std::fs::read_to_string(dir.join("Cargo.toml"))
            .unwrap_or_else(|e| panic!("{krate}/Cargo.toml: {e}"));
        let bins = declared_bins(&manifest);
        // `main.rs` を指すブロック自身を探す（他の bin の設定では代われない）
        let main_bin = bins
            .iter()
            .find(|b| b.path == "src/main.rs")
            .unwrap_or_else(|| {
                panic!(
                    "⚠️ **{krate} に `path = \"src/main.rs\"` の `[[bin]]` が無い**——\n\
                     宣言が無いと Cargo の既定（`test = true`）に戻り、\n\
                     0件のために実行ファイルを組み直す形になる（docs/42 §7.1）"
                )
            });
        assert!(
            !main_bin.test,
            "⚠️ **{krate} の `[[bin]] name = \"{}\"`（`src/main.rs`）が `test = false` でない**——\n\
             0件のために実行ファイルを組み直す形に戻る（docs/42 §7.1）",
            main_bin.name
        );
        let main = std::fs::read_to_string(dir.join("src/main.rs"))
            .unwrap_or_else(|e| panic!("{krate}/src/main.rs: {e}"));
        assert!(
            !main.contains("#[test]"),
            "⚠️ **{krate}/src/main.rs に試験が在る**が、\n\
             ⚠️ **`test = false` なので1件も走らない**（緑に見えるだけ）——`lib.rs` 側へ移すこと"
        );
    }
}

/// パスの畳み方そのものを試す。
///
/// `architecture/project.rs` の `mod nested;` は `architecture/project/nested.rs`。
/// 間違えると、走っているものを「走っていない」と言い、走っていないものを見逃す——
/// どちらも黙って起きる。
#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn a_mod_rs_puts_its_children_beside_itself() {
        // `architecture/mod.rs` の `mod helpers;` → `architecture/helpers`
        assert_eq!(child_dir("architecture/mod"), "architecture");
        assert_eq!(
            join_rel(&child_dir("architecture/mod"), "helpers"),
            "architecture/helpers"
        );
    }

    #[test]
    fn a_plain_file_puts_its_children_in_its_own_directory() {
        // 2階層目——`architecture/project.rs` の `mod nested;` は `architecture/nested` ではない
        assert_eq!(child_dir("architecture/project"), "architecture/project");
        assert_eq!(
            join_rel(&child_dir("architecture/project"), "nested"),
            "architecture/project/nested",
            "⚠️ **2階層目のディレクトリを落としている**"
        );
    }

    #[test]
    fn a_nested_path_attr_is_relative_to_its_own_file() {
        // 入れ子の `#[path]` も、そのファイルの隣からの相対
        let dir = child_dir("architecture/mod");
        assert_eq!(join_rel(&dir, "sub/thing"), "architecture/sub/thing");
    }

    #[test]
    fn a_root_level_module_has_no_directory() {
        // ルート直下（`tests/foo.rs`）の子は `foo/` の中
        assert_eq!(child_dir("foo"), "foo");
        assert_eq!(join_rel("", "foo"), "foo");
    }

    #[test]
    fn the_walk_reaches_the_second_level() {
        // 部品（`child_dir` / `join_rel`）だけ試しても、配線は試していない——
        // 一時ディレクトリに実物を作って、`included_by` が全部列挙するか見る。
        let tmp = std::env::temp_dir().join(format!("topo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("architecture/project")).expect("mkdir");
        std::fs::write(
            tmp.join("root.rs"),
            "#[path = \"architecture/mod.rs\"]\nmod architecture;\n",
        )
        .expect("root");
        std::fs::write(
            tmp.join("architecture/mod.rs"),
            "mod project;\nmod helpers;\n",
        )
        .expect("mod");
        std::fs::write(tmp.join("architecture/helpers.rs"), "").expect("helpers");
        // 2階層目——`architecture/project.rs` の `mod nested;` は `architecture/project/nested.rs`
        std::fs::write(tmp.join("architecture/project.rs"), "mod nested;\n").expect("project");
        std::fs::write(tmp.join("architecture/project/nested.rs"), "").expect("nested");

        let got = included_by_in(
            &tmp,
            "#[path = \"architecture/mod.rs\"]\nmod architecture;\n",
        );
        let _ = std::fs::remove_dir_all(&tmp);

        for want in [
            "architecture/mod",
            "architecture/helpers",
            "architecture/project",
            "architecture/project/nested",
        ] {
            assert!(
                got.contains(&want.to_string()),
                "⚠️ **{want} まで辿れていない**（実際: {got:?}）"
            );
        }
    }

    #[test]
    fn the_path_attr_takes_only_the_relative_name() {
        assert_eq!(path_attr("#[path = \"a/b.rs\"]"), Some("a/b".to_string()));
        assert_eq!(path_attr("mod x;"), None);
    }
}
