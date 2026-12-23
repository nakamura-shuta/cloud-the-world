//! シムの能力上書き（docs/25 §3）——`LogicalId` → カタログの variant ID。
//!
//! 置き場所の理由:
//! - 正本には書かない——利用者が書いていない CFn 値の捏造になる（docs/22 §4.2 規則2）。
//! - `Node` にも置かない。`Node.variant` は射影の出力で、上書きと写しを混ぜると廃止した
//!   `type:` コンボの形へ戻る（docs/22 §4.2 決定7）。また `InstanceType: p4d.24xlarge` は
//!   盤面に置かれない（`NodeId` が無い）ので、`LogicalId` でしか指せない。
//! - `IaCState`（正本と対応表の器）にも入れない——分けておけば「書き出しが上書きに触れない」を
//!   番人（`tests/architecture/simulation.rs` の `the_export_never_reads_the_simulation_inputs`）
//!   で固定できる。
//!
//! [`SandboxSave`](crate::persistence::sandbox::SandboxSave) に保存される。導出（`Node.variant`）は
//! 復元のたびに作り直せるが、ここは人が宣言した意図そのものなので作り直せない。

use std::collections::BTreeMap;

use bevy::ecs::resource::Resource;
use iac_core::cfn::LogicalId;
use serde::{Deserialize, Serialize};

/// 正本を汚さない第3の層（docs/25 §2 の層3）。
///
/// いまは能力（variant）だけを持つ。需要（`TrafficSource`）は入れない——
/// 競合する導出が無いので `Node` 側に置く（docs/25 §3 の表）。
///
/// 並びは `BTreeMap` で決まる——同じ入力なら同じ順に保存される。
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimOverrides {
    /// 鍵は `LogicalId`（`NodeId` ではない）。値はカタログの variant ID で、手入力の数値は
    /// 持たない——プレイヤーが動かせるのは「どの実在の型として扱うか」まで（docs/25 §6）
    variants: BTreeMap<LogicalId, String>,
}

impl SimOverrides {
    /// このリソースに宣言されたバリアント。カタログに在るかは見ない——
    /// 解決は [`effective_variant`](crate::iac::projection::effective_variant) の仕事で、
    /// ここで弾くと宣言だけが黙って消える。
    pub fn variant_of(&self, id: &LogicalId) -> Option<&str> {
        self.variants.get(id).map(String::as_str)
    }

    /// 宣言する。同じリソースには1件（後から言ったほうが勝つ）。
    pub fn set_variant(&mut self, id: LogicalId, variant: impl Into<String>) {
        self.variants.insert(id, variant.into());
    }

    /// 宣言を取り消す。戻り値は在ったかどうか。
    pub fn clear_variant(&mut self, id: &LogicalId) -> bool {
        self.variants.remove(id).is_some()
    }

    /// 撤去した／文書ごと差し替わったときに消す（docs/25 §3）。
    /// 併合（add）では呼ばない——足しただけなら、それまでのリソースはそのまま同じもの。
    pub fn clear(&mut self) {
        self.variants.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.variants.is_empty()
    }

    pub fn len(&self) -> usize {
        self.variants.len()
    }

    /// 宣言ぜんぶ（`LogicalId` 昇順）。
    pub fn iter(&self) -> impl Iterator<Item = (&LogicalId, &str)> {
        self.variants.iter().map(|(k, v)| (k, v.as_str()))
    }
}
