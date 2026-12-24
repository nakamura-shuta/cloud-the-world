//! インスペクタの二段構成（docs/18 §7 B4・docs/14 UI/UX⑤）。描くのは `panels::inspector`。
//!
//! 台帳の全プロパティを同じ密度では出せないので、2段に分ける。
//!
//! - 概要（常時）= variant・利用率・台数・ボトルネック軸・配線数・門（シムが出している値）。
//!   費用は `BILLING`、リージョンは上部バーに在り、概要には無い（docs/50 §4.1 B-11）。
//! - 詳細（折りたたみ）= PERFORMANCE / BILLING / NETWORK / SECURITY / IaC DETAILS
//!
//! # セクションの割り当て（B4で決定）
//!
//! プロパティ名からの推測で4分類しない（`"Vpc" を含めば NETWORK` のような規則は根拠が無い）。
//! 持っているデータで分ける:
//!
//! | セクション | 中身 | 出どころ |
//! |---|---|---|
//! | PERFORMANCE / BILLING / NETWORK / SECURITY | シムが出している値（容量・単価・配線・門） | カタログとシム |
//! | IaC DETAILS | 台帳のプロパティ（このサービスのもの） | `iac_core::ledger` |
//!
//! IaC DETAILS の中は CFn リソース型ごと、型の中は `LogicalId` 単位に分ける。
//! 型で畳まない——Listener が2つある ALB で型に畳むと片方が消える（docs/18 §3.4 と同じ衝突）。
//! ただし1種1件のときだけは階層を畳む（docs/18 §5.9・[`detail_layout`]）。
//!
//! # 値が無くても定義を出す
//!
//! 「どういう選択肢があるのかを把握できる」ことが最優先なので、値が無くても台帳の定義を
//! 並べる。台帳に無いプロパティ・型も落とさないが、編集はさせない（docs/17 §4）。
//!
//! # 既定は全件出さない（docs/18 §5.7・2026-08-05）
//!
//! 全件だと Lambda・RDS で数十〜百行並ぶので、既定は [`DetailScope::Relevant`]（値を見られる／
//! いま設定できる項目だけ）、[`DetailScope::All`] で全件へ切り替える。新しい台帳の列は作らず、
//! `editable_now` ／ 値の有無 ／ `flags.required` で決める。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::ledger::{
    self, Editability, PropType, PropertyDef, ScalarType, Sensitivity, SimEffect, State,
};
use iac_core::{IaCProperties, IaCResource, ImportSource};
use sim_core::{NodeId, RegionConcurrency, TickReport};

/// 詳細セクション（docs/14 UI/UX⑤）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DetailSection {
    Performance,
    Billing,
    Network,
    Security,
    IacDetails,
}

impl DetailSection {
    /// 画面に出す見出し。
    ///
    /// `IacDetails` の文言は「プロパティ」（並んでいるのはこのリソースのプロパティなので）。
    /// 列挙子の名前は docs/18 §5.6 の節と対応させたまま（揃えると docs 側の参照がずれる）。
    pub fn label(&self) -> &'static str {
        match self {
            DetailSection::Performance => "性能",
            DetailSection::Billing => "料金",
            DetailSection::Network => "ネットワーク",
            DetailSection::Security => "セキュリティ",
            DetailSection::IacDetails => "プロパティ",
        }
    }

    /// 表示順。IaC DETAILS は項目数が桁違いなので最後に置く。
    pub const ALL: [DetailSection; 5] = [
        DetailSection::Performance,
        DetailSection::Billing,
        DetailSection::Network,
        DetailSection::Security,
        DetailSection::IacDetails,
    ];
}

/// 項目に付くバッジ。台帳の状態がそのまま情報設計になる（docs/14 UI/UX⑤）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    /// ✅ モデル化——シムかゲームの概念に写像されている
    Modeled,
    /// 📦 保持のみ
    HeldOnly,
    /// 📥 取り込みのみ（`readOnly`）
    ImportOnly,
    /// ➖ 持たない（秘密）
    NotHeld,
    /// 🔨 実物では効くが未実装。`sim_effect` から
    NotImplemented,
    /// 変えると実物では作り直しになる（`createOnly`）
    CreateOnly,
    /// 実アカウントから読み戻せない（`writeOnly`）
    NotReadableBack,
    /// 空にできない（`required`）
    Required,
    /// 非推奨。編集は止めない（docs/15）
    Deprecated,
    /// 秘密が混ざりうる。値をマスクする（docs/17 §6.1）
    MayContainSecret,
    /// 台帳に無いプロパティ（docs/17 §4）。落とさず表示するが編集させない
    Unknown,
}

impl Badge {
    /// 画面に出す短い印。
    ///
    /// 絵文字ではなく字で出す（docs/50 §4.1 B-14）——`✅📦📥➖🔨` は同梱フォントに無く、
    /// 絵文字フォントへ落ちて書体が混ざる。台帳（TSV）の絵文字はそのまま（端末で読むもの）。
    ///
    /// 言葉は「この項目に何ができるか」で選ぶ。`state` の `✅` は「シムが使っている」ではなく
    /// 「設定できる」の意味（`edit::editable` が `state` から編集の可否を決める）。
    /// `✅` でも `sim_effect` は `🔨` が普通（docs/15）なので、「効く」と書くと
    /// 同じ行の「予測には使いません」と矛盾して見える。
    pub fn mark(&self) -> &'static str {
        match self {
            Badge::Modeled => "設定できる",
            Badge::HeldOnly => "表示のみ",
            Badge::ImportOnly => "実状態から取り込み",
            Badge::NotHeld => "機密値（保存しない）",
            Badge::NotImplemented => "予測には使いません",
            Badge::CreateOnly => "AWS で更新時に置換",
            Badge::NotReadableBack => "AWS から取得不可",
            Badge::Required => "必須",
            Badge::Deprecated => "非推奨",
            Badge::MayContainSecret => "機密値の混入に注意",
            Badge::Unknown => "未対応",
        }
    }

    pub fn tooltip(&self) -> &'static str {
        match self {
            Badge::Modeled => "値を入れられます（ゲームの判断に使います）",
            // 編集できないことまで言う（docs/18 §5.5.1）
            Badge::HeldOnly => "値は見えますが、編集できません（予測にも効きません）",
            Badge::ImportOnly => "実状態から取り込むだけの値です（書き出しません）",
            Badge::NotHeld => "機密値なので、値そのものを保存しません",
            Badge::NotImplemented => {
                "AWS では効きますが、このゲームの予測には使いません（値は設計図には残ります）"
            }
            Badge::CreateOnly => {
                "値は変えられます。AWS に反映するときは、古いリソースを消して作り直す変更になります"
            }
            Badge::NotReadableBack => {
                "AWS のアカウントからは値を取得できません（ゲームの保存とは関係ありません）"
            }
            Badge::Required => "空にできません",
            Badge::Deprecated => "非推奨ですが、設定はできます",
            Badge::MayContainSecret => "機密値が混ざりうるため、値を伏せて表示します",
            Badge::Unknown => {
                "台帳にない項目です。値は保持しますが、意味が分からないので編集できません"
            }
        }
    }
}

/// 並行実行の枠の説明（docs/19 §11-B）。警報とインスペクタで同じ1本を使う。
///
/// 関数自身の値とリージョンの共有資源を分けるのが要点:
///
/// | | 出し方 |
/// |---|---|
/// | 予約済み | `この関数 9 ／ 上限 12` |
/// | 未予約 | `この関数 9 ／ 東京で共有している分は 980 / 988 を使用中` |
///
/// `並行実行 1000/1000` とだけ書くと、未予約の関数に個別上限があるように読め、
/// 「この関数の上限を上げれば直る」という誤った対処へ誘導する。
///
/// 未予約側の分母は `unreserved_pool`（アカウント枠 − 予約済み合計）——アカウント枠を
/// 分母にすると、他の関数が予約したぶんまで使えるように読める（docs/19 §2）。
pub fn concurrency_detail(
    id: NodeId,
    reserved: Option<u32>,
    in_flight: f64,
    regions: &[RegionConcurrency],
) -> String {
    match reserved {
        // 予約済み: 個別上限があるので、その分母で話が閉じる
        Some(limit) => format!("この関数 {in_flight:.0} ／ 上限 {limit}"),
        // 未予約: 個別上限が無い。共有プールの使用量を併記しないと理由にならない
        None => match regions.iter().find(|r| r.nodes.contains(&id)) {
            Some(pool) => format!(
                "この関数 {in_flight:.0} ／ {}で共有している分は {:.0} / {:.0} を使用中",
                pool.region.as_deref().unwrap_or("このリージョン"),
                pool.unreserved_used,
                pool.unreserved_pool
            ),
            // 観測が届いていない（撤去済みなど）。数を作らない
            None => format!("この関数 {in_flight:.0}"),
        },
    }
}

/// 1本の線について、いま何が起きているか（純関数）。
///
/// 「まだ走らせていない」と「走っているがこの線には流れていない」を分ける
/// （docs/50 §4.1 B-5）——`edge_flows` は流量0の線を積まないので、どちらも `find` が `None` になる。
///
/// `blocked_flows` も読む——門で止められた量は `edge_flows` に出ないが可用性には効く。
/// 一部だけ門で止まる線は両方に出るので、片方に畳まない。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeFlow {
    /// 観測が在るか。`false`（まだ走らせていない）のときは「流れていない」と言わない
    pub ran: bool,
    /// この線を通った量（`edge_flows`）。0 は積まれないので `None` になる
    pub flowing: Option<f64>,
    /// 門で止められた量（`blocked_flows`）
    pub blocked: Option<f64>,
}

impl EdgeFlow {
    /// 走っているのに、通ってもいないし止められてもいない
    /// ——「この線には流れていない」と言える状態。
    pub fn is_idle(&self) -> bool {
        self.ran && self.flowing.is_none() && self.blocked.is_none()
    }
}

/// [`EdgeFlow`] を直近の観測から引く。
///
/// `last` が `None` なら「まだ走らせていない」。
pub fn edge_flow(last: Option<&TickReport>, from: NodeId, to: NodeId) -> EdgeFlow {
    match last {
        Some(r) => edge_flow_of(&r.edge_flows, &r.blocked_flows, from, to),
        None => EdgeFlow {
            ran: false,
            flowing: None,
            blocked: None,
        },
    }
}

/// 観測が在るときの [`EdgeFlow`]（試験から直に叩けるように分けてある）。
pub fn edge_flow_of(
    edge_flows: &[(NodeId, NodeId, f64)],
    blocked_flows: &[(NodeId, NodeId, f64)],
    from: NodeId,
    to: NodeId,
) -> EdgeFlow {
    // 同じ向きの辺だけ拾う——逆向きは別の線である
    let pick = |flows: &[(NodeId, NodeId, f64)]| {
        flows
            .iter()
            .find(|(a, b, _)| *a == from && *b == to)
            .map(|(_, _, rps)| *rps)
            // 0 は「無かった」と同じに扱う（「0 rps 流れている」とは言わない）
            .filter(|rps| *rps > 0.0)
    };
    EdgeFlow {
        ran: true,
        flowing: pick(edge_flows),
        blocked: pick(blocked_flows),
    }
}

/// 利用率の見せ方（純関数・docs/50 §4.2 判断3）。
///
/// 利用率を数字で出す場所（右パネルの `負荷:` ／ 軸ごとのミニバー ／ 警報の原因）は
/// すべてここを通す——各自で書くと、警報が `1%` で右パネルが `0.8%` になる。
///
/// キャッシュは実用上 0〜1%（docs/48 §7.2）で、整数だと全部 `0%` になる。
/// Cache 専用の書式にはしない（docs/49 §7）。
///
/// | 範囲 | 出し方 | なぜ |
/// |---|---|---|
/// | `0` | `0%` | `0.0%` にしない——止まっていることは整数で言い切れる |
/// | `0` より上・`0.05%` 未満 | `0.1%未満` | `0.0%` は「0 なのか、0 でないのか」を潰す |
/// | `1%` 未満 | 小数1桁 | キャッシュの帯がここ |
/// | `1%` 以上・`100%` 以下 | 整数（切り捨て） | 切り上げない——`99.9%` を `100%` と出すと超過と同じ数字になる |
/// | `100%` 超 | 整数（四捨五入） | `over` が立つ |
///
/// 「超過」の字はここでは足さない（決めるのは桁だけ。足すのは呼び側）。
///
/// NaN と無限大は `-` を出す。`is_nan()` だけでは足りない——`+∞` は `i64` へ落とすと
/// `9223372036854775807%` のような字になる。
#[derive(Debug, Clone, PartialEq)]
pub struct Utilization {
    /// 画面に出す字（`0%` / `0.3%` / `69%` / `143%` / `-`）
    pub text: String,
    /// 容量を超えているか——色を決めるのは呼び側（場所ごとに違う）
    pub over: bool,
    /// 止まっているか（`0%` と出す状態）。盤面の灯りも同じ境目を使う（docs/50 §4.2 判断4）
    /// ——2箇所で決めると、`0%` と出ているのに点いている建物ができる。
    pub idle: bool,
}

/// 建物の負荷を字だけで言う（色に頼らない）。上限を超えたら、何の 125% なのかと、
/// どれだけ超えたかを添える——「125% 超過」だと、上限の2.25倍とも読める。
pub fn load_text(u: f64) -> String {
    let t = utilization(u);
    if !t.over {
        return t.text;
    }
    match ((u - 1.0) * 100.0).round() as i64 {
        0 => format!("上限の{}をわずかに超えています", t.text),
        over => format!("上限の{}（{over}%オーバー）", t.text),
    }
}

/// 利用率（`1.0` = 容量ちょうど）を画面の字にする。
pub fn utilization(u: f64) -> Utilization {
    if !u.is_finite() {
        return Utilization {
            text: "-".into(),
            over: false,
            // 壊れた観測は「止まっている」とも言わない
            idle: false,
        };
    }
    // 超過の判定は `> 1.0`——ここで境界を変えない
    let over = u > 1.0;
    let pct = u * 100.0;
    let text = if pct <= 0.0 {
        "0%".to_string()
    } else if pct < 0.05 {
        "0.1%未満".to_string()
    } else if pct < 1.0 {
        format!("{pct:.1}%")
    } else if over {
        format!("{}%", (pct.round() as i64))
    } else {
        format!("{}%", pct.floor() as i64)
    };
    Utilization {
        text,
        over,
        idle: pct <= 0.0,
    }
}

/// この定義に付くバッジ（表示順）。
///
/// `state` と `sim_effect` は別の軸なので両方出る——
/// 📦だけでは「実物では効くが未実装」と「実物でも効かない」が区別できない。
pub fn badges(def: &PropertyDef) -> Vec<Badge> {
    let mut out = Vec::new();
    // 入力欄の有無で分かること（`✅` / `📦`）は印にしない（2026-08-15 利用者指摘）。
    // 残す2つは欄を見ても分からないこと——`📥` は値の出どころ、`➖` は値を持たないこと
    match def.state {
        State::Modeled | State::HeldOnly => {}
        State::ImportOnly => out.push(Badge::ImportOnly),
        State::NotHeld => out.push(Badge::NotHeld),
    }
    // ✅モデル化 に 🔨 は付かない（効いているので）。📦📥 のときだけ意味がある
    if def.sim_effect == SimEffect::NotImplemented && def.state != State::Modeled {
        out.push(Badge::NotImplemented);
    }
    // 「作り直し」は「変えられるが、実物では置き換えになる」の意味（docs/54 §11）。
    // 編むのはテンプレートなので編集は止めず、バッジで代償を言う。
    // そもそも触れない行（`📦保持のみ`・`readOnly`）には出さない——`def.editability()` の1つで決める
    match def.editability() {
        Editability::CreateOnly => out.push(Badge::CreateOnly),
        Editability::ReadOnly | Editability::HeldOnly | Editability::Editable => {}
    }
    if def.flags.is_write_only() {
        out.push(Badge::NotReadableBack);
    }
    if def.flags.required {
        out.push(Badge::Required);
    }
    if def.flags.deprecated {
        out.push(Badge::Deprecated);
    }
    if matches!(
        def.sensitivity,
        Sensitivity::MaySecret | Sensitivity::HasSensitiveChild
    ) {
        out.push(Badge::MayContainSecret);
    }
    out
}

/// 編集UIの種類（docs/18 §5.5「編集UIの形は `PropType` から決まる」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Widget {
    Text,
    Number,
    Checkbox,
    /// 候補は台帳の `enum` か `plan::field_choices`（手で並べない）。
    ///
    /// カタログのバリアントIDを候補にしない（docs/22 §4.2）——シムが再現できる型であって
    /// 実 AWS に書ける型ではない。閉じると `p4d.24xlarge` を書けなくなる。
    Select(Vec<String>),
    /// スカラーの並び。行の追加削除
    ScalarList(ScalarType),
    /// 候補から1つ選び、要素1のリストとして持つ。
    ///
    /// `Architectures` のように、台帳は `array<string>` だが `VARIANT_RULES` が字面を宣言して
    /// いるもの（取り込みも要素1しか読まない・docs/22 §4.2 決定4）。[`Widget::Select`] と違うのは
    /// 正本へ書く形だけで、どちらになるかは台帳の型が決める（`edit::edit_widget`）。
    /// ID・ARN の並びと `InstanceType`（実 AWS の値域が宣言より広い）には使わない
    SelectList(Vec<String>),
    /// Key/Value の行の並び（`array<Tag>` の13件だけ・docs/27 §3.0）。
    ///
    /// `array<TagProperty>`（`PropagateAtLaunch` も持つ1件）は含めない（docs/27 §3.0）。
    /// 順序を持つ行の並びとして扱い、同じ `Key` の行も統合・並べ替えしない（docs/27 §3.0.1）。
    TagList,
    /// 構造を解釈しないので生のまま（`Named` / `Opaque` / `List(Named)` / `Union`）
    RawJson,
}

/// フォームで扱う `Named` 要素の名前。`TagProperty` は入れない（docs/27 §3.0）。
const TAG: &str = "Tag";

pub fn widget_for(ty: &PropType) -> Widget {
    match ty {
        PropType::Scalar(ScalarType::Bool) => Widget::Checkbox,
        PropType::Scalar(ScalarType::Int | ScalarType::Num) => Widget::Number,
        PropType::Scalar(ScalarType::Str) => Widget::Text,
        PropType::Enum(values) => Widget::Select(values.iter().map(|v| (*v).to_string()).collect()),
        PropType::List(inner) => match **inner {
            PropType::Scalar(s) => Widget::ScalarList(s),
            PropType::Named(TAG) => Widget::TagList,
            // それ以外の構造の並びは共通の形が無いのでフォームにしない（docs/27 §1.1）
            _ => Widget::RawJson,
        },
        PropType::Named(_) | PropType::Opaque | PropType::Union => Widget::RawJson,
    }
}

/// いま編集できるか。`createOnly` でも止めない（docs/54 §11）。
pub fn is_editable_now(def: &PropertyDef) -> bool {
    // `edit::editable` へ委譲する——「編集できるか」と「なぜできないか」を同じ規則から出す
    crate::play::project::edit::editable(def).is_ok()
}

/// そのプロパティの、いまの値（docs/60）。
///
/// `def.name` は入れ子の経路のことがある（`ModelSource.CopyFrom`）ので経路で読む
/// ——平らな `bag.get(def.name)` だと、書いてあるのに「未設定」に見える。
///
/// 行を組むところ（`rows_for`）と欄を開くところ（`panels::property_edit`）が必ずこの1つを
/// 通る——2つに書くと、行には値が出るのに欄は空、になる。
/// `tests/hud_inspector.rs` の `the_imported_value_reaches_the_field_and_the_row_alike` が見る。
pub fn current_value<'a>(bag: &'a PropertyBag, def: &PropertyDef) -> Option<&'a CfnValue> {
    iac_core::cfn::value_at(bag, def.name)
}

/// 画面に出す値。`may-secret` はマスクする（docs/17 §6.1）——
/// UI・ログ・スクリーンショットに出さない。
///
/// 「未設定」と「マスク」を混ぜない——前者は `None`。
pub fn display_value(def: &PropertyDef, value: Option<&CfnValue>) -> Option<String> {
    let v = value?;
    if matches!(
        def.sensitivity,
        Sensitivity::MaySecret | Sensitivity::Secret
    ) {
        return Some("••••（伏せています）".to_string());
    }
    Some(render(v))
}

/// 長い値は真ん中を省いて出す（右パネルは狭い）。
///
/// 後ろを切らない——ARN でいちばん要るのは末尾（`…::foundation-model/zai.glm-5`）。
/// 省いたら全文はホバーで出す（呼び側の責務）。`None` は省く必要が無い。
pub fn ellipsize(text: &str, max: usize) -> Option<String> {
    let count = text.chars().count();
    if count <= max {
        return None;
    }
    // 尻を厚く取る——ARN もパスも、見分けが付くのは末尾
    let tail = max * 2 / 3;
    let head = max.saturating_sub(tail).saturating_sub(1);
    let chars: Vec<char> = text.chars().collect();
    let front: String = chars[..head].iter().collect();
    let back: String = chars[count - tail..].iter().collect();
    Some(format!("{front}…{back}"))
}

/// 値を1行で表す。中身を解釈しない——構造は「{…}」で畳む。
fn render(v: &CfnValue) -> String {
    match v {
        CfnValue::Null => "null".to_string(),
        CfnValue::Bool(b) => b.to_string(),
        CfnValue::Str(s) => s.clone(),
        CfnValue::Num(n) => n.as_str().to_string(),
        CfnValue::List(items) => format!("[{} 件]", items.len()),
        CfnValue::Map(entries) => format!("{{{} 項目}}", entries.len()),
        // 参照は解決しない（docs/17 §5）。形が見えることが大事
        CfnValue::Expr(e) => match e.as_ref() {
            iac_core::CfnExpr::Ref(name) => format!("→ {name}"),
            iac_core::CfnExpr::GetAtt {
                logical_id,
                attribute,
            } => format!("→ {logical_id}.{attribute}"),
            iac_core::CfnExpr::Sub { template, .. } => format!("→ \"{template}\""),
            iac_core::CfnExpr::Other(_) => "→ (組み込み関数)".to_string(),
        },
    }
}

// =============================================================================
// SECURITY セクション
// =============================================================================

/// このサービスの安全設定を何としてUIに出すか。
///
/// S3 の公開制御は門ではなく `PublicAccessBlockConfiguration` の4値からの導出で、
/// `gate_open` は派生値・書き戻さない（docs/18 §5.1）。直接トグルさせると export が元の4値と食い違う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityModel {
    /// シムの門（SGの簡易表現）。直接トグルできる
    SecurityGroupGate,
    /// 4値からの導出（S3）。直接編集させず、4値はIaC DETAILSで触る
    PublicAccessBlock,
}

/// サービスIDから安全モデルを引く。
///
/// S3だけを分けている。「門の概念が無い（該当なし）」という3つ目の区分は作らない——
/// シムは全ノードに `gate_open` を適用しており、UIだけ「該当なし」と出すと、塞いでいるのに
/// 無いと言うことになる（区分を増やす話は docs/61 §5.3）。
pub fn security_model(service: &str) -> SecurityModel {
    match service {
        "s3" => SecurityModel::PublicAccessBlock,
        _ => SecurityModel::SecurityGroupGate,
    }
}

/// S3 の公開ブロック設定（`PublicAccessBlockConfiguration` の4値）から言えること。
///
/// 実際に外からアクセスできるかは言えない——バケットポリシーやアカウント側の設定も関わる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicAccess {
    /// 4項目すべて有効
    AllOn,
    /// 1項目以上が無効
    SomeOff,
    /// 設定そのものが無い
    NotSet,
    /// 書いていない項目がある（書いてある項目は有効）
    Incomplete,
    /// 参照式があって決められない
    Expression,
}

/// `PublicAccessBlockConfiguration` の4値。潰さずに持つ（docs/15「Bが満たすべき制約」§1）。
pub const PUBLIC_ACCESS_KEYS: [&str; 4] = [
    "BlockPublicAcls",
    "BlockPublicPolicy",
    "IgnorePublicAcls",
    "RestrictPublicBuckets",
];

/// バケットのプロパティから、公開ブロック設定の状態を導出する。
pub fn public_access(bucket: Option<&PropertyBag>) -> PublicAccess {
    let conf = match bucket.and_then(|b| b.get("PublicAccessBlockConfiguration")) {
        Some(CfnValue::Map(conf)) => conf,
        Some(_) => return PublicAccess::Expression,
        None => return PublicAccess::NotSet,
    };
    let values = PUBLIC_ACCESS_KEYS.map(|key| conf.get(key));
    // 1つ無効だと分かれば、ほかが読めなくても言える
    if values.contains(&Some(&CfnValue::Bool(false))) {
        PublicAccess::SomeOff
    } else if values
        .iter()
        .flatten()
        .any(|v| !matches!(v, CfnValue::Bool(_)))
    {
        PublicAccess::Expression
    } else if values.contains(&None) {
        PublicAccess::Incomplete
    } else {
        PublicAccess::AllOn
    }
}

/// IaC DETAILS の1行。
#[derive(Debug, Clone)]
pub struct PropertyRow {
    /// プロパティ名。定義が無くても名前は在る（未知プロパティ）
    pub name: String,
    /// 台帳の定義。`None` は未知プロパティ（表示するが編集させない・docs/17 §4）
    pub def: Option<&'static PropertyDef>,
    /// 値（無ければ未設定）
    pub value: Option<String>,
    pub badges: Vec<Badge>,
    pub widget: Widget,
    pub editable_now: bool,
}

impl PropertyRow {
    /// 画面に出す名前（docs/58 §3.6）。表示名が在ればそれ、無ければ CFn のプロパティ名。
    ///
    /// 名前が付いているかで、指の下に出すものが変わる（[`PropertyRow::name_hover`]）。
    /// 未知プロパティ（`def` が `None`）は必ず CFn の名前（docs/17 §4）。
    pub fn shown_name(&self) -> &str {
        self.def
            .and_then(|d| iac_core::display::display_name(d.cfn_type, d.name))
            .unwrap_or(self.name.as_str())
    }

    /// 指の下に出すもの——正本へ戻る道と、触れない理由。
    ///
    /// 「CFn を隠す」のではない（docs/58）——意味の名前を出したときは必ず
    /// `AWS::…::… の …` を添え、正本まで戻れるようにする（出していなければ添えない）。
    /// 触れない理由（`edit::editable`）と1つに束ね、呼び側の分岐を増やさない。
    pub fn name_hover(&self) -> Option<String> {
        let mut lines: Vec<String> = Vec::new();
        if let Some(def) = self.def {
            if iac_core::display::display_name(def.cfn_type, def.name).is_some() {
                lines.push(format!("{} の {}", def.cfn_type, def.name));
            }
            if let Err(why) = crate::play::project::edit::editable(def) {
                lines.push(why.text().to_string());
            }
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// リソース1つぶん（`LogicalId` 単位）。
///
/// 型でまとめない——ALB に Listener が2つあると、型で畳んだ瞬間に片方が消える（docs/18 §3.4）。
#[derive(Debug, Clone)]
pub struct ResourceInstance {
    /// 実体が在れば `Some`。`None` は「定義だけ」（設定できる項目を見せるため）
    pub logical_id: Option<LogicalId>,
    pub rows: Vec<PropertyRow>,
}

impl ResourceInstance {
    /// 設定先が無いことの断り書き（`logical_id` が `None` のときだけ）。
    ///
    /// 既定では出てこない（[`visible`]）が、「すべての定義を表示」では並ぶ。黙って触れない欄を
    /// 並べると「壊れている」に見えるので、置き場所が無いことを言う（docs/18 §5.7）。
    pub fn unbound_note(&self) -> Option<&'static str> {
        self.logical_id.is_none().then_some(
            "この型のリソースはこの建物にありません（定義だけの表示です）。\
             設定するには、この型を含む構成を取り込んでください",
        )
    }
}

/// CFnリソース型ごとのまとまり。中に実体が複数入りうる。
#[derive(Debug, Clone)]
pub struct ResourceGroup {
    pub cfn_type: String,
    /// `AWS::SQS::Queue` → `"Queue"`。見出しに使う
    pub short_name: String,
    pub instances: Vec<ResourceInstance>,
}

/// このノードの IaC DETAILS を組み立てる。
///
/// `bound` はこのノードに結ばれたリソース（`NodeBindings::resources_of`）。
/// `LogicalId` 単位で並べるので、同じ型が2つあっても両方出る。
///
/// 結ばれた実体が無い型は定義だけを出す。
///
/// 並び順はリソース型の名前順 → `LogicalId` 順 → 状態（✅📦📥➖）→ プロパティ名。
pub fn iac_details(
    service: &str,
    props: &IaCProperties,
    bound: &[LogicalId],
) -> Vec<ResourceGroup> {
    iac_details_with_related(service, props, &related_of(props, bound))
}

/// なぜこのリソースが関連しているか（画面で「どのプロパティ経由か」を説明するため）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedResource {
    pub logical_id: LogicalId,
    /// 主リソースから何歩目か。0 = 主リソース自身
    pub hops: usize,
    /// どの参照で繋がったか。主リソース自身は `None`
    pub via: Option<RelationVia>,
}

/// 関連の理由を1行で言えるだけの情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationVia {
    pub from: LogicalId,
    /// `"DefaultActions[0].TargetGroupArn"`
    pub property_path: String,
    pub kind: iac_core::ReferenceKind,
    /// 辿った向き。`false` = 相手からこちらを指している
    pub outgoing: bool,
}

impl RelationVia {
    /// 画面に出す一行。
    pub fn describe(&self) -> String {
        let arrow = if self.outgoing { "→" } else { "←" };
        let attr = match &self.kind {
            iac_core::ReferenceKind::Ref => String::new(),
            iac_core::ReferenceKind::GetAtt { attribute } => format!(".{attribute}"),
        };
        format!("{} {arrow} {}{attr}", self.from, self.property_path)
    }
}

/// 主リソースから参照で辿れるリソース（docs/17 §9-1）。
///
/// `NodeBinding` は主リソースしか持たないので、Listener / TargetGroup / Cluster はここで拾う。
/// 関係表は保存せず参照から導出し、向きを問わず辿れる限り辿る（LoadBalancer ← Listener → TargetGroup）。
///
/// 関連欄は「辿れるもの一覧」ではなく、選択対象の直接の構成・所属を読む場所なので、
/// 次の3つで止める（どれも止めないと、どの建物を選んでも同じ VPC の顔ぶれが並ぶ）:
///
/// - 辿り着いた囲い（VPC / Subnet）——自分が属する親だけは辿る。起点の囲いは展開する
///   （docs/34 段1）。囲いかどうかは [`iac_core::enclosure`] から引く
/// - IAM から先は IAM の型だけ（docs/55 §5.1.1）
/// - 他の建物へは渡らない（docs/60 段5）
pub fn related_with_reason(props: &IaCProperties, bound: &[LogicalId]) -> Vec<RelatedResource> {
    let refs = iac_core::derive_references(props);
    // 囲いの顔ぶれと親子は1度だけ引く（辿るたびに導くと O(n²)）
    let enclosure_parent: BTreeMap<LogicalId, Option<LogicalId>> =
        iac_core::enclosure::enclosures_of(props)
            .into_iter()
            .map(|e| (e.id, e.parent))
            .collect();
    let mut seen: BTreeSet<LogicalId> = bound.iter().cloned().collect();
    let mut out: Vec<RelatedResource> = bound
        .iter()
        .map(|id| RelatedResource {
            logical_id: id.clone(),
            hops: 0,
            via: None,
        })
        .collect();

    // 幅優先——`hops` を「最短で何歩か」にするため
    let mut i = 0;
    while i < out.len() {
        let current = out[i].logical_id.clone();
        let hops = out[i].hops + 1;
        let reached = out[i].hops > 0;
        i += 1;
        // 辿り着いた囲いから先へは行かない。ただし自分が属する囲いだけは辿る（Subnet → その VPC）
        // ——所属は「どの Subnet の、どの VPC か」まで読めて意味を持つ
        if reached && let Some(parent) = enclosure_parent.get(&current) {
            if let Some(parent) = parent.clone()
                && props.contains(&parent)
                && seen.insert(parent.clone())
            {
                out.push(RelatedResource {
                    logical_id: parent,
                    hops,
                    via: Some(RelationVia {
                        from: current.clone(),
                        property_path: "VpcId".to_string(),
                        kind: iac_core::ReferenceKind::Ref,
                        outgoing: true,
                    }),
                });
            }
            continue;
        }
        // IAM へ辿り着いたら、そこから先は IAM の型だけ（docs/55 §5.1.1）——止めないと、同じ
        // `ExecRole` を使う別の Lambda が出る（docs/55 §11.3 の受入12 が拒む状態）。囲いのように止めきれないのは、`AWS::IAM::Policy` が
        // Role を指す側で、インラインポリシーは逆向きにしか辿れないため
        let from_iam = reached
            && props
                .get(&current)
                .is_some_and(|r| iac_core::relation::is_iam(&r.cfn_type));
        for r in &refs {
            let (next, outgoing) = if r.from_logical_id == current {
                match &r.to {
                    iac_core::ReferenceTarget::Resource(id) => (Some(id.clone()), true),
                    // Parameter・擬似パラメータは辿らない（リソースではない）
                    iac_core::ReferenceTarget::Unresolved(_) => (None, true),
                }
            } else if r.to == iac_core::ReferenceTarget::Resource(current.clone()) {
                (Some(r.from_logical_id.clone()), false)
            } else {
                (None, true)
            };
            // IAM から出るのは IAM だけ（上の但し書き）
            if let Some(id) = &next
                && from_iam
                && !props
                    .get(id)
                    .is_some_and(|r| iac_core::relation::is_iam(&r.cfn_type))
            {
                continue;
            }
            // 他の建物へは渡らない（docs/60 段5）——建物は盤面に自分で立っているので、
            // 共有 Knowledge Base や共有ロール越しに別の建物を並べない。
            // 囲いは含まない（`is_placeable_building`）——VPC は上の枝で辿る
            if let Some(id) = &next
                && props
                    .get(id)
                    .is_some_and(|r| iac_core::relation::is_placeable_building("aws", &r.cfn_type))
            {
                continue;
            }
            if let Some(id) = next
                && props.contains(&id)
                && seen.insert(id.clone())
            {
                out.push(RelatedResource {
                    logical_id: id,
                    hops,
                    via: Some(RelationVia {
                        from: r.from_logical_id.clone(),
                        property_path: r.property_path.clone(),
                        kind: r.kind.clone(),
                        outgoing,
                    }),
                });
            }
        }
    }
    out
}

/// 関連リソースのIDだけ（表示に理由が要らない経路向け）。
pub fn related_of(props: &IaCProperties, bound: &[LogicalId]) -> Vec<LogicalId> {
    related_with_reason(props, bound)
        .into_iter()
        .map(|r| r.logical_id)
        .collect()
}

fn iac_details_with_related(
    service: &str,
    props: &IaCProperties,
    bound: &[LogicalId],
) -> Vec<ResourceGroup> {
    // 結ばれた実体を型ごとに集める。台帳に無い型でも落とさない（docs/17 §4）
    let mut live: BTreeMap<String, Vec<(&LogicalId, &IaCResource)>> = BTreeMap::new();
    for id in bound {
        if let Some(res) = props.get(id) {
            live.entry(res.cfn_type.clone())
                .or_default()
                .push((id, res));
        }
    }

    // このサービスの型に加え、結ばれた実体の型の定義も引く——関連リソースは別のサービスの
    // 型でもありうる（親の囲い等）。引かないと、台帳に在るプロパティが「未対応」と出る
    let mut defs_by_type: BTreeMap<&'static str, Vec<&'static PropertyDef>> = BTreeMap::new();
    for def in ledger::all()
        .iter()
        .filter(|d| d.service == service || live.contains_key(d.cfn_type))
    {
        defs_by_type.entry(def.cfn_type).or_default().push(def);
    }
    for defs in defs_by_type.values_mut() {
        defs.sort_by_key(|d| (state_order(d.state), d.name));
    }

    let types: BTreeSet<String> = defs_by_type
        .keys()
        .map(|t| (*t).to_string())
        .chain(live.keys().cloned())
        .collect();

    types
        .into_iter()
        .map(|cfn_type| {
            let defs = defs_by_type
                .get(cfn_type.as_str())
                .cloned()
                .unwrap_or_default();
            let instances = match live.get(&cfn_type) {
                // 実体ごとに1つ。`LogicalId` 順で安定させる
                Some(items) => {
                    let mut items = items.clone();
                    items.sort_by_key(|(id, _)| (*id).clone());
                    items
                        .into_iter()
                        .map(|(id, res)| ResourceInstance {
                            logical_id: Some(id.clone()),
                            // 実体が在るので `bound`——`Properties` を持たない直後でも設定先は在る
                            // （`bag.is_some()` で代用しない）
                            rows: rows_for(&defs, res.props(), true),
                        })
                        .collect()
                }
                // 結ばれていない型は定義だけ
                None => vec![ResourceInstance {
                    logical_id: None,
                    rows: rows_for(&defs, None, false),
                }],
            };
            let short_name = cfn_type
                .rsplit("::")
                .next()
                .unwrap_or(&cfn_type)
                .to_string();
            ResourceGroup {
                cfn_type,
                short_name,
                instances,
            }
        })
        .collect()
}

/// 定義の行 ＋ 定義に無いプロパティ（未知）の行。
///
/// 未知プロパティを落とさない（docs/17 §4）。`bound` は設定先のリソースが在るか——
/// 無ければ台帳が編集可と言っていても欄を出さない（docs/18 §5.7）。
fn rows_for(
    defs: &[&'static PropertyDef],
    bag: Option<&PropertyBag>,
    bound: bool,
) -> Vec<PropertyRow> {
    let mut rows: Vec<PropertyRow> = defs
        .iter()
        .map(|def| {
            let raw = bag.and_then(|b| current_value(b, def));
            PropertyRow {
                name: def.name.to_string(),
                def: Some(def),
                value: display_value(def, raw),
                badges: badges(def),
                widget: widget_for(&def.ty),
                editable_now: bound && is_editable_now(def),
            }
        })
        .collect();

    if let Some(bag) = bag {
        // 経路の根も「既知」に含める——`ModelSource.CopyFrom` を宣言している以上、
        // `ModelSource` は未知ではない（入れないと、台帳に無い根が未知として二重に出る）
        let known: BTreeSet<&str> = defs
            .iter()
            .flat_map(|d| {
                let root = d.name.split('.').next().unwrap_or(d.name);
                [d.name, root]
            })
            .collect();
        for (name, value) in bag.iter().filter(|(n, _)| !known.contains(n.as_str())) {
            rows.push(PropertyRow {
                name: name.clone(),
                def: None,
                value: Some(render(value)),
                badges: vec![Badge::Unknown],
                widget: Widget::RawJson,
                // 意味が分かっていないものを編集させると壊れる（docs/17 §4）
                editable_now: false,
            });
        }
    }
    rows
}

/// ✅ → 📦 → 📥 → ➖。前面に出すべきものが上。
fn state_order(s: State) -> u8 {
    match s {
        State::Modeled => 0,
        State::HeldOnly => 1,
        State::ImportOnly => 2,
        State::NotHeld => 3,
    }
}

// =============================================================================
// 既定の絞り込み（docs/18 §5.7）
// =============================================================================

/// IaC DETAILS の表示範囲（docs/18 §5.7・2026-08-05決定）。
///
/// [`iac_details`] は常に全件を組み、[`visible`] で落とす——混ぜると「すべて表示」だけ
/// 別経路になり、既定の行と全件の行が食い違う。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailScope {
    /// 既定。このノードで値を見られる／いま設定できる項目だけ
    #[default]
    Relevant,
    /// すべての台帳定義。切替で明示的に開いたときだけ
    All,
}

/// 既定の絞り込みを当てる（docs/18 §5.7）。
///
/// 残す条件は「値がある」か「いま編集できる」の1つだけで、§5.7 の表がそのまま出る:
///
/// | 対象 | どうなるか | なぜ |
/// |---|---|---|
/// | `📦保持のみ` | 値があるときだけ | 編集できない（§5.5.1）ので、残る条件は値だけ |
/// | `✅` で未設定・編集可 | 出る | 隠すと設定したい人の入口が消える |
/// | `readOnly` / 配置後の `createOnly` | 値があるときだけ | 同上 |
/// | 未知プロパティ | 出る | 必ず値を持つ（docs/17 §4 で落とさない） |
/// | 紐付くリソースが無い定義 | 消える | `bound` が偽なので `editable_now` も偽、値も無い |
///
/// 値のある行は決して消えない。空になった実体・型は見出しごと落とす。
pub fn visible(groups: Vec<ResourceGroup>, scope: DetailScope) -> Vec<ResourceGroup> {
    match scope {
        DetailScope::All => groups,
        DetailScope::Relevant => groups
            .into_iter()
            .filter_map(|mut g| {
                g.instances = g
                    .instances
                    .into_iter()
                    .filter_map(|mut inst| {
                        inst.rows.retain(|r| r.value.is_some() || r.editable_now);
                        (!inst.rows.is_empty()).then_some(inst)
                    })
                    .collect();
                (!g.instances.is_empty()).then_some(g)
            })
            .collect(),
    }
}

// =============================================================================
// 階層の深さ（docs/18 §5.9）
// =============================================================================

/// IaC DETAILS の階層の深さ。
///
/// 1種1件（素の Lambda 等）で折りたたみを2つ開かせないために畳む。§5.6 の「型で畳まない」は
/// 覆さない——衝突が起こりえない構成だけを畳む。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DetailLayout {
    /// 型 → 論理ID → プロパティ の2段（既定）
    #[default]
    Nested,
    /// 1種1件。論理IDは見出しへ併記し、プロパティを直下へ置く
    Flat(LogicalId),
}

impl DetailLayout {
    /// 畳むならその論理ID。
    ///
    /// 畳んでも論理IDは消さない（書き出したテンプレートとの対応が消える）。
    pub fn flattened(&self) -> Option<&LogicalId> {
        match self {
            DetailLayout::Flat(id) => Some(id),
            DetailLayout::Nested => None,
        }
    }

    /// この型のまとまりを畳むか。
    ///
    /// 対象はその実体を含むまとまり1つ。定義だけのまとまり（全件表示の `Alias` 等）は
    /// 畳まない——どの型の定義だったのかが消える。
    pub fn flattens(&self, group: &ResourceGroup) -> bool {
        self.flattened().is_some_and(|only| {
            group
                .instances
                .iter()
                .any(|i| i.logical_id.as_ref() == Some(only))
        })
    }
}

/// 階層を畳むかを決める（docs/18 §5.9）。
///
/// 判定は「対応する CFn リソースの集合」で行い、表示する行の数では決めない——絞り込みで
/// 行が0になった型もリソースとしては在り、行数で見ると ALB の Listener が混ざる。
///
/// 見る集合は [`iac_details`] と同じ（主リソース＋参照で辿れるもののうち、正本に実体が在るもの）。
/// ちょうど1件なら畳み、2件以上なら同じ型でも別の型でも畳まない。
pub fn detail_layout(props: &IaCProperties, bound: &[LogicalId]) -> DetailLayout {
    let resources: Vec<LogicalId> = related_of(props, bound)
        .into_iter()
        .filter(|id| props.contains(id))
        .collect();
    match resources.as_slice() {
        [only] => DetailLayout::Flat(only.clone()),
        _ => DetailLayout::Nested,
    }
}

/// このサービスの台帳定義の数（切替の文言に使う）。
///
/// 実体の数では数えない——Listener が2つあっても「定義」は1組である。
pub fn definition_count(service: &str) -> usize {
    ledger::all()
        .iter()
        .filter(|d| d.service == service)
        .count()
}

/// 全件へ切り替える操作の文言（docs/18 §5.7）。
///
/// 数は台帳定義の数であって持っている値の数ではないので、「すべての定義を表示」と言う。
pub fn show_all_label(service: &str) -> String {
    format!("すべての定義を表示 ({})", definition_count(service))
}

/// 右パネルの見出し（サービス名と論理ID）。
///
/// サービス名だけでは EC2 が3台在るとき見分けられない。論理IDが唯一の見分け
/// （盤面の位置は動き、`NodeId` は人の言葉ではない）。正本に結ばれていなければ `None` で、
/// 何も出さない（「（不明）」と書かない）。並べるのは主リソース1つ（docs/17 §9-1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeTitle {
    /// カタログのサービス名（`Amazon EC2`）
    pub service: String,
    /// 正本の論理ID（`Web1`）——結ばれていなければ `None`
    pub logical_id: Option<String>,
}

impl NodeTitle {
    /// 主リソースから作る（純関数）。
    pub fn new(service: &str, bound: &[LogicalId]) -> Self {
        Self {
            service: service.to_string(),
            // 先頭が主リソース（docs/17 §9-1）
            logical_id: bound.first().map(|l| l.to_string()),
        }
    }

    /// 1行に畳んだ姿（テストと、狭い場所のため）。
    ///
    /// 画面では2つを別の強さで出すので、この文字列をそのまま描くわけではない。
    pub fn one_line(&self) -> String {
        match &self.logical_id {
            Some(id) => format!("{} ({id})", self.service),
            None => self.service.clone(),
        }
    }
}

/// 必須なのに未設定（docs/18 §5.7）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingRequired {
    pub logical_id: LogicalId,
    pub property: String,
}

impl MissingRequired {
    /// 画面に出す一行。
    pub fn text(&self) -> String {
        format!("{}.{} が未設定です", self.logical_id, self.property)
    }
}

/// 必須の警告の見出し。取り込んだ構成のときだけ出る。
pub const MISSING_REQUIRED_HEADING: &str =
    "取り込んだ構成に、実物では必須のプロパティが書かれていません";

/// 必須なのに値が無い項目を集める（docs/18 §5.7）。
///
/// 絞り込みとは独立に見る（渡すのは [`iac_details`] の全件）——既定で隠れている行でも、
/// 欠けていることは伝える。
///
/// `InGame` では出さない——ゲーム内で置いた直後は必須も未設定が設計どおり（docs/20 §1.2）で、
/// 鳴らすと常に鳴る警告になる。書き出し前の警告は別の経路（docs/17 §7 の
/// `ExportReport::missing_required`）。
pub fn missing_required(
    groups: &[ResourceGroup],
    source: Option<&ImportSource>,
) -> Vec<MissingRequired> {
    // 取り込んでいない正本には言わない。`None`（まだ何も無い）も同じ
    match source {
        Some(ImportSource::CfnTemplate | ImportSource::LiveAccount { .. }) => {}
        Some(ImportSource::InGame) | None => return Vec::new(),
    }
    let mut out = Vec::new();
    for g in groups {
        for inst in &g.instances {
            // 実体が無い定義は対象外
            let Some(logical_id) = &inst.logical_id else {
                continue;
            };
            for row in &inst.rows {
                if row.value.is_none() && row.def.is_some_and(|d| d.flags.required) {
                    out.push(MissingRequired {
                        logical_id: logical_id.clone(),
                        property: row.name.clone(),
                    });
                }
            }
        }
    }
    out
}
