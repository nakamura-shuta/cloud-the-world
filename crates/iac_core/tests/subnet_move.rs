// =============================================================================
// 複数の Subnet を選んで置く（docs/52 §3.2）
// =============================================================================

/// RDS は「置けない」ではなく「別の形で置く」。
#[test]
fn rds_is_placed_through_a_subnet_group() {
    use iac_core::subnet_move::{ManySubnets, many_subnets};
    // 単一の `SubnetId` では移せないのは変わらない
    assert!(iac_core::subnet_move::can_move("AWS::RDS::DBInstance").is_err());
    // 書き先は在る
    assert_eq!(
        many_subnets("AWS::RDS::DBInstance"),
        Some(ManySubnets::ViaGroup {
            group_type: "AWS::RDS::DBSubnetGroup",
            subnets_property: "SubnetIds",
            name_property: "DBSubnetGroupName",
        })
    );
}

/// 書き先が分かっていない型は `None`——黙って「置ける」ことにしない。
#[test]
fn a_shape_we_cannot_write_yet_is_not_placeable() {
    use iac_core::subnet_move::many_subnets;
    // ALB は `Subnets` 配列で、取り込みでしか通らない
    assert_eq!(
        many_subnets("AWS::ElasticLoadBalancingV2::LoadBalancer"),
        None
    );
    // 単一の `SubnetId` を持つ型は、そもそもこちらの道ではない
    assert_eq!(many_subnets("AWS::EC2::Instance"), None);
}

/// Lambda は入れ子へ直接書き、別リソースを作らない（docs/53）。
///
/// RDS と同じ「複数の Subnet を選ぶ」道に乗るが、書き先の形が違う——`ViaGroup` に寄せると、
/// 共有できない `VpcConfig` を共有物として扱ってしまう。
#[test]
fn a_function_is_placed_through_its_own_nested_config() {
    use iac_core::subnet_move::{ManySubnets, many_subnets};
    assert!(iac_core::subnet_move::can_move("AWS::Lambda::Function").is_err());
    assert_eq!(
        many_subnets("AWS::Lambda::Function"),
        Some(ManySubnets::Nested {
            container_path: &["VpcConfig"],
            subnets_property: "SubnetIds",
            // Security Group も書き先に含めるのは、書き出しを自己完結させるアプリの方針
            // （docs/53 §3.1）。AWS の制約ではない
            security_groups_property: "SecurityGroupIds",
            // こちらは本物のプロバイダ制限（API 定義・docs/53 §3.4）
            max_subnets: 16,
            max_security_groups: 5,
        })
    );
}

/// Fargate も入れ子だが、深さが違う（docs/62）——`NetworkConfiguration.AwsvpcConfiguration`
/// の2段。
///
/// CFn のキーは `AwsvpcConfiguration`（`v` が小文字）で、スキーマの定義名
/// `AwsVpcConfiguration` とは綴りが違う（`.schemas/AWS--ECS--Service.json`）。写し間違えると
/// 実物で通らない。プロパティ名も Lambda（`SubnetIds` / `SecurityGroupIds`）と違い、
/// `Subnets` / `SecurityGroups`。
#[test]
fn a_task_is_placed_through_a_two_level_nested_config() {
    use iac_core::subnet_move::{ManySubnets, many_subnets};
    // 単一の `SubnetId` では移せない——Lambda・RDS と同じ入口に乗る
    assert!(iac_core::subnet_move::can_move("AWS::ECS::Service").is_err());
    assert_eq!(
        many_subnets("AWS::ECS::Service"),
        Some(ManySubnets::Nested {
            container_path: &["NetworkConfiguration", "AwsvpcConfiguration"],
            subnets_property: "Subnets",
            security_groups_property: "SecurityGroups",
            // スキーマの説明文から:
            // `There's a limit of 16 subnets` / `a limit of 5 security groups`
            max_subnets: 16,
            max_security_groups: 5,
        }),
        "⚠️ **Fargate が Subnet へ置けない**（docs/62 の「置けない」の正体）"
    );
}

/// 上限は AWS の API 定義そのまま（docs/53 §3.4）。
///
/// 「普通は増えない」は制約の代わりにならない——候補が 17 Subnet / 6 SG あれば全選択でき、
/// 超過したテンプレートを書けてしまう。
///
/// `ViaGroup` に固定上限は無い——RDS の超過は `DBSubnetQuotaExceededFault`（アカウントの
/// クォータ）で、正本からは分からない。
#[test]
fn the_provider_limits_come_from_the_api_definition() {
    use iac_core::subnet_move::{NestedProblem, many_subnets};
    let lambda = many_subnets("AWS::Lambda::Function").expect("Lambda");
    assert_eq!(lambda.max_subnets(), Some(16));
    assert_eq!(lambda.max_security_groups(), Some(5));

    // 境界ちょうどは通る（16 と 5 は「まで」）
    assert_eq!(lambda.check_nested(16, 5), Ok(()));
    // 1つでも超えたら通さず、理由も名指しする
    assert_eq!(
        lambda.check_nested(17, 5),
        Err(NestedProblem::TooManySubnets {
            picked: 17,
            max: 16
        })
    );
    assert_eq!(
        lambda.check_nested(16, 6),
        Err(NestedProblem::TooManySecurityGroups { picked: 6, max: 5 })
    );

    // RDS は入れ子で書く形ではないので、数の話に入る前に断る
    let rds = many_subnets("AWS::RDS::DBInstance").expect("RDS");
    assert_eq!(rds.max_subnets(), None);
    assert_eq!(rds.max_security_groups(), None, "Group は SG を持たない");
    assert_eq!(rds.check_nested(2, 0), Err(NestedProblem::NotNested));
}

/// 空は「方針」・超過は「AWS の制約」——どちらも同じ入口で断る（docs/53 §3.5）。
///
/// 理由を分けて持つのは、画面に出す字が違うから——「1つ以上選んでください」と
/// 「多すぎます」では、次にすることが逆向きになる。
#[test]
fn an_empty_pick_and_an_over_limit_pick_are_told_apart() {
    use iac_core::subnet_move::{NestedProblem, many_subnets};
    let lambda = many_subnets("AWS::Lambda::Function").expect("Lambda");

    // 空を先に見る——「0個なのに上限超過」とは言わない
    assert_eq!(lambda.check_nested(0, 5), Err(NestedProblem::NoSubnet));
    assert_eq!(
        lambda.check_nested(16, 0),
        Err(NestedProblem::NoSecurityGroup)
    );
    // 両方空なら Subnet 側を言う（一覧の並び順と同じ）
    assert_eq!(lambda.check_nested(0, 0), Err(NestedProblem::NoSubnet));

    // どの理由も、画面に出せる字を持つ
    for problem in [
        NestedProblem::NotNested,
        NestedProblem::NoSubnet,
        NestedProblem::NoSecurityGroup,
        NestedProblem::TooManySubnets {
            picked: 17,
            max: 16,
        },
        NestedProblem::TooManySecurityGroups { picked: 6, max: 5 },
    ] {
        assert!(
            !problem.to_string().is_empty(),
            "{problem:?} に画面へ出す字が無い"
        );
    }
    // 数は字に出る——いくつまでか分からないまま外す作業にさせない
    let note = NestedProblem::TooManySecurityGroups { picked: 6, max: 5 }.to_string();
    assert!(note.contains('5') && note.contains('6'), "{note}");
}

/// 2つの形は混ざらない——片方の腕で他方を書こうとしたら型で止まる。
///
/// `ViaGroup` は別リソースを作り、`Nested` は作らない。この差を `bool` や文字列で持つと、
/// 呼び側が取り違えても通ってしまう。
#[test]
fn the_two_shapes_are_told_apart_by_the_type() {
    use iac_core::subnet_move::{ManySubnets, many_subnets};
    let rds = many_subnets("AWS::RDS::DBInstance").expect("RDS");
    let lambda = many_subnets("AWS::Lambda::Function").expect("Lambda");
    assert!(matches!(rds, ManySubnets::ViaGroup { .. }), "{rds:?}");
    assert!(matches!(lambda, ManySubnets::Nested { .. }), "{lambda:?}");
    assert_ne!(rds, lambda);
}
