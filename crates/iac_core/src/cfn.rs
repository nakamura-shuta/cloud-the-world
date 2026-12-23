//! CloudFormation の値を保持する型。docs/18 §3。
//!
//! 軸は保持と比較を分けること。
//!
//! - 保持は入力の字面のまま（[`NumLexeme`] は生のトークンを持つ）。必要以上に値を書き換えないため
//! - 比較は意味上の一致（`1.50 == 1.5`・`1e3 == 1000`・`-0 == 0`）。docs/17 §3 が保証するのはこちら

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

// =============================================================================
// 数値
// =============================================================================

/// JSON の数値。字面を持ち、比較は値で行う（docs/18 §3.5）。
///
/// `i64` / `f64` に落とさない理由:
///
/// - 決定性——`f64` を型に入れると、比較・保存・ハッシュが浮動小数の話になる（docs/07）
/// - 範囲——CFn テンプレートには `i64` に収まらない整数が書ける
/// - 書き換えない——`1.50` を `f64` 経由にすると `1.5` になる
///
/// 構築経路は [`NumLexeme::parse`] だけ。任意の文字列から作れると、
/// 数値の位置に数値でないものが入り、出力したテンプレートが壊れる。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NumLexeme {
    /// 入力の字面そのまま（`"1.50"` / `"1e3"` / `"-0"`）
    raw: String,
}

impl NumLexeme {
    /// JSON の数値文法（RFC 8259）に従う文字列だけを受け付ける。
    ///
    /// `+1` / `.5` / `1.` / `01` / `Infinity` / `NaN` / `0x10` はエラー。緩めると、読めたが書けない値ができる。
    ///
    /// 1点だけ JSON より厳しい: 指数は `i64` に収まること（理由は `validate_json_number`）。
    pub fn parse(raw: &str) -> Result<Self, NumLexemeError> {
        validate_json_number(raw)?;
        Ok(Self {
            raw: raw.to_string(),
        })
    }

    /// 入力の字面。出力にはこれをそのまま使う。
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// 値としての正規形。`(負か, 有効数字, 10のべき)` で、ゼロは `(false, "", 0)`。
    ///
    /// `f64` を経由しないので、桁数がいくつでも正確に比較できる。
    /// 10のべきが `i128` なのは桁あふれさせないため（指数は parse で `i64` に収まると保証済み）。
    fn canonical(&self) -> (bool, String, i128) {
        let b = self.raw.as_bytes();
        let mut i = 0;
        let negative = b[0] == b'-';
        if negative {
            i = 1;
        }
        // 整数部
        let int_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let int_part = &self.raw[int_start..i];
        // 小数部
        let mut frac_part = "";
        if i < b.len() && b[i] == b'.' {
            i += 1;
            let frac_start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            frac_part = &self.raw[frac_start..i];
        }
        // 指数部
        let mut exp: i64 = 0;
        if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            i += 1;
            let mut exp_negative = false;
            if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                exp_negative = b[i] == b'-';
                i += 1;
            }
            let exp_start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            // 飽和させない（`…999` と `…998` が等しくなる）。範囲外は parse が既に弾いている
            let magnitude: i64 = self.raw[exp_start..i]
                .parse()
                .expect("parse が指数の範囲を検証済み");
            exp = if exp_negative { -magnitude } else { magnitude };
        }

        // 有効数字 = 整数部 + 小数部、10のべき = 指数 - 小数部の桁数
        let mut digits = String::with_capacity(int_part.len() + frac_part.len());
        digits.push_str(int_part);
        digits.push_str(frac_part);
        let mut power = exp as i128 - frac_part.len() as i128;

        let lead = digits.len() - digits.trim_start_matches('0').len();
        digits.drain(..lead);
        // 末尾の 0 を落とし、その分だけ 10のべき を上げる
        while digits.ends_with('0') {
            digits.pop();
            power += 1;
        }
        if digits.is_empty() {
            // ゼロは符号を無視する（`-0` と `0` は同じ値）
            return (false, String::new(), 0);
        }
        (negative, digits, power)
    }
}

/// 値で比較する（字面ではない）。字面を見たいときは [`NumLexeme::as_str`]。
impl PartialEq for NumLexeme {
    fn eq(&self, other: &Self) -> bool {
        self.canonical() == other.canonical()
    }
}

impl Eq for NumLexeme {}

impl std::hash::Hash for NumLexeme {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.canonical().hash(state);
    }
}

impl fmt::Display for NumLexeme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl TryFrom<String> for NumLexeme {
    type Error = NumLexemeError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<NumLexeme> for String {
    fn from(value: NumLexeme) -> Self {
        value.raw
    }
}

/// [`NumLexeme::parse`] が受け付けなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumLexemeError {
    /// 空文字列
    Empty,
    /// JSONの数値文法に合わない（`+1` / `.5` / `1.` / `01` / `NaN` など）
    NotJsonNumber { raw: String },
    /// 文法は正しいが指数が `i64` に収まらない（`1e99999999999999999999`）
    ExponentOutOfRange { raw: String },
}

impl fmt::Display for NumLexemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NumLexemeError::Empty => write!(f, "数値が空"),
            NumLexemeError::NotJsonNumber { raw } => {
                write!(f, "JSONの数値ではない: {raw:?}")
            }
            NumLexemeError::ExponentOutOfRange { raw } => {
                write!(f, "指数が大きすぎる（i64に収まらない）: {raw:?}")
            }
        }
    }
}

impl std::error::Error for NumLexemeError {}

/// RFC 8259 の `number`: `-? int frac? exp?`
fn validate_json_number(raw: &str) -> Result<(), NumLexemeError> {
    if raw.is_empty() {
        return Err(NumLexemeError::Empty);
    }
    let bad = || NumLexemeError::NotJsonNumber {
        raw: raw.to_string(),
    };
    let b = raw.as_bytes();
    let mut i = 0;
    if b[i] == b'-' {
        i += 1;
    }
    // int = "0" / (digit1-9 *DIGIT) —— 先頭ゼロ埋めは許さない
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(c) if c.is_ascii_digit() => {
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
        _ => return Err(bad()),
    }
    // frac = "." 1*DIGIT
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return Err(bad());
        }
    }
    // exp = ("e" / "E") ["-" / "+"] 1*DIGIT
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return Err(bad());
        }
        // 指数は `i64` に収まること。JSON の文法上は桁数に上限が無いが、収まらない字面を
        // 受けると比較で飽和させるしかなく、`1e99999999999999999999` と `…998` が等しくなる。
        // 静かに間違えるより断る——断れば「持てなかった」ことが呼び出し側に伝わる（docs/17 §7）。
        // 桁だけを見るので受け入れ範囲は ±i64::MAX で対称（`exp = -magnitude` があふれない）。
        if raw[start..i].parse::<i64>().is_err() {
            return Err(NumLexemeError::ExponentOutOfRange {
                raw: raw.to_string(),
            });
        }
    }
    if i == b.len() { Ok(()) } else { Err(bad()) }
}

// =============================================================================
// 識別子
// =============================================================================

/// テンプレート内でリソースを指す名前。CFn の論理IDは英数字のみ。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LogicalId(String);

impl LogicalId {
    /// 英数字だけを受け付ける（CFn の仕様）。
    ///
    /// `Ref` の宛先には使わない——パラメータ名や `AWS::Region` も来るので [`RefName`]（docs/18 §3.6）。
    pub fn parse(raw: &str) -> Result<Self, IdError> {
        if raw.is_empty() {
            return Err(IdError::Empty);
        }
        if !raw.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(IdError::NotAlphanumeric {
                raw: raw.to_string(),
            });
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 人が決めた論理ID。`None` なら自動採番。
///
/// 置くときだけ決められ、後から変えられない——改名は参照の付け替え（`Ref` / `GetAtt` /
/// `Fn::Sub` の `${}` / 未解釈の式の中まで）が要り、取り込んだリソースの改名は実 AWS では
/// 「削除して作り直し」になる（DB ならデータが消える）。置く瞬間は誰も指していないので、どちらも起きない。
///
/// `iac_core` に置くのは、「打った字が論理IDになるか」が CFn の事実だから。画面
/// （`play/ui/panels/left_input.rs`）が直に読むので、`game_app::iac` に置くと番人に断られる。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChosenName(pub Option<LogicalId>);

impl ChosenName {
    /// 人が打った字から作る（純関数）。
    ///
    /// 空欄は「決めていない」（自動採番）でエラーにしない。前後の空白だけ落とし、それ以上は直さない
    /// ——`My Server` を `MyServer` へ詰めると、打った字と違うものが正本へ入る。
    pub fn parse(raw: &str) -> Result<Self, NameProblem> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(Self(None));
        }
        // CFn の論理IDは英数字のみ（日本語も `_` も `-` も通らない）
        LogicalId::parse(raw)
            .map(|id| Self(Some(id)))
            .map_err(|_| NameProblem::NotAlphanumeric)
    }
}

/// 人が打った名前が使えない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    /// 英数字以外が入っている（CFn の仕様）
    NotAlphanumeric,
    /// その名前は正本で使われている（同じ論理IDは2つ作れない）
    AlreadyTaken,
}

impl NameProblem {
    /// 画面に出す1行。
    pub fn note(self) -> &'static str {
        match self {
            // 「使えません」で終わらせず、何が使えるかを言う
            NameProblem::NotAlphanumeric => {
                "名前は英数字だけです（記号・空白・日本語は使えません）"
            }
            NameProblem::AlreadyTaken => "その名前はもう使われています",
        }
    }
}

impl fmt::Display for NameProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.note())
    }
}

impl fmt::Display for LogicalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for LogicalId {
    type Error = IdError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<LogicalId> for String {
    fn from(value: LogicalId) -> Self {
        value.0
    }
}

/// `Ref` の宛先。論理ID・パラメータ名・擬似パラメータのいずれか（docs/18 §3.6）。
///
/// 保持の段階では区別しない——参照は解決しない（docs/17 §5）ので、盤面へ辺を描くときに引けば足りる。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RefName(String);

impl RefName {
    /// 空でなければ受け付ける。`AWS::Region` のような擬似パラメータも通る。
    pub fn parse(raw: &str) -> Result<Self, IdError> {
        if raw.is_empty() {
            return Err(IdError::Empty);
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// AWS の擬似パラメータか（`AWS::Region` など）。表示の補助で、
    /// false でもリソースとは限らない（パラメータかもしれない）。
    pub fn is_pseudo(&self) -> bool {
        self.0.starts_with("AWS::")
    }
}

impl fmt::Display for RefName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RefName {
    type Error = IdError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<RefName> for String {
    fn from(value: RefName) -> Self {
        value.0
    }
}

/// 識別子が受け付けられなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    Empty,
    NotAlphanumeric { raw: String },
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IdError::Empty => write!(f, "識別子が空"),
            IdError::NotAlphanumeric { raw } => {
                write!(f, "CFnの論理IDは英数字のみ: {raw:?}")
            }
        }
    }
}

impl std::error::Error for IdError {}

// =============================================================================
// 値
// =============================================================================

/// CFn テンプレートに書ける値。1つの再帰型で、組み込み関数（[`CfnExpr`]）がどの深さにも置ける（docs/18 §3.2）。
///
/// 値と式の2層に分けると、`Code.S3Bucket` の `Ref` のようなネストの内側の参照が値として潰れる。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CfnValue {
    Null,
    Bool(bool),
    Str(String),
    Num(NumLexeme),
    List(Vec<CfnValue>),
    Map(BTreeMap<String, CfnValue>),
    /// `Box` が要る（docs/18 §3.7）——`CfnExpr::Other` が `CfnValue` を持つので、
    /// 間接参照にしないとサイズが決まらない。切る場所はここ1か所に寄せてある。
    Expr(Box<CfnExpr>),
}

impl CfnValue {
    /// 数値を作る。文法に合わなければエラー（[`NumLexeme::parse`] と同じ規則）。
    pub fn num(raw: &str) -> Result<Self, NumLexemeError> {
        Ok(CfnValue::Num(NumLexeme::parse(raw)?))
    }

    /// `{"Ref": name}` を作る。
    pub fn reference(name: &str) -> Result<Self, IdError> {
        Ok(CfnValue::Expr(Box::new(CfnExpr::Ref(RefName::parse(
            name,
        )?))))
    }

    /// この値（と中のすべての値）に格納されている式ノードを訪ねる。どの深さの式も拾える（docs/17 §5）。
    ///
    /// `Fn::Sub` のテンプレート文字列の中の `${…}` は式ノードではないので現れない。
    /// 参照が欲しいなら [`CfnValue::references`]。
    pub fn visit_exprs(&self, f: &mut impl FnMut(&CfnExpr)) {
        match self {
            CfnValue::Expr(e) => {
                f(e);
                // 未対応の組み込み関数が中に値を抱えていることがある
                match e.as_ref() {
                    CfnExpr::Other(inner) => inner.visit_exprs(f),
                    CfnExpr::Sub { vars, .. } => {
                        for v in vars.values() {
                            v.visit_exprs(f);
                        }
                    }
                    CfnExpr::Ref(_) | CfnExpr::GetAtt { .. } => {}
                }
            }
            CfnValue::List(items) => {
                for v in items {
                    v.visit_exprs(f);
                }
            }
            CfnValue::Map(entries) => {
                for v in entries.values() {
                    v.visit_exprs(f);
                }
            }
            CfnValue::Null | CfnValue::Bool(_) | CfnValue::Str(_) | CfnValue::Num(_) => {}
        }
    }

    /// この値が参照している先をすべて集める（出現順）。
    ///
    /// `Ref` / `GetAtt` に加えて `Fn::Sub` のテンプレート文字列の `${…}` も解析する。
    /// `{"Fn::Sub": "${Bucket}/o"}` は `Bucket` への依存そのもので、見落とすと盤面に辺が描かれない。
    pub fn references(&self) -> Vec<Reference> {
        self.references_with_path()
            .into_iter()
            .map(|(_, r)| r)
            .collect()
    }

    /// 参照を、どこに在ったか付きで集める（docs/17 §9-1）。
    ///
    /// 平坦化しない——`Listener.LoadBalancerArn`（属する LB）と
    /// `Listener.DefaultActions[0].TargetGroupArn`（振り分け先）は意味が違う。
    pub fn references_with_path(&self) -> Vec<(PropertyPath, Reference)> {
        let mut out = Vec::new();
        self.walk(&mut PropertyPath::default(), &mut out);
        out
    }

    fn walk(&self, at: &mut PropertyPath, out: &mut Vec<(PropertyPath, Reference)>) {
        match self {
            CfnValue::Expr(e) => match e.as_ref() {
                CfnExpr::Ref(name) => out.push((at.clone(), Reference::Name(name.clone()))),
                CfnExpr::GetAtt {
                    logical_id,
                    attribute,
                } => out.push((
                    at.clone(),
                    Reference::Attribute {
                        logical_id: logical_id.clone(),
                        attribute: attribute.clone(),
                    },
                )),
                CfnExpr::Sub { template, vars } => {
                    for r in sub_template_references(template, vars) {
                        out.push((at.clone(), r));
                    }
                    // 束縛した値の中の参照は、束縛名を経路に足して辿る
                    for (name, v) in vars {
                        at.0.push(PathSegment::Key(name.clone()));
                        v.walk(at, out);
                        at.0.pop();
                    }
                }
                // 未対応の組み込み関数が中に値を抱えていることがある
                CfnExpr::Other(inner) => inner.walk(at, out),
            },
            CfnValue::List(items) => {
                for (i, v) in items.iter().enumerate() {
                    at.0.push(PathSegment::Index(i));
                    v.walk(at, out);
                    at.0.pop();
                }
            }
            CfnValue::Map(entries) => {
                for (k, v) in entries {
                    at.0.push(PathSegment::Key(k.clone()));
                    v.walk(at, out);
                    at.0.pop();
                }
            }
            CfnValue::Null | CfnValue::Bool(_) | CfnValue::Str(_) | CfnValue::Num(_) => {}
        }
    }
}

impl CfnValue {
    /// 子パスの値を取り除く（docs/17 §6.1a）。取り除いた箇所を返し、何も無ければ空。
    ///
    /// `path` は `tools/judgements/` の書き方（`".ZipFile"` / `"[*].AuthenticateOidcConfig.ClientSecret"`、
    /// `[*]` はリストの全要素）。行ごと落とさない——`DefaultActions` を丸ごと捨てると転送先まで消える。
    pub fn remove_at(&mut self, path: &str) -> Vec<String> {
        // 読めない経路では何も消さない——途中まで読めた分で消しにいくと、`".A[0]"` が `A` を丸ごと消す
        let Some(segs) = split_path(path) else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        remove_walk(self, &segs, String::new(), &mut removed);
        removed
    }

    /// 伏せた子を、元の値から書き戻す（docs/60 段5）。[`CfnValue::remove_at`] と対で置き、経路の読み方を2度書かない。
    ///
    /// 画面で伏せた子は確定のときに元へ戻す——伏せたまま確定して消えるのを止める
    /// （`may-secret` の「空で確定したら変えない」と同じ考え方）。
    ///
    /// - `self` 側に何が在っても元の値で上書きする（見えていない欄を打ち替えさせない）
    /// - 元に無い経路には何も入れない
    /// - 親を消された・別の型にされたら戻さない
    /// - `[*]` は添字では合わせず、中身で1つに決まるときだけ戻す。添字で合わせると
    ///   並べ替えで別の要素へ秘密を移す——消えるより悪い
    ///
    /// 戻した位置を返す。呼び側は「戻すはずだった数」と突き合わせ、合わなければ確定を拒む
    /// （`EditSession::commit`）。黙って戻さないと伏せた値が消える。
    pub fn restore_at(&mut self, path: &str, from: &CfnValue) -> Vec<String> {
        let Some(segs) = split_path(path) else {
            return Vec::new();
        };
        let mut restored = Vec::new();
        restore_walk(self, from, &segs, String::new(), &mut restored);
        restored
    }
}

/// `"[*].A.B"` → `Some(["[*]", "A", "B"])`。先頭の `.` は区切りとして読み捨てる。
///
/// 読めない経路（`[0]` の添字指定・末尾の `.`）は `None`。読めた分だけ返すと、`".A[0]"` が
/// `["A"]` になり `A` を丸ごと消す。
///
/// 1周ごとに必ず1文字以上進む。進まない枝があると無限ループし、`Vec` が伸び続けて落ちる。
fn split_path(path: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("[*]") {
            out.push("[*]");
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix('.') {
            // 区切りの後にはキーが要る（末尾の `.` は読めない）
            if tail.is_empty() {
                return None;
            }
            rest = tail;
        } else if rest.starts_with('[') {
            // `[0]` のような添字指定はこの構文に無い
            return None;
        } else {
            // `rest` は `.` でも `[` でも始まらないので、`find` は 0 を返さない＝必ず進む
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            out.push(&rest[..end]);
            rest = &rest[end..];
        }
    }
    Some(out)
}

/// [`CfnValue::restore_at`] の本体。[`remove_walk`] と同じ形で歩く。
fn restore_walk(
    value: &mut CfnValue,
    from: &CfnValue,
    segs: &[&str],
    at: String,
    restored: &mut Vec<String>,
) {
    let Some((head, tail)) = segs.split_first() else {
        return;
    };
    match (*head, value, from) {
        ("[*]", CfnValue::List(items), CfnValue::List(source)) => {
            for (i, item) in items.iter_mut().enumerate() {
                // 添字で合わせない（並べ替えられていると別の要素へ秘密を移す）。
                // 伏せた子を抜いた姿が一致する元の要素を探し、1つに決まらなければ戻さない。
                // 要素の中の別の欄を打ち替えても一致しなくなる——伏せた値を含む要素は
                // 要素ごと触らせないのが、取り違えないための代償
                let mut matches = source.iter().filter(|src| {
                    let mut without = (*src).clone();
                    without.remove_at(&tail.join("."));
                    &without == item
                });
                let (Some(src), None) = (matches.next(), matches.next()) else {
                    continue;
                };
                restore_walk(item, src, tail, format!("{at}[{i}]"), restored);
            }
        }
        (key, CfnValue::Map(entries), CfnValue::Map(source)) => {
            // 元に無ければ何もしない
            let Some(src) = source.get(key) else { return };
            let at = if at.is_empty() {
                key.to_string()
            } else {
                format!("{at}.{key}")
            };
            if tail.is_empty() {
                entries.insert(key.to_string(), src.clone());
                restored.push(at);
            } else if let Some(next) = entries.get_mut(key) {
                restore_walk(next, src, tail, at, restored);
            }
        }
        // 形が違えば何もしない（`remove_walk` と同じ）
        _ => {}
    }
}

fn remove_walk(value: &mut CfnValue, segs: &[&str], at: String, removed: &mut Vec<String>) {
    // 経路を使い切ったら何もしない。空の経路で「全部消す」ことにしない判断はここ1か所
    let Some((head, tail)) = segs.split_first() else {
        return;
    };
    match (*head, value) {
        ("[*]", CfnValue::List(items)) => {
            for (i, item) in items.iter_mut().enumerate() {
                remove_walk(item, tail, format!("{at}[{i}]"), removed);
            }
        }
        (key, CfnValue::Map(entries)) => {
            if tail.is_empty() {
                if entries.remove(key).is_some() {
                    removed.push(if at.is_empty() {
                        key.to_string()
                    } else {
                        format!("{at}.{key}")
                    });
                }
            } else if let Some(next) = entries.get_mut(key) {
                let at = if at.is_empty() {
                    key.to_string()
                } else {
                    format!("{at}.{key}")
                };
                remove_walk(next, tail, at, removed);
            }
        }
        // 形が違えば何もしない（`[*]` の位置がリストでない、値がスカラーなど）。
        // 推測で消すより残すほうが安全
        _ => {}
    }
}

/// 値の中の位置（`DefaultActions[0].TargetGroupArn`）。
///
/// プロパティ名は含まない——[`PropertyBag`] のキーは呼び出し側が知っている。
/// 繋げるのは `PropertyPath::with_property`。
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PropertyPath(Vec<PathSegment>);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PathSegment {
    Key(String),
    Index(usize),
}

impl PropertyPath {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// プロパティ名を先頭に付けて、人が読める形にする。
    pub(crate) fn with_property(&self, property: &str) -> String {
        let mut s = property.to_string();
        for seg in &self.0 {
            match seg {
                PathSegment::Key(k) => {
                    s.push('.');
                    s.push_str(k);
                }
                PathSegment::Index(i) => s.push_str(&format!("[{i}]")),
            }
        }
        s
    }
}

/// [`CfnValue::references`] が返す参照の宛先。
///
/// `Ref` と `GetAtt` を分けたまま返す——書き出すときに別の式に戻すため。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reference {
    /// `{"Ref": name}` / `Fn::Sub` の `${name}`。
    /// 宛先は論理ID・パラメータ・擬似パラメータのいずれか
    Name(RefName),
    /// `{"Fn::GetAtt": [id, attr]}` / `Fn::Sub` の `${id.attr}`。宛先はリソース
    Attribute {
        logical_id: LogicalId,
        attribute: String,
    },
}

/// `Fn::Sub` のテンプレート文字列から参照を取り出す。
///
/// CFn の規則どおり、次は参照として数えない:
///
/// - `${!Literal}` —— エスケープ。`${Literal}` という文字列になるだけ
/// - `vars` に在る名前 —— その場で束縛されている
/// - 閉じていない `${`
fn sub_template_references(template: &str, vars: &BTreeMap<String, CfnValue>) -> Vec<Reference> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("${") {
        rest = &rest[open + 2..];
        let Some(close) = rest.find('}') else {
            break; // 閉じていない
        };
        let inner = &rest[..close];
        rest = &rest[close + 1..];

        if inner.starts_with('!') || vars.contains_key(inner) {
            continue;
        }
        // `${Logical.Attr}` は GetAtt と同じ意味。`${AWS::Region}` は `.` を含まない
        if let Some((id, attribute)) = inner.split_once('.')
            && let Ok(logical_id) = LogicalId::parse(id)
            && !attribute.is_empty()
        {
            out.push(Reference::Attribute {
                logical_id,
                attribute: attribute.to_string(),
            });
            continue;
        }
        if let Ok(name) = RefName::parse(inner) {
            out.push(Reference::Name(name));
        }
    }
    out
}

/// CFn の組み込み関数。解決しない（docs/17 §5）——構造のまま持つ。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CfnExpr {
    /// `{"Ref": "..."}`。宛先は論理ID・パラメータ・擬似パラメータのいずれか
    Ref(RefName),
    /// `{"Fn::GetAtt": ["Logical", "Attr"]}`。宛先は仕様上かならずリソース
    GetAtt {
        logical_id: LogicalId,
        attribute: String,
    },
    /// `{"Fn::Sub": ...}`
    Sub {
        template: String,
        vars: BTreeMap<String, CfnValue>,
    },
    /// 未対応の組み込み関数はそのまま持つ（docs/17 §4）——解釈できなくても落とさない
    Other(CfnValue),
}

/// 1つのリソースが持つプロパティ。キーが無い＝未指定（docs/18 §3.1）。
///
/// `Unset` のような値を作らない——作ると「書き忘れて `Unset` を入れた」と区別できなくなる。
pub type PropertyBag = BTreeMap<String, CfnValue>;

// =============================================================================
// 経路で読む／書く（docs/60）
// =============================================================================
//
// 読みと書きを隣に置く——離すと「読める字面」と「書く字面」がずれる。

/// 経路の文字列で値を引く（`A[0].Endpoint` / `ModelSource.CopyFrom`）。
///
/// `PropertyPath::with_property` が書いた形だけを読む。形が合わなければ `None`。
pub fn value_at<'a>(bag: &'a PropertyBag, path: &str) -> Option<&'a CfnValue> {
    let mut segments = path_segments(path)?.into_iter();
    let Segment::Key(first) = segments.next()? else {
        return None;
    };
    let mut cur = bag.get(first)?;
    for seg in segments {
        cur = match (seg, cur) {
            (Segment::Key(k), CfnValue::Map(m)) => m.get(k)?,
            (Segment::Index(i), CfnValue::List(l)) => l.get(i)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// 経路の文字列で値を置く——[`value_at`] の逆向き。置けたら `true`。
///
/// キーだけの経路に限る（「配列の何番目を作るか」は誰も決めていないので、推測で場所を作らない）。
/// 途中に別の型の値が既に在ったら上書きしない——人が打った正本を壊さない（docs/40 §4.4.2）。
pub fn insert_at(bag: &mut PropertyBag, path: &str, value: CfnValue) -> bool {
    let Some(segments) = path_segments(path) else {
        return false;
    };
    let mut keys: Vec<String> = Vec::with_capacity(segments.len());
    for seg in segments {
        match seg {
            Segment::Key(k) => keys.push(k.to_string()),
            Segment::Index(_) => return false,
        }
    }
    let Some((last, parents)) = keys.split_last() else {
        return false;
    };
    let Some((root, rest)) = parents.split_first() else {
        bag.insert(last.clone(), value);
        return true;
    };
    let mut cur = bag
        .entry(root.clone())
        .or_insert_with(|| CfnValue::Map(BTreeMap::new()));
    for k in rest {
        let CfnValue::Map(m) = cur else {
            // 既に別の型が在る——壊さずにやめる
            return false;
        };
        cur = m
            .entry(k.clone())
            .or_insert_with(|| CfnValue::Map(BTreeMap::new()));
    }
    match cur {
        CfnValue::Map(m) => {
            m.insert(last.clone(), value);
            true
        }
        _ => false,
    }
}

/// 経路の文字列で値を消す——[`insert_at`] の逆向き。消せたら `true`。キーだけの経路に限る。
///
/// 空になった親も畳む——`ModelSource.CopyFrom` を消したあとに `ModelSource: {}` が残ると、
/// CFn として不正なもの（`oneOf` の枝が `CopyFrom` を必須にしている）が正本に残る。
pub fn remove_at(bag: &mut PropertyBag, path: &str) -> bool {
    let Some(segments) = path_segments(path) else {
        return false;
    };
    let mut keys: Vec<String> = Vec::with_capacity(segments.len());
    for seg in segments {
        match seg {
            Segment::Key(k) => keys.push(k.to_string()),
            Segment::Index(_) => return false,
        }
    }
    let Some((last, parents)) = keys.split_last() else {
        return false;
    };
    let Some((root, rest)) = parents.split_first() else {
        return bag.remove(last).is_some();
    };
    // 降りながら通った地図を持っておき、消したあとに下から空を畳む
    let Some(CfnValue::Map(root_map)) = bag.get_mut(root) else {
        return false;
    };
    let mut cur = root_map;
    let mut trail: Vec<&str> = Vec::with_capacity(rest.len());
    for k in rest {
        match cur.get_mut(k.as_str()) {
            Some(CfnValue::Map(m)) => {
                trail.push(k.as_str());
                cur = m;
            }
            _ => return false,
        }
    }
    if cur.remove(last.as_str()).is_none() {
        return false;
    }
    prune_empty(bag, root, &trail);
    true
}

/// 空になった入れ子を深いほうから取り除く（[`remove_at`] の後始末）。
fn prune_empty(bag: &mut PropertyBag, root: &str, trail: &[&str]) {
    for depth in (0..=trail.len()).rev() {
        let Some(CfnValue::Map(root_map)) = bag.get_mut(root) else {
            return;
        };
        let mut cur = root_map;
        // `depth` 段まで降りる（`depth == 0` なら根そのもの）
        for k in &trail[..depth.saturating_sub(1)] {
            match cur.get_mut(*k) {
                Some(CfnValue::Map(m)) => cur = m,
                _ => return,
            }
        }
        if depth == 0 {
            if cur.is_empty() {
                bag.remove(root);
            }
            return;
        }
        let leaf = trail[depth - 1];
        let empty = matches!(cur.get(leaf), Some(CfnValue::Map(m)) if m.is_empty());
        if !empty {
            return;
        }
        cur.remove(leaf);
    }
}

enum Segment<'a> {
    Key(&'a str),
    Index(usize),
}

fn path_segments(path: &str) -> Option<Vec<Segment<'_>>> {
    let mut out = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('.') {
            rest = r;
            continue;
        }
        if rest.starts_with('[') {
            let close = rest.find(']')?;
            out.push(Segment::Index(rest[1..close].parse().ok()?));
            rest = &rest[close + 1..];
            continue;
        }
        let end = rest.find(['.', '[']).unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        out.push(Segment::Key(&rest[..end]));
        rest = &rest[end..];
    }
    Some(out)
}
