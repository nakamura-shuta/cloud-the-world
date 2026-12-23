//! 層と依存の番人（docs/23 §4.2.2a）: クレート／レイヤ間の依存の向き・公開範囲・モジュール構成。
//!
//! `production_sources()` で全体を走るかどうかは分類の根拠にしない（2026-08-27 利用者指摘）。
//! 見るのは守っている境界——`only_the_project_module_authors_the_document`・
//! `only_the_project_writes_the_demand_region` は設計更新の境界なので `project`、
//! `iac_core_does_not_leak_into_sim_core` はクレート間の依存の向きなのでここ。

use super::helpers::{code_only, crate_src, layer_code, repo_root};

/// B3 実施条件2: sim_core と assets は複製せず、リポジトリ唯一の正本を参照すること。
#[test]
fn no_duplicated_sources_of_truth() {
    let root = repo_root();
    assert!(root.join("assets").is_dir(), "assets の正本が無い");
    assert!(
        !crate_src().join("assets").exists()
            && !crate_src().parent().unwrap().join("assets").exists(),
        "assets がクレート内に複製されている（正本はリポジトリルートの assets/）"
    );
    assert!(
        !crate_src().parent().unwrap().join("sim_core").exists(),
        "sim_core がクレート内に複製されている（正本は crates/sim_core）"
    );
}
/// `Cargo.toml` の `[dependencies]` に書かれたクレート名（`[dev-dependencies]` は含めない）。
fn runtime_deps(manifest_rel: &str) -> Vec<String> {
    let text = std::fs::read_to_string(repo_root().join(manifest_rel))
        .unwrap_or_else(|e| panic!("{manifest_rel} が読めない: {e}"));
    let mut inside = false;
    let mut deps = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            // `[dev-dependencies]` や `[package]` に入った時点で抜ける
            inside = line == "[dependencies]";
            continue;
        }
        if !inside || line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some((name, _)) = line.split_once('=') {
            deps.push(name.trim().trim_matches('"').to_string());
        }
    }
    deps
}
/// 依存の向き（docs/18 §2）: `sim_core` は「ルール・数値・判定」の層で、AWS 固有の概念を知らない。
/// `iac_core`（CFn の値の器）へ依存すると境界が意味の上で崩れる。永続の約束は片方向だけで、
/// 逆向き（`iac_core` → `sim_core`）は B3 の `NodeBinding` が使う。
#[test]
fn iac_core_does_not_leak_into_sim_core() {
    let members = std::fs::read_to_string(repo_root().join("Cargo.toml")).expect("workspace");
    assert!(
        members.contains("crates/iac_core"),
        "iac_core がワークスペースの members に無い（テストもclippyも走らない）"
    );

    let sim = runtime_deps("crates/sim_core/Cargo.toml");
    assert!(
        !sim.iter().any(|d| d == "iac_core"),
        "sim_core が iac_core に依存している。**この向きは永続的に禁止**（docs/18 §2）"
    );

    let iac = runtime_deps("crates/iac_core/Cargo.toml");
    // 順方向は B3 から在ってよい（`NodeBinding` が `NodeId` を持つ）。消えていたらそれも知りたい
    assert!(
        iac.iter().any(|d| d == "sim_core"),
        "iac_core が sim_core に依存していない。B3 の NodeBinding は NodeId を持つはず"
    );
    assert!(
        !iac.iter().any(|d| d == "serde_json"),
        "iac_core が serde_json を本体の依存に持っている。\
         JSONの読み書きはgame層の仕事（docs/18 §2）。テスト用なら [dev-dependencies] へ"
    );
}
/// `board` は `iac` も `play` も読まない（docs/42 §4.4）。
///
/// かつて `BoardWrite::apply_board` が `iac::build::Board` を受け、`iac → board → iac` の輪ができていた
/// （`iac → play` が0でも、輪が在れば一方向の境界ではない）。`board` に在るのは盤面の決まりと形だけで、
/// `sim_core` / `iac_core` / `std` で足りる。
#[test]
fn the_board_layer_reads_neither_iac_nor_play() {
    // サブディレクトリも辿る（`layer_code`）——直下だけ見ると `board/foo/bar.rs` を素通しする
    let mut offenders = Vec::new();
    for (name, n, line) in layer_code("board") {
        // `iac_core` は別（ドメインのクレート）——`crate::iac` だけを見る
        let reaches_up = line.contains("crate::iac") || line.contains("crate::play");
        // Bevy / egui も読まない（`board` は起動しなくても試せる）
        let reaches_ui = ["bevy::", "bevy_egui", "egui::"]
            .iter()
            .any(|u| line.contains(u));
        if reaches_up || reaches_ui {
            offenders.push(format!("{name}:{n} {}", line.trim()));
        }
    }
    assert!(
        offenders.is_empty(),
        "⚠️ **`board` が上の層を読んでいる**（docs/42 §4.4 の一方向の境界）:\n{}",
        offenders.join("\n")
    );
}
/// 盤面の設計状態に「見せ方」を戻さない（docs/59 §16.3・§17.4）。
///
/// `CityGraph` は保存される4つ（`graph` / `pos` / `change_count` / `default_region`）と一致すること。
/// `shown` / `display` を戻すと、設計状態を丸ごと置き換える Reset が UI 状態を巻き込む（手順4 を一度
/// 取り下げた理由）。数ではなくフィールド名を見る——数だけだと、1つ消して1つ足した入れ替えを見逃す。
#[test]
fn the_board_design_state_carries_no_way_of_showing_it() {
    // `crate_src()` で解く（相対パスを直書きしない。理由は `every_guard_resolves_its_own_path`）
    let at = crate_src().join("play/design/city.rs");
    let src =
        std::fs::read_to_string(&at).unwrap_or_else(|e| panic!("{} を読めない: {e}", at.display()));
    let body = src
        .split_once("pub struct CityGraph {")
        .expect("`CityGraph` の定義が無い")
        .1
        .split_once("\n}")
        .expect("定義が閉じていない")
        .0;
    let fields: Vec<&str> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pub "))
        .filter_map(|l| l.split(':').next())
        .collect();
    assert_eq!(
        fields,
        ["graph", "pos", "change_count", "default_region"],
        "⚠️ **`CityGraph` の中身が保存される4つと食い違っている**——\n\
         見せ方（`shown` / `display`）は `board_view::BoardProjection` へ置くこと。\n\
         設計状態を増やすなら `SandboxSave` の形も一緒に決めること（docs/59 §17.4）"
    );
}
/// `iac` は「いま何を映しているか」を読まない（docs/59 §17.4）。
///
/// `BoardProjection` は画面の見方から作られるので、正本を組み立てる側が読むと、置けるかどうかが
/// 「いまどの地面を見ているか」で変わる。`BoardProjection::node_at` が射影を通すのは掴む・選ぶ用で、
/// 占有判定は `Board::occupied_in` を通る。
#[test]
fn the_iac_layer_does_not_read_what_the_screen_is_showing() {
    let offenders: Vec<String> = layer_code("iac")
        .into_iter()
        .filter(|(_, _, line)| {
            line.contains("BoardProjection")
                || line.contains(".display_pos(")
                || line.contains(".is_shown(")
        })
        .map(|(name, n, line)| format!("{name}:{n} {}", line.trim()))
        .collect();
    assert!(
        offenders.is_empty(),
        "⚠️ **`iac` が画面の射影を読んでいる**——\n\
         置けるかどうかが「いまどの地面を見ているか」に依るようになる:\n{}",
        offenders.join("\n")
    );
}
/// `iac` は `play` を読まない（docs/42 §段4・完了条件）。
///
/// 正本の導出がプレイ表示・操作の側へ依存すると、`play → iac` と輪になる。実コードの依存は 0
/// （docs/42 §4.3・段4b）で、`iac` が盤面へ求めることは `board::ops::BoardWrite` の trait 越しに受ける。
/// doc コメントの中の参照は依存ではない（型も名前も引かない）ので数えない。
#[test]
fn the_iac_layer_does_not_reach_into_play() {
    // コード行だけ・サブディレクトリも辿る（`layer_code`）
    let offenders: Vec<String> = layer_code("iac")
        .into_iter()
        .filter(|(_, _, line)| line.contains("crate::play::"))
        .map(|(name, n, line)| format!("{name}:{n} {}", line.trim()))
        .collect();
    assert!(
        offenders.is_empty(),
        "⚠️ **`iac` が `play` を読んでいる**（docs/42 §段4 の完了条件）——\n\
         盤面へ書きたいなら `board::ops::BoardWrite` を通すこと:\n{}",
        offenders.join("\n")
    );
}

/// 番人は自分でパスを解く（docs/23 §5.5・2026-09-10）。
///
/// 番人はバイナリを直接起動して変異を試す（Skill `rust-build-test` §5）ので、相対パスを直書きすると
/// workspace 直下から叩いたときに「読めない」で落ちる。`cargo test` 経由（cwd ＝ パッケージ根）では
/// 通るので、確認の道具が環境で嘘の結果を返す形になる（docs/23 §1 の着手基準(a)）。
/// 解くのは [`crate_src`] / [`repo_root`] などの helper の仕事。
#[test]
fn every_guard_resolves_its_own_path() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/architecture");
    let mut raw: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("tests/architecture が読めない") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("番人のソースが読めない");
        // コメントを落としてから探す——この番人の説明文そのものが引っかかった。
        // 探すのは開き括弧の直後が文字列リテラルの形（helper を通せば括弧の次は識別子になる）
        for (i, line) in code_only(&src).lines().enumerate() {
            if line.contains(&format!("read_to_string({}", '"')) {
                raw.push(format!("{}:{}: {}", path.display(), i + 1, line.trim()));
            }
        }
    }
    assert!(
        raw.is_empty(),
        "⛔ **番人が相対パスを直書きしている**——**workspace 直下から叩くと誤った赤になる**\
         （docs/23 §5.5）。✅ **`crate_src()` / `repo_root()` で解くこと**: {raw:#?}"
    );
}
