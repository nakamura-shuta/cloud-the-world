//! 囲いの矩形を決める（docs/28 §2.1.1・§2.1.3）。
//!
//! - 矩形は表示用で、所属は正本が決める（§2.1.2）。ここは「正本の所属」と「いまの配置」から
//!   矩形を作るだけで、逆向きには流れない——矩形で所属を決めると、囲いを動かすだけで正本が書き換わる。
//! - 大きさは建物の数ではなく外接矩形＋余白で決める（§2.1.3）——数で決めると、1つ足すたびに
//!   矩形が組み直されて中の建物が動いて見える。
//! - 保存しない。毎回導出する（表示専用の矩形に保存上の事実を持たせない）。

use std::collections::BTreeMap;

use iac_core::cfn::LogicalId;
use iac_core::enclosure::{Enclosure, EnclosureKind};

/// マス単位の矩形（両端を含む）。
///
/// 画面座標ではない（描く側が `cell_to_world` を通す）。建物の位置も余白もマスで数える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRect {
    pub min: (i32, i32),
    pub max: (i32, i32),
}

impl CellRect {
    /// 1マスだけの矩形。
    pub fn cell(at: (i32, i32)) -> Self {
        Self { min: at, max: at }
    }

    /// この点を含むまで広げる（縮まない。外接矩形を積むための操作）。
    pub fn include(&mut self, at: (i32, i32)) {
        self.min = (self.min.0.min(at.0), self.min.1.min(at.1));
        self.max = (self.max.0.max(at.0), self.max.1.max(at.1));
    }

    /// 相手を含むまで広げる。
    fn union(&mut self, other: &Self) {
        self.include(other.min);
        self.include(other.max);
    }

    /// 四方へ `n` マスぶん広げる。
    pub fn grown(self, n: i32) -> Self {
        Self {
            min: (self.min.0 - n, self.min.1 - n),
            max: (self.max.0 + n, self.max.1 + n),
        }
    }

    /// `from` のマスが `to` へ来るだけ、ずらす
    pub fn moved(self, from: (i32, i32), to: (i32, i32)) -> Self {
        let there = |c: (i32, i32)| (c.0 + to.0 - from.0, c.1 + to.1 - from.1);
        Self {
            min: there(self.min),
            max: there(self.max),
        }
    }

    pub fn contains(&self, at: (i32, i32)) -> bool {
        (self.min.0..=self.max.0).contains(&at.0) && (self.min.1..=self.max.1).contains(&at.1)
    }
}

/// Subnet の矩形は建物から1マス外（§2.1.3）。0だと建物の縁と線が重なって読めない。
///
/// 以下の余白・間隔は、取り込みの整列（`iac::build::seat_groups`）と空き席の側
/// （`play::rendering::enclosures`）も同じ値を読む——写すと、変えたときに片方だけ古い幅で残る。
pub const SUBNET_PAD: i32 = 1;

/// VPC の矩形は Subnet からさらに1マス外（2段の入れ子が見分けられる幅）。
pub const VPC_PAD: i32 = 1;

/// 違う VPC どうしを離す幅。重ならないだけでは足りない——隣り合うと、アイソ投影では
/// 菱形の破線が交差して重なって見え、どちらの中か読めない。
pub const VPC_GAP: i32 = 1;

/// 同じ VPC の中の Subnet どうしを離す幅。辺を共有すると、2つの枠が1つの枠の仕切りに見える
/// （§4.5）。色ではなく空間で分ける——色分けは Subnet が増えるほど割り当ての規則が要り、
/// 線種の表現（VPC＝破線／Subnet＝実線・§4.7）とも噛み合わない。
///
/// 2マスにしてある（docs/52）——RDS を「VPC の中・Subnet の外」へ置けるので、あいだは
/// 見分ける隙間ではなく置く場所でもある（1マスだと落としにくい）。`VPC_GAP` は広げない
/// （VPC の外は `Loose` で、置く場所ではない）。
///
/// 代償: 囲いが大きくなり、詰まったテンプレートが早めに断られる（`BuildError::BoardTooSmall`）。
/// 断る側の試験（盤 16×9）は、この幅で組めるところまで薄くしてある。
pub const SUBNET_GAP: i32 = 2;

/// 建物の居ない Subnet の大きさ（1マスから広げる幅。3×3マスになる）。
///
/// 0 にしない——線だけになって「空の囲いが在る」ことが読めない。
const EMPTY_SUBNET: i32 = 1;

/// 囲い1つと、その矩形。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedEnclosure {
    pub id: LogicalId,
    pub kind: EnclosureKind,
    pub rect: CellRect,
}

/// マスの並びの外接矩形（空なら `None`）。
pub(crate) fn bounding_box(cells: &[(i32, i32)]) -> Option<CellRect> {
    let (first, rest) = cells.split_first()?;
    let mut r = CellRect::cell(*first);
    for c in rest {
        r.include(*c);
    }
    Some(r)
}

/// 中身が1つも映っていない Subnet か（＝自分で席を訊く側）。
///
/// `layout` と [`empty_slot_order`] が同じ1本を読む——写すと、席を訊く顔ぶれと配る顔ぶれがずれる。
fn subnet_needs_seat(e: &Enclosure, member_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>) -> bool {
    e.kind == EnclosureKind::Subnet && member_cells.get(&e.id).is_none_or(|cells| cells.is_empty())
}

/// 囲うものが1つも無い VPC か（＝自分で席を訊く側）。
///
/// 「中身のある Subnet を持たない」ではない——空の Subnet を1つでも持てば矩形はその子から
/// 決まるので、席を訊かない。取り違えると、別の囲いのために選ばれた席に座る。
fn vpc_needs_seat(
    e: &Enclosure,
    enclosures: &[Enclosure],
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
) -> bool {
    e.kind == EnclosureKind::Vpc
        && !enclosures
            .iter()
            .any(|c| c.kind == EnclosureKind::Subnet && c.parent.as_ref() == Some(&e.id))
        && vpc_cells.get(&e.id).is_none_or(|cells| cells.is_empty())
}

/// [`layout`] が空き席を訊く囲いを、訊く順に返す（純関数）。
///
/// 席を探す側（`play::rendering::enclosures`）が使う。条件は `layout` と同じ
/// [`subnet_needs_seat`] / [`vpc_needs_seat`] を読む。
pub(crate) fn empty_slot_order<'a>(
    enclosures: &'a [Enclosure],
    member_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
) -> Vec<&'a Enclosure> {
    let mut out: Vec<&Enclosure> = enclosures
        .iter()
        .filter(|e| subnet_needs_seat(e, member_cells))
        .collect();
    out.extend(
        enclosures
            .iter()
            .filter(|e| vpc_needs_seat(e, enclosures, vpc_cells)),
    );
    out
}

/// 囲いの矩形を全部決める（純関数・§2.1.3）。
///
/// `member_cells` は「その Subnet に属する建物のいまのマス」で、呼び側が正本の所属
/// （`iac_core::enclosure::subnet_of`）から作る。ここで所属を決め直さない。
///
/// `empty_seat` は中身の無い囲いの置き場所。番号ではなく囲いそのもので訊く——番号だと
/// 訊く順と配る順の一致が暗黙の約束になり、ずれると別の囲いの席が使われる。
///
/// 並びは `enclosures` の順のまま——変わると、重なった囲いの前後が入れ替わって画面が踊る。
pub fn layout(
    enclosures: &[Enclosure],
    member_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    vpc_cells: &BTreeMap<LogicalId, Vec<(i32, i32)>>,
    empty_seat: impl Fn(&Enclosure) -> (i32, i32),
) -> Vec<PlacedEnclosure> {
    // --- Subnet: 中身の外接矩形＋余白 ---
    let mut subnets: BTreeMap<LogicalId, CellRect> = BTreeMap::new();
    for e in enclosures
        .iter()
        .filter(|e| e.kind == EnclosureKind::Subnet)
    {
        let rect = if subnet_needs_seat(e, member_cells) {
            // 空の Subnet も出す（§2.1.3）——出さないと「作ったのに画面に無い」になる
            CellRect::cell(empty_seat(e)).grown(EMPTY_SUBNET)
        } else {
            bounding_box(member_cells.get(&e.id).map(Vec::as_slice).unwrap_or(&[]))
                // ここへは中身が在るときしか来ないが、落とさない（描画中の panic は画面ごと消える）
                .unwrap_or_else(|| CellRect::cell(empty_seat(e)))
                .grown(SUBNET_PAD)
        };
        subnets.insert(e.id.clone(), rect);
    }

    // --- VPC: 配下 Subnet の外接矩形＋余白 ---
    let mut out = Vec::with_capacity(enclosures.len());
    for e in enclosures {
        let rect = match e.kind {
            EnclosureKind::Subnet => subnets[&e.id],
            EnclosureKind::Vpc => {
                let mut acc: Option<CellRect> = None;
                for child in enclosures
                    .iter()
                    .filter(|c| c.kind == EnclosureKind::Subnet && c.parent.as_ref() == Some(&e.id))
                {
                    let r = subnets[&child.id];
                    match &mut acc {
                        Some(a) => a.union(&r),
                        None => acc = Some(r),
                    }
                }
                // Subnet に属さない中身も囲う（docs/28 §4.8）——ALB のように `Subnets`（配列）で
                // 持つものはどの Subnet の中身でもないが、その VPC には居る
                for at in vpc_cells.get(&e.id).map(Vec::as_slice).unwrap_or(&[]) {
                    match &mut acc {
                        Some(a) => a.include(*at),
                        None => acc = Some(CellRect::cell(*at)),
                    }
                }
                match acc {
                    Some(a) => a.grown(VPC_PAD),
                    // Subnet の無い VPC も出す（実際に在りうる形）。ここへ来る条件は
                    // [`vpc_needs_seat`] と同じ
                    None => CellRect::cell(empty_seat(e)).grown(EMPTY_SUBNET + VPC_PAD),
                }
            }
        };
        out.push(PlacedEnclosure {
            id: e.id.clone(),
            kind: e.kind,
            rect,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 空き席は囲いごとに離して返す（席が足りているときの形）。
    fn slot(e: &Enclosure) -> (i32, i32) {
        // 名前の頭文字で散らす——中身が同じなら同じ席であればよい
        (
            (e.id.as_str().as_bytes()[0] as i32 % 4) * 5,
            (e.id.as_str().len() as i32 % 3) * 5,
        )
    }

    fn vpc(name: &str) -> Enclosure {
        Enclosure {
            id: id(name),
            kind: EnclosureKind::Vpc,
            parent: None,
        }
    }

    fn subnet(name: &str, parent: Option<&str>) -> Enclosure {
        Enclosure {
            id: id(name),
            kind: EnclosureKind::Subnet,
            parent: parent.map(id),
        }
    }

    /// Subnet は中身の外接矩形＋余白（§2.1.3）。
    #[test]
    fn a_subnet_wraps_the_buildings_that_belong_to_it() {
        let e = [vpc("V"), subnet("S", Some("V"))];
        let members = [(id("S"), vec![(3, 3), (5, 4)])].into_iter().collect();
        let got = layout(&e, &members, &BTreeMap::new(), slot);
        let s = got.iter().find(|p| p.id == id("S")).unwrap();
        assert_eq!(
            s.rect,
            CellRect {
                min: (2, 2),
                max: (6, 5)
            },
            "外接矩形＋余白1マスになっていない"
        );
    }

    /// 建物を足しても、矩形は必要な方向へ広がるだけ（§2.1.3）。
    #[test]
    fn adding_a_building_only_grows_the_rect_in_the_direction_it_needs() {
        let e = [vpc("V"), subnet("S", Some("V"))];
        let before: BTreeMap<_, _> = [(id("S"), vec![(3, 3)])].into_iter().collect();
        let after: BTreeMap<_, _> = [(id("S"), vec![(3, 3), (7, 3)])].into_iter().collect();

        let a = layout(&e, &before, &BTreeMap::new(), slot);
        let b = layout(&e, &after, &BTreeMap::new(), slot);
        let (ra, rb) = (
            a.iter().find(|p| p.id == id("S")).unwrap().rect,
            b.iter().find(|p| p.id == id("S")).unwrap().rect,
        );
        // 右へだけ広がる
        assert_eq!(ra.min, rb.min, "足した向きと逆へも動いている");
        assert_eq!(ra.max.1, rb.max.1, "縦へも動いている");
        assert!(rb.max.0 > ra.max.0, "右へ広がっていない");
        assert!(rb.contains((3, 3)));
    }

    /// VPC は配下 Subnet の外接矩形＋余白。
    #[test]
    fn a_vpc_wraps_its_subnets() {
        let e = [vpc("V"), subnet("A", Some("V")), subnet("B", Some("V"))];
        let members = [(id("A"), vec![(2, 2)]), (id("B"), vec![(8, 6)])]
            .into_iter()
            .collect();
        let got = layout(&e, &members, &BTreeMap::new(), slot);
        let v = got.iter().find(|p| p.id == id("V")).unwrap();
        // A は (1,1)-(3,3)、B は (7,5)-(9,7) → 外接は (1,1)-(9,7)、＋余白1
        assert_eq!(
            v.rect,
            CellRect {
                min: (0, 0),
                max: (10, 8)
            }
        );
        for child in [id("A"), id("B")] {
            let c = got.iter().find(|p| p.id == child).unwrap().rect;
            assert!(
                v.rect.contains(c.min) && v.rect.contains(c.max),
                "子がはみ出す"
            );
        }
    }

    /// 空の Subnet も出す（§2.1.3）。席は呼び側が決めたところ。
    #[test]
    fn an_empty_subnet_still_gets_a_rect_at_a_predictable_place() {
        let e = [vpc("V"), subnet("Empty", Some("V"))];
        let got = layout(&e, &BTreeMap::new(), &BTreeMap::new(), |_| (7, 5));
        let s = got.iter().find(|p| p.id == id("Empty")).unwrap();
        assert_eq!(s.rect, CellRect::cell((7, 5)).grown(EMPTY_SUBNET));
        // 同じ入力なら同じ場所（毎回導出しても踊らない）
        assert_eq!(
            layout(&e, &BTreeMap::new(), &BTreeMap::new(), |_| (7, 5)),
            got
        );
    }

    /// 席は囲いそのもので訊く——空の Subnet を持つ VPC（席は訊かない）を席の列に混ぜない。
    #[test]
    fn a_seat_is_asked_for_by_the_enclosure_itself_not_by_a_running_number() {
        // VpcA は空の SubnetA を持つ（席は子から決まる）／VpcB は Subnet を持たない
        let e = [vpc("VpcA"), vpc("VpcB"), subnet("SubnetA", Some("VpcA"))];
        let order: Vec<&str> = empty_slot_order(&e, &BTreeMap::new(), &BTreeMap::new())
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(
            order,
            vec!["SubnetA", "VpcB"],
            "席を訊く顔ぶれが違う（VpcA は子の矩形から決まるので訊かない）"
        );
        // 配られた席がそのまま使われる（誰かの席を横取りしない）
        let seats = |x: &Enclosure| match x.id.as_str() {
            "SubnetA" => (3, 3),
            _ => (20, 10),
        };
        let got = layout(&e, &BTreeMap::new(), &BTreeMap::new(), seats);
        let rect = |name: &str| got.iter().find(|p| p.id == id(name)).unwrap().rect;
        assert_eq!(rect("SubnetA"), CellRect::cell((3, 3)).grown(EMPTY_SUBNET));
        assert_eq!(rect("VpcA"), rect("SubnetA").grown(VPC_PAD));
        assert_eq!(
            rect("VpcB"),
            CellRect::cell((20, 10)).grown(EMPTY_SUBNET + VPC_PAD)
        );
    }

    /// Subnet の無い VPC も出す。
    #[test]
    fn a_vpc_without_subnets_is_still_drawn() {
        let e = [vpc("V")];
        let got = layout(&e, &BTreeMap::new(), &BTreeMap::new(), slot);
        assert_eq!(got.len(), 1);
        assert!(
            got[0].rect.max.0 > got[0].rect.min.0,
            "面積の無い矩形になっている（線だけで読めない）"
        );
    }

    /// 並びは入力のまま。
    #[test]
    fn the_order_follows_the_input() {
        let e = [vpc("V"), subnet("A", Some("V")), subnet("B", Some("V"))];
        let got = layout(&e, &BTreeMap::new(), &BTreeMap::new(), slot);
        assert_eq!(
            got.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
            vec![id("V"), id("A"), id("B")]
        );
    }
}
