//! [`IaCDocument`] → CFn テンプレート（JSON）（docs/17 §9.1）。
//!
//! 盤面とは独立に書き出すが、対応表は無視しない:
//!
//! | 入口 | 対応表 | `check_integrity` |
//! |---|---|---|
//! | [`ExportSource::TemplateOnly`] | 無い | 不要（食い違いようがない） |
//! | [`ExportSource::GameState`] | 在る | 必須。`DanglingBinding` が1つでもあれば止める |
//!
//! `Option<&NodeBindings>` にしない——`None` は「盤面が無い」とも「渡し忘れた」とも読める。
//! `DanglingBinding`（盤面に在るのに正本に実体が無い）のまま書き出すと、プレイヤーが
//! 見ていたものと違うテンプレートが出る。`UnboundResource`（未配置）は正常なので止めない。
//!
//! 全リソースを出す——盤面に無いもの・置けなかったもの・未知の型も。
//! [`ImportPlan`](iac_core::ImportPlan) は見ない（置けたかどうかは書き出す内容と関係が無い）。
//!
//! | 出さないもの | |
//! |---|---|
//! | `readOnly` のプロパティ | 実 ID・ARN・状態は入力ではない（docs/17 §2）。損失ではなく契約なので [`ExportReport`] に載せる |
//! | 秘密の本文 | 正本に無い（取り込みで落としている）。落とした記録が在る間は書き出し自体を止める（docs/17 §6・§7） |
//!
//! 未指定の既定値は書き足さない（docs/17 §3）。`Properties` が無いリソースにはキーごと出さない
//! ——`{}` を書くと元と違うテンプレートになる。
//!
//! | 正規形に寄せるもの（docs/17 §3 の「意味上の一致」） | |
//! |---|---|
//! | `Fn::GetAtt` | 配列形（`["A","B"]`）。短縮形 `"A.B"` で取り込んでも、どちらだったかは持っていない |
//! | 数値 | `1E10` → `1e+10`。`serde_json` が取り込みの時点で正規化するので、書き出し側だけ直しても意味が無い。値は変わらない。`-0` は字面のまま残る（serde_json 1.0.157 から。それまでは `0` になっていた） |
//!
//! どちらも不動点（2周目で更に変わらない）であることを `tests/export.rs` が固定する
//! ——不動点でないと、書き出すたびに差分が出て往復が成立しない。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::cfn::{CfnExpr, CfnValue, LogicalId};
use iac_core::relation::ReferenceTarget;
use iac_core::{
    DependsOn, IaCDocument, IaCResource, IntegrityProblem, NodeBindings, check_integrity, ledger,
};
use serde_json::{Map, Value};

use super::import::{DroppedSecret, ImportReport};

/// 何を根拠に検査するか（docs/17 §9.1）。
///
/// どちらも出力は `doc.resources` で、`GameState` を選んでも盤面そのものを書き出すわけではない
/// （盤面の編集は `iac::author` が先に正本へ書いている）。
#[derive(Debug, Clone, Copy)]
pub enum ExportSource<'a> {
    /// テンプレート単体。取り込んだものをそのまま書き戻す
    TemplateOnly,
    /// 盤面と突き合わせてから書き出す。`check_integrity` を必ず通る——
    /// 盤面が指しているリソースが正本に無ければ止まる
    GameState(&'a NodeBindings),
}

/// 書き出せなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// 取り込みで秘密の本文を落としている（docs/17 §6・§7）。
    ///
    /// そのまま書き出すと、元にあったものが欠けたテンプレートになる。
    /// 解消するには元テンプレートを読み直すか、値を入れ直す（docs/17 §6.1）
    BlockedBySecretLoss { losses: Vec<DroppedSecret> },
    /// 盤面が指しているリソースが正本に無い（docs/17 §7 `DanglingBinding`）。
    /// 未配置（`UnboundResource`）はここに入らない
    BlockedByDanglingBinding { problems: Vec<IntegrityProblem> },
    /// `other_sections` に `Resources` が入っている。
    ///
    /// 正本（[`IaCDocument::resources`]）と二重になるので、どちらを出すか黙って選ばない
    ReservedSection { key: String },
    /// `other_attributes` に [`RESERVED_ATTRIBUTES`] が入っている。
    ///
    /// 正本側の値を黙って上書きする——`Type` なら書き出しでリソース型が差し替わり、
    /// `Properties` なら `readOnly` の除外も秘密の扱いも素通りする。取り込み経路では
    /// 混入しないが、セーブ復元やゲーム内作成では作れてしまう
    ReservedAttribute { logical_id: LogicalId, key: String },
    /// 数値の字面をJSONへ戻せない。
    ///
    /// 起こらないはず（取り込んだ字面をそのまま持っている）だが、
    /// 壊れた数値を書き出すより止めるほうがよい
    BadNumber { at: String, raw: String },
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::BlockedBySecretLoss { losses } => write!(
                f,
                "取り込み時に除外した機密値が{}件あるので書き出せません（欠けたテンプレートになります）",
                losses.len()
            ),
            ExportError::BlockedByDanglingBinding { problems } => write!(
                f,
                "盤面が指しているリソースが{}件見つかりません",
                problems.len()
            ),
            ExportError::ReservedSection { key } => {
                write!(f, "{key} は設計図のリソースと二重になります")
            }
            ExportError::ReservedAttribute { logical_id, key } => {
                write!(f, "{logical_id} の {key} が設計図と二重になります")
            }
            ExportError::BadNumber { at, raw } => {
                write!(f, "{at} の数値を書き出せません: {raw}")
            }
        }
    }
}

impl std::error::Error for ExportError {}

/// 書き出した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub json: String,
    pub report: ExportReport,
}

/// 意図して出さなかったもの・出したが報せるもの（docs/17 §7）。
///
/// 損失ではなく契約だが、黙って成功にしない——一部が欠けているのに何も言わないのが最悪の結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportReport {
    /// `readOnly` なので出さなかったプロパティ（docs/17 §2）
    pub read_only_omitted: Vec<OmittedProperty>,
    /// 必須プロパティが欠けている（docs/20 §1.5）。
    ///
    /// ゲーム内で置いた建物には、誰も選んでいない値は入れない（Lambda の `Code` / `Role`）。
    /// 止めない——サンドボックスはデプロイ可能なテンプレートを作る場ではない。ただし
    /// 黙って出すと「デプロイできるもの」と誤解されるので必ず報告する
    pub missing_required: Vec<OmittedProperty>,
    /// 宙に浮いた参照（docs/20 §1.4・§1.5）。消した ID を指したまま残っている。
    ///
    /// 撤去のときに他のリソースの参照は掃除しない（正本を黙って書き換えない）ので、
    /// ここで見えるようにする。止めない
    pub dangling_references: Vec<DanglingReference>,
    /// AWS が受け付けない値（docs/69 e14）。止めない・値は書き換えない——報せるだけ。
    /// 文字列として確定している値だけを見る（`Ref`・`Fn::Sub` などは実行時まで分からない）
    pub invalid_values: Vec<InvalidValue>,
}

/// AWS が受け付けない値1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidValue {
    pub logical_id: LogicalId,
    pub property: String,
    /// 画面に出す理由（何が許されるか）
    pub reason: String,
}

/// 宙に浮いた参照1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DanglingReference {
    pub from: LogicalId,
    /// `"DefaultActions[0].TargetGroupArn"` のような人が読める経路
    pub property_path: String,
    /// 指している名前（正本にも `Parameters` にも無い）
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedProperty {
    pub logical_id: LogicalId,
    pub property: String,
}

impl ExportReport {
    /// 出さなかったものが1つも無い。
    pub fn is_complete(&self) -> bool {
        self.read_only_omitted.is_empty()
    }

    /// このままでは CloudFormation で有効化できない（docs/20 §1.5）。
    ///
    /// 「止まる理由」とは別——書き出せるが、そのままでは動かない。
    /// 画面で同じ欄に並べると「どちらも書き出せない」と読める
    pub fn blocks_activation(&self) -> bool {
        !self.missing_required.is_empty()
            || !self.dangling_references.is_empty()
            || !self.invalid_values.is_empty()
    }

    /// 画面に出す警告の行（1件1行）。空なら警告なし。
    pub fn activation_warnings(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .missing_required
            .iter()
            .map(|m| match m.property.contains('|') {
                false => format!("{}: 必須の {} が未設定です", m.logical_id, m.property),
                true => format!(
                    "{}: {} のどれか1つが要ります",
                    m.logical_id,
                    m.property.replace('|', "・")
                ),
            })
            .collect();
        out.extend(
            self.invalid_values
                .iter()
                .map(|v| format!("{}.{} {}", v.logical_id, v.property, v.reason)),
        );
        out.extend(self.dangling_references.iter().map(|d| {
            format!(
                "{}.{} が、設計図に無い {} を指しています",
                d.from, d.property_path, d.target
            )
        }));
        out
    }
}

/// 書き出せるかを、書き出さずに確かめる。
///
/// 画面は押す前にこれを呼び、[`export_cfn_template`] も同じ組み立てを通る——止まる条件を
/// 2箇所に書かない（列挙し直すと、片方だけ増えたときに画面と実書き出しがずれる）。
/// 返るのは[出さなかったものの記録](ExportReport)なので、押す前にそれも出せる。
///
/// 毎フレーム呼べる重さ（数十リソースの JSON 組み立て）。巨大なテンプレートを扱うなら
/// 呼ぶ回数を絞ること。
pub fn preflight(
    doc: &IaCDocument,
    source: ExportSource,
    losses: &ImportReport,
) -> Result<ExportReport, ExportError> {
    build_template(doc, source, losses).map(|(_, report)| report)
}

/// CFnテンプレート（JSON）を書き出す。
///
/// `losses` は取り込みのときの記録。引数から外さない——`blocks_export()` を呼ぶかどうかを
/// 呼び側の記憶に任せると、書いてあるだけで動かない止めになる。
/// ゲーム内で作った正本には [`ImportReport::default`]（何も失っていない）を渡す。
pub fn export_cfn_template(
    doc: &IaCDocument,
    source: ExportSource,
    losses: &ImportReport,
) -> Result<Exported, ExportError> {
    let (top, report) = build_template(doc, source, losses)?;
    let json = serde_json::to_string_pretty(&top).expect("組み立てた Value は必ず直列化できる");
    Ok(Exported { json, report })
}

/// 止める判断と組み立てを1回で行う。[`preflight`] と書き出しが共有する。
fn build_template(
    doc: &IaCDocument,
    source: ExportSource,
    losses: &ImportReport,
) -> Result<(Value, ExportReport), ExportError> {
    // 止める判断を先に全部やり、「書き出せない」と分かった時点で返す
    if losses.blocks_export() {
        return Err(ExportError::BlockedBySecretLoss {
            losses: losses.secrets_dropped.clone(),
        });
    }
    if let ExportSource::GameState(bindings) = source {
        // `report_unbound = false`——未配置は正常な状態で、止める理由が無い
        let problems = check_integrity(&doc.resources, bindings, false);
        if !problems.is_empty() {
            return Err(ExportError::BlockedByDanglingBinding { problems });
        }
    }

    let mut report = ExportReport::default();
    let mut top = Map::new();
    for (key, value) in &doc.other_sections {
        if key == "Resources" {
            return Err(ExportError::ReservedSection { key: key.clone() });
        }
        top.insert(key.clone(), cfn_to_value(value, key)?);
    }

    // 有効化できない理由を集める（docs/20 §1.5）。止めずに報告して出す——
    // 止める理由は上の2つだけで、性質が違う
    report.missing_required = missing_required(doc);
    report.dangling_references = dangling_references(doc);
    report.invalid_values = invalid_values(doc);

    let mut resources = Map::new();
    for (id, res) in doc.resources.iter() {
        resources.insert(id.to_string(), resource_to_value(id, res, &mut report)?);
    }
    // `Resources` は空でも必ず出す——CFn で唯一の必須セクションなので、
    // 無いテンプレートは取り込み直せない（`ImportError::MissingResources`）
    top.insert("Resources".to_string(), Value::Object(resources));

    Ok((Value::Object(top), report))
}

/// 必須なのに書かれていないプロパティ（docs/20 §1.5）。
///
/// 台帳（`ledger`）が `required` と言っているものだけを見る——ここで一覧を持たない。
fn missing_required(doc: &IaCDocument) -> Vec<OmittedProperty> {
    let mut out = Vec::new();
    for (id, res) in doc.resources.iter() {
        // 組ごとに見る——無条件の必須は1つだけの組、条件つきは「どれか1つ」（docs/69）。
        // `ImageId` を一律の必須にしない——Launch Template からも指定できる（docs/69 §5.1）
        for group in iac_core::ledger::required_groups(&res.cfn_type) {
            let present = group
                .iter()
                .any(|name| res.props().and_then(|b| b.get(*name)).is_some());
            if !present {
                out.push(OmittedProperty {
                    logical_id: id.clone(),
                    // 2つ以上の組は `ImageId|LaunchTemplate` の形（画面では「どれか1つ」と読ませる）
                    property: group.join("|"),
                });
            }
        }
    }
    out
}

/// AWS が受け付けない値（docs/69 e14・2026-11-16 利用者判断: 小さな診断追加）。
///
/// いまは SG の説明の1件だけなので、ここに直接書く。2件目が出たら台帳へ移す
/// （条件つき必須の `REQUIRED_ANY` と同じ道）。
/// 根拠: <https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-ec2-securitygroup.html#cfn-ec2-securitygroup-groupdescription>
/// （2026-11-16 確認・最大255文字・英数字と空白と `._-:/()#,@[]+=&;{}!$*`）
fn invalid_values(doc: &IaCDocument) -> Vec<InvalidValue> {
    const ALLOWED_SYMBOLS: &str = "._-:/()#,@[]+=&;{}!$*";
    let mut out = Vec::new();
    for (id, res) in doc.resources.iter() {
        if res.cfn_type != "AWS::EC2::SecurityGroup" {
            continue;
        }
        // 文字列として確定している値だけ——`Ref` や `Fn::Sub` は実行時まで分からない
        let Some(CfnValue::Str(text)) = res.props().and_then(|b| b.get("GroupDescription")) else {
            continue;
        };
        let bad_char = text
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == ' ' || ALLOWED_SYMBOLS.contains(c)));
        let reason = if bad_char {
            format!("に使えない文字があります（英数字・空白・{ALLOWED_SYMBOLS} だけ）")
        } else if text.chars().count() > 255 {
            "が255文字を超えています".to_string()
        } else {
            continue;
        };
        out.push(InvalidValue {
            logical_id: id.clone(),
            property: "GroupDescription".to_string(),
            reason,
        });
    }
    out
}

/// 正本にもパラメータにも無いものを指している参照（docs/20 §1.5）。
///
/// `Ref` はパラメータや擬似パラメータを指せるので、`Parameters` に宣言された名前と `AWS::*` は
/// 除く——除かないと、正当なテンプレートに毎回警告が出て、警告が読まれなくなる。
fn dangling_references(doc: &IaCDocument) -> Vec<DanglingReference> {
    let declared: BTreeSet<String> = doc
        .other_sections
        .get("Parameters")
        .and_then(|v| match v {
            CfnValue::Map(m) => Some(m.keys().cloned().collect()),
            _ => None,
        })
        .unwrap_or_default();
    iac_core::relation::derive_references(&doc.resources)
        .into_iter()
        .filter_map(|r| match &r.to {
            ReferenceTarget::Resource(_) => None,
            ReferenceTarget::Unresolved(name) => {
                if name.is_pseudo() || declared.contains(name.as_str()) {
                    return None;
                }
                Some(DanglingReference {
                    from: r.from_logical_id.clone(),
                    property_path: r.property_path.clone(),
                    target: name.as_str().to_string(),
                })
            }
        })
        .collect()
}

/// リソース本体で正本が別に持っているキー（docs/17 §5.1）。`other_attributes` に入っていてはいけない。
///
/// 取り込み側（`import::resource_to_iac`）が同じ3つを先に取り分けることは `tests/export.rs` が
/// 固定している——片方だけ増えると、増えたほうが `other_attributes` に落ちて上書きの入口になる。
pub const RESERVED_ATTRIBUTES: [&str; 3] = ["Type", "Properties", "DependsOn"];

fn resource_to_value(
    id: &LogicalId,
    res: &IaCResource,
    report: &mut ExportReport,
) -> Result<Value, ExportError> {
    // 組み立てる前に見る——`insert` の時点で気付く形だと、上書きが起きる並びのときだけ
    // 検出することになる。二重に持っていること自体が誤り
    for key in &res.other_attributes {
        if RESERVED_ATTRIBUTES.contains(&key.0.as_str()) {
            return Err(ExportError::ReservedAttribute {
                logical_id: id.clone(),
                key: key.0.clone(),
            });
        }
    }

    let mut out = Map::new();
    out.insert("Type".to_string(), Value::String(res.cfn_type.clone()));

    // 未指定なら `Properties` キーごと出さない（docs/17 §3）
    if let Some(bag) = res.props() {
        let mut props = Map::new();
        for (name, value) in bag {
            if ledger::is_read_only(&res.cfn_type, name) {
                // 実 ID・ARN・状態は入力ではない（docs/17 §2）
                report.read_only_omitted.push(OmittedProperty {
                    logical_id: id.clone(),
                    property: name.clone(),
                });
                continue;
            }
            props.insert(name.clone(), cfn_to_value(value, &format!("{id}.{name}"))?);
        }
        out.insert("Properties".to_string(), Value::Object(props));
    }

    match &res.depends_on {
        // 書かれていなかったものを書かない——3つの形をそのまま戻す（docs/17 §5.1）
        DependsOn::Unset => {}
        DependsOn::One(s) => {
            out.insert("DependsOn".to_string(), Value::String(s.clone()));
        }
        DependsOn::Many(v) => {
            out.insert(
                "DependsOn".to_string(),
                Value::Array(v.iter().map(|s| Value::String(s.clone())).collect()),
            );
        }
        DependsOn::Other(v) => {
            out.insert(
                "DependsOn".to_string(),
                cfn_to_value(v, &format!("{id}.DependsOn"))?,
            );
        }
    }

    // `Condition` / `Metadata` / `DeletionPolicy` / 未知の属性も全部（docs/17 §5.1）
    for (key, value) in &res.other_attributes {
        out.insert(key.clone(), cfn_to_value(value, &format!("{id}.{key}"))?);
    }
    Ok(Value::Object(out))
}

/// `CfnValue` → JSON の唯一の経路（取り込み側の `value_to_cfn` と対）。台帳を引かない。
pub fn cfn_to_value(v: &CfnValue, at: &str) -> Result<Value, ExportError> {
    Ok(match v {
        CfnValue::Null => Value::Null,
        CfnValue::Bool(b) => Value::Bool(*b),
        CfnValue::Str(s) => Value::String(s.clone()),
        // 字面をそのまま戻す（docs/18 §3.5）。`f64` を経由すると `1.50` が `1.5` になる。
        // `arbitrary_precision` なので、字面からの読み直しが元の字面を保つ
        CfnValue::Num(n) => {
            let raw = n.as_str();
            match serde_json::from_str::<Value>(raw) {
                Ok(value @ Value::Number(_)) => value,
                _ => {
                    return Err(ExportError::BadNumber {
                        at: at.to_string(),
                        raw: raw.to_string(),
                    });
                }
            }
        }
        CfnValue::List(items) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| cfn_to_value(item, &format!("{at}[{i}]")))
                .collect::<Result<_, _>>()?,
        ),
        CfnValue::Map(map) => Value::Object(map_to_value(map, at)?),
        CfnValue::Expr(e) => expr_to_value(e, at)?,
    })
}

fn map_to_value(
    map: &BTreeMap<String, CfnValue>,
    at: &str,
) -> Result<Map<String, Value>, ExportError> {
    let mut out = Map::new();
    for (k, v) in map {
        out.insert(k.clone(), cfn_to_value(v, &format!("{at}.{k}"))?);
    }
    Ok(out)
}

fn expr_to_value(e: &CfnExpr, at: &str) -> Result<Value, ExportError> {
    let mut out = Map::new();
    match e {
        CfnExpr::Ref(name) => {
            out.insert("Ref".to_string(), Value::String(name.to_string()));
        }
        // 配列形（CFn の標準）に寄せる。短縮形 `"A.B"` だったかは持っていないが、
        // docs/17 §3 は参照式を構造として比較するので、正規形をひとつ決めればよい
        CfnExpr::GetAtt {
            logical_id,
            attribute,
        } => {
            out.insert(
                "Fn::GetAtt".to_string(),
                Value::Array(vec![
                    Value::String(logical_id.to_string()),
                    Value::String(attribute.clone()),
                ]),
            );
        }
        CfnExpr::Sub { template, vars } => {
            let value = if vars.is_empty() {
                // 空の変数表を書き足さない。`["...", {}]` は元と違う形
                Value::String(template.clone())
            } else {
                Value::Array(vec![
                    Value::String(template.clone()),
                    Value::Object(map_to_value(vars, at)?),
                ])
            };
            out.insert("Fn::Sub".to_string(), value);
        }
        // 解釈できなかった組み込み関数は、取り込んだ形のまま持っている
        CfnExpr::Other(value) => return cfn_to_value(value, at),
    }
    Ok(Value::Object(out))
}
