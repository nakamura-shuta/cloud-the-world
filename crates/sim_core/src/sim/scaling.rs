//! 4) Elastic 更新（docs/71 R5-9）。

use super::{Simulation, TickAcc, TickInputs, nodes};

impl Simulation {
    /// 4) Elastic 更新（観測後に ±scale_per_min ずつ。ラグが遊び・docs/71 R5-7）。
    pub(super) fn update_elastic(&mut self, inp: &TickInputs, acc: &TickAcc) {
        for info in inp.infos.iter().filter(|i| i.elastic.is_some()) {
            let e = info.elastic.as_ref().unwrap();
            let current = nodes::units_for(&inp.unit_state, info);
            let demand_share = acc
                .elastic_demand
                .iter()
                .find(|(id, _)| *id == info.id)
                .map(|(_, d)| *d)
                .unwrap_or(0.0);
            // スケール判断も軸対応の実効容量で行う。1ユニットの性能を直接使うと、
            // 軸を明示したノードで「容量はあるのに増えない」ズレが出る
            let desired = (demand_share / (nodes::unit_capacity(info).0 * e.target_util)).ceil();
            let desired = desired.clamp(e.min_units as f64, e.max_units as f64);
            let step = (desired - current).clamp(-(e.scale_per_min as f64), e.scale_per_min as f64);
            nodes::set_state(&mut self.elastic_units, info.id, current + step);
        }
    }
}
