//! 2つの正本を1つにする（docs/17 §9.5）。2つ目のテンプレートを足すときに使う。
//!
//! # `LogicalId` がぶつかったら止める
//!
//! 同じ ID が2つのテンプレートに在るとき、同じものか別物かはこちらからは分からない。
//!
//! | 検討した案 | 採らなかった理由 |
//! |---|---|
//! | 後勝ちで上書き | 黙って消える。§7「黙って成功にしない」に反する |
//! | 自動リネーム（`Bucket1_2`） | §9.2「取り込んだリソースは元の ID をそのまま使う」を破る。`Ref` の張り替えも要る |
//! | テンプレートごとに接頭辞 | 同上。書き出したテンプレートが元と別物になる |
//! | 止める（採用） | 取り込めない代わりに何も壊れない。人が元テンプレート側で直せる |
//!
//! ただし中身が完全に同じなら通す——同じファイルを2度落とすのは自然な操作で、
//! どちらを採っても同じなので消えるものが無い。

use crate::cfn::LogicalId;
use crate::{IaCDocument, IaCResource, ImportSource};

/// 併合できなかった理由。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeError {
    /// 同じ `LogicalId` が違う中身で両方に在る。元テンプレート側で名前を変えるか、別の盤面で開く
    LogicalIdCollision { ids: Vec<LogicalId> },
    /// リソース以外の節（`Parameters` / `Outputs` …）が違う中身でぶつかった。
    /// 中身の意味を知らないので、併合の仕方を決められない
    SectionCollision { keys: Vec<String> },
    /// 取り込み元の種類が違う（テンプレート と 実アカウント）。
    /// 混ぜるとどこから来た値か分からなくなる——実アカウント由来だけがリージョンを持つ
    SourceMismatch {
        base: ImportSource,
        incoming: ImportSource,
    },
}

impl std::fmt::Display for MergeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MergeError::LogicalIdCollision { ids } => write!(
                f,
                "同じ論理IDが違う中身で重なっています（{}）——元のテンプレートで名前を変えてください: {}",
                ids.len(),
                join(ids.iter().map(LogicalId::to_string))
            ),
            MergeError::SectionCollision { keys } => write!(
                f,
                "節が違う中身で重なっています: {}",
                join(keys.iter().cloned())
            ),
            MergeError::SourceMismatch { base, incoming } => {
                write!(f, "取り込み元の種類が違います（{base:?} と {incoming:?}）")
            }
        }
    }
}

impl std::error::Error for MergeError {}

/// 先頭いくつかだけ並べる（大きなテンプレートでは数百件になり読めない）。
fn join(items: impl Iterator<Item = String>) -> String {
    const SHOWN: usize = 5;
    let all: Vec<String> = items.collect();
    if all.len() <= SHOWN {
        return all.join(", ");
    }
    format!("{}, ほか{}件", all[..SHOWN].join(", "), all.len() - SHOWN)
}

/// 併合で何が起きたか。黙って成功にしない（§7）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// 足したリソース
    pub added: Vec<LogicalId>,
    /// 同じ ID で中身も同じだったので足さなかったもの（同じファイルを2度落としたとき）
    pub identical: Vec<LogicalId>,
}

/// 2つの正本を1つにする。base は書き換えず新しい正本を返す——失敗しても呼び側が半端にならない。
pub fn merge_documents(
    base: &IaCDocument,
    incoming: &IaCDocument,
) -> Result<(IaCDocument, MergeReport), MergeError> {
    if base.source != incoming.source {
        return Err(MergeError::SourceMismatch {
            base: base.source.clone(),
            incoming: incoming.source.clone(),
        });
    }

    // 衝突を先に全部数える（1件で返すと、直しては再実行を繰り返すことになる）
    let mut collisions: Vec<LogicalId> = Vec::new();
    let mut identical: Vec<LogicalId> = Vec::new();
    for (id, res) in incoming.resources.iter() {
        match base.resources.get(id) {
            None => {}
            Some(existing) if same_resource(existing, res) => identical.push(id.clone()),
            Some(_) => collisions.push(id.clone()),
        }
    }
    if !collisions.is_empty() {
        collisions.sort();
        return Err(MergeError::LogicalIdCollision { ids: collisions });
    }

    let mut sections: Vec<String> = incoming
        .other_sections
        .iter()
        .filter(|(key, value)| base.other_sections.get(*key).is_some_and(|b| b != *value))
        .map(|(key, _)| key.clone())
        .collect();
    if !sections.is_empty() {
        sections.sort();
        return Err(MergeError::SectionCollision { keys: sections });
    }

    // ここから先は失敗しない——検査を全部通してから触る
    let mut merged = base.clone();
    let mut added = Vec::new();
    for (id, res) in incoming.resources.iter() {
        if base.resources.contains(id) {
            continue;
        }
        merged
            .resources
            .insert(id.clone(), res.clone())
            .expect("上で重複を弾いてある");
        added.push(id.clone());
    }
    for (key, value) in &incoming.other_sections {
        merged
            .other_sections
            .entry(key.clone())
            .or_insert_with(|| value.clone());
    }

    identical.sort();
    added.sort();
    Ok((merged, MergeReport { added, identical }))
}

/// 同じリソースとみなせるか。完全一致だけ——「型が同じなら同じ」だと、
/// プロパティの違う2つが黙って1つになる。
fn same_resource(a: &IaCResource, b: &IaCResource) -> bool {
    a == b
}
