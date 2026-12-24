//! 配線の可否を色だけに頼らない（docs/14）。
//!
//! 色は意味を常時確認できない（色覚の差もあり、覚えていないと理由が分からない）。
//! 本命は、どの結果も別の言葉と別の次の一手を持つこと——同じ文言が2つあると、
//! 色を見分けられない人には区別が消える。

use game_app::play::input::wiring::LinkAction;

/// 正本側の一覧を使う——書き写すと、変種が増えたとき抜ける（`CrossVpc` が抜けていた）。
const ALL: [LinkAction; 9] = LinkAction::ALL;

#[test]
fn every_verdict_has_its_own_words() {
    // 本命。同じ文言が2つあると、色を見分けられない人には区別が消える
    let mut labels: Vec<&str> = ALL.iter().map(|a| a.label()).collect();
    let total = labels.len();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), total, "文言が重複している: {labels:?}");
}

#[test]
fn every_verdict_says_what_to_do_next() {
    // 理由だけ言われても直しようが無い
    let mut hints: Vec<&str> = ALL.iter().map(|a| a.hint()).collect();
    for (action, hint) in ALL.iter().zip(&hints) {
        assert!(!hint.is_empty(), "{action:?} の次の一手が空");
    }
    let total = hints.len();
    hints.sort_unstable();
    hints.dedup();
    assert_eq!(hints.len(), total, "次の一手が重複している: {hints:?}");
}

#[test]
fn every_verdict_has_its_own_colour() {
    // 色も区別できること（言葉だけにせず、両方）
    let mut colours: Vec<[u32; 3]> = ALL
        .iter()
        .map(|a| a.rgb().map(|c| (c * 1000.0) as u32))
        .collect();
    let total = colours.len();
    colours.sort_unstable();
    colours.dedup();
    assert_eq!(colours.len(), total, "色が重複している: {colours:?}");
}

#[test]
fn the_colour_is_a_valid_one() {
    // 0..1 の外は Bevy でも egui でも別の色になる
    for action in ALL {
        for channel in action.rgb() {
            assert!(
                (0.0..=1.0).contains(&channel),
                "{action:?} の色が範囲外: {channel}"
            );
        }
    }
}

#[test]
fn only_the_connecting_verdicts_read_as_success() {
    // 「離すとつながります」で始まるのは実際に繋がるものだけ。
    // `繋` は常用外なのでかなにした（docs/50 §4.2.1）
    let succeeds: Vec<LinkAction> = ALL
        .into_iter()
        .filter(|a| a.hint().starts_with("離すとつながります"))
        .collect();
    // 2つある（docs/41 §5-4）が、続きの言葉が違うので見分けられる
    assert_eq!(
        succeeds,
        [LinkAction::Connect, LinkAction::ConnectEvent],
        "{succeeds:?}"
    );
    assert_ne!(
        LinkAction::Connect.hint(),
        LinkAction::ConnectEvent.hint(),
        "同じ文言では見分けられない"
    );
}

#[test]
fn the_cross_region_hint_points_at_the_region() {
    // 直し方が別なので、理由ごとに別のことを言う（docs/07 §10.2-1）
    assert!(
        LinkAction::CrossRegion.hint().contains("リージョン"),
        "{}",
        LinkAction::CrossRegion.hint()
    );
    assert!(
        LinkAction::Cycle.hint().contains("輪"),
        "{}",
        LinkAction::Cycle.hint()
    );
    assert!(
        LinkAction::Invalid.hint().contains("役割"),
        "{}",
        LinkAction::Invalid.hint()
    );
}

// =============================================================================
// 判定は1フレームより長く残らない
// =============================================================================

#[test]
fn taking_the_hint_leaves_nothing_behind() {
    // ドラッグを離した後も判定が出たままにしない。書く側が先頭で消す形は、早期 return が
    // 1つ増えるだけで崩れるので、読む側が消費する
    use game_app::play::input::wiring::{LinkHint, take_hint};

    let mut hint = LinkHint(Some(LinkAction::Connect));
    assert_eq!(take_hint(&mut hint), Some(LinkAction::Connect));
    assert_eq!(hint.0, None, "取り出した後も残っている");

    // 2度目は空。書かれなければ何も出ない
    assert_eq!(take_hint(&mut hint), None);
    assert_eq!(hint.0, None);
}

#[test]
fn an_empty_hint_stays_empty() {
    use game_app::play::input::wiring::{LinkHint, take_hint};
    let mut hint = LinkHint::default();
    assert_eq!(take_hint(&mut hint), None);
    assert_eq!(hint.0, None);
}

/// 予告と本番が食い違わない（docs/41 §5-4）。
///
/// 本番を `== LinkAction::Connect` で書くと、繋ぐ変種が増えたとき
/// 「つながります」と出るのに繋がらない辺ができる（`ConnectEvent` で起きた）。
#[test]
fn every_verdict_that_promises_a_link_actually_links() {
    for a in ALL {
        // 見出しが約束。`もうつながっています` は先頭が違うので、前方一致で分けられる
        assert_eq!(
            a.label().starts_with("つながります"),
            a.connects(),
            "{a:?}: 見出し「{}」と `connects()` が食い違っている",
            a.label()
        );
    }
}

/// 発火の辺は別の言葉で言う（docs/41 §5-4）。同じ言葉だと、待たないことが伝わらない。
#[test]
fn the_event_verdict_says_that_nobody_waits() {
    let h = LinkAction::ConnectEvent.hint();
    assert!(h.contains("待ち"), "待たないことを言っていない: {h}");
    assert_ne!(h, LinkAction::Connect.hint());
    assert_ne!(
        LinkAction::ConnectEvent.label(),
        LinkAction::Connect.label()
    );
}

/// 落としたときに何が起こるかを、全腕で固定する（docs/50 §4.2 判断7）。
///
/// `bool` ではなく `DropResult` を返す——`bool` だと呼び出し側が `if` を書き、
/// 番人は呼んでいるかしか見られない。`ALL` を回すので、腕が増えても取りこぼさない。
#[test]
fn every_verdict_says_what_happens_when_you_let_go() {
    use game_app::play::input::wiring::DropResult;
    for a in ALL {
        let got = a.on_drop();
        // 繋ぐ腕と `connects()` が食い違わない
        assert_eq!(
            got == DropResult::Connect,
            a.connects(),
            "{a:?}: 落としたときの扱いと `connects()` が食い違っている"
        );
        // 理由を残す腕は、次の一手を持っている
        if got == DropResult::Say {
            assert!(!a.hint().is_empty(), "{a:?}: 理由に次の一手が無い");
        }
    }
    // 黙るのは `AlreadyLinked` だけ——冪等な操作は赤字にしないが、それ以外を黙らせると
    // 掴んで離しただけで戻る挙動に戻る
    let silent: Vec<LinkAction> = ALL
        .into_iter()
        .filter(|a| a.on_drop() == DropResult::Silent)
        .collect();
    assert_eq!(silent, [LinkAction::AlreadyLinked], "{silent:?}");
    // 理由を残すのは断る6腕ちょうど
    let says: Vec<LinkAction> = ALL
        .into_iter()
        .filter(|a| a.on_drop() == DropResult::Say)
        .collect();
    assert_eq!(
        says,
        [
            LinkAction::CrossRegion,
            LinkAction::CrossVpc,
            LinkAction::Cycle,
            LinkAction::WrongWay,
            LinkAction::WrongWayBlocked,
            LinkAction::Invalid,
        ],
        "{says:?}"
    );
}
