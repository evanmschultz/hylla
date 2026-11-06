//! Explicit opt-in generated-only measurements. Run exactly one ignored arm with
//! an external 90-second process bound, never as automatic gate overhead.
//! No arm accepts a database path or reads prepared-board environment settings.

#![cfg(feature = "test-observers")]

#[path = "support/big_board.rs"]
mod big_board;

use big_board::base_ablation::{Arm, measure};

#[tokio::test]
#[ignore = "opt-in disposable generated-only measurement; external 90s bound required"]
async fn baseline() {
    measure(Arm::Baseline).await;
}

#[tokio::test]
#[ignore = "opt-in disposable generated-only measurement; external 90s bound required"]
async fn non_fts_triggers() {
    measure(Arm::NonFtsTriggers).await;
}

#[tokio::test]
#[ignore = "opt-in disposable generated-only measurement; external 90s bound required"]
async fn fts_triggers() {
    measure(Arm::FtsTriggers).await;
}

#[tokio::test]
#[ignore = "opt-in disposable generated-only measurement; external 90s bound required"]
async fn secondary_indexes() {
    measure(Arm::SecondaryIndexes).await;
}
