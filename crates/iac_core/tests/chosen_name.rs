//! 置くときに人が決める論理ID。
//!
//! 置くときだけで、後から変えられない——改名は参照の付け替えが要り、取り込んだリソースを
//! 改名すると実 AWS では「削除して作り直し」になる（DB ならデータが消える）。

use iac_core::{ChosenName, LogicalId, NameProblem};

/// 空欄は「決めていない」——エラーにせず自動採番へ落とす。
#[test]
fn an_empty_name_means_let_the_game_decide() {
    for raw in ["", "   "] {
        assert_eq!(
            ChosenName::parse(raw),
            Ok(ChosenName(None)),
            "⚠️ **空欄を断っている**: {raw:?}"
        );
    }
}

#[test]
fn a_plain_name_becomes_the_logical_id() {
    let want = Ok(ChosenName(Some(LogicalId::parse("WebServer1").unwrap())));
    assert_eq!(ChosenName::parse("WebServer1"), want);
    // 前後の空白は落とす（打ち間違いで置けないのは親切ではない）
    assert_eq!(ChosenName::parse("  WebServer1  "), want);
}

/// 英数字以外は断り、勝手に詰めない（CFn の仕様）——`My Server` を `MyServer` へ直すと、
/// 打った字と違うものが正本へ入る。
#[test]
fn anything_but_letters_and_digits_is_refused_not_repaired() {
    for raw in ["My Server", "web_1", "web-1", "ウェブ", "web.1", "web!"] {
        assert_eq!(
            ChosenName::parse(raw),
            Err(NameProblem::NotAlphanumeric),
            "⚠️ **{raw} を通している**"
        );
    }
}

/// 理由に何が使えるかを書く——「使えません」で終わらせない。
#[test]
fn every_reason_says_what_is_allowed() {
    for problem in [NameProblem::NotAlphanumeric, NameProblem::AlreadyTaken] {
        assert!(!problem.note().is_empty(), "{problem:?} の文言が無い");
    }
    assert!(
        NameProblem::NotAlphanumeric.note().contains("英数字"),
        "{}",
        NameProblem::NotAlphanumeric.note()
    );
}
