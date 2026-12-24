//! 同時実行の需要と並行実行の枠（docs/19）。
//!
//! 本命は4つ（docs/19 §6 の受入条件）:
//!
//! 1. 決定的——同じ入力で何度回しても完全一致
//! 2. 列挙順に依らない——盤面の並びを変えても同じ結果
//! 3. 保存則——`arrivals = admitted + throttled`
//! 4. 配分に過不足がない——`Σ受付スロット = min(空き枠, Σ要求スロット)`
//!
//! 加えて、2026-08-03 の契約変更で本命になった3つ:
//!
//! 5. tick 幅が結果に入らない——時間の刻み方を変えても受付rpsも同時実行数も動かない
//! 6. プールは「スロット需要」の比で分かれる——実行時間が長い関数ほど多く食う
//! 7. 上限は `枠 ÷ 実行時間`——45msなら約22,000rps・5秒なら200rps
//!
//! リトルの法則は、新契約では `in_flight = admitted_rps × duration_sec` が
//! 定義から常に成り立つ（`admit` がスロットで配ってrpsへ戻すため）。

use sim_core::NodeId;
use sim_core::concurrency::{
    Admission, Allocation, Arrival, ConcurrencyError, ConcurrencyLimit,
    DEFAULT_ACCOUNT_CONCURRENCY, admit, unreserved_pool, validate_reservations,
};

fn unreserved(id: u32, rps: f64, duration: f64) -> Arrival {
    Arrival {
        id: NodeId(id),
        arrivals_rps: rps,
        duration_sec: duration,
        limit: ConcurrencyLimit::Unreserved,
        provisioned: None,
    }
}

fn reserved(id: u32, rps: f64, duration: f64, n: u32) -> Arrival {
    Arrival {
        id: NodeId(id),
        arrivals_rps: rps,
        duration_sec: duration,
        limit: ConcurrencyLimit::Reserved(n),
        provisioned: None,
    }
}

fn of(a: &[Admission], id: u32) -> Admission {
    *a.iter().find(|x| x.id == NodeId(id)).expect("居ない")
}

/// 浮動小数の突き合わせ（表示できる桁で）。
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// 相対誤差での突き合わせ（rps が万単位になる場面用）。
fn close_rel(a: f64, b: f64) -> bool {
    (a - b).abs() <= b.abs() * 1e-12 + 1e-9
}

// =============================================================================
// 本命1: 決定的
// =============================================================================

#[test]
fn the_same_input_gives_the_same_result_every_time() {
    let arrivals = [
        unreserved(0, 7.5, 0.4),
        unreserved(1, 3.25, 1.1),
        reserved(2, 12.0, 0.7, 5),
    ];
    let first = admit(&arrivals, 10).unwrap();
    for _ in 0..20 {
        assert_eq!(admit(&arrivals, 10).unwrap(), first);
    }
}

#[test]
fn the_result_does_not_depend_on_what_was_admitted_before() {
    // tick をまたぐ状態を持たない（docs/19 §3 の v1 の割り切り）。「残り + 受付」を積むと、
    // 実行時間が tick 幅より長いとき毎 tick 同じ同時実行数を足して際限なく膨らむ
    let arrivals = [unreserved(0, 5000.0, 2.0)];
    let first = admit(&arrivals, 1000).unwrap();
    for round in 2..=50 {
        assert_eq!(
            admit(&arrivals, 1000).unwrap(),
            first,
            "{round}回目が1回目と違う（受付が状態を持っている）"
        );
    }
}

// =============================================================================
// 本命2: 列挙順に依らない
// =============================================================================

#[test]
fn the_order_of_the_input_does_not_change_the_result() {
    // これが本命。盤面の並びを変えると結果が変わってはいけない
    let a = unreserved(0, 7.0, 0.3);
    let b = unreserved(1, 11.0, 0.9);
    let c = unreserved(2, 0.125, 0.05);
    let d = reserved(3, 4.0, 0.6, 2);

    let expected = admit(&[a, b, c, d], 9).unwrap();
    for order in [
        vec![d, c, b, a],
        vec![b, a, d, c],
        vec![c, d, a, b],
        vec![a, c, d, b],
    ] {
        let got = admit(&order, 9).unwrap();
        assert_eq!(got, expected, "並びを変えたら結果が変わった: {order:?}");
    }
}

#[test]
fn the_order_does_not_change_the_result_even_when_the_scales_are_far_apart() {
    // 浮動小数の加算は結合的でない——桁の離れた需要を混ぜると、
    // `NodeId` 昇順へ正規化せずに畳んだ実装は合計が変わる（docs/19 §3）
    let tiny_a = unreserved(0, 1.0, 1.0);
    let tiny_b = unreserved(1, 1.0, 1.0);
    let huge = unreserved(2, 1e16, 1.0);
    let expected = admit(&[tiny_a, tiny_b, huge], 1000).unwrap();
    for order in [
        vec![huge, tiny_b, tiny_a],
        vec![tiny_b, huge, tiny_a],
        vec![tiny_a, huge, tiny_b],
    ] {
        assert_eq!(
            admit(&order, 1000).unwrap(),
            expected,
            "桁の違う需要を混ぜると並び順で結果が変わった: {order:?}"
        );
    }
}

#[test]
fn the_result_comes_back_in_node_order() {
    // 呼び側が並べ直さずに済む（並べ直す実装が増えると、そこがずれる）
    let out = admit(&[unreserved(5, 1.0, 1.0), unreserved(2, 1.0, 1.0)], 100).unwrap();
    assert_eq!(
        out.iter().map(|a| a.id).collect::<Vec<_>>(),
        [NodeId(2), NodeId(5)]
    );
}

// =============================================================================
// 本命3: 保存則
// =============================================================================

#[test]
fn arrivals_are_either_admitted_or_throttled() {
    let arrivals = [
        unreserved(0, 50.0, 1.0),
        unreserved(1, 30.0, 1.0),
        reserved(2, 20.0, 1.0, 3),
    ];
    for a in admit(&arrivals, 10).unwrap() {
        let source = arrivals.iter().find(|x| x.id == a.id).unwrap();
        assert!(
            close(source.arrivals_rps, a.admitted_rps + a.throttled_rps),
            "{a:?} が到着 {} と合わない",
            source.arrivals_rps
        );
    }
}

#[test]
fn nothing_is_admitted_when_there_is_no_demand() {
    let out = admit(&[unreserved(0, 0.0, 1.0)], 100).unwrap();
    assert_eq!(of(&out, 0).admitted_rps, 0.0);
    assert_eq!(of(&out, 0).throttled_rps, 0.0);
    assert_eq!(of(&out, 0).in_flight, 0.0);
}

#[test]
fn the_concurrency_always_matches_littles_law() {
    // `in_flight = admitted_rps × duration_sec` が定義から成り立つ（配分の単位・docs/19 §3）
    let arrivals = [
        unreserved(0, 900.0, 0.045),
        unreserved(1, 40.0, 5.0),
        reserved(2, 300.0, 0.2, 30),
    ];
    for a in admit(&arrivals, 200).unwrap() {
        let source = arrivals.iter().find(|x| x.id == a.id).unwrap();
        assert!(
            close(a.in_flight, a.admitted_rps * source.duration_sec),
            "{a:?} が リトルの法則（受付 × 実行時間{}）と合わない",
            source.duration_sec
        );
    }
}

// =============================================================================
// 本命4: 配分に過不足がない
// =============================================================================

/// 未予約の受付スロット合計と、そのときの空き枠・要求スロット合計。
fn unreserved_totals(arrivals: &[Arrival], account: u32) -> (f64, f64, f64) {
    let out = admit(arrivals, account).unwrap();
    let admitted: f64 = out.iter().map(|a| a.in_flight).sum();
    let free = unreserved_pool(arrivals.iter().map(|a| a.allocation()), account);
    let wanted: f64 = arrivals
        .iter()
        .map(|a| a.arrivals_rps * a.duration_sec)
        .sum();
    (admitted, free, wanted)
}

#[test]
fn the_pool_is_shared_without_waste_or_overflow() {
    // これが本命。`Σ受付スロット = min(空き枠, Σ要求スロット)`（docs/19 §3）
    for (demands, duration, account) in [
        (vec![10.0, 5.0, 1.0], 1.0, 8),   // 枠が足りない
        (vec![10.0, 5.0, 1.0], 1.0, 100), // 枠が余る
        (vec![3.0, 3.0], 1.0, 6),         // ちょうど
        (vec![0.0, 5.0], 1.0, 2),         // 片方が需要0
        (vec![7.0], 1.0, 7),              // 1つだけ
        (vec![100.0, 50.0], 0.045, 5),    // 短い実行時間
        (vec![100.0, 50.0], 5.0, 400),    // 長い実行時間
    ] {
        let arrivals: Vec<Arrival> = demands
            .iter()
            .enumerate()
            .map(|(i, d)| unreserved(i as u32, *d, duration))
            .collect();
        let (admitted, free, wanted) = unreserved_totals(&arrivals, account);
        assert!(
            close(admitted, free.min(wanted)),
            "受付{admitted} ≠ min(空き{free}, 要求{wanted})（実行時間{duration}秒・枠{account}）"
        );
    }
}

#[test]
fn the_pool_is_split_in_proportion_to_slot_demand() {
    // 需要 10:5:1（実行時間は同じ）で枠 8 → 5 : 2.5 : 0.5
    let arrivals = [
        unreserved(0, 10.0, 1.0),
        unreserved(1, 5.0, 1.0),
        unreserved(2, 1.0, 1.0),
    ];
    let out = admit(&arrivals, 8).unwrap();
    assert!(close(of(&out, 0).admitted_rps, 5.0), "{out:?}");
    assert!(close(of(&out, 1).admitted_rps, 2.5), "{out:?}");
    assert!(close(of(&out, 2).admitted_rps, 0.5), "{out:?}");
}

// =============================================================================
// 本命5: tick 幅は結果に入らない（契約変更の中心）
// =============================================================================
//
// `arrivals_rps × dt` を同時実行数として枠と比べると、`dt > duration` の関数では枠が
// `dt / duration` 倍きつくなる（tick幅60秒・45msなら既定枠1000でも16.7rpsで頭打ち）。

#[test]
fn the_admitted_rate_and_the_concurrency_do_not_depend_on_any_tick_width() {
    // 実行時間だけが単位変換に効く。もし固定の刻み幅 `dt` が混ざっていると、
    // `in_flight` は `rps × dt` になり、実行時間を変えても動かなくなる
    let rps = 20.0;
    for duration in [0.001, 0.045, 0.5, 1.0, 5.0, 60.0, 600.0] {
        // 枠は十分（20rps × 600秒 = 12,000スロットまで通る枠を置く）
        let out = admit(&[unreserved(0, rps, duration)], 20_000).unwrap();
        let a = of(&out, 0);
        assert!(
            close_rel(a.admitted_rps, rps),
            "実行時間{duration}秒で受付が {} になった（絞られていないのに到着と違う）",
            a.admitted_rps
        );
        assert!(
            close_rel(a.in_flight, rps * duration),
            "実行時間{duration}秒で同時実行数が {} になった（期待 {}）",
            a.in_flight,
            rps * duration
        );
    }
}

#[test]
fn the_throttled_amount_is_in_rps_and_the_limit_is_in_slots() {
    // 単位を混ぜていないこと: 上限は個数、保存則は rps で成り立つ
    let out = admit(&[reserved(0, 100.0, 0.5, 20)], 1000).unwrap();
    let a = of(&out, 0);
    assert!(
        close(a.in_flight, 20.0),
        "上限20スロットに張り付かない: {a:?}"
    );
    assert!(
        close(a.admitted_rps, 40.0),
        "20スロット ÷ 0.5秒 = 40rps: {a:?}"
    );
    assert!(
        close(a.admitted_rps + a.throttled_rps, 100.0),
        "保存則が rps で成り立たない: {a:?}"
    );
}

// =============================================================================
// 本命6: プールはスロット需要の比で分かれる
// =============================================================================

#[test]
fn functions_with_different_durations_share_the_pool_by_slot_demand() {
    // 到着rpsが同じでも、長く走る関数のほうが多くの枠を食う——
    // rps比で配ると、この差が消えて「重い関数がタダで居座る」
    let arrivals = [
        unreserved(0, 1000.0, 0.1), // スロット需要 100
        unreserved(1, 1000.0, 0.4), // スロット需要 400
    ];
    let out = admit(&arrivals, 100).unwrap();
    let (fast, slow) = (of(&out, 0), of(&out, 1));
    assert!(
        close(fast.in_flight + slow.in_flight, 100.0),
        "枠を使い切っていない: {fast:?} {slow:?}"
    );
    assert!(
        close(slow.in_flight / fast.in_flight, 4.0),
        "スロット需要の比(1:4)で配れていない: {} : {}",
        fast.in_flight,
        slow.in_flight
    );
    // rps で見ると絞られ方は同じ（到着rpsが同じなので）——
    // 枠を rps 比で配る実装なら、ここが 5000rps と 1250rps に割れて崩れる
    assert!(
        close(fast.admitted_rps, slow.admitted_rps),
        "到着rpsが同じなのに通り方が違う（枠をrps比で配っている）: {fast:?} {slow:?}"
    );
}

#[test]
fn a_long_running_function_can_starve_a_short_one() {
    // 教材としての意味: 1本の重い関数がアカウント枠を食い潰す
    let arrivals = [
        unreserved(0, 10.0, 60.0), // スロット需要 600
        unreserved(1, 10.0, 0.05), // スロット需要 0.5
    ];
    let out = admit(&arrivals, 100).unwrap();
    assert!(
        of(&out, 0).throttled_rps > 0.0,
        "重い関数が枠に当たっていない: {out:?}"
    );
    assert!(
        of(&out, 1).throttled_rps > 0.0,
        "軽い関数まで巻き添えになっていない（プールは共有・docs/19 §2）: {out:?}"
    );
}

// =============================================================================
// 本命7: 上限は「枠 ÷ 実行時間」
// =============================================================================

#[test]
fn the_ceiling_is_the_pool_divided_by_the_duration() {
    // 実物の Lambda に沿う値になること
    for (duration, expected_rps) in [
        (0.045, 1000.0 / 0.045), // 45ms → 約22,222rps
        (5.0, 200.0),            // 5秒  → 200rps
        (0.1, 10_000.0),
        (1.0, 1000.0),
    ] {
        // 到着は上限の10倍。いくら来ても `枠 ÷ 実行時間` で頭打ちになる
        let out = admit(
            &[unreserved(0, expected_rps * 10.0, duration)],
            DEFAULT_ACCOUNT_CONCURRENCY,
        )
        .unwrap();
        let a = of(&out, 0);
        assert!(
            close_rel(a.admitted_rps, expected_rps),
            "実行時間{duration}秒の上限が {} rps（期待 {expected_rps} rps）",
            a.admitted_rps
        );
        assert!(
            close(a.in_flight, f64::from(DEFAULT_ACCOUNT_CONCURRENCY)),
            "枠を使い切っていない: {a:?}"
        );
    }
}

#[test]
fn a_45ms_function_is_not_throttled_at_realistic_game_rates() {
    // 盤面に出てくる需要（数百〜数千rps）では上限に当たらない（docs/19 §9）
    for rps in [100.0, 1_000.0, 10_000.0, 20_000.0] {
        let out = admit(&[unreserved(0, rps, 0.045)], DEFAULT_ACCOUNT_CONCURRENCY).unwrap();
        assert_eq!(
            of(&out, 0).throttled_rps,
            0.0,
            "{rps}rps で弾かれた（45msなら約22,000rpsまで通るはず）: {out:?}"
        );
    }
}

// =============================================================================
// 予約と未予約の関係
// =============================================================================

#[test]
fn a_reservation_takes_the_pool_away_from_the_others() {
    // 予約は他から取り置く（docs/19 §2）——予約を増やすと未予約が先に詰まる
    let without = admit(&[unreserved(0, 10.0, 1.0)], 10).unwrap();
    assert!(close(of(&without, 0).admitted_rps, 10.0));

    let with = admit(&[unreserved(0, 10.0, 1.0), reserved(1, 0.0, 1.0, 7)], 10).unwrap();
    // 未予約プールは 10 - 7 = 3
    assert!(close(of(&with, 0).admitted_rps, 3.0), "{with:?}");
    assert!(close(of(&with, 0).throttled_rps, 7.0));
}

#[test]
fn a_reserved_function_is_capped_by_its_own_limit() {
    let out = admit(&[reserved(0, 100.0, 1.0, 4)], 1000).unwrap();
    assert!(close(of(&out, 0).admitted_rps, 4.0), "{out:?}");
    assert!(close(of(&out, 0).throttled_rps, 96.0));
}

#[test]
fn a_reservation_of_zero_throttles_everything() {
    // 実物の「関数を止める」操作（docs/19 §2）
    let out = admit(&[reserved(0, 50.0, 1.0, 0)], 1000).unwrap();
    assert_eq!(of(&out, 0).admitted_rps, 0.0);
    assert!(close(of(&out, 0).throttled_rps, 50.0));
    assert_eq!(of(&out, 0).in_flight, 0.0);
}

#[test]
fn a_reserved_function_does_not_touch_the_pool() {
    // 予約済みが混ざっても、未予約の取り分は未予約どうしのスロット需要比で決まる
    let out = admit(
        &[
            unreserved(0, 6.0, 1.0),
            unreserved(1, 2.0, 1.0),
            reserved(2, 100.0, 1.0, 2),
        ],
        10,
    )
    .unwrap();
    // プール = 10 - 2 = 8、需要 6:2 なので全部通る
    assert!(close(of(&out, 0).admitted_rps, 6.0), "{out:?}");
    assert!(close(of(&out, 1).admitted_rps, 2.0));
    assert!(close(of(&out, 2).admitted_rps, 2.0));
}

#[test]
fn the_limit_is_never_exceeded() {
    // docs/19 §6 の受入条件。予約済みは個別上限を超えない
    let out = admit(&[reserved(0, 1000.0, 10.0, 3)], 1000).unwrap();
    assert!(of(&out, 0).in_flight <= 3.0 + 1e-9, "{out:?}");
}

#[test]
fn the_unreserved_pool_is_never_exceeded_in_total() {
    // 未予約は個別上限が無いので、合計で見る（docs/19 §6）
    let out = admit(
        &[
            unreserved(0, 100.0, 10.0),
            unreserved(1, 100.0, 10.0),
            unreserved(2, 100.0, 10.0),
        ],
        5,
    )
    .unwrap();
    let total: f64 = out.iter().map(|a| a.in_flight).sum();
    assert!(total <= 5.0 + 1e-9, "合計 {total}: {out:?}");
}

// =============================================================================
// 入力の契約
// =============================================================================
//
// 0秒の実行や重複した `NodeId` は黙って別の意味になるので、検査で弾く。

#[test]
fn a_zero_duration_is_refused() {
    // 0秒の実行は並行実行モデルで意味が定まらない——占めるスロットが
    // `rps × 0 = 0` になり、いくら流しても枠を食わない関数ができる。推測で進めない
    assert_eq!(
        admit(&[unreserved(0, 0.0, 0.0)], 1000),
        Err(ConcurrencyError::InvalidDuration {
            id: NodeId(0),
            value: 0.0
        })
    );
}

#[test]
fn a_zero_duration_with_demand_is_refused_too() {
    // 到着0でしか試していないと、需要があるときの矛盾に気付けない
    assert!(
        admit(&[unreserved(0, 7.0, 0.0)], 1000).is_err(),
        "到着があるのに0秒を通した"
    );
}

#[test]
fn a_negative_or_infinite_duration_is_refused() {
    // `∞` は `0 × ∞` から `NaN` を作る
    for bad in [-1.0, f64::INFINITY, f64::NAN] {
        assert!(
            admit(&[unreserved(0, 1.0, bad)], 1000).is_err(),
            "duration={bad} を通した"
        );
    }
}

#[test]
fn a_bad_arrival_is_refused() {
    // `NaN` を1つ通すと全部の配分が `NaN` になり、負を通すと保存則が破れる（`-1 = 0 + 0`）。
    // `NaN != NaN` なので種別だけを見る
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.001] {
        let err = admit(&[unreserved(0, bad, 1.0)], 1000).unwrap_err();
        assert!(
            matches!(err, ConcurrencyError::InvalidArrival { id, .. } if id == NodeId(0)),
            "到着={bad} を通した: {err:?}"
        );
    }
    // 0 は正当（需要が無いだけ）
    assert!(admit(&[unreserved(0, 0.0, 1.0)], 1000).is_ok());
}

#[test]
fn a_duplicate_node_is_refused() {
    // どちらの需要を使うか決まらない
    assert_eq!(
        admit(&[unreserved(3, 1.0, 1.0), unreserved(3, 2.0, 1.0)], 1000),
        Err(ConcurrencyError::DuplicateNode { id: NodeId(3) })
    );
}

#[test]
fn nothing_is_computed_when_an_input_is_bad() {
    // 先に全部検査する——1件でも壊れていたら、他の結果も返さない
    assert!(
        admit(&[unreserved(0, 5.0, 1.0), unreserved(1, 5.0, 0.0)], 1000).is_err(),
        "壊れた入力が混ざっているのに結果を返した"
    );
}

// =============================================================================
// 構成の検査
// =============================================================================

#[test]
fn reserving_more_than_the_account_is_refused() {
    // 実物でも作れない構成（docs/19 §2）
    let limits = [
        ConcurrencyLimit::Reserved(600),
        ConcurrencyLimit::Reserved(500),
    ];
    assert_eq!(
        validate_reservations(limits, 1000),
        Err(ConcurrencyError::ReservedExceedsAccount {
            reserved: 1100,
            account: 1000
        })
    );
    assert!(
        validate_reservations(limits, 1100).is_ok(),
        "ちょうどは通る"
    );
    // 左パネルに出る。VPC や Subnet の枠と読み違えない言い方にする
    assert_eq!(
        validate_reservations(limits, 1000).unwrap_err().to_string(),
        "予約した同時実行数の合計（1100）が、この地域の同時実行数の上限（1000）を超えています"
    );
}

#[test]
fn the_pool_never_goes_negative() {
    // 公開関数を直に使う呼び側へ負の枠を漏らさない
    let over = [
        ConcurrencyLimit::Reserved(60),
        ConcurrencyLimit::Reserved(50),
    ];
    assert_eq!(
        unreserved_pool(over.map(Allocation::reserved_only), 10),
        0.0,
        "負の枠を返した"
    );
    assert_eq!(
        unreserved_pool(over.map(Allocation::reserved_only), 110),
        0.0,
        "ちょうどは0"
    );
    assert_eq!(
        unreserved_pool(over.map(Allocation::reserved_only), 130),
        20.0
    );
}

#[test]
fn an_unreserved_function_does_not_count_against_the_account() {
    let limits = [
        ConcurrencyLimit::Unreserved,
        ConcurrencyLimit::Unreserved,
        ConcurrencyLimit::Reserved(10),
    ];
    assert!(validate_reservations(limits, 10).is_ok());
    assert!(close(
        unreserved_pool(limits.map(Allocation::reserved_only), 10),
        0.0
    ));
    assert!(close(
        unreserved_pool(limits.map(Allocation::reserved_only), 30),
        20.0
    ));
}

#[test]
fn an_over_reserved_board_still_does_not_panic() {
    // 検査を通さずに走らせても落ちない（プールは 0 で下限）
    let out = admit(&[unreserved(0, 5.0, 1.0), reserved(1, 5.0, 1.0, 100)], 10).unwrap();
    assert_eq!(of(&out, 0).admitted_rps, 0.0, "溢れた枠で受け付けている");
}

// =============================================================================
// 既定値
// =============================================================================

#[test]
fn the_default_account_limit_is_the_real_one() {
    // ゲームの都合で絞った数を、実物の数だと誤解させない（docs/19 §9）
    assert_eq!(DEFAULT_ACCOUNT_CONCURRENCY, 1000);
}

#[test]
fn the_default_limit_does_not_throttle_a_small_board() {
    // 旧ミッションは従来どおり動く（docs/19 §9）
    let arrivals: Vec<Arrival> = (0..9).map(|i| unreserved(i, 50.0, 0.2)).collect();
    for a in admit(&arrivals, DEFAULT_ACCOUNT_CONCURRENCY).unwrap() {
        assert_eq!(a.throttled_rps, 0.0, "既定の枠で弾かれた: {a:?}");
    }
}
