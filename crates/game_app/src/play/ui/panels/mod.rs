//! 前面の窓と、パネルの中身（docs/42 段2）。
//!
//! `hud::ui` から同じ順序で呼ばれる普通の関数である。システムに割らない——egui のパネルは
//! 登録順に領域を取り（docs/28・`region_badge` の位置もその順序で決まる）、システムに割ると
//! 順序が Bevy 側の宣言へ移って、いまの並びが暗黙の前提のまま壊れる。
//! パネルは押された操作を返すだけで、設計は書かない（当てるのは
//! `play::project::hud_requests::apply_hud_requests`・docs/71 S6）。

/// 右端のインスペクタの識別子。建物用（`inspector::node`）と線用（`inspector_edge`）で同じものを使う。
///
/// 2つは同じ場所（右端・幅 420）に代わる代わる出る。識別子を分けると、切り替えたフレームで
/// egui が「同じ矩形なのに ID が違う」と判定し、開発版では右パネル全体に赤い枠を描く
/// （2026-12-23 実機）。同じ識別子にする以上、1フレームに描くのはどちらか一方だけ
/// （`hud::ui` が建物を優先して線を描かない）——両方描くと同じ ID を2度使う。
pub(crate) const RIGHT_INSPECTOR_ID: &str = "inspector";

pub(crate) mod alert;
mod bill_view;
mod capacity_view;
pub(crate) mod inspector;
pub(crate) mod inspector_edge;
pub(crate) mod left_input;
pub(crate) mod left_readonly;
pub(crate) mod link_hint;
pub(crate) mod overview;
mod property_edit;
pub(crate) mod region_view;
pub(crate) mod result;
pub(crate) mod top_bar;
