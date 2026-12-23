//! コンテンツの番人（docs/23 §4.2.2a）: ミッション・カタログ・サービス登録・アセットの扱い。
//! 画面の見え方は `ui`、設計状態の更新は `project`。
//!
//! 読むファイルではなく守っている境界で決める——`the_mission_head_reads_the_ron_not_the_source` は
//! `left_input.rs` を読むが、守るのは「コンテンツの正本は RON」なのでここ。
//! 逆に「入場時にカメラを戻す」は `mission` の語を含むが画面の話なので `ui`。

use super::helpers::{code_only, crate_src, function_body, visit_rs};

/// ミッションへの入口は1箇所（docs/14）。
///
/// 入口はタイトルの `MISSIONS` とプレイ中の `< MISSIONS` の2つあり、片方だけ塞ぐともう片方から
/// 素通りできる。可否の判定は `content::enter_missions` に寄せてある。
/// 「呼び出し元が直に `set(MissionSelect)` へ戻る」は、実行時の試験では経路を全部踏まないと捕まらない。
#[test]
fn missions_are_entered_through_one_gate() {
    let mut offenders = Vec::new();
    visit_rs(&crate_src(), &mut |path, text| {
        // 入口そのものは `set` してよい（判定を持っている側）
        if path.ends_with("content/mod.rs") {
            return;
        }
        for (i, line) in text.lines().enumerate() {
            let l = line.trim();
            if l.starts_with("//") {
                continue;
            }
            if l.contains("GameState::MissionSelect") && l.contains(".set(") {
                offenders.push(format!("{}:{}: {l}", path.display(), i + 1));
            }
        }
    });
    assert!(
        offenders.is_empty(),
        "MissionSelect へ直に遷移している（`content::enter_missions` を通すこと）:\n{}",
        offenders.join("\n")
    );
}
/// 無効なら `MissionSelect` ではなくタイトルへ返す——遷移だけ止めると「押しても何も起きない」に見える。
///
/// ミッションは開いている（2026-09-02・docs/14 項目13）。開閉を切り替えるとこの番人が鳴り、
/// 番人と docs を同じコミットで直させる仕掛けなので、消さない（閉じ直す日にも鳴る）。
#[test]
fn the_gate_matches_what_the_docs_say_about_missions() {
    let src = std::fs::read_to_string(crate_src().join("content/mod.rs")).expect("content/mod.rs");
    // 判定に関わらず、返す先はタイトル
    assert!(
        src.contains("GameState::Title"),
        "無効時にタイトルへ返していない"
    );
    assert!(
        game_app::content::missions_available(),
        "⚠️ **ミッションを閉じ直したなら、この番人と docs/14 項目13・\
         `content::missions_available` の説明も同じコミットで直すこと**"
    );
}
/// ミッションの名前と説明は RON から出す（docs/50 §4.2 判断12）。
///
/// かつて見出しが `m.id` の生値で、説明はソースに英語で直書きされ、`match` に無い id は空行になっていた。
#[test]
fn the_mission_head_reads_the_ron_not_the_source() {
    let src = std::fs::read_to_string(crate_src().join("play/ui/panels/left_input.rs"))
        .expect("play/ui/panels/left_input.rs");
    // 関数の本体だけを見る（docs/71 R9-1b）——固定バイト数で切ると、コメントの長さ次第で隣の関数まで入る
    let body = function_body(&src, "mission_head").expect("mission_head が無い");
    assert!(
        body.contains("m.title"),
        "見出しが RON の `title` を使っていない"
    );
    assert!(
        body.contains("m.brief"),
        "説明が RON の `brief` を使っていない"
    );
    // id で分岐して文言を選ばない——足したミッションが黙って空になる
    assert!(
        !body.contains("m.id.as_str()"),
        "ミッションの id で文言を分岐している（足したぶんが黙って空になる）"
    );
}

/// 作品名を綴るのは1箇所だけ（2026-09-03 に `Cloud the Universe` → `Cloud The World` へ改称）。
///
/// 改称前は窓の題（`main.rs`）とタイトル画面（`title.rs`）に別々に書いてあり、片方だけ直すと
/// 違う名前が出る。綴りは `game_app::TITLE` の1本にし、両方がそこを読む。
///
/// - 旧題が残っていない: 空白・ハイフン・下線を潰し、大文字小文字を無視して探す（`cloud_the_universe` も捕まえる）
/// - 新しい綴りが散らばっていない: リテラルを書いてよいのは `lib.rs`（正本）だけ
///
/// 見るのは `code_only`——注記に旧題の履歴を残すのは正しい（`persistence/progress.rs`）。
/// 文書（docs/）も見ない——意思決定ログは当時の名前のままが正しい。
#[test]
fn the_work_is_named_in_one_place() {
    let mut old = Vec::new();
    let mut spelled_out = Vec::new();
    visit_rs(&crate_src(), &mut |path, text| {
        let code = code_only(text);
        // 綴りの揺れを潰してから探す
        let squashed: String = code
            .to_ascii_lowercase()
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '_'))
            .collect();
        if squashed.contains("cloudtheuniverse") {
            old.push(path.display().to_string());
        }
        if code.contains("\"Cloud The World\"") && !path.ends_with("lib.rs") {
            spelled_out.push(path.display().to_string());
        }
    });
    assert!(
        old.is_empty(),
        "⛔ **旧題が残っている**（2026-09-03 に改称した）: {old:?}"
    );
    assert!(
        spelled_out.is_empty(),
        "⛔ **作品名を綴っている**——**`crate::TITLE` を読むこと**: {spelled_out:?}"
    );
}
