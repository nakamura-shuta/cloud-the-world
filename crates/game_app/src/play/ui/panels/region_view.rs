//! リージョンの表示（盤面のバッジ・地域の名前・切替の幅。docs/42 段2）。
//!
//! 上部バーの切替と盤面のバッジが同じ名前の作り方を通る——別々に書くと同じ地域が2通りの表記になる。

use bevy_egui::egui;
use bevy_egui::egui::Ui;
use sim_core::Catalog;

use crate::play::design::city::CityGraph;

/// いまの地域を選ぶ欄の幅。建物の数まで入る幅にする
/// ——切れると「消えたのではなく別の地域に在る」が読めない。
pub(crate) const REGION_PICK_WIDTH: f32 = 240.0;

/// リージョンの表示名。国コード＋都市名＋実名ID の3点セット。
///
/// 実名ID（`ap-northeast-1`）を必ず併記する（2026-07-31 利用者指摘）——都市名だけだと実際の AWS や
/// IaC 書き出しと結び付かない。国コードを前に置くのは、同じ国に複数リージョンがあるため（05 §6.6）。
pub(crate) fn region_label(catalog: &Catalog, id: &str) -> String {
    match catalog.region(id) {
        Some(r) => format!("{} {} ({})", region_flag(&r.country_code), r.name, r.id),
        None => id.to_owned(),
    }
}

/// ISO 3166-1 alpha-2 の国コードを表示用にする。同梱フォント（PixelMplus）に国旗が無いので、
/// 国コードのまま出す（豆腐より読める）。旗を出すならここだけ差し替える（05 §6.6）。
pub(crate) fn region_flag(code: &str) -> String {
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return code.to_string();
    }
    code.to_ascii_uppercase()
}

/// 盤面のリージョンを地面の左上に重ねて表示する（2026-07-31 利用者指摘）——「いまどこに建てているか」は
/// 常に見えているべきで、左パネルは読みに行かないと分からない。
///
/// 出すのは配置リージョン（旗＋都市名＋料金係数）・需要の発生元が違うときだけ距離・Global サービスが
/// 居れば EDGE。距離で「安いが遠い」というトレードオフが盤面から読める。
pub(crate) fn region_badge(
    root: &mut Ui,
    city: &CityGraph,
    catalog: &Catalog,
    m: &sim_core::Mission,
) {
    let Some(demand) = m.effective_demand_region() else {
        return; // リージョンを宣言していないミッションでは何も出さない
    };
    // パネルを描いた後の残り＝中央の地面エリア
    let area = root.available_rect_before_wrap();
    if area.width() < 120.0 {
        return; // 窓が狭すぎるときは諦める（地面自体が見えていない）
    }

    // 配置リージョン（Globalは属さないので `effective_region` が None を返して自然に除かれる）
    let mut placed: Vec<&str> = city
        .graph
        .nodes()
        .iter()
        .filter_map(|n| city.effective_region(catalog, n.id))
        .collect();
    placed.sort_unstable();
    placed.dedup();
    let globals = city
        .graph
        .nodes()
        .iter()
        .any(|n| city.is_global(catalog, n.id));

    // 建物がまだ無いときは「これから建てる場所」＝需要の発生元を出す
    let show: Vec<&str> = if placed.is_empty() {
        vec![demand]
    } else {
        placed
    };
    let lines = region_badge_lines(catalog, demand, &show, globals, m);

    egui::Area::new("region_badge".into())
        .fixed_pos(area.left_top() + egui::vec2(10.0, 10.0))
        .order(egui::Order::Middle)
        .interactable(false)
        .show(root.ctx(), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_black_alpha(170))
                .inner_margin(6.0)
                .corner_radius(3.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (i, line) in lines.iter().enumerate() {
                        if i == 0 {
                            ui.label(egui::RichText::new(line).strong());
                        } else {
                            ui.weak(line);
                        }
                    }
                });
        });
}

/// 盤面バッジに出す行を組み立てる（描画から切り離した純関数）。
///
/// 「距離を出す条件」「複数リージョンの扱い」といった判断を試験で固定するために切り出してある。
pub fn region_badge_lines(
    catalog: &Catalog,
    demand: &str,
    placed: &[&str],
    has_globals: bool,
    mission: &sim_core::Mission,
) -> Vec<String> {
    // バッジもセレクトボックスと同じ表記にする
    let name = |id: &str| region_label(catalog, id);
    // 役割のラベルを付ける（2026-07-31 利用者指摘）——効果が違う:
    //   配置先       = 料金の倍率を決める（距離の片端でもある）
    //   リクエスト元 = 距離だけ決める（料金には効かない）
    // リクエスト元は常に先頭で1行、距離は各配置先の行に付ける（どの配置先に対する距離か分かるように）
    let mut lines: Vec<String> = vec![format!("リクエスト元  {}", name(demand))];
    for id in placed {
        let factor = catalog.price_factor(Some(id));
        let dist = catalog.inter_latency(Some(demand), Some(id));
        // 同一リージョンの「+0ms」は書かない（情報が無く、読み飛ばしを招く）
        let far = if dist > 0.0 {
            format!("  → 片道 +{dist:.0}ms")
        } else {
            String::new()
        };
        lines.push(format!("配置先  {}  料金 ×{factor:.3}{far}", name(id)));
    }
    if has_globals {
        lines.push("世界共通（GLOBAL）  地域も距離もありません".into());
    }
    // ゲームの都合で絞った枠だけ出す（docs/19 §9）。既定どおり（AWS と同じ1000）のときは出さない
    // ——出ていること自体が「実物と違う数を使っている」合図になる
    for id in placed {
        if mission.account_concurrency_is_tightened(Some(id)) {
            lines.push(format!(
                "同時実行数の上限  {}  {}（AWS の既定は {}）",
                name(id),
                mission.account_concurrency(Some(id)),
                sim_core::concurrency::DEFAULT_ACCOUNT_CONCURRENCY
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    //! 試験は関数と同じファイルに置く（docs/42 §5.1）。
    use super::*;
    use sim_core::Catalog;

    /// 距離が違う2リージョンを選ぶ（同距離だと「各行に対応した距離」を検証できない）。
    fn two_regions_at_different_distances(c: &Catalog) -> (String, String, String) {
        let home = c.regions[0].id.clone();
        let mut others: Vec<(String, f64)> = c.regions[1..]
            .iter()
            .map(|r| (r.id.clone(), c.inter_latency(Some(&home), Some(&r.id))))
            .collect();
        others.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert!(others.len() >= 2, "前提: 3リージョン以上ある");
        assert_ne!(
            others[0].1, others[1].1,
            "前提: 距離の違う配置先が2つある（同距離だと帰属を検証できない）"
        );
        (home, others[0].0.clone(), others[1].0.clone())
    }

    fn catalog() -> Catalog {
        Catalog::slice_default()
    }

    /// 枠を絞っていないミッション（既定1000）。バッジの既存テスト用。
    fn plain_mission() -> sim_core::Mission {
        sim_core::Mission::from_ron(
            r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 1,
               demand: [(t_min: 0, rps: 1.0)],
               initial: (nodes: [], edges: []),
               clear: (budget_usd: 1.0, p95_ms: 1.0, availability_pct: 1.0),
               par_changes: 1)"#,
        )
        .expect("ミッションが読める")
    }

    /// 盤面バッジは配置リージョンと料金係数を出す（2026-07-31 利用者指摘）。
    #[test]
    fn the_badge_shows_where_the_buildings_are_and_what_it_costs() {
        let c = catalog();
        let home = c.regions[0].id.clone();
        let lines = region_badge_lines(&c, &home, &[&home], false, &plain_mission());
        assert_eq!(lines.len(), 2, "リクエスト元 + 配置先 の2行: {lines:?}");
        assert!(
            lines[0].starts_with("リクエスト元  "),
            "**リクエスト元は常に先頭で1行**（リクエスト元として常に見える）: {}",
            lines[0]
        );
        let servers = &lines[1];
        assert!(servers.starts_with("配置先  "), "配置先の行: {servers}");
        assert!(
            servers.contains(&c.regions[0].name),
            "都市名が出ること: {servers}"
        );
        assert!(
            servers.contains(&c.regions[0].id),
            "**実名ID（ap-northeast-1）も出ること**——都市名だけだと実AWSと結び付かない: {servers}"
        );
        assert!(servers.contains("料金 ×"), "料金係数が出ること: {servers}");
    }

    /// 距離は各 配置先 の行に付く（最大値を1行にまとめると、どの配置先の距離か分からない）。
    /// 同一リージョンの `+0ms` は書かない。
    #[test]
    fn the_distance_belongs_to_each_placement_line() {
        let c = catalog();
        let home = c.regions[0].id.clone();

        // 同一リージョン: 距離は書かない
        let same = region_badge_lines(&c, &home, &[&home], false, &plain_mission());
        assert!(
            !same[1].contains("ms"),
            "同一リージョンでは距離を書かない: {}",
            same[1]
        );

        // 別リージョン: その行に距離が付く
        let (home, near, far) = two_regions_at_different_distances(&c);
        let one = region_badge_lines(&c, &home, &[&near], false, &plain_mission());
        assert!(
            one[1].contains("ms"),
            "配置先が遠ければその行に距離が付く: {}",
            one[1]
        );
        assert!(
            !one[0].contains("ms"),
            "リクエスト元の行には距離を書かない: {}",
            one[0]
        );

        // 距離の違う2配置先——各行に自分の距離が付く
        let both = region_badge_lines(&c, &home, &[&near, &far], false, &plain_mission());
        assert_eq!(both.len(), 3, "リクエスト元 + 配置先×2: {both:?}");
        let ms = |line: &str| -> f64 {
            line.split("+")
                .nth(1)
                .and_then(|t| t.split("ms").next())
                .and_then(|t| t.trim().parse().ok())
                .unwrap_or(f64::NAN)
        };
        let (d_near, d_far) = (
            c.inter_latency(Some(&home), Some(&near)),
            c.inter_latency(Some(&home), Some(&far)),
        );
        assert!(
            both[1].contains(&near) && (ms(&both[1]) - d_near).abs() < 0.5,
            "近い配置先の行にはその距離が付く: {}",
            both[1]
        );
        assert!(
            both[2].contains(&far) && (ms(&both[2]) - d_far).abs() < 0.5,
            "遠い配置先の行にはその距離が付く: {}",
            both[2]
        );
        assert_ne!(ms(&both[1]), ms(&both[2]), "行ごとに違う距離が出ること");
    }

    /// リクエスト元 と 配置先 は効果が違う（2026-07-31 利用者の問いへの回答を固定する）。
    ///
    /// - 配置先（配置先）は料金係数を決める（距離の片端でもある）
    /// - リクエスト元（リクエスト元＝`Mission.demand_region`）は距離だけ決める
    ///
    /// 片方だけでは届かない組み合わせがある——「東京に建てて（係数1.000）客は遠い」は
    /// users を固定したままでは作れない。
    #[test]
    fn users_and_servers_control_different_things() {
        let c = catalog();
        let (a, b, _) = two_regions_at_different_distances(&c);
        let factor_of = |l: &str| l.split('×').nth(1).unwrap_or("").to_owned();

        // serversを変えると料金係数が変わる
        let at_a = region_badge_lines(&c, &a, &[&a], false, &plain_mission());
        let at_b = region_badge_lines(&c, &a, &[&b], false, &plain_mission());
        assert_ne!(
            factor_of(&at_a[1]),
            factor_of(&at_b[1]),
            "serversを変えると料金係数が変わる"
        );

        // usersを変えても料金係数は変わらない——距離が付くだけ
        let users_far = region_badge_lines(&c, &b, &[&a], false, &plain_mission());
        assert_eq!(
            factor_of(&at_a[1]).split("  →").next(),
            factor_of(&users_far[1]).split("  →").next(),
            "usersを変えても料金係数は変わらない（だから片方では代用できない）"
        );
        assert!(!at_a[1].contains("ms"), "同一リージョンなら距離は付かない");
        assert!(users_far[1].contains("片道 +"), "usersが遠いと距離が付く");
    }

    /// Global サービス（CloudFront）はリージョンに属さないので別行で出す
    /// （一覧に混ぜると「東京に CloudFront がある」と誤解される）。
    #[test]
    fn global_services_get_their_own_line() {
        let c = catalog();
        let home = c.regions[0].id.clone();
        let lines = region_badge_lines(&c, &home, &[&home], true, &plain_mission());
        assert_eq!(lines.len(), 3, "リクエスト元 + 配置先 + 世界共通");
        assert!(
            lines[2].starts_with("世界共通（GLOBAL）"),
            "別行で出ること: {}",
            lines[2]
        );
    }

    /// 複数リージョンに建っていたら全部出す（1つに丸めない）。v1 はリージョンを跨ぐ配線を拒否する
    /// （07 §10.2-1）が、置くこと自体はできる（`InitialGraph.node_regions`）。
    #[test]
    fn several_placement_regions_are_all_listed() {
        let c = catalog();
        let (a, b, d) = two_regions_at_different_distances(&c);
        let lines = region_badge_lines(&c, &a, &[&b, &d], false, &plain_mission());
        assert_eq!(
            lines.iter().filter(|l| l.starts_with("配置先  ")).count(),
            2,
            "リージョンの数だけ配置先の行が出ること: {lines:?}"
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.starts_with("リクエスト元  "))
                .count(),
            1,
            "リクエスト元は配置先が何個でも1行: {lines:?}"
        );
    }
}
