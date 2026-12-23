//! 文書の中の参照が実在すること（docs/42 段8）。
//!
//! 文書は互いを名指しで指す（`docs/28 §4.2.2`・`[docs/14 §1](14-feature-backlog.md)`）。
//! 指した先が消えても文書は何も言わないので、壊れた参照が増えないことをここで守る。
//!
//! 外部URL（http/https）は見ない——落ちた理由が文書の誤りか回線か区別できない。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

/// 凍結した記録。古いリンクが在るのが正しいので検査しない。
///
/// `docs/` の下の凍結した記録（`archive`）は当時の姿を残す場所で、検査すると番人を黙らせるために記録を書き換えることになる。
const FROZEN: &[&str] = &["archive"];

/// 検査する現行文書（`docs/` の下すべて ＋ 入口のメモ）。
///
/// 直下だけでなく入れ子も見る（入れ子のフォルダの文書も現行の入口から辿られる）。
/// 一覧を書き写さない——足した文書が黙って漏れる。外すのは [`FROZEN`] の下だけ。
fn documents() -> Vec<PathBuf> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy();
                // 凍結した記録は辿らない
                if FROZEN.iter().any(|f| rel.starts_with(f)) {
                    continue;
                }
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "md") {
                out.push(p);
            }
        }
    }
    let root = repo_root();
    let docs = root.join("docs");
    let mut out = Vec::new();
    walk(&docs, &docs, &mut out);
    // 入口のメモ（リポジトリ直下の `*.md`）。名前を並べない——公開側には無いものがある
    out.extend(root_notes(&root));
    assert!(out.len() > 10, "文書が見つからない: {}", out.len());
    // 入れ子を1本でも掴んでいること——直下だけの走査へ戻ったらここで落ちる
    assert!(
        out.iter().any(|p| p
            .strip_prefix(&docs)
            .is_ok_and(|r| r.parent().is_some_and(|d| d != Path::new("")))),
        "⚠️ **`docs/` の入れ子を1本も見ていない**——直下だけの走査に戻っている"
    );
    out
}

/// リポジトリ直下の `*.md`（入口のメモ）。
fn root_notes(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|it| {
            it.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// 見出しから GitHub と同じ規則で錨（`#…`）を作る。
///
/// 小文字にして、記号を落とし、空白を `-` にする。仮名・漢字は残す。
fn slug(heading: &str) -> String {
    let cleaned: String = heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_' || *c == ' ')
        .collect();
    cleaned.trim().replace(' ', "-")
}

/// その文書の見出しの錨すべて。
fn anchors(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix('#'))
        .map(|l| l.trim_start_matches('#').trim())
        .filter(|l| !l.is_empty())
        .map(slug)
        .collect()
}

/// その文書の節番号（`## 4.` → `4`、`#### 5.2` → `5.2`、`### 段6` → `段6`）。
fn sections(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("##") else {
            continue;
        };
        let head = rest
            .trim_start_matches('#')
            .trim()
            .trim_start_matches('§')
            .trim();
        if let Some(n) = head.strip_prefix('段') {
            let num: String = n.chars().take_while(char::is_ascii_digit).collect();
            if !num.is_empty() {
                out.insert(format!("段{num}"));
            }
            continue;
        }
        let num: String = head
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let num = num.trim_end_matches('.');
        if !num.is_empty() {
            out.insert(num.to_string());
        }
    }
    out
}

/// 番号（`28`）→ `docs/28-….md` の対応。
fn docs_by_number() -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    for p in documents() {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let num: String = name.chars().take_while(char::is_ascii_digit).collect();
        if num.len() >= 2 {
            out.insert(num.trim_start_matches('0').to_string(), p);
        }
    }
    out
}

/// 文書同士のリンクが実在すること（パスと錨の両方）。
#[test]
fn every_link_between_documents_resolves() {
    let mut broken = Vec::new();
    let mut cache: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for doc in documents() {
        let text = std::fs::read_to_string(&doc).expect("read");
        let here = doc
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for (label, target) in links(&text) {
            // 外部URLは見ない（回線で落ちる番人は信用されなくなる）
            if target.starts_with("http") || target.starts_with("mailto:") {
                continue;
            }
            let (path, anchor) = match target.split_once('#') {
                Some((p, a)) => (p, Some(a)),
                None => (target.as_str(), None),
            };
            let file = if path.is_empty() {
                doc.clone()
            } else {
                let cand = doc.parent().unwrap_or(Path::new(".")).join(path);
                if !cand.exists() {
                    broken.push(format!("{here}: [{label}]({target}) — 行き先が無い"));
                    continue;
                }
                cand
            };
            let Some(anchor) = anchor else { continue };
            if file.extension().is_none_or(|x| x != "md") {
                continue;
            }
            let known = cache
                .entry(file.clone())
                .or_insert_with(|| anchors(&std::fs::read_to_string(&file).unwrap_or_default()));
            if !known.contains(&slug(anchor)) {
                broken.push(format!("{here}: [{label}]({target}) — その見出しが無い"));
            }
        }
    }
    assert!(
        broken.is_empty(),
        "⚠️ **辿れないリンクが {} 件**（導入時は0件・docs/42 §8.1）:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
}

/// `[表示](行き先)` の組を取り出す。
fn links(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '[' {
            let Some(close) = (i + 1..bytes.len()).find(|&k| bytes[k] == ']') else {
                break;
            };
            if close + 1 < bytes.len()
                && bytes[close + 1] == '('
                && let Some(end) = (close + 2..bytes.len()).find(|&k| bytes[k] == ')')
            {
                let label: String = bytes[i + 1..close].iter().collect();
                let target: String = bytes[close + 2..end].iter().collect();
                if !target.contains(char::is_whitespace) {
                    out.push((label, target));
                }
                i = end + 1;
                continue;
            }
            i = close + 1;
            continue;
        }
        i += 1;
    }
    out
}

/// `docs/NN §X` の節が実在すること。
///
/// 間に別の文書番号や文の切れ目（`。` `）` `——`）を挟むものは数えない
/// ——`docs/32 段4 と docs/36 §8` の `§8` は docs/36 のもの。
#[test]
fn every_section_reference_resolves() {
    let by_num = docs_by_number();
    let mut known: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (num, p) in &by_num {
        known.insert(
            num.clone(),
            sections(&std::fs::read_to_string(p).unwrap_or_default()),
        );
    }
    let mut broken = Vec::new();
    let mut counted = 0usize;
    for doc in documents() {
        let text = std::fs::read_to_string(&doc).expect("read");
        let here = doc
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for (num, sec) in section_refs(&text) {
            counted += 1;
            let Some(sections) = known.get(&num) else {
                broken.push(format!("{here}: docs/{num} §{sec} — その文書が無い"));
                continue;
            };
            // `§4.2.2` は `#### 4.2` の下の項目であることが多いので、上位節で通す
            let head = sec.split('-').next().unwrap_or(&sec).to_string();
            let ok = sections.contains(&sec)
                || sections.contains(&head)
                || sections.iter().any(|h| sec.starts_with(&format!("{h}.")));
            if !ok {
                broken.push(format!("{here}: docs/{num} §{sec} — その節が無い"));
            }
        }
    }
    assert!(
        counted > 100,
        "節参照が少なすぎる（検査が空回り）: {counted}"
    );
    assert!(
        broken.is_empty(),
        "⚠️ **実在しない節を指している参照が {} 件**（導入時は {counted} 件中0件・docs/42 §8.1）:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
}

/// `docs/NN … §X` の組（別の文書や文の切れ目を挟むものは落とす）。
fn section_refs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (start, _) in text.match_indices("docs/") {
        let rest = &text[start + "docs/".len()..];
        let num: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if num.len() < 2 {
            continue;
        }
        let after = &rest[num.len()..];
        // 節記号までの間合い（長すぎる間合いは別の話）
        let Some(at) = after.char_indices().take(30).find(|(_, c)| *c == '§') else {
            continue;
        };
        let gap = &after[..at.0];
        if gap.contains("docs/")
            || gap.contains('。')
            || gap.contains('）')
            || gap.contains("——")
            || gap.contains('\n')
        {
            continue;
        }
        let tail = after[at.0 + '§'.len_utf8()..].trim_start();
        let sec: String = if let Some(d) = tail.strip_prefix('段') {
            let n: String = d.chars().take_while(char::is_ascii_digit).collect();
            if n.is_empty() {
                continue;
            }
            format!("段{n}")
        } else {
            tail.chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect::<String>()
                .trim_end_matches(['.', '-'])
                .to_string()
        };
        if sec.is_empty() {
            continue;
        }
        out.push((num.trim_start_matches('0').to_string(), sec));
    }
    out
}

/// 目次に載っていない文書を作らない。
///
/// docs/14 §1 が「完了内容は各 SoW と docs/README を参照する」と定めているので、
/// 目次から漏れた文書は完了したことが誰にも分からない（47〜58 の12本が抜けていた）。
///
/// 見るのは表の行に在るか——素の `contains` だと、表から行を消しても本文や変更履歴に
/// ファイル名が出ていれば通る。`| NN | [...](ファイル名)` で始まる行だけを数える。
/// 状態欄が正しいかは見ない（読む人の仕事）。
#[test]
fn every_doc_is_listed_in_the_index() {
    let docs = repo_root().join("docs");
    let index = std::fs::read_to_string(docs.join("README.md")).expect("docs/README.md");
    // 目次の表の行だけを集める——本文・変更履歴の言及は数えない
    let listed: std::collections::BTreeSet<String> = index
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            // `| 03 | [03-architecture.md](03-architecture.md) | … |`
            let rest = l.strip_prefix('|')?;
            let (num, rest) = rest.split_once('|')?;
            if num.trim().is_empty() || !num.trim().chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let open = rest.find('(')?;
            let close = rest[open..].find(')')? + open;
            Some(rest[open + 1..close].trim().to_string())
        })
        .collect();
    // 公開しない文書は目次に載せない——目次は公開側にも出るので、載せると切れたリンクになる
    let internal = internal_entries();
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&docs).expect("docs/") {
        let name = entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .to_string();
        if is_internal(&format!("docs/{name}"), &internal) {
            continue;
        }
        // 番号つきの文書だけ（`README.md` や下位ディレクトリは対象外）
        let numbered = name.len() > 3
            && name.as_bytes()[0].is_ascii_digit()
            && name.as_bytes()[1].is_ascii_digit()
            && name.as_bytes()[2] == b'-'
            && name.ends_with(".md");
        if numbered && !listed.contains(&name) {
            missing.push(name);
        }
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "⚠️ **目次の表に行が無い文書がある**——\
         `| NN | [ファイル名](ファイル名) | 内容 | 状態 |` の1行を足すこと（本文で触れるだけでは足りない）: {missing:?}"
    );
}

/// 完了記録（`docs/history/`）の文書も、目次の表に行が在ること（docs/23 §3.4・docs/71 R9-2）。
///
/// 直下の文書は [`every_doc_is_listed_in_the_index`] が見る。`history/` へ移した文書は
/// `| NN | [NN-….md](history/NN-….md) | … |` の行で載せる。移した文書は `docs/NN §X` の
/// 参照先として読まれ続けるので、目次から辿れなくしない。
#[test]
fn every_history_doc_is_listed_in_the_index() {
    let docs = repo_root().join("docs");
    let history = docs.join("history");
    let index = std::fs::read_to_string(docs.join("README.md")).expect("docs/README.md");
    // 読めなければ落とす——フォルダを改名・削除した日に黙って緑にしない
    let entries = std::fs::read_dir(&history).expect("docs/history/ が読めない");
    let mut missing = Vec::new();
    let mut seen = 0;
    for entry in entries {
        let name = entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .to_string();
        if !name.ends_with(".md") {
            continue;
        }
        seen += 1;
        let num = &name[..2.min(name.len())];
        let row = format!("[{name}](history/{name})");
        let listed = index.lines().any(|l| {
            l.trim_start()
                .strip_prefix('|')
                .and_then(|r| r.split_once('|'))
                .is_some_and(|(n, rest)| n.trim() == num && rest.contains(&row))
        });
        if !listed {
            missing.push(name);
        }
    }
    // 2026-12-21 に38本を移した。中身が空でも黙って緑にしない（減らす日はここも直す）
    assert!(
        seen >= 38,
        "docs/history/ の文書が {seen} 本しか無い（移した38本より少ない）"
    );
    missing.sort();
    assert!(
        missing.is_empty(),
        "`docs/history/` の文書に目次の行が無い——\
         `| NN | [NN-….md](history/NN-….md) | 内容 | 状態 |` の1行を「完了記録」の表へ足すこと: {missing:?}"
    );
}

/// コード・ツール・入口のメモが、ファイル名で書いた文書が在ること（docs/71 R9-2）。
///
/// `docs/NN §X` の形の参照は番号で引くので、文書を `docs/history/` へ移しても解ける
/// （[`every_section_reference_resolves`]）。ファイル名で書いた参照（`docs/22-….md`）は、
/// 移すと黙って切れる——文書の番人はコードを読まないので、ここで見る。
#[test]
fn every_doc_file_named_outside_docs_exists() {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') || name == ".claude" {
                    walk(&p, out);
                }
            } else if ["rs", "py", "sh", "ts", "toml", "ron", "md", "json"]
                .iter()
                .any(|ext| name.ends_with(&format!(".{ext}")))
            {
                out.push(p);
            }
        }
    }
    let root = repo_root();
    let mut files = Vec::new();
    for dir in ["crates", "tools", ".claude"] {
        walk(&root.join(dir), &mut files);
    }
    files.extend(root_notes(&root));
    let mut named = 0usize;
    let mut broken = Vec::new();
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (at, _) in text.match_indices("docs/") {
            let rest = &text[at..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || "/-_.".contains(c)))
                .unwrap_or(rest.len());
            let path = rest[..end].trim_end_matches('.');
            let tail = path
                .trim_start_matches("docs/")
                .trim_start_matches("history/");
            let numbered = tail.len() > 3
                && tail.as_bytes()[0].is_ascii_digit()
                && tail.as_bytes()[1].is_ascii_digit()
                && tail.as_bytes()[2] == b'-'
                && tail.ends_with(".md")
                && !tail.contains('/');
            if !numbered {
                continue;
            }
            named += 1;
            if !root.join(path).exists() {
                let shown = file
                    .strip_prefix(&root)
                    .unwrap_or(file)
                    .display()
                    .to_string();
                broken.push(format!("{shown}: {path}"));
            }
        }
    }
    assert!(
        named > 20,
        "ファイル名で書いた参照が少なすぎる（検査が空回り）: {named}"
    );
    broken.sort();
    broken.dedup();
    assert!(
        broken.is_empty(),
        "⚠️ **無い文書をファイル名で指している**（`docs/history/` へ移したなら書き換える）:\n  {}",
        broken.join("\n  ")
    );
}

/// 公開しないファイルの一覧（1行に1つ。`/` で終わる行はその下すべて）。
const INTERNAL_LIST: &str = "tools/public/internal.txt";

fn internal_entries() -> Vec<String> {
    let text = std::fs::read_to_string(repo_root().join(INTERNAL_LIST))
        .unwrap_or_else(|e| panic!("{INTERNAL_LIST} が読めない: {e}"));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

fn is_internal(rel: &str, entries: &[String]) -> bool {
    entries.iter().any(|e| {
        if e.ends_with('/') {
            rel.starts_with(e.as_str())
        } else {
            rel == e
        }
    })
}

/// 一覧の1行を指す書き方。
///
/// `docs/` の下は、文書どうしの相対リンク（`NN-….md`・`sub/…`）でも指される。番号つきの文書は
/// `docs/NN §X` でも指される。
fn needles(entry: &str) -> Vec<String> {
    let mut out = vec![entry.to_string()];
    if let Some(name) = entry.strip_prefix("docs/") {
        out.push(name.to_string());
        let b = name.as_bytes();
        if b.len() > 3 && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[2] == b'-' {
            out.push(format!("docs/{}", &name[..2]));
        }
    }
    out
}

/// `text` の中で `needle` が独立した語として現れる行番号（1始まり）。
///
/// 前が英数字・`_`・`-`・`.` なら別の語の一部（`foo_zz/`・`198-x.md`）。数字で終わる
/// `docs/98` は、後ろが数字なら別の番号（`docs/981`）。
fn lines_naming(text: &str, needle: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices(needle) {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || "_-.".contains(c)) {
            continue;
        }
        let after = text[at + needle.len()..].chars().next();
        if needle.ends_with(|c: char| c.is_ascii_digit())
            && after.is_some_and(|c| c.is_ascii_digit())
        {
            continue;
        }
        out.push(text[..at].matches('\n').count() + 1);
    }
    out
}

/// 公開するファイルは、公開しないファイルを名指ししない。
///
/// 公開リポジトリには内部向けのファイルが無いので、名指しすると切れた参照になる。
/// コード・文書・素材・ツールのすべてを見る（文書だけを見ると、コメントからの参照が漏れる）。
#[test]
fn public_files_do_not_name_internal_ones() {
    // 照合そのものが空回りしていないこと
    assert_eq!(lines_naming("a\nsee docs/98 §3", "docs/98"), vec![2]);
    assert!(lines_naming("docs/980 と docs/98-x", "docs/98").len() == 1);
    assert!(lines_naming("foo_zz/ x", "zz/").is_empty());
    assert_eq!(lines_naming("[x](../98-memo.md)", "98-memo.md"), vec![1]);
    assert!(
        needles("docs/sub/").contains(&"sub/".to_string()),
        "相対リンクの形が無い"
    );

    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                // ビルド成果物・版管理・取得物（追跡していない）は見ない
                let skip = name.starts_with("target")
                    || [".git", ".jj", ".sandbox", ".schemas"].contains(&name.as_str());
                if !skip {
                    walk(&p, out);
                }
            } else {
                out.push(p);
            }
        }
    }
    let root = repo_root();
    let entries = internal_entries();
    assert!(entries.len() >= 5, "一覧が短すぎる: {entries:?}");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut scanned = 0usize;
    let mut broken = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(&root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == INTERNAL_LIST || is_internal(&rel, &entries) {
            continue;
        }
        // 画像・フォントなど文字でないものは読めないので飛ばす
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        scanned += 1;
        for entry in &entries {
            for needle in needles(entry) {
                for line in lines_naming(&text, &needle) {
                    broken.push(format!("{rel}:{line}: {needle}"));
                }
            }
        }
    }
    assert!(
        scanned > 300,
        "見たファイルが少なすぎる（検査が空回り）: {scanned}"
    );
    broken.sort();
    broken.dedup();
    assert!(
        broken.is_empty(),
        "⚠️ **公開するファイルが、公開しないファイル（{INTERNAL_LIST}）を名指ししている**——\
         公開する文書へ向け直すか、参照ごと外すこと（{} 件）:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
}
