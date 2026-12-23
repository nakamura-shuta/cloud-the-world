//! 建物のインスペクタ（右パネル）。
//!
//! 節ごとに1ファイルへ分け、`node` は薄い組み立て役に保つ（docs/42 §2.12）——新しい節を
//! `node` へ直接書かない。
//!
//! | | |
//! |---|---|
//! | `node` | 選択・返り値・描画順の組み立て（ここだけが `hud::ui` から呼ばれる） |
//! | `performance` | PERFORMANCE 節（容量・軸別のメーター） |
//! | `network` | NETWORK 節（属する VPC・Subnet と関連部品） |
//! | `security` | SECURITY 節（門の開閉） |
//! | `billing` | BILLING 節と変種の要約 |
//! | `iac` | IaC DETAILS 節（何を出すか。打たせ方は `panels::property_edit`） |
//! | `watcher` | 見張るものの節（docs/68 §2 ⑥） |

mod billing;
mod iac;
mod network;
pub(crate) mod node;
mod performance;
mod security;
mod watcher;
