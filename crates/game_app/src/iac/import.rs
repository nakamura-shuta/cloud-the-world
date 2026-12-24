//! CFn テンプレート（JSON） → [`IaCDocument`]（docs/17 §9.1 の段階1）。
//!
//! 変換経路は1本: `serde_json::Value` を唯一の中間表現とし、[`value_to_cfn`] だけが
//! `CfnValue` を作る。台帳を引かない——既知プロパティと opaque 部分で別々に変換すると、
//! 数値や型の扱いが分かれる。
//!
//! `serde_json` は `arbitrary_precision` 前提（`Cargo.toml`）。無いと `1.50` が `f64` 経由で
//! `1.5` になり、「必要以上に値を書き換えない」（docs/18 §3.5）が守れない。
//!
//! 落とさないもの（docs/17 §4・§5.1）:
//! - 未知のトップレベルキー（`Transform` / `Rules` …）→ `other_sections`
//! - 未知のリソース属性（`Condition` / `UpdatePolicy` …）→ `other_attributes`
//! - 未知の組み込み関数（`Fn::If` / `Fn::Join` …）→ `CfnExpr::Other`
//! - `Ref` / `GetAtt` / `Fn::Sub` のネスト——どの深さでも式のまま
//! - Parameter・擬似パラメータ宛の参照——解決せず `RefName` のまま
//!
//! 落とすのは秘密の本文だけ（台帳で `sensitivity = secret`・docs/17 §6）。落としたことは
//! [`ImportReport`] に載り、書き出しを止める。

use std::collections::BTreeMap;

use iac_core::cfn::{CfnExpr, CfnValue, LogicalId, NumLexeme, PropertyBag, RefName};
use iac_core::ledger;
use iac_core::{DependsOn, IaCDocument, IaCResource, ImportSource, Sensitivity};
use serde_json::Value;

/// 取り込みがそもそもできなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    /// JSONとして読めない
    NotJson {
        /// 1から数える。0 は「どこかは言えない」（空のファイルなど）
        line: usize,
        column: usize,
        /// 読み手が言った理由（英語）。画面には出さない
        detail: String,
    },
    /// トップレベルがオブジェクトでない
    NotATemplate,
    /// `Resources` が無い。CFn で唯一の必須セクション
    MissingResources,
    /// `Resources` がオブジェクトでない
    ResourcesNotAnObject,
    /// リソースがオブジェクトでない
    ResourceNotAnObject { logical_id: String },
    /// `Type` が無い、または文字列でない
    ResourceTypeMissing { logical_id: String },
    /// 論理IDがCFnの規則（英数字）に合わない
    BadLogicalId { raw: String },
    /// `Properties` がオブジェクトでない
    PropertiesNotAnObject { logical_id: String },
    /// 数値として受けられない字面（docs/17 §7.1）
    BadNumber { at: String, raw: String },
    /// 同じ論理IDが2回
    DuplicateLogicalId { logical_id: String },
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // 理由は訳せる形で来ないので、直す場所を言う。項目名の綴りだけは見分けて助言する
            ImportError::NotJson { line: 0, .. } => {
                write!(f, "JSON として読めません。ファイルの中身を確認してください")
            }
            ImportError::NotJson {
                line,
                column,
                detail,
            } => {
                write!(
                    f,
                    "JSON の{line}行目（{column}文字目の付近）を確認してください"
                )?;
                if detail.starts_with("key must be a string") {
                    write!(f, "。項目名は二重引用符（\"）で囲みます")?;
                }
                Ok(())
            }
            ImportError::NotATemplate => write!(f, "テンプレートがオブジェクトでない"),
            ImportError::MissingResources => {
                write!(f, "Resources が無い（CFnで唯一の必須セクション）")
            }
            ImportError::ResourcesNotAnObject => write!(f, "Resources がオブジェクトでない"),
            ImportError::ResourceNotAnObject { logical_id } => {
                write!(f, "{logical_id} がオブジェクトでない")
            }
            ImportError::ResourceTypeMissing { logical_id } => {
                write!(f, "{logical_id} に Type が無い")
            }
            ImportError::BadLogicalId { raw } => {
                write!(f, "論理IDがCFnの規則に合わない: {raw:?}")
            }
            ImportError::PropertiesNotAnObject { logical_id } => {
                write!(f, "{logical_id} の Properties がオブジェクトでない")
            }
            ImportError::BadNumber { at, raw } => {
                write!(f, "{at} の数値を受けられない: {raw}")
            }
            ImportError::DuplicateLogicalId { logical_id } => {
                write!(f, "論理ID {logical_id} が2回出てきた")
            }
        }
    }
}

impl std::error::Error for ImportError {}

/// 取り込めたが、失ったもの（docs/17 §7）。
///
/// 空でなければ書き出しを止める——欠けたテンプレートを黙って書き出さない。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImportReport {
    /// 秘密の本文を意図的に捨てた（docs/17 §6）
    pub secrets_dropped: Vec<DroppedSecret>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct DroppedSecret {
    pub logical_id: LogicalId,
    pub property: String,
    /// プロパティの中のどこを落としたか（docs/17 §6.1a）。例: `"[0].AuthenticateOidcConfig.ClientSecret"`。
    /// `None` はプロパティごと（`MasterUserPassword` のような行単位の秘密）
    pub path: Option<String>,
}

impl ImportReport {
    /// 2つの取り込みの損失を1つにする（正本を併合するときに使う）。
    ///
    /// 上書きにすると既存の損失が消え、秘密を含む A の後に安全な B を足したとき
    /// 「損失なし」として書き出せてしまう。重複は落とす（同じテンプレートを2度足しても1行）。
    pub(crate) fn merged_with(&self, other: &ImportReport) -> ImportReport {
        let mut secrets_dropped = self.secrets_dropped.clone();
        secrets_dropped.extend(other.secrets_dropped.iter().cloned());
        secrets_dropped.sort();
        secrets_dropped.dedup();
        ImportReport { secrets_dropped }
    }

    /// 何も失っていない。
    pub fn is_lossless(&self) -> bool {
        self.secrets_dropped.is_empty()
    }

    /// 書き出しを止めるべきか（docs/17 §7）——秘密を落とした構成をそのまま書き出すと、
    /// 元にあったものが欠けたテンプレートになる。
    pub fn blocks_export(&self) -> bool {
        !self.secrets_dropped.is_empty()
    }
}

/// 取り込みの結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub document: IaCDocument,
    pub report: ImportReport,
}

/// CFnテンプレート（JSON）を取り込む。
pub fn import_cfn_template(json: &str) -> Result<Imported, ImportError> {
    let root: Value = serde_json::from_str(json).map_err(|e| ImportError::NotJson {
        line: e.line(),
        column: e.column(),
        detail: e.to_string(),
    })?;
    let Value::Object(top) = root else {
        return Err(ImportError::NotATemplate);
    };

    // `Resources` は CFn で唯一の必須セクション。無いまま通すと「空のスタックを取り込んだ」
    // ことになり、元が壊れていたのか、こちらが読み落としたのかを区別できない
    if !top.contains_key("Resources") {
        return Err(ImportError::MissingResources);
    }

    let mut document = IaCDocument::new(ImportSource::CfnTemplate);
    let mut report = ImportReport::default();

    for (key, value) in top {
        if key != "Resources" {
            // `Resources` 以外は丸ごと opaque 保持（docs/17 §5.1）
            document
                .other_sections
                .insert(key.clone(), value_to_cfn(&value, &key)?);
            continue;
        }
        let Value::Object(resources) = value else {
            return Err(ImportError::ResourcesNotAnObject);
        };
        for (raw_id, body) in resources {
            let logical_id = LogicalId::parse(&raw_id).map_err(|_| ImportError::BadLogicalId {
                raw: raw_id.clone(),
            })?;
            let resource = resource_to_iac(&logical_id, &body, &mut report)?;
            document
                .resources
                .insert(logical_id, resource)
                .map_err(|id| ImportError::DuplicateLogicalId {
                    logical_id: id.to_string(),
                })?;
        }
    }
    Ok(Imported { document, report })
}

fn resource_to_iac(
    logical_id: &LogicalId,
    body: &Value,
    report: &mut ImportReport,
) -> Result<IaCResource, ImportError> {
    let Value::Object(fields) = body else {
        return Err(ImportError::ResourceNotAnObject {
            logical_id: logical_id.to_string(),
        });
    };
    let Some(Value::String(cfn_type)) = fields.get("Type") else {
        return Err(ImportError::ResourceTypeMissing {
            logical_id: logical_id.to_string(),
        });
    };

    let mut resource = IaCResource::new(cfn_type.clone());
    for (key, value) in fields {
        match key.as_str() {
            "Type" => {}
            "Properties" => {
                let Value::Object(props) = value else {
                    return Err(ImportError::PropertiesNotAnObject {
                        logical_id: logical_id.to_string(),
                    });
                };
                let mut bag = PropertyBag::new();
                for (name, v) in props {
                    // 行ごと落とす秘密（`MasterUserPassword`）
                    if is_secret(cfn_type, name) {
                        report.secrets_dropped.push(DroppedSecret {
                            logical_id: logical_id.clone(),
                            property: name.clone(),
                            path: None,
                        });
                        continue;
                    }
                    let at = format!("{logical_id}.{name}");
                    let mut value = value_to_cfn(v, &at)?;
                    // 子だけ落とす秘密（docs/17 §6.1a）——`Listener.DefaultActions` を丸ごと
                    // 捨てると、転送先やリダイレクト設定まで消える
                    for sp in ledger::sensitive_paths(cfn_type, name) {
                        if sp.sensitivity != Sensitivity::Secret {
                            // `may-secret`（Lambda の `Code.ZipFile`）は保持する。
                            // セーブに入れないのは docs/17 §6.1 の別の規律
                            continue;
                        }
                        for at in value.remove_at(sp.path) {
                            report.secrets_dropped.push(DroppedSecret {
                                logical_id: logical_id.clone(),
                                property: name.clone(),
                                path: Some(at),
                            });
                        }
                    }
                    bag.insert(name.clone(), value);
                }
                // 空の `Properties` は空のまま持つ——未指定と別（docs/17 §5.1）
                resource.properties = Some(bag);
            }
            "DependsOn" => {
                let at = format!("{logical_id}.DependsOn");
                resource.depends_on = match value {
                    Value::String(s) => DependsOn::One(s.clone()),
                    Value::Array(items) if items.iter().all(|v| v.is_string()) => DependsOn::Many(
                        items
                            .iter()
                            .map(|v| v.as_str().unwrap_or_default().to_string())
                            .collect(),
                    ),
                    // 想定外の形も落とさない（docs/17 §4）
                    other => DependsOn::Other(value_to_cfn(other, &at)?),
                };
            }
            // Type/Properties/DependsOn 以外は全部（docs/17 §5.1）
            other => {
                let at = format!("{logical_id}.{other}");
                resource
                    .other_attributes
                    .insert(other.to_string(), value_to_cfn(value, &at)?);
            }
        }
    }
    Ok(resource)
}

/// 台帳で「持たない」と決めた秘密の本文か（docs/15・docs/17 §6）。
fn is_secret(cfn_type: &str, property: &str) -> bool {
    ledger::find(cfn_type, property).is_some_and(|d| d.sensitivity == Sensitivity::Secret)
}

/// JSON → `CfnValue` の唯一の経路。台帳を引かず、組み込み関数の判定も JSON の形だけで行う。
pub fn value_to_cfn(v: &Value, at: &str) -> Result<CfnValue, ImportError> {
    Ok(match v {
        Value::Null => CfnValue::Null,
        Value::Bool(b) => CfnValue::Bool(*b),
        Value::String(s) => CfnValue::Str(s.clone()),
        // `arbitrary_precision` なので `to_string()` が入力の字面を返す
        Value::Number(n) => {
            let raw = n.to_string();
            CfnValue::Num(NumLexeme::parse(&raw).map_err(|_| ImportError::BadNumber {
                at: at.to_string(),
                raw,
            })?)
        }
        Value::Array(items) => CfnValue::List(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| value_to_cfn(item, &format!("{at}[{i}]")))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => {
            if let Some(expr) = intrinsic(map, at)? {
                CfnValue::Expr(Box::new(expr))
            } else {
                let mut out = BTreeMap::new();
                for (k, item) in map {
                    out.insert(k.clone(), value_to_cfn(item, &format!("{at}.{k}"))?);
                }
                CfnValue::Map(out)
            }
        }
    })
}

/// 組み込み関数か。1キーのオブジェクトだけが候補（CFn の規則）。
///
/// 分かる形（`Ref` / `Fn::GetAtt` / `Fn::Sub`）は型を付け、それ以外の `Fn::*` は
/// `Other` でそのまま持つ（docs/17 §4）。
fn intrinsic(
    map: &serde_json::Map<String, Value>,
    at: &str,
) -> Result<Option<CfnExpr>, ImportError> {
    if map.len() != 1 {
        return Ok(None);
    }
    let (key, value) = map.iter().next().expect("1件あることを確認済み");
    match key.as_str() {
        "Ref" => {
            let Value::String(name) = value else {
                return Ok(Some(CfnExpr::Other(value_to_cfn_object(map, at)?)));
            };
            match RefName::parse(name) {
                Ok(n) => Ok(Some(CfnExpr::Ref(n))),
                // 空の参照名は形が違うので、解釈せずそのまま持つ
                Err(_) => Ok(Some(CfnExpr::Other(value_to_cfn_object(map, at)?))),
            }
        }
        "Fn::GetAtt" => Ok(Some(get_att(value, map, at)?)),
        "Fn::Sub" => Ok(Some(sub(value, map, at)?)),
        // 未対応の組み込み関数（`Fn::If` / `Fn::Join` / `Fn::Select` …）
        k if k.starts_with("Fn::") => Ok(Some(CfnExpr::Other(value_to_cfn_object(map, at)?))),
        _ => Ok(None),
    }
}

/// `{"Fn::GetAtt": ["Logical", "Attr"]}` または `{"Fn::GetAtt": "Logical.Attr"}`。
fn get_att(
    value: &Value,
    map: &serde_json::Map<String, Value>,
    at: &str,
) -> Result<CfnExpr, ImportError> {
    let parts: Option<(String, String)> = match value {
        Value::Array(items) if items.len() == 2 => match (items[0].as_str(), items[1].as_str()) {
            (Some(a), Some(b)) => Some((a.to_string(), b.to_string())),
            _ => None,
        },
        // 短縮形。最初の `.` で切る（属性名に `.` が入る形が実在する）
        Value::String(s) => s
            .split_once('.')
            .map(|(a, b)| (a.to_string(), b.to_string())),
        _ => None,
    };
    match parts {
        Some((id, attribute)) if !attribute.is_empty() => match LogicalId::parse(&id) {
            Ok(logical_id) => Ok(CfnExpr::GetAtt {
                logical_id,
                attribute,
            }),
            // 論理 ID として読めない → 解釈せずそのまま持つ
            Err(_) => Ok(CfnExpr::Other(value_to_cfn_object(map, at)?)),
        },
        _ => Ok(CfnExpr::Other(value_to_cfn_object(map, at)?)),
    }
}

/// `{"Fn::Sub": "..."}` または `{"Fn::Sub": ["...", {vars}]}`。
fn sub(
    value: &Value,
    map: &serde_json::Map<String, Value>,
    at: &str,
) -> Result<CfnExpr, ImportError> {
    match value {
        Value::String(template) => Ok(CfnExpr::Sub {
            template: template.clone(),
            vars: BTreeMap::new(),
        }),
        Value::Array(items) if items.len() == 2 => {
            let (Some(template), Value::Object(vars)) = (items[0].as_str(), &items[1]) else {
                return Ok(CfnExpr::Other(value_to_cfn_object(map, at)?));
            };
            let mut out = BTreeMap::new();
            for (k, v) in vars {
                out.insert(k.clone(), value_to_cfn(v, &format!("{at}.{k}"))?);
            }
            Ok(CfnExpr::Sub {
                template: template.to_string(),
                vars: out,
            })
        }
        _ => Ok(CfnExpr::Other(value_to_cfn_object(map, at)?)),
    }
}

/// 解釈できなかった組み込み関数をそのままの形で持つ。
fn value_to_cfn_object(
    map: &serde_json::Map<String, Value>,
    at: &str,
) -> Result<CfnValue, ImportError> {
    let mut out = BTreeMap::new();
    for (k, v) in map {
        out.insert(k.clone(), value_to_cfn(v, &format!("{at}.{k}"))?);
    }
    Ok(CfnValue::Map(out))
}
