//! 入力を正本の値に変える（docs/18 §5.5）。
//!
//! 純関数にしてある——何が正しい入力かの判断を egui の中に書くと、起動しないと確かめられない。
//! ここは `文字列 → CfnValue` の変換と拒否だけを持ち、書き込みは呼び側が行う。
//!
//! - 字面を変えない。数は `NumLexeme` で入力の字面のまま持つ（docs/18 §3.5。`1.50` を `f64` へ
//!   通すと `1.5` になる）。
//! - ウィジェットはいまの値でも決まる。台帳が `string` でも参照式（`{ "Ref": "..." }`）が来るので、
//!   いまの値が往復できるときだけその型の欄を使い、できなければ生の JSON 編集へ落とす
//!   （判断は [`edit_widget`] の1か所）。表示と読み取りで同じ欄を使うことは [`EditSession`] が保証する。
//! - `secret`（`MasterUserPassword`）は保持していないので編集できない。`may-secret`（`UserData`）は
//!   編集できるが既存の値は見せず（`inspector::display_value` がマスクする）、欄は空から始まる。
//!   「入れなければそのまま」は型で表す（[`Committed::Unchanged`]）——全欄をまとめて確定したとき、
//!   触っていない値が空文字で潰れない。

use iac_core::IaCDocument;
use iac_core::cfn::{CfnValue, LogicalId, NumLexeme, PropertyBag};
use iac_core::ledger::{PropType, PropertyDef, ScalarType, Sensitivity};
use sim_core::catalog::Catalog;

use crate::play::ui::inspector::{Widget, widget_for};

/// 入力を受け付けなかった理由。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// このプロパティは編集できない（`readOnly` / `📦保持のみ` / 秘密）
    NotEditable { why: NotEditable },
    /// 数として読めない
    NotANumber { input: String },
    /// 真偽値として読めない
    NotABool { input: String },
    /// 候補にない値（`Select` / `SelectList`）。
    ///
    /// `Vec<String>` で持つ——候補は台帳の `enum` だけでなく `VARIANT_RULES` の宣言からも来る
    NotInList { input: String, allowed: Vec<String> },
    /// JSONとして読めない
    BadJson { detail: String },
    /// 必須なので空にできない（docs/18 §5.5）
    RequiredCannotBeEmpty,
    /// 伏せた子を元へ戻せない（docs/60 段5）。伏せた値を含む形を変えられた（親を消した／別の型に
    /// した／`[*]` を並べ替えた／その要素を打ち替えた）。通すと伏せた値が消えるか別の要素へ移るので、
    /// 確定そのものを断る。
    HiddenValueCannotBeRestored { lost: Vec<String> },
}

/// なぜ編集できないか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotEditable {
    /// 実物でも設定できない出力値
    ReadOnly,
    /// 📦保持のみ。実物では設定できるがシムに効かないので、
    /// 触らせると「設定した効果がある」と学ばせて嘘を教える（docs/18 §5.5.1）
    HeldOnly,
    /// 秘密の本文は保持していないので、入れる先が無い
    SecretNotHeld,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::NotEditable { why } => write!(f, "{}", why.text()),
            // 入力値を文言に混ぜない（欄に見えている）。次にすることを言う
            EditError::NotANumber { .. } => write!(f, "数字を入れてください"),
            EditError::NotABool { .. } => write!(f, "true か false を入れてください"),
            EditError::NotInList { allowed, .. } => {
                write!(f, "候補から選んでください: {}", allowed.join(" / "))
            }
            // serde の内部エラーを出さない——`expected value at line 1 column 3` は
            // 直し方を教えてくれない
            EditError::BadJson { .. } => write!(f, "JSONの形が違います"),
            EditError::RequiredCannotBeEmpty => write!(f, "空にできません"),
            // 伏せた欄の位置は出す（どこを戻せばよいか分かる）が、中身は出さない
            EditError::HiddenValueCannotBeRestored { lost } => write!(
                f,
                "伏せてある欄（{}）を戻せません。その周りを元の形に戻してください",
                lost.join(" / ")
            ),
        }
    }
}

impl std::error::Error for EditError {}

impl NotEditable {
    /// 画面に出す理由。理由ごとに文言を変える——同じ文にすると、
    /// 「実物でも設定できない」のか「まだシムに効かないだけ」なのかが読めない。
    pub fn text(self) -> &'static str {
        match self {
            NotEditable::ReadOnly => "実物でも設定できない値です（読み取り専用）",
            // `readOnly` と混ぜない——実物では設定できる。効かないのはこちらの都合で、
            // 実装して ✅ へ上げれば編集できるようになる（docs/18 §5.5.1）
            NotEditable::HeldOnly => {
                "保持のみのため詳細表示だけです（予測に効かないので編集できません）"
            }
            NotEditable::SecretNotHeld => "秘密の本文は保持していないので編集できません",
        }
    }
}

/// いま編集できるか（純関数）。できないなら理由つき。
///
/// `createOnly` は止めない（docs/54 §11）——ここで編むのはテンプレートで、`createOnly` は
/// 「変えるとデプロイ時に置き換えになる」という意味であって書けないという意味ではない
/// （止めると `websocket` の API Gateway が手で作れない）。意味はバッジで言う
/// （[`crate::play::ui::inspector::Badge::CreateOnly`]）。
pub fn editable(def: &PropertyDef) -> Result<(), NotEditable> {
    use iac_core::ledger::Editability;

    // 秘密の本文は保持していないので、フラグ以前に入れる先が無い
    if def.sensitivity == Sensitivity::Secret {
        return Err(NotEditable::SecretNotHeld);
    }
    // どの規則で止まるかは台帳が決める（`PropertyDef::editability`）。ここは文言を選ぶだけ——
    // `state` や `flags` を読み直すと、表示と理由が別々に育って食い違う
    match def.editability() {
        Editability::ReadOnly => Err(NotEditable::ReadOnly),
        Editability::HeldOnly => Err(NotEditable::HeldOnly),
        // 止めない（上記）——代償はデプロイ時の置き換えで、バッジが言う
        Editability::CreateOnly | Editability::Editable => Ok(()),
    }
}

/// 入力を消す（プロパティごと削除する）ことが許されるか。
///
/// `required` は空にできない（docs/18 §5.5）——実物で必須なので、
/// 消したテンプレートはデプロイできない。
pub fn clearable(def: &PropertyDef) -> Result<(), EditError> {
    editable(def).map_err(|why| EditError::NotEditable { why })?;
    if def.flags.required {
        return Err(EditError::RequiredCannotBeEmpty);
    }
    Ok(())
}

/// いまの値も見てウィジェットを決める（純関数）。
///
/// 台帳が `string` と言っていても、そこに `Ref` が来ることがある。
/// 往復できない値は生の JSON で編集する（型どおりの欄に出すと参照式が文字列へ潰れる）。
/// `catalog` は [`iac_core::plan::field_choices`] へ渡すだけで、ここでは解釈しない。
///
/// 欄をカタログで閉じない（docs/22 §4.2）——正本は実 AWS で有効な値を何でも持てなければ
/// ならない（CDK 書き出しと取り込みのため）。カタログはシムが再現できる型でしかないので、
/// 閉じると `p4d.24xlarge` が書けない。閉じてよいのは `Architectures` のように実 AWS の値域
/// そのものを宣言しているものだけ（判断は `field_choices`）。シムが再現できる値は字で言う
/// （[`reproducible_note`]）。
pub fn edit_widget(def: &PropertyDef, value: Option<&CfnValue>, catalog: &Catalog) -> Widget {
    // 台帳が候補を落としているもの（`Architectures` の要素など）を規則の宣言から補う。
    // ここでリストを作らない（`plan` が唯一の出どころ）
    let widget = match iac_core::plan::field_choices(def.service, def.name, catalog) {
        // 正本へ書く形は台帳の型が決める（リストなら要素1のリスト）。候補外の値が来ても
        // `round_trips` が偽になって生の JSON へ落ちるだけで、値は失わない
        Some(allowed) => match &def.ty {
            iac_core::ledger::PropType::List(_) => Widget::SelectList(allowed),
            _ => Widget::Select(allowed),
        },
        None => widget_for(&def.ty),
    };
    match value {
        // 未設定なら往復するものが無いので、型どおりの欄でよい
        None => widget,
        Some(v) if round_trips(&widget, v) => widget,
        Some(_) => Widget::RawJson,
    }
}

/// この値をこのウィジェットで出して読み直せるか。
fn round_trips(widget: &Widget, value: &CfnValue) -> bool {
    match (widget, value) {
        (Widget::Text, CfnValue::Str(_)) => true,
        (Widget::Number, CfnValue::Num(_)) => true,
        (Widget::Checkbox, CfnValue::Bool(_)) => true,
        // 候補の外の値は往復しない——読み直しで拒否され、触っていないのに保存できなくなる
        (Widget::Select(allowed), CfnValue::Str(s)) => allowed.iter().any(|a| a == s),
        (Widget::ScalarList(scalar), CfnValue::List(items)) => {
            items.iter().all(|i| is_scalar(*scalar, i))
        }
        // 要素1のリストで、中身が候補に在るときだけ（docs/22 §4.2 決定4）。
        // 空・複数・候補外は往復しないので生のJSONへ落ちる——取り込みの規則と同じ
        (Widget::SelectList(allowed), CfnValue::List(items)) => match items.as_slice() {
            [CfnValue::Str(s)] => allowed.iter().any(|a| a == s),
            _ => false,
        },
        // `Key`/`Value` だけの要素ばかりのときだけ（docs/27 §3.1）。未知フィールドを守るのはここ
        // ——`{"Key","Value","Extra"}` や `{"Fn::If": …}` が混ざったら生 JSON へ落とす。フォームは
        // 知らないフィールドを書き戻せない（フォームの中で保つより、生 JSON で全部見せるほうが安全）
        (Widget::TagList, CfnValue::List(items)) => items.iter().all(is_plain_tag),
        // 生のJSONは何でも往復する（`cfn_to_value` が通る限り）
        (Widget::RawJson, _) => true,
        _ => false,
    }
}

/// `{"Key": "…", "Value": "…"}` ちょうどか（docs/27 §3.1）。
///
/// `len() == 2` を落とさないこと——落とすと未知フィールドを持つ要素が
/// フォームへ入り、書き戻しで消える。
fn is_plain_tag(value: &CfnValue) -> bool {
    let CfnValue::Map(m) = value else {
        return false;
    };
    m.len() == 2
        && matches!(m.get("Key"), Some(CfnValue::Str(_)))
        && matches!(m.get("Value"), Some(CfnValue::Str(_)))
}

/// フォームの1行。順序は `Vec` が持つ（docs/27 §3.0.1）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagRow {
    pub key: String,
    pub value: String,
}

/// 入力欄の字面（JSON）から行を作る。純関数。
///
/// 形が違えば `None`（入力中は一時的に壊れうるので、呼ぶ側が生 JSON へ落とせるように）。
/// 重複する `Key` を畳まない・並べ替えない（docs/27 §3.0.1）——`Vec` のまま運ぶ。
pub fn tag_rows(input: &str) -> Option<Vec<TagRow>> {
    let serde_json::Value::Array(items) = serde_json::from_str(input).ok()? else {
        return None;
    };
    items
        .iter()
        .map(|item| {
            let obj = item.as_object()?;
            if obj.len() != 2 {
                return None;
            }
            Some(TagRow {
                key: obj.get("Key")?.as_str()?.to_string(),
                value: obj.get("Value")?.as_str()?.to_string(),
            })
        })
        .collect()
}

/// 行から入力欄の字面（JSON）を作る。純関数。[`tag_rows`] の逆。
///
/// 空の行も落とさない——打っている途中の行が消えると入力できない。
pub fn tags_json(rows: &[TagRow]) -> String {
    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "Key": r.key,
                "Value": r.value,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::Value::Array(items)).unwrap_or_else(|_| "[]".into())
}

fn is_scalar(scalar: ScalarType, value: &CfnValue) -> bool {
    matches!(
        (scalar, value),
        (ScalarType::Str, CfnValue::Str(_))
            | (ScalarType::Int | ScalarType::Num, CfnValue::Num(_))
            | (ScalarType::Bool, CfnValue::Bool(_))
    )
}

/// その欄の中身の形を1行で言う（純関数・docs/38 §5.3・段3）。
///
/// `hint_for` の中に入れない（docs/38 §5.3）——欄の薄字は折り返せないので、欄の下に出す。
///
/// `(リソース型, 要素型)` で引く——名前だけで引くと、
/// `EphemeralStorage` に別のリソースの必須が出る（docs/38 §3.3）。
///
/// 必須は1件だけ名指しして、残りは数で言う——全部並べると最長125文字になり、1行に収まらない。
///
/// | 場合 | 出すもの |
/// |---|---|
/// | 必須が1件 | `EphemeralStorage ・必須: Size ・1項目` |
/// | 必須が複数 | `AuthenticateOidcConfig ・必須: AuthorizationEndpoint ほか4 ・7項目` |
/// | 必須が無い | `Tag ・必須なし ・2項目`——空を隠さない（欄が出ないと「読み込み中」に見える） |
/// | 要素スキーマが無い | `None`——`ConnectionMode` のように名前付きなのに実物が文字列なものが在る（docs/38 §3.4） |
///
/// 打ち始めるための取っ掛かりであって、仕様書ではない（全部は生 JSON 欄が見せる）。
pub fn element_shape(def: &PropertyDef) -> Option<String> {
    // 名前付きの型だけ（`array<Tag>` の中身も見る）
    let name = match &def.ty {
        PropType::Named(n) | PropType::List(PropType::Named(n)) => n,
        _ => return None,
    };
    let fields = iac_core::ledger::element_fields(def.cfn_type, name);
    // 無いものを推測で埋めない（docs/38 §3.4）。出せないなら何も出さない
    if fields.is_empty() {
        return None;
    }
    let required: Vec<&str> = fields
        .iter()
        .filter(|f| f.required)
        .map(|f| f.field)
        .collect();
    let head = match required.split_first() {
        // 「必須なし」と書く——欄を出さないと「読み込み中」に見える
        None => "必須なし".to_string(),
        Some((first, [])) => format!("必須: {first}"),
        // 1件だけ名指しして、残りは数
        Some((first, rest)) => format!("必須: {first} ほか{}", rest.len()),
    };
    Some(format!("{name} ・{head} ・{}項目", fields.len()))
}

/// 空の欄に薄字で出す例。
///
/// 既定値を入れてはいけない——入れた状態でフォーカスアウトすると `input != initial` で確定し、
/// 誰も選んでいない値が正本へ書かれる（docs/20 §1.2）。表示だけのヒントにする。
/// 形が分からないと打ちようがない欄に出す。
pub fn hint_for(def: &PropertyDef, widget: &Widget) -> Option<String> {
    use iac_core::ledger::PropType;
    let shape: &'static str = match widget {
        Widget::RawJson => match &def.ty {
            // `Key`/`Value` は `Tags` の形であって、`List(Named)` 一般の形ではない（要素の形は
            // `Named` ごとに違う）。具体例は形が分かっているものだけ。名前で見分けるのは、
            // ヒントが表示だけだから。短く——長いと欄からはみ出す
            PropType::List(_) if def.name == "Tags" => r#"[{"Key":"…","Value":"…"}]"#,
            // 中身の形が分からない並び。「並びである」ことだけ言う
            PropType::List(_) => r#"[{…}, {…}]"#,
            PropType::Named(_) | PropType::Opaque | PropType::Union => r#"{"…": "…"}"#,
            _ => r#""…" / 123 / true"#,
        },
        // スカラーの並びは1行1件（Shift+Enterで改行）
        Widget::ScalarList(_) => "1行に1つ（Shift+Enterで改行）",
        // 自由入力の欄にヒントは出さない——欄の中は折り返せないので、長い案内
        // （[`reproducible_note`]）は欄の下に出す。欄の中は短い形の見本だけ
        Widget::Text | Widget::Number => return None,
        // 候補は欄そのものが見せる。`TagList` も `Key` と `Value` の欄が並ぶので要らない
        Widget::Checkbox | Widget::Select(_) | Widget::SelectList(_) | Widget::TagList => {
            return None;
        }
    };
    Some(shape.to_string())
}

/// シムが再現できる値を字で言う（docs/22 §4.2）。欄を候補で閉じない代わりに言う。
/// 制限ではない——`p4d.24xlarge` と打てばそのまま正本に入り、書き出しにも出る（シムの建物が
/// 変わらないだけ）。
///
/// 字面の出どころは [`iac_core::plan::variant_spellings`] の1本で、射影の報告
/// （`crate::iac::projection`）と同じものが出る。`Select` / `SelectList` は欄が候補を見せるので出さない。
pub fn reproducible_note(def: &PropertyDef, widget: &Widget, catalog: &Catalog) -> Option<String> {
    match widget {
        // 生の JSON 欄にも出す（参照式が入った `InstanceType` はここへ落ちる）
        Widget::Text | Widget::Number | Widget::RawJson => {
            let spellings = iac_core::plan::variant_spellings(def.service, def.name, catalog)?;
            Some(format!(
                "予測に反映できるのは {}",
                iac_core::plan::summarize_spellings(&spellings)
            ))
        }
        Widget::Checkbox
        | Widget::Select(_)
        | Widget::SelectList(_)
        | Widget::ScalarList(_)
        | Widget::TagList => None,
    }
}

/// 1回の編集。出す欄と読み方を同じものに固定する。
///
/// 別々に決めると、出した文字列が読み直せない（参照式を JSON で出して文字列として読む）。
#[derive(Debug, Clone, PartialEq)]
pub struct EditSession {
    /// この編集で使う欄
    pub widget: Widget,
    /// 欄の初期値
    pub initial: String,
    /// いまの値が型どおりでない（参照式など）ので生のJSONで編集している
    pub as_raw_json: bool,
    /// 既存の値を隠して空欄にした（`may-secret`）。
    ///
    /// このとき空のまま確定しても何も変えない（見えていない値を空文字で潰さない）
    pub masked: bool,
    /// 伏せた子と、その元の値（docs/60 段5）。
    ///
    /// `has-sensitive-child` は行ごと伏せない（`ModelArn` のような無害な設定まで見えなくなる）
    /// ——子だけ抜いた JSON を見せ、確定のときに元へ戻す。打った値より元の値が勝つ。
    /// 空なら普通の編集。
    hidden_children: Vec<(&'static str, CfnValue)>,
    /// 伏せたときに実際に抜けた位置（`DataSourceConfiguration[0].Prompt` など）。
    /// 確定のときに「戻せた位置」と突き合わせ、合わなければ確定を拒む。
    hidden_at: Vec<String>,
}

/// 確定した結果。「変えない」を値で表す——
/// 呼び側の注意に任せると、全欄をまとめて確定した瞬間に潰れる。
#[derive(Debug, Clone, PartialEq)]
pub enum Committed {
    /// 何も変えない。隠した値を空のまま確定したとき
    Unchanged,
    /// この値に置き換える
    Set(CfnValue),
}

/// 編集を始める。編集できなければ理由を返す。
///
/// `catalog` は [`edit_widget`] へそのまま渡すだけ（候補の出どころ）。
pub fn begin(
    def: &PropertyDef,
    value: Option<&CfnValue>,
    catalog: &Catalog,
) -> Result<EditSession, NotEditable> {
    editable(def)?;
    let widget = edit_widget(def, value, catalog);
    let as_raw_json = widget == Widget::RawJson && !matches!(widget_for(&def.ty), Widget::RawJson);
    // 伏せる子が在れば、その元の値を持っておく（確定のときに書き戻す。画面へは渡らない）
    let mut hidden_children: Vec<(&'static str, CfnValue)> = Vec::new();
    let mut hidden_at: Vec<String> = Vec::new();
    if def.sensitivity == Sensitivity::HasSensitiveChild
        && let Some(v) = value
    {
        for sp in iac_core::ledger::sensitive_paths(def.cfn_type, def.name) {
            if sp.sensitivity == Sensitivity::Normal {
                continue;
            }
            // 実際に抜けた位置を数えておく——確定のときに突き合わせる
            let mut probe = v.clone();
            let at = probe.remove_at(sp.path);
            if at.is_empty() {
                // 抜けるものが無ければ、戻すものも無い（元から書かれていない）
                continue;
            }
            hidden_at.extend(at);
            hidden_children.push((sp.path, v.clone()));
        }
    }
    Ok(EditSession {
        initial: initial_input(def, &widget, value),
        widget,
        as_raw_json,
        // 感度で決まる（値の有無ではない）——値が無いときに空で確定して
        // 空文字のプロパティを作るのも、意図した操作ではない
        masked: def.sensitivity == Sensitivity::MaySecret,
        hidden_children,
        hidden_at,
    })
}

impl EditSession {
    /// 入力を正本の値に変える。始めたときと同じ欄で読む。
    ///
    /// 隠した値を空のまま確定したら何も変えない（[`Committed::Unchanged`]）。
    /// 空文字は「削除」でもない——消すなら [`clearable`] を通してプロパティごと削除する。
    pub fn commit(&self, input: &str) -> Result<Committed, EditError> {
        if self.masked && input.trim().is_empty() {
            return Ok(Committed::Unchanged);
        }
        let mut value = parse_as(&self.widget, input)?;
        // 伏せた子を元へ戻す（docs/60 段5）。打った値より元の値が勝つ
        let mut restored: Vec<String> = Vec::new();
        for (path, original) in &self.hidden_children {
            restored.extend(value.restore_at(path, original));
        }
        // 戻しきれなかったら確定しない（`HiddenValueCannotBeRestored`）——「見えない値は変更させない」
        // は「壊させない」まで含む
        restored.sort();
        let mut expected = self.hidden_at.clone();
        expected.sort();
        if restored != expected {
            return Err(EditError::HiddenValueCannotBeRestored {
                lost: expected
                    .into_iter()
                    .filter(|p| !restored.contains(p))
                    .collect(),
            });
        }
        Ok(Committed::Set(value))
    }
}

/// ウィジェットの種類に沿って読む。台帳を引かない（判断は [`edit_widget`] が済ませている）。
pub fn parse_as(widget: &Widget, input: &str) -> Result<CfnValue, EditError> {
    let trimmed = input.trim();
    match widget {
        Widget::Text => Ok(CfnValue::Str(input.to_string())),
        Widget::Number => number(trimmed),
        Widget::Checkbox => match trimmed {
            "true" => Ok(CfnValue::Bool(true)),
            "false" => Ok(CfnValue::Bool(false)),
            other => Err(EditError::NotABool {
                input: other.to_string(),
            }),
        },
        // 要素1のリストで持つ（docs/22 §4.2 決定4——読むのも要素1だけ）
        Widget::SelectList(allowed) => {
            if allowed.iter().any(|a| a == trimmed) {
                Ok(CfnValue::List(vec![CfnValue::Str(trimmed.to_string())]))
            } else {
                Err(EditError::NotInList {
                    input: trimmed.to_string(),
                    // 候補は規則の宣言から来る（`plan::field_choices`）ので、
                    // ここで並べ直さない
                    allowed: allowed.clone(),
                })
            }
        }
        Widget::Select(allowed) => {
            if allowed.iter().any(|a| a == trimmed) {
                Ok(CfnValue::Str(trimmed.to_string()))
            } else {
                Err(EditError::NotInList {
                    input: trimmed.to_string(),
                    allowed: allowed.clone(),
                })
            }
        }
        // 1行1要素。空行は落とす（末尾の改行で空要素を作らない）
        Widget::ScalarList(scalar) => {
            let mut items = Vec::new();
            for line in input.lines().filter(|l| !l.trim().is_empty()) {
                items.push(scalar_value(*scalar, line.trim())?);
            }
            Ok(CfnValue::List(items))
        }
        // 字面は JSON（[`tags_json`] が作る）なので、生の JSON と同じ検証を通す
        // （フォームでも壊れた字面が一時的に入りうる）
        Widget::TagList | Widget::RawJson => {
            let value: serde_json::Value =
                serde_json::from_str(trimmed).map_err(|e| EditError::BadJson {
                    detail: e.to_string(),
                })?;
            // 取り込みと同じ経路で `CfnValue` にする（`Ref` などの組み込み関数も同じに読む）
            crate::iac::import::value_to_cfn(&value, "編集").map_err(|e| EditError::BadJson {
                detail: e.to_string(),
            })
        }
    }
}

/// 数は入力の字面のまま持つ（docs/18 §3.5）。
///
/// `f64` を経由すると `1.50` が `1.5` になる。
fn number(input: &str) -> Result<CfnValue, EditError> {
    NumLexeme::parse(input)
        .map(CfnValue::Num)
        .map_err(|_| EditError::NotANumber {
            input: input.to_string(),
        })
}

fn scalar_value(scalar: ScalarType, input: &str) -> Result<CfnValue, EditError> {
    match scalar {
        ScalarType::Str => Ok(CfnValue::Str(input.to_string())),
        ScalarType::Int | ScalarType::Num => number(input),
        ScalarType::Bool => match input {
            "true" => Ok(CfnValue::Bool(true)),
            "false" => Ok(CfnValue::Bool(false)),
            other => Err(EditError::NotABool {
                input: other.to_string(),
            }),
        },
    }
}

/// 編集欄の初期値（純関数）。
///
/// `may-secret` は空から始める（既存の値を出すとマスクの意味が無い）。
/// `widget` は [`edit_widget`] が決めたもの——型から決め直すと読み方とずれる。
pub fn initial_input(def: &PropertyDef, widget: &Widget, value: Option<&CfnValue>) -> String {
    if def.sensitivity == Sensitivity::MaySecret {
        return String::new();
    }
    let Some(value) = value else {
        return String::new();
    };
    // 子に秘密が混ざりうる行は、その子だけ抜いて見せる（docs/60 段5。確定のときに戻る）
    let hidden;
    let value = if def.sensitivity == Sensitivity::HasSensitiveChild {
        let mut v = value.clone();
        for sp in iac_core::ledger::sensitive_paths(def.cfn_type, def.name) {
            if sp.sensitivity != Sensitivity::Normal {
                v.remove_at(sp.path);
            }
        }
        hidden = v;
        &hidden
    } else {
        value
    };
    match (widget, value) {
        (Widget::ScalarList(_), CfnValue::List(items)) => {
            items.iter().map(one_line).collect::<Vec<_>>().join("\n")
        }
        // 要素1のリストから中身だけ出す——`["arm64"]` ではなく `arm64` を選ばせる。
        // 要素1でない値は `round_trips` が偽になって生のJSONへ回るので、ここへ来ない
        (Widget::SelectList(_), CfnValue::List(items)) => match items.as_slice() {
            [only] => one_line(only),
            _ => String::new(),
        },
        // 字面はJSON——行はここから `tag_rows` が作る（docs/27 §3.0.1）
        (Widget::TagList | Widget::RawJson, v) => pretty_json(v),
        (_, v) => one_line(v),
    }
}

/// 1行で書ける値の字面。
///
/// 来るのは往復できるスカラーだけ（`Null` や参照式は `edit_widget` が生の JSON へ回す）。
/// それでも受け皿を残すのは、`round_trips` に枝が増えたときに黙って別物へ潰さないため。
fn one_line(v: &CfnValue) -> String {
    match v {
        CfnValue::Str(s) => s.clone(),
        CfnValue::Num(n) => n.as_str().to_string(),
        CfnValue::Bool(b) => b.to_string(),
        other => pretty_json(other),
    }
}

fn pretty_json(v: &CfnValue) -> String {
    crate::iac::export::cfn_to_value(v, "編集")
        .ok()
        .and_then(|j| serde_json::to_string_pretty(&j).ok())
        // 読めない値でも欄を空にしない（消したように見える）
        .unwrap_or_else(|| format!("{v:?}"))
}

/// 型が変わる編集か（盤面の見た目が変わりうる）。
///
/// バリアントを決めるプロパティ（`InstanceType` 等）を変えると、建物の絵と容量が変わる。
/// 判断は `iac_core::plan` の表を引く。決め手は1つとは限らない（docs/22 §4.2）ので、列のどれかに
/// 当たれば真。これで射影を分岐させない（[`Editing::replan`] の注記）。
pub fn changes_the_board(service: &str, property: &str) -> bool {
    iac_core::plan::variant_rules()
        .iter()
        .any(|(s, names)| *s == service && names.contains(&property))
}

// =============================================================================
// 正本へ書き戻す
// =============================================================================

/// 正本を書き換える（`Committed::Set` のときだけ）。
///
/// `Unchanged` も受け取って何もしない——`Set` だけを取り出す形だと、`Unchanged` を忘れた実装が通る。
/// 返るのは変えたか。リソースが正本に無ければ何もしない（false）。
pub fn apply_to(
    document: &mut IaCDocument,
    logical_id: &LogicalId,
    property: &str,
    committed: Committed,
) -> bool {
    let Committed::Set(value) = committed else {
        return false;
    };
    let Some(resource) = document.resources.get_mut(logical_id) else {
        return false;
    };
    // `Properties` が無いリソースにも書ける（既定だけのSQS等に足す）。
    // 経路で置く（docs/60）——`property` は入れ子の経路（`ModelSource.CopyFrom`）のことがあり、
    // 平らに入れるとトップレベルに不正な名前のプロパティが生える
    iac_core::cfn::insert_at(
        resource.properties.get_or_insert_with(PropertyBag::new),
        property,
        value,
    )
}

/// プロパティごと消す（`clearable` を通ったとき）。
pub fn remove_from(document: &mut IaCDocument, logical_id: &LogicalId, property: &str) -> bool {
    // 経路で消す（docs/60。平らな `remove` だと入れ子の経路で黙って何もしない）。
    // 空になった親も畳む（`remove_at`）
    document
        .resources
        .get_mut(logical_id)
        .and_then(|r| r.properties.as_mut())
        .is_some_and(|bag| iac_core::cfn::remove_at(bag, property))
}

// 1リソースぶんのバリアントを導いて盤面へ当てる関数はここに置かない（docs/22 §4.2）——
// 正本 → 盤面の経路は `iac::projection::apply_document_to_board` の1本だけ。

// =============================================================================
// 画面が持つ編集の状態
// =============================================================================

/// いま編集しているプロパティ（一度に1つ）。
///
/// 複数同時に開かない——どれを確定したのかが画面から分からなくなる。
#[derive(bevy::prelude::Resource, Default)]
pub struct EditTarget(pub Option<Editing>);

/// 開いている編集1つ。
#[derive(Debug, Clone)]
pub struct Editing {
    pub logical_id: LogicalId,
    pub property: &'static str,
    pub session: EditSession,
    /// 入力欄の中身（初期値は `session.initial`）
    pub input: String,
    /// 直前の確定で出た理由（押しても何も起きないを防ぐ）
    pub error: Option<String>,
    /// この編集が盤面の見た目を変えうるか（[`changes_the_board`]）。
    ///
    /// 始めるときに1度だけ決める（確定のたびに引き直すと、開いた行と確定した行の判断が別々に育つ）。
    /// `replan: true` が飛ぶのは確定の瞬間だけ（docs/18 §5.8 受入7）。
    ///
    /// 盤面の当て方を分岐させる印ではない（docs/22 §4.2）——射影
    /// （[`crate::iac::projection::apply_document_to_board`]）は確定のたびに全ノードへ当て直すので、
    /// [`apply_action`] はこの印を読まない。分岐に載せると、決め手を1つ取りこぼしただけで盤面が追随しない
    pub replan: bool,
}

impl Editing {
    /// 開始する。
    pub fn start(
        logical_id: LogicalId,
        property: &'static str,
        session: EditSession,
        replan: bool,
    ) -> Self {
        Self {
            logical_id,
            property,
            input: session.initial.clone(),
            session,
            error: None,
            replan,
        }
    }

    /// 選んだ値で始める（`Select` / `Checkbox`）。
    ///
    /// 押した時点で値が決まっているので、選ばれた値から始める——`start` してから呼び側が
    /// `input` を書き換える形だと、忘れたとき初期値のまま確定する。
    pub fn picked(
        logical_id: LogicalId,
        property: &'static str,
        session: EditSession,
        replan: bool,
        chosen: String,
    ) -> Self {
        Self {
            input: chosen,
            ..Self::start(logical_id, property, session, replan)
        }
    }

    /// この行の編集か。
    pub fn is(&self, logical_id: &LogicalId, property: &str) -> bool {
        &self.logical_id == logical_id && self.property == property
    }
}

/// 描画中に決まった1つの操作。
///
/// 正本を書き換えるのは描画が終わってから——描いている最中に `IaCState` を
/// `&mut` で触ると、同じものを読みながら書くことになる。
#[derive(Debug, Clone)]
pub enum EditAction {
    /// 確定した（`Unchanged` も含む——捨てずに渡す）
    Commit {
        logical_id: LogicalId,
        property: &'static str,
        committed: Committed,
        /// 盤面の見た目が変わりうる（`InstanceType` 等）
        replan: bool,
    },
    /// プロパティごと消す
    Clear {
        logical_id: LogicalId,
        property: &'static str,
        /// 盤面の見た目が変わりうる。消すときも要る（`InstanceType` を消せば既定のタイプへ戻る）
        replan: bool,
    },
}

// =============================================================================
// インライン編集: いつ確定するか（docs/18 §5.8）
// =============================================================================

/// 入力欄で何が起きたか。
///
/// キーコードではなく出来事で表す——egui を通さずに確定の規則を試すため（docs/18 §5.8）。
/// 翻訳は `ui::panels::property_edit` の1か所で、規則はここにしか無い。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditInput {
    /// 選択肢を選んだ・トグルを切り替えた
    Picked,
    /// 文字を入れた。確定ではない
    Typed,
    /// Enter（修飾なし）
    Enter,
    /// Cmd/Ctrl+Enter
    ModEnter,
    /// Shift+Enter。改行を入れるための打鍵
    ShiftEnter,
    /// 保存ボタンを押した
    Saved,
    /// Esc
    Escape,
    /// 欄からフォーカスが外れた
    FocusLost,
}

/// 入力を受けて次にすること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// 確定を試みる。不正なら編集を続ける（閉じない）
    Commit,
    /// 取消。`input` を捨てて閉じる
    Cancel,
    /// 編集を続ける（正本もシムも触らない）
    Keep,
}

/// この入力で確定するか（純関数・docs/18 §5.8「確定の規則」）。
///
/// | 入力 | 確定 |
/// |---|---|
/// | 選択肢・トグル | 即時 |
/// | 数値・単行文字列・スカラーの並び | Enter |
/// | JSON | Cmd/Ctrl+Enter か保存ボタン（改行を入力するので Enter は使えない） |
/// | フォーカスアウト | 試みる（妥当なら確定・不正なら編集状態を残す——判断は [`respond`]） |
/// | Esc | 取消 |
///
/// `Commit` は「確定を試みる」であって「閉じる」ではない——不正な値を黙って捨てる・書くのを
/// [`respond`] の側で塞いである。
pub fn trigger_of(widget: &Widget, input: EditInput) -> Trigger {
    match input {
        EditInput::Escape => Trigger::Cancel,
        EditInput::FocusLost | EditInput::Saved | EditInput::ModEnter => Trigger::Commit,
        // 改行を入れる打鍵。複数行の欄（並び・JSON）でこれを確定にすると、
        // 2件目を足す手立てが無くなる
        EditInput::ShiftEnter => Trigger::Keep,
        // 1文字ごとに確定しない（docs/18 §5.8「確定前は正本もシムも変えない」）
        EditInput::Typed => Trigger::Keep,
        EditInput::Picked => match widget {
            // 押した時点で値が決まっているので、確定を待たせる理由が無い。
            // 候補を持つ欄はここへ全部並べる——漏れると `_ => Keep` に落ちて「選んでも何も起きない」
            Widget::Select(_) | Widget::SelectList(_) | Widget::Checkbox => Trigger::Commit,
            // `TagList` はここ——行を足しただけで確定すると空の `Key` が正本へ入る。保存で確定する
            Widget::Text
            | Widget::Number
            | Widget::ScalarList(_)
            | Widget::TagList
            | Widget::RawJson => Trigger::Keep,
        },
        EditInput::Enter => match widget {
            // JSON だけ Enter を奪わない（改行を入力する）
            Widget::RawJson => Trigger::Keep,
            _ => Trigger::Commit,
        },
    }
}

/// この行に入力欄を出すか（純関数・docs/18 §5.8 受入8）。
///
/// `None` なら欄そのものを出さない（効かない欄は壊れているように見える）。落ちるのは実行フェーズと
/// いま編集できない行（`📦保持のみ` / `readOnly` / 秘密）。
///
/// `editable_now` は行を組んだときの判断（`PropertyRow::editable_now`。紐付く実体が無ければ偽・
/// docs/18 §5.7）——ここで引き直さない。
pub fn inline_session(
    def: &PropertyDef,
    in_design: bool,
    editable_now: bool,
    current: Option<&CfnValue>,
    catalog: &Catalog,
) -> Option<EditSession> {
    if !in_design || !editable_now {
        return None;
    }
    begin(def, current, catalog).ok()
}

/// 別の行が編集の対象を取る——開いていた行を先に確定してから入れ替える。
///
/// 入れ替えるだけだと、打っていた値が確定されずに消える（押した行が先に描かれると、元の欄は
/// フォーカスが外れたことを知る前に対象を失う）。確定できなかった値（不正な入力）は捨てる。
pub fn take_over(target: &mut EditTarget, next: Editing) -> Option<EditAction> {
    let decided = match &target.0 {
        Some(open) if !open.is(&next.logical_id, next.property) => {
            respond(target, EditInput::FocusLost)
        }
        _ => None,
    };
    target.0 = Some(next);
    decided
}

/// 開いている編集に入力を1つ渡す（docs/18 §5.8）。
///
/// - 確定できたら [`EditAction`] を返して編集を閉じる
/// - 取消も閉じる。`input` は捨てる
/// - 不正なら閉じない。入力とエラーを残す（受入5——黙って捨てない・黙って書かない）
///
/// ここでは正本もシムも触らない。返した `EditAction` を
/// [`apply_action`] へ渡すのは描画が終わってから（受入2・3）。
pub fn respond(target: &mut EditTarget, input: EditInput) -> Option<EditAction> {
    let open = target.0.as_mut()?;
    match trigger_of(&open.session.widget, input) {
        Trigger::Keep => None,
        Trigger::Cancel => {
            target.0 = None;
            None
        }
        Trigger::Commit => {
            // 触っていない欄は何も起こさない（通り過ぎただけで書き直さない）。
            // 隠した欄（`may-secret`）を空のまま抜けるのもここ
            if open.input == open.session.initial {
                target.0 = None;
                return None;
            }
            match open.session.commit(&open.input) {
                Ok(committed) => {
                    let action = EditAction::Commit {
                        logical_id: open.logical_id.clone(),
                        property: open.property,
                        committed,
                        replan: open.replan,
                    };
                    target.0 = None;
                    Some(action)
                }
                Err(e) => {
                    // 閉じない。入れた字もエラーも残す（受入5）
                    open.error = Some(e.to_string());
                    None
                }
            }
        }
    }
}

/// 決まった操作を正本へ当てる。返るのは正本を書き換えたか。
///
/// `Unchanged` も渡す（`apply_to` と同じ理由）。
///
/// 盤面は触らない（docs/22 §4.2）——射影は [`crate::iac::projection::apply_document_to_board`] の
/// 1本で、確定のあとに全ノードへ当て直す（1件ずつ当てると経路が2本になり片方だけ古くなる）。
/// `replan` もここでは読まない（[`Editing::replan`] の注記）。
pub fn apply_action(document: &mut IaCDocument, action: EditAction) -> bool {
    match action {
        EditAction::Commit {
            logical_id,
            property,
            committed,
            replan: _,
        } => apply_to(document, &logical_id, property, committed),
        EditAction::Clear {
            logical_id,
            property,
            replan: _,
        } => remove_from(document, &logical_id, property),
    }
}

// `[*]` を持つ編集可能なプロパティが台帳に無い（配列の伏せた子は全部 📦）ので、`begin` から
// は到達できない。`commit` の判断は在るので、ここで束を直に組んで確かめる（欄は非公開）。
#[cfg(test)]
mod tests {
    use super::*;
    use iac_core::cfn::CfnValue;

    fn collaborator(name: &str, instruction: Option<&str>) -> CfnValue {
        let mut m = std::collections::BTreeMap::new();
        m.insert(
            "CollaboratorName".to_string(),
            CfnValue::Str(name.to_string()),
        );
        if let Some(i) = instruction {
            m.insert(
                "CollaborationInstruction".to_string(),
                CfnValue::Str(i.to_string()),
            );
        }
        CfnValue::Map(m.into_iter().collect())
    }

    /// `begin` と同じ形で束を組む——そこだけを写している。
    fn session_hiding(path: &'static str, value: &CfnValue) -> EditSession {
        let mut probe = value.clone();
        let at = probe.remove_at(path);
        assert!(!at.is_empty(), "前提: 伏せる子が抜けていない");
        EditSession {
            widget: Widget::RawJson,
            initial: String::new(),
            as_raw_json: true,
            masked: false,
            hidden_children: vec![(path, value.clone())],
            hidden_at: at,
        }
    }

    /// 配列に要素を足したときの確定（docs/62 の P1 を閉じる根拠・利用者指摘）。
    ///
    /// | 末尾に足す | 添字が動かない → 確定できる |
    /// |---|---|
    /// | 前に挿す | 添字が動く → 拒む |
    ///
    /// どちらも取り違えは起きない——戻った先が正しいことまで見る。
    #[test]
    fn appending_still_commits_but_inserting_before_is_refused() {
        let original = CfnValue::List(vec![
            collaborator("First", Some("ひとつめの秘密")),
            collaborator("Second", Some("ふたつめの秘密")),
        ]);
        let session = session_hiding("[*].CollaborationInstruction", &original);

        // 末尾に足すのは通る
        let appended = r#"[{"CollaboratorName":"First"},{"CollaboratorName":"Second"},{"CollaboratorName":"Third"}]"#;
        let Ok(Committed::Set(CfnValue::List(items))) = session.commit(appended) else {
            panic!("⚠️ **末尾に足しただけで拒まれた**（伏せた値は戻せているはず）");
        };
        assert_eq!(items.len(), 3);
        // 戻った先が正しい——取り違えていない
        assert_eq!(items[0], collaborator("First", Some("ひとつめの秘密")));
        assert_eq!(items[1], collaborator("Second", Some("ふたつめの秘密")));
        // 足した要素へ漏れていない
        assert_eq!(items[2], collaborator("Third", None));

        // 前に挿すと拒む——添字が動いて突き合わせが合わない
        let inserted = r#"[{"CollaboratorName":"New"},{"CollaboratorName":"First"},{"CollaboratorName":"Second"}]"#;
        assert!(
            matches!(
                session.commit(inserted),
                Err(EditError::HiddenValueCannotBeRestored { .. })
            ),
            "⚠️ **添字が動いたのに確定できてしまう**——**位置の突き合わせが効いていない**"
        );
    }
}
