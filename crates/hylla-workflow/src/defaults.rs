//! Hylla's own default process, seeded into `settings.db` as ordinary
//! user-editable rows (HYLLA.md §1 first rule): the shipped workflow definitions
//! and the prompt templates every shipped definition and composite references.
//!
//! The assets are JSON beside the composites, so changing our default is an
//! edit to data. Seeding only ever INSERTS an absent row: a row a user edited,
//! or wrote before seeding ever ran, is never touched.

use std::collections::BTreeSet;

use hylla_settings::{ProfileName, ProfileNameError, SettingsDb, SettingsError};
use serde::Deserialize;
use thiserror::Error;

use crate::DEFINITION_SCHEMA_VERSION;
use crate::def::{CompositeError, CompositeLibrary, Graph, Node, PromptKey, WorkflowDefinition};
use crate::validate::{ValidationError, validate};

/// Our shipped default workflow definitions.
const SHIPPED_DEFINITIONS: [&str; 2] = [
    include_str!("../definitions/workflows/plan-build-review.json"),
    include_str!("../definitions/workflows/enrich.json"),
];

/// Our shipped prompt templates.
const SHIPPED_PROMPTS: &str = include_str!("../definitions/prompts/workflow.json");

/// One shipped prompt template row.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShippedPrompt {
    /// Prompt group.
    pub group: String,
    /// Node-type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// The body.
    pub template: String,
}

impl ShippedPrompt {
    fn key(&self) -> PromptKey {
        PromptKey::new(&self.group, &self.node_type, &self.action)
    }
}

/// What one seeding pass wrote. Zero on both counts means every shipped row was
/// already present, edited or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeedReport {
    /// Workflow definitions inserted.
    pub definitions_inserted: usize,
    /// Prompt templates inserted.
    pub prompts_inserted: usize,
}

/// Why the shipped defaults could not be seeded. Every variant is raised BEFORE
/// the first write except [`Self::Settings`].
#[derive(Debug, Error)]
pub enum SeedError {
    /// A shipped asset failed to parse.
    #[error("shipped default asset failed to parse: {0}")]
    Json(#[from] serde_json::Error),
    /// The shipped composites failed to load.
    #[error("shipped composites failed to load: {0}")]
    Composite(#[from] CompositeError),
    /// A shipped definition failed static validation.
    #[error("shipped definition {id:?} failed validation: {errors:?}")]
    Invalid {
        /// The definition's id.
        id: String,
        /// Every violation.
        errors: Vec<ValidationError>,
    },
    /// A shipped definition is not at the supported format version.
    #[error("shipped definition {id:?} schema_version {stored} ≠ {expected}")]
    SchemaVersion {
        /// The definition's id.
        id: String,
        /// What the asset declares.
        stored: i64,
        /// The only accepted version.
        expected: i64,
    },
    /// A shipped definition or composite references a prompt key no shipped
    /// template supplies: seeding it would ship a step that refuses to render.
    #[error("{owner:?} references prompt {key:?}, which no shipped template supplies")]
    UnseededPrompt {
        /// The referencing definition or composite.
        owner: String,
        /// The unsupplied key.
        key: PromptKey,
    },
    /// Two shipped templates claim one key.
    #[error("shipped prompt {0:?} is declared twice")]
    DuplicatePrompt(PromptKey),
    /// A shipped template's group is not a usable group name.
    #[error("shipped prompt group {group:?} is not a usable name: {source}")]
    Group {
        /// The declared group.
        group: String,
        /// Why it was refused.
        source: ProfileNameError,
    },
    /// The settings store refused a write.
    #[error("settings.db refused a seed write: {0}")]
    Settings(#[from] SettingsError),
}

/// Parses and validates every shipped workflow definition.
///
/// # Errors
/// [`SeedError::Json`], [`SeedError::SchemaVersion`] or [`SeedError::Invalid`]
/// naming the offending asset.
pub fn shipped_default_definitions() -> Result<Vec<WorkflowDefinition>, SeedError> {
    SHIPPED_DEFINITIONS
        .iter()
        .map(|src| {
            let def: WorkflowDefinition = serde_json::from_str(src)?;
            if def.schema_version != DEFINITION_SCHEMA_VERSION {
                return Err(SeedError::SchemaVersion {
                    id: def.id,
                    stored: def.schema_version,
                    expected: DEFINITION_SCHEMA_VERSION,
                });
            }
            validate(&def).map_err(|errors| SeedError::Invalid {
                id: def.id.clone(),
                errors,
            })?;
            Ok(def)
        })
        .collect()
}

/// Parses every shipped prompt template.
///
/// # Errors
/// [`SeedError::Json`] or [`SeedError::DuplicatePrompt`].
pub fn shipped_prompts() -> Result<Vec<ShippedPrompt>, SeedError> {
    let prompts: Vec<ShippedPrompt> = serde_json::from_str(SHIPPED_PROMPTS)?;
    let mut seen = BTreeSet::new();
    for p in &prompts {
        if !seen.insert(p.key()) {
            return Err(SeedError::DuplicatePrompt(p.key()));
        }
    }
    Ok(prompts)
}

/// Seeds every shipped definition and prompt template into `db`, inserting only
/// absent rows, and registers each template's group so a run's render can find
/// it.
///
/// Every asset is parsed and cross-checked before the first write: a shipped
/// definition or composite naming a prompt no shipped template supplies is
/// refused, so a fresh install can never hold a default that fails to render.
///
/// # Errors
/// [`SeedError`]; only [`SeedError::Settings`] can follow a write.
pub async fn seed_shipped_defaults(db: &SettingsDb) -> Result<SeedReport, SeedError> {
    let definitions = shipped_default_definitions()?;
    let prompts = shipped_prompts()?;
    let supplied: BTreeSet<PromptKey> = prompts.iter().map(ShippedPrompt::key).collect();

    let mut owners: Vec<(String, &Graph)> = definitions
        .iter()
        .map(|d| (d.id.clone(), &d.graph))
        .collect();
    let composites = CompositeLibrary::shipped()?;
    owners.extend(composites.defs().map(|c| (c.name.clone(), &c.body)));
    for (owner, graph) in owners {
        let mut keys = BTreeSet::new();
        prompt_keys(graph, &mut keys);
        if let Some(key) = keys.into_iter().find(|k| !supplied.contains(k)) {
            return Err(SeedError::UnseededPrompt { owner, key });
        }
    }

    let mut groups = Vec::new();
    for p in &prompts {
        let group = ProfileName::parse(&p.group).map_err(|source| SeedError::Group {
            group: p.group.clone(),
            source,
        })?;
        groups.push(group);
    }

    let mut report = SeedReport::default();
    let mut registered = BTreeSet::new();
    for group in &groups {
        // A registered group carries no body, so re-creating one cannot revert
        // anything a user declared under it.
        if registered.insert(group.as_str()) {
            db.group_create(group).await?;
        }
    }
    for (p, group) in prompts.iter().zip(&groups) {
        if db
            .prompt_insert_if_absent(group, &p.node_type, &p.action, &p.template)
            .await?
        {
            report.prompts_inserted += 1;
        }
    }
    for def in &definitions {
        let value = serde_json::to_value(def)?;
        if db
            .workflow_insert_if_absent(&def.id, &def.name, def.schema_version, &value)
            .await?
        {
            report.definitions_inserted += 1;
        }
    }
    Ok(report)
}

/// Every agent step's prompt key in `graph`, at any depth.
fn prompt_keys(graph: &Graph, out: &mut BTreeSet<PromptKey>) {
    for node in &graph.nodes {
        match node {
            Node::Agent { prompt, .. } => {
                out.insert(prompt.clone());
            }
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                prompt_keys(body, out);
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    prompt_keys(&arm.body, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No shipped body carries an interpolation slot: a workflow step's task
    /// text is trusted as written, and the spawn path fences every upstream
    /// input after it. A slot here would place untrusted bytes outside that
    /// fence.
    #[test]
    fn shipped_bodies_interpolate_nothing() {
        for p in shipped_prompts().expect("prompts") {
            for token in ["⟦HYLLA_CONTENT⟧", "⟪HYLLA_DATA⟫", "⟪/HYLLA_DATA⟫"] {
                assert!(!p.template.contains(token), "{:?} carries {token}", p.key());
            }
        }
    }

    /// The pre-write cross-check refuses a definition naming a prompt no
    /// shipped template supplies.
    #[test]
    fn an_unsupplied_key_is_found() {
        let def = &shipped_default_definitions().expect("defs")[0];
        let mut keys = BTreeSet::new();
        prompt_keys(&def.graph, &mut keys);
        let supplied: BTreeSet<PromptKey> = shipped_prompts()
            .expect("prompts")
            .iter()
            .map(ShippedPrompt::key)
            .filter(|k| k.action != "propose")
            .collect();
        assert!(keys.iter().any(|k| !supplied.contains(k)));
    }
}
