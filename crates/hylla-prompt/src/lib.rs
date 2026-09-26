//! The profile an ingest DECLARES, resolved against the bodies that profile
//! holds in settings.db.
//!
//! # Why a crate of its own
//!
//! Prompt templates key on `(profile, node_type, action)` (DL-253), and until
//! something chooses a profile the first half of that key never varies: the
//! axis is expressible and unreachable. Ingest is where the choice belongs —
//! it is the moment a user says what this corpus IS (`math-books`,
//! `rust-project`).
//!
//! THREE production hosts start an ingest: the MCP tool, the CLI command, and
//! the FE contract crate's launcher, which is what the desktop app and the
//! devserver drive. A crate below all three is the only place one rule can sit:
//! parked inside any one host, the other two either copy it or go without, and
//! going without is what left the FE launcher publishing a graph no profile had
//! been checked against.
//!
//! # Fail loud, never borrow
//!
//! A profile declaring no body for a node type REFUSES naming both. Serving
//! another profile's body would run a prompt the user never wrote under a name
//! they did, and no downstream reader could tell which body produced the
//! summary. There is no generic fallback, and an undeclared profile resolves
//! nothing rather than reaching for the reserved `default` one, whose bodies are
//! a shipped starting point and not this corpus's declared choice.
//!
//! # Bound
//!
//! Coverage is required over the WHOLE declared taxonomy, not over the kinds
//! one walk happens to mint. A walk's kinds are known only after it runs, and a
//! body discovered missing then leaves a published, partly-summarizable graph —
//! the state the refusal exists to prevent. Entries requiring no template (a
//! namespace fallback) are excluded, because nothing selects a body for them.
//!
//! That whole-taxonomy pass belongs to the INGEST GATE and nowhere else. It
//! cannot differ between two nodes of one run, so the per-node path reads the
//! ONE coordinate its node needs ([`resolve_node_body`]) rather than proving
//! coverage again for every node.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use camino::Utf8Path;
use hylla_config::{ConfigError, NodeType};
use hylla_settings::{ProfileName, ProfileNameError, PromptGroupError, SettingsDb, SettingsError};

/// The action half of the coordinate every summary prompt is filed under.
///
/// Here rather than in one host: all three ingest hosts and the enrichment feed
/// pass it to the same resolution, and a host spelling it itself would look up a
/// coordinate nothing files a body at.
pub const SUMMARIZE_ACTION: &str = "summarize";

/// One `(node_type, action)` coordinate a declared profile holds no body for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MissingBody {
    /// Semantic node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
}

impl fmt::Display for MissingBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.node_type, self.action)
    }
}

/// Every missing coordinate of one resolution, rendered as one list so an
/// operator fixes the whole profile in a single pass rather than re-running an
/// ingest per absent body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingBodies(Vec<MissingBody>);

impl MissingBodies {
    /// The coordinates, in key order.
    #[must_use]
    pub fn as_slice(&self) -> &[MissingBody] {
        &self.0
    }
}

impl fmt::Display for MissingBodies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, missing) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{missing}")?;
        }
        Ok(())
    }
}

/// Why a declared ingest profile could not be resolved.
///
/// An unusable NAME, an undeclared GROUP and an absent BODY are separate
/// variants: the fix is a different edit in each case, and one merged variant
/// would leave the operator guessing which.
#[derive(Debug, thiserror::Error)]
pub enum ProfileResolveError {
    /// The declared string is not a usable profile key. Carries what was
    /// declared, since the caller holds no normalized form to recognise.
    #[error("declared prompt profile {declared:?} is not a usable name: {source}")]
    Name {
        /// The raw declaration.
        declared: String,
        /// Why it was refused.
        source: ProfileNameError,
    },
    /// No such profile exists. Distinct from an empty one: the fix is to create
    /// it, not to write a body under it.
    #[error("prompt profile {group:?} is not declared")]
    MissingGroup {
        /// The profile the ingest declared, normalized.
        group: ProfileName,
    },
    /// The profile exists and holds no body for coordinates the taxonomy
    /// requires. Never satisfied from another profile.
    #[error("prompt profile {group:?} declares no template for {missing}")]
    MissingTemplate {
        /// The profile the ingest declared, normalized.
        group: ProfileName,
        /// Every coordinate that missed.
        missing: MissingBodies,
    },
    /// A stored body renders to nothing an agent could act on. Distinct from an
    /// absent one because the fix differs: the row exists and its text is the
    /// defect. A body that is only the editor-facing WHY renders blank too, so
    /// the emptiness is judged on the RENDERED region, never the stored bytes.
    /// Every write path refuses this body, so the row reaching here is one the
    /// store never saw: `settings.db` is a file an operator can edit by hand.
    #[error("prompt profile {group:?} holds an empty template for {blank}")]
    BlankTemplate {
        /// The profile the coordinate was read under, normalized.
        group: ProfileName,
        /// Every coordinate whose body renders to nothing.
        blank: MissingBodies,
    },
    /// A stored body's fence does not enclose its content slot, so the render
    /// path refuses it. Caught HERE rather than per node, because a body that
    /// cannot render leaves every node of that kind unsummarizable and the
    /// graph already published. Same provenance as [`Self::BlankTemplate`]: the
    /// write refuses this body, so a row reaching here is a hand-edited one.
    #[error("prompt profile {group:?} holds an unservable template for {unservable}")]
    UnservableTemplate {
        /// The profile the coordinate was read under, normalized.
        group: ProfileName,
        /// Every coordinate whose body cannot render.
        unservable: MissingBodies,
    },
    /// A node's RAW kind reaches no declared taxonomy entry and no namespace
    /// fallback. Distinct from a missing body: nothing is known about what this
    /// node should be asked, so there is no coordinate to report as absent.
    #[error("node kind {raw_kind:?} is not declared in the prompt taxonomy: {source}")]
    UndeclaredKind {
        /// The kind ingest minted.
        raw_kind: String,
        /// The declaration reader's own cause. Boxed because an unboxed
        /// `ConfigError` here widens this enum, and it is returned by value on
        /// a path taken once per node.
        source: Box<ConfigError>,
    },
    /// The unit declaration says these kinds are summarized, and the prompt
    /// taxonomy asks nothing of them — a namespace fallback absorbed them. Every
    /// such node would reach an agent with no prompt at all.
    #[error(
        "summarized node kinds with no prompt in the taxonomy: {}; declare each in prompts.node_types",
        kinds.join(", ")
    )]
    UnpromptedUnitKinds {
        /// Every raw kind that missed, sorted.
        kinds: Vec<String>,
    },
    /// The node-type taxonomy itself could not be read.
    #[error("the prompt node-type taxonomy could not be read: {0}")]
    Taxonomy(#[from] ConfigError),
    /// Reading a template row failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Reading the profile registry failed for a reason other than absence.
    #[error(transparent)]
    Group(PromptGroupError),
}

impl ProfileResolveError {
    /// Whether this refusal is about what the CALLER declared — a profile name,
    /// a profile that does not exist, a body that is absent or unservable, a
    /// kind nothing maps — rather than a store, driver or declaration-read fault.
    ///
    /// A surface with a fault axis — HTTP status, JSON-RPC code — owes the
    /// distinction, and this enum boxes both classes. Answering an operator
    /// `400 the prompt profile … cannot serve it` over a locked `settings.db`
    /// sends them editing prompt bodies against a fault no edit reaches.
    ///
    /// EXHAUSTIVE, with no wildcard: a new variant must be classified here
    /// before it compiles, which is the only way the inventory stays complete.
    #[must_use]
    pub fn is_declaration_refusal(&self) -> bool {
        match self {
            Self::Name { .. }
            | Self::MissingGroup { .. }
            | Self::MissingTemplate { .. }
            | Self::BlankTemplate { .. }
            | Self::UnservableTemplate { .. }
            | Self::UndeclaredKind { .. }
            | Self::UnpromptedUnitKinds { .. } => true,
            Self::Taxonomy(_) | Self::Settings(_) | Self::Group(_) => false,
        }
    }
}

/// A declared profile plus the body it holds at every required coordinate.
///
/// Carries the BODIES, not a count: the property a declaration has to be able
/// to prove is that THIS profile's body was selected, and two profiles covering
/// the same coordinates are indistinguishable by count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfile {
    group: ProfileName,
    bodies: BTreeMap<(String, String), String>,
}

impl ResolvedProfile {
    /// The normalized profile key this ingest declared.
    #[must_use]
    pub fn group(&self) -> &ProfileName {
        &self.group
    }

    /// The body this profile holds for `(node_type, action)`.
    #[must_use]
    pub fn body(&self, node_type: &str, action: &str) -> Option<&str> {
        self.bodies
            .get(&(node_type.to_owned(), action.to_owned()))
            .map(String::as_str)
    }

    /// How many coordinates resolved.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    /// Whether the profile resolved no coordinate at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }
}

/// The node-type taxonomy an operator actually declared, resolved ONCE over
/// every layer that can carry one.
///
/// Resolved and carried rather than rebuilt inside each lookup: a cascade built
/// at the lookup can only see the layers that call site happened to pass, and
/// passing none is how the file and stored layers came to be unreachable while
/// the docstrings above still promised them.
///
/// `prompts.node_types` is an ARRAY OF TABLES, so the process environment cannot
/// carry it — the cascade's env layer holds scalars — and the two
/// routes that can are the config file and the stored rows.
///
/// Holds the RESOLVED UNION, not the layers. Layering a kind costs a full
/// declaration read, and the enrichment path resolves every summarized kind once
/// per node: resolving the union at construction turns that from hundreds of
/// parses of a compiled constant into map lookups.
#[derive(Debug, Clone)]
pub struct Taxonomy {
    union: BTreeMap<String, hylla_config::Resolved<NodeType>>,
}

/// The taxonomy's restart-scoped layers, read ONCE per process: the shipped
/// declaration, the config file and the environment.
///
/// A serve resolves a taxonomy once per NODE. Reading the file there cost a
/// blocking `read_to_string` plus a TOML parse per node for an edit no running
/// process can see — `hylla.toml` needs a restart, while a STORED row is
/// honoured on the next resolution. Holding this and re-reading only the stored
/// rows keeps the documented layering and takes the file off the hot path.
#[derive(Debug, Clone)]
pub struct TaxonomyDeclaration(hylla_config::DeclaredTaxonomy);

impl TaxonomyDeclaration {
    /// Reads the shipped declaration, `config_path` and the environment.
    ///
    /// # Errors
    /// [`ProfileResolveError::Taxonomy`] when a layer does not read.
    pub fn resolve(config_path: Option<&Utf8Path>) -> Result<Self, ProfileResolveError> {
        Ok(Self(hylla_config::DeclaredTaxonomy::resolve(config_path)?))
    }
}

impl Taxonomy {
    /// The union of an already-read declaration with the stored layer, read NOW.
    ///
    /// # Errors
    /// [`ProfileResolveError::Settings`] when the stored rows do not read;
    /// [`ProfileResolveError::Taxonomy`] when a kind does not layer.
    pub async fn over(
        declaration: &TaxonomyDeclaration,
        settings: Option<&SettingsDb>,
    ) -> Result<Self, ProfileResolveError> {
        let stored = match settings {
            Some(db) => db.prompt_node_types().await?,
            None => BTreeMap::new(),
        };
        Ok(Self {
            union: declaration.0.union(&stored)?,
        })
    }

    /// Reads the shipped defaults, `config_path`'s declaration and every stored
    /// row into one resolved taxonomy.
    ///
    /// # Errors
    /// [`ProfileResolveError::Taxonomy`] when a layer does not read;
    /// [`ProfileResolveError::Settings`] when the stored rows do not.
    pub async fn resolve(
        config_path: Option<&Utf8Path>,
        settings: Option<&SettingsDb>,
    ) -> Result<Self, ProfileResolveError> {
        let stored = match settings {
            Some(db) => db.prompt_node_types().await?,
            None => BTreeMap::new(),
        };
        Ok(Self {
            union: hylla_config::resolve_prompt_taxonomy(config_path, &stored)?,
        })
    }

    /// The shipped declaration alone — for a caller with neither a config path
    /// nor a settings.db, which is every test that is not about layering.
    ///
    /// # Errors
    /// As [`Self::resolve`].
    pub fn shipped() -> Result<Self, ProfileResolveError> {
        Ok(Self {
            union: hylla_config::resolve_prompt_taxonomy(None, &BTreeMap::new())?,
        })
    }

    /// Every `(registry key, action)` this taxonomy requires a body for,
    /// deduplicated: many raw kinds may require one key, and that is ONE
    /// coordinate, not many.
    ///
    /// Ranges over the UNION of every layer, so a file redeclaring one kind
    /// cannot hide the rest from an enumerating consumer while the per-kind
    /// lookup still answers for them.
    ///
    /// The key comes from the taxonomy's own `required[].key`, never from the
    /// `semantic` name beside it: the declaration carries the key column
    /// precisely so no consumer derives a rival spelling. `semantic` reads
    /// `function` where every shipped body is filed under `code.function`, so
    /// deriving from it refuses every coordinate on a fresh install.
    #[must_use]
    pub fn required_coordinates(&self) -> BTreeSet<(String, String)> {
        let mut coordinates = BTreeSet::new();
        for resolved in self.union.values() {
            for required in &resolved.value.required {
                coordinates.insert((required.key.clone(), required.action.clone()));
            }
        }
        coordinates
    }

    /// The `(registry key, action)` coordinate one RAW ingest kind requires, or
    /// the reason it requires none.
    ///
    /// The whole per-NODE half of DL-253 turns on this: a body is selected by
    /// the kind of the node in hand, so the raw kind is carried all the way to
    /// the registry key rather than being decided once per run.
    ///
    /// `Ok(None)` means the taxonomy classes the kind as owing no body for
    /// `action` — a graph-only node absorbed by a namespace fallback, which is
    /// never summarized and so is never offered a prompt.
    ///
    /// # Errors
    /// [`ProfileResolveError::UndeclaredKind`] when no layer declares the kind
    /// and its namespace declares no fallback.
    pub fn required_coordinate_for_kind(
        &self,
        raw_kind: &str,
        action: &str,
    ) -> Result<Option<(String, String)>, ProfileResolveError> {
        let resolved =
            hylla_config::node_type_from_union(raw_kind, &self.union).map_err(|source| {
                ProfileResolveError::UndeclaredKind {
                    raw_kind: raw_kind.to_owned(),
                    source: Box::new(source),
                }
            })?;
        Ok(resolved
            .value
            .required
            .iter()
            .find(|r| r.action == action)
            .map(|r| (r.key.clone(), r.action.clone())))
    }
}

/// Every RAW kind a code ingest under these declarations will MINT AND
/// SUMMARIZE: the per-language units, the per-file holder, the artifact node and
/// every declared container.
///
/// ONE construction, read by the coverage gate and by the reverse question —
/// whether a demanded coordinate is reachable at all. A second spelling of this
/// universe would let the two disagree about what exists.
#[must_use]
pub(crate) fn summarized_kinds(
    rules: &[hylla_model::UnitRules],
    containers: &hylla_ingest::builder::LanguageContainers,
) -> BTreeSet<String> {
    let mut summarized: BTreeSet<String> = BTreeSet::new();
    for language in rules {
        for (kind, class) in language.iter() {
            if class == hylla_model::UnitClass::GraphOnly {
                continue;
            }
            summarized.insert(if kind == hylla_model::node::SOURCE_FILE_KIND {
                kind.to_owned()
            } else {
                format!("code.{kind}")
            });
        }
    }
    // Minted on every ingest, whatever the corpus holds, so it is present even
    // when no language declares a container.
    summarized.insert(hylla_ingest::builder::ARTIFACT_KIND.to_owned());
    for rule in containers.values() {
        summarized.insert(format!(
            "{}{}",
            hylla_ingest::builder::CONTAINER_KIND_PREFIX,
            rule.kind
        ));
    }
    summarized
}

/// Refuses when a kind this ingest will MINT AND SUMMARIZE reaches no prompt
/// coordinate.
///
/// The taxonomy's namespace fallback exists for graph-only kinds and requires
/// nothing, so on its own it cannot tell a graph-only kind from a summarized
/// one nobody mapped. The declarations can: between them the unit rules and the
/// container rules name every summarized kind, so crossing them with the
/// taxonomy makes coverage checkable before an ingest publishes nodes no agent
/// can be asked about.
///
/// The containers are half the universe and the easier half to forget — they
/// are minted by the BUILDER under its own prefix rather than by a parser, so a
/// check ranged over parser kinds alone passes while the top of every
/// containment chain reaches no body.
///
/// # Errors
/// [`ProfileResolveError::UnpromptedUnitKinds`] naming every such kind;
/// [`ProfileResolveError::UndeclaredKind`] for a kind the taxonomy cannot
/// resolve at all; [`ProfileResolveError::Taxonomy`] when it does not read.
pub fn check_summarized_kind_coverage(
    taxonomy: &Taxonomy,
    rules: &[hylla_model::UnitRules],
    containers: &hylla_ingest::builder::LanguageContainers,
    action: &str,
) -> Result<(), ProfileResolveError> {
    let mut unprompted = BTreeSet::new();
    let summarized = summarized_kinds(rules, containers);
    for raw in summarized {
        if taxonomy
            .required_coordinate_for_kind(&raw, action)?
            .is_none()
        {
            unprompted.insert(raw);
        }
    }
    if unprompted.is_empty() {
        Ok(())
    } else {
        Err(ProfileResolveError::UnpromptedUnitKinds {
            kinds: unprompted.into_iter().collect(),
        })
    }
}

/// Re-exported, never re-spelled: the store judges a body by the same call, and
/// a second arrangement rule here is how a row gets written that nothing serves.
pub use hylla_llm::prompts::render::render_node_prompt;

/// The normalized key `declared` names, refusing unless a profile exists under
/// it.
///
/// The registry is consulted on its own and FIRST, so an undeclared profile is
/// reported as such instead of collapsing into a missing-body list.
async fn declared_group(
    settings: &SettingsDb,
    declared: &str,
) -> Result<ProfileName, ProfileResolveError> {
    let group = ProfileName::parse(declared).map_err(|source| ProfileResolveError::Name {
        declared: declared.to_owned(),
        source,
    })?;
    match settings.group_get(&group).await {
        Ok(_) => Ok(group),
        Err(PromptGroupError::NotFound { name }) => {
            Err(ProfileResolveError::MissingGroup { group: name })
        }
        Err(PromptGroupError::Settings(source)) => Err(ProfileResolveError::Settings(source)),
        Err(in_use @ PromptGroupError::InUse { .. }) => Err(ProfileResolveError::Group(in_use)),
    }
}

/// The body ONE node needs, read at that node's own coordinate alone.
///
/// The per-node counterpart of [`resolve_declared_profile`]. Whole-profile
/// coverage is the INGEST gate's obligation and cannot differ between two nodes
/// of one run, so proving it again here reads every coordinate the taxonomy
/// declares in order to use one of them.
///
/// Returns the registry key the body was filed under, which is the coordinate
/// every other per-kind declaration keys on too. `Ok(None)` = the taxonomy asks
/// nothing of this kind: a graph-only node, which is never summarized.
///
/// Takes the NORMALIZED `group`, never a raw string: the caller already resolved
/// it — from the artifact's recorded pin or the serve's — so re-parsing it and
/// re-reading the registry here spends a parse and a query per node to re-derive
/// what the caller holds. The registry read belongs to
/// [`resolve_declared_profile`], which runs once per ingest.
///
/// # Errors
/// [`resolve_declared_profile`]'s refusals, narrowed to this coordinate, plus
/// [`ProfileResolveError::UndeclaredKind`] for a kind no layer declares.
pub async fn resolve_node_body(
    taxonomy: &Taxonomy,
    settings: &SettingsDb,
    group: &ProfileName,
    raw_kind: &str,
    action: &str,
) -> Result<Option<(String, String)>, ProfileResolveError> {
    let group = group.clone();
    let Some((node_type, action)) = taxonomy.required_coordinate_for_kind(raw_kind, action)? else {
        return Ok(None);
    };
    let missed = || {
        MissingBodies(vec![MissingBody {
            node_type: node_type.clone(),
            action: action.clone(),
        }])
    };
    let row = match settings.prompt_get(&group, &node_type, &action).await {
        Ok(row) => row,
        Err(SettingsError::PromptNotFound { .. }) => {
            return Err(ProfileResolveError::MissingTemplate {
                group,
                missing: missed(),
            });
        }
        Err(other) => return Err(ProfileResolveError::Settings(other)),
    };
    // Judged on what a model would SEE: the editor-facing WHY is cut before
    // rendering, so a body that is only a WHY carries bytes and instructs
    // nothing. Both arms exist for the row the store never saw — `settings.db`
    // is a file, and a hand-edited row is still a row.
    if hylla_llm::fence::instructs_nothing(&row.template) {
        return Err(ProfileResolveError::BlankTemplate {
            group,
            blank: missed(),
        });
    }
    if hylla_llm::prompts::render::check_body(&row.template).is_err() {
        return Err(ProfileResolveError::UnservableTemplate {
            group,
            unservable: missed(),
        });
    }
    Ok(Some((node_type, row.template)))
}

/// Resolves the profile an ingest declared to the bodies it holds.
///
/// Matching is [`ProfileName::parse`]'s: NFC, then EXACT — never case-folded,
/// so `Math-Books` and `math-books` are two profiles and a case typo mints a
/// refusal rather than silently running the other one's bodies.
///
/// The profile registry is consulted FIRST and on its own, so an undeclared
/// profile is reported as such instead of collapsing into a missing-body list.
///
/// # Errors
/// [`ProfileResolveError::Name`] for an unusable declaration;
/// [`ProfileResolveError::MissingGroup`] when no such profile exists;
/// [`ProfileResolveError::MissingTemplate`] naming the profile and every
/// coordinate it holds no body for; [`ProfileResolveError::BlankTemplate`] for a
/// body that renders to nothing and [`ProfileResolveError::UnservableTemplate`]
/// for one whose fence does not enclose its slot; [`ProfileResolveError::Taxonomy`],
/// [`ProfileResolveError::Settings`] or [`ProfileResolveError::Group`] for a
/// declaration or storage fault.
pub async fn resolve_declared_profile(
    taxonomy: &Taxonomy,
    settings: &SettingsDb,
    declared: &str,
) -> Result<ResolvedProfile, ProfileResolveError> {
    let group = declared_group(settings, declared).await?;

    let mut bodies = BTreeMap::new();
    let mut missing = Vec::new();
    let mut blank = Vec::new();
    let mut unservable = Vec::new();
    for (node_type, action) in taxonomy.required_coordinates() {
        match settings.prompt_get(&group, &node_type, &action).await {
            Ok(row) => {
                // Judged on what a model would SEE: the editor-facing WHY is cut
                // before rendering, so a body that is only a WHY carries bytes
                // and still instructs nothing.
                if hylla_llm::fence::instructs_nothing(&row.template) {
                    blank.push(MissingBody { node_type, action });
                    continue;
                }
                if hylla_llm::prompts::render::check_body(&row.template).is_err() {
                    unservable.push(MissingBody { node_type, action });
                    continue;
                }
                bodies.insert((node_type, action), row.template);
            }
            Err(SettingsError::PromptNotFound { .. }) => {
                missing.push(MissingBody { node_type, action });
            }
            Err(other) => return Err(ProfileResolveError::Settings(other)),
        }
    }

    // ABSENCE FIRST: a profile nobody has written bodies for would otherwise be
    // reported by whichever defect the first coordinate happened to carry.
    if !missing.is_empty() {
        missing.sort();
        return Err(ProfileResolveError::MissingTemplate {
            group,
            missing: MissingBodies(missing),
        });
    }
    if !blank.is_empty() {
        blank.sort();
        return Err(ProfileResolveError::BlankTemplate {
            group,
            blank: MissingBodies(blank),
        });
    }
    if !unservable.is_empty() {
        unservable.sort();
        return Err(ProfileResolveError::UnservableTemplate {
            group,
            unservable: MissingBodies(unservable),
        });
    }

    Ok(ResolvedProfile { group, bodies })
}

/// The profile an ingest of `artifact` will be summarized under, resolved
/// against the bodies it holds and the kinds this corpus will summarize —
/// BEFORE any corpus write.
///
/// The ONE entry point every ingest host calls. A host that assembled these
/// steps itself would be a second copy of the rule, and the order matters: a
/// body discovered missing after publication leaves a graph only partly
/// summarizable and nothing to say which nodes those are.
///
/// `declared` omitted keeps the profile this artifact@branch was last ingested
/// under — the choice belongs to the corpus, not to one call. `Ok(None)` = the
/// corpus names none, which leaves enrichment with no prompt rather than
/// reaching for a profile nobody chose.
///
/// # Errors
/// Every refusal [`resolve_declared_profile`] and
/// [`check_summarized_kind_coverage`] raise, plus
/// [`ProfileResolveError::Settings`] when the recorded pin does not read.
pub async fn resolve_ingest_profile(
    taxonomy: &Taxonomy,
    settings: &SettingsDb,
    artifact: &hylla_model::ArtifactRef,
    declared: Option<&str>,
    rules: &[hylla_model::UnitRules],
    containers: &hylla_ingest::builder::LanguageContainers,
    action: &str,
) -> Result<Option<ResolvedProfile>, ProfileResolveError> {
    let recorded = settings
        .artifact_prompt_profile_get(artifact.artifact_id.as_str(), artifact.branch.as_str())
        .await
        .map_err(ProfileResolveError::Settings)?;
    let Some(name) = declared
        .map(str::to_owned)
        .or_else(|| recorded.map(|r| r.as_str().to_owned()))
    else {
        return Ok(None);
    };
    let resolved = resolve_declared_profile(taxonomy, settings, &name).await?;
    check_summarized_kind_coverage(taxonomy, rules, containers, action)?;
    Ok(Some(resolved))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    async fn settings() -> SettingsDb {
        SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db")
    }

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("usable profile name")
    }

    /// One instance of every variant, each with the side it MUST land on:
    /// `true` = the caller's declaration (-32602 / 400), `false` = a fault
    /// (-32603 / 500). The exhaustive match in the impl only proves the variants
    /// exist; this is what fails when an arm moves sides.
    fn every_variant_with_its_side() -> Vec<(ProfileResolveError, bool)> {
        let bodies = || {
            MissingBodies(vec![MissingBody {
                node_type: "code.Function".into(),
                action: "summarize".into(),
            }])
        };
        vec![
            (
                ProfileResolveError::Name {
                    declared: "   ".into(),
                    source: ProfileName::parse("   ").expect_err("blank is not a name"),
                },
                true,
            ),
            (
                ProfileResolveError::MissingGroup {
                    group: name("math-books"),
                },
                true,
            ),
            (
                ProfileResolveError::MissingTemplate {
                    group: name("math-books"),
                    missing: bodies(),
                },
                true,
            ),
            (
                ProfileResolveError::BlankTemplate {
                    group: name("math-books"),
                    blank: bodies(),
                },
                true,
            ),
            (
                ProfileResolveError::UnservableTemplate {
                    group: name("math-books"),
                    unservable: bodies(),
                },
                true,
            ),
            (
                ProfileResolveError::UndeclaredKind {
                    raw_kind: "nowhere.Kind".into(),
                    source: Box::new(ConfigError::MissingKey("prompts.node_types".into())),
                },
                true,
            ),
            (
                ProfileResolveError::UnpromptedUnitKinds {
                    kinds: vec!["code.Macro".into()],
                },
                true,
            ),
            (
                ProfileResolveError::Taxonomy(ConfigError::MissingKey("prompts.node_types".into())),
                false,
            ),
            (
                ProfileResolveError::Settings(SettingsError::CorruptRow("torn".into())),
                false,
            ),
            (
                ProfileResolveError::Group(PromptGroupError::InUse {
                    name: name("math-books"),
                    templates: Vec::new(),
                }),
                false,
            ),
        ]
    }

    /// A new variant fails to compile here, so it cannot join the enum without
    /// a row above.
    fn variant_index(err: &ProfileResolveError) -> usize {
        match err {
            ProfileResolveError::Name { .. } => 0,
            ProfileResolveError::MissingGroup { .. } => 1,
            ProfileResolveError::MissingTemplate { .. } => 2,
            ProfileResolveError::BlankTemplate { .. } => 3,
            ProfileResolveError::UnservableTemplate { .. } => 4,
            ProfileResolveError::UndeclaredKind { .. } => 5,
            ProfileResolveError::UnpromptedUnitKinds { .. } => 6,
            ProfileResolveError::Taxonomy(_) => 7,
            ProfileResolveError::Settings(_) => 8,
            ProfileResolveError::Group(_) => 9,
        }
    }

    #[test]
    fn every_variant_lands_on_its_declared_side() {
        let cases = every_variant_with_its_side();
        let covered: BTreeSet<usize> = cases.iter().map(|(e, _)| variant_index(e)).collect();
        assert_eq!(
            covered,
            (0..10).collect::<BTreeSet<_>>(),
            "the table must hold exactly one row per variant"
        );
        for (err, refusal) in &cases {
            assert_eq!(
                err.is_declaration_refusal(),
                *refusal,
                "{err:?} is on the wrong side"
            );
        }
    }

    /// The builder's kinds are inside the coverage check's universe, not only
    /// the parser's — with no language declaration at all the artifact node is
    /// still minted, and a declared container label resolves through the
    /// namespace fallback whatever word the user chose for it.
    fn shipped() -> Taxonomy {
        Taxonomy::shipped().expect("the shipped taxonomy reads")
    }

    #[test]
    fn the_coverage_check_ranges_over_the_kinds_the_builder_mints() {
        let taxonomy = shipped();
        for raw in [
            hylla_ingest::builder::ARTIFACT_KIND,
            "container.a_label_no_grammar_spells",
        ] {
            let coordinate = taxonomy
                .required_coordinate_for_kind(raw, "summarize")
                .unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert!(coordinate.is_some(), "{raw} reaches no prompt coordinate");
        }
        check_summarized_kind_coverage(&taxonomy, &[], &Default::default(), "summarize")
            .expect("the artifact node alone must already be covered");
    }

    /// THE REVERSE OF THE COVERAGE GATE. The gate demands a body at every
    /// coordinate the taxonomy requires, so a coordinate no minted kind can
    /// reach is a body an operator must write for a node that cannot exist.
    ///
    /// Ranges over EVERY demanded coordinate, never one namespace's: a filter
    /// narrowed to `code.` leaves every document key demanding a body with
    /// nothing checking that anything mints it. The document half of the minted
    /// universe comes from [`hylla_ingest::builder::DOC_SUMMARIZED_KINDS`],
    /// whose own bound that constant states.
    #[tokio::test]
    async fn every_demanded_coordinate_is_reachable_from_a_kind_ingest_mints() {
        let db = settings().await;
        db.seed_default_ingest_declarations()
            .await
            .expect("seed the shipped unit declarations");
        let rules = db.unit_rules_all().await.expect("read the unit rules");
        let containers = db
            .unit_language_containers()
            .await
            .expect("read the declared containers");
        let taxonomy = shipped();

        let mut minted = summarized_kinds(&rules, &containers);
        minted.extend(
            hylla_ingest::builder::DOC_SUMMARIZED_KINDS
                .iter()
                .map(|k| (*k).to_owned()),
        );
        let mut reachable = BTreeSet::new();
        for raw in minted {
            if let Some(coordinate) = taxonomy
                .required_coordinate_for_kind(&raw, SUMMARIZE_ACTION)
                .unwrap_or_else(|e| panic!("{raw}: {e}"))
            {
                reachable.insert(coordinate);
            }
        }
        assert!(
            !reachable.is_empty(),
            "no kind resolved, so the assertion below is vacuous"
        );

        let demanded: Vec<_> = taxonomy
            .required_coordinates()
            .into_iter()
            .filter(|coordinate| !reachable.contains(coordinate))
            .collect();
        assert!(
            demanded.is_empty(),
            "the gate demands bodies no minted kind reaches: {demanded:?}"
        );
    }

    /// Declares `group` and gives every required coordinate a body carrying
    /// `mark`, so two profiles covering the same coordinates stay
    /// distinguishable by BODY rather than by count.
    async fn seed_full_profile(db: &SettingsDb, group: &ProfileName, mark: &str) {
        db.group_create(group).await.expect("create profile");
        for (node_type, action) in shipped().required_coordinates() {
            db.prompt_upsert(
                group,
                &node_type,
                &action,
                &format!("{mark}: {node_type}/{action}"),
            )
            .await
            .expect("seed body");
        }
    }

    /// The positive half, accept-versus-control: two profiles cover the same
    /// coordinates with different bodies, so only reading the BODY back can
    /// tell which one the declaration selected.
    #[tokio::test]
    async fn a_declared_profile_resolves_its_own_bodies_not_another_profiles() {
        let db = settings().await;
        let accept = name("math-books");
        let control = name("rust-project");
        seed_full_profile(&db, &accept, "accept").await;
        seed_full_profile(&db, &control, "control").await;

        let resolved = resolve_declared_profile(&shipped(), &db, "math-books")
            .await
            .expect("a fully covered profile resolves");
        let controlled = resolve_declared_profile(&shipped(), &db, "rust-project")
            .await
            .expect("the control profile resolves too");

        assert_eq!(resolved.group(), &accept);
        assert_eq!(controlled.group(), &control);
        assert!(!resolved.is_empty(), "the taxonomy requires coordinates");
        for (node_type, action) in shipped().required_coordinates() {
            let selected = resolved.body(&node_type, &action);
            let other = controlled.body(&node_type, &action);
            // The control on the oracle itself: identical bodies could not tell
            // a right selection from a wrong one.
            assert_ne!(
                selected, other,
                "{node_type}/{action} is seeded identically in both profiles"
            );
            assert_eq!(
                selected,
                Some(format!("accept: {node_type}/{action}").as_str()),
                "{node_type}/{action} came from the wrong profile"
            );
        }
    }

    /// The refusal names the profile AND every coordinate it holds no body for.
    #[tokio::test]
    async fn a_profile_missing_one_body_refuses_naming_the_profile_and_the_node_type() {
        let db = settings().await;
        let group = name("math-books");
        seed_full_profile(&db, &group, "accept").await;
        let (node_type, action) = shipped()
            .required_coordinates()
            .into_iter()
            .next()
            .expect("the taxonomy requires at least one coordinate");
        db.prompt_delete(&group, &node_type, &action)
            .await
            .expect("delete one body");

        let err = resolve_declared_profile(&shipped(), &db, "math-books")
            .await
            .expect_err("a profile missing a required body cannot serve an ingest");

        match &err {
            ProfileResolveError::MissingTemplate {
                group: named,
                missing,
            } => {
                assert_eq!(named, &group);
                assert_eq!(
                    missing.as_slice(),
                    &[MissingBody {
                        node_type: node_type.clone(),
                        action: action.clone()
                    }]
                );
            }
            other => panic!("expected a missing-template refusal, got {other:?}"),
        }
        let rendered = err.to_string();
        assert!(rendered.contains("math-books"), "{rendered}");
        assert!(rendered.contains(&node_type), "{rendered}");
    }

    /// An undeclared profile is its own refusal: creating it and writing a body
    /// under it are different fixes.
    #[tokio::test]
    async fn an_undeclared_profile_is_refused_as_a_missing_profile() {
        let db = settings().await;

        let err = resolve_declared_profile(&shipped(), &db, "math-books")
            .await
            .expect_err("no such profile");

        assert!(
            matches!(&err, ProfileResolveError::MissingGroup { group } if group == &name("math-books")),
            "got {err:?}"
        );
    }

    /// EXACT after NFC (DL-266): a case variant is a DIFFERENT profile and is
    /// refused, never folded onto the declared one's bodies.
    #[tokio::test]
    async fn a_case_variant_is_a_different_profile_and_is_refused() {
        let db = settings().await;
        seed_full_profile(&db, &name("math-books"), "accept").await;

        let err = resolve_declared_profile(&shipped(), &db, "Math-Books")
            .await
            .expect_err("case folding would silently serve another profile's bodies");

        assert!(
            matches!(&err, ProfileResolveError::MissingGroup { group } if group.as_str() == "Math-Books"),
            "got {err:?}"
        );
    }

    /// A body carrying bytes and instructing nothing never reaches a row: the
    /// store refuses it under the same rule this resolver reads by, so the
    /// operator learns at the edit rather than at the ingest that consumes it.
    /// Three shapes, the last of which a stored-bytes check cannot see because
    /// it is not empty until the render cut is applied.
    ///
    /// [`ProfileResolveError::BlankTemplate`] survives the guard for the row it
    /// never saw — `settings.db` is a file, and a hand-edited row is still a
    /// row.
    #[tokio::test]
    async fn a_body_that_renders_to_nothing_is_refused_before_it_is_stored() {
        for body in [
            String::new(),
            "   \n\t ".to_owned(),
            format!("WHY: for the editor.{}  ", hylla_llm::fence::CLAUSE_MARKER),
        ] {
            let db = settings().await;
            let group = name("math-books");
            seed_full_profile(&db, &group, "accept").await;
            let (node_type, action) = shipped()
                .required_coordinates()
                .into_iter()
                .next()
                .expect("the taxonomy requires at least one coordinate");

            let err = db
                .prompt_upsert(&group, &node_type, &action, &body)
                .await
                .expect_err("a template that says nothing is not a template");
            assert!(
                matches!(err, SettingsError::BlankPromptTemplate { .. }),
                "{body:?} was stored: {err:?}"
            );
            let rendered = err.to_string();
            assert!(rendered.contains("math-books"), "{rendered}");
            assert!(rendered.contains(&node_type), "{rendered}");

            // The refusal left the profile serving, rather than half-writing it.
            resolve_declared_profile(&shipped(), &db, "math-books")
                .await
                .expect("the refused write left the seeded body in place");
            assert_eq!(
                db.prompt_get(&group, &node_type, &action)
                    .await
                    .expect("the seeded row")
                    .template,
                format!("accept: {node_type}/{action}")
            );
        }
    }

    /// The write refuses EXACTLY what the reader refuses. Stored, then read
    /// back through the resolver: the unfenced body never reaches a row, and
    /// the fenced control does and resolves to itself.
    ///
    /// [`ProfileResolveError::UnservableTemplate`] survives the guard for the
    /// row it never saw — `settings.db` is a file, and a hand-edited row is
    /// still a row.
    #[tokio::test]
    async fn a_body_the_render_path_refuses_never_reaches_a_row() {
        use hylla_llm::fence::{CLAUSE_MARKER, HYLLA_DATA_CLOSE, HYLLA_DATA_OPEN, UNTRUSTED_SLOT};
        let db = settings().await;
        let group = name("math-books");
        seed_full_profile(&db, &group, "accept").await;
        let (node_type, action) = shipped()
            .required_coordinates()
            .into_iter()
            .next()
            .expect("the taxonomy requires at least one coordinate");

        let err = db
            .prompt_upsert(
                &group,
                &node_type,
                &action,
                &format!("summarize this: {UNTRUSTED_SLOT}"),
            )
            .await
            .expect_err("a body the render path refuses is not a template");
        assert!(
            matches!(err, SettingsError::UnservablePromptTemplate { .. }),
            "{err:?}"
        );
        // The refusal left the profile serving, rather than half-writing it.
        let resolved = resolve_declared_profile(&shipped(), &db, "math-books")
            .await
            .expect("the refused write left the seeded body in place");
        assert_eq!(
            resolved.body(&node_type, &action),
            Some(format!("accept: {node_type}/{action}").as_str())
        );

        let fenced = format!(
            "editor note\n{CLAUSE_MARKER}summarize the fenced node.\n\
             {HYLLA_DATA_OPEN}\n{UNTRUSTED_SLOT}\n{HYLLA_DATA_CLOSE}"
        );
        db.prompt_upsert(&group, &node_type, &action, &fenced)
            .await
            .expect("the same body inside its fence is a template");
        assert_eq!(
            resolve_declared_profile(&shipped(), &db, "math-books")
                .await
                .expect("a fenced body resolves")
                .body(&node_type, &action),
            Some(fenced.as_str())
        );
    }

    /// An unusable declaration is refused before any lookup, naming what was
    /// declared.
    #[tokio::test]
    async fn a_blank_declaration_is_refused_by_name() {
        let db = settings().await;

        let err = resolve_declared_profile(&shipped(), &db, "   ")
            .await
            .expect_err("a blank profile key names nothing");

        assert!(
            matches!(&err, ProfileResolveError::Name { declared, .. } if declared == "   "),
            "got {err:?}"
        );
    }

    /// The raw kind both override tests move. Shipped as `code.function` /
    /// `function`, so any other value read back came from a declaration.
    const OVERRIDDEN_RAW: &str = "code.function_item";

    /// The coordinate the shipped declaration files `OVERRIDDEN_RAW` under. Read
    /// off the shipped taxonomy rather than restated, so a change to the
    /// declaration cannot leave these tests asserting a spelling nothing uses.
    fn shipped_coordinate() -> (String, String) {
        shipped()
            .required_coordinate_for_kind(OVERRIDDEN_RAW, SUMMARIZE)
            .expect("the shipped taxonomy reads")
            .expect("a function is summarized")
    }

    const SUMMARIZE: &str = "summarize";

    /// THE §1 ROUTE: a `hylla.toml` redeclaration reaches the taxonomy and
    /// CHANGES what the kind resolves to. Control is the same taxonomy built
    /// with no file, which must keep the shipped coordinate — without it a
    /// declaration that did nothing would look identical to one that worked.
    #[tokio::test]
    async fn a_toml_declaration_overrides_the_shipped_kind_and_the_shipped_one_is_the_control() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml"))
            .expect("utf8 config path");
        std::fs::write(
            &path,
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"operator-fn\", \
             required = [{ action = \"summarize\", key = \"operator.function\" }] }]\n",
        )
        .expect("write declaration");

        let declared = Taxonomy::resolve(Some(path.as_path()), None)
            .await
            .expect("the declaration reads");

        assert_eq!(
            declared
                .required_coordinate_for_kind(OVERRIDDEN_RAW, SUMMARIZE)
                .expect("resolves"),
            Some(("operator.function".to_owned(), SUMMARIZE.to_owned())),
            "the TOML declaration did not reach the taxonomy"
        );
        assert_ne!(shipped_coordinate().0, "operator.function");

        // Whole-table precedence would leave the file's ONE kind as the entire
        // taxonomy, so every other coordinate must survive it.
        let coordinates = declared.required_coordinates();
        assert!(
            coordinates.contains(&("operator.function".to_owned(), SUMMARIZE.to_owned())),
            "the declared coordinate is missing from the union"
        );
        assert!(
            coordinates.len() > 1,
            "redeclaring one kind deleted every other: {coordinates:?}"
        );
        for raw in [
            hylla_ingest::builder::ARTIFACT_KIND,
            "code.mod_item",
            hylla_ingest::builder::PAGED_PAGE_KIND,
        ] {
            assert!(
                declared
                    .required_coordinate_for_kind(raw, SUMMARIZE)
                    .expect("resolves")
                    .is_some(),
                "{raw} lost its shipped declaration"
            );
        }
    }

    /// THE STORED ROUTE: a settings.db row shadows both the file and the
    /// shipped defaults, so a running process honours an edit with no restart
    /// and no file access. Accept-versus-control on the same key in one run.
    #[tokio::test]
    async fn a_stored_row_overrides_the_shipped_kind_and_wins_over_a_toml_declaration() {
        let db = settings().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml"))
            .expect("utf8 config path");
        std::fs::write(
            &path,
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"file-fn\", \
             required = [{ action = \"summarize\", key = \"file.function\" }] }]\n",
        )
        .expect("write declaration");
        db.prompt_node_type_upsert(
            OVERRIDDEN_RAW,
            &hylla_config::NodeType {
                semantic: "stored-fn".to_owned(),
                required: vec![hylla_config::RequiredPrompt {
                    action: SUMMARIZE.to_owned(),
                    key: "stored.function".to_owned(),
                }],
            },
        )
        .await
        .expect("store the declaration");

        let taxonomy = Taxonomy::resolve(Some(path.as_path()), Some(&db))
            .await
            .expect("every layer reads");

        assert_eq!(
            taxonomy
                .required_coordinate_for_kind(OVERRIDDEN_RAW, SUMMARIZE)
                .expect("resolves"),
            Some(("stored.function".to_owned(), SUMMARIZE.to_owned())),
            "the stored row did not win over the file layer"
        );
        assert!(
            taxonomy
                .required_coordinates()
                .contains(&("stored.function".to_owned(), SUMMARIZE.to_owned()))
        );
        assert_ne!(shipped_coordinate().0, "stored.function");
    }

    /// A stored row for a kind NO layer below declares: the union must carry it,
    /// or a profile could be accepted at ingest and then meet a node whose
    /// coordinate it holds no body for.
    #[tokio::test]
    async fn a_stored_row_for_an_undeclared_kind_joins_the_required_coordinates() {
        let db = settings().await;
        let raw = "widget.Thing";
        assert!(
            shipped()
                .required_coordinate_for_kind(raw, SUMMARIZE)
                .is_err(),
            "{raw} is already declared, so declaring it proves nothing"
        );
        db.prompt_node_type_upsert(
            raw,
            &hylla_config::NodeType {
                semantic: "widget".to_owned(),
                required: vec![hylla_config::RequiredPrompt {
                    action: SUMMARIZE.to_owned(),
                    key: "widget.thing".to_owned(),
                }],
            },
        )
        .await
        .expect("store the declaration");

        let taxonomy = Taxonomy::resolve(None, Some(&db))
            .await
            .expect("every layer reads");

        assert_eq!(
            taxonomy
                .required_coordinate_for_kind(raw, SUMMARIZE)
                .expect("resolves"),
            Some(("widget.thing".to_owned(), SUMMARIZE.to_owned()))
        );
        assert!(
            taxonomy
                .required_coordinates()
                .contains(&("widget.thing".to_owned(), SUMMARIZE.to_owned())),
            "a stored-only kind is invisible to the coverage enumeration"
        );
    }

    /// THE SHARED ENTRY POINT: an omitted declaration resolves the profile the
    /// artifact was last ingested under, and a declaration names its own. The
    /// control is a SECOND artifact with no recorded pin, which must resolve to
    /// nothing under the same call — without it "recorded" and "any profile at
    /// all" are indistinguishable.
    #[tokio::test]
    async fn the_shared_entry_point_keeps_a_recorded_profile_and_takes_a_declared_one() {
        let db = settings().await;
        let group = name("math-books");
        seed_full_profile(&db, &group, "accept").await;
        let pinned = hylla_model::ArtifactRef::new("github.com/hylla-io/pinned", "main")
            .expect("artifact ref");
        let unpinned = hylla_model::ArtifactRef::new("github.com/hylla-io/unpinned", "main")
            .expect("artifact ref");
        db.artifact_prompt_profile_set(pinned.artifact_id.as_str(), pinned.branch.as_str(), &group)
            .await
            .expect("record the pin");

        let resolve = async |artifact: &hylla_model::ArtifactRef, declared: Option<&str>| {
            resolve_ingest_profile(
                &shipped(),
                &db,
                artifact,
                declared,
                &[],
                &Default::default(),
                SUMMARIZE,
            )
            .await
        };

        assert_eq!(
            resolve(&pinned, None)
                .await
                .expect("the recorded profile resolves")
                .map(|p| p.group().as_str().to_owned()),
            Some("math-books".to_owned())
        );
        assert!(
            resolve(&unpinned, None)
                .await
                .expect("an unpinned artifact resolves")
                .is_none(),
            "an artifact nobody pinned reached for a profile"
        );
        assert_eq!(
            resolve(&unpinned, Some("math-books"))
                .await
                .expect("a declared profile resolves")
                .map(|p| p.group().as_str().to_owned()),
            Some("math-books".to_owned())
        );
        assert!(
            resolve(&unpinned, Some("no-such-profile")).await.is_err(),
            "an undeclared profile was accepted"
        );
    }
}
