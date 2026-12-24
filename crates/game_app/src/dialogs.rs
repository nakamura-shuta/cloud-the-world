//! 前面に出ている窓（設定・FILE・確認など）——高々1つであることを型で持つ。
//!
//! 窓ごとに `Resource` と「開く前の一時停止状態」を持つと、2つ目の窓は1つ目が止めた後を
//! 覚えるので、閉じたときプレイヤーが止めていないのにポーズのまま残る。そこで開いている窓を
//! 1つの `Option` に、`paused_before` も1つだけにした。窓を差し替えても覚えた状態には
//! 触らないので、最初に開いた時の状態が最後まで残る。

use bevy::prelude::*;

use crate::GameState;

/// 前面に出ている窓の種類。
///
/// 並べて持たない（`settings_open` / `file_open` のような真偽値を増やさない）
/// ——増やした瞬間に「両方 true」という表せてはいけない状態が生まれる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontWindow {
    Settings,
    File,
    /// 囲いをまたぐ移動の確認（docs/28 §4.2.2）。
    ///
    /// 中身を持たせない——この列挙は `Copy` で `==` 比較され、[`FrontDialog::is_open`] に渡る。
    /// どのノードをどこへ移すかは `play::placement::subnet_move_window::PendingSubnetMove` に置く。
    ConfirmSubnetMove,
    /// VPC の中・Subnet の外に置いたとき、入り先を訊く（docs/36 §3.1）。
    /// `ConfirmSubnetMove`（既に置いた建物を移す）と違い、まだ置いていない——取消で戻すものが無い。
    ChooseSubnetForPlacement,
    /// ネットワーク部品を作る・消す確認（docs/37 §4.3）。すべての操作がここを通る
    /// ——「これくらいは訊かなくてよい」を1つ作ると、そこだけ規律が抜ける。
    ConfirmNetworkOp,
    /// 正本のリソースを持つ建物の撤去（docs/50 §4.2 判断6）。undo が無いので訊く。
    /// 正本を持たない建物は訊かない——置き直せるし、整地で連続して使う
    /// （docs/14 §2.10「すべてをモーダルにしない」）。
    ConfirmRemove,
    /// 置くときに論理 ID を訊く。`ChooseSubnetForPlacement` より先に出る
    /// （名前 → 要るなら Subnet。窓は1つなので順番で解く）。既定名を入れて開く。
    NameForPlacement,
    /// 盤面に出ないリソースを消す（docs/64 段A）。[`Self::ConfirmRemove`] と違い字でしか
    /// 存在しないので、参照元の列挙が確認の中身になる。
    ConfirmRemoveResource,
    /// 欠けた既定ネットワークを戻す（docs/63 §2）。[`Self::ConfirmRemoveResource`] とは
    /// 消す／作るで分ける——1つの窓に持ち主を2つ作らない（docs/59 §18.14）。
    ConfirmRestoreNetwork,
    /// 未保存のまま遊びを離れる確認。
    ConfirmLeave,
    /// 未保存のまま盤面を丸ごと置き換える確認（読み込み・取り込み・読み直し）。
    ConfirmReplace,
    /// 盤面内の検索（docs/65）。探している最中に確認の窓が出ると、どちらに答えているのか
    /// 分からなくなるので、他の窓と同じく一度に1つ。
    Search,
    /// 盤面へ与える負荷（docs/66）。まとめて適用するか取り消すかの答えを求めるので、ここに在る
    /// （答えを求めない処理能力の総覧は非モーダル）。
    Load,
}

/// いま前面に出ている窓と、開く前の一時停止状態。
#[derive(Resource, Default)]
pub struct FrontDialog {
    /// 開いている窓。`None` なら盤面がそのまま見えている
    active: Option<FrontWindow>,
    /// 窓を開く前の一時停止状態（1つだけ持つ理由はモジュールの説明）
    paused_before: Option<bool>,
}

impl FrontDialog {
    /// 窓を開く。前の窓は差し替わるので、閉じ忘れが起きない。
    ///
    /// `paused_before` には触らない——既に取ってあるなら「一連の窓を開き始める前」の状態で、
    /// 差し替えで取り直してはいけない。
    pub fn open(&mut self, window: FrontWindow) {
        self.active = Some(window);
    }

    /// 窓を閉じる。ポーズ状態は [`Self::sync_pause`] が戻すので、ここでは触らない
    /// （閉じるのは描画の最中で、シムを触ってよい場所ではない）。
    pub fn close(&mut self) {
        self.active = None;
    }

    /// その窓が前面に出ているか（描くかどうかの判断に使う）。
    pub fn is_open(&self, window: FrontWindow) -> bool {
        self.active == Some(window)
    }

    /// 何かしら窓が出ているか（入力遮断とポーズ同期に使う）。
    pub fn any_open(&self) -> bool {
        self.active.is_some()
    }

    /// 窓の開閉に合わせてシムの一時停止を切り替える。
    ///
    /// 判断の本体はここ（`&mut bool` を触るだけ）で、`SimRes` を組み立てなくても試せる。
    /// 本番の [`sync_pause_with_dialog`] は前提を確かめてこれを呼ぶだけ。
    ///
    /// 見るのは `any_open()` であって「どの窓か」ではない——差し替えただけのフレームは
    /// 何もしないので、切り替えでポーズが化けない。
    pub fn sync_pause(&mut self, paused: &mut bool) {
        match (self.any_open(), self.paused_before) {
            // 開いた瞬間: 元の状態を覚えて止める
            (true, None) => {
                self.paused_before = Some(*paused);
                *paused = true;
            }
            // 全部閉じた瞬間: 覚えていた状態へ戻す
            (false, Some(before)) => {
                *paused = before;
                self.paused_before = None;
            }
            // 開いたまま（窓の差し替えを含む）/ 閉じたまま——どちらも触らない
            _ => {}
        }
    }
}

/// 窓が出ている間は true。ワールド側の入力を止める run_if 条件に使う。
///
/// 窓の種類で分けない——窓ごとに条件を並べると、足したときに書き忘れる。
pub fn dialog_blocks_input(dialog: Res<FrontDialog>) -> bool {
    dialog.any_open()
}

/// 開閉に合わせてシムを一時停止／復帰する。窓が1つなので、この同期も1本。
///
/// プレイ中以外（タイトル・ミッション選択）ではシムが無いので何もしない。
pub fn sync_pause_with_dialog(
    dialog: Option<ResMut<FrontDialog>>,
    sim: Option<ResMut<crate::play::simulation::run::SimRes>>,
    state: Res<State<GameState>>,
) {
    let (Some(mut dialog), Some(mut sim)) = (dialog, sim) else {
        return;
    };
    if *state.get() != GameState::InGame {
        return;
    }
    dialog.sync_pause(&mut sim.paused);
}
