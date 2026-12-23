//! 正本（`IaCDocument`）の入出力と導出の結合テスト（用途別ルート・docs/42 段1）。
//! 取り込み・盤面への射影・作成・書き出し・往復・CDK・ネットワーク操作。
//!
//! ここは束ねるだけで、試験は各ファイルに在る（1ファイル1バイナリだとリンクが重いので
//! 用途ごとに畳んだ・docs/42 §0.7）。
//! 絞り込みはモジュール名で効く——`cargo test -p game_app --test iac_document <ファイル名>::`。

#[path = "author.rs"]
mod author;
#[path = "build.rs"]
mod build;
#[path = "cdk_export.rs"]
mod cdk_export;
#[path = "concurrency_projection.rs"]
mod concurrency_projection;
#[path = "deploy_export.rs"]
mod deploy_export;
#[path = "emu_export.rs"]
mod emu_export;
#[path = "export.rs"]
mod export;
#[path = "export_ui.rs"]
mod export_ui;
#[path = "iac_flow.rs"]
mod iac_flow;
#[path = "import.rs"]
mod import;
#[path = "network_ops_apply.rs"]
mod network_ops_apply;
#[path = "recover.rs"]
mod recover;
#[path = "roundtrip.rs"]
mod roundtrip;
#[path = "subnet_move.rs"]
mod subnet_move;
#[path = "variant_projection.rs"]
mod variant_projection;
