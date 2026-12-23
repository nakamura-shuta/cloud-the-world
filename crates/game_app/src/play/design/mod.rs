//! 設計の状態（盤面・正本・時刻駆動のジョブ・負荷の設定）。docs/71 R7-5 でまとめた。
//!
//! 書き込みは `play::project` を通す（読むのは誰でもよい）。

pub mod city;
pub mod document;
pub mod jobs;
pub mod load;
