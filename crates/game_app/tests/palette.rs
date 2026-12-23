//! サービスパレットの中身（docs/05・docs/20 §2）。
//!
//! バリアントの行は持たない（docs/20 §2）——バリアントは正本のプロパティからの導出値で、
//! 右パネルで設定する（全サービス×全バリアントを並べると左パネルが縦に伸び、下が画面外へ消える）。
//!
//! 固定するのは「何を・どの順で出すか」と「押したときにどのバリアントが渡るか」——描画は見ない。

use game_app::board::wiring::role_flow_rank;
use game_app::play::ui::palette::{self, PaletteState, matches_filter, total_rows};
use sim_core::catalog::Catalog;
use sim_core::{Role, ServiceRef};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

/// サンドボックス相当（全サービスが置ける）。
fn all_placeable(_: &str) -> bool {
    true
}

fn build(catalog: &Catalog, armed: Option<&ServiceRef>, filter: &str) -> Vec<palette::RoleGroup> {
    palette::build(catalog, armed, filter, &all_placeable)
}

fn rows(groups: &[palette::RoleGroup]) -> Vec<&palette::ServiceRow> {
    groups.iter().flat_map(|g| g.services.iter()).collect()
}

fn row<'a>(groups: &'a [palette::RoleGroup], service: &str) -> &'a palette::ServiceRow {
    rows(groups)
        .into_iter()
        .find(|s| s.id == service)
        .unwrap_or_else(|| panic!("{service} の行が無い"))
}

// =============================================================================
// 並びと粒度
// =============================================================================

#[test]
fn the_groups_run_from_the_entrance_to_the_end() {
    // 盤面の配置と同じ順（`role_flow_rank` を共有）——別に持つと、取り込んだ盤面と並びが食い違う
    let c = catalog();
    let groups = build(&c, None, "");
    let ranks: Vec<u8> = groups.iter().map(|g| role_flow_rank(g.role)).collect();
    let mut sorted = ranks.clone();
    sorted.sort_unstable();
    assert_eq!(ranks, sorted, "入口→終端の順でない");
    assert_eq!(groups.first().map(|g| g.role), Some(Role::Cache));
    // 末尾の `Observability`（docs/68 段3）は「終端の先」ではなく、「入口から終端への列に
    // 乗らない」の意味（`board/wiring.rs` の `role_flow_rank` を参照）。
    assert_eq!(groups.last().map(|g| g.role), Some(Role::Observability));
}

/// 型ごとの行は作らない（docs/54 §11）——型は配置後にインスペクタで変えるので、
/// パレットは1サービス1行のまま。
#[test]
fn every_service_appears_exactly_once() {
    let c = catalog();
    let groups = build(&c, None, "");
    let mut shown: Vec<&str> = rows(&groups).iter().map(|s| s.id.as_str()).collect();
    shown.sort_unstable();
    let mut expected: Vec<&str> = c.services.iter().map(|s| s.id.as_str()).collect();
    expected.sort_unstable();
    assert_eq!(shown, expected, "落ちたか二重に出たサービスがある");
}

/// カテゴリは既存の `Role` 7つのまま（docs/20 §2.3）。
///
/// 「DB / server / network」への読み替えはしない——`Serverless` / `Cache` /
/// `Queue` / `Storage` はそこに自然に収まらず、根拠のない分類になる。
#[test]
fn the_categories_are_the_seven_roles_and_nothing_else() {
    let c = catalog();
    let groups = build(&c, None, "");
    let roles: Vec<Role> = groups.iter().map(|g| g.role).collect();
    for role in &roles {
        assert!(
            c.services.iter().any(|s| s.role == *role),
            "カタログに無いRoleの見出しを作っている: {role:?}"
        );
    }
    // 見出しの文言もRoleそのもの（実世界の言葉へ読み替えない）
    for g in &groups {
        assert_eq!(g.label, palette::role_label(g.role));
    }
}

// =============================================================================
// 受入1: サービス1行（バリアントの行が無い）
// =============================================================================

/// 1サービス1行（docs/20 §2.4 受入1）。
///
/// バリアントの行は型ごと無いので「開いたら増える」が起こらない。数で固定しておく——
/// `ServiceRow` にバリアント列を戻したら、ここが落ちる。API Gateway の例外も閉じた（docs/54 §11）。
#[test]
fn the_palette_is_one_row_per_service_with_no_variant_rows() {
    let c = catalog();
    let groups = build(&c, None, "");
    let headings = groups.iter().filter(|g| g.shows_label()).count();
    assert_eq!(
        total_rows(&groups),
        c.services.len() + headings,
        "サービスと見出し以外の行がある"
    );
    // 16サービス ＋ 見出し5（COMPUTE・CACHE・DATABASE・LOAD BALANCER・EVENT ROUTER）。
    // 見出しが増えるのは同じ Role に2つ目のサービスが立ったときだけ——新しい Role に
    // 1つだけ立つサービス（EventBridge・Bedrock・CloudWatch）は +1 行で、見出しは増えない
    assert_eq!(total_rows(&groups), 21);
}

/// バリアントを足してもパレットは伸びない（docs/20 §2 の動機そのもの）。
///
/// 平らに並べると、バリアントを足すたびに伸びる（arm64 で Lambda が4行になったのが発端）。
#[test]
fn adding_a_variant_does_not_add_a_row() {
    let c = catalog();
    let flat: usize = c.services.iter().map(|s| s.variants.len()).sum();
    // サービスを足すと増える（バリアントの切り方は各 docs: SNS は docs/57 §4.3、
    // Bedrock は docs/60 §3.2、容量の型が無いものは1つ——docs/56 §8・docs/68 段3）
    assert_eq!(flat, 32, "前提: 全サービス×全バリアントの数");
    assert!(
        total_rows(&build(&c, None, "")) < flat,
        "バリアントのぶん伸びている"
    );
    // いちばん多い ec2（5バリアント）を選んでも1行のまま
    let armed = ServiceRef::new("ec2", "m5.large");
    assert_eq!(
        total_rows(&build(&c, Some(&armed), "")),
        total_rows(&build(&c, None, "")),
        "選ぶと行が増えている"
    );
}

// =============================================================================
// 受入2・3: 押すと宣言した既定バリアントが渡る
// =============================================================================

/// パレットが渡す `variant` はカタログの明示既定（docs/20 §2.6・受入3）。
///
/// 表を写さない——`catalog.services` を全件回して
/// `default_variant()` と一致することだけを見る。
#[test]
fn pressing_a_service_arms_the_declared_default_variant() {
    let c = catalog();
    let groups = build(&c, None, "");
    for def in &c.services {
        let row = row(&groups, &def.id);
        assert_eq!(
            row.default_variant,
            def.default_variant().id,
            "{}: 行が持つ既定がカタログの宣言と違う",
            def.id
        );
        let next = PaletteState::default().toggle_service(row);
        assert_eq!(
            next.armed,
            Some(ServiceRef::new(&def.id, &def.default_variant().id)),
            "{}: 押して渡るバリアントが宣言した既定でない",
            def.id
        );
    }
}

/// `variants` の並べ替えで結果が変わらない（docs/20 §2.9-3・受入3）。
///
/// 宣言した値だけを見ていること（`variants[0]` ではない）を、並びを逆にした同じカタログで確かめる。
#[test]
fn reordering_the_variants_does_not_change_what_the_palette_arms() {
    let with = |variants: &str| {
        Catalog::from_ron(&format!(
            r#"(services: [(
                id: "x", name: "X", role: Compute,
                default_variant: "small",
                variants: [{variants}],
            )])"#
        ))
        .expect("読める")
    };
    let small =
        r#"(id: "small", capacity_rps: 10.0, cost_per_hour_usd: 0.1, base_latency_ms: 1.0)"#;
    let large =
        r#"(id: "large", capacity_rps: 99.0, cost_per_hour_usd: 0.9, base_latency_ms: 1.0)"#;
    let forward = with(&format!("{small}, {large}"));
    let reversed = with(&format!("{large}, {small}"));

    let armed = |c: &Catalog| {
        let groups = build(c, None, "");
        PaletteState::default()
            .toggle_service(row(&groups, "x"))
            .armed
    };
    assert_eq!(armed(&forward), Some(ServiceRef::new("x", "small")));
    assert_eq!(
        armed(&reversed),
        armed(&forward),
        "並べ替えたら既定が変わった（先頭バリアント依存へ戻っている）"
    );
}

/// もう一度押すと解除。選べるのはサービスだけなので規則は1つ。
#[test]
fn pressing_the_armed_service_again_clears_the_selection() {
    let c = catalog();
    let groups = build(&c, None, "");
    let ec2 = row(&groups, "ec2");
    let armed = PaletteState::default().toggle_service(ec2);
    assert!(armed.armed.is_some());
    assert_eq!(armed.toggle_service(ec2).armed, None, "解除できない");
    // 別のサービスへ移るのは解除ではなく選び直し
    let rds = row(&groups, "rds");
    assert_eq!(
        armed.toggle_service(rds).armed.map(|a| a.service),
        Some("rds".to_string())
    );
}

/// 選んでいるサービスに印が付く（バリアントは見ない）。
///
/// 盤面から拾った `ServiceRef`（既定でないバリアント）でも印は付く——
/// 比べるのはサービスだけで、既定が変わった日に印が消える形にしない。
#[test]
fn the_armed_service_is_marked_whatever_variant_it_carries() {
    let c = catalog();
    let armed = ServiceRef::new("ec2", "t3.small");
    let groups = build(&c, Some(&armed), "");
    assert!(row(&groups, "ec2").armed, "選んでいるのに印が無い");
    assert!(!row(&groups, "rds").armed, "選んでいないのに印が付いている");
}

// =============================================================================
// 絞り込み
// =============================================================================

#[test]
fn an_empty_filter_shows_everything() {
    // 「何も入れていない」を「何も出さない」にしない
    let c = catalog();
    assert_eq!(build(&c, None, "").len(), build(&c, None, "   ").len());
    assert!(!build(&c, None, "").is_empty());
}

#[test]
fn the_filter_ignores_case_and_matches_anywhere() {
    assert!(matches_filter("cloudfront", "Amazon CloudFront", "FRONT"));
    assert!(matches_filter("ec2", "Amazon EC2", "Ec"));
    assert!(!matches_filter("ec2", "Amazon EC2", "rds"));
    // 空白だけは絞り込みでない
    assert!(matches_filter("ec2", "Amazon EC2", "  "));
}

/// 知っている名前で探せる（docs/44 §5.2 Q）——id だけを見ると `auto` も `load balancer` も0件になる。
#[test]
fn the_filter_finds_a_service_by_the_name_people_actually_know() {
    let c = catalog();
    for (needle, want) in [
        ("auto", "asg"),
        ("scaling", "asg"),
        ("load balancer", "alb"),
        ("Fargate", "fargate"),
        // 略称でも従来どおり当たる——id はカタログの鍵でもある
        ("asg", "asg"),
        ("s3", "s3"),
    ] {
        let shown: Vec<String> = rows(&build(&c, None, needle))
            .iter()
            .map(|r| r.id.clone())
            .collect();
        assert!(
            shown.contains(&want.to_string()),
            "⚠️ **「{needle}」で {want} が出ない**（出たのは {shown:?}）"
        );
    }
}

/// 行に正式名が出る（docs/44 §5.1 B）——右パネルと同じ名前。
#[test]
fn every_row_says_which_service_it_is() {
    let c = catalog();
    for r in rows(&build(&c, None, "")) {
        let label = r.label();
        assert!(
            label.contains(&r.id.to_uppercase()),
            "略称が消えた: {label}"
        );
        assert!(label.contains(&r.name), "正式名が出ていない: {label}");
    }
    // 正式名でないと分からなかったもの
    assert_eq!(
        row(&build(&c, None, ""), "asg").label(),
        "ASG — EC2 Auto Scaling"
    );
}

/// どの行もボタン幅に収まる（docs/44 §7-3）。
///
/// サービスが増えても測り続ける——長い名前を足した回に、ここが落ちる。
/// 見積りは `ui::theme::wide_guess`（実測より広く見るので、通れば実機でも切れない）。
#[test]
fn no_row_is_wider_than_the_button() {
    // `play/ui/panels/left_input.rs` の `min_size(egui::vec2(290.0, 0.0))`
    const BUTTON: f32 = 290.0;
    let c = catalog();
    for r in rows(&build(&c, None, "")) {
        // 描画は `"> "` / `"  "` を前に付ける
        let drawn = format!("> {}", r.label());
        let w = game_app::play::ui::theme::wide_guess(
            &drawn,
            game_app::play::ui::theme::PANEL_HALF_WIDTH_PX,
        );
        assert!(
            w <= BUTTON,
            "⚠️ **ボタン（{BUTTON}pt）からはみ出す**（{w}pt）: {drawn}"
        );
    }
}

#[test]
fn a_filter_that_matches_nothing_leaves_no_empty_groups() {
    // 空のRole見出しだけが並ぶと、何も無いのに何かあるように見える
    let c = catalog();
    let groups = build(&c, None, "存在しない");
    assert!(groups.is_empty(), "{groups:?}");
}

#[test]
fn filtering_keeps_the_flow_order() {
    let c = catalog();
    let groups = build(&c, None, "s");
    let ranks: Vec<u8> = groups.iter().map(|g| role_flow_rank(g.role)).collect();
    let mut sorted = ranks.clone();
    sorted.sort_unstable();
    assert_eq!(ranks, sorted);
    assert!(!groups.is_empty(), "s を含むサービスは在る");
}

// =============================================================================
// 置けないサービス
// =============================================================================

#[test]
fn a_service_that_cannot_be_placed_is_still_listed() {
    // 「どういう選択肢があるか」が見えること自体に意味がある（north star）。
    // 消すと、そのミッションに無いサービスの存在ごと分からなくなる
    let c = catalog();
    let only_ec2 = |id: &str| id == "ec2";
    let groups = palette::build(&c, None, "", &only_ec2);
    assert_eq!(
        rows(&groups).len(),
        c.services.len(),
        "消えたサービスがある"
    );
    assert_eq!(rows(&groups).iter().filter(|s| s.placeable).count(), 1);
}

// =============================================================================
// 見出しの出し方
// =============================================================================

#[test]
fn a_role_with_one_service_does_not_get_a_heading() {
    // 1つだけの Role では、見出しはサービス名とほぼ同じことを二度言う（行も増える）
    let c = catalog();
    let groups = build(&c, None, "");
    for g in &groups {
        assert_eq!(
            g.shows_label(),
            g.services.len() > 1,
            "{:?} の見出しの出し方が規則と違う",
            g.role
        );
    }
    // 複数あるのは Compute（ec2/asg/fargate）・Cache（cloudfront/elasticache・docs/46 段3）・
    // Database（rds/dynamodb・docs/51）・LoadBalancer（alb/apigateway・docs/54）。
    // 並びは `role_flow_rank` の順（入口 → 奥）なので、足した位置で変わる
    let with_label: Vec<&str> = groups
        .iter()
        .filter(|g| g.shows_label())
        .map(|g| g.label)
        .collect();
    assert_eq!(
        with_label,
        [
            "CACHE",
            "LOAD BALANCER",
            "COMPUTE",
            "EVENT ROUTER",
            "DATABASE"
        ]
    );
}

#[test]
fn filtering_down_to_one_service_shows_no_heading() {
    // 絞り込んだ結果1つになったら、見出しは要らない
    let c = catalog();
    // `rds` で絞る——`Role::Database` は2つ在る（docs/51）ので、1つに落とすと見出しが消える
    let groups = build(&c, None, "rds");
    assert_eq!(groups.len(), 1);
    assert!(!groups[0].shows_label());
    assert_eq!(total_rows(&groups), 1, "1サービスなら1行");
}

/// 情報階層を作り直す着手条件（docs/44 §4.3 X）。
///
/// 絞り込み無しの行数が 25 を超えたら、タブ／カテゴリを再検討する。落ちたら読んで判断する
/// 印であり、落ちてはいけない番人ではない。25 は「読める距離」を測った数ではない（docs/44 §9）。
#[test]
fn the_palette_has_not_yet_grown_past_the_point_where_it_needs_tabs() {
    const RECONSIDER_AT: usize = 25;
    let rows = total_rows(&build(&catalog(), None, ""));
    assert!(
        rows <= RECONSIDER_AT,
        "⚠️ **パレットが {rows} 行になった**（しきい {RECONSIDER_AT}）——\n\
         docs/44 §4.3 の着手条件に達した。**タブ／カテゴリを再検討すること**。\n\
         ⚠️ **この番人を通すために行を減らさない**——**判断してから、この数を動かす。**"
    );
}

/// 入口が2つ（docs/54 §1）——`API → Lambda` の典型構成のため、`Role::LoadBalancer` に
/// API Gateway を足した。「同じ Role に2つ目」が壊れていないことを、パレットの側から見る。
#[test]
fn the_entrance_role_now_holds_two_services() {
    let c = catalog();
    let groups = build(&c, None, "");
    let lb = groups
        .iter()
        .find(|g| g.label == "LOAD BALANCER")
        .expect("入口の群が無い");
    let ids: Vec<&str> = lb.services.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["alb", "apigateway"], "入口の顔ぶれが違う");
    // 2つ在るから見出しが出る（1つだけの Role には出さない規則）
    assert!(lb.shows_label(), "2つ在るのに見出しが出ていない");
}
