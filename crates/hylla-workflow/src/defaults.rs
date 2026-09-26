//! Hylla's own default process, seeded into `settings.db` as ordinary
//! user-editable rows (HYLLA.md §1 first rule): the shipped workflow definitions,
//! the shipped composites, and the prompt templates every shipped definition and
//! composite references.
//!
//! The assets are JSON beside the composites, so changing our default is an
//! edit to data. Seeding only ever INSERTS an absent row: a row a user edited,
//! or wrote before seeding ever ran, is never touched. Composites follow the
//! dpkg conffile rule instead: a deleted one is not resurrected, an unedited one
//! takes a changed shipped body, and an edited one is kept and reported.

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

/// Prompt bodies DELIVERED VERBATIM as a spawned agent's task text.
///
/// They carry no content slot: the harness composes the fence AFTER the task
/// text, around the upstream data, so a slot here would ship an uninterpolated
/// token to the model and place nothing in it.
const SHIPPED_DELIVERED_PROMPTS: [&str; 2] = [
    include_str!("../definitions/prompts/workflow.json"),
    include_str!("../definitions/prompts/enrichment.json"),
];

/// Prompt bodies INTERPOLATED before they reach a model, through the
/// `hylla-llm` render path.
///
/// Each carries its own fence and exactly one content slot, because the
/// interpolation happens inside the body rather than around it — which is also
/// why the fence is visible to whoever edits the row.
const SHIPPED_RENDERED_PROMPTS: [&str; 1] = [include_str!("../definitions/prompts/rendered.json")];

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

/// What one seeding pass wrote, and what it declined to overwrite.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeedReport {
    /// Workflow definitions inserted.
    pub definitions_inserted: usize,
    /// Prompt templates inserted.
    pub prompts_inserted: usize,
    /// Composites inserted.
    pub composites_inserted: usize,
    /// Unedited composites moved to a changed shipped body.
    pub composites_updated: Vec<String>,
    /// User-edited composites kept although a newer shipped body exists.
    pub composites_newer_shipped: Vec<String>,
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

/// Parses the prompt templates delivered verbatim as an agent's task text.
///
/// # Errors
/// [`SeedError::Json`] or [`SeedError::DuplicatePrompt`].
pub fn shipped_delivered_prompts() -> Result<Vec<ShippedPrompt>, SeedError> {
    parse_prompt_assets(&SHIPPED_DELIVERED_PROMPTS)
}

/// Parses the prompt templates interpolated through the render path.
///
/// # Errors
/// [`SeedError::Json`] or [`SeedError::DuplicatePrompt`].
pub fn shipped_rendered_prompts() -> Result<Vec<ShippedPrompt>, SeedError> {
    parse_prompt_assets(&SHIPPED_RENDERED_PROMPTS)
}

/// Parses every shipped prompt template, of either delivery shape.
///
/// # Errors
/// [`SeedError::Json`] or [`SeedError::DuplicatePrompt`].
pub fn shipped_prompts() -> Result<Vec<ShippedPrompt>, SeedError> {
    let mut prompts = shipped_delivered_prompts()?;
    prompts.extend(shipped_rendered_prompts()?);
    reject_duplicate_keys(&prompts)?;
    Ok(prompts)
}

/// Parses `assets` into one key-unique list. The uniqueness check spans the
/// whole set rather than each asset, so splitting a row out into a second file
/// cannot resurrect the key the first one already claims.
fn parse_prompt_assets(assets: &[&str]) -> Result<Vec<ShippedPrompt>, SeedError> {
    let mut prompts = Vec::new();
    for src in assets {
        let parsed: Vec<ShippedPrompt> = serde_json::from_str(src)?;
        prompts.extend(parsed);
    }
    reject_duplicate_keys(&prompts)?;
    Ok(prompts)
}

fn reject_duplicate_keys(prompts: &[ShippedPrompt]) -> Result<(), SeedError> {
    let mut seen = BTreeSet::new();
    for p in prompts {
        if !seen.insert(p.key()) {
            return Err(SeedError::DuplicatePrompt(p.key()));
        }
    }
    Ok(())
}

/// Seeds every shipped definition, composite and prompt template into `db`,
/// inserting only absent rows, and registers each template's group so a run's
/// render can find it.
///
/// COMPOSITES follow the conffile rule (`composite_seed_shipped`): a user's
/// DELETION stays deleted, an unedited row follows the shipped body across a
/// body or format change, and a kept edit is reported and logged at WARN.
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
    let rows = composites
        .defs()
        .map(|c| Ok((c.name.clone(), serde_json::to_value(c)?)))
        .collect::<Result<Vec<_>, serde_json::Error>>()?;
    let seeded = db.composite_seed_shipped(&rows).await?;
    for name in &seeded.edited_kept {
        tracing::warn!(
            composite = %name,
            "stored composite differs from the shipped one and was kept as edited; \
             a newer shipped body is available"
        );
    }
    report.composites_inserted = seeded.inserted;
    report.composites_updated = seeded.updated;
    report.composites_newer_shipped = seeded.edited_kept;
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

    /// No DELIVERED body carries an interpolation slot: a spawned step's task
    /// text is trusted as written, and the spawn path fences every upstream
    /// input after it. A slot here would place untrusted bytes outside that
    /// fence.
    #[test]
    fn delivered_bodies_interpolate_nothing() {
        let delivered = shipped_delivered_prompts().expect("prompts");
        assert!(!delivered.is_empty(), "nothing was inspected");
        for p in delivered {
            for token in ["⟦HYLLA_CONTENT⟧", "⟪HYLLA_DATA⟫", "⟪/HYLLA_DATA⟫"] {
                assert!(!p.template.contains(token), "{:?} carries {token}", p.key());
            }
        }
    }

    /// Every RENDERED body passes the canonical enclosure check, so a shipped
    /// row cannot be one the render path would refuse at the moment a model is
    /// waiting on it. Graded through `hylla-llm`'s own decision rather than a
    /// second copy of the rule.
    #[test]
    fn rendered_bodies_pass_the_canonical_enclosure_check() {
        let rendered = shipped_rendered_prompts().expect("prompts");
        assert!(!rendered.is_empty(), "nothing was inspected");
        for p in &rendered {
            let out = hylla_llm::prompts::render::checked_render(&p.template, "UNTRUSTED-PAYLOAD")
                .unwrap_or_else(|e| panic!("{:?} would be refused at render: {e}", p.key()));
            assert!(
                out.contains("UNTRUSTED-PAYLOAD"),
                "{:?} rendered without placing the content",
                p.key()
            );
        }

        // Positive control on the instrument: a body whose slot escapes the
        // fence must be refused, or the loop above passes for every input.
        assert!(
            hylla_llm::prompts::render::checked_render("summarize ⟦HYLLA_CONTENT⟧", "x").is_err(),
            "the enclosure check accepts an unfenced slot — the guard is vacuous"
        );
    }

    /// The two shapes are DISJOINT: one key, one delivery contract. A row in
    /// both sets would be fenced by whichever asset the seeding read last.
    #[test]
    fn a_key_belongs_to_exactly_one_delivery_shape() {
        let delivered: BTreeSet<PromptKey> = shipped_delivered_prompts()
            .expect("prompts")
            .iter()
            .map(ShippedPrompt::key)
            .collect();
        let rendered: BTreeSet<PromptKey> = shipped_rendered_prompts()
            .expect("prompts")
            .iter()
            .map(ShippedPrompt::key)
            .collect();
        assert!(!delivered.is_empty() && !rendered.is_empty());
        let both: Vec<&PromptKey> = delivered.intersection(&rendered).collect();
        assert!(both.is_empty(), "claimed by both shapes: {both:?}");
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
