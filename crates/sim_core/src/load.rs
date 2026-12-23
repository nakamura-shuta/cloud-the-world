//! 盤面へ入ってくる量に掛ける倍率（docs/66 の決めること9・14c 段1-B）。
//!
//! # 1種類しか持たない
//!
//! 「一定」「スパイク」を別の腕にしない——どれも段階カーブで表せる（2026-09-04 利用者指摘）:
//!
//! | 一定 | 点が無い（＝ずっと ×1.0） |
//! |---|---|
//! | スパイク | 2点——`(from, ×N)` と `(to, ×1.0)` |
//! | 段階 | 点を並べる |
//!
//! 3つの形は画面の入力方式であって、シムの腕ではない。腕を増やすと `at` の意味が腕ごとに散る。
//!
//! # 需要カーブとは補間規則が違う
//!
//! [`crate::Mission::demand_at`] は折れ線だが、こちらは階段——意図して違える。倍率は
//! 「いま何倍か」であり、途中の中間値には意味が無い。なだらかに変えたければ点を細かく置く。

/// 時刻ごとの倍率（階段）。
///
/// | 最初の点より前 | ×1.0 |
/// |---|---|
/// | 点から次の点まで | その点の値（補間しない） |
/// | 最後の点より後 | その点の値がそのまま続く（尻切れにしない） |
///
/// スパイクは `(from, ×N)` と `(to, ×1.0)` の2点で表す（半開区間 `[from, to)`。
/// ジョブの [`crate::Schedule::Window`] と同じ切り方）。
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct LoadScale {
    /// 時刻（分）→ 倍率。時刻の昇順（[`LoadScale::new`] が並べ替える）。空なら、ずっと ×1.0。
    points: Vec<(u32, f64)>,
}

/// 倍率として使えない値。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadScaleError {
    /// 有限でないか、負である
    NotAFactor,
}

impl LoadScale {
    /// 点から作る。時刻の昇順へ並べ替える（呼び側に順序を課さない）。
    ///
    /// 有限かつ 0 以上でなければ作らせない——丸めない（直すのは値を作った側・
    /// [`crate::TrafficSource::is_valid`] と同じ規律）。同じ時刻に2つ置いたら、後から渡したほうが
    /// 勝つ（安定な並べ替え）。
    pub fn new(mut points: Vec<(u32, f64)>) -> Result<Self, LoadScaleError> {
        points.sort_by_key(|(t, _)| *t);
        let candidate = Self { points };
        // 判定は [`LoadScale::bad_point`] ただ1本——ここで条件を書き直すとセーブを読む側と規則がずれる
        if candidate.bad_point().is_some() {
            return Err(LoadScaleError::NotAFactor);
        }
        Ok(candidate)
    }

    /// 値として壊れている点（有限でないか、負）。規則はここだけに書く。
    ///
    /// [`LoadScale::new`] を通らない道がある——serde は欄を直に埋めるので、手で書き換えたセーブ
    /// からは壊れた値が入りうる。読む側がこれで見て拒む（`crate::TokenUsage::is_valid` と同じ規律）。
    pub fn bad_point(&self) -> Option<(u32, f64)> {
        self.points
            .iter()
            .find(|(_, x)| !x.is_finite() || *x < 0.0)
            .copied()
    }

    /// ずっと ×1.0。
    pub fn none() -> Self {
        Self { points: Vec::new() }
    }

    /// 窓の間だけ ×`factor`（半開区間 `[from_min, to_min)`）。入力の便宜で、器は段階カーブのまま。
    /// `from >= to` なら何も起きない（空の窓）。
    pub fn spike(from_min: u32, to_min: u32, factor: f64) -> Result<Self, LoadScaleError> {
        if from_min >= to_min {
            return Self::new(Vec::new());
        }
        Self::new(vec![(from_min, factor), (to_min, 1.0)])
    }

    /// その時刻の倍率。
    pub fn at(&self, t_min: u32) -> f64 {
        let mut current = 1.0;
        for (t, x) in &self.points {
            if *t > t_min {
                break;
            }
            current = *x;
        }
        current
    }

    /// 掛ける。
    ///
    /// ×1.0 のときは乗算しない——既存の結果をビット単位で維持する（IEEE 754 では `x * 1.0` が
    /// 厳密に `x` だが、暗黙に頼らず分岐で明示する・2026-09-04 利用者指摘）。
    ///
    /// 掛ける場所は呼び側が決める——合計にだけ掛けると、画面の数字だけ増えて実際の負荷が
    /// 増えない（docs/66 の決めること9）。
    pub fn apply(&self, t_min: u32, value: f64) -> f64 {
        let x = self.at(t_min);
        if x == 1.0 { value } else { value * x }
    }

    /// 一度も倍率が掛からないか。画面が「効いていない」と言うために使う。
    pub fn is_identity(&self) -> bool {
        self.points.iter().all(|(_, x)| *x == 1.0)
    }

    /// 並べた点（時刻の昇順）。画面が絵にするために読む。
    pub fn points(&self) -> &[(u32, f64)] {
        &self.points
    }

    /// いちばん大きい倍率。絵の天井を決めるために読む。
    ///
    /// 最初の点より前の ×1.0 も数に入れる——数えないと、途中から始まる倍率カーブで始まる前の
    /// バーが天井を突き抜ける。点が `0` 分から始まるなら、その ×1.0 は存在しないので数えない。
    pub fn max_factor(&self) -> f64 {
        let has_a_plain_start = self.points.first().is_none_or(|(t, _)| *t > 0);
        let start = if has_a_plain_start {
            1.0
        } else {
            f64::NEG_INFINITY
        };
        self.points.iter().map(|(_, x)| *x).fold(start, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_points_means_always_one() {
        let s = LoadScale::none();
        assert_eq!(s.at(0), 1.0);
        assert_eq!(s.at(9999), 1.0);
        assert!(s.is_identity());
    }

    #[test]
    fn a_point_holds_until_the_next_one() {
        // 折れ線ではなく階段
        let s = LoadScale::new(vec![(10, 2.0), (20, 5.0)]).unwrap();
        assert_eq!(s.at(9), 1.0, "最初の点より前は ×1.0");
        assert_eq!(s.at(10), 2.0);
        assert_eq!(s.at(15), 2.0, "途中を補間しない");
        assert_eq!(s.at(19), 2.0);
        assert_eq!(s.at(20), 5.0);
        // 尻切れにしない
        assert_eq!(s.at(9999), 5.0, "最後の点はそのまま続く");
    }

    #[test]
    fn a_spike_is_two_points_and_a_half_open_window() {
        let s = LoadScale::spike(40, 80, 5.0).unwrap();
        assert_eq!(s.at(39), 1.0);
        assert_eq!(s.at(40), 5.0, "窓の始まりは含む");
        assert_eq!(s.at(79), 5.0);
        assert_eq!(s.at(80), 1.0, "窓の終わりは含まない（半開区間）");
        assert_eq!(s.at(999), 1.0);
    }

    #[test]
    fn an_empty_window_does_nothing() {
        assert!(LoadScale::spike(40, 40, 5.0).unwrap().is_identity());
        assert!(LoadScale::spike(80, 40, 5.0).unwrap().is_identity());
    }

    #[test]
    fn the_points_are_sorted_by_time() {
        // 呼び側に順序を課さない
        let s = LoadScale::new(vec![(20, 5.0), (10, 2.0)]).unwrap();
        assert_eq!(s.at(15), 2.0);
        assert_eq!(s.at(25), 5.0);
    }

    #[test]
    fn a_factor_must_be_finite_and_not_negative() {
        // 丸めない——直すのは値を作った側
        assert_eq!(
            LoadScale::new(vec![(0, f64::NAN)]),
            Err(LoadScaleError::NotAFactor)
        );
        assert_eq!(
            LoadScale::new(vec![(0, f64::INFINITY)]),
            Err(LoadScaleError::NotAFactor)
        );
        assert_eq!(
            LoadScale::new(vec![(0, -1.0)]),
            Err(LoadScaleError::NotAFactor)
        );
        // 0 は使ってよい——「止める」という意味がある
        assert!(LoadScale::new(vec![(0, 0.0)]).is_ok());
    }

    #[test]
    fn a_deserialised_curve_can_be_checked_after_the_fact() {
        // serde は [`LoadScale::new`] を通らない——欄を直に埋める。
        // 読む側が `bad_point` で見て拒めることを、ここで固定する。
        let broken: LoadScale = ron::from_str("(points: [(10, -3.0)])").expect("形としては読める");
        assert_eq!(broken.bad_point(), Some((10, -3.0)));
        // 正しい値なら何も返さない
        assert_eq!(LoadScale::spike(10, 20, 5.0).unwrap().bad_point(), None);
        assert_eq!(LoadScale::none().bad_point(), None);
    }

    #[test]
    fn the_biggest_factor_counts_the_plain_start() {
        // 点が無ければ ×1.0
        assert_eq!(LoadScale::none().max_factor(), 1.0);
        // 始まる前の ×1.0 を数える——数えないと 0.5 が天井になる
        assert_eq!(LoadScale::new(vec![(40, 0.5)]).unwrap().max_factor(), 1.0);
        // 0 分から始まるなら、その ×1.0 は存在しない
        assert_eq!(LoadScale::new(vec![(0, 0.5)]).unwrap().max_factor(), 0.5);
        assert_eq!(LoadScale::spike(40, 80, 5.0).unwrap().max_factor(), 5.0);
    }

    #[test]
    fn one_times_does_not_multiply() {
        // 既存の結果をビット単位で維持する——暗黙に頼らず分岐で明示する
        let s = LoadScale::none();
        for v in [0.1, 1.0 / 3.0, 1e-300, 1e300, 0.0] {
            assert_eq!(s.apply(0, v).to_bits(), v.to_bits(), "{v} が変わった");
        }
    }

    #[test]
    fn it_multiplies_inside_the_window() {
        let s = LoadScale::spike(0, 10, 3.0).unwrap();
        assert_eq!(s.apply(5, 100.0), 300.0);
        assert_eq!(s.apply(10, 100.0), 100.0);
    }
}
