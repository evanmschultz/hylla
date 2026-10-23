//! Generation prompt: the DECLARED `(group, node_type, action)` key → the task text a spawned
//! agent actually receives.
//!
//! # Why here
//!
//! This crate is the sole reader of persisted declarations (`Cargo.toml:21-22`). `hylla-harness`
//! may not read `hylla-settings`, so the body a user wrote through the prompt-admin surface can
//! only reach [`SpawnInputs::task_text`](crate::routes::SpawnInputs::task_text) through a caller sitting above both — this module.
//!
//! # Why the body is delivered VERBATIM
//!
//! [`SpawnInputs::task_text`](crate::routes::SpawnInputs::task_text) is TRUSTED instruction text by contract (`routes.rs` field docs),
//! and the ⟪HYLLA_DATA⟫ fence that wraps UNTRUSTED upstream data is applied downstream, at
//! `hylla_harness::workflow`'s prompt composition, from the canonical `hylla_llm` definition.
//! Substituting or re-fencing here would fork that contract into a second site.
//!
//! # HARDCODE NOTHING (HYLLA.md §1)
//!
//! No default body, no fallback group, no compiled key. An undeclared group and an undeclared
//! template are DISTINCT typed refusals — an editing surface that cannot tell an unknown group
//! from a known-but-empty one cannot report which declaration is missing.

use hylla_settings::{ProfileName, PromptGroupError, SettingsDb, SettingsError};

use crate::routes::SpawnInputs;

/// The DECLARED coordinate of one generation prompt: the full `prompt_templates` primary key.
///
/// All three halves are carried because the registry is keyed on all three (DL-253): a group
/// alone selects a SET of bodies, and picking one out of that set would be Hylla choosing a
/// prompt the user did not name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationPromptKey {
    /// User-named group. No compiled vocabulary — whatever [`ProfileName::parse`] accepted.
    pub group: ProfileName,
    /// Node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
}

/// Why a declared generation prompt could not be delivered.
///
/// The two absences are separate variants rather than one "not found": the fix for an undeclared
/// GROUP is to create it, the fix for an undeclared TEMPLATE is to write a body under a group that
/// already exists, and a single variant forces the operator to guess which.
///
/// Every key half is carried; none is caller content — they are registry keys, and a refusal that
/// hides which coordinate missed cannot be acted on.
#[derive(Debug, thiserror::Error)]
pub enum GenerationPromptError {
    /// The declared group was never created. NOT inferred from the absence of a template row: a
    /// group with nothing filed under it yet is a real, distinguishable state.
    #[error("prompt group {group:?} is not declared")]
    MissingGroup {
        /// The group the lookup used.
        group: ProfileName,
    },
    /// The group exists and declares no body under this `(node_type, action)`. Never substituted
    /// from another key or another group — INV-101 forbids a generic fallback, and a borrowed body
    /// would run the wrong prompt under the right name.
    #[error("prompt group {group:?} declares no {action:?} template for node type {node_type:?}")]
    MissingTemplate {
        /// The group the lookup used.
        group: ProfileName,
        /// Node type half that missed.
        node_type: String,
        /// Action half that missed.
        action: String,
    },
    /// Reading the template row failed underneath the lookup.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Reading the group registry failed for a reason other than absence. Carried transparently so
    /// callers branch on the repo's own typed cause (§8) rather than on a re-worded string.
    #[error(transparent)]
    Group(PromptGroupError),
}

/// Resolves `key` to the body persisted under it, returned verbatim as the agent's task text.
///
/// The group is checked FIRST and through `prompt_groups` alone, so an undeclared group is
/// reported as such instead of collapsing into a missing-template refusal.
///
/// # Errors
/// [`GenerationPromptError::MissingGroup`] when the group was never created;
/// [`GenerationPromptError::MissingTemplate`] when it declares no body under the key;
/// [`GenerationPromptError::Settings`] / [`GenerationPromptError::Group`] for storage faults.
pub async fn resolve_task_text(
    db: &SettingsDb,
    key: &GenerationPromptKey,
) -> Result<String, GenerationPromptError> {
    match db.group_get(&key.group).await {
        Ok(_) => {}
        Err(PromptGroupError::NotFound { name }) => {
            return Err(GenerationPromptError::MissingGroup { group: name });
        }
        Err(PromptGroupError::Settings(source)) => {
            return Err(GenerationPromptError::Settings(source));
        }
        Err(in_use @ PromptGroupError::InUse { .. }) => {
            return Err(GenerationPromptError::Group(in_use));
        }
    }

    match db.prompt_get(&key.group, &key.node_type, &key.action).await {
        Ok(row) => Ok(row.template),
        Err(SettingsError::PromptNotFound {
            prompt_group,
            node_type,
            action,
        }) => Err(GenerationPromptError::MissingTemplate {
            group: prompt_group,
            node_type,
            action,
        }),
        Err(other) => Err(GenerationPromptError::Settings(other)),
    }
}

/// Returns `inputs` with its `task_text` replaced by the body `key` selects.
///
/// Takes and returns the EXISTING [`SpawnInputs`] shape — the spawn-scoped half of a route is
/// caller-owned, and a new field for the prompt would make the declared registry a second source
/// of truth for it. Every other field is passed through untouched.
///
/// # Errors
/// Whatever [`resolve_task_text`] refuses. On any refusal `inputs` is dropped rather than returned
/// half-populated: a route carrying a task text nobody declared is the compiled-in policy §1
/// forbids.
pub async fn with_task_text(
    db: &SettingsDb,
    key: &GenerationPromptKey,
    inputs: SpawnInputs,
) -> Result<SpawnInputs, GenerationPromptError> {
    let task_text = resolve_task_text(db, key).await?;
    Ok(SpawnInputs {
        task_text,
        ..inputs
    })
}
