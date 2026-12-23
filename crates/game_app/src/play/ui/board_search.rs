//! 盤面内の検索（[docs/65](../../../../../docs/history/65-finding-things-on-the-board.md)）。
//!
//! - 索引を作らない。毎回 [`CityGraph`] ／ [`IaCState`] ／ 診断から作る
//!   ——持つと、盤面を変えたのに検索結果が古い、が起きる。
//! - 結果へ行けるかは [`Hit::place`] で返すだけで、動かすのは呼び手（docs/65 §4）。

use std::collections::BTreeMap;

use iac_core::LogicalId;
use sim_core::{Catalog, NodeId};

use crate::play::design::city::CityGraph;
use crate::play::design::document::IaCState;
use crate::play::diagnostics::{Diagnostic, Scope};

/// どこから引けたか（docs/65 §7-6）。
///
/// 出どころごとに行を分けない——同じ論理IDなら1行に畳み、ここを並べる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// 盤面の建物（サービス表示名・サービスID）
    Board,
    /// 正本のリソース（論理ID・`Description`）
    Document,
    /// 診断の文言
    Diagnostic,
}

/// その結果へ行けるか（docs/65 §4）。「選べるが動かない」を型で分け、呼び手の書き間違いを防ぐ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// 盤面に在る——切替 → 選択 → カメラ。`region` が `Some` で、いま見ている地域と違うなら
    /// 先に切り替える。
    OnBoard {
        node: NodeId,
        cell: (i32, i32),
        region: Option<String>,
    },
    /// 盤面に無い——開くだけ（盤面の選択もカメラも触らない）。
    NotOnBoard {
        /// 正本のリソース。`None` なら盤面全体の診断（`Scope::Global`）
        logical_id: Option<LogicalId>,
    },
}

/// 検索の1行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// 画面に出す見出し（サービス表示名か論理ID）
    pub title: String,
    /// 同名を区別する字（docs/65 §7-3）。論理IDが在れば必ず出す
    pub logical_id: Option<LogicalId>,
    /// どこから引けたか（畳んだぶん全部）
    pub sources: Vec<Source>,
    /// 行けるかどうか
    pub place: Place,
}

/// 照合（docs/65 §3）。大文字小文字を区別せず部分一致。それ以上の正規化はしない
/// ——全角半角・記号の吸収を始めると際限が無い。
fn matches(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_lowercase().contains(needle_lower)
}

/// 正本のリソースの `Description`（書かれていれば）。
fn description_of(state: &IaCState, id: &LogicalId) -> Option<String> {
    let res = state.resources().get(id)?;
    let bag = res.properties.as_ref()?;
    match bag.get("Description")? {
        iac_core::cfn::CfnValue::Str(s) => Some(s.clone()),
        _ => None,
    }
}

/// 探す（純関数・docs/65 §2）。空欄なら何も返さない（全件を出すと探した意味が無い）。
/// 同じ論理IDなら1行へ畳み、出どころは行の中に並べる（docs/65 §7-6）。
pub fn find(
    query: &str,
    city: &CityGraph,
    state: &IaCState,
    catalog: &Catalog,
    diagnostics: &[Diagnostic],
) -> Vec<Hit> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }

    // 論理IDを鍵に畳む。持たないものは後ろへ別に積む
    let mut by_id: BTreeMap<LogicalId, Hit> = BTreeMap::new();
    let mut global: Vec<Hit> = Vec::new();

    // --- ① 盤面の建物（サービス表示名・サービスID）---
    for node in city.graph.nodes() {
        let def = catalog.service(&node.service.service);
        let name = def
            .map(|d| d.name.as_str())
            .unwrap_or(&node.service.service);
        let ids = state.bindings.resources_of(node.id);
        let logical_id = ids.first().cloned();
        let hit_by_name = matches(name, &needle) || matches(&node.service.service, &needle);
        let hit_by_id = logical_id
            .as_ref()
            .is_some_and(|l| matches(l.as_str(), &needle));
        if !hit_by_name && !hit_by_id {
            continue;
        }
        let Some(&cell) = city.pos.get(&node.id) else {
            // 座標が無いノードは盤面に描かれていない
            continue;
        };
        let mut sources = vec![Source::Board];
        if hit_by_id {
            sources.push(Source::Document);
        }
        let hit = Hit {
            title: name.to_string(),
            logical_id: logical_id.clone(),
            sources,
            place: Place::OnBoard {
                node: node.id,
                cell,
                region: city.effective_region(catalog, node.id).map(str::to_owned),
            },
        };
        match logical_id {
            Some(id) => {
                by_id.insert(id, hit);
            }
            None => global.push(hit),
        }
    }

    // --- ② 正本のリソース（論理ID・`Description`）---
    for (id, _res) in state.resources().iter() {
        let desc = description_of(state, id);
        let hit_by_id = matches(id.as_str(), &needle);
        let hit_by_desc = desc.as_deref().is_some_and(|d| matches(d, &needle));
        if !hit_by_id && !hit_by_desc {
            continue;
        }
        add_document_hit(&mut by_id, id.clone(), city, state, catalog);
    }

    // --- ③ 診断の文言 ---
    for d in diagnostics {
        if !matches(&d.message, &needle) {
            continue;
        }
        match &d.scope {
            Scope::Node(node) => {
                let ids = state.bindings.resources_of(*node);
                match ids.first() {
                    Some(id) => mark(&mut by_id, id, Source::Diagnostic),
                    // 正本を持たない建物は畳めないので単独で出す
                    None => global.push(diagnostic_hit(d, city, catalog, *node)),
                }
            }
            Scope::Resource(id) | Scope::Property(id, _) => {
                add_document_hit(&mut by_id, id.clone(), city, state, catalog);
                mark(&mut by_id, id, Source::Diagnostic);
            }
            // 指す対象が無い
            Scope::Global => global.push(Hit {
                title: d.message.clone(),
                logical_id: None,
                sources: vec![Source::Diagnostic],
                place: Place::NotOnBoard { logical_id: None },
            }),
        }
    }

    let mut out: Vec<Hit> = by_id.into_values().collect();
    out.extend(global);
    // 同じ入力で同じ順（盤面に在るものが先）
    out.sort_by(|a, b| {
        let on = |h: &Hit| matches!(h.place, Place::OnBoard { .. });
        on(b).cmp(&on(a)).then_with(|| a.title.cmp(&b.title))
    });
    out
}

/// 正本のリソースを1行として足す（既に在れば出どころだけ足す）。
///
/// 「①で入っていなければ盤面に無い」と決めつけない——`Description` だけで当たった建物は
/// ①をすり抜けてここへ来る。対応表を引いて、建物が在るなら `OnBoard` にする。
fn add_document_hit(
    by_id: &mut BTreeMap<LogicalId, Hit>,
    id: LogicalId,
    city: &CityGraph,
    state: &IaCState,
    catalog: &Catalog,
) {
    if let Some(hit) = by_id.get_mut(&id) {
        if !hit.sources.contains(&Source::Document) {
            hit.sources.push(Source::Document);
        }
        return;
    }
    let on_board = state
        .bindings
        .owner_of(&id)
        .and_then(|node| city.pos.get(&node).map(|&cell| (node, cell)));
    let (title, place) = match on_board {
        Some((node, cell)) => {
            let name = city
                .graph
                .node(node)
                .and_then(|n| catalog.service(&n.service.service).map(|s| s.name.clone()))
                .unwrap_or_else(|| id.as_str().to_string());
            (
                name,
                Place::OnBoard {
                    node,
                    cell,
                    region: city.effective_region(catalog, node).map(str::to_owned),
                },
            )
        }
        None => (
            id.as_str().to_string(),
            Place::NotOnBoard {
                logical_id: Some(id.clone()),
            },
        ),
    };
    by_id.insert(
        id.clone(),
        Hit {
            title,
            logical_id: Some(id),
            sources: vec![Source::Document],
            place,
        },
    );
}

/// 既に在る行へ出どころを足す。
fn mark(by_id: &mut BTreeMap<LogicalId, Hit>, id: &LogicalId, src: Source) {
    if let Some(hit) = by_id.get_mut(id)
        && !hit.sources.contains(&src)
    {
        hit.sources.push(src);
    }
}

/// 正本を持たない建物の診断を1行にする。
fn diagnostic_hit(d: &Diagnostic, city: &CityGraph, catalog: &Catalog, node: NodeId) -> Hit {
    let title = city
        .graph
        .node(node)
        .and_then(|n| catalog.service(&n.service.service).map(|s| s.name.clone()))
        .unwrap_or_else(|| d.message.clone());
    match city.pos.get(&node) {
        Some(&cell) => Hit {
            title,
            logical_id: None,
            sources: vec![Source::Diagnostic],
            place: Place::OnBoard {
                node,
                cell,
                region: city.effective_region(catalog, node).map(str::to_owned),
            },
        },
        None => Hit {
            title,
            logical_id: None,
            sources: vec![Source::Diagnostic],
            place: Place::NotOnBoard { logical_id: None },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::diagnostics::DiagnosticCode;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).expect("論理ID")
    }

    /// EC2 が1台在り、正本に結ばれている盤面。
    fn one_server() -> (CityGraph, IaCState, Catalog) {
        let catalog = Catalog::slice_default();
        let mut city = CityGraph::default();
        let node = city.place_in(sim_core::ServiceRef::new("ec2", "t3.micro"), (3, 4), None);
        let mut state = IaCState::default();
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::InGame);
        let mut res = iac_core::IaCResource::new("AWS::EC2::Instance");
        let mut bag = iac_core::cfn::PropertyBag::new();
        bag.insert(
            "Description".to_string(),
            iac_core::cfn::CfnValue::Str("夜のバッチ用".into()),
        );
        res.properties = Some(bag);
        doc.resources.insert(id("WebServer1"), res).expect("入る");
        state.document = Some(doc);
        state
            .bindings
            .bind(node, vec![id("WebServer1")])
            .expect("結べる");
        (city, state, catalog)
    }

    /// 実物のカタログで引ける。`Catalog::slice_default()` は埋め込みの縮小版で、実物と
    /// id も name も違いうるので、ここだけ `assets/catalog.ron` を読む。
    #[test]
    fn the_real_catalog_can_be_searched() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let src = std::fs::read_to_string(root.join("assets/catalog.ron")).expect("catalog.ron");
        let catalog = Catalog::from_ron(&src).expect("読める");
        let mut city = CityGraph::default();
        let node = city.place_in(sim_core::ServiceRef::new("ec2", "t3.micro"), (2, 2), None);
        let mut state = IaCState::default();
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::InGame);
        doc.resources
            .insert(id("Web1"), iac_core::IaCResource::new("AWS::EC2::Instance"))
            .expect("入る");
        state.document = Some(doc);
        state.bindings.bind(node, vec![id("Web1")]).expect("結べる");

        // サービスID / 表示名の一部 / 論理ID
        for q in ["ec2", "EC2", "Amazon", "amazon ec2", "Web1"] {
            let hits = find(q, &city, &state, &catalog, &[]);
            assert_eq!(
                hits.len(),
                1,
                "⚠️ **実物のカタログで `{q}` が引けない**（id と name は `assets/catalog.ron` にある）"
            );
        }
    }

    /// 空欄では何も出さない（docs/65 §3）。
    #[test]
    fn an_empty_query_finds_nothing() {
        let (city, state, catalog) = one_server();
        assert!(find("", &city, &state, &catalog, &[]).is_empty());
        assert!(find("   ", &city, &state, &catalog, &[]).is_empty());
    }

    /// 大文字小文字を区別せず、部分一致する（docs/65 §7-2）。
    #[test]
    fn the_match_ignores_case_and_takes_a_part() {
        let (city, state, catalog) = one_server();
        for q in ["webserver1", "WEBSERVER1", "server", "Server1"] {
            assert_eq!(
                find(q, &city, &state, &catalog, &[]).len(),
                1,
                "⚠️ **`{q}` で引けない**"
            );
        }
    }

    /// 4つのどれで引いても同じ建物へ辿り着く（docs/65 §7-1）。
    #[test]
    fn every_field_reaches_the_same_building() {
        let (city, state, catalog) = one_server();
        // 表示名 / サービスID / 論理ID / Description
        for q in ["EC2", "ec2", "WebServer1", "夜のバッチ"] {
            let hits = find(q, &city, &state, &catalog, &[]);
            assert_eq!(hits.len(), 1, "⚠️ **`{q}` の結果が1件でない**: {hits:?}");
            assert!(
                matches!(hits[0].place, Place::OnBoard { cell: (3, 4), .. }),
                "⚠️ **`{q}` が盤面の建物を指していない**: {:?}",
                hits[0].place
            );
        }
    }

    /// 同じものが2行に出ない（docs/65 §7-6）——出どころは行の中に並ぶ。
    #[test]
    fn the_same_thing_is_one_row_with_every_source() {
        let (city, state, catalog) = one_server();
        let diag = Diagnostic {
            code: DiagnosticCode::NotConnected,
            scope: Scope::Resource(id("WebServer1")),
            message: "WebServer1 はどこにも繋がっていません".into(),
            source: "試験",
        };
        // 盤面（表示名）と正本（論理ID）と診断の3つに当たる字
        let hits = find("webserver1", &city, &state, &catalog, &[diag]);
        assert_eq!(hits.len(), 1, "⚠️ **同じものが複数行に出ている**: {hits:?}");
        let mut got = hits[0].sources.clone();
        got.sort();
        assert_eq!(
            got,
            vec![Source::Board, Source::Document, Source::Diagnostic],
            "⚠️ **出どころが揃っていない**"
        );
    }

    /// 正本にだけ在るリソースは「開くだけ」（docs/65 §4 系統B）。
    #[test]
    fn a_resource_without_a_building_is_not_on_the_board() {
        let (city, mut state, catalog) = one_server();
        let doc = state.document.as_mut().expect("正本");
        doc.resources
            .insert(id("Orphan1"), iac_core::IaCResource::new("AWS::S3::Bucket"))
            .expect("入る");
        let hits = find("Orphan1", &city, &state, &catalog, &[]);
        assert_eq!(hits.len(), 1);
        assert_eq!(
            hits[0].place,
            Place::NotOnBoard {
                logical_id: Some(id("Orphan1"))
            },
            "⚠️ **盤面に無いのに行けることになっている**"
        );
    }

    /// 盤面全体の診断は、指す対象が無い（docs/65 §4 系統B）。
    #[test]
    fn a_global_diagnostic_points_at_nothing() {
        let (city, state, catalog) = one_server();
        let diag = Diagnostic {
            code: DiagnosticCode::NotConnected,
            scope: Scope::Global,
            message: "予算を超えています".into(),
            source: "試験",
        };
        let hits = find("予算", &city, &state, &catalog, &[diag]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].place, Place::NotOnBoard { logical_id: None });
    }

    /// 盤面に在るものが先に並ぶ——同じ入力で同じ順（docs/65 §2）。
    #[test]
    fn the_order_is_stable_and_puts_the_board_first() {
        let (city, mut state, catalog) = one_server();
        let doc = state.document.as_mut().expect("正本");
        // 論理IDの並びでは後になる字を選ぶ（`W` < `Z` なので、素直に並べると盤面が先）
        doc.resources
            .insert(
                id("AaaServer9"),
                iac_core::IaCResource::new("AWS::S3::Bucket"),
            )
            .expect("入る");
        let hits = find("server", &city, &state, &catalog, &[]);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!(
            matches!(hits[0].place, Place::OnBoard { .. }),
            "⚠️ **盤面に在るものが先に来ていない**: {hits:?}"
        );
        assert_eq!(hits, find("server", &city, &state, &catalog, &[]));
    }
}
