//! プロパティ定義表（docs/18 §4）。中身は台帳から生成する。
//!
//! ここに在るのは型と引き方だけで、データは `super::ledger_generated::DEFS`
//! （`tools/property_defs.py` の出力）。手で写さない——写し間違いを検出できない。
//!
//! [`PropertyBag`](super::cfn::PropertyBag) が値を持ち、こちらがその意味
//! （型・編集可否・感度・往復での扱い）を持つ。分けてあるので、台帳が増えても `CfnValue` 側は変わらない。

use super::ledger_generated::{DEFS, ELEMENT_FIELDS, REQUIRED_ANY, SENSITIVE_PATHS};

/// プロパティの中の子パスの感度（docs/17 §6.1a）。
///
/// `Listener.DefaultActions` は行としては `has-sensitive-child` で保持するが、
/// `[*].AuthenticateOidcConfig.ClientSecret` は秘密の本文——行を丸ごと落とすと転送先や
/// リダイレクト設定まで消えるので、子だけを捨てる。行を持たない判断なので `PropertyDef` には載らない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensitivePath {
    pub cfn_type: &'static str,
    pub property: &'static str,
    /// `"[*].AuthenticateOidcConfig.ClientSecret"` / `".ZipFile"`。`[*]` はリストの全要素
    pub path: &'static str,
    pub sensitivity: Sensitivity,
}

/// どれか1つが要る組（CFn の「Required: Conditional」・docs/69）。
/// 例: EC2 の AMI は `ImageId` か `LaunchTemplate` のどちらかで指定する。
/// 行を持たない判断なので `PropertyDef` には載らない。正本は `tools/judgements/`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequiredAny {
    pub cfn_type: &'static str,
    pub any_of: &'static [&'static str],
}

/// ネスト型の中の1フィールド（docs/38 §5.2・生成物）。
/// 引くのは `(cfn_type, element)`——要素型の名前は一意ではない。`EphemeralStorage` は
/// Lambda が `{Size}`（必須）・ECS が `{SizeInGiB}`（必須なし）で、名前だけで引くと嘘の必須が出る
/// （docs/38 §3.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElementField {
    pub cfn_type: &'static str,
    /// 要素型の名前（`Tag` / `EphemeralStorage` …）
    pub element: &'static str,
    pub field: &'static str,
    pub required: bool,
    /// `string` / `array<Tag>` など（台帳の `type` 列と同じ書式）
    pub ty: &'static str,
}

/// その要素型の中身（純関数・docs/38 §5.2）。`(cfn_type, element)` の両方で引く。
/// 並びは生成側が `(cfn_type, element, field)` で整列しているので、そのまま返す。
pub fn element_fields(cfn_type: &str, element: &str) -> &'static [ElementField] {
    let start = ELEMENT_FIELDS.partition_point(|e| (e.cfn_type, e.element) < (cfn_type, element));
    let end = start
        + ELEMENT_FIELDS[start..]
            .partition_point(|e| (e.cfn_type, e.element) == (cfn_type, element));
    &ELEMENT_FIELDS[start..end]
}

/// その要素型で必須のフィールド名（純関数）。
/// 空でも「無い」と言えるようにする——`required` が空の要素型は多く、欄を出さないと
/// 「読み込み中」に見える（docs/38 §5.3）。
pub fn required_element_fields(cfn_type: &str, element: &str) -> Vec<&'static str> {
    element_fields(cfn_type, element)
        .iter()
        .filter(|e| e.required)
        .map(|e| e.field)
        .collect()
}

/// このプロパティの中で感度のある子パス。無ければ空。
pub fn sensitive_paths(cfn_type: &str, property: &str) -> Vec<&'static SensitivePath> {
    SENSITIVE_PATHS
        .iter()
        .filter(|p| p.cfn_type == cfn_type && p.property == property)
        .collect()
}

/// 感度のある子パスをすべて。
pub fn all_sensitive_paths() -> &'static [SensitivePath] {
    &SENSITIVE_PATHS
}

/// 台帳1行ぶん。引き方は `(cfn_type, name)`（docs/18 §4）——`PropertyBag` のキーには
/// プロパティ名しか入っておらず、型は `IaCResource` 側から来る。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertyDef {
    /// `"AWS::EC2::Instance"`
    pub cfn_type: &'static str,
    /// `"InstanceType"`
    pub name: &'static str,
    /// ゲーム内サービスID（`"ec2"`）。1サービス＝1リソース型ではない（alb は複数の型）
    pub service: &'static str,
    pub ty: PropType,
    pub flags: PropFlags,
    pub state: State,
    /// `state` とは別の軸。同じ 📦保持のみ でも「実物では効くが未実装」と
    /// 「実物でも効かない」で UI に出す文言が変わる
    pub sim_effect: SimEffect,
    pub sensitivity: Sensitivity,
    /// 対応する CDK のプロパティ名。空もある（一対一でないもの・対応が無いもの）
    pub cdk_prop: &'static str,
    /// 対応する CLI のフラグ。空もある
    pub cli_flag: &'static str,
    /// 判断の理由・近似の中身・一対一でない箇所の補足。空もある。
    /// UI の「なぜこうなっているか」の出どころ（台帳の理由をコードへ写し直さないため）
    pub note: &'static str,
}

impl PropertyDef {
    /// 編集できるか。`state` と `flags` の両方で決まる（docs/18 §5.5.1）。
    ///
    /// ```text
    /// readOnly        → 編集不可（実物でも設定できない）
    /// 📦 保持のみ      → 詳細表示のみ・編集不可
    /// createOnly      → CreateOnly（ゲーム側は止めずバッジで言う・docs/54 §11）
    /// それ以外        → 編集できる
    /// ```
    ///
    /// 📦を編集不可にするのは、シムに効かない設定を触らせると「効果がある」と嘘を教えるから
    /// （docs/18 §5.5.1）。シム効果を入れたら `state` を `📦 → ✅` へ上げる規約（docs/15）で
    /// 自動的に編集できるようになる——プロパティ名のリストは持たない。判断は台帳の列なのでここに置く
    /// （呼び側の入口は `edit::editable`）。編集不可は UI の規則で、取り込み・保存・書き出しは値を保持する。
    ///
    /// ⚠️ `readOnly` を先に見る。順序に意味がある——
    /// `tests/ledger.rs::a_held_only_row_cannot_be_edited_whatever_the_flags_say` が
    /// `readOnly` かつ `📦` の行では `readOnly` が勝つことを固定している
    /// （実データにその組は無いが、契約として先に置く）。この試験は `iac_core` に在るので、
    /// 変異を `game_app` だけに絞ると等価変異と誤判定する（2026-08-04 に一度踏んだ）。
    pub fn editability(&self) -> Editability {
        match self.flags.editability() {
            // `readOnly` が一番強い（§5.5.1 の並び順）。実物でも設定できない
            Editability::ReadOnly => Editability::ReadOnly,
            // 📦 は `createOnly` より強い——配置前でも触らせない
            _ if self.state == State::HeldOnly => Editability::HeldOnly,
            other => other,
        }
    }
}

/// 台帳の `type` 列を解析したもの（docs/18 §4.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropType {
    Scalar(ScalarType),
    /// `enum(a,b,c)`。選べる値がすべて分かっているときだけ——台帳が `…` で省略している列挙は
    /// `Scalar(Str)` に落としてある（一部だけの一覧を「選べる値」として出すと嘘になる）
    Enum(&'static [&'static str]),
    /// `array<T>`
    List(&'static PropType),
    /// 名前付き構造体（`VpcConfig`）。中身は展開せず、`CfnValue` としてそのまま持つ（docs/17 §4）
    Named(&'static str),
    /// 台帳の `object`。構造の名前すら無い
    Opaque,
    /// 台帳の `object|string`。片方だけに決められない
    Union,
}

impl PropType {
    /// 台帳の `type` 列の書き方に戻す（`array<string>` / `enum(a,b)` / `VpcConfig`）。
    /// UI の型表示に使うほか、`tests/ledger.rs` が全行で台帳と突き合わせる
    /// （代表例だけだと `array<Origin>` のような1件しかない形の誤変換を見逃す）。
    /// `…` で省略した列挙は `Scalar(Str)` に落としてあるので `"string"` に戻る（試験側で承知）。
    pub fn to_ledger_type(&self) -> String {
        match self {
            PropType::Scalar(s) => s.as_ledger_type().to_string(),
            PropType::Enum(members) => format!("enum({})", members.join(",")),
            PropType::List(inner) => format!("array<{}>", inner.to_ledger_type()),
            PropType::Named(name) => (*name).to_string(),
            PropType::Opaque => "object".to_string(),
            PropType::Union => "object|string".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalarType {
    Str,
    Int,
    Bool,
    Num,
}

impl ScalarType {
    fn as_ledger_type(&self) -> &'static str {
        match self {
            ScalarType::Str => "string",
            ScalarType::Int => "integer",
            ScalarType::Bool => "boolean",
            ScalarType::Num => "number",
        }
    }
}

/// CFnスキーマのフラグ。組み合わさるので個別の bool（docs/18 §5.5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropFlags {
    pub required: bool,
    pub create_only: bool,
    pub read_only: bool,
    pub write_only: bool,
    pub deprecated: bool,
}

impl PropFlags {
    /// フラグだけで決まる編集可否。最も強い制約が勝つ（docs/18 §5.5）。`required` と `deprecated` は
    /// 編集可否を変えない（docs/15「非推奨でも設定はできる」）。
    /// 編集できるかを訊くなら [`PropertyDef::editability`]——📦保持のみ の行はフラグに関わらず
    /// 編集不可（§5.5.1）。こちらは実物の制約が何と言っているかまでで、バッジの出どころ。
    pub fn editability(&self) -> Editability {
        if self.read_only {
            Editability::ReadOnly
        } else if self.create_only {
            Editability::CreateOnly
        } else {
            Editability::Editable
        }
    }

    /// 設定はできるが読み戻せない。`editability` と独立に出す注記で、
    /// `createOnly|writeOnly` の行には両方が要る。
    pub fn is_write_only(&self) -> bool {
        self.write_only
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editability {
    /// `readOnly`。実状態から取り込むだけで、こちらからは決められない
    ReadOnly,
    /// 📦保持のみ。シムに効かないので詳細表示だけ（docs/18 §5.5.1）。
    /// 値は保持も表示もする——止めるのは編集だけで、往復には触らない
    HeldOnly,
    /// `createOnly`。変えるとデプロイ時に置き換えになる（ゲーム側は止めずバッジで言う・docs/54 §11）
    CreateOnly,
    Editable,
}

/// 台帳の4状態（docs/15）。`NotHeld` は安全上の理由に限る。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// ✅ モデル化——シムかゲームの操作に写像されている。
    /// シムに効くとは限らない（docs/55 §8.2）——ゲームで設定でき正本へ書けるなら写像済み
    /// （IAM の参照は `✅➖`＝設定できるが、実物でも性能・料金には効かない）。
    /// 画面に出る字は「設定できる」（`Badge::Modeled`）で、そちらが本義。
    Modeled,
    /// 📦 保持のみ——持つが、UIは詳細のみでシムに効かない
    HeldOnly,
    /// 📥 取り込みのみ——`readOnly`。import では保持し、export には出さない（docs/17 §2）
    ImportOnly,
    /// ➖ 持たない。理由は安全上のものだけ（秘密の本文）
    NotHeld,
}

/// シムに効いているか（docs/15）。`State` とは直交する軸。
/// `NoEffect`（実物でも性能・料金に影響しない。タグなど）と `NotImplemented`（実物では効くが
/// 未実装）を混ぜない——混ぜると UI で「効きません」と嘘をつくか、実装漏れに気付かない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimEffect {
    /// ✅ いま効いている
    Effective,
    /// 🔨 実物では効くが未実装。UIで「まだシムに影響しない」と出す対象
    NotImplemented,
    /// ➖ 実物でも性能・料金に影響しない
    NoEffect,
}

/// 値の感度（docs/17 §6.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sensitivity {
    Normal,
    /// 秘密が入りうる（`UserData`・Lambdaの `Environment`）。
    /// セーブに入れない——入れると平文で手元のファイルに残る
    MaySecret,
    /// 自身は普通だが、子に感度のあるものを含む（`Code`）。親の単位で扱うと子の秘密を巻き込む
    HasSensitiveChild,
    /// 秘密そのもの（`MasterUserPassword`）。持たない
    Secret,
}

/// `(cfn_type, name)` で引く。無ければ未知プロパティ——落とさず `CfnValue` として
/// opaque に保持する側（docs/17 §4）。
pub fn find(cfn_type: &str, name: &str) -> Option<&'static PropertyDef> {
    DEFS.binary_search_by(|d| (d.cfn_type, d.name).cmp(&(cfn_type, name)))
        .ok()
        .map(|i| &DEFS[i])
}

/// 書き戻せない値か（実ID・ARN・状態・docs/17 §2）。
///
/// `State::ImportOnly`（こちらの判断）ではなく、スキーマの `read_only`（CFn の事実）を見る
/// （2つの一致は `game_app/tests/export.rs` が固定）。書き出しが CFn と CDK の2本ある（docs/40）ので判断を台帳側に置く——
/// 片方だけ `readOnly` を出すと、もう片方は通らないコードになる（L1 の props に `readOnly` は無い）。
/// 未知のプロパティは `false`（落とさず持つ側・[`find`]）。
pub fn is_read_only(cfn_type: &str, property: &str) -> bool {
    find(cfn_type, property).is_some_and(|d| d.flags.read_only)
}

/// 台帳が知っている型を全部（重複なし・安定順）。
/// `DEFS` そのものは公開しない——静的データを外へ出すと、呼び手が勝手な走査を書き始める。
/// `DEFS` は `(cfn_type, name)` で整列済みなので、隣り合う重複を落とすだけでよい。
pub fn all_types() -> impl Iterator<Item = &'static str> {
    DEFS.iter()
        .map(|d| d.cfn_type)
        .scan("", |prev, t| {
            let first = t != *prev;
            *prev = t;
            Some((first, t))
        })
        .filter_map(|(first, t)| first.then_some(t))
}

/// この型はどのゲーム内サービスのものか（docs/17 §9.1）。
/// 1型＝1サービス（`AWS::…::Listener` は `alb` だけ）。型の全行が同じ `service` を持つことは
/// `tests/ledger.rs` が固定している——揃っていなければ、先頭行の値を黙って返して別サービスに化ける。
pub fn service_of(cfn_type: &str) -> Option<&'static str> {
    for_type(cfn_type).first().map(|d| d.service)
}

/// あるリソース型のプロパティ定義をまとめて返す（名前の昇順）。
/// `DEFS` が `(cfn_type, name)` で整列しているので連続した範囲になる（整列は生成側の責任で、
/// `tests/ledger.rs` が固定している）。
pub fn for_type(cfn_type: &str) -> &'static [PropertyDef] {
    let start = DEFS.partition_point(|d| d.cfn_type < cfn_type);
    let end = DEFS.partition_point(|d| d.cfn_type <= cfn_type);
    &DEFS[start..end]
}

/// 必須の組——この型は、各組から少なくとも1つを書かないと有効化できない（docs/69）。
/// 無条件の必須（`PropFlags::required`）は1つだけの組、条件つきの必須（[`RequiredAny`]）は
/// 2つ以上の組として同じ形で返す（呼ぶ側は区別しなくてよい）。`readOnly` は入力ではないので入れない。
pub fn required_groups(cfn_type: &str) -> Vec<&'static [&'static str]> {
    let mut out: Vec<&'static [&'static str]> = for_type(cfn_type)
        .iter()
        .filter(|d| d.flags.required && !d.flags.read_only)
        .map(|d| std::slice::from_ref(&d.name))
        .collect();
    out.extend(
        REQUIRED_ANY
            .iter()
            .filter(|g| g.cfn_type == cfn_type)
            .map(|g| g.any_of),
    );
    out
}

/// 台帳の全件。順序は `(cfn_type, name)` の昇順。
pub fn all() -> &'static [PropertyDef] {
    &DEFS
}
