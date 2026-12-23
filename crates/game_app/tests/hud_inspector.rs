//! 右のインスペクタの中身（docs/71 R3-2 まとまり F3）。
//!
//! 本物の取り込みの道でテンプレートを入れ（[`Hud::import`]）、建物を選んで
//! 本物の `hud::ui` が描いたインスペクタを読む。節の分け方・値の読み方・
//! 絞り込みと畳み方・長い値・診断の行からの上書きと削除・走らせる前の軸を見る。

use super::hud_frame::{Drawn, Hud};
use bevy_egui::egui;
use iac_core::cfn::LogicalId;

/// 1枚で場面を揃えたテンプレート。
///
/// | 論理ID | 何を見るためか |
/// |---|---|
/// | `Web1` | VPC の中に居て SG を持つ（NETWORK と SECURITY の分け方） |
/// | `Lone1` | 1種1件（詳細を畳み、見出しに論理IDを添える）・VPC なし |
/// | `Odd1` | VPC を決められない Subnet に居る（「不明」・必須の欠落・2段の表示） |
/// | `Alb1` | 1つの建物に5種（絞り込みと全件・定義だけの型） |
/// | `Profile1` | 入れ子の値（`ModelSource.CopyFrom`）・長い値 |
/// | `Batch1` | 建物にならない型（診断の行から上書きを開く） |
/// | `DBSubnetGroup1` | どこからも使われない Group（診断の行から消す） |
pub(crate) const TEMPLATE: &str = r#"{"Resources":{
 "Vpc1":{"Type":"AWS::EC2::VPC","Properties":{"CidrBlock":"10.0.0.0/16"}},
 "Subnet1":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Vpc1"},"CidrBlock":"10.0.1.0/24"}},
 "Loose1":{"Type":"AWS::EC2::Subnet","Properties":{"CidrBlock":"10.0.9.0/24"}},
 "Rt1":{"Type":"AWS::EC2::RouteTable","Properties":{"VpcId":{"Ref":"Vpc1"}}},
 "Sg1":{"Type":"AWS::EC2::SecurityGroup","Properties":{"GroupDescription":"web","VpcId":{"Ref":"Vpc1"}}},
 "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro","SubnetId":{"Ref":"Subnet1"},"SecurityGroupIds":[{"Ref":"Sg1"}]}},
 "Lone1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
 "Odd1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro","SubnetId":{"Ref":"Loose1"}}},
 "Batch1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}},
 "DBSubnetGroup1":{"Type":"AWS::RDS::DBSubnetGroup","Properties":{"DBSubnetGroupDescription":"left","SubnetIds":[{"Ref":"Subnet1"}]}},
 "Profile1":{"Type":"AWS::Bedrock::ApplicationInferenceProfile","Properties":{"ModelSource":{"CopyFrom":"arn:aws:bedrock:ap-northeast-1::foundation-model/zai.glm-5"}}},
 "Alb1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer","Properties":{"Subnets":[{"Ref":"Subnet1"}]}},
 "Tg1":{"Type":"AWS::ElasticLoadBalancingV2::TargetGroup","Properties":{"Port":80,"Protocol":"HTTP","VpcId":{"Ref":"Vpc1"}}},
 "Lst1":{"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{"LoadBalancerArn":{"Ref":"Alb1"},"Port":80,"Protocol":"HTTP","DefaultActions":[{"Type":"forward","TargetGroupArn":{"Ref":"Tg1"}}]}}
}}"#;

/// 入れ子の値（`Profile1` の `ModelSource.CopyFrom`）
const ARN: &str = "arn:aws:bedrock:ap-northeast-1::foundation-model/zai.glm-5";

/// インスペクタが描かれる右の帯（画面 1600 幅のとき）
const RIGHT: f32 = 1150.0;

fn imported() -> Hud {
    let mut hud = Hud::sandbox_sized(1600.0, 4000.0);
    hud.import("inspector", TEMPLATE);
    hud
}

fn select(hud: &mut Hud, logical: &str) {
    let node = hud.node_of(logical);
    hud.select(Some(node));
}

/// インスペクタに描かれた字
fn right(hud: &Hud) -> Vec<Drawn> {
    hud.drawn()
        .into_iter()
        .filter(|d| d.rect.min.x > RIGHT && d.rect.min.y > 43.0)
        .collect()
}

fn right_texts(hud: &Hud) -> Vec<String> {
    right(hud).into_iter().map(|d| d.text).collect()
}

/// インスペクタの中で、字がちょうど `label` のもの
fn in_right(hud: &Hud, label: &str) -> Option<Drawn> {
    right(hud).into_iter().find(|d| d.text == label)
}

fn must_be_in_right(hud: &Hud, label: &str) -> Drawn {
    in_right(hud, label)
        .unwrap_or_else(|| panic!("インスペクタに「{label}」が無い: {:?}", right_texts(hud)))
}

/// Properties の見出し（「プロパティ (n)」、畳んだときは論理IDが続く）
fn properties_heading(hud: &Hud) -> Drawn {
    right(hud)
        .into_iter()
        .find(|d| d.text.starts_with("プロパティ ("))
        .unwrap_or_else(|| panic!("Properties の見出しが無い: {:?}", right_texts(hud)))
}

/// 見出し「名前 (n)」の n
fn count_in(heading: &str) -> usize {
    let open = heading.find(" (").expect("件数の括弧") + 2;
    let close = open + heading[open..].find(')').expect("閉じ括弧");
    heading[open..close].parse().expect("件数が数")
}

fn open_properties(hud: &mut Hud) {
    let heading = properties_heading(hud).text;
    hud.toggle(&heading);
}

// =============================================================================
// 節の分け方（`the_simulation_section_is_not_mixed_into_the_properties`・
// `the_network_and_security_sections_stay_separate` の置き換え）
// =============================================================================

/// 書き出されない SIMULATION の節と、書き出される Properties の節は別の節（docs/25）。
///
/// 同じ段に並び、片方を畳んでも他方の中身は出ず、互いの中身を持たない
#[test]
fn the_simulation_sections_stand_beside_the_properties() {
    let mut hud = imported();
    select(&mut hud, "Lone1");
    let properties = properties_heading(&hud);
    for head in ["想定の型", "想定の入口"] {
        let sim = must_be_in_right(&hud, head);
        assert!(
            (sim.rect.min.x - properties.rect.min.x).abs() < 1.0,
            "「{head}」が Properties と同じ段に無い（どちらかの中に入っている）"
        );
    }

    hud.toggle("想定の型");
    assert!(
        in_right(&hud, "想定の型: t3.micro").is_some(),
        "Properties を畳んだままでは SIMULATION の中身が出ない: {:?}",
        right_texts(&hud)
    );
    assert!(
        in_right(&hud, "AWS::EC2::Instance").is_none(),
        "SIMULATION の節が Properties の中身を描いている"
    );

    hud.toggle("想定の型");
    open_properties(&mut hud);
    assert!(
        in_right(&hud, "AWS::EC2::Instance").is_some(),
        "Properties を開いても中身が出ない"
    );
    for sim_line in ["想定の型: t3.micro", "導出（正本から）"] {
        assert!(
            in_right(&hud, sim_line).is_none(),
            "Properties の節が SIMULATION の中身（{sim_line}）を描いている"
        );
    }
}

/// NETWORK は VPC のネットワーク部品だけ、SECURITY はその建物が参照する SG だけ。
///
/// 属する先が無いときは「なし」、テンプレートから決められないときは「不明」と分けて言う
#[test]
fn the_network_and_the_security_sections_show_their_own_parts() {
    let mut hud = imported();
    select(&mut hud, "Web1");
    hud.toggle("ネットワーク");
    hud.toggle("セキュリティ");
    let y = |label: &str| must_be_in_right(&hud, label).rect.min.y;
    let (network, security, sim) = (y("ネットワーク"), y("セキュリティ"), y("想定の型"));
    let route = y("RouteTable: Rt1");
    let group = y("SecurityGroup: Sg1");
    assert!(y("属する VPC: Vpc1") > network, "属する VPC が出ていない");
    assert!(
        network < route && route < security,
        "Route Table が NETWORK の節に無い"
    );
    assert!(
        security < group && group < sim,
        "Security Group が SECURITY の節に無い"
    );
    assert_eq!(
        right_texts(&hud)
            .iter()
            .filter(|t| t.contains("Sg1"))
            .count(),
        1,
        "Security Group が2つの節に出ている"
    );

    // 開いた節は建物を変えても開いたまま（節の id は建物に依らない）
    select(&mut hud, "Lone1");
    assert!(
        in_right(&hud, "属する VPC: なし").is_some(),
        "VPC に居ない建物で「なし」と言っていない: {:?}",
        right_texts(&hud)
    );
    select(&mut hud, "Odd1");
    assert!(
        right_texts(&hud)
            .iter()
            .any(|t| t.starts_with("属する VPC: 不明（") && t.contains("Loose1")),
        "VPC を決められない建物で「不明」と理由を言っていない: {:?}",
        right_texts(&hud)
    );
}

// =============================================================================
// 値の読み方（`the_hud_reads_iac_values_through_the_shared_view`・
// `the_panel_reads_the_current_value_through_the_one_shared_path`・
// `a_shortened_value_still_offers_the_whole_text_on_hover` の置き換え）
// =============================================================================

/// 取り込んだ値は、編集欄にも行にも同じ値で出る——入れ子の経路（`ModelSource.CopyFrom`）でも。
///
/// 設計中は編集欄（全文）、走っている間は行（長ければ省き、ポインタを置くと全文）
#[test]
fn the_imported_value_reaches_the_field_and_the_row_alike() {
    let mut hud = imported();
    select(&mut hud, "Profile1");
    open_properties(&mut hud);
    assert!(
        in_right(&hud, ARN).is_some(),
        "取り込んだ入れ子の値が編集欄に出ていない: {:?}",
        right_texts(&hud)
    );

    hud.click("▶ 実行");
    hud.click("∥ 一時停止");
    select(&mut hud, "Profile1");
    if in_right(&hud, "呼び出すモデル").is_none() {
        open_properties(&mut hud);
    }
    let short = right(&hud)
        .into_iter()
        .find(|d| d.text.starts_with("arn:aws:bedroc") && d.text.contains('…'))
        .unwrap_or_else(|| {
            panic!(
                "走っている間の行に、省いた値が出ていない: {:?}",
                right_texts(&hud)
            )
        });
    assert!(
        short.text.ends_with("foundation-model/zai.glm-5"),
        "省き方が末尾を残していない（どのモデルか読めない）: {}",
        short.text
    );
    // 行の中で折り返しているので、真ん中は名前の側に掛かる。最後の行の末尾に置く
    hud.hover_at(egui::pos2(short.rect.max.x - 8.0, short.rect.max.y - 6.0));
    assert!(
        hud.texts().iter().any(|t| t == ARN),
        "省いた値にポインタを置いても全文が出ない"
    );
}

// =============================================================================
// 絞り込みと畳み方（`the_hud_narrows_the_iac_details_and_offers_the_full_list`・
// `the_hud_flattens_a_single_resource_and_still_names_it` の置き換え）
// =============================================================================

/// 既定は関係のある項目だけに絞り、全件へ切り替えられる。
///
/// 見出しの件数は描いた行の数と一致し、全件では建物に無い型も「定義だけ」と断って出す。
/// 必須の欠落は警告する
#[test]
fn the_properties_are_narrowed_and_can_show_every_definition() {
    let mut hud = imported();
    select(&mut hud, "Alb1");
    open_properties(&mut hud);
    let narrowed = count_in(&properties_heading(&hud).text);
    let groups: usize = right(&hud)
        .iter()
        .filter(|d| {
            [
                "Subnet (",
                "VPC (",
                "Listener (",
                "LoadBalancer (",
                "TargetGroup (",
            ]
            .iter()
            .any(|g| d.text.starts_with(g))
        })
        .map(|d| count_in(&d.text))
        .sum();
    assert_eq!(
        narrowed, groups,
        "見出しの件数と、まとまりごとの件数の合計が違う"
    );

    let all = right(&hud)
        .into_iter()
        .find(|d| d.text.starts_with("すべての定義を表示 ("))
        .unwrap_or_else(|| panic!("全件への切替が無い: {:?}", right_texts(&hud)));
    hud.click_at(all.rect.center());
    let everything = count_in(&properties_heading(&hud).text);
    assert!(
        everything > narrowed,
        "全件にしても増えない（{narrowed} → {everything}）"
    );
    let rule = right(&hud)
        .into_iter()
        .find(|d| d.text.starts_with("ListenerRule ("))
        .unwrap_or_else(|| panic!("建物に無い型が全件に出ていない: {:?}", right_texts(&hud)));
    hud.toggle(&rule.text);
    assert!(
        right_texts(&hud)
            .iter()
            .any(|t| t.starts_with("この型のリソースはこのノードにありません")),
        "建物に無い型の定義を、断らずに並べている"
    );

    select(&mut hud, "Odd1");
    assert!(
        in_right(
            &hud,
            game_app::play::ui::inspector::MISSING_REQUIRED_HEADING
        )
        .is_some(),
        "必須の欠落を警告していない: {:?}",
        right_texts(&hud)
    );
    assert!(in_right(&hud, "Loose1.VpcId が未設定です").is_some());
}

/// 1種1件のときだけ詳細を1段に畳み、見出しに論理IDを添える——2段のときは添えない
#[test]
fn a_single_resource_is_flattened_and_named_in_the_heading() {
    let mut hud = imported();
    select(&mut hud, "Lone1");
    assert_eq!(
        properties_heading(&hud).text,
        "プロパティ (5)  Lone1",
        "1種1件の見出しに論理IDが無い"
    );
    open_properties(&mut hud);
    assert!(in_right(&hud, "AWS::EC2::Instance").is_some());
    assert!(
        !right_texts(&hud)
            .iter()
            .any(|t| t.starts_with("Instance (")),
        "1種1件なのに2段のまま"
    );

    select(&mut hud, "Odd1");
    let heading = properties_heading(&hud).text;
    assert!(
        !heading.contains("Odd1"),
        "2種あるのに見出しに論理IDを添えた（どのリソースか分からない）: {heading}"
    );
    let instance = right(&hud)
        .into_iter()
        .find(|d| d.text.starts_with("Instance ("))
        .unwrap_or_else(|| panic!("2種あるのに1段に畳んだ: {:?}", right_texts(&hud)));
    assert!(right_texts(&hud).iter().any(|t| t.starts_with("Subnet (")));
    hud.toggle(&instance.text);
    assert!(
        in_right(&hud, "Odd1").is_some(),
        "2段のときに論理IDの見出しが無い"
    );
}

// =============================================================================
// 診断の行から（`the_diagnostic_row_opens_the_simulation_override` の置き換え）
// =============================================================================

/// 建物の無いリソースにも、診断の行から SIMULATION の上書きで手が届く（docs/25 §3）。
///
/// 窓の中身はインスペクタの「想定の型」と同じ器で描く
#[test]
fn the_diagnostic_row_opens_the_override_for_a_resource_without_a_building() {
    let mut hud = imported();
    hud.click("Batch1 の SIMULATION 上書き…");
    hud.must_show("SIMULATION 上書き");
    hud.must_show("リソース: Batch1");
    let shared = [
        "導出（正本から）",
        "導出に戻す",
        "※ 想定のみ（CFn には出ません）",
    ];
    for line in shared {
        hud.must_show(line);
    }
    hud.click_exact("m5.large");
    let batch = LogicalId::parse("Batch1").expect("論理ID");
    assert_eq!(
        hud.world()
            .resource::<game_app::sim_overrides::SimOverrides>()
            .variant_of(&batch),
        Some("m5.large"),
        "窓で選んだ型が上書きに入っていない"
    );
    hud.click_exact("閉じる");

    select(&mut hud, "Lone1");
    hud.toggle("想定の型");
    for line in shared {
        assert!(
            in_right(&hud, line).is_some(),
            "インスペクタの「想定の型」と窓で器が違う（{line} が無い）: {:?}",
            right_texts(&hud)
        );
    }
}

/// どこからも使われない Group は、診断の行から確認を経て消せる（docs/64 段A）
#[test]
fn the_diagnostic_row_removes_an_orphan_group_after_asking() {
    let mut hud = imported();
    // 診断の枠は背の上限があるので、枠の中を送って行を出す
    let row = hud
        .find("Loose1 がどの VPC")
        .expect("前提: 診断の枠が出ている")
        .rect
        .center();
    hud.scroll(row, -400.0);
    hud.click("DBSubnetGroup1 を消す…");
    assert!(
        hud.world()
            .resource::<game_app::dialogs::FrontDialog>()
            .is_open(game_app::dialogs::FrontWindow::ConfirmRemoveResource),
        "消す前に訊いていない"
    );
    hud.must_show("DBSubnetGroup1 を削除しますか？");
    let group = LogicalId::parse("DBSubnetGroup1").expect("論理ID");
    let held = |hud: &Hud| {
        hud.world()
            .resource::<game_app::play::design::document::IaCState>()
            .resources()
            .get(&group)
            .is_some()
    };
    assert!(held(&hud), "訊いている間に消した");
    hud.click_exact("削除");
    assert!(!held(&hud), "「削除」を押しても正本に残っている");
}

// =============================================================================
// 走らせる前の軸（`the_bottleneck_axis_shows_before_the_sim_runs` の置き換え）
// =============================================================================

/// 走らせる前でも、詰まる軸を見込みとして出す——利用率はまだ無いので出さない
#[test]
fn the_tightest_axis_is_shown_as_an_estimate_before_running() {
    let mut hud = imported();
    let lone = hud.node_of("Lone1");
    hud.world_mut()
        .resource_mut::<game_app::play::design::city::CityGraph>()
        .graph
        .set_workload(
            lone,
            sim_core::mission::Workload {
                cpu: 4.0,
                mem: 1.0,
                disk_io: 1.0,
                net: 1.0,
            },
        );
    hud.select(Some(lone));
    must_be_in_right(&hud, "負荷: -（走らせていません）");
    must_be_in_right(&hud, "詰まる軸: CPU（見込み）");
    let loads: Vec<String> = right_texts(&hud)
        .into_iter()
        .filter(|t| t.starts_with("負荷:") || t.contains('%'))
        .collect();
    assert_eq!(
        loads,
        vec!["負荷: -（走らせていません）".to_string()],
        "走らせる前に利用率を出している"
    );
}
