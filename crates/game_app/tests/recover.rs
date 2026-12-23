//! 省いた値を元テンプレートから取り戻す（docs/17 §6.1・§9.6・2026-08-02）。
//!
//! 守るのは2つ:
//!
//! 1. 履歴ぜんぶを同じ順・同じ当て方で辿り直す（Aだけ読み直しても戻らない）
//! 2. 取り込み元が変わっていたら黙って復元しない

use game_app::iac::build::Layout;
use game_app::iac::recover::{
    RecoverError, SourceStatus, recover_from_sources, recover_with, source_status,
    unusable_sources, verify_sources,
};
use game_app::persistence::sandbox::{AppliedAs, ImportedFrom, digest_of};
use iac_core::cfn::LogicalId;
use sim_core::Catalog;

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// この試験専用の作業場。前回の残骸を先に消す。
///
/// 名前は試験ごとに変える——並列に走るので、同じ名前だと取り合う。
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("cloud-universe-recover");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::remove_file(&path).ok();
    path
}

/// ファイルを置いて、その `ImportedFrom` を作る。
fn put(name: &str, json: &str, applied_as: AppliedAs) -> ImportedFrom {
    let path = scratch(name);
    std::fs::write(&path, json).unwrap();
    ImportedFrom {
        path: path.to_string_lossy().into_owned(),
        sha256: digest_of(json.as_bytes()),
        applied_as,
    }
}

/// `UserData`（`may-secret`）を持つテンプレート。セーブでは省かれる値。
const WITH_USER_DATA: &str = r#"{"Resources":{
    "Instance1": {"Type":"AWS::EC2::Instance","Properties":{
        "InstanceType":"t3.micro",
        "UserData":"TOKEN=ひみつ"
    }}
}}"#;

const SECOND: &str = r#"{"Resources":{
    "Bucket9": {"Type":"AWS::S3::Bucket","Properties":{"BucketName":"logs"}}
}}"#;

// =============================================================================
// 本命1: 履歴ぜんぶを辿り直す
// =============================================================================

#[test]
fn the_omitted_value_comes_back_from_the_source() {
    // セーブに入れなかった `UserData` が、元テンプレートから戻る
    let history = vec![put("one-a.json", WITH_USER_DATA, AppliedAs::Replace)];
    let back =
        recover_from_sources(&history, &catalog(), BOARD, None, &Default::default()).unwrap();

    let bag = back
        .document
        .resources
        .get(&id("Instance1"))
        .unwrap()
        .props()
        .unwrap();
    assert_eq!(
        bag.get("UserData").and_then(|v| match v {
            iac_core::cfn::CfnValue::Str(s) => Some(s.as_str()),
            _ => None,
        }),
        Some("TOKEN=ひみつ"),
        "値が戻っていない"
    );
}

#[test]
fn every_step_of_the_history_is_replayed_in_order() {
    // Aだけ読み直しても戻らない——A→B と足した正本は両方要る
    let history = vec![
        put("order-a.json", WITH_USER_DATA, AppliedAs::Replace),
        put("order-b.json", SECOND, AppliedAs::Merge),
    ];
    let back =
        recover_from_sources(&history, &catalog(), BOARD, None, &Default::default()).unwrap();

    assert!(
        back.document.resources.contains(&id("Instance1")),
        "Aが無い"
    );
    assert!(back.document.resources.contains(&id("Bucket9")), "Bが無い");
}

#[test]
fn a_replace_in_the_middle_drops_what_came_before() {
    // 記録された当て方のまま辿る。置き換えはそこまでを捨てる
    let history = vec![
        put("mid-a.json", WITH_USER_DATA, AppliedAs::Replace),
        put("mid-b.json", SECOND, AppliedAs::Replace),
    ];
    let back =
        recover_from_sources(&history, &catalog(), BOARD, None, &Default::default()).unwrap();

    assert!(!back.document.resources.contains(&id("Instance1")));
    assert!(back.document.resources.contains(&id("Bucket9")));
}

#[test]
fn a_merge_without_anything_before_starts_from_empty() {
    // 正本が無いのに足そうとしない（履歴が壊れていても落ちない）
    let history = vec![put("lone-merge.json", WITH_USER_DATA, AppliedAs::Merge)];
    let back =
        recover_from_sources(&history, &catalog(), BOARD, None, &Default::default()).unwrap();
    assert!(back.document.resources.contains(&id("Instance1")));
}

#[test]
fn no_history_is_reported_as_such() {
    // ゲーム内で組んだ構成には読み直す元が無い
    assert_eq!(
        recover_from_sources(&[], &catalog(), BOARD, None, &Default::default()).unwrap_err(),
        RecoverError::NoHistory
    );
}

// =============================================================================
// 本命2: 変わっていたら黙って復元しない
// =============================================================================

#[test]
fn a_changed_source_stops_the_recovery() {
    // 中身が違うのに「戻しました」と出すのが最悪の結果
    let entry = put("changed.json", WITH_USER_DATA, AppliedAs::Replace);
    std::fs::write(&entry.path, SECOND).unwrap();

    let err = recover_from_sources(
        std::slice::from_ref(&entry),
        &catalog(),
        BOARD,
        None,
        &Default::default(),
    )
    .unwrap_err();
    let RecoverError::SourcesUnusable { problems } = err else {
        panic!("止まっていない: {err:?}");
    };
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].path, entry.path);
    assert_eq!(problems[0].status, SourceStatus::Changed);
    assert!(
        problems[0].advice().contains("変わって"),
        "{}",
        problems[0].advice()
    );
}

#[test]
fn a_missing_source_stops_the_recovery() {
    let entry = put("gone.json", WITH_USER_DATA, AppliedAs::Replace);
    std::fs::remove_file(&entry.path).unwrap();

    let RecoverError::SourcesUnusable { problems } =
        recover_from_sources(&[entry], &catalog(), BOARD, None, &Default::default()).unwrap_err()
    else {
        panic!("止まっていない");
    };
    assert_eq!(problems[0].status, SourceStatus::Missing);
    assert!(problems[0].advice().contains("見つかりません"));
}

#[test]
fn every_unusable_source_is_listed_at_once() {
    // 先に全部見る——1本ずつだと、直しては再実行を繰り返す
    let a = put("m1.json", WITH_USER_DATA, AppliedAs::Replace);
    let b = put("m2.json", SECOND, AppliedAs::Merge);
    std::fs::remove_file(&a.path).unwrap();
    std::fs::write(&b.path, WITH_USER_DATA).unwrap();

    let problems = unusable_sources(&[a, b]);
    assert_eq!(problems.len(), 2, "{problems:?}");
}

#[test]
fn nothing_is_read_when_a_source_is_unusable() {
    // 半分だけ入れ替わった正本を作らない。1本目が使えても、2本目が壊れていたら1本も読まない
    let good = put("good.json", WITH_USER_DATA, AppliedAs::Replace);
    let bad = put("bad.json", SECOND, AppliedAs::Merge);
    std::fs::remove_file(&bad.path).unwrap();

    let err = recover_from_sources(&[good, bad], &catalog(), BOARD, None, &Default::default())
        .unwrap_err();
    let RecoverError::SourcesUnusable { problems } = err else {
        panic!("止まっていない");
    };
    // 壊れている1件だけが挙がる（読める側は問題ではない）
    assert_eq!(problems.len(), 1);
}

#[test]
fn an_unchanged_source_is_not_a_problem() {
    let entry = put("same.json", WITH_USER_DATA, AppliedAs::Replace);
    assert!(unusable_sources(&[entry]).is_empty());
}

// =============================================================================
// 指紋の突き合わせ（純関数）
// =============================================================================

#[test]
fn the_status_is_decided_by_the_digest() {
    assert_eq!(source_status("abc", Some("abc")), SourceStatus::Same);
    assert_eq!(source_status("abc", Some("xyz")), SourceStatus::Changed);
    // 読めないときは「同じ」にしない。読めないまま復元すると、何が入ったか分からない
    assert_eq!(source_status("abc", None), SourceStatus::Missing);
}

// =============================================================================
// 読み直しても戻らないもの
// =============================================================================

#[test]
fn a_secret_is_still_dropped_after_recovery() {
    // `secret` は取り込みの時点で捨てている——読み直しても同じところで捨てられる。
    // 「読み直せば全部戻る」と誤解させない
    const WITH_SECRET: &str = r#"{"Resources":{
        "Db1": {"Type":"AWS::RDS::DBInstance","Properties":{
            "DBInstanceClass":"db.t3.micro",
            "MasterUserPassword":"ひみつ"
        }}
    }}"#;
    let history = vec![put("secret.json", WITH_SECRET, AppliedAs::Replace)];
    let back =
        recover_from_sources(&history, &catalog(), BOARD, None, &Default::default()).unwrap();

    assert!(
        game_app::iac::recover::still_lost_after_recovery(&back.import),
        "秘密が戻ったことになっている"
    );
}

// =============================================================================
// 同じファイルを二度読まない（TOCTOU）
// =============================================================================

#[test]
fn the_verified_bytes_are_used_even_if_the_file_changes_afterwards() {
    // 指紋を確かめた後で書き換わっても、確かめた中身のほうを使う——読み直すと、
    // 確かめていないものが入る。実ファイルでは狙って作れないので、読み方を差し替えて再現する
    let entry = put("toctou.json", WITH_USER_DATA, AppliedAs::Replace);
    // ディスク上はすでに別物にしておく（読み直したらこちらが入る）
    std::fs::write(&entry.path, SECOND).unwrap();

    let calls = std::cell::Cell::new(0);
    let read = |_path: &str| {
        calls.set(calls.get() + 1);
        // 1回目だけ取り込んだときの中身を返す。2回目以降はディスクの中身——
        // 読み直していれば `Bucket9` が入る
        if calls.get() == 1 {
            Some(WITH_USER_DATA.as_bytes().to_vec())
        } else {
            Some(SECOND.as_bytes().to_vec())
        }
    };

    let back = recover_with(
        &[entry],
        &catalog(),
        BOARD,
        None,
        &Default::default(),
        &read,
    )
    .unwrap();

    assert_eq!(calls.get(), 1, "同じファイルを{}回読んだ", calls.get());
    assert!(
        back.document.resources.contains(&id("Instance1")),
        "確かめた中身を使っていない"
    );
    assert!(
        !back.document.resources.contains(&id("Bucket9")),
        "読み直した中身が入っている"
    );
}

#[test]
fn each_source_is_read_exactly_once() {
    // 2本でも1本につき1回
    let a = put("once-a.json", WITH_USER_DATA, AppliedAs::Replace);
    let b = put("once-b.json", SECOND, AppliedAs::Merge);
    let calls = std::cell::RefCell::new(Vec::new());
    let read = |path: &str| {
        calls.borrow_mut().push(path.to_string());
        std::fs::read(path).ok()
    };

    recover_with(
        &[a.clone(), b.clone()],
        &catalog(),
        BOARD,
        None,
        &Default::default(),
        &read,
    )
    .unwrap();
    assert_eq!(calls.borrow().len(), 2, "{:?}", calls.borrow());
    assert_eq!(*calls.borrow(), vec![a.path, b.path]);
}

#[test]
fn the_verified_sources_carry_the_content() {
    // 確かめた結果が中身ごと返ること（道だけだと読み直しになる）
    let entry = put("carry.json", WITH_USER_DATA, AppliedAs::Replace);
    let verified =
        verify_sources(std::slice::from_ref(&entry), &|p| std::fs::read(p).ok()).unwrap();

    assert_eq!(verified.len(), 1);
    assert_eq!(verified[0].path, entry.path);
    assert_eq!(verified[0].text, WITH_USER_DATA);
    assert_eq!(verified[0].applied_as, AppliedAs::Replace);
}

#[test]
fn a_source_that_is_not_text_is_unusable() {
    // 指紋が合っていれば起こらないはずだが、推測で進めない
    let bytes = vec![0xff, 0xfe, 0xfd];
    let entry = ImportedFrom {
        path: "/bin.json".into(),
        sha256: digest_of(&bytes),
        applied_as: AppliedAs::Replace,
    };
    let problems = verify_sources(&[entry], &|_| Some(bytes.clone())).unwrap_err();
    assert_eq!(problems[0].status, SourceStatus::NotText);
}

#[test]
fn no_source_is_read_twice_when_one_is_unusable() {
    // 使えない元があるときも、1本につき1回しか読まない
    let good = put("half-a.json", WITH_USER_DATA, AppliedAs::Replace);
    let bad = ImportedFrom {
        path: "/nowhere/x.json".into(),
        sha256: "zzz".into(),
        applied_as: AppliedAs::Merge,
    };
    let calls = std::cell::Cell::new(0);
    let read = |path: &str| {
        calls.set(calls.get() + 1);
        std::fs::read(path).ok()
    };
    assert!(
        recover_with(
            &[good, bad],
            &catalog(),
            BOARD,
            None,
            &Default::default(),
            &read
        )
        .is_err()
    );
    assert_eq!(calls.get(), 2);
}
