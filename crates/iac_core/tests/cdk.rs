// =============================================================================
// 保存先の名前 → Stack のクラス名（docs/40 §4.2・段3）
// =============================================================================

/// 人が打った名前がそのままクラス名になるわけではない（docs/40 §4.2）——`my stack-2.ts` の
/// ような名前を素通しすると、通らないコードが出る。
#[test]
fn the_file_name_becomes_a_typescript_class_name() {
    use iac_core::cdk::class_name_for;
    assert_eq!(class_name_for("my stack-2"), "MyStack2");
    assert_eq!(class_name_for("two-vpcs-demo"), "TwoVpcsDemo");
    // 区切りは「英数字でないもの」全部（並べて数えると、次に来る文字で漏れる）
    assert_eq!(class_name_for("a_b.c d"), "ABCD");
    // 既に大文字混じりでも壊さない
    assert_eq!(class_name_for("SandboxStack"), "SandboxStack");
    // 数字で始まる識別子は書けないので、既定を前に付ける
    assert_eq!(class_name_for("123"), "Stack123");
    assert_eq!(class_name_for("2vpcs"), "Stack2vpcs");
    // 空のクラス名を出さない
    assert_eq!(class_name_for(""), "Stack");
    assert_eq!(class_name_for("---"), "Stack");
    // 英数字以外だけの名前も、落とさず既定へ倒す
    assert_eq!(class_name_for("スタック"), "Stack");
}

/// 作った名前が、実際にその名前で出る（字面まで見る）——純関数を通すだけでは足りず、
/// `stack_file` の第2引数へ渡っているかが本題。
#[test]
fn the_generated_class_name_reaches_the_written_code() {
    use iac_core::cdk::{class_name_for, stack_file};
    let doc = iac_core::IaCDocument::new(iac_core::ImportSource::InGame);
    let name = class_name_for("my stack-2");
    let (out, _) = stack_file(&doc, &name);
    assert!(
        out.contains("class MyStack2"),
        "作ったクラス名で出ていない:\n{out}"
    );
}

// =============================================================================
// 宣言の前に参照しない（docs/40 §4.4）
// =============================================================================

/// `const` は宣言前に使えない（TypeScript の temporal dead zone）。
///
/// `LogicalId` の昇順で出すと、参照される `sandboxVpc` が最後に来て、前の全部が宣言前参照になる
/// （種まきが壊れたコードで出ていた）。`tsc` はこの環境に無いが、この性質は字面だけで見られる。
#[test]
fn no_variable_is_used_before_it_is_declared() {
    use iac_core::cdk::stack_file;
    // 壊れていた形をそのまま組む（`SandboxVpc` が昇順で最後）
    let doc = network_like();
    let (out, report) = stack_file(&doc, "SandboxStack");
    assert!(report.cyclic_resources.is_empty(), "前提: 輪は無い");
    // 参照が1本も無ければ、この検査は何も見ていない
    assert!(out.contains(".ref"), "前提: 参照を含む正本で見ていない");
    assert_declared_before_use(&out);
}

/// 輪になっていたら、壊れたコードを黙って出さずに報せる（docs/40 §4.4）。
/// CFn は循環参照を受け付けないので、ここへ来るのは取り込んだ側が壊れている場合。
#[test]
fn a_cycle_is_reported_instead_of_being_written_silently() {
    use iac_core::cdk::stack_file;
    let mut props = iac_core::IaCProperties::new();
    for (id, other) in [("A", "B"), ("B", "A")] {
        let mut r = iac_core::IaCResource::new("AWS::EC2::VPC");
        let mut bag = iac_core::cfn::PropertyBag::new();
        bag.insert(
            "VpcId".to_string(),
            iac_core::cfn::CfnValue::reference(other).unwrap(),
        );
        r.properties = Some(bag);
        props.insert(lid(id), r).unwrap();
    }
    let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::InGame);
    doc.resources = props;
    let (_, report) = stack_file(&doc, "CycleStack");
    assert!(
        !report.cyclic_resources.is_empty(),
        "輪になっているのに黙って出した"
    );
}

/// 2回出して1バイトも変わらない（docs/40 受入2）——並べ替えを足しても崩さない。
#[test]
fn the_dependency_order_is_stable_across_runs() {
    use iac_core::cdk::stack_file;
    let doc = network_like();
    let (a, _) = stack_file(&doc, "SandboxStack");
    let (b, _) = stack_file(&doc, "SandboxStack");
    assert_eq!(a, b, "2回目の書き出しで字面が変わった");
}

fn lid(s: &str) -> iac_core::cfn::LogicalId {
    iac_core::cfn::LogicalId::parse(s).unwrap()
}

/// 種まきと同じ形——参照される側（VPC）の論理IDが昇順で最後に来る。
fn network_like() -> iac_core::IaCDocument {
    let refer = |to: &str| iac_core::cfn::CfnValue::reference(to).unwrap();
    let mut props = iac_core::IaCProperties::new();
    let mut add = |id: &str, ty: &str, fields: Vec<(&str, iac_core::cfn::CfnValue)>| {
        let mut r = iac_core::IaCResource::new(ty);
        if !fields.is_empty() {
            let mut bag = iac_core::cfn::PropertyBag::new();
            for (k, v) in fields {
                bag.insert(k.to_string(), v);
            }
            r.properties = Some(bag);
        }
        props.insert(lid(id), r).unwrap();
    };
    add(
        "SandboxAssociation",
        "AWS::EC2::SubnetRouteTableAssociation",
        vec![
            ("RouteTableId", refer("SandboxRouteTable")),
            ("SubnetId", refer("SandboxSubnet")),
        ],
    );
    add(
        "SandboxRouteTable",
        "AWS::EC2::RouteTable",
        vec![("VpcId", refer("SandboxVpc"))],
    );
    add(
        "SandboxSubnet",
        "AWS::EC2::Subnet",
        vec![("VpcId", refer("SandboxVpc"))],
    );
    add("SandboxVpc", "AWS::EC2::VPC", vec![]);
    let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::InGame);
    doc.resources = props;
    doc
}

/// `const x = ...` の宣言より前に `x.` が出てこないこと（字面の検査）。
fn assert_declared_before_use(code: &str) {
    let mut declared: Vec<String> = Vec::new();
    for (n, line) in code.lines().enumerate() {
        let trimmed = line.trim();
        // 使うほうを先に見る——同じ行で宣言と参照が起きることはない
        // （`const a = new X(this, 'A', { b: b.ref })` は b が別の変数）
        for name in &declared_names(code) {
            if declared.contains(name) {
                continue;
            }
            if trimmed.contains(&format!("{name}.ref")) || trimmed.contains(&format!("{name}.attr"))
            {
                panic!(
                    "{} 行目で `{name}` を宣言の前に使っている（TypeScript では通らない）:\n  {trimmed}",
                    n + 1
                );
            }
        }
        if let Some(rest) = trimmed.strip_prefix("const ")
            && let Some(name) = rest.split_whitespace().next()
        {
            declared.push(name.to_string());
        }
    }
}

/// コードに出てくる `const` の変数名。
fn declared_names(code: &str) -> Vec<String> {
    code.lines()
        .filter_map(|l| l.trim().strip_prefix("const "))
        .filter_map(|rest| rest.split_whitespace().next())
        .map(str::to_string)
        .collect()
}
