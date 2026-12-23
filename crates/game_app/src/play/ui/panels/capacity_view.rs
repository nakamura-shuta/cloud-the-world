//! 容量と単価の見せ方（性能モデルの行・価格の要約。docs/42 §2.15）。
//!
//! 性能モデルは Role ごとに形が違う（docs/16 §3.1）ので、出す行を先に純関数で組んでから描く
//! ——egui の中で組むと、ゲームを起動しないと確かめられない。読むだけ（`&mut` は描き先の `ui` だけ）。

use bevy_egui::egui;
use sim_core::{CapacityAxis, PerfModel, ThroughputAxis};

/// 右パネルの容量欄に出す1行。表示の判断を純関数へ閉じてテストで固定する（docs/16 S2）。
#[derive(Debug, Clone, PartialEq)]
enum CapacityLine {
    /// ブロックの見出し
    Header(&'static str),
    /// 移行前。軸情報を持っていないので、持っていないと言う
    /// （軸を並べると架空の性能情報になる。docs/16 S2 の受入条件）
    Legacy { rps: f64 },
    /// 実単位の容量（出荷カタログに入るのは docs/16 S3）
    Present {
        label: &'static str,
        value: f64,
        unit: &'static str,
        /// 近似値（`Fidelity::Approximate`）。実額と同じ見た目にしない
        approx: bool,
    },
    /// 概念として無い軸。0 や N/A で濁さず、理由をそのまま出す（docs/16 §5.2）
    Absent { label: &'static str, reason: String },
    /// 補足（メモリがrpsの算出に使われないこと等）
    Note(&'static str),
}

/// 性能モデルから容量欄の行を組み立てる。
///
/// 導出 rps は出さない（docs/16 §8）——実単位の容量も消費も未投入で、計算すると根拠のない
/// 数字になる。出すのは「どの軸があるか／無いか」と「いまの値は移行前の legacy である」ことだけ。
fn capacity_lines(perf: &PerfModel) -> Vec<CapacityLine> {
    // 「AWS の事実」1つを1行にする。近似の印はここ1か所で付ける（経路が分かれると、片方だけ実値の顔で出る）
    let fact = |label: &'static str, f: &sim_core::CapacityFact| CapacityLine::Present {
        label,
        value: f.value,
        unit: f.unit.label(),
        approx: f.fidelity == sim_core::Fidelity::Approximate,
    };
    let axis = |label: &'static str, cap: &CapacityAxis| match cap {
        CapacityAxis::Present(f) => fact(label, f),
        CapacityAxis::Absent { reason } => CapacityLine::Absent {
            label,
            reason: reason.clone(),
        },
    };
    match perf {
        // 軸を1行も出さない。出荷カタログはいま全部これ
        PerfModel::Legacy(l) => vec![
            CapacityLine::Legacy {
                rps: l.capacity_rps,
            },
            CapacityLine::Note("軸ごとの内訳はまだ移していません"),
        ],
        PerfModel::Axis(m) => {
            let mut v = vec![CapacityLine::Header("容量")];
            for a in ThroughputAxis::ALL {
                v.push(axis(
                    match a {
                        ThroughputAxis::Cpu => "cpu",
                        ThroughputAxis::DiskIo => "disk io",
                        ThroughputAxis::Net => "net",
                    },
                    m.axis(a),
                ));
            }
            // メモリは出すが、rps の算出に使わないと明記する（docs/16 §3.2）
            v.push(axis("mem", &m.memory.capacity));
            v.push(CapacityLine::Note(
                "mem は貯める量です——rps の計算には使いません",
            ));
            v
        }
        // 以下は Role 固有モデル。4軸の表に混ぜない（docs/16 §5.1-6）
        //
        // ALB は固定の性能上限を持たない。LCU は課金量の正規化単位であって性能天井ではないので、
        // 容量として出さない
        PerfModel::ServiceManaged(m) => vec![
            CapacityLine::Header("容量"),
            CapacityLine::Absent {
                label: "決まった上限",
                reason: m.reason.clone(),
            },
        ],
        // hit 率は容量ではなく振る舞いのパラメータなので出さない。% へ換算すると、
        // ゲーム層がシムの値を加工することにもなる（分離原則の番人が見る。扱いは docs/16 S3）
        PerfModel::Cache(m) => vec![
            CapacityLine::Header("容量（キャッシュ）"),
            axis("エッジの転送", &m.edge_transfer),
        ],
        PerfModel::Queue(m) => vec![
            CapacityLine::Header("容量（キュー）"),
            axis("さばける量", &m.throughput),
            // 保持期間も出典付きの事実として同じ経路で出す（裸の f64 を実値扱いで出すと、
            // 根拠のある値と見分けが付かなくなる）
            fact("ためておける期間", &m.retention),
        ],
        PerfModel::Storage(m) => vec![
            CapacityLine::Header("容量（ストレージ）"),
            axis("GET", &m.get),
            axis("PUT", &m.put),
        ],
    }
}

/// 末尾の余計な0を出さない表示（容量は桁が大きく振れる）。
fn trim_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

/// 容量欄を描く。判断は `capacity_lines` 側にあり、ここは見た目だけ。
pub(crate) fn show_capacity(ui: &mut egui::Ui, perf: &PerfModel) {
    for line in capacity_lines(perf) {
        match line {
            CapacityLine::Header(h) => {
                ui.strong(h);
            }
            // 移行前であることが分かる見た目にする（実単位の値と同じ顔をさせない）
            CapacityLine::Legacy { rps } => {
                ui.label(format!("旧来の容量: {rps:.0} rps"));
            }
            CapacityLine::Present {
                label,
                value,
                unit,
                approx,
            } => {
                ui.label(format!(
                    "{label}: {} {unit}{}",
                    trim_num(value),
                    if approx { " ~" } else { "" }
                ));
            }
            // 「—」と理由。空欄・0・N/A では「あるけど使っていない」と区別が付かない
            CapacityLine::Absent { label, reason } => {
                ui.weak(format!("{label}: — ({reason})"));
            }
            CapacityLine::Note(n) => {
                ui.weak(n);
            }
        }
    }
}

/// パレット/コンボ用の単価の要約。「$x/h」1つでは足りない——ALB は時間額＋LCU、Lambda は
/// 固定費0の従量だけ、S3/CloudFront は時間額が存在しない。旧 `cost_per_hour_usd` を直読みすると、
/// pricing へ移行済みの variant が $0.00 と表示される。
pub(crate) fn price_label(def: &sim_core::ServiceDef, v: &sim_core::Variant) -> String {
    let pricing = def.effective_pricing(v);
    let hourly: f64 = pricing
        .iter()
        .filter(|c| c.meter == sim_core::BillingMeter::UptimeHours)
        .map(|c| c.rate_usd / c.quantity_per_rate)
        .sum();
    let metered = pricing
        .iter()
        .any(|c| c.meter != sim_core::BillingMeter::UptimeHours);
    match (hourly > 0.0, metered) {
        (true, true) => format!("${}/h ＋使ったぶん", trim_rate(hourly)),
        (true, false) => format!("${}/h", trim_rate(hourly)),
        (false, true) => "使ったぶんだけ".into(),
        (false, false) => "無料".into(),
    }
}

/// 実額は $0.0136 のような小さい値なので固定桁だと $0.01 に丸まって差が消える。
/// 有効桁を保ちつつ末尾の0は落とす。
pub(crate) fn trim_rate(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let digits = if v >= 0.1 {
        3
    } else if v >= 0.0001 {
        5
    } else {
        9
    };
    let s = format!("{v:.digits$}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    //! 試験は関数と同じファイルに置く（docs/42 §5.1）——置いていくと、どこを直せば落ちるのかが読めなくなる。
    use super::*;
    use sim_core::Catalog;

    fn fact_of(value: f64, unit: sim_core::CapacityUnit) -> sim_core::CapacityFact {
        sim_core::CapacityFact {
            value,
            unit,
            source_ref: "catalog-provenance.md#x".into(),
            fidelity: sim_core::Fidelity::Exact,
            note: String::new(),
        }
    }

    fn catalog() -> Catalog {
        Catalog::slice_default()
    }

    fn cap(value: f64, unit: sim_core::CapacityUnit) -> CapacityAxis {
        CapacityAxis::Present(fact_of(value, unit))
    }

    /// 出荷カタログにまだ無い形（docs/16 S3）。テスト専用のフィクスチャ
    fn axis_fixture() -> sim_core::AxisCapacityModel {
        sim_core::AxisCapacityModel {
            cpu: cap(2000.0, sim_core::CapacityUnit::VCpuMillisPerSec),
            disk_io: cap(3000.0, sim_core::CapacityUnit::Iops),
            net: cap(625_000_000.0, sim_core::CapacityUnit::BytesPerSec),
            memory: sim_core::MemoryCapacity {
                capacity: cap(1024.0, sim_core::CapacityUnit::Mebibytes),
            },
        }
    }

    #[test]
    fn every_shipped_variant_shows_only_the_legacy_line_and_no_axis_information() {
        // docs/16 S2 の受入条件。移行前の値から軸の有無をでっち上げないこと
        let c = catalog();
        let mut seen = 0;
        for def in &c.services {
            for v in &def.variants {
                let lines = capacity_lines(&v.perf_model());
                assert_eq!(
                    lines,
                    vec![
                        CapacityLine::Legacy {
                            rps: v.capacity_rps
                        },
                        CapacityLine::Note("軸ごとの内訳はまだ移していません"),
                    ],
                    "{}/{}: 出荷カタログでは legacy の行だけが出る",
                    def.id,
                    v.id
                );
                seen += 1;
            }
        }
        assert!(seen >= 9, "variantを1つも見ていない（テストが空回り）");
    }

    #[test]
    fn a_legacy_model_never_emits_an_axis_row() {
        // 上のテストは出荷カタログの現状に依存する。こちらは Legacy という状態に対する契約
        let lines = capacity_lines(&PerfModel::Legacy(sim_core::LegacyRps {
            capacity_rps: 100.0,
        }));
        assert!(
            !lines.iter().any(|l| matches!(
                l,
                CapacityLine::Present { .. } | CapacityLine::Absent { .. }
            )),
            "legacy なのに軸の行が出ている: {lines:?}"
        );
        assert!(
            lines.contains(&CapacityLine::Legacy { rps: 100.0 }),
            "legacy の容量が出ていない: {lines:?}"
        );
    }

    #[test]
    fn an_axis_model_shows_each_axis_with_its_unit() {
        // フィクスチャ側では出ること（陽性対照。無いと上の「出ない」試験は空の関数でも通る）
        let lines = capacity_lines(&PerfModel::Axis(axis_fixture()));
        for (label, value, unit) in [
            ("cpu", 2000.0, "vCPU-ms/s"),
            ("disk io", 3000.0, "IOPS"),
            ("net", 625_000_000.0, "B/s"),
            ("mem", 1024.0, "MiB"),
        ] {
            assert!(
                lines.contains(&CapacityLine::Present {
                    label,
                    value,
                    unit,
                    approx: false
                }),
                "{label} の行が無い: {lines:?}"
            );
        }
    }

    #[test]
    fn the_axis_view_does_not_show_a_derived_rps_in_s2() {
        // 導出 rps を出さない（docs/16 §8）——legacy の行にしか rps は現れない
        let lines = capacity_lines(&PerfModel::Axis(axis_fixture()));
        assert!(
            !lines
                .iter()
                .any(|l| matches!(l, CapacityLine::Legacy { .. })),
            "軸モデルなのに legacy 行が出ている: {lines:?}"
        );
        for l in &lines {
            if let CapacityLine::Present { unit, .. } = l {
                assert_ne!(*unit, "rps", "S2で導出rpsを出している: {lines:?}");
            }
        }
    }

    #[test]
    fn an_absent_axis_shows_its_reason_instead_of_a_number() {
        // 0やN/Aで濁すと「あるけど使っていない」と区別が付かない（docs/16 §5.2）
        let mut m = axis_fixture();
        m.cpu = CapacityAxis::Absent {
            reason: "決まるのはLCUです".into(),
        };
        let lines = capacity_lines(&PerfModel::Axis(m));
        assert!(
            lines.contains(&CapacityLine::Absent {
                label: "cpu",
                reason: "決まるのはLCUです".into()
            }),
            "理由が出ていない: {lines:?}"
        );
        // 値の行と入れ替わっていないこと
        assert!(
            !lines
                .iter()
                .any(|l| matches!(l, CapacityLine::Present { label, .. } if *label == "cpu")),
            "無い軸に値が出ている: {lines:?}"
        );
    }

    #[test]
    fn memory_is_shown_but_marked_as_not_used_for_deriving_rps() {
        // docs/16 §3.2。出すが「使わない」と言う
        let lines = capacity_lines(&PerfModel::Axis(axis_fixture()));
        assert!(
            lines
                .iter()
                .any(|l| matches!(l, CapacityLine::Present { label, .. } if *label == "mem")),
            "メモリ容量が出ていない: {lines:?}"
        );
        assert!(
            lines.contains(&CapacityLine::Note(
                "mem は貯める量です——rps の計算には使いません"
            )),
            "メモリの注記が無い: {lines:?}"
        );
    }

    #[test]
    fn an_approximate_capacity_is_marked_as_approximate() {
        // 実額と近似を見分けられる状態を保つ（料金側と同じ規律）
        let mut m = axis_fixture();
        m.net = CapacityAxis::Present(sim_core::CapacityFact {
            value: 1.0,
            unit: sim_core::CapacityUnit::BytesPerSec,
            source_ref: "catalog-provenance.md#x".into(),
            fidelity: sim_core::Fidelity::Approximate,
            note: "実測値が公開されていないため概算".into(),
        });
        let lines = capacity_lines(&PerfModel::Axis(m));
        assert!(
            lines.contains(&CapacityLine::Present {
                label: "net",
                value: 1.0,
                unit: "B/s",
                approx: true
            }),
            "近似の印が付いていない: {lines:?}"
        );
    }

    #[test]
    fn a_role_specific_model_uses_its_own_block_and_no_cpu_axis() {
        // ALBにvCPUの行を出さない（docs/16 §3.1・§5.1-6）
        let lines = capacity_lines(&PerfModel::ServiceManaged(sim_core::ServiceManagedScale {
            reason: "AWSがスケールを管理（LCUは課金の単位で性能上限ではない）".into(),
        }));
        // 数値の行が1本も出ないこと——LCU を容量として出すと課金モデルと重複し、
        // 実物に無い「1 LCU で詰まる」上限を作る
        assert!(
            !lines
                .iter()
                .any(|l| matches!(l, CapacityLine::Present { .. })),
            "サービス管理スケールなのに容量の数値が出ている: {lines:?}"
        );
        assert!(
            lines.contains(&CapacityLine::Absent {
                label: "決まった上限",
                reason: "AWSがスケールを管理（LCUは課金の単位で性能上限ではない）".into()
            }),
            "上限が無い理由が出ていない: {lines:?}"
        );
        for forbidden in ["cpu", "disk io", "mem"] {
            assert!(
                !lines.iter().any(|l| matches!(
                    l,
                    CapacityLine::Present { label, .. } | CapacityLine::Absent { label, .. }
                        if *label == forbidden
                )),
                "ALBに {forbidden} の行が出ている: {lines:?}"
            );
        }
    }

    #[test]
    fn the_cache_block_does_not_show_a_hit_ratio_as_if_it_were_a_capacity() {
        // hit 率は振る舞いのパラメータで出典を持たない。容量欄に混ぜない
        let lines = capacity_lines(&PerfModel::Cache(sim_core::CacheModel {
            hit: sim_core::CacheHitSource::Legacy(sim_core::LegacyCacheHitRatio { hit_ratio: 0.6 }),
            edge_transfer: cap(1.0, sim_core::CapacityUnit::BytesPerSec),
        }));
        assert!(
            !lines.iter().any(|l| matches!(
                l,
                CapacityLine::Present { label, .. } if label.contains("hit")
            )),
            "hit率が容量として出ている: {lines:?}"
        );
        assert!(
            lines.iter().any(|l| matches!(
                l,
                CapacityLine::Present { label, .. } if *label == "エッジの転送"
            )),
            "陽性対照: 容量の行は出ていること: {lines:?}"
        );
    }

    #[test]
    fn the_queue_retention_is_rendered_with_its_unit_and_approximation_mark() {
        // 裸の f64 を実値扱いで出さない
        let mut r = fact_of(5760.0, sim_core::CapacityUnit::Minutes);
        r.fidelity = sim_core::Fidelity::Approximate;
        r.note = "リージョンにより上限が違うため代表値".into();
        let lines = capacity_lines(&PerfModel::Queue(sim_core::QueueQuota {
            throughput: cap(3000.0, sim_core::CapacityUnit::MessagesPerSec),
            retention: r,
        }));
        assert!(
            lines.contains(&CapacityLine::Present {
                label: "ためておける期間",
                value: 5760.0,
                unit: "min",
                approx: true
            }),
            "保持期間が単位・近似の印つきで出ていない: {lines:?}"
        );
    }

    #[test]
    fn each_role_specific_model_has_its_own_header() {
        // 見出しが同じだと画面上でどのモデルを見ているのか分からない
        let headers: Vec<&'static str> = [
            PerfModel::Cache(sim_core::CacheModel {
                hit: sim_core::CacheHitSource::Legacy(sim_core::LegacyCacheHitRatio {
                    hit_ratio: 0.6,
                }),
                edge_transfer: cap(1.0, sim_core::CapacityUnit::BytesPerSec),
            }),
            PerfModel::Queue(sim_core::QueueQuota {
                throughput: cap(3000.0, sim_core::CapacityUnit::MessagesPerSec),
                retention: fact_of(5760.0, sim_core::CapacityUnit::Minutes),
            }),
            PerfModel::Storage(sim_core::StorageRequestModel {
                get: cap(5500.0, sim_core::CapacityUnit::RequestsPerSec),
                put: cap(3500.0, sim_core::CapacityUnit::RequestsPerSec),
            }),
        ]
        .iter()
        .map(|m| match capacity_lines(m).first() {
            Some(CapacityLine::Header(h)) => *h,
            other => panic!("先頭が見出しでない: {other:?}"),
        })
        .collect();
        let mut uniq = headers.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), headers.len(), "見出しが重複: {headers:?}");
    }

    #[test]
    fn large_and_fractional_capacities_are_both_readable() {
        assert_eq!(trim_num(625_000_000.0), "625000000");
        assert_eq!(trim_num(0.5), "0.5");
        assert_eq!(trim_num(1024.0), "1024");
    }
}
