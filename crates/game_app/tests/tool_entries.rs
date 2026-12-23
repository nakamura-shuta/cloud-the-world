//! `tools/` の入口が、自分の約束（入力・出力・副作用・check）を書いていること（docs/42 段8）。
//!
//! 一番危ないのは副作用——`mutate.py` は作業ツリーのソースを書き換え、`fetch_schemas.sh` は
//! AWS の資格情報を使う。走らせる前に分かるようにする。`tools/` を万能な置き場にせず、
//! 入口を増やすなら4つを書いてから増やす。

use std::path::PathBuf;

fn tools_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools")
        .canonicalize()
        .expect("tools/")
}

/// `tools/` 直下の実行できる入口（走らせる物だけ）。
///
/// 一覧を書き写さない（足した入口が黙って検査から漏れる）。判定は shebang が在ること。
/// `test_*.py` は入口ではないので外す。
fn entry_points() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut paths: Vec<PathBuf> = std::fs::read_dir(tools_dir())
        .expect("tools/")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    for p in paths {
        let name = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if name.starts_with("test_") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        if !text.starts_with("#!") {
            continue;
        }
        out.push((name, text));
    }
    assert!(
        out.len() >= 5,
        "⚠️ **入口が {} 個しか見つからない**——走査が壊れている",
        out.len()
    );
    out
}

/// どの入口も、入力・出力・副作用・check を宣言している。
#[test]
fn every_tool_entry_states_what_it_touches() {
    let mut missing = Vec::new();
    for (name, text) in entry_points() {
        // 冒頭だけを見る——後ろの本文にたまたま出る字で通してはいけない
        let head: String = text.lines().take(60).collect::<Vec<_>>().join("\n");
        for want in ["入力:", "出力:", "副作用:", "check:"] {
            if !head.contains(want) {
                missing.push(format!("{name}: 「{want}」が無い"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "⚠️ **入口の約束が書かれていない**（docs/42 §8.2）——\
         ⚠️ **走らせる前に何が壊れるか分からない**:\n  {}",
        missing.join("\n  ")
    );
}

/// 書き換える入口は、そう書いてある。
///
/// 欄が在るだけでは足りない——「無い」と書いて書き換えるのが一番たちが悪い。
/// ファイルを書く／AWS を叩くコードが在るなら、そう宣言していること。
#[test]
fn an_entry_that_writes_does_not_claim_to_be_read_only() {
    let mut lying = Vec::new();
    for (name, text) in entry_points() {
        let head: String = text.lines().take(60).collect::<Vec<_>>().join("\n");
        let Some(at) = head.find("副作用:") else {
            continue; // 上の番人が捕まえる
        };
        // 「副作用:」から次の「check:」までが宣言
        let rest = &head[at..];
        let decl = match rest.find("check:") {
            Some(e) => &rest[..e],
            None => rest,
        };
        let claims_none = decl.contains("無い");

        let body = text.lines().skip(60).collect::<Vec<_>>().join("\n");
        let writes = body.contains("write_text(")
            || body.contains("os.replace(")
            || body.contains("shutil.copy(")
            || body.contains("mkdir -p");
        let calls_aws = body.contains("aws cloudformation");

        if claims_none && (writes || calls_aws) {
            lying.push(format!(
                "{name}: 「副作用: 無い」と書いてあるが、{}{}",
                if writes {
                    "ファイルを書いている "
                } else {
                    ""
                },
                if calls_aws {
                    "AWS を叩いている"
                } else {
                    ""
                }
            ));
        }
    }
    assert!(
        lying.is_empty(),
        "⚠️ **宣言と実装が食い違っている入口**:\n  {}",
        lying.join("\n  ")
    );
}
