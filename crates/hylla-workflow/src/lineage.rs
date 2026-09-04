//! Spawn lineage — the durable chain a workflow admission carries
//! (`docs/MVP_DECISIONS_LOG.md` DL-171).
//!
//! WHY this type exists: a Hylla-spawned agent that shells `hylla workflow run`
//! gets a FRESH PROCESS with a fresh `RunSpec`, so a spawner-side guard admits it
//! as a NEW TOP-LEVEL RUN at depth 0 — unbounded recursion by construction. The
//! containment hole closes only if lineage is carried/recovered ACROSS the process
//! boundary, hence the serde derives: this is persisted (audit lineage record) and
//! moved between processes, never reconstructed from process-local state.
//!
//! NOT a policy type. Below the `u32` representation of [`SpawnLineage::depth`]
//! this carrier applies no bound and no reentry rule (HYLLA.md §1
//! HARDCODES-NOTHING): `depth` is an observation the type never reinterprets as
//! a limit, and a ceiling would belong to the per-definition declaration, which
//! [`crate::WorkflowDefinition`] has no field to carry. Unrelated to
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
    /// Root of the whole descendant chain — the shared key every admission row of
    /// one chain carries, equal to this run's own id at the root.
    pub root_workflow_run_id: String,
    /// The WORKFLOW run that admitted this one.
    pub parent_workflow_run_id: String,
    /// The parent AGENT audit run that invoked us — distinct from the workflow
    /// run, and the id a child capability binds to server-side.
    pub parent_agent_run_id: String,
    /// Observed chain length. Below the `u32` representation this carrier
    /// applies no bound: a ceiling would be declared per definition, and
    /// [`crate::WorkflowDefinition`] has no field to carry one.
    pub depth: u32,
    /// Definition ids entered, root-first. Appended EXACTLY ONCE per workflow
    /// ADMISSION — never on ordinary agent spawn — because reentry is a property
    /// of workflow entry, not agent dispatch.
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

    /// `u32::MAX` and a 1024-long ancestry round-trip verbatim — below the `u32`
    /// representation the carrier clamps, rejects and truncates nothing, so
    /// `depth` stays an observation it never reinterprets.
    #[test]
    fn no_numeric_bound_is_applied_to_depth() {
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
