//! 種まきの正本が CDK として出る（docs/40 受入1）。
//!
//! `iac_core::cdk` の単体試験は手で組んだ小さな正本しか見ない。ここは実際に人が触る正本
//! （種まきの9リソース・docs/35・docs/53）で出るかを見る。`tsc` は通していない（docs/40 §8・受入8は未確認）。

use game_app::iac::author::sandbox_network;
use iac_core::cdk::stack_file;

/// 9リソースが1つも欠けずに出る（Security Group を足して 8 → 9・docs/53 §3 決定1）。
#[test]
fn the_seeded_network_comes_out_as_cdk() {
    let doc = sandbox_network();
    assert_eq!(doc.resources.len(), 9, "種まきの件数が変わった");

    let (out, report) = stack_file(&doc, "SandboxStack");

    // 論理IDは第2引数にそのまま出る（docs/40 §2.1）
    for (id, _) in doc.resources.iter() {
        assert!(
            out.contains(&format!("(this, '{}'", id.as_str())),
            "{} が出ていない:\n{out}",
            id.as_str()
        );
    }
    // L1 が無くて総称へ落ちたものは無い（種まきは全部 EC2 の標準型）
    assert!(
        report.generic_resources.is_empty(),
        "L1 が引けなかった: {:?}",
        report.generic_resources
    );
    assert!(report.skipped_sections.is_empty(), "{report:?}");
    assert!(report.unwritable_depends_on.is_empty(), "{report:?}");
}

/// 参照が変数になっている（docs/40 受入3）——種まきは論理IDだけで繋がっているので、
/// `Fn.ref` に落ちると CDK 側で依存の順序が出ない。
#[test]
fn the_seeded_network_wires_resources_by_variable() {
    let (out, _) = stack_file(&sandbox_network(), "SandboxStack");
    // Subnet → VPC
    assert!(out.contains("vpcId: sandboxVpc.ref"), "{out}");
    // Attachment → IGW
    assert!(
        out.contains("internetGatewayId: sandboxInternetGateway.ref"),
        "{out}"
    );
    // Route → RouteTable / IGW
    assert!(
        out.contains("routeTableId: sandboxPublicRouteTable.ref"),
        "{out}"
    );
    // 1つも `cdk.Fn.ref(` に落ちていない（正本の中で閉じている）
    assert!(!out.contains("cdk.Fn.ref("), "外を指す参照が出た:\n{out}");
}

/// 同じ正本から2回出して1バイトも変わらない（docs/40 受入2）。
///
/// 単体試験の小さな正本では走査順の穴が出ない——リソース・プロパティが複数あるほうが、
/// ハッシュ順が混じったときに気付ける。
#[test]
fn the_seeded_network_comes_out_the_same_twice() {
    let doc = sandbox_network();
    let (a, _) = stack_file(&doc, "SandboxStack");
    let (b, _) = stack_file(&sandbox_network(), "SandboxStack");
    assert_eq!(a, b, "2回目で字面が変わった");
}
