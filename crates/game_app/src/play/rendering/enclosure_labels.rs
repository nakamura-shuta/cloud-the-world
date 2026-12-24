//! 囲いのラベルをどこへ出すか（docs/28 §4.6）。
//!
//! - VPC は上辺の外、Subnet は下辺の外に出す——同じ角に出すと、盤面の縁で切り詰められた
//!   矩形どうしが角を共有して字が重なる。
//! - 重なりは画面座標の矩形どうしで判定する——長い `LogicalId` は横に伸びるので、点が離れていても重なる。
//! - 重なったら決まった向き（VPC は上、Subnet は下）へ1行ずつずらす。同じ入力なら同じ場所
//!   ——揺れると毎フレーム字が飛び回る。

use iac_core::cfn::LogicalId;
use iac_core::enclosure::EnclosureKind;

/// 画面座標の矩形（egui の `Rect` を持ち込まずに試せるようにしてある）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenRect {
    pub min: (f32, f32),
    pub max: (f32, f32),
}

impl ScreenRect {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.min.0 < other.max.0
            && other.min.0 < self.max.0
            && self.min.1 < other.max.1
            && other.min.1 < self.max.1
    }
}

/// ラベル1つぶんの入力。
#[derive(Debug, Clone)]
pub struct Label {
    pub id: LogicalId,
    pub kind: EnclosureKind,
    /// 矩形の上辺の中央（画面座標）。VPC はここへ出す
    pub top: (f32, f32),
    /// 矩形の下辺の中央（画面座標）。Subnet はここへ出す
    pub bottom: (f32, f32),
    /// 出す字（`VPC Vpc` など）
    pub text: String,
}

/// 置き場所が決まったラベル。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLabel {
    pub id: LogicalId,
    pub text: String,
    /// 字の左下（画面座標）。egui の `Align2::LEFT_BOTTOM` に合わせてある
    pub at: (f32, f32),
    pub rect: ScreenRect,
}

impl PlacedLabel {
    /// 枠と一緒に運ばれているぶんだけ動かす（docs/72 §13.1）。
    ///
    /// 置き場所を決めた後に足す——運ぶ先で [`place`] すると、通り道の名札が次々に逃げる。
    pub fn moved(mut self, by: (f32, f32)) -> Self {
        for at in [&mut self.at, &mut self.rect.min, &mut self.rect.max] {
            *at = (at.0 + by.0, at.1 + by.1);
        }
        self
    }
}

/// 字の高さ（`FontId::proportional(11.0)` に合わせた見積り）。
pub const LINE_H: f32 = 13.0;

/// 重なったときにずらす量。1行ぶん——半端にずらすと字が食い違って読めない。
const STEP: f32 = LINE_H;

/// 逃がす回数の上限。無いと、狭い盤面で画面の外まで飛んでいく。
const MAX_STEPS: usize = 8;

/// `taken` のどれにも重ならなくなるまで、`dir`（上なら -1・下なら 1）へ1行ずつずらす（純関数）。
/// [`MAX_STEPS`] 回で諦める。入口の印（`entrance_marks`）も同じ決まりでよける。
pub fn clear_of(mut rect: ScreenRect, taken: &[ScreenRect], dir: f32) -> ScreenRect {
    for _ in 0..MAX_STEPS {
        // 矩形で見る（点だと、横に長い字を見落とす）
        if !taken.iter().any(|t| t.overlaps(&rect)) {
            break;
        }
        rect.min.1 += dir * STEP;
        rect.max.1 += dir * STEP;
    }
    rect
}

/// ラベルの置き場所を決める（純関数）。
///
/// `width_of` は字の画面上の幅。本番は egui の実測、試験は実測より広い見積りを渡す。
///
/// 先に来たものが優先で、後のものがずれる——順が揺れると置き場所も揺れるので、
/// 呼び側は安定した順（`(kind, id)`）で渡すこと。
pub fn place(labels: &[Label], width_of: impl Fn(&str) -> f32) -> Vec<PlacedLabel> {
    let mut out: Vec<PlacedLabel> = Vec::with_capacity(labels.len());
    let mut taken: Vec<ScreenRect> = Vec::with_capacity(labels.len());
    for l in labels {
        let w = width_of(&l.text);
        // VPC は上辺、Subnet は下辺（§4.6）——同じ辺だと入れ子の親子が近づいて重なる
        let (anchor, dir) = match l.kind {
            EnclosureKind::Vpc => (l.top, -1.0),
            EnclosureKind::Subnet => (l.bottom, 1.0),
        };
        // 字は矩形の中心に対して中央揃え
        let left = anchor.0 - w / 2.0;
        let baseline = anchor.1 + dir * 2.0;
        let wanted = ScreenRect {
            min: (left, baseline - LINE_H),
            max: (left + w, baseline),
        };
        // すでに置いたものと重ならないこと
        let rect = clear_of(wanted, &taken, dir);
        taken.push(rect);
        out.push(PlacedLabel {
            id: l.id.clone(),
            text: l.text.clone(),
            at: (rect.min.0, rect.max.1),
            rect,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 名札の字幅の見積り（`ui::theme::wide_guess`。実測より広く見る）
    fn wide_guess(text: &str) -> f32 {
        crate::play::ui::theme::wide_guess(text, crate::play::ui::theme::BOARD_LABEL_HALF_WIDTH_PX)
    }

    /// 試験は `place` の返した矩形を信じず、字と置き場所から組み直す——返り値の `rect` で
    /// 比べると、`place` が幅を無視したとき試験も同じ細い矩形で通ってしまう。
    pub fn rect_of(p: &PlacedLabel) -> ScreenRect {
        let w = wide_guess(&p.text);
        ScreenRect {
            min: (p.at.0, p.at.1 - LINE_H),
            max: (p.at.0 + w, p.at.1),
        }
    }

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn label(name: &str, kind: EnclosureKind, at: (f32, f32)) -> Label {
        Label {
            id: id(name),
            kind,
            top: at,
            bottom: (at.0, at.1 + 40.0),
            text: format!(
                "{} {name}",
                match kind {
                    EnclosureKind::Vpc => "VPC",
                    EnclosureKind::Subnet => "Subnet",
                }
            ),
        }
    }

    /// VPC は上辺、Subnet は下辺（§4.6）。
    #[test]
    fn a_vpc_goes_above_and_a_subnet_below() {
        let ls = [
            label("V", EnclosureKind::Vpc, (100.0, 200.0)),
            label("S", EnclosureKind::Subnet, (100.0, 200.0)),
        ];
        let got = place(&ls, wide_guess);
        let v = &got[0];
        let s = &got[1];
        assert!(v.at.1 <= 200.0, "VPC が上辺に出ていない: {:?}", v.at);
        assert!(s.at.1 >= 240.0, "Subnet が下辺に出ていない: {:?}", s.at);
    }

    /// 長い名前でも重ならない（アンカーの点が離れていても字は重なりうる）。
    #[test]
    fn long_names_do_not_overlap_even_when_their_anchors_are_apart() {
        let long = "VeryLongSubnetLogicalIdForPrivateTier";
        let ls = [
            label(long, EnclosureKind::Subnet, (100.0, 100.0)),
            label(long, EnclosureKind::Subnet, (160.0, 100.0)),
        ];
        let got = place(&ls, wide_guess);
        let (a, b) = (rect_of(&got[0]), rect_of(&got[1]));
        assert!(
            !a.overlaps(&b),
            "長い名前のラベルが重なっている: {a:?} / {b:?}"
        );
    }

    /// アンカーを共有するラベルも重ならない（§4.6。盤面の縁で切り詰められた矩形が角を共有する）。
    #[test]
    fn labels_that_share_an_anchor_are_pushed_apart() {
        let same = (50.0, 50.0);
        let ls = [
            label("A", EnclosureKind::Subnet, same),
            label("B", EnclosureKind::Subnet, same),
            label("C", EnclosureKind::Subnet, same),
        ];
        let got = place(&ls, wide_guess);
        for (i, a) in got.iter().enumerate() {
            for b in &got[i + 1..] {
                assert!(
                    !rect_of(a).overlaps(&rect_of(b)),
                    "同じアンカーのラベルが重なったまま: {:?} / {:?}",
                    a.at,
                    b.at
                );
            }
        }
    }

    /// 同じ入力なら同じ場所——揺れると毎フレーム字が飛び回る。
    #[test]
    fn the_same_input_always_lands_in_the_same_place() {
        let ls = [
            label("A", EnclosureKind::Vpc, (10.0, 10.0)),
            label("B", EnclosureKind::Subnet, (10.0, 10.0)),
            label("C", EnclosureKind::Subnet, (12.0, 10.0)),
        ];
        assert_eq!(place(&ls, wide_guess), place(&ls, wide_guess));
    }

    /// 見積りは実測より広い——狭いと、試験が通ったのに画面で重なる。
    #[test]
    fn the_guess_is_never_narrower_than_a_plain_measurement() {
        for s in ["VPC Vpc", "Subnet SubnetPublic", "VPC 東京"] {
            // 素朴な実測の下限（等幅6pxと見なす）より広いこと
            let naive = s.chars().count() as f32 * 6.0;
            assert!(
                wide_guess(s) >= naive,
                "{s} の見積りが狭い: {} < {naive}",
                wide_guess(s)
            );
        }
    }

    /// 逃がし続けて画面の外へ飛ばない（上限がある）。
    #[test]
    fn labels_stop_running_away_after_a_while() {
        let same = (0.0, 0.0);
        let many: Vec<Label> = (0..40)
            .map(|i| label(&format!("S{i}"), EnclosureKind::Subnet, same))
            .collect();
        let got = place(&many, wide_guess);
        let lowest = got.iter().map(|p| p.at.1).fold(f32::MIN, f32::max);
        assert!(
            lowest <= same.1 + 40.0 + (MAX_STEPS as f32 + 1.0) * STEP,
            "ラベルが画面の外まで逃げている: {lowest}"
        );
    }
}
