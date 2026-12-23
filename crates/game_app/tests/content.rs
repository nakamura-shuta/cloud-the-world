//! コンテンツ層の適合テスト（C2-8）: 1ファイル1ミッションのディレクトリ走査が
//! docs/06 §2・§6 どおりに動くかを検査する。
//!
//! 注1: 環境変数は触らない。走査する場所は `discover_missions_in` へ引数で渡す
//!     （このファイルは `structure` に束ねられ、ほかの試験と同じプロセスで並列に走る）。
//! 注2: 実アセットは書き換えない。一時ディレクトリへ複製し、Drop ガードで必ず後始末する。

use game_app::content::{discover_missions_in, load_mission};
use sim_core::Catalog;

/// パニックや早期returnでも必ず消える一時アセットルート。
struct TempAssets(std::path::PathBuf);

impl TempAssets {
    /// 実アセットを一時ディレクトリへ複製する（元は読むだけ）。
    fn clone_from(repo_root: &std::path::Path) -> Self {
        let unique = format!(
            "cloud_the_world_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(unique);
        let assets = root.join("assets");
        std::fs::create_dir_all(assets.join("missions")).expect("create temp assets");
        std::fs::copy(
            repo_root.join("assets/catalog.ron"),
            assets.join("catalog.ron"),
        )
        .expect("copy catalog");
        for entry in std::fs::read_dir(repo_root.join("assets/missions"))
            .expect("missions dir")
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("ron") {
                std::fs::copy(
                    &path,
                    assets.join("missions").join(path.file_name().unwrap()),
                )
                .expect("copy mission");
            }
        }
        Self(root)
    }

    fn missions_dir(&self) -> std::path::PathBuf {
        self.0.join("assets/missions")
    }
}

impl Drop for TempAssets {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn mission_discovery_follows_the_data_driven_contract() {
    let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root");
    let temp = TempAssets::clone_from(&repo_root);

    let catalog_src =
        std::fs::read_to_string(temp.0.join("assets/catalog.ron")).expect("catalog.ron");
    let catalog = Catalog::from_ron(&catalog_src).expect("カタログが検証を通ること");

    let index = discover_missions_in(&temp.missions_dir(), &catalog);

    // 1) 置いてあるRONがすべて発見されること（中央リストに追記する必要がない）
    let ron_count = std::fs::read_dir(temp.missions_dir())
        .expect("missions dir")
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("ron"))
        .count();
    assert_eq!(
        index.len(),
        ron_count,
        "assets/missions/*.ron がすべて一覧に載ること（実際: {}件 / ファイル {}件）",
        index.len(),
        ron_count
    );
    assert!(ron_count >= 5, "既存の5ミッションが存在すること");

    // 2) 並び順は (chapter, order, ファイル名) で決定的であること
    let keys: Vec<(u32, u32, Option<std::path::PathBuf>)> = index
        .iter()
        .map(|e| (e.chapter, e.order, e.path.clone()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "(chapter, order, path) 順に並んでいること");

    // 3) 目次から本体を読み直せること（選択のたびに読むのでRON編集が即反映される）
    for entry in &index {
        let m = load_mission(entry, &catalog);
        assert_eq!(m.id, entry.id, "目次と本体のidが一致すること");
        m.validate_against(&catalog)
            .unwrap_or_else(|e| panic!("{}: カタログ整合性 {e}", entry.id));
    }

    // 4) 壊れたファイルは一覧から除外されるが、他のミッションは巻き添えにしないこと
    std::fs::write(
        temp.missions_dir().join("zz_broken_test.ron"),
        "( this is not valid ron",
    )
    .expect("write broken");
    let with_broken = discover_missions_in(&temp.missions_dir(), &catalog);
    assert_eq!(
        with_broken.len(),
        index.len(),
        "壊れたファイルは除外され、他は残ること"
    );

    // 5) ファイルを1本置けば一覧が増えること（＝中央レジストリ不要の契約）
    let added = std::fs::read_to_string(temp.missions_dir().join("mission01.ron"))
        .expect("read")
        .replace("m01_night_shop", "zz_added_test");
    std::fs::write(temp.missions_dir().join("zz_added_test.ron"), added).expect("write added");
    let with_added = discover_missions_in(&temp.missions_dir(), &catalog);
    assert_eq!(
        with_added.len(),
        index.len() + 1,
        "RONを1本置くだけで一覧に増えること"
    );
}

/// 出荷しているミッションは、初期構成のノードが1つ残らず座標を持つ（docs/59 §16.4）。
///
/// 列の表（`play::project::initial::COLUMNS`）は `Role` の網羅ではないので、列の無い Role を
/// 初期構成に書いたミッションを足すと、そのノードは座標が無く描かれない。単体試験は
/// 1本しか見ないので、`assets/` を歩いて全ミッションで見る。
#[test]
fn every_shipped_mission_gives_each_node_a_cell() {
    let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root");
    // 実物のカタログで見る——埋め込み版に無いサービスは `role_of` が `None` になり、
    // 「列が無い」と区別が付かない
    let catalog = Catalog::from_ron(
        &std::fs::read_to_string(repo_root.join("assets/catalog.ron")).expect("catalog.ron"),
    )
    .expect("catalog.ron が読める");

    let mut paths = vec![repo_root.join("assets/sandbox.ron")];
    for entry in std::fs::read_dir(repo_root.join("assets/missions")).expect("missions dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "ron") {
            paths.push(path);
        }
    }
    paths.sort();
    // 0件で緑にしない——歩けていないだけで通る
    assert!(paths.len() >= 3, "前提: シナリオを歩けている: {paths:?}");

    for path in paths {
        let src = std::fs::read_to_string(&path).expect("read");
        let mission = sim_core::Mission::from_ron(&src)
            .unwrap_or_else(|e| panic!("{}: 読めない {e}", path.display()));
        let design = game_app::play::project::initial::InitialDesign::build(
            mission,
            &catalog,
            // 見るのは列の配置だけ（種まきの有無は関係しない）
            game_app::content::PlaySource::Mission,
        );
        let missing: Vec<_> = design
            .city
            .graph
            .nodes()
            .iter()
            .filter(|n| !design.city.pos.contains_key(&n.id))
            .map(|n| n.service.service.clone())
            .collect();
        assert!(
            missing.is_empty(),
            "⚠️ **{}: 座標を持たないノードが在る**——\
             `play::project::initial::COLUMNS` にその Role の列を足すこと: {missing:?}",
            path.display()
        );
    }
}

/// 初期ノードも CFn 正本を持つこと（2026-09-01・docs/20 §1.8 の改訂）。
///
/// 抜けると、正本を持たない初期ノードと持つ建物が同じ盤面に並び、書き出すと初期構成が
/// 丸ごと消える。`seed_initial` は主リソースを引けないノードを黙って飛ばすので、
/// 出荷中の全シナリオを歩いて見る。
#[test]
fn every_shipped_mission_authors_every_initial_node() {
    let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root");
    let catalog = Catalog::from_ron(
        &std::fs::read_to_string(repo_root.join("assets/catalog.ron")).expect("catalog.ron"),
    )
    .expect("catalog.ron が読める");

    let mut paths = vec![repo_root.join("assets/sandbox.ron")];
    for entry in std::fs::read_dir(repo_root.join("assets/missions")).expect("missions dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "ron") {
            paths.push(path);
        }
    }
    paths.sort();
    assert!(paths.len() >= 3, "前提: シナリオを歩けている: {paths:?}");

    // 1件も見ずに緑にしない——全シナリオ合計のノード数を数えて出す
    let mut seen_nodes = 0usize;
    for path in paths {
        let src = std::fs::read_to_string(&path).expect("read");
        let mission = sim_core::Mission::from_ron(&src)
            .unwrap_or_else(|e| panic!("{}: 読めない {e}", path.display()));
        let design = game_app::play::project::initial::InitialDesign::build(
            mission,
            &catalog,
            game_app::content::PlaySource::Mission,
        );
        let doc = design.document.as_ref();
        for node in design.city.graph.nodes() {
            seen_nodes += 1;
            let bound = design.bindings.resources_of(node.id);
            assert!(
                !bound.is_empty(),
                "⚠️ **{}: ノード {:?}（{}）が正本と結ばれていない**——\
                 `iac::author::seed_initial` が通せなかった",
                path.display(),
                node.id,
                node.service.service
            );
            for id in bound {
                assert!(
                    doc.is_some_and(|d| d.resources.get(id).is_some()),
                    "⚠️ **{}: 結んだ論理ID {id:?} が正本に無い**",
                    path.display()
                );
            }
        }
    }
    assert!(
        seen_nodes >= 17,
        "⚠️ **初期ノードを数え落としている**（出荷5本で17件・2026-09-01 実測）: {seen_nodes}"
    );
}
