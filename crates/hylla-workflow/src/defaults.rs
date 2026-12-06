//! Hylla's own default process, seeded into `settings.db` as ordinary
//! user-editable rows (the hardcode-nothing rule): the shipped workflow definitions,
//! the shipped composites, and the prompt templates every shipped definition and
//! composite references.
//!
//! The assets are JSON beside the composites, so changing our default is an
//! edit to data. A row a user edited, or wrote before seeding ever ran, is
//! never touched. Prompt components, bodies and profiles seed ONCE PER NAME:
//! a shipped one the user deleted stays deleted. Composites
//! follow the dpkg conffile rule instead: a deleted one is not resurrected, an
//! unedited one takes a changed shipped body, and an edited one is kept and
//! reported.

use std::collections::{BTreeMap, BTreeSet};

use hylla_settings::{
    BodySeed, COMPOSITE_SEED_SET, ComponentSeed, Description, DescriptionError, ProfileName,
    ProfileNameError, ProfileSeed, SettingsDb, SettingsError, ShippedDifference, SkippedBody,
    SkippedProfile, kept_edit_warning, shipped_row_id,
};
use serde::Deserialize;
use serde_json::Value as Json;
use thiserror::Error;

use crate::DEFINITION_SCHEMA_VERSION;
use crate::def::{CompositeError, CompositeLibrary, Graph, Node, PromptKey, WorkflowDefinition};
use crate::validate::{ValidationError, validate};

/// Our shipped default workflow definitions.
const SHIPPED_DEFINITIONS: [&str; 3] = [
    include_str!("../definitions/workflows/plan-build-review.json"),
    include_str!("../definitions/workflows/enrich.json"),
    include_str!("../definitions/workflows/concepts.json"),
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

/// What each shipped prompt component is for.
const SHIPPED_COMPONENTS: &str = include_str!("../definitions/prompts/components.json");

/// The shipped prompt profiles.
const SHIPPED_PROFILES: &str = include_str!("../definitions/prompts/profiles.json");

/// One shipped component's description.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShippedComponent {
    /// Component (prompt group) name.
    pub name: String,
    /// What it is for.
    pub description: String,
}

/// One shipped profile.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShippedProfile {
    /// Profile name.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// Component names, in order.
    pub components: Vec<String>,
}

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
    /// Prompt components inserted, or given a description they lacked.
    pub components_inserted: usize,
    /// Prompt profiles inserted.
    pub profiles_inserted: usize,
    /// Shipped bodies left out because the user deleted their component.
    pub prompts_skipped: Vec<SkippedBody>,
    /// Shipped profiles left out because the user deleted a component.
    pub profiles_skipped: Vec<SkippedProfile>,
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
    /// A shipped template's group, component or profile is not a usable name.
    #[error("shipped prompt group {group:?} is not a usable name: {source}")]
    Group {
        /// The declared group.
        group: String,
        /// Why it was refused.
        source: ProfileNameError,
    },
    /// A shipped template's group has no shipped component description.
    #[error("shipped prompt group {0:?} has no component description")]
    UndescribedComponent(String),
    /// A shipped component or profile description shows nothing.
    #[error("shipped {owner:?} has no usable description: {source}")]
    Description {
        /// The component or profile.
        owner: String,
        /// Why it was refused.
        source: DescriptionError,
    },
    /// A shipped component or profile is declared twice.
    #[error("shipped prompt component or profile {0:?} is declared twice")]
    DuplicateName(String),
    /// A shipped profile names a component nothing ships.
    #[error("shipped profile {profile:?} names component {component:?}, which is not shipped")]
    UnknownProfileComponent {
        /// The profile.
        profile: String,
        /// The unshipped component.
        component: String,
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

/// The shipped prompt components (each with its bodies) and profiles, checked
/// against each other: every body's group is a described component, no name
/// is declared twice, and every profile names only shipped components.
///
/// # Errors
/// Any [`SeedError`] except [`SeedError::Settings`].
pub fn shipped_prompt_seeds() -> Result<(Vec<ComponentSeed>, Vec<ProfileSeed>), SeedError> {
    shipped_prompt_seeds_from(&shipped_prompts()?)
}

/// The shipped prompt components that stand beneath settings.db's rows,
/// parsed once per process: the definitions are compiled in, so a second parse
/// can only repeat the first. Every prompt write and every prompt read passes
/// this same set, so the two judge one layer.
///
/// # Errors
/// As [`shipped_prompt_seeds`].
pub fn shipped_prompt_components() -> Result<&'static [ComponentSeed], SeedError> {
    static SHIPPED: std::sync::OnceLock<Vec<ComponentSeed>> = std::sync::OnceLock::new();
    if let Some(components) = SHIPPED.get() {
        return Ok(components);
    }
    let (components, _profiles) = shipped_prompt_seeds()?;
    Ok(SHIPPED.get_or_init(|| components))
}

fn parse_name(raw: &str) -> Result<ProfileName, SeedError> {
    ProfileName::parse(raw).map_err(|source| SeedError::Group {
        group: raw.to_owned(),
        source,
    })
}

fn parse_description(owner: &str, raw: &str) -> Result<Description, SeedError> {
    Description::parse(raw).map_err(|source| SeedError::Description {
        owner: owner.to_owned(),
        source,
    })
}

fn shipped_prompt_seeds_from(
    prompts: &[ShippedPrompt],
) -> Result<(Vec<ComponentSeed>, Vec<ProfileSeed>), SeedError> {
    let declared: Vec<ShippedComponent> = serde_json::from_str(SHIPPED_COMPONENTS)?;
    let mut components: BTreeMap<ProfileName, ComponentSeed> = BTreeMap::new();
    for c in &declared {
        let name = parse_name(&c.name)?;
        let seed = ComponentSeed {
            name: name.clone(),
            description: parse_description(&c.name, &c.description)?,
            bodies: Vec::new(),
        };
        if components.insert(name, seed).is_some() {
            return Err(SeedError::DuplicateName(c.name.clone()));
        }
    }
    for p in prompts {
        let component = components
            .get_mut(&parse_name(&p.group)?)
            .ok_or_else(|| SeedError::UndescribedComponent(p.group.clone()))?;
        component.bodies.push(BodySeed {
            node_type: p.node_type.clone(),
            action: p.action.clone(),
            template: p.template.clone(),
        });
    }

    let declared: Vec<ShippedProfile> = serde_json::from_str(SHIPPED_PROFILES)?;
    let mut profiles = Vec::new();
    let mut seen = BTreeSet::new();
    for p in &declared {
        let name = parse_name(&p.name)?;
        if !seen.insert(name.clone()) {
            return Err(SeedError::DuplicateName(p.name.clone()));
        }
        let mut members = Vec::new();
        for c in &p.components {
            let member = parse_name(c)?;
            if !components.contains_key(&member) {
                return Err(SeedError::UnknownProfileComponent {
                    profile: p.name.clone(),
                    component: c.clone(),
                });
            }
            members.push(member);
        }
        profiles.push(ProfileSeed {
            name,
            description: parse_description(&p.name, &p.description)?,
            components: members,
        });
    }
    Ok((components.into_values().collect(), profiles))
}

/// Seeds every shipped definition, prompt component, body and profile into
/// `db`. Definitions are inserted only when absent; prompt rows seed once per
/// name, so a shipped one the user deleted stays deleted.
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

    let (components, profiles) = shipped_prompt_seeds_from(&prompts)?;

    let prompt_report = db.seed_prompt_defaults(&components, &profiles).await?;
    let mut report = SeedReport {
        prompts_inserted: prompt_report.bodies_inserted,
        components_inserted: prompt_report.components_inserted,
        profiles_inserted: prompt_report.profiles_inserted,
        prompts_skipped: prompt_report.bodies_skipped,
        profiles_skipped: prompt_report.profiles_skipped,
        ..SeedReport::default()
    };
    for def in &definitions {
        let value = serde_json::to_value(def)?;
        if db
            .workflow_insert_if_absent(&def.id, &def.name, def.schema_version, &value)
            .await?
        {
            report.definitions_inserted += 1;
        }
    }
    let rows = composite_rows(&composites)?;
    let seeded = db.composite_seed_shipped(&rows).await?;
    for name in &seeded.edited_kept {
        tracing::warn!(
            "{}",
            kept_edit_warning(&shipped_row_id(COMPOSITE_SEED_SET, name))
        );
    }
    report.composites_inserted = seeded.inserted;
    report.composites_updated = seeded.updated;
    report.composites_newer_shipped = seeded.edited_kept;
    Ok(report)
}

/// The shipped composites as the `(name, body)` rows the store holds.
fn composite_rows(library: &CompositeLibrary) -> Result<Vec<(String, Json)>, SeedError> {
    Ok(library
        .defs()
        .map(|c| Ok((c.name.clone(), serde_json::to_value(c)?)))
        .collect::<Result<Vec<_>, serde_json::Error>>()?)
}

/// Why [`reset_to_shipped`] refused. Transparent, so a refusal reads as its cause's own sentence
/// once: a reset writes one row, and "a seed write" would name the wrong act.
#[derive(Debug, Error)]
pub enum ResetError {
    /// The store refused, [`SettingsError::NotShipped`] included.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// A shipped asset this build carries is malformed.
    #[error(transparent)]
    Shipped(SeedError),
}

impl From<SeedError> for ResetError {
    fn from(e: SeedError) -> Self {
        match e {
            SeedError::Settings(e) => Self::Settings(e),
            other => Self::Shipped(other),
        }
    }
}

/// Every seeded row — language server, harness profile, agent route, artifact type, language's
/// unit rules, composite — whose stored body is not what this release ships, each with both
/// sides. A row the user removed is not listed; for unit rules that means a language removed
/// whole, while one part removed alone is listed.
///
/// # Errors
/// A malformed shipped asset, or [`SeedError::Settings`].
pub async fn shipped_differences(db: &SettingsDb) -> Result<Vec<ShippedDifference>, SeedError> {
    let mut out = db.shipped_differences().await?;
    let rows = composite_rows(&CompositeLibrary::shipped()?)?;
    out.extend(db.composite_shipped_differences(&rows).await?);
    Ok(out)
}

/// Resets the seeded row `id` (`<set>/<key>`, as [`shipped_differences`] names it) to what this
/// release ships, bringing it back if the user removed it. The shipped hash is recorded with it,
/// so the row follows the next release instead of reading as an edit.
///
/// # Errors
/// [`ResetError::Settings`] carrying [`SettingsError::NotShipped`] for a row this release ships
/// no default for, or the write's own failure; [`ResetError::Shipped`] for a malformed shipped
/// asset.
pub async fn reset_to_shipped(db: &SettingsDb, id: &str) -> Result<(), ResetError> {
    match id.split_once('/') {
        Some((COMPOSITE_SEED_SET, name)) => {
            let rows = composite_rows(&CompositeLibrary::shipped().map_err(SeedError::from)?)?;
            let (_, body) = rows
                .iter()
                .find(|(n, _)| n == name)
                .ok_or_else(|| SettingsError::NotShipped { id: id.to_owned() })?;
            db.composite_reset_to_shipped(name, body).await?;
        }
        _ => db.reset_to_shipped(id).await?,
    }
    tracing::info!(row = %id, "reset to the shipped default");
    Ok(())
}

/// Every agent step's prompt key and every `agent_of_type` step's task key in `graph`, at
/// any depth.
fn prompt_keys(graph: &Graph, out: &mut BTreeSet<PromptKey>) {
    for node in &graph.nodes {
        match node {
            Node::Agent { prompt: key, .. } | Node::AgentOfType { task: key, .. } => {
                out.insert(key.clone());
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

    /// Every shipped body lands inside a described component, and a body filed
    /// under a group no component describes is refused before any write.
    #[test]
    fn every_shipped_body_belongs_to_a_described_component() {
        let prompts = shipped_prompts().expect("prompts");
        let (components, profiles) = shipped_prompt_seeds().expect("seeds");
        let carried: usize = components.iter().map(|c| c.bodies.len()).sum();
        assert_eq!(carried, prompts.len(), "a shipped body was dropped");
        assert!(!profiles.is_empty());

        let mut stray = prompts.clone();
        stray.push(ShippedPrompt {
            group: "undescribed".into(),
            node_type: "x".into(),
            action: "y".into(),
            template: "z".into(),
        });
        assert!(matches!(
            shipped_prompt_seeds_from(&stray),
            Err(SeedError::UndescribedComponent(g)) if g == "undescribed"
        ));
    }

    /// Every summary prompt of an item whose stored text holds its own doc
    /// comment tells the model so, in one shared sentence, so the summary
    /// carries what the doc states.
    #[test]
    fn an_item_summary_prompt_says_its_text_holds_the_doc_comment() {
        const DOC_CLAUSE: &str = "The fenced text opens with the item's own doc comment and \
            attributes where it has them (a Python docstring sits at the top of the body \
            instead): carry what that documentation states";
        let kinds = [
            "code.function",
            "code.method",
            "code.struct_or_class",
            "code.trait_or_interface",
            "code.const_or_static",
            "code.macro",
            "code.test",
            "code.generator",
            "code.signature",
            "code.enumeration",
            "code.type_alias",
            "code.type_declaration",
        ];
        let prompts = shipped_delivered_prompts().expect("prompts");
        for kind in kinds {
            let p = prompts
                .iter()
                .find(|p| p.group == "default" && p.node_type == kind && p.action == "summarize")
                .unwrap_or_else(|| panic!("{kind}: no shipped summary prompt"));
            assert!(
                p.template.ends_with(DOC_CLAUSE),
                "{kind}: the summary prompt does not say its text holds the doc comment: {:?}",
                p.template
            );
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
