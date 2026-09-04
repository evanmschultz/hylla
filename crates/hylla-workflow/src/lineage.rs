//! Spawn lineage — the chain a workflow admission would carry
//! (`docs/MVP_DECISIONS_LOG.md` DL-171).
//!
//! WHY this type exists: a Hylla-spawned agent that shells `hylla workflow run`
//! gets a FRESH PROCESS with a fresh `RunSpec`, so a spawner-side guard admits it
//! as a NEW TOP-LEVEL RUN at depth 0 — unbounded recursion by construction. The
//! containment hole closes only if lineage crosses the process boundary, hence
//! the serde derives: the type is shaped to be persisted and moved between
//! processes rather than rebuilt from process-local state.
//!
//! UNENFORCED AT HEAD: the uses of [`SpawnLineage`] are this definition, the
//! `hylla-workflow` re-export, the [`crate::EngineError::MissingSpawnLineage`]
//! docstring and this module's `#[cfg(test)]` block, so no production path
//! carries or recovers it and the hole above stays open.
//!
//! NOT a policy type (HYLLA.md §1 HARDCODES-NOTHING). At `u32::MAX` depth and a
//! 1024-long ancestry the carrier clamps, rejects and truncates nothing
//! (`tests::u32_max_depth_and_1024_long_ancestry_round_trip_unclamped`), because
//! a ceiling would belong to the per-definition declaration and
//! [`crate::WorkflowDefinition`] has no field to carry it. Unrelated to
//! [`crate::MAX_NESTING`], which bounds ONE definition's structural shape.

use serde::{Deserialize, Serialize};

/// The three-run ancestry of a workflow admission.
///
/// The three ids are NOT interchangeable: `AgentSpawnRequest.run_id` is the
/// WORKFLOW run, while the spawner later mints a DIFFERENT child AGENT audit run
/// id — a single `parent_run_id` would have no well-defined domain.
///
/// Ids are the existing `String` representation (no newtype introduced yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnLineage {
    /// Root of the descendant chain — the shared key the admission rows of one
    /// chain carry, equal to this run's own id at the root.
    pub root_workflow_run_id: String,
    /// The WORKFLOW run that admitted this one.
    pub parent_workflow_run_id: String,
    /// The parent AGENT audit run that invoked us — distinct from the workflow
    /// run, and the id a child capability binds to server-side.
    pub parent_agent_run_id: String,
    /// Observed chain length. `u32::MAX` is carried unclamped
    /// (`tests::u32_max_depth_and_1024_long_ancestry_round_trip_unclamped`); a
    /// ceiling would be declared per definition, and
    /// [`crate::WorkflowDefinition`] has no field to carry one.
    pub depth: u32,
    /// Definition ids entered, root-first. The intended discipline is one append
    /// per workflow ADMISSION rather than per agent spawn, reentry being a
    /// property of workflow entry; UNENFORCED AT HEAD, since the sole writer of
    /// the persisted counterpart — `hylla-runtime`'s `mint_root_admission`,
    /// admission.rs:65-66 — serializes a one-element array and no site appends
    /// to it.
    pub definition_ancestry: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lineage(depth: u32) -> SpawnLineage {
        SpawnLineage {
            root_workflow_run_id: "root-run".into(),
            parent_workflow_run_id: "parent-wf".into(),
            parent_agent_run_id: "parent-agent".into(),
            depth,
            definition_ancestry: vec!["wf.root".into(), "wf.child".into()],
        }
    }

    /// `depth` + `definition_ancestry` survive the process boundary the
    /// containment hole runs through (construct → serialize → deserialize).
    #[test]
    fn round_trips_through_serde() {
        let orig = lineage(3);
        let back: SpawnLineage =
            serde_json::from_str(&serde_json::to_string(&orig).expect("ser")).expect("de");
        assert_eq!(back, orig);
        assert_eq!(back.depth, 3);
        assert_eq!(back.definition_ancestry, orig.definition_ancestry);
    }

    /// At `u32::MAX` depth and a 1024-long ancestry the carrier clamps, rejects
    /// and truncates nothing, so `depth` stays an observation rather than a
    /// limit. Scope is those two values, not the whole numeric domain.
    #[test]
    fn u32_max_depth_and_1024_long_ancestry_round_trip_unclamped() {
        let mut deep = lineage(u32::MAX);
        deep.definition_ancestry = (0..1024).map(|i| format!("wf{i}")).collect();
        let back: SpawnLineage =
            serde_json::from_str(&serde_json::to_string(&deep).expect("ser")).expect("de");
        assert_eq!(back.depth, u32::MAX, "depth must not be clamped");
        assert_eq!(
            back.definition_ancestry.len(),
            1024,
            "ancestry not truncated"
        );
        assert_eq!(back, deep);
    }
}
