//! 番人がソースを読むための共通の道具（docs/23 §4.2.2a）。
//!
//! 置くのは意味を持たない処理だけ。判断表（サービス一覧・書き込み入口一覧・UI システム一覧）は
//! それを守るモジュールの持ち物（`AUTHORING_ENTRIES` は `project` の側、など）。ここを第二の巨大ファイルにしない。
//!
//! 集めた理由: 番人の失敗は判定ではなく「どこまでを関数本体として読むか」で繰り返した。
//!
//! | 固定の文字数で切る | 腕が伸びたら後半の検査が黙って素通り |
//! |---|---|
//! | 受け手の名前で見る | 束の名前が変わっただけで鳴る |
//! | ファイル全体から最初の一致を拾う | 同名が2つ在ると別物を見る |
//! | `split(...).nth(1)` | 「切っている」ように見えて末尾まで見ている |
//! | 引数の字面を焼き込む | `&city` が `city` になっただけで鳴る |
//!
//! 切り出す道具が間違っていたら、その上の番人は全部嘘になるので、道具にも単体試験を付けてある（末尾）。

use std::path::{Path, PathBuf};

pub(super) fn crate_src() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
}
/// `play/` 配下すべてのソースを繋げたもの（docs/42 段2）。
///
/// 「画面がこれを呼んでいる」を見る番人はファイル名で見ない——コードを別モジュールへ移しただけで落ちる。
/// ファイルを名指しするのは、そのファイルの中の順序を見るときだけ（繋げたものの中の順序には意味が無い）。
pub(super) fn play_src() -> String {
    fn walk(dir: &std::path::Path, out: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                out.push_str(&text);
                out.push('\n');
            }
        }
    }
    let mut out = String::new();
    walk(&crate_src().join("play"), &mut out);
    out
}
/// 末尾の試験モジュール `#[cfg(test)] mod …` が始まる位置（無ければ末尾）。
///
/// 最初の `#[cfg(test)]` で切らない——試験専用の関数に1つ付けただけで、その下の本番コードが
/// 丸ごと番人から消える（実際に6本が一斉に空振りした）。
pub(super) fn test_mod_at(src: &str) -> usize {
    const ATTR: &str = "#[cfg(test)]";
    let mut from = 0;
    while let Some(rel) = src[from..].find(ATTR) {
        let at = from + rel;
        let rest = src[at + ATTR.len()..].trim_start();
        // モジュールが続くときだけ切る——関数・定数に付いた印では切らない
        if rest.starts_with("mod ") || rest.starts_with("pub mod ") {
            return at;
        }
        from = at + ATTR.len();
    }
    src.len()
}

pub(super) fn sources_without_tests(rels: &[&str]) -> String {
    rels.iter()
        .map(|rel| {
            let text = std::fs::read_to_string(crate_src().join(rel)).expect(rel);
            let end = test_mod_at(&text);
            text[..end].to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
/// インスペクタ一式（組み立て役＋各節＋編集の部品）を繋げたもの（docs/42 §2.14）。
///
/// 節を切り出すたびに番人を書き換えずに済むよう、「インスペクタの中身」を見る番人はここを読む。
/// 節の中の構造を見る番人は範囲が取れないので使わず、移した先のファイルを名指しする。
pub(super) fn inspector_src() -> String {
    sources_without_tests(&[
        "play/ui/hud.rs",
        "play/ui/panels/inspector/node.rs",
        "play/ui/panels/inspector/performance.rs",
        "play/ui/panels/inspector/network.rs",
        "play/ui/panels/inspector/security.rs",
        "play/ui/panels/inspector/billing.rs",
        "play/ui/panels/inspector/iac.rs",
        "play/ui/panels/property_edit.rs",
    ])
}
/// その層のコード行だけ（`//` 行を落とし、サブディレクトリも辿る）。
///
/// 直下だけ見る番人は、階層を1つ掘られた瞬間に何も守らなくなる。層の境界を見る番人は必ずここを通す。
pub(super) fn layer_code(rel: &str) -> Vec<(String, usize, String)> {
    fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<(String, usize, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                let name = p
                    .strip_prefix(base)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .into_owned();
                for (n, line) in code_only(&text).lines().enumerate() {
                    out.push((name.clone(), n + 1, line.to_string()));
                }
            }
        }
    }
    let mut out = Vec::new();
    let root = crate_src().join(rel);
    walk(&root, &root, &mut out);
    out
}

pub(super) fn play_code() -> String {
    play_src()
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

pub(super) fn visit_rs(dir: &Path, f: &mut impl FnMut(&Path, &str)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            visit_rs(&path, f);
        } else if path.extension().is_some_and(|e| e == "rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            f(&path, &text);
        }
    }
}
/// コメント行を落とした本文——番人が説明文を読んで通る／落ちるのを防ぐ
/// （注記に書いた関数名を、番人が登録と見なしたことがある）。
pub(super) fn code_only(src: &str) -> String {
    src.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn brace_body(src: &str) -> &str {
    let mut depth = 0usize;
    for (i, c) in src.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[1..i];
                }
            }
            _ => {}
        }
    }
    panic!("対応する閉じ括弧が無い");
}
/// その名前そのものの出現数（前が識別子の一部なら数えない）。
///
/// 素の `matches` だと `EffectivePlacement::Placeable` が `Placement::Placeable` として数えられ、
/// 番人が偽の食い違いを言う。
pub(super) fn mentions(src: &str, needle: &str) -> usize {
    src.match_indices(needle)
        .filter(|(at, _)| {
            src[..*at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_')
        })
        .count()
}
/// システムを登録している行から、その登録1件を切り出す。
///
/// `.before(placement::drag_and_select)` のような順序の宣言にも同じ名前が出るので、素の `find` では
/// 別の行を見る。前が空白だけの行に出るのが登録側なので、それを探す。
pub(super) fn registration_of<'a>(src: &'a str, system: &str) -> &'a str {
    let at = src
        .match_indices(system)
        .find(|(at, _)| {
            let line_start = src[..*at].rfind('\n').map_or(0, |i| i + 1);
            src[line_start..*at].chars().all(char::is_whitespace)
        })
        .map(|(at, _)| at)
        .unwrap_or_else(|| panic!("{system} を登録している行が無い——番人が対象を見失っている"));
    // その登録1件だけを切り出す。「次の行まで」では、複数行に折り返した `run_if(...)` を見落とす。
    // 括弧の対応が取れた所で切る
    let tail = &src[at..];
    let (mut depth, mut end) = (0i32, tail.len());
    for (i, c) in tail.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    &tail[..end]
}
/// 設計の確定（Mutation API）が在る `play/project/mod.rs` の本文。
pub(super) fn project_src() -> String {
    std::fs::read_to_string(crate_src().join("play/project/mod.rs")).expect("play/project/mod.rs")
}
/// `src` 配下の `.rs` を集める。
pub(super) fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    out
}
/// 本番コード（試験モジュールを除く）を全部集める。
///
/// `crates/*/src` を歩く——`game_app/src` だけだと、クレートを新設した日に見逃す（docs/59 §16.1 P2）。
pub(super) fn production_sources() -> Vec<(String, String)> {
    let crates_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/ が在る")
        .to_path_buf();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&crates_dir).expect("crates/ が読めない") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            visit_rs(&path.join("src"), &mut |p, text| {
                let end = test_mod_at(text);
                files.push((p.display().to_string(), text[..end].to_string()));
            });
        }
    }
    // 0件で緑にしない——歩けていないだけで通る
    assert!(
        files.len() > 60,
        "前提: crates/*/src を歩けている（{}）",
        files.len()
    );
    for krate in ["game_app", "iac_core", "sim_core"] {
        assert!(
            files.iter().any(|(p, _)| p.contains(krate)),
            "⚠️ **{krate} を歩いていない**"
        );
    }
    files
}

/// 関数の本体を取り出す（docs/23 §4.2.2a の共通API）。
///
/// 見つからなければ `None`——黙って空文字を返すと検査が素通りするので、呼び手が「対象を見失った」と言えるようにする。
///
/// コメントは API の側で外す（2026-08-27 利用者指摘）: `// fn foo(` と書いただけの説明文を拾わないため。
/// 「呼び手が `code_only` してから渡す」契約にすると、1人忘れた時点で嘘になる。
/// そのため返すのは元の文字列の一部ではなく、コメントを落とした文字列（所有した値）。
pub(super) fn function_body(src: &str, name: &str) -> Option<String> {
    let code = code_only(src);
    // ジェネリックとライフタイムも取る——`fn name(` だけを探すと `fn current_value<'a>(…)` を取れない
    let at = find_signature(&code, &format!("fn {name}"))?;
    let open = code[at..].find('{')?;
    Some(brace_body(&code[at + open..]).to_string())
}

/// 名前の直後が `(` か `<` である位置を探す（`fn foo(`・`fn foo<'a>(`・`fn foo<T>(` を同じに扱い、
/// `fn foobar(` を `foo` で拾わない）。
fn find_signature(code: &str, head: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(rel) = code[from..].find(head) {
        let at = from + rel;
        match code[at + head.len()..].chars().next() {
            Some('(') | Some('<') => return Some(at),
            _ => from = at + head.len(),
        }
    }
    None
}

/// `impl` ブロックの本体を取り出す。`impl Foo {` と `impl Trait for Foo {` の両方を受ける
/// （片方しか見ないと、trait 実装へ移した瞬間に素通りする）。コメントは [`function_body`] と同じ理由で外す。
pub(super) fn impl_body(src: &str, type_name: &str) -> Option<String> {
    let code = code_only(src);
    // `impl<T> Trait for Foo<T>` も `impl<T> Foo<T>` も取る。後者は `impl Foo` も `for Foo` も
    // 含まないので `> Foo` も見る。型名の直後は「空白・`<`・`{`」のいずれか
    for head in [
        format!("impl {type_name}"),
        format!("for {type_name}"),
        format!("> {type_name}"),
    ] {
        let mut from = 0;
        while let Some(rel) = code[from..].find(&head) {
            let at = from + rel;
            let after = &code[at + head.len()..];
            let ok = matches!(after.chars().next(), Some(' ') | Some('<') | Some('{'));
            if ok && let Some(open) = after.find('{') {
                return Some(brace_body(&after[open..]).to_string());
            }
            from = at + head.len();
        }
    }
    None
}

/// 読み込みの確定（`play/project/mod.rs` の `apply_load`。旧 `restore_sandbox`）の本体だけを切り出す
/// ——番人が下の関数まで読まないように。`ui::windows::save::run_load` は Command を呼ぶだけ。
pub(super) fn restore_sandbox_body(src: &str) -> &str {
    let at = src
        .find("pub fn apply_load(")
        .expect("読み込みの確定（apply_load）が無い");
    let body = &src[at..];
    let end = body.find("\npub fn ").unwrap_or(body.len());
    &body[..end]
}

/// 道具そのものを試す（docs/23 §4.2.2a）——切り出しが間違っていたら、その上の番人は全部嘘になる。
/// `head`（例: `ResMut<`）の後ろの型引数を、山括弧の深さで切り出す（docs/71 R3-3）。
///
/// 返すのは `head` の位置と、空白を詰めた中身。字の表（`"ResMut<CityGraph>"`）で見ると、
/// 完全なパス・生存期間・改行の入った書き方を見逃すので、型引数を切り出して名前で判定する。
/// `head` の直前が識別子の字なら別の名前の一部なので拾わない（`MyResMut<` など）。
pub(super) fn generic_args_after(code: &str, head: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = code[from..].find(head) {
        let at = from + rel;
        let start = at + head.len();
        from = start;
        if code[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let mut depth = 1;
        for (i, c) in code[start..].char_indices() {
            match c {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        out.push((at, code[start..start + i].split_whitespace().collect()));
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// 型引数（`'w, crate::play::design::city::CityGraph` など）から、型の最後の名前を取る。
///
/// 最上位の `,` の後ろが型（前は生存期間）。型の後ろの `<…>` は落とす。
pub(super) fn type_name_of(arg: &str) -> String {
    let (mut depth, mut last) = (0i32, 0);
    for (i, c) in arg.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => last = i + 1,
            _ => {}
        }
    }
    let ty = &arg[last..];
    let ty = ty.split('<').next().unwrap_or(ty);
    ty.rsplit("::").next().unwrap_or(ty).trim().to_string()
}

/// `name` と、そのファイルで `use … name as X` と付けた別名を返す。
pub(super) fn names_with_aliases(code: &str, name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    let head = format!("{name} as ");
    for (at, _) in code.match_indices(&head) {
        let before_ok = code[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        let alias: String = code[at + head.len()..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if before_ok && !alias.is_empty() {
            out.push(alias);
        }
    }
    out
}

/// `at` を含む関数の名前（`at` より前で最後の `fn 名前`）。
pub(super) fn enclosing_fn(code: &str, at: usize) -> Option<String> {
    let head = code[..at].rfind("fn ")?;
    let name: String = code[head + 3..]
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tool_tests {
    use super::*;

    #[test]
    fn the_function_body_stops_at_the_closing_brace() {
        let src = "fn a() {\n    IN_A\n}\nfn b() {\n    IN_B\n}\n";
        let a = function_body(src, "a").expect("a が取れない");
        assert!(a.contains("IN_A"), "本体を取れていない: {a:?}");
        assert!(!a.contains("IN_B"), "⚠️ **次の関数まで読んでいる**: {a:?}");
    }

    #[test]
    fn the_function_body_handles_nested_braces() {
        let src = "fn a() {\n    if x { INNER }\n    TAIL\n}\nfn b() { OTHER }\n";
        let a = function_body(src, "a").expect("a が取れない");
        assert!(
            a.contains("INNER") && a.contains("TAIL"),
            "入れ子で切れた: {a:?}"
        );
        assert!(
            !a.contains("OTHER"),
            "⚠️ **入れ子の閉じで打ち切っている**: {a:?}"
        );
    }

    #[test]
    fn a_comment_that_mentions_the_function_is_not_taken() {
        // 番人が自分の説明文に反応しないこと。コメント側にも本体らしきものを置く——
        // `code_only` を外してもコメント直後の本物へ辿り着ける形では、変異が素通りした
        let src = "// fn a() { FAKE }\nfn a() {\n    REAL\n}\n";
        let a = function_body(src, "a").expect("a が取れない");
        assert!(
            a.contains("REAL") && !a.contains("FAKE"),
            "⚠️ **説明文のほうを拾っている**: {a:?}"
        );
    }

    #[test]
    fn a_commented_out_impl_is_not_taken() {
        let src = "// impl Foo { FAKE }\nimpl Foo {\n    REAL\n}\n";
        let b = impl_body(src, "Foo").expect("Foo が取れない");
        assert!(
            b.contains("REAL") && !b.contains("FAKE"),
            "⚠️ **コメントを拾っている**: {b:?}"
        );
    }

    #[test]
    fn a_function_with_a_lifetime_is_found() {
        // 実在する形（`registration_of<'a>` など）
        let src = "fn foo<'a>(s: &'a str) {\n    LIFETIME\n}\n";
        let b = function_body(src, "foo").expect("⚠️ **ライフタイム付きを取れない**");
        assert!(b.contains("LIFETIME"));
    }

    #[test]
    fn a_generic_function_is_found() {
        let src = "fn foo<T>(x: T) {\n    GENERIC\n}\n";
        let b = function_body(src, "foo").expect("⚠️ **ジェネリックを取れない**");
        assert!(b.contains("GENERIC"));
    }

    #[test]
    fn a_longer_name_is_not_taken_for_a_shorter_one() {
        // `fn foobar(` を `foo` で拾わない
        let src = "fn foobar() {\n    OTHER\n}\nfn foo() {\n    MINE\n}\n";
        let b = function_body(src, "foo").expect("foo が取れない");
        assert!(
            b.contains("MINE") && !b.contains("OTHER"),
            "⚠️ **前方一致で拾っている**: {b:?}"
        );
    }

    #[test]
    fn a_generic_impl_is_found() {
        let src = "impl<T> Bar for Foo<T> {\n    GENERIC_IMPL\n}\n";
        let b = impl_body(src, "Foo").expect("⚠️ **`impl<T> Trait for Foo<T>` を取れない**");
        assert!(b.contains("GENERIC_IMPL"));
    }

    #[test]
    fn an_inherent_generic_impl_is_found() {
        // `impl<T> Foo<T> { … }` は `impl Foo` も `for Foo` も含まない（trait 無しのジェネリック実装）
        let src = "impl<T> Foo<T> {\n    INHERENT\n}\n";
        let b = impl_body(src, "Foo").expect("⚠️ **`impl<T> Foo<T>` を取れない**");
        assert!(b.contains("INHERENT"));
    }

    #[test]
    fn a_missing_function_is_none_not_empty() {
        // 黙って空を返すと、その上の検査が素通りする
        assert!(function_body("fn a() {}\n", "zzz").is_none());
    }

    #[test]
    fn the_impl_body_takes_both_forms() {
        let plain = "impl Foo {\n    PLAIN\n}\n";
        let for_trait = "impl Bar for Foo {\n    VIA_TRAIT\n}\n";
        assert!(impl_body(plain, "Foo").expect("plain").contains("PLAIN"));
        assert!(
            impl_body(for_trait, "Foo")
                .expect("for")
                .contains("VIA_TRAIT"),
            "⚠️ **`impl Trait for Foo` を見ていない**（trait 実装へ移すと素通りする）"
        );
    }

    #[test]
    fn the_code_only_drops_comment_lines() {
        let src = "// ⚠️ apply_place( と書いてあるだけ\nlet x = 1;\n";
        let code = code_only(src);
        assert!(
            !code.contains("apply_place("),
            "⚠️ **説明文を拾っている**: {code:?}"
        );
        assert!(code.contains("let x = 1;"));
    }

    /// 切る位置は試験モジュールで、最初の `#[cfg(test)]` ではない。
    ///
    /// ここが空振りすると、`test_mod_at` を使う番人がすべて「本番を見ていないのに緑」になる。
    /// 複数ファイルは `sources_without_tests` がそれぞれ切ってから繋ぐ——繋げてから切ると、
    /// 先頭のファイルの試験モジュール以降（後ろのファイル全部）が消える。
    #[test]
    fn the_cut_falls_at_the_test_module_not_at_the_first_marker() {
        let src = "fn a() {}\n#[cfg(test)]\npub(crate) fn helper() {}\nfn b() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n";
        let prod = &src[..test_mod_at(src)];
        assert!(
            prod.contains("fn b()"),
            "⚠️ **試験専用の印で切ってしまった**——その下の本番が番人から消える"
        );
        assert!(!prod.contains("mod tests"), "試験モジュールが残っている");
        let no_tests = "fn a() {}\n";
        assert_eq!(
            test_mod_at(no_tests),
            no_tests.len(),
            "試験モジュールが無ければ末尾まで"
        );
    }
}
