//! CFn 正本から CDK TypeScript の字面を作る（docs/40 段1・保持モード）。
//!
//! - 目的は落とさないことで、美しさではない。優先するのは往復可能性・差分の安定・未対応プロパティを
//!   落とさないの3つ。人が手書きしたような CDK は v1 の非目的（docs/40 §1）で、`as any` が出るのは
//!   読みやすさより落とさないを選んだ結果。
//! - L1 Construct 中心。L1（`CfnBucket` 等）のプロパティは CFn 名の lowerCamelCase そのままなので
//!   機械変換で足りる。台帳の `cdk_prop` は L2 の名前で意味の変換が入っており（`ImageId → machineImage`）、
//!   L1 で使うと通らないコードになる（docs/40 §0.1）。
//! - 決定的。同じ正本から同じ字面——走査は `BTreeMap` の順のままで、ハッシュ順を混ぜない。
//! - 盤面も画面も知らない。`IaCProperties` と `String` だけを見る純関数。

use std::collections::BTreeSet;

use crate::cfn::{CfnExpr, CfnValue, LogicalId, RefName};
use crate::model::IaCProperties;

/// CFn のプロパティ名 → L1 のプロパティ名（純関数）。
///
/// 先頭1文字を小文字にするだけ（L1 は CFn の構造そのまま）。連続する大文字は潰さない——
/// CDK 側も先頭1文字だけを落としている。
fn prop_name(cfn_name: &str) -> String {
    let mut chars = cfn_name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// TypeScript の予約語（変数名にできない）。
const RESERVED: [&str; 37] = [
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// 論理ID → 変数名（純関数）。
///
/// 予約語とぶつかったら接尾辞を付ける（`Default` → `default_`）——黙って別名にせず、元の名前を読めるようにする。
fn var_name(logical_id: &LogicalId) -> String {
    let name = prop_name(logical_id.as_str());
    if RESERVED.contains(&name.as_str()) {
        format!("{name}_")
    } else {
        name
    }
}

/// 保存先の名前から、Stack のクラス名を作る（純関数・docs/40 §4.2）。
///
/// `my stack-2.ts` のような名前が来るので、TypeScript の識別子へ均す。
///
/// | 入力（ファイル名の幹） | 出力 |
/// |---|---|
/// | `my stack-2` | `MyStack2` |
/// | `two-vpcs-demo` | `TwoVpcsDemo` |
/// | `123` | `Stack123`（数字で始まる識別子は書けない） |
/// | `` / `---` | `Stack`（空のクラス名を出さない） |
///
/// 区切りは英数字でないもの全部（空白・`-`・`_`・`.`・日本語…。並べて数えると次に来る文字で漏れる）。
/// 英数字以外は落とすので、日本語だけの名前は `Stack` になる。
pub fn class_name_for(file_stem: &str) -> String {
    let mut out = String::new();
    for word in file_stem.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    // 数字で始まると識別子にならないので、空のときと同じ既定を前に付ける
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        return format!("Stack{out}");
    }
    out
}

/// TypeScript の文字列リテラル（純関数）。
///
/// 単引用符で囲み、`\` と `'` を escape する（素通しだと、値にクォートが入っただけで壊れたコードが出る）。
/// 改行・タブも字面で出す（生の改行はリテラルを閉じなくする）。
fn ts_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// `Ref` の宛先をどう出すか決めるための文脈。
///
/// 論理 ID かパラメータかで書き方が変わるので、「正本の `Resources` に在るか」の1本で決める（docs/40 §3.1）。
pub struct Scope {
    resources: BTreeSet<String>,
}

impl Scope {
    /// 正本から作る。
    pub fn of(props: &IaCProperties) -> Self {
        Self {
            resources: props
                .iter()
                .map(|(id, _)| id.as_str().to_string())
                .collect(),
        }
    }

    fn is_resource(&self, name: &str) -> bool {
        self.resources.contains(name)
    }
}

/// 擬似パラメータ → `cdk.Aws` の定数（純関数）。
///
/// 知らない擬似パラメータは `None`——推測で定数名を作らない（存在しない名前は通らないコードになる）。
fn pseudo(name: &str) -> Option<&'static str> {
    Some(match name {
        "AWS::AccountId" => "cdk.Aws.ACCOUNT_ID",
        "AWS::Region" => "cdk.Aws.REGION",
        "AWS::Partition" => "cdk.Aws.PARTITION",
        "AWS::StackName" => "cdk.Aws.STACK_NAME",
        "AWS::StackId" => "cdk.Aws.STACK_ID",
        "AWS::URLSuffix" => "cdk.Aws.URL_SUFFIX",
        "AWS::NotificationARNs" => "cdk.Aws.NOTIFICATION_ARNS",
        "AWS::NoValue" => "cdk.Aws.NO_VALUE",
        _ => return None,
    })
}

/// `Ref` の出し方（純関数）。
fn ts_ref(name: &RefName, scope: &Scope) -> String {
    let raw = name.as_str();
    // 正本に在る論理 ID なら、その変数の `.ref`（CDK が加工した実際の名前を指す。
    // 文字列で `'SandboxVpc'` と書くと食い違う）
    if scope.is_resource(raw) {
        let Ok(id) = LogicalId::parse(raw) else {
            // 論理 ID として読めないものは文字列参照へ落とす（落とさないことが優先で、panic しない）
            return format!("cdk.Fn.ref({})", ts_string(raw));
        };
        return format!("{}.ref", var_name(&id));
    }
    // 擬似パラメータは定数へ
    if let Some(konst) = pseudo(raw) {
        return konst.to_string();
    }
    // パラメータ（`Parameters` 節・別スタック）
    format!("cdk.Fn.ref({})", ts_string(raw))
}

/// 組み込み関数の出し方（純関数・docs/40 §3.1）。
fn ts_expr(e: &CfnExpr, scope: &Scope) -> String {
    match e {
        CfnExpr::Ref(name) => ts_ref(name, scope),
        // `.attrXxx` を使わない——L1 の属性名は型ごとに違い表を持つことになる（docs/40 §3.1）。
        // `Fn.getAtt` は常に通る
        CfnExpr::GetAtt {
            logical_id,
            attribute,
        } => format!(
            "cdk.Fn.getAtt({}, {})",
            ts_string(logical_id.as_str()),
            ts_string(attribute)
        ),
        CfnExpr::Sub { template, vars } => {
            if vars.is_empty() {
                format!("cdk.Fn.sub({})", ts_string(template))
            } else {
                let inner: Vec<String> = vars
                    .iter()
                    .map(|(k, v)| format!("{}: {}", ts_string(k), ts_value(v, scope)))
                    .collect();
                format!(
                    "cdk.Fn.sub({}, {{ {} }})",
                    ts_string(template),
                    inner.join(", ")
                )
            }
        }
        // 未対応の組み込み関数は生のまま埋める（docs/40 §3.2）——保持モードの核で、解釈できなくても
        // 落とさない。CDK の型は生の `{"Fn::Join": …}` を受けないので `as any` が要る
        CfnExpr::Other(raw) => format!("({} as any)", ts_value(raw, scope)),
    }
}

/// 値の出し方（純関数・docs/40 §3）。`CfnValue` のどの腕にも出し方が在る——1つでも落とすと保持を名乗れない。
fn ts_value(v: &CfnValue, scope: &Scope) -> String {
    match v {
        // `null` ではなく `undefined`——CDK は `undefined` を「書かない」と解釈し、`null` は値として書く
        CfnValue::Null => "undefined".to_string(),
        CfnValue::Bool(b) => b.to_string(),
        CfnValue::Str(s) => ts_string(s),
        // 字面のまま（`1.50` を `1.5` にしない・docs/17 §2）
        CfnValue::Num(n) => n.as_str().to_string(),
        CfnValue::List(items) => {
            let inner: Vec<String> = items.iter().map(|i| ts_value(i, scope)).collect();
            format!("[{}]", inner.join(", "))
        }
        CfnValue::Map(map) => {
            // キーは CFn のまま（L1 の中身は生の CFn 構造。`prop_name` を当てるのは最上位だけ）
            let inner: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", ts_key(k), ts_value(v, scope)))
                .collect();
            format!("{{ {} }}", inner.join(", "))
        }
        CfnValue::Expr(e) => ts_expr(e, scope),
    }
}

/// オブジェクトのキー（純関数）。識別子として書ける形なら裸で、そうでなければクォートする
/// （`Fn::Join` のようなコロンを含むキーは裸で書けない）。
fn ts_key(k: &str) -> String {
    let ok = !k.is_empty()
        && k.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ok { k.to_string() } else { ts_string(k) }
}

/// CFn の型名 → L1 の `cdk.aws_xxx.CfnYyy`（純関数）。
///
/// `AWS::EC2::VPC` → `cdk.aws_ec2.CfnVPC`（サービス名は小文字、型名はそのまま `Cfn` を前置）。
/// `AWS::` で始まる3段でない型名は `None`——推測で組み立てない（`Custom::` や `Alexa::` は L1 の形が違う）。
fn l1_class(cfn_type: &str) -> Option<String> {
    let parts: Vec<&str> = cfn_type.split("::").collect();
    if parts.len() != 3 || parts[0] != "AWS" {
        return None;
    }
    Some(format!(
        "cdk.aws_{}.Cfn{}",
        parts[1].to_lowercase(),
        parts[2]
    ))
}

/// 出せなかったもの（docs/40 受入7・docs/17「損失は必ず報告」）。黙って落とさず、必ず報せる。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CdkReport {
    /// `Resources` 以外の節（`Parameters` / `Outputs` / `Conditions`…）。v1 では出さず、
    /// 出さないことを報せる（docs/40 §3.3）。
    pub skipped_sections: Vec<String>,
    /// L1 のクラス名を作れなかった型——`CfnResource`（総称）で出した。
    pub generic_resources: Vec<LogicalId>,
    /// `DependsOn` を出した件数（情報）。
    pub depends_on: usize,
    /// `DependsOn` を出せなかったもの——想定外の形、または指す先が正本に無い。
    pub unwritable_depends_on: Vec<LogicalId>,
    /// `readOnly` なので出さなかったプロパティ（`(論理ID, プロパティ名)`）。
    ///
    /// L1 の props に `readOnly` は無く（`Arn` は `attrArn` という読み取り側）、出すと通らない
    /// コードになる。判断は CFn 書き出しと同じ [`crate::ledger::is_read_only`] の1本。
    pub read_only_omitted: Vec<(LogicalId, String)>,
    /// 依存が輪になっていて、宣言の順に並べられなかったもの。CloudFormation は循環参照を
    /// 受け付けないので、ここに入るのは取り込んだテンプレートが既に壊れている場合。
    pub cyclic_resources: Vec<LogicalId>,
}

/// 宣言の順を決める（純関数・docs/40 §4.4）。
///
/// `const` は宣言前に使えない（TypeScript の temporal dead zone）ので、`LogicalId` の昇順で出すと
/// `sandboxVpc.ref` が宣言の前に現れて通らない。指している先を先に出す（depth-first）。
/// 同じ深さの並びは `LogicalId` の昇順——2回出して1バイトも変わらない（docs/40 受入2）。
///
/// 輪になっていたら、その分は後ろへ回して報せる（黙って壊れたコードを出さない）。
fn emit_order(props: &IaCProperties, report: &mut CdkReport) -> Vec<LogicalId> {
    use std::collections::{BTreeMap, BTreeSet};

    // 指している先（同じ正本の中のリソースだけ）。`DependsOn` も依存である
    let mut needs: BTreeMap<LogicalId, BTreeSet<LogicalId>> = props
        .iter()
        .map(|(id, _)| (id.clone(), BTreeSet::new()))
        .collect();
    for r in crate::relation::derive_references(props) {
        if let crate::relation::ReferenceTarget::Resource(to) = &r.to
            && to != &r.from_logical_id
            && props.get(to).is_some()
            && let Some(set) = needs.get_mut(&r.from_logical_id)
        {
            set.insert(to.clone());
        }
    }
    for (id, res) in props.iter() {
        for dep in res.depends_on.names() {
            if let Ok(dep) = LogicalId::parse(dep)
                && &dep != id
                && props.get(&dep).is_some()
                && let Some(set) = needs.get_mut(id)
            {
                set.insert(dep);
            }
        }
    }

    // 深さ優先。`Done` になった順が宣言の順になる
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Open,
        Done,
    }
    let mut mark: BTreeMap<LogicalId, Mark> = BTreeMap::new();
    let mut out: Vec<LogicalId> = Vec::new();
    let mut cyclic: BTreeSet<LogicalId> = BTreeSet::new();

    // 再帰にしない——深いテンプレートでスタックを使い切らない
    for root in needs.keys() {
        if mark.contains_key(root) {
            continue;
        }
        let mut stack: Vec<(LogicalId, bool)> = vec![(root.clone(), false)];
        while let Some((id, expanded)) = stack.pop() {
            if expanded {
                if mark.get(&id) != Some(&Mark::Done) {
                    mark.insert(id.clone(), Mark::Done);
                    out.push(id);
                }
                continue;
            }
            match mark.get(&id) {
                // 既に出した
                Some(Mark::Done) => continue,
                // 辿っている途中でまた来た＝輪
                Some(Mark::Open) => {
                    cyclic.insert(id.clone());
                    continue;
                }
                None => {}
            }
            mark.insert(id.clone(), Mark::Open);
            stack.push((id.clone(), true));
            // 昇順で積むと降順で取り出されるので、逆順に積む（昇順で辿るため）
            for dep in needs.get(&id).into_iter().flatten().rev() {
                if mark.get(dep) != Some(&Mark::Done) {
                    stack.push((dep.clone(), false));
                }
            }
        }
    }
    report.cyclic_resources = cyclic.into_iter().collect();
    out
}

/// 正本1つぶんを1ファイルの TypeScript にする（純関数・docs/40 段2）。決定的。
///
/// 論理 ID はそのまま第2引数に使う（docs/40 §2.1）。CDK は論理 ID を加工するので同じ物理リソースは
/// 指さない——保証は「同じ意味のスタックが作れる」まで。
pub fn stack_file(doc: &crate::model::IaCDocument, class_name: &str) -> (String, CdkReport) {
    let scope = Scope::of(&doc.resources);
    let mut report = CdkReport::default();
    let mut body = String::new();

    // 依存の順に並べる（理由は `emit_order`・docs/40 §4.4）
    let order = emit_order(&doc.resources, &mut report);
    for id in &order {
        let res = doc
            .resources
            .get(id)
            .expect("並べ替えは正本のIDからしか作らない");
        let var = var_name(id);
        let class = match l1_class(&res.cfn_type) {
            Some(c) => c,
            None => {
                // 落とさない——総称の `CfnResource` なら型名を生で渡せる
                report.generic_resources.push(id.clone());
                "cdk.CfnResource".to_string()
            }
        };
        body.push_str(&format!(
            "    const {var} = new {class}(this, {}, {{\n",
            ts_string(id.as_str())
        ));
        // 総称のときは型名も渡す（L1 と引数の形が違う）
        if report.generic_resources.last() == Some(id) {
            body.push_str(&format!("      type: {},\n", ts_string(&res.cfn_type)));
            match res.props() {
                Some(bag) if !bag.is_empty() => {
                    let mut inner: Vec<String> = Vec::new();
                    for (k, v) in bag.iter() {
                        // 総称でも `readOnly` は入力ではない（docs/17 §2）
                        if crate::ledger::is_read_only(&res.cfn_type, k) {
                            report.read_only_omitted.push((id.clone(), k.clone()));
                            continue;
                        }
                        inner.push(format!("{}: {}", ts_key(k), ts_value(v, &scope)));
                    }
                    if !inner.is_empty() {
                        body.push_str(&format!("      properties: {{ {} }},\n", inner.join(", ")));
                    }
                }
                _ => {}
            }
        } else if let Some(bag) = res.props() {
            // 最上位のプロパティ名だけ lowerCamelCase（中身は生の CFn 構造のまま）
            for (k, v) in bag.iter() {
                // CFn 書き出しと同じ判断（`ledger::is_read_only`）
                if crate::ledger::is_read_only(&res.cfn_type, k) {
                    report.read_only_omitted.push((id.clone(), k.clone()));
                    continue;
                }
                body.push_str(&format!(
                    "      {}: {},\n",
                    ts_key(&prop_name(k)),
                    ts_value(v, &scope)
                ));
            }
        }
        body.push_str("    });\n");
        // `DependsOn` を落とさない——L1 には props で渡せないので `addDependency` を使う（順序は正本のまま）。
        // `Other`（想定外の形）は出せないので報せる
        let deps: Vec<String> = match &res.depends_on {
            crate::model::DependsOn::Unset => Vec::new(),
            crate::model::DependsOn::One(d) => vec![d.clone()],
            crate::model::DependsOn::Many(v) => v.clone(),
            crate::model::DependsOn::Other(_) => {
                report.unwritable_depends_on.push(id.clone());
                Vec::new()
            }
        };
        for dep in deps {
            // 正本に在るものだけ——無いものを指すと通らないコードになる
            if scope.is_resource(&dep)
                && let Ok(d) = LogicalId::parse(&dep)
            {
                body.push_str(&format!("    {var}.addDependency({});\n", var_name(&d)));
                report.depends_on += 1;
            } else {
                report.unwritable_depends_on.push(id.clone());
            }
        }
        body.push('\n');
    }

    // 出さなかった節を報せる（docs/17「損失は必ず報告」）
    for key in doc.other_sections.keys() {
        report.skipped_sections.push(key.clone());
    }

    let text = format!(
        "// **生成物**。手で編集しない（docs/40）。\n\
         //\n\
         // ⚠️ 保持モード——**往復可能性・差分の安定・落とさないこと**を優先しており、\n\
         // **人が手書きしたような CDK ではない**。`as any` は未対応の組み込み関数である。\n\
         //\n\
         // ⚠️ **論理IDは CDK が加工する**ので、これを deploy しても\n\
         // **元のスタックと同じ物理リソースにはならない**（移行の道具ではない）。\n\
         \n\
         import * as cdk from 'aws-cdk-lib';\n\
         import {{ Construct }} from 'constructs';\n\
         \n\
         export class {class_name} extends cdk.Stack {{\n\
         \x20 constructor(scope: Construct, id: string, props?: cdk.StackProps) {{\n\
         \x20   super(scope, id, props);\n\
         \n{body}\x20 }}\n\
         }}\n"
    );
    (text, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope_of(names: &[&str]) -> Scope {
        Scope {
            resources: names.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn the_property_name_only_lowers_the_first_letter() {
        assert_eq!(prop_name("InstanceType"), "instanceType");
        // 連続する大文字を潰さない
        assert_eq!(prop_name("VpcId"), "vpcId");
        assert_eq!(prop_name("CidrBlock"), "cidrBlock");
        assert_eq!(prop_name(""), "");
    }

    /// クォートを素通しにすると壊れたコードが出る。
    #[test]
    fn strings_are_escaped() {
        assert_eq!(ts_string("a'b"), "'a\\'b'");
        assert_eq!(ts_string("a\\b"), "'a\\\\b'");
        // 生の改行はリテラルを閉じられなくする
        assert_eq!(ts_string("a\nb"), "'a\\nb'");
    }

    /// 予約語は接尾辞で避ける（黙って別名にしない）。
    #[test]
    fn reserved_words_get_a_suffix() {
        let id = |s: &str| LogicalId::parse(s).unwrap();
        assert_eq!(var_name(&id("Default")), "default_");
        assert_eq!(var_name(&id("New")), "new_");
        assert_eq!(var_name(&id("SandboxVpc")), "sandboxVpc");
    }

    /// 正本に在る論理IDは `.ref`、無いものは `Fn.ref`。
    #[test]
    fn a_reference_to_a_resource_uses_the_variable() {
        let scope = scope_of(&["SandboxVpc"]);
        let v = CfnValue::reference("SandboxVpc").unwrap();
        assert_eq!(ts_value(&v, &scope), "sandboxVpc.ref");
        // パラメータ（正本に無い）
        let v = CfnValue::reference("MyParam").unwrap();
        assert_eq!(ts_value(&v, &scope), "cdk.Fn.ref('MyParam')");
    }

    /// 擬似パラメータは定数へ。知らないものは推測しない。
    #[test]
    fn pseudo_parameters_become_constants() {
        let scope = scope_of(&[]);
        let v = CfnValue::reference("AWS::Region").unwrap();
        assert_eq!(ts_value(&v, &scope), "cdk.Aws.REGION");
        // 知らないものは `Fn.ref` へ落とす（存在しない定数名を作らない）
        let v = CfnValue::reference("AWS::SomethingNew").unwrap();
        assert_eq!(ts_value(&v, &scope), "cdk.Fn.ref('AWS::SomethingNew')");
    }

    /// 数は字面のまま（往復契約）。
    #[test]
    fn numbers_keep_their_lexeme() {
        let scope = scope_of(&[]);
        for raw in ["1.50", "1e3", "-0", "0.10"] {
            let v = CfnValue::num(raw).unwrap();
            assert_eq!(ts_value(&v, &scope), raw, "字面が変わった: {raw}");
        }
    }

    /// `null` ではなく `undefined`。
    #[test]
    fn null_becomes_undefined() {
        assert_eq!(ts_value(&CfnValue::Null, &scope_of(&[])), "undefined");
    }

    /// 未対応の組み込み関数を落とさない（保持モードの核）。
    #[test]
    fn an_unsupported_intrinsic_is_kept_raw() {
        let scope = scope_of(&[]);
        let mut inner = std::collections::BTreeMap::new();
        inner.insert(
            "Fn::Join".to_string(),
            CfnValue::List(vec![CfnValue::Str("-".into()), CfnValue::Str("a".into())]),
        );
        let v = CfnValue::Expr(Box::new(CfnExpr::Other(CfnValue::Map(inner))));
        let out = ts_value(&v, &scope);
        // 中身がそのまま出る（`as any` を付けて型を通す）
        assert!(out.contains("'Fn::Join'"), "{out}");
        assert!(out.contains("as any"), "型を通していない: {out}");
    }

    /// コロンを含むキーは裸で書けない。
    #[test]
    fn keys_that_are_not_identifiers_are_quoted() {
        assert_eq!(ts_key("VpcId"), "VpcId");
        assert_eq!(ts_key("Fn::Join"), "'Fn::Join'");
        assert_eq!(ts_key("0abc"), "'0abc'");
    }

    /// L1 のクラス名は3段の型からだけ作る。
    #[test]
    fn the_l1_class_comes_from_the_three_part_type() {
        assert_eq!(
            l1_class("AWS::EC2::VPC").as_deref(),
            Some("cdk.aws_ec2.CfnVPC")
        );
        assert_eq!(
            l1_class("AWS::ElasticLoadBalancingV2::Listener").as_deref(),
            Some("cdk.aws_elasticloadbalancingv2.CfnListener")
        );
        // 推測で組み立てない
        assert_eq!(l1_class("Custom::MyThing"), None);
        assert_eq!(l1_class("AWS::EC2"), None);
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;
    use crate::cfn::PropertyBag;
    use crate::model::{IaCDocument, IaCResource, ImportSource};

    /// 論理ID・型・プロパティ。
    type Seed<'a> = (&'a str, &'a str, &'a [(&'a str, CfnValue)]);

    fn doc_of(pairs: &[Seed]) -> IaCDocument {
        let mut d = IaCDocument::new(ImportSource::InGame);
        for (id, ty, props) in pairs {
            let mut r = IaCResource::new(*ty);
            if !props.is_empty() {
                let mut bag = PropertyBag::new();
                for (k, v) in *props {
                    bag.insert((*k).to_string(), v.clone());
                }
                r.properties = Some(bag);
            }
            d.resources
                .insert(LogicalId::parse(id).unwrap(), r)
                .unwrap();
        }
        d
    }

    /// 同じ正本から同じ字面（docs/40 受入2）。
    #[test]
    fn the_output_is_deterministic() {
        let d = doc_of(&[
            (
                "Vpc",
                "AWS::EC2::VPC",
                &[("CidrBlock", CfnValue::Str("10.0.0.0/16".into()))],
            ),
            (
                "Sub",
                "AWS::EC2::Subnet",
                &[("VpcId", CfnValue::reference("Vpc").unwrap())],
            ),
        ]);
        let (a, _) = stack_file(&d, "GeneratedStack");
        let (b, _) = stack_file(&d, "GeneratedStack");
        assert_eq!(a, b, "2回目で字面が変わった");
    }

    /// `Ref` が変数参照になる（docs/40 受入3）。
    #[test]
    fn a_reference_becomes_a_variable() {
        let d = doc_of(&[
            ("Vpc", "AWS::EC2::VPC", &[]),
            (
                "Sub",
                "AWS::EC2::Subnet",
                &[("VpcId", CfnValue::reference("Vpc").unwrap())],
            ),
        ]);
        let (out, _) = stack_file(&d, "S");
        assert!(out.contains("vpcId: vpc.ref"), "{out}");
        // 論理IDは第2引数にそのまま（docs/40 §2.1）
        assert!(out.contains("new cdk.aws_ec2.CfnVPC(this, 'Vpc'"), "{out}");
    }

    /// 正本に無い名前を変数にしない（docs/40 番人3）——`Ref` の相手はパラメータかもしれず、
    /// 見分けを外すと定義していない変数を参照するコードが出る。
    #[test]
    fn a_reference_to_something_outside_the_document_is_not_a_variable() {
        let d = doc_of(&[(
            "Sub",
            "AWS::EC2::Subnet",
            &[("VpcId", CfnValue::reference("VpcParam").unwrap())],
        )]);
        let (out, _) = stack_file(&d, "S");
        assert!(out.contains("vpcId: cdk.Fn.ref('VpcParam')"), "{out}");
        assert!(!out.contains("vpcParam.ref"), "無い変数を参照した: {out}");
    }

    /// 台帳の `cdk_prop`（L2 の名前）を使っていない（docs/40 番人5）。Rust 側は文字列を
    /// 並べるだけなので、L1 で通らないことはこの試験でしか気付けない。
    #[test]
    fn the_ledger_cdk_prop_is_not_used() {
        // 前提のほうを先に確かめる——台帳が変わってこの行の
        // `cdk_prop` が `imageId` になったら、この番人は何も守らなくなる
        let def = crate::ledger::find("AWS::EC2::Instance", "ImageId")
            .expect("AWS::EC2::Instance / ImageId が台帳に無い");
        assert_eq!(
            def.cdk_prop, "machineImage",
            "台帳が変わった。⚠️ **意味の変換が入っている別の行へ番人を移すこと**"
        );

        let d = doc_of(&[(
            "Box",
            "AWS::EC2::Instance",
            &[("ImageId", CfnValue::Str("ami-0123".into()))],
        )]);
        let (out, _) = stack_file(&d, "S");
        assert!(out.contains("imageId: 'ami-0123'"), "{out}");
        assert!(
            !out.contains("machineImage"),
            "⚠️ **L2 の名前で出した**（L1 では通らない）: {out}"
        );
    }

    /// 台帳に無いプロパティも出る（docs/40 受入5）——L1 は生の構造。
    #[test]
    fn a_property_the_ledger_does_not_know_is_still_written() {
        let name = "SomethingTheLedgerNeverHeardOf";
        assert!(
            crate::ledger::find("AWS::EC2::VPC", name).is_none(),
            "前提が崩れた（台帳に在る）"
        );
        let d = doc_of(&[("Vpc", "AWS::EC2::VPC", &[(name, CfnValue::Bool(true))])]);
        let (out, _) = stack_file(&d, "S");
        assert!(
            out.contains("somethingTheLedgerNeverHeardOf: true"),
            "{out}"
        );
    }

    /// 未対応の組み込み関数を含む正本でも落とさずに出る（docs/40 受入4）。
    #[test]
    fn an_unsupported_intrinsic_survives_the_file() {
        let mut inner = std::collections::BTreeMap::new();
        inner.insert(
            "Fn::Join".to_string(),
            CfnValue::List(vec![CfnValue::Str("-".into()), CfnValue::Str("a".into())]),
        );
        let d = doc_of(&[(
            "Vpc",
            "AWS::EC2::VPC",
            &[(
                "CidrBlock",
                CfnValue::Expr(Box::new(CfnExpr::Other(CfnValue::Map(inner)))),
            )],
        )]);
        let (out, _) = stack_file(&d, "S");
        assert!(out.contains("'Fn::Join'"), "中身を捨てた: {out}");
        assert!(out.contains("as any"), "型を通していない: {out}");
    }

    /// `readOnly` は CFn 書き出しと同じ判断で落とす——
    /// L1 の props に無いので、出すと通らないコードになる。
    #[test]
    fn read_only_properties_are_left_out_and_reported() {
        // 前提のほうを先に確かめる（台帳が変われば番人が空になる）
        assert!(
            crate::ledger::is_read_only("AWS::EC2::VPC", "VpcId"),
            "台帳が変わった。⚠️ **別の readOnly 行へ番人を移すこと**"
        );
        let d = doc_of(&[(
            "Vpc",
            "AWS::EC2::VPC",
            &[
                ("VpcId", CfnValue::Str("vpc-real".into())),
                ("CidrBlock", CfnValue::Str("10.0.0.0/16".into())),
            ],
        )]);
        let (out, report) = stack_file(&d, "S");
        assert!(!out.contains("vpcId:"), "⚠️ **readOnly を出した**: {out}");
        assert!(out.contains("cidrBlock: '10.0.0.0/16'"), "{out}");
        assert_eq!(
            report.read_only_omitted,
            vec![(LogicalId::parse("Vpc").unwrap(), "VpcId".to_string())],
            "⚠️ **黙って落とした**"
        );
    }

    /// 出さなかった節を報せる（docs/40 受入7・docs/17「損失は必ず報告」）。
    #[test]
    fn sections_that_are_not_written_are_reported() {
        let mut d = doc_of(&[("Vpc", "AWS::EC2::VPC", &[])]);
        d.other_sections
            .insert("Parameters".into(), CfnValue::Map(Default::default()));
        d.other_sections
            .insert("Outputs".into(), CfnValue::Map(Default::default()));
        let (_, report) = stack_file(&d, "S");
        assert_eq!(
            report.skipped_sections,
            vec!["Outputs".to_string(), "Parameters".to_string()],
            "⚠️ **黙って落とした**"
        );
    }

    /// L1 が作れない型も落とさない（総称の `CfnResource` で出す）。
    #[test]
    fn an_unknown_type_falls_back_to_the_generic_resource() {
        let d = doc_of(&[(
            "Thing",
            "Custom::MyThing",
            &[("Foo", CfnValue::Str("bar".into()))],
        )]);
        let (out, report) = stack_file(&d, "S");
        assert!(out.contains("cdk.CfnResource"), "{out}");
        assert!(out.contains("type: 'Custom::MyThing'"), "{out}");
        // 総称のときはプロパティ名を変換しない（生の CFn 構造をそのまま渡す）
        assert!(out.contains("properties: { Foo: 'bar' }"), "{out}");
        assert_eq!(
            report.generic_resources,
            vec![LogicalId::parse("Thing").unwrap()]
        );
    }

    /// 数の字面が保たれる（docs/40 受入6）。
    #[test]
    fn numbers_keep_their_lexeme_in_the_file() {
        let d = doc_of(&[(
            "Fn",
            "AWS::Lambda::Function",
            &[("MemorySize", CfnValue::num("128.0").unwrap())],
        )]);
        let (out, _) = stack_file(&d, "S");
        assert!(out.contains("memorySize: 128.0"), "字面が変わった: {out}");
    }

    /// `DependsOn` を落とさない。出せないものは報せる。
    #[test]
    fn depends_on_is_kept_or_reported() {
        let mut d = doc_of(&[("A", "AWS::SQS::Queue", &[]), ("B", "AWS::SQS::Queue", &[])]);
        d.resources
            .get_mut(&LogicalId::parse("B").unwrap())
            .unwrap()
            .depends_on = crate::model::DependsOn::One("A".into());
        let (out, report) = stack_file(&d, "S");
        assert!(out.contains("b.addDependency(a);"), "{out}");
        assert_eq!(report.depends_on, 1);
        assert!(report.unwritable_depends_on.is_empty());

        // 正本に無いものを指していたら報せる（通らないコードを出さない）
        let mut d2 = doc_of(&[("B", "AWS::SQS::Queue", &[])]);
        d2.resources
            .get_mut(&LogicalId::parse("B").unwrap())
            .unwrap()
            .depends_on = crate::model::DependsOn::One("NoSuch".into());
        let (out2, report2) = stack_file(&d2, "S");
        assert!(
            !out2.contains("addDependency"),
            "宙に浮いた依存を出した: {out2}"
        );
        assert_eq!(report2.unwritable_depends_on.len(), 1);
    }
}
