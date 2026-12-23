//! シムの番人（docs/23 §4.2.2a）: シムの生成・走行・同期・射影。
//! シムの値を画面へどう出すかは `ui`、設計状態の更新は `project`。
//!
//! 「シム」の語を含むだけの番人はここに置かない——`the_word_sim_never_reaches_the_screen` は画面の語彙
//! なので `ui`、`no_production_system_takes_the_raw_design_state` は設計更新の入口なので `project`。

use super::helpers::{
    brace_body, code_only, crate_src, function_body, play_code, project_src, restore_sandbox_body,
    test_mod_at, visit_rs,
};

use std::path::PathBuf;

/// 分離原則（03 §1）: ルール・数値は sim_core とデータが正。ゲーム層でシムの数値を再計算しない。
/// 完全な検出は不可能だが、代表的な漏れ（容量・料金の再計算）は文字列で検出できる。
#[test]
fn game_layer_does_not_reimplement_sim_rules() {
    // 容量・料金・ヒット率をゲーム層で「計算」していないか。表示のための参照は許容するため、
    // 演算子と併用された場合のみを疑わしいとみなす。
    // コメントと試験は見ない（説明に `capacity_rps *` と書いて鳴らない）。空白を詰めて探す
    // （`capacity_rps*2.0` のように空白が無い書き方も拾う・docs/71 R3-3）
    let suspicious = [
        "capacity_rps*",
        "capacity_rps/",
        "cost_per_hour_usd*",
        "hit_ratio*",
    ];
    let mut hits = Vec::new();
    let mut files = 0;
    visit_rs(&crate_src(), &mut |path, text| {
        files += 1;
        let code: String = code_only(&text[..test_mod_at(text)])
            .split_whitespace()
            .collect();
        for pat in suspicious {
            if code.contains(pat) {
                hits.push(format!("{}: `{pat}`", path.display()));
            }
        }
    });
    assert!(files > 60, "game_app/src を歩けていない（{files}）");
    assert!(
        hits.is_empty(),
        "ゲーム層でシムの数値計算をしている疑い（ルールはsim_coreが正）:\n  {}",
        hits.join("\n  ")
    );
}
/// ポーズ同期は1本・入力の遮断も1本（`src/dialogs.rs`）。
///
/// 窓ごとに同期と「開く前の一時停止状態」を持つと、後から閉じたほうが古い状態へ戻す。
/// 遷移そのものは `tests/dialogs.rs` が見るが、本番がその遷移を通っているかはソースでしか固定できない
/// （純関数はあるが本番が呼んでいない、の形）。
#[test]
fn the_pause_sync_is_one_system_over_one_front_window() {
    // --- 本番のシステムが、試している遷移を呼んでいること ---
    let src = std::fs::read_to_string(crate_src().join("dialogs.rs")).expect("dialogs.rs");
    let at = src
        .find("pub fn sync_pause_with_dialog(")
        .expect("ポーズ同期のシステムが無い——番人が対象を見失っている");
    let open = at + src[at..].find('{').expect("本体が無い");
    let body = brace_body(&src[open..]);
    assert!(
        body.contains("dialog.sync_pause(&mut sim.paused)"),
        "本番のシステムが `sync_pause` を通っていない（試している遷移と別物になる）"
    );

    // --- 登録は1本だけ。窓ごとの同期が生き返っていないこと ---
    let screens =
        std::fs::read_to_string(crate_src().join("screens/mod.rs")).expect("screens/mod.rs");
    assert!(
        screens.contains("crate::dialogs::sync_pause_with_dialog"),
        "ポーズ同期が登録されていない——窓を開いてもシムが止まらない"
    );
    for gone in [
        "settings::sync_pause_with_dialog",
        "ui::windows::file::sync_pause_with_dialog",
    ] {
        assert!(
            !screens.contains(gone),
            "窓ごとのポーズ同期が復活している（{gone}）——\
             切り替えて閉じると古いポーズ状態へ戻す"
        );
    }

    // --- 入力遮断も1つの条件。窓ごとに並べると足したとき書き忘れる ---
    let play = std::fs::read_to_string(crate_src().join("play/mod.rs")).expect("play/mod.rs");
    assert!(
        play.contains("not(crate::dialogs::dialog_blocks_input)"),
        "窓が出ている間の入力遮断が無い——保存しようとしている盤面が背後で変わる"
    );
}
/// 書き出しは上書きにもシム入力にも触らない（docs/25 §3）。
///
/// 上書きから `InstanceType` を逆生成すると、利用者が書いていない CFn 値がテンプレートに生える
/// （docs/22 §4.2 規則2）。器を分けてある（`SimOverrides` は `IaCState` の外）ので、触っていないことを
/// ソースで言える。値の側は `tests/sim_overrides.rs` が見る——両方要る（ここが通っても、書き出しが
/// 盤面の `variant` を読み始めれば値は変わる）。
#[test]
fn the_export_never_reads_the_simulation_inputs() {
    let export = std::fs::read_to_string(crate_src().join("iac/export.rs")).expect("iac/export.rs");
    for forbidden in [
        "SimOverrides",
        "sim_overrides",
        "overrides",
        "traffic",
        "TrafficSource",
    ] {
        assert!(
            !export.contains(forbidden),
            "書き出しが `{forbidden}` を読んでいる（シムの入力が正本へ漏れる）"
        );
    }
    // 器が分かれていること——同じ器に入れると、上の検査は意味を失う
    let iac_ui = std::fs::read_to_string(crate_src().join("play/design/document.rs"))
        .expect("play/design/document.rs");
    let at = iac_ui
        .find("pub struct IaCState {")
        .expect("正本の器が無い——番人が対象を見失っている");
    let open = at + iac_ui[at..].find('{').expect("本体が無い");
    assert!(
        !brace_body(&iac_ui[open..]).contains("SimOverrides"),
        "上書きが正本の器（`IaCState`）に入っている（docs/25 §3 の分離が崩れる）"
    );
}
/// 復元でも同じ射影を通ること。
///
/// セーブは `reserved_concurrency` を持たない（正本と2箇所にすると片方が古くなる）ので、戻した正本から
/// 射影し直す。かつて復元だけ入口が無く、`ReservedConcurrentExecutions: 0` を取り込んで出入りすると
/// 未予約へ戻っていた。報告（`reservations`）も作り直す——盤面だけ直すと「シムに効いていません」の
/// 表示が消えたままになる。
#[test]
fn the_restore_projects_the_reserved_concurrency_onto_the_board() {
    let src = project_src();
    let body = restore_sandbox_body(&src);
    assert!(
        body.contains("projection::apply_document_to_board("),
        "復元した盤面へ並行実行の上限が届かない（出入りしただけで設定が消える）"
    );
    assert!(
        body.contains("iac.reservations ="),
        "復元で射影の報告を作り直していない（効いていない設定の表示が消えたままになる）"
    );
}
/// 構成エラーのまま走らせないこと（docs/19 §2・手順3）。
///
/// 予約合計がアカウント枠を超えているのは丸めて収める話ではないので、
/// tick を進める前に止める。
#[test]
fn the_run_stops_on_a_configuration_problem() {
    let src = std::fs::read_to_string(crate_src().join("play/simulation/run.rs"))
        .expect("play/simulation/run.rs");
    assert!(
        src.contains("reservation_problems()"),
        "予約合計の超過を見ずに走らせている"
    );
    let check = src
        .find("reservation_problems()")
        .expect("reservation_problems が無い");
    let tick = src.find("self.sim.tick()").expect("tick が無い");
    assert!(check < tick, "tick を回した後に構成エラーを見ている");
    // 上部バーは `panels/top_bar.rs`——どのファイルに在るかではなく画面に在るかを見る
    assert!(
        play_code().contains("config_problems"),
        "止まった理由が画面に出ない"
    );
}
/// 台数の射影は、正本→盤面の入口すべてを通る（docs/43 段2）。
///
/// `apply_document_to_board`（編集・復元）と `build_board`（取り込み）は別経路で、後者は `variant` を
/// 射影し直さないので前者を呼べない。片方に足し忘れると「取り込んだ直後だけ台数が効かない」になる。
#[test]
fn the_unit_projection_runs_on_every_path_from_the_source_to_the_board() {
    for (file, entry) in [
        ("iac/projection.rs", "apply_document_to_board"),
        ("iac/build.rs", "build_board"),
    ] {
        let src = code_only(&std::fs::read_to_string(crate_src().join(file)).expect(file));
        let at = src
            .find(&format!("fn {entry}"))
            .unwrap_or_else(|| panic!("{file}: {entry} が無い"));
        // その関数の本体だけを見る（ファイルのどこかに在るだけでは通さない）
        let body = &src[at..];
        let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
        assert!(
            body[..end].contains("apply_elastic("),
            "⚠️ **{entry} が台数の射影を呼んでいない**——\
             この経路で取り込んだ盤面だけ、正本の MinSize/MaxSize が効かなくなる"
        );
    }
}
/// 入口かどうかは、Role より先にサービスへ訊く（docs/46 §10・段1）。
///
/// `Role::Cache` を使うこと自体は禁じない（課金の基準・絵の大きさ・接続規則は Role で決まってよい）。
/// 禁じるのは「Role を先に見て入口を決める」形。字の有無ではなく位置で見る——`traffic_support` には
/// 網羅のための `Role::Cache |` の腕が残るが、それは `accepts_traffic` が false を返した後で、判断していない。
#[test]
fn the_entrance_is_decided_by_the_service_before_the_role() {
    let src = code_only(
        &std::fs::read_to_string(crate_src().join("play/ui/sim_section.rs"))
            .expect("play/ui/sim_section.rs"),
    );
    let at = src
        .find("fn traffic_support")
        .expect("traffic_support が無い");
    let body = &src[at..];
    let end = body.find("\n}\n").map_or(body.len(), |e| e + 3);
    let body = &body[..end];
    let asks_service = body
        .find("accepts_traffic(")
        .expect("⚠️ **サービスへ訊いていない**——Role だけで入口を決めている");
    let first_role = body
        .find("Role::")
        .expect("Role の分岐が消えている（理由の文言まで畳んだ？）");
    assert!(
        asks_service < first_role,
        "⚠️ **Role を先に見ている**——サービスが「入口ではない」と言っても、\n\
         Role が Cache なら入口になってしまう（docs/46 §10）"
    );
}
/// 本番コードは `Simulation` を Plan 経由でしか作らない（docs/59 §16 手順2）。
///
/// 生成の入口が増えると、compile（overrides の畳み込み）を `SimulationPlan` へ寄せたとき、
/// 直呼びの経路だけ古い入力で走る。試験は対象外（`test_mod_at` で落とす。docs/59 §15.5）。
/// `crates/*/src` を全部歩き、`sim_core` の1回（Plan から Session を作る唯一の場所）だけ通す。
#[test]
fn production_code_builds_a_simulation_only_through_the_plan() {
    fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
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
                let end = test_mod_at(&text);
                // 注記は呼び出しではない——doc に `SimulationPlan::new(` と書いただけで鳴ったので `code_only` を通す
                out.push((p.display().to_string(), code_only(&text[..end])));
            }
        }
    }
    // `crates/*/src` を全部歩く——`game_app/src` だけだと、クレートを新設したときに見逃す
    let crates_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/ が在る")
        .to_path_buf();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&crates_dir).expect("crates/ が読めない") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            walk(&path.join("src"), &mut files);
        }
    }
    // 0件で緑にしない——歩けていないだけで通る
    assert!(
        files.len() > 60,
        "前提: crates/*/src を歩けている（{}）",
        files.len()
    );
    // どのクレートも拾えている——1つだけ歩いても上の数は満たせる
    for krate in ["game_app", "iac_core", "sim_core"] {
        assert!(
            files.iter().any(|(p, _)| p.contains(krate)),
            "⚠️ **{krate} を歩いていない**"
        );
    }

    let calls_of = |entry: &str| -> Vec<(&String, usize)> {
        files
            .iter()
            .map(|(path, src)| (path, src.matches(entry).count()))
            .filter(|(_, n)| *n > 0)
            .collect()
    };

    // Session を作るのは `Simulation::with_inputs` ちょうど1回（`SimulationPlan::start` の中）。
    // 0箇所にはできない（Plan が Session を作る場所が要る）ので、回数と場所の両方を固定する
    let made = calls_of("Simulation::with_inputs(");
    assert_eq!(
        made.len(),
        1,
        "⚠️ **`Simulation::with_inputs` を呼ぶ本番ファイルが1つでない**\
         （`SimulationPlan::new(..).start()` を通すこと・docs/59 §16 手順2）: {made:?}"
    );
    assert_eq!(made[0].1, 1, "⚠️ **同じファイルで2回呼んでいる**: {made:?}");
    assert!(
        made[0].0.contains("sim_core"),
        "⚠️ **`Simulation::with_inputs` が sim_core の外に在る**: {made:?}"
    );

    // 本番は `Simulation::new` を呼ばない（14c 段1-A）——ジョブを `mission.jobs` の添字から解くので、
    // 撤去・追加した後の盤面では別の建物を指す。試験のための入口として残してある
    let by_index = calls_of("Simulation::new(");
    assert!(
        by_index.is_empty(),
        "⛔ **本番が添字からジョブを解いている**——**宛先は `LogicalId` から解くこと**\
         （docs/66 の決めること3）: {by_index:?}"
    );

    // 対にする——Plan の道が実際に使われている（0箇所なら上は空振り）。
    // ファイル数ではなく呼び出し回数を数える（同じファイルに2本目を足す変異が、ファイル数では通った）
    let calls: usize = files
        .iter()
        .map(|(_, src)| src.matches("SimulationPlan::new(").count())
        .sum();
    let where_: Vec<&String> = files
        .iter()
        .filter(|(_, src)| src.contains("SimulationPlan::new("))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(
        calls, 1,
        "⚠️ **Plan の入口が1本でない**（増やすなら docs/59 §16 に理由を書くこと）: {where_:?}"
    );
}

/// 見張るものは処理能力の計算に入らない（[docs/68](../../../../docs/68-cloudwatch.md) §2 ②・2026-09-09）。
///
/// `Role::Observability` は「置けるが要求の流れに乗らない」。いま乗っていないのは偶然で、
/// `sim_core::sim` は `i.role == Role::X` の絞り込みばかりで網羅 `match` が無い（docs/68 §2 ②）——
/// 絞り込みに1つ足すだけで黙って流れに乗り、コンパイラは何も言わない。だから `sim_core::sim` 配下に
/// `Observability` の語が現れないことを字で見る。字の番人は形しか見ないので、対になる振る舞い試験が
/// `sim_core/tests/watcher.rs` の `an_unconnected_watcher_changes_nothing` に在る。
#[test]
fn the_watcher_does_not_join_the_capacity() {
    let sim_dir = crate_src().join("../../sim_core/src/sim");
    let mut found: Vec<String> = Vec::new();
    visit_rs(&sim_dir, &mut |path, src| {
        // コメントは落とす——「乗せない」と書いた説明で鳴らせない
        if code_only(src).contains("Observability") {
            found.push(path.display().to_string());
        }
    });
    assert!(
        found.is_empty(),
        "⛔ **`sim_core::sim` が見張るものを処理能力へ組み込んでいる**\
         ——**`Role::Observability` は要求の流れに乗らない**（docs/68 §2 ②）。\
         **乗せるなら、まず SoW の①を書き換えること**: {found:?}"
    );
}

/// 見張るものの出来事を積むのは1箇所だけ
/// （[docs/68](../../../../docs/68-cloudwatch.md) §2 ① 論点2・§5・2026-09-09）。
///
/// 書くのは `advance_one_tick` が呼ぶ `update_watchers` の中だけ。tick の入口は1本（通常再生も時間スキップも
/// 通る）なので、そこに閉じ込めれば持ち主が構造で1つに決まる。他所から積めると、合格条件6
/// 「遷移1回につき出来事は1つ」が規律頼みになる。`take` は配るために取り出すだけで別。
#[test]
fn the_watcher_events_are_pushed_in_one_place() {
    let whole = std::fs::read_to_string(crate_src().join("play/simulation/run.rs"))
        .expect("play/simulation/run.rs");
    let src = code_only(&whole[..test_mod_at(&whole)]);

    // 本番コード全体で積む場所を数える——ファイル名で絞ると、別ファイルへ移した瞬間に空振りする
    let mut pushes: Vec<String> = Vec::new();
    visit_rs(&crate_src(), &mut |path, file| {
        for line in code_only(&file[..test_mod_at(file)]).lines() {
            if line.contains("pending_events.push(") {
                pushes.push(format!("{}: {}", path.display(), line.trim()));
            }
        }
    });
    assert_eq!(
        pushes.len(),
        1,
        "⛔ **出来事を積む場所が1箇所でない**（docs/68 §2 ① 論点2）: {pushes:#?}"
    );

    // その1箇所が `update_watchers` の中であること（`run.rs` に在るだけでは別の関数から積める）
    let body = function_body(&src, "update_watchers").expect("update_watchers が無い");
    assert!(
        body.contains("pending_events.push("),
        "⛔ **積んでいるのが `update_watchers` の中ではない**"
    );

    // `update_watchers` を呼ぶのも1箇所だけ——`advance_one_tick` の中
    let callers: Vec<&str> = src
        .lines()
        .filter(|l| l.contains("update_watchers(") && !l.contains("fn update_watchers"))
        .collect();
    assert_eq!(
        callers.len(),
        1,
        "⛔ **`update_watchers` の呼び手が1つでない**: {callers:#?}"
    );
    let tick = function_body(&src, "advance_one_tick").expect("advance_one_tick が無い");
    assert!(
        tick.contains("update_watchers("),
        "⛔ **`advance_one_tick` から呼ばれていない**——**tick の入口が持ち主である**"
    );
}

/// 監視は盤面を書き換えない（docs/68 §2 ①・§5・合格条件7・2026-09-09）——設計状態を変えるのは
/// プレイヤーだけで、破れると「自動修復まで広げない」という範囲が崩れる。
///
/// 見るのは監視の3つの経路: 遷移の検出（`update_watchers`）・見張るものを解く所（`watchers_of`）・
/// 右パネル（`play/ui/watcher.rs` / `panels/inspector/watcher.rs`）。
#[test]
fn the_watcher_never_writes_the_board() {
    let whole = std::fs::read_to_string(crate_src().join("play/simulation/run.rs"))
        .expect("play/simulation/run.rs");
    let run = code_only(&whole[..test_mod_at(&whole)]);
    let mut bodies: Vec<(&str, String)> = Vec::new();
    for name in ["update_watchers", "watchers_of"] {
        bodies.push((
            name,
            function_body(&run, name).unwrap_or_else(|| panic!("{name} が無い")),
        ));
    }
    for rel in ["play/ui/watcher.rs", "play/ui/panels/inspector/watcher.rs"] {
        let file = std::fs::read_to_string(crate_src().join(rel)).expect(rel);
        bodies.push((
            // ファイル丸ごと（節は関数が複数ある）
            Box::leak(rel.to_string().into_boxed_str()),
            code_only(&file[..test_mod_at(&file)]),
        ));
    }

    // 盤面を書く道（`BoardWrite` の入口と素の書き込み）。`graph()` は読むだけなので入れない
    const WRITES: [&str; 6] = [
        "BoardWrite",
        "graph_mut(",
        "place_in(",
        "remove_node(",
        "set_gate(",
        "connect(",
    ];
    for (where_, body) in &bodies {
        for w in WRITES {
            assert!(
                !body.contains(w),
                "⛔ **監視が盤面を書き換えている**（{where_} に `{w}`）\
                 ——**設計状態を変えるのはプレイヤーだけ**である（docs/68 §2 ①）"
            );
        }
    }
}
