//! 盤面へ与える負荷の設定（[docs/66](../../../../../docs/history/66-load-and-capacity.md) の決めること8・9）。
//!
//! 第二の正本を作らない（2026-09-04 利用者指摘）——入口ごとの rps は既に
//! [`sim_core::Node::traffic`] が持ち、保存もされる（`persistence::sandbox`）。
//!
//! | 入口の rps の正本 | `Graph::Node.traffic`（新しい器を作らない） |
//! |---|---|
//! | 窓の入力値 | 開いたときにグラフから作る [`LoadDraft`]（閉じたら消える） |
//! | 新しく保存する値 | 倍率カーブだけ（[`LoadCurve`]） |
//!
//! 窓は `Graph` を直に書かず、検証してから [`crate::play::project::apply_traffic`] へバッチで当てる。
//! 1つでも通らなければ、1つも当てない（原子性・docs/61 §5.2）。

use bevy::prelude::Resource;
use sim_core::{LoadScale, NodeId, TrafficSource};

use crate::play::design::city::CityGraph;

/// 盤面へ掛かっている倍率。ミッションでは効かせない（[`effective`]）。
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct LoadCurve(pub LoadScale);

/// 実際に効かせる倍率（純関数）。
///
/// ミッションでは効かせない（docs/66 の決めること4・9）——効かせると、負荷を下げて評価条件を
/// 回避できる。
///
/// 判断はここ1本。走行側も絵の側もこの関数を通す（別々に書くと「絵は倍率こみ、走行は等倍」が
/// ありうる）。`tests/hud_load.rs` と番人 `only_load_effective_turns_the_scale_off` が見る。
pub fn effective(curve: &LoadCurve, is_sandbox: bool) -> LoadScale {
    if is_sandbox {
        curve.0.clone()
    } else {
        LoadScale::none()
    }
}

/// 窓に打っている字。正本ではない——開いたときにグラフから作る。
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct LoadDraft {
    /// 入口ごとの打ちかけ（空欄＝入口を外す）。
    pub entries: Vec<(NodeId, String)>,
    /// 倍率の点（時刻の字・倍率の字）。空なら、ずっと ×1.0。
    pub points: Vec<(String, String)>,
    /// シナリオの需要の点（時刻の字・rps の字・docs/61 §5.2a）。正本は [`sim_core::Mission::demand`]。
    /// 倍率とは補間規則が違う（需要は折れ線・倍率は階段）ので、器も別に持つ。
    pub demand: Vec<(String, String)>,
    /// 直前の「まとめて適用」で出た理由（押しても何も起きない、を防ぐ）。
    pub errors: Vec<String>,
}

/// 検証を通った、当てられる形。
#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    /// `None` は「入口を外す」——0 ではない（`TrafficSource::is_valid` の規律）。
    pub entries: Vec<(NodeId, Option<TrafficSource>)>,
    pub scale: LoadScale,
    /// シナリオの需要（docs/61 §5.2a）。`None` は「触っていない」で、空の `Vec`（需要ゼロの宣言）
    /// とは違う。ミッションでは常に `None`。
    pub demand: Option<Vec<sim_core::mission::DemandPoint>>,
}

impl LoadDraft {
    /// いまの盤面から打ちかけを作る（窓を開いたとき）。
    ///
    /// 入口を持てる建物だけを並べる（どこにでも打てると「打ったのに効かない」欄ができる）。
    pub fn from_board(
        city: &CityGraph,
        catalog: &sim_core::Catalog,
        curve: &LoadScale,
        // シナリオの需要（docs/61 §5.2a）——`None` はミッション（触らせない）
        demand: Option<&[sim_core::mission::DemandPoint]>,
    ) -> Self {
        let entries = city
            .graph
            .nodes()
            .iter()
            .filter(|n| {
                catalog
                    .resolve(&n.service)
                    .is_some_and(|(def, _)| sim_core::accepts_traffic(def))
            })
            .map(|n| {
                let text = n.traffic.map(|t| t.rps.to_string()).unwrap_or_default();
                (n.id, text)
            })
            .collect();
        let points = curve
            .points()
            .iter()
            .map(|(t, x)| (t.to_string(), x.to_string()))
            .collect();
        Self {
            entries,
            points,
            // 開いたときの値を字にする——閉じたら消える（倍率と同じ扱い）
            demand: demand
                .unwrap_or(&[])
                .iter()
                .map(|d| (d.t_min.to_string(), d.rps.to_string()))
                .collect(),
            errors: Vec::new(),
        }
    }
}

/// 打ちかけを、当てられる形へ検証する（純関数）。
///
/// 1つでも通らなければ、1つも当てない——途中まで当たった状態を残さない（docs/61 §5.2）。
/// 理由は全部返す——最初の1つで止めると、直すたびに押し直すことになる。
///
/// | 空欄 | 入口を外す（`None`）——0 と混ぜない |
/// |---|---|
/// | 建物が消えている | 黙って飛ばさない——理由にする |
/// | 倍率の点 | 時刻は整数、倍率は有限かつ 0 以上（[`LoadScale::new`] が最後の砦） |
pub fn settle(
    draft: &LoadDraft,
    city: &CityGraph,
    // 需要を触れる場か（docs/61 §5.2a）——ミッションでは作者の宣言である
    can_edit_demand: bool,
) -> Result<Settled, Vec<String>> {
    let mut entries = Vec::new();
    let mut errors = Vec::new();

    for (node, text) in &draft.entries {
        if city.graph.node(*node).is_none() {
            // 黙って飛ばさない——窓を開いたあとに撤去された
            errors.push("盤面から消えた建物があります（窓を開き直してください）".to_owned());
            continue;
        }
        let t = text.trim();
        if t.is_empty() {
            entries.push((*node, None));
            continue;
        }
        match t.parse::<f64>() {
            // 判定は `TrafficSource::is_valid` の1本——ここで書き直さない
            Ok(rps) if TrafficSource { rps }.is_valid() => {
                entries.push((*node, Some(TrafficSource { rps })));
            }
            _ => errors.push(format!(
                "入口の量が読めません: 「{t}」（有限で 0 より大きい数）"
            )),
        }
    }

    let mut points = Vec::new();
    for (at, factor) in &draft.points {
        let (at, factor) = (at.trim(), factor.trim());
        if at.is_empty() && factor.is_empty() {
            continue;
        }
        match (at.parse::<u32>(), factor.parse::<f64>()) {
            (Ok(t), Ok(x)) => points.push((t, x)),
            _ => errors.push(format!("倍率の点が読めません: 「{at}」「{factor}」")),
        }
    }
    // 最後の砦は `LoadScale::new`——有限・非負の判定をここで書き直さない
    let scale = match LoadScale::new(points) {
        Ok(s) => s,
        Err(_) => {
            errors.push("倍率は有限で 0 以上である必要があります".to_owned());
            LoadScale::none()
        }
    };

    // --- シナリオの需要（docs/61 §5.2a）---
    // 需要は折れ線なので、同じ時刻に2つ置くと傾きが定まらない（重複を弾く）。
    // `Mission::demand_at` が昇順を前提にするので、ここで並べ替える。
    let demand = if can_edit_demand {
        let mut pts: Vec<sim_core::mission::DemandPoint> = Vec::new();
        for (at, rps) in &draft.demand {
            let (at, rps) = (at.trim(), rps.trim());
            if at.is_empty() && rps.is_empty() {
                continue;
            }
            match (at.parse::<u32>(), rps.parse::<f64>()) {
                (Ok(t), Ok(r)) if r.is_finite() && r >= 0.0 => {
                    pts.push(sim_core::mission::DemandPoint { t_min: t, rps: r });
                }
                _ => errors.push(format!(
                    "需要の点が読めません: 「{at}」「{rps}」（時刻は分・量は有限で 0 以上）"
                )),
            }
        }
        pts.sort_by_key(|d| d.t_min);
        if pts.windows(2).any(|w| w[0].t_min == w[1].t_min) {
            // 後勝ちにしない
            errors.push("需要の点に同じ時刻が2つあります".to_owned());
        }
        Some(pts)
    } else {
        None
    };

    if errors.is_empty() {
        Ok(Settled {
            entries,
            scale,
            demand,
        })
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::ServiceRef;

    fn board() -> (CityGraph, NodeId) {
        let mut city = CityGraph::default();
        let id = city.place(ServiceRef::new("alb", "default"), (0, 0));
        (city, id)
    }

    fn draft(node: NodeId, text: &str) -> LoadDraft {
        LoadDraft {
            demand: Vec::new(),
            entries: vec![(node, text.to_owned())],
            points: Vec::new(),
            errors: Vec::new(),
        }
    }

    #[test]
    fn a_number_becomes_an_entry() {
        let (city, id) = board();
        let got = settle(&draft(id, "250"), &city, false).unwrap();
        assert_eq!(got.entries, vec![(id, Some(TrafficSource { rps: 250.0 }))]);
        assert!(got.scale.is_identity(), "点が無ければ ×1.0");
    }

    #[test]
    fn an_empty_field_removes_the_entry() {
        // 空欄は「外す」——0 ではない
        let (city, id) = board();
        assert_eq!(
            settle(&draft(id, "  "), &city, false).unwrap().entries,
            vec![(id, None)]
        );
    }

    #[test]
    fn zero_is_not_an_entry() {
        // 判定は `TrafficSource::is_valid` の1本——0 は「入口が無い」とは別の意味
        let (city, id) = board();
        let e = settle(&draft(id, "0"), &city, false).unwrap_err();
        assert_eq!(e.len(), 1, "{e:?}");
    }

    #[test]
    fn nothing_is_applied_when_one_field_is_wrong() {
        // 原子性——1つでも通らなければ、1つも当てない
        let (mut city, a) = board();
        let b = city.place(ServiceRef::new("alb", "default"), (1, 0));
        let d = LoadDraft {
            demand: Vec::new(),
            entries: vec![(a, "100".into()), (b, "たくさん".into())],
            points: Vec::new(),
            errors: Vec::new(),
        };
        assert!(settle(&d, &city, false).is_err());
    }

    #[test]
    fn every_reason_comes_back_at_once() {
        // 最初の1つで止めない——直すたびに押し直すことになる
        let (mut city, a) = board();
        let b = city.place(ServiceRef::new("alb", "default"), (1, 0));
        let d = LoadDraft {
            demand: Vec::new(),
            entries: vec![(a, "x".into()), (b, "y".into())],
            points: Vec::new(),
            errors: Vec::new(),
        };
        assert_eq!(settle(&d, &city, false).unwrap_err().len(), 2);
    }

    #[test]
    fn a_removed_building_is_a_reason_not_a_silent_skip() {
        let (city, _) = board();
        let e = settle(&draft(NodeId(999), "100"), &city, false).unwrap_err();
        assert!(e[0].contains("消えた"), "{e:?}");
    }

    #[test]
    fn the_points_become_a_scale() {
        let (city, id) = board();
        let d = LoadDraft {
            demand: Vec::new(),
            entries: vec![(id, "100".into())],
            points: vec![("40".into(), "5".into()), ("80".into(), "1".into())],
            errors: Vec::new(),
        };
        let got = settle(&d, &city, false).unwrap();
        assert_eq!(got.scale.at(39), 1.0);
        assert_eq!(got.scale.at(40), 5.0);
        assert_eq!(got.scale.at(80), 1.0);
    }

    #[test]
    fn a_blank_row_is_ignored_but_a_half_filled_one_is_not() {
        let (city, id) = board();
        let both_blank = LoadDraft {
            demand: Vec::new(),
            entries: vec![(id, "100".into())],
            points: vec![(String::new(), String::new())],
            errors: Vec::new(),
        };
        assert!(
            settle(&both_blank, &city, false)
                .unwrap()
                .scale
                .is_identity()
        );

        let half = LoadDraft {
            points: vec![("40".into(), String::new())],
            ..both_blank
        };
        assert!(
            settle(&half, &city, false).is_err(),
            "半分だけ埋まった行は理由にする"
        );
    }

    /// 需要は「触れる場」でだけ確定する（docs/61 §5.2a）。
    ///
    /// `None` は「触っていない」——空の `Vec`（＝需要ゼロの宣言）とは別である。
    #[test]
    fn the_demand_is_only_settled_where_it_can_be_edited() {
        let (city, id) = board();
        let mut d = draft(id, "100");
        d.demand = vec![("0".to_owned(), "20".to_owned())];
        // 触れない場では、打ってあっても確定しない
        assert_eq!(settle(&d, &city, false).unwrap().demand, None);
        // 触れる場では点になる
        assert_eq!(
            settle(&d, &city, true).unwrap().demand,
            Some(vec![sim_core::mission::DemandPoint {
                t_min: 0,
                rps: 20.0
            }])
        );
    }

    /// 折れ線なので、同じ時刻に2つ置けない（傾きが定まらない）。
    #[test]
    fn two_points_at_the_same_time_are_refused() {
        let (city, id) = board();
        let mut d = draft(id, "100");
        d.demand = vec![
            ("60".to_owned(), "10".to_owned()),
            ("60".to_owned(), "20".to_owned()),
        ];
        let e = settle(&d, &city, true).unwrap_err();
        assert!(e.iter().any(|m| m.contains("同じ時刻")), "{e:?}");
    }

    /// 並べ替えは確定のときに——`Mission::demand_at` は昇順を前提にする。
    #[test]
    fn the_points_are_sorted_when_settled() {
        let (city, id) = board();
        let mut d = draft(id, "100");
        d.demand = vec![
            ("120".to_owned(), "5".to_owned()),
            ("0".to_owned(), "50".to_owned()),
        ];
        let got = settle(&d, &city, true).unwrap().demand.unwrap();
        assert_eq!(
            got.iter().map(|p| p.t_min).collect::<Vec<_>>(),
            vec![0, 120]
        );
    }

    /// 全部消せる——空は「需要ゼロ」という宣言である。
    #[test]
    fn clearing_every_point_means_no_demand() {
        let (city, id) = board();
        let mut d = draft(id, "100");
        d.demand = vec![(String::new(), String::new())];
        assert_eq!(settle(&d, &city, true).unwrap().demand, Some(Vec::new()));
    }

    /// 読めない値は黙って捨てない。
    #[test]
    fn an_unreadable_demand_point_is_refused() {
        let (city, id) = board();
        let mut d = draft(id, "100");
        d.demand = vec![("あ".to_owned(), "20".to_owned())];
        assert!(settle(&d, &city, true).is_err());
        d.demand = vec![("0".to_owned(), "-1".to_owned())];
        assert!(settle(&d, &city, true).is_err());
    }
}
