//! セーブに入れてよい正本を作る（docs/17 §6.1・§9.6）。
//!
//! `may-secret`（`UserData` / Lambda の `Environment` / `Code.ZipFile`）には秘密が混ざりうる。
//! 取り込みでは捨てない（捨てると往復が壊れる）が、セーブに入れると平文で手元のファイルに残る。
//! だから「保持はする・保存はしない」。省いたことは [`OmittedForSave`] として残し、
//! 在る間は export を止める（§6.1）——ロード後に元の値は再出力できないから。
//!
//! # 「秘密を検出できる」とは主張しない
//!
//! 値の中身を走査して判定しない（§6.1）。判断は台帳の `sensitivity` 列（プロパティ単位の属性）。
//! 走査で判定すると、見逃したときに「安全だと表示された秘密」を作る。

use crate::cfn::LogicalId;
use crate::ledger::{self, Sensitivity};
use crate::{IaCDocument, IaCProperties};

/// セーブに入れなかった値（docs/17 §6.1 の `SensitiveValueOmittedFromSave`）。
///
/// `SourceLimitation`（実状態から読めなかった）とは別の状態——こちらはアプリが意図的に省いた。
/// 同じ箱に入れると「AWS の制約だから仕方ない」と見えてしまう。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OmittedForSave {
    pub logical_id: LogicalId,
    pub property: String,
    /// プロパティの中のどこを省いたか（§6.1a）。`None` はプロパティごと
    pub path: Option<String>,
    /// なぜ省いたか。普通は `MaySecret`。`Secret` は取り込みで捨てているはずだが、
    /// 在ったら保存する前に落とす
    pub why: Sensitivity,
}

/// セーブ用の正本と、省いた値の一覧を作る（純関数）。
///
/// 元の正本は書き換えない——省くのは保存のときだけで、遊んでいる間は値が手元に在る。
pub fn redact_for_save(doc: &IaCDocument) -> (IaCDocument, Vec<OmittedForSave>) {
    let mut out = doc.clone();
    let mut omitted = Vec::new();
    let mut resources = IaCProperties::new();

    for (id, res) in doc.resources.iter() {
        let mut res = res.clone();
        if let Some(bag) = res.properties.as_mut() {
            let names: Vec<String> = bag.keys().cloned().collect();
            for name in names {
                // 行ごと省く。`Secret` も在ったら保存する前に落とす（黙って書かない）
                if let Some(why @ (Sensitivity::MaySecret | Sensitivity::Secret)) =
                    sensitivity_of(&res.cfn_type, &name)
                {
                    bag.remove(&name);
                    omitted.push(OmittedForSave {
                        logical_id: id.clone(),
                        property: name,
                        path: None,
                        why,
                    });
                    continue;
                }
                // 子だけ省く（§6.1a）——`Code` を丸ごと省くと
                // `S3Bucket` / `S3Key` というただの参照まで消えて往復が壊れる
                let Some(value) = bag.get_mut(&name) else {
                    continue;
                };
                for sp in ledger::sensitive_paths(&res.cfn_type, &name) {
                    if sp.sensitivity == Sensitivity::Normal {
                        continue;
                    }
                    for at in value.remove_at(sp.path) {
                        omitted.push(OmittedForSave {
                            logical_id: id.clone(),
                            property: name.clone(),
                            path: Some(at),
                            why: sp.sensitivity,
                        });
                    }
                }
            }
        }
        resources
            .insert(id.clone(), res)
            .expect("元の正本と同じキー集合なので重複しない");
    }

    out.resources = resources;
    // `why` は並びに使わない（`Sensitivity` に順序を入れると、感度の「大小」という無い概念ができる）
    omitted.sort_by(|a, b| {
        (&a.logical_id, &a.property, &a.path).cmp(&(&b.logical_id, &b.property, &b.path))
    });
    (out, omitted)
}

/// 台帳の感度。未知プロパティは `None`（知らないものを「安全」と決めない）。
/// 値は opaque に保持され、感度が付いていない以上セーブにも入る（docs/17 §4）。
fn sensitivity_of(cfn_type: &str, property: &str) -> Option<Sensitivity> {
    ledger::find(cfn_type, property).map(|d| d.sensitivity)
}

/// 省いた値が1つでもあるか。在る間は export を止める（§6.1）。
///
/// ロード後に元の値は再出力できない——「空で上書きしない」だけでは、
/// プロパティごと欠落したテンプレートが出る。
pub fn blocks_export(omitted: &[OmittedForSave]) -> bool {
    !omitted.is_empty()
}
