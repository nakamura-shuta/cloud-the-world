//! 料金の出典が実在することの自動検査。
//!
//! ゲーム層に置く理由（docs/03 §1）: sim_core は `source_ref` の形式しか検査しない。
//! 実ファイルを読ませると、sim_core がアセットの置き場所に縛られる。
//! 実行時にも `game_app::content::load_catalog` が同じ検査で警告を出すが、
//! 警告は見落とせるので試験でも落とす。

use sim_core::{Catalog, source_ref_for};

const PROVENANCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/catalog-provenance.md"
));

/// `## <id>` のように見出しとして書かれているIDを集める。
/// 本文中に同じ文字列があるだけでは出典と認めない（Markdownのアンカーとして引けないため）。
fn headings() -> Vec<&'static str> {
    PROVENANCE
        .lines()
        .filter(|l| l.starts_with('#'))
        .map(|l| l.trim_start_matches('#').trim())
        .collect()
}

#[test]
fn every_source_ref_has_a_provenance_entry() {
    let catalog = Catalog::slice_default();
    let headings = headings();
    let mut missing = Vec::new();
    let mut count = 0;

    for def in &catalog.services {
        for v in &def.variants {
            for p in &v.pricing {
                let Some(sref) = &p.source_ref else { continue };
                count += 1;
                let anchor = sref.split('#').nth(1).unwrap_or_default();
                if !headings.contains(&anchor) {
                    missing.push(format!("{}/{}/{} -> {sref}", def.id, v.id, p.component_id));
                }
            }
        }
    }

    assert!(count > 0, "出典が1件も無い（実額化の取りこぼし）");
    assert!(
        missing.is_empty(),
        "assets/catalog-provenance.md に見出しが無い出典が{}件:\n  {}",
        missing.len(),
        missing.join("\n  ")
    );
}

#[test]
fn source_refs_are_built_by_the_shared_id_rule() {
    // IDの組み立ては `source_ref_for()` 1本。手書きでズレると provenance と照合できない
    // （`Catalog::validate` も同じ検査をするが、こちらは規則そのものの回帰テスト）。
    let catalog = Catalog::slice_default();
    for def in &catalog.services {
        for v in &def.variants {
            for p in &v.pricing {
                let Some(sref) = &p.source_ref else { continue };
                assert_eq!(
                    *sref,
                    source_ref_for(&catalog.provider, &def.id, &v.id, &p.component_id),
                    "{}/{}/{}: source_ref がID規則と違う",
                    def.id,
                    v.id,
                    p.component_id
                );
            }
        }
    }
}

#[test]
fn provenance_entries_record_what_is_needed_to_fetch_the_value_again() {
    // URLだけでは同じ値を引き直せない（GetProducts はフィルタに合う商品を複数返す）。
    // 下の項目が1つでも欠けると再取得できない。
    let required = [
        "service code",
        "適用した全filters",
        "SKU",
        "rate code",
        "価格・単位",
        "effective date",
    ];
    // 出典エントリは `## aws-...` 見出しで始まり、次の見出しまでが本文
    let mut sections: Vec<(&str, String)> = Vec::new();
    let mut current: Option<(&str, String)> = None;
    for line in PROVENANCE.lines() {
        if line.starts_with('#') {
            if let Some(sec) = current.take() {
                sections.push(sec);
            }
            let title = line.trim_start_matches('#').trim();
            if title.starts_with("aws-") {
                current = Some((title, String::new()));
            }
        } else if let Some((_, body)) = current.as_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(sec) = current {
        sections.push(sec);
    }

    assert!(!sections.is_empty(), "出典エントリの見出しが見つからない");
    for (id, body) in &sections {
        for key in required {
            assert!(
                body.contains(key),
                "{id}: 出典エントリに「{key}」が無い（この情報が欠けると値を引き直せない）"
            );
        }
    }
}
