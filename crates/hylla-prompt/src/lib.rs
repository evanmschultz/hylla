//! The profile an ingest DECLARES, resolved against the bodies that profile
//! holds in settings.db.
//!
//! # Why a crate of its own
//!
//! Prompt templates key on `(profile, node_type, action)`, and until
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
//! # Bound: this ingest, and nothing else
//!
//! The ingest walks and parses every file before the first write, so the kinds
//! one ingest will summarize are known then ([`hylla_ingest::plan_kinds`]). The
//! gate ([`IngestPromptGate`]) runs on that plan inside the pipeline, after the
//! walk and before the first write, and asks the profile for a body at each
//! planned kind's coordinate — never at a coordinate this ingest cannot reach.
//! A math-books profile never needs a `code.*` body.
//!
//! The gate is SYNCHRONOUS: the profile's bodies and every other profile's
//! holdings are read once, before the ingest starts, so the gate cannot fault
//! on a store mid-ingest. The per-node path reads the ONE coordinate its node
//! needs ([`resolve_node_body`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use hylla_config::{ConfigError, NodeType};
use hylla_ingest::{ArtifactTypeCover, IngestPlan, KindSource, PlanGate, PlanRefusal};
use hylla_settings::{
    ArtifactTypeError, ComponentSeed, ProfileName, ProfileNameError, PromptGroupError, SettingsDb,
    SettingsError, ShippedPromptLayer,
};

/// The action half of the coordinate every summary prompt is filed under.
///
/// Here rather than in one host: all three ingest hosts and the enrichment feed
/// pass it to the same resolution, and a host spelling it itself would look up a
/// coordinate nothing files a body at.
pub const SUMMARIZE_ACTION: &str = "summarize";

/// One planned kind that needs a coordinate, and what brought it into the
/// ingest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeededBy {
    /// The raw kind the builders will mint.
    pub kind: String,
    /// The languages or formats that brought it in.
    pub brought_in_by: Vec<KindSource>,
}

/// One `(node_type, action)` coordinate a declared profile holds no usable
/// body for.
///
/// Carries what the user needs to fix it without a second lookup: the kinds
/// that need it, the files that brought them in, and the saved profiles that
/// already hold a body for the key. The last two are empty on the per-node
/// path, which has no walk to name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingBody {
    /// Semantic node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// The planned kinds that need this coordinate.
    pub needed_by: Vec<NeededBy>,
    /// Other saved profiles holding a usable body at this coordinate.
    pub held_by: Vec<ProfileName>,
}

impl MissingBody {
    /// A coordinate with no ingest context.
    #[must_use]
    pub fn bare(node_type: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            node_type: node_type.into(),
            action: action.into(),
            needed_by: Vec::new(),
            held_by: Vec::new(),
        }
    }
}

impl fmt::Display for MissingBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.node_type, self.action)?;
        if self.needed_by.is_empty() {
            return Ok(());
        }
        f.write_str(" — needed by ")?;
        for (i, need) in self.needed_by.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{} (", need.kind)?;
            for (j, source) in need.brought_in_by.iter().enumerate() {
                if j > 0 {
                    f.write_str(" and ")?;
                }
                write!(f, "{source}")?;
            }
            f.write_str(")")?;
        }
        if self.held_by.is_empty() {
            f.write_str(" — in no saved profile")
        } else {
            f.write_str(" — saved in ")?;
            for (i, group) in self.held_by.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{}", group.as_str())?;
            }
            Ok(())
        }
    }
}

/// Every missing coordinate of one resolution, rendered one per line so an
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

    fn sorted(mut bodies: Vec<MissingBody>) -> Self {
        bodies.sort_by(|a, b| (&a.node_type, &a.action).cmp(&(&b.node_type, &b.action)));
        Self(bodies)
    }
}

impl fmt::Display for MissingBodies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for missing in &self.0 {
            write!(f, "\n  - {missing}")?;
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
    /// The profile exists and holds no body at coordinates this ingest's
    /// planned kinds reach. Never satisfied from another profile: the refusal
    /// names the profiles holding one, and the user chooses.
    #[error("prompt profile \"{}\" has no body for:{missing}", group.as_str())]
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
    #[error("prompt profile \"{}\" has an empty body for:{blank}", group.as_str())]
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
    #[error(
        "prompt profile \"{}\" has a body that cannot render for:{unservable}",
        group.as_str()
    )]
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
    /// This ingest will summarize these kinds, and the prompt taxonomy asks
    /// nothing of them — a namespace fallback absorbed them. Every such node
    /// would reach an agent with no prompt at all.
    #[error(
        "summarized node kinds with no prompt in the taxonomy: {}; declare each in prompts.node_types",
        kinds.join(", ")
    )]
    UnpromptedUnitKinds {
        /// Every raw kind that missed, sorted.
        kinds: Vec<String>,
    },
    /// The ingest named an artifact type the registry does not hold.
    #[error(
        "Artifact type \"{name}\" is not declared.\nDeclared types: {}.",
        declared.join(", ")
    )]
    UndeclaredArtifactType {
        /// The type as the caller spelled it.
        name: String,
        /// Every declared type, ascending.
        declared: Vec<String>,
    },
    /// The artifact type declares no splitter and size: a row
    /// an earlier release wrote that nobody has declared them on since.
    #[error(
        "Artifact type \"{artifact_type}\" declares no splitter and size, so its break points \
         are unknown. Nothing was ingested.\nDeclare `splitter` and `split_max_chars` on the \
         type, then ingest again."
    )]
    TypeDeclaresNoSplit {
        /// The declared type.
        artifact_type: String,
    },
    /// The prompt set does not declare the artifact type as one it serves.
    #[error(
        "Prompt set \"{set}\" does not serve type \"{artifact_type}\".\nIt serves: {}.\nPick a set \
         that serves {artifact_type}, or add {artifact_type} to what this set serves.",
        if serves.is_empty() { "nothing".to_owned() } else { serves.join(", ") }
    )]
    PromptSetWrongType {
        /// The prompt set, normalized.
        set: String,
        /// The declared type.
        artifact_type: String,
        /// Every type the set serves.
        serves: Vec<String>,
    },
    /// The node-type taxonomy itself could not be read.
    #[error("the prompt node-type taxonomy could not be read: {0}")]
    Taxonomy(#[from] ConfigError),
    /// A stored node-type row, one layer of the taxonomy, could not be read.
    #[error("the prompt node-type taxonomy could not be read from settings.db: {0}")]
    StoredTaxonomy(SettingsError),
    /// Reading a template row failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Reading the profile registry failed for a reason other than absence.
    #[error(transparent)]
    Group(PromptGroupError),
    /// The shipped prompt definitions did not parse: a build defect, never the
    /// caller's declaration.
    #[error("the shipped prompt definitions could not be read: {0}")]
    Shipped(Box<hylla_workflow::SeedError>),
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
            | Self::UnpromptedUnitKinds { .. }
            | Self::UndeclaredArtifactType { .. }
            | Self::TypeDeclaresNoSplit { .. }
            | Self::PromptSetWrongType { .. } => true,
            Self::Taxonomy(_)
            | Self::StoredTaxonomy(_)
            | Self::Settings(_)
            | Self::Group(_)
            | Self::Shipped(_) => false,
        }
    }
}

/// Whether a stored body can be served: it instructs something once the
/// editor-facing WHY is cut, and its fence encloses its slot.
fn servable(body: &str) -> Result<(), BodyDefect> {
    // Judged on what a model would SEE: a body that is only a WHY carries bytes
    // and instructs nothing. Both arms exist for the row the store never saw —
    // `settings.db` is a file, and a hand-edited row is still a row.
    if hylla_llm::fence::instructs_nothing(body) {
        return Err(BodyDefect::Blank);
    }
    if hylla_llm::prompts::render::check_body(body).is_err() {
        return Err(BodyDefect::Unservable);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyDefect {
    Blank,
    Unservable,
}

/// A declared profile, every body it holds, and which OTHER saved profiles
/// hold a usable body at each coordinate.
///
/// Carries the BODIES, not a count: the property a declaration has to be able
/// to prove is that THIS profile's body was selected, and two profiles covering
/// the same coordinates are indistinguishable by count. The other profiles'
/// holdings are read here, once, so a refusal can name where a missing body
/// already lives without a store read inside the ingest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfile {
    group: ProfileName,
    bodies: BTreeMap<(String, String), String>,
    holders: BTreeMap<(String, String), Vec<ProfileName>>,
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

    /// How many coordinates this profile holds a body for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    /// Whether the profile holds no body at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    fn held_by(&self, coordinate: &(String, String)) -> Vec<ProfileName> {
        self.holders.get(coordinate).cloned().unwrap_or_default()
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
/// declaration and the environment.
///
/// A serve resolves a taxonomy once per NODE, and neither layer can change
/// while it runs, while a STORED row is honoured on the next resolution.
/// Holding this and re-reading only the stored rows keeps the layering and the
/// parse off the hot path.
#[derive(Debug, Clone)]
pub struct TaxonomyDeclaration(hylla_config::DeclaredTaxonomy);

impl TaxonomyDeclaration {
    /// Reads the shipped declaration and the environment.
    ///
    /// # Errors
    /// [`ProfileResolveError::Taxonomy`] when a layer does not read.
    pub fn resolve() -> Result<Self, ProfileResolveError> {
        Ok(Self(hylla_config::DeclaredTaxonomy::resolve()?))
    }
}

/// Every stored node-type row; none without a settings.db. A row that does not
/// read is a taxonomy fault, named as one, never a generic store error.
async fn stored_node_types(
    settings: Option<&SettingsDb>,
) -> Result<BTreeMap<String, hylla_config::NodeType>, ProfileResolveError> {
    match settings {
        Some(db) => db
            .prompt_node_types()
            .await
            .map_err(ProfileResolveError::StoredTaxonomy),
        None => Ok(BTreeMap::new()),
    }
}

impl Taxonomy {
    /// The union of an already-read declaration with the stored layer, read NOW.
    ///
    /// # Errors
    /// [`ProfileResolveError::StoredTaxonomy`] when the stored rows do not read;
    /// [`ProfileResolveError::Taxonomy`] when a kind does not layer.
    pub async fn over(
        declaration: &TaxonomyDeclaration,
        settings: Option<&SettingsDb>,
    ) -> Result<Self, ProfileResolveError> {
        let stored = stored_node_types(settings).await?;
        Ok(Self {
            union: declaration.0.union(&stored)?,
        })
    }

    /// Reads the shipped defaults, the environment and every stored row into
    /// one resolved taxonomy.
    ///
    /// # Errors
    /// [`ProfileResolveError::Taxonomy`] when a layer does not read;
    /// [`ProfileResolveError::StoredTaxonomy`] when the stored rows do not.
    pub async fn resolve(settings: Option<&SettingsDb>) -> Result<Self, ProfileResolveError> {
        let stored = stored_node_types(settings).await?;
        Ok(Self {
            union: hylla_config::resolve_prompt_taxonomy(&stored)?,
        })
    }

    /// The shipped declaration alone — for a caller with no settings.db, which
    /// is every test that is not about layering.
    ///
    /// # Errors
    /// As [`Self::resolve`].
    pub fn shipped() -> Result<Self, ProfileResolveError> {
        Ok(Self {
            union: hylla_config::resolve_prompt_taxonomy(&BTreeMap::new())?,
        })
    }

    /// Every `(registry key, action)` some declared kind requires a body for,
    /// deduplicated: many raw kinds may require one key, and that is ONE
    /// coordinate, not many.
    ///
    /// For an editor or fixture enumerating the whole taxonomy. No gate demands
    /// all of these: an ingest owes a body only at the coordinates its own
    /// planned kinds reach ([`IngestPromptGate`]).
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
    /// The whole per-NODE half of the key turns on this: a body is selected by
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

/// The prompt check one ingest runs on its own plan: a usable body for every
/// kind it will summarize, and nothing else.
///
/// ONE implementation, installed by every ingest host through
/// [`resolve_ingest_declaration`]. The pipeline runs it after the walk and before
/// the first write, on a plan built from the pipeline's OWN unit rules and
/// containers, so the gate and the builders judge one declaration.
#[derive(Debug, Clone)]
pub struct IngestPromptGate {
    taxonomy: Taxonomy,
    profile: ResolvedProfile,
    action: String,
}

impl IngestPromptGate {
    /// The profile this ingest will be summarized under.
    #[must_use]
    pub fn profile(&self) -> &ResolvedProfile {
        &self.profile
    }

    /// The normalized profile key, for recording against the artifact.
    #[must_use]
    pub fn group(&self) -> &ProfileName {
        self.profile.group()
    }

    /// Refuses unless the profile holds a usable body at the coordinate of
    /// every kind `plan` will summarize.
    ///
    /// # Errors
    /// In this order, so the first fix named is the one that unblocks the rest:
    /// [`ProfileResolveError::UndeclaredKind`] for a planned kind the taxonomy
    /// cannot resolve at all; [`ProfileResolveError::UnpromptedUnitKinds`] for
    /// planned kinds a namespace fallback absorbed; then
    /// [`ProfileResolveError::MissingTemplate`],
    /// [`ProfileResolveError::BlankTemplate`] and
    /// [`ProfileResolveError::UnservableTemplate`], each naming every coordinate,
    /// the kinds and files that need it, and the saved profiles holding one.
    pub fn check_plan(&self, plan: &IngestPlan) -> Result<(), ProfileResolveError> {
        let mut needs: BTreeMap<(String, String), Vec<NeededBy>> = BTreeMap::new();
        let mut unprompted = Vec::new();
        for (kind, sources) in plan.kinds() {
            match self
                .taxonomy
                .required_coordinate_for_kind(kind, &self.action)?
            {
                Some(coordinate) => needs.entry(coordinate).or_default().push(NeededBy {
                    kind: kind.to_owned(),
                    brought_in_by: sources.iter().cloned().collect(),
                }),
                None => unprompted.push(kind.to_owned()),
            }
        }
        if !unprompted.is_empty() {
            return Err(ProfileResolveError::UnpromptedUnitKinds { kinds: unprompted });
        }

        let mut missing = Vec::new();
        let mut blank = Vec::new();
        let mut unservable = Vec::new();
        for (coordinate, needed_by) in needs {
            let defect = match self.profile.body(&coordinate.0, &coordinate.1) {
                None => &mut missing,
                Some(body) => match servable(body) {
                    Ok(()) => continue,
                    Err(BodyDefect::Blank) => &mut blank,
                    Err(BodyDefect::Unservable) => &mut unservable,
                },
            };
            let held_by = self.profile.held_by(&coordinate);
            let (node_type, action) = coordinate;
            defect.push(MissingBody {
                node_type,
                action,
                needed_by,
                held_by,
            });
        }

        // ABSENCE FIRST: a profile nobody has written bodies for would otherwise
        // be reported by whichever defect the first coordinate happened to carry.
        let group = self.profile.group.clone();
        if !missing.is_empty() {
            return Err(ProfileResolveError::MissingTemplate {
                group,
                missing: MissingBodies::sorted(missing),
            });
        }
        if !blank.is_empty() {
            return Err(ProfileResolveError::BlankTemplate {
                group,
                blank: MissingBodies::sorted(blank),
            });
        }
        if !unservable.is_empty() {
            return Err(ProfileResolveError::UnservableTemplate {
                group,
                unservable: MissingBodies::sorted(unservable),
            });
        }
        Ok(())
    }
}

impl PlanGate for IngestPromptGate {
    fn check(&self, plan: &IngestPlan) -> Result<(), PlanRefusal> {
        self.check_plan(plan).map_err(PlanRefusal::from)
    }
}

/// Re-exported, never re-spelled: the store judges a body by the same call, and
/// a second arrangement rule here is how a row gets written that nothing serves.
pub use hylla_llm::prompts::render::render_node_prompt;

/// Every shipped prompt component: the layer ingest resolves beneath the rows,
/// and so the layer every prompt write must be judged against.
///
/// # Errors
/// [`ProfileResolveError::Shipped`] when the compiled-in definitions do not
/// parse — a build defect.
pub fn shipped_components() -> Result<&'static [ComponentSeed], ProfileResolveError> {
    hylla_workflow::shipped_prompt_components()
        .map_err(|e| ProfileResolveError::Shipped(Box::new(e)))
}

/// The shipped prompt definitions standing beneath `settings`' rows: a fresh install resolves them with no seeding step, a stored row
/// shadows one, and a user's deletion hides one.
async fn shipped_layer(settings: &SettingsDb) -> Result<ShippedPromptLayer, ProfileResolveError> {
    Ok(settings.prompt_shipped_layer(shipped_components()?).await?)
}

/// The normalized key `declared` names, refusing unless a profile exists under
/// it, stored or shipped.
///
/// The registry is consulted on its own and FIRST, so an undeclared profile is
/// reported as such instead of collapsing into a missing-body list.
async fn declared_group(
    settings: &SettingsDb,
    declared: &str,
    shipped: &ShippedPromptLayer,
) -> Result<ProfileName, ProfileResolveError> {
    let group = ProfileName::parse(declared).map_err(|source| ProfileResolveError::Name {
        declared: declared.to_owned(),
        source,
    })?;
    match settings.group_get(&group).await {
        Ok(_) => Ok(group),
        Err(PromptGroupError::NotFound { name }) if shipped.components.contains(&name) => Ok(name),
        Err(PromptGroupError::NotFound { name }) => {
            Err(ProfileResolveError::MissingGroup { group: name })
        }
        Err(PromptGroupError::Settings(source)) => Err(ProfileResolveError::Settings(source)),
        Err(in_use @ PromptGroupError::InUse { .. }) => Err(ProfileResolveError::Group(in_use)),
    }
}

/// The body at one coordinate of `group`: its stored row, else the shipped
/// body standing beneath the store. `Ok(None)` when neither layer holds one.
///
/// # Errors
/// [`ProfileResolveError::Settings`] for a store fault, and
/// [`ProfileResolveError::Shipped`] when the compiled-in definitions do not
/// parse.
pub async fn stored_or_shipped_body(
    settings: &SettingsDb,
    group: &ProfileName,
    node_type: &str,
    action: &str,
) -> Result<Option<String>, ProfileResolveError> {
    match settings.prompt_get(group, node_type, action).await {
        Ok(row) => Ok(Some(row.template)),
        // Read only on a miss: a stored body never needs the shipped one.
        Err(SettingsError::PromptNotFound { .. }) => Ok(shipped_layer(settings)
            .await?
            .body(group, node_type, action)
            .map(str::to_owned)),
        Err(other) => Err(ProfileResolveError::Settings(other)),
    }
}

/// The body ONE node needs, read at that node's own coordinate alone.
///
/// The per-node counterpart of [`IngestPromptGate`], which already proved
/// every coordinate this ingest reaches before anything was written.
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
/// [`ProfileResolveError::MissingTemplate`], [`ProfileResolveError::BlankTemplate`]
/// or [`ProfileResolveError::UnservableTemplate`] for this coordinate,
/// [`ProfileResolveError::UndeclaredKind`] for a kind no layer declares, and
/// [`ProfileResolveError::Settings`] for a store fault.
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
    let missed = || MissingBodies(vec![MissingBody::bare(&node_type, &action)]);
    let Some(template) = stored_or_shipped_body(settings, &group, &node_type, &action).await?
    else {
        return Err(ProfileResolveError::MissingTemplate {
            group,
            missing: missed(),
        });
    };
    match servable(&template) {
        Ok(()) => Ok(Some((node_type, template))),
        Err(BodyDefect::Blank) => Err(ProfileResolveError::BlankTemplate {
            group,
            blank: missed(),
        }),
        Err(BodyDefect::Unservable) => Err(ProfileResolveError::UnservableTemplate {
            group,
            unservable: missed(),
        }),
    }
}

/// Reads the profile an ingest declared: every body it holds, plus which other
/// saved profiles hold a usable body at each coordinate.
///
/// Demands NO coverage: which coordinates a profile owes is decided by the
/// ingest's own walk, in [`IngestPromptGate::check_plan`].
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
/// [`ProfileResolveError::Settings`] or [`ProfileResolveError::Group`] for a
/// storage fault.
pub async fn resolve_declared_profile(
    settings: &SettingsDb,
    declared: &str,
) -> Result<ResolvedProfile, ProfileResolveError> {
    let shipped = shipped_layer(settings).await?;
    let group = declared_group(settings, declared, &shipped).await?;

    let stored = settings
        .prompt_list(None, None)
        .await?
        .items
        .into_iter()
        .map(|row| (row.prompt_group, row.node_type, row.action, row.template));
    // The layer holds only coordinates no row shadows, so the two never
    // collide.
    let layered = shipped
        .bodies
        .into_iter()
        .map(|(g, b)| (g, b.node_type, b.action, b.template));

    let mut bodies = BTreeMap::new();
    let mut holders: BTreeMap<(String, String), Vec<ProfileName>> = BTreeMap::new();
    for (prompt_group, node_type, action, template) in stored.chain(layered) {
        let coordinate = (node_type, action);
        if prompt_group == group {
            bodies.insert(coordinate, template);
        } else if servable(&template).is_ok() {
            holders.entry(coordinate).or_default().push(prompt_group);
        }
    }
    for held in holders.values_mut() {
        held.sort();
    }
    Ok(ResolvedProfile {
        group,
        bodies,
        holders,
    })
}

/// What one ingest DECLARED: its artifact type, and the prompt
/// set it is summarized under, checked against each other.
///
/// Both halves are required. There is no recorded pin read, no per-type
/// default and no `None`: a caller that has not named both has not declared
/// an ingest.
#[derive(Debug, Clone)]
pub struct IngestDeclaration {
    artifact_type: ArtifactTypeCover,
    gate: IngestPromptGate,
}

impl IngestDeclaration {
    /// The declared type: the kinds it covers and its break points.
    #[must_use]
    pub fn artifact_type(&self) -> &ArtifactTypeCover {
        &self.artifact_type
    }

    /// The prompt check this ingest runs on its plan.
    #[must_use]
    pub fn gate(&self) -> &IngestPromptGate {
        &self.gate
    }

    /// The normalized prompt set, for recording against the artifact.
    #[must_use]
    pub fn group(&self) -> &ProfileName {
        self.gate.group()
    }

    /// Installs the type and the prompt gate on `pipeline`: the type's split
    /// is checked before the walk, its coverage and the prompt gate after it,
    /// all before the first write; the type's splitter decides every cut.
    #[must_use]
    pub fn install<S, L, B>(
        &self,
        pipeline: hylla_ingest::IngestPipeline<S, L, B>,
    ) -> hylla_ingest::IngestPipeline<S, L, B>
    where
        S: hylla_storage::Storage + ?Sized,
        L: hylla_doc::DocLoader,
        B: hylla_storage::BlobStore,
    {
        pipeline
            .with_artifact_type(self.artifact_type.clone())
            .with_plan_gate(std::sync::Arc::new(self.gate.clone()))
    }
}

/// Resolves one ingest's declaration: the ONE entry point every ingest host
/// calls, so all three accept the same declarations.
///
/// Reads the store HERE, before the ingest starts, so the checks run on memory
/// after the walk and cannot fault mid-ingest. The cheap refusals come first
/// and cost no walk: an undeclared type, a type with no declared break points,
/// then a prompt set that does not serve it. The type's split is checked
/// against the ingest's own inside the pipeline, before the walk.
///
/// # Errors
/// [`ProfileResolveError::UndeclaredArtifactType`],
/// [`ProfileResolveError::TypeDeclaresNoSplit`],
/// [`ProfileResolveError::Name`], [`ProfileResolveError::MissingGroup`],
/// [`ProfileResolveError::PromptSetWrongType`], or a store fault.
pub async fn resolve_ingest_declaration(
    taxonomy: &Taxonomy,
    settings: &SettingsDb,
    artifact_type: &str,
    prompt_set: &str,
    action: &str,
) -> Result<IngestDeclaration, ProfileResolveError> {
    let undeclared = || async {
        let declared = settings
            .artifact_type_list(None)
            .await?
            .items
            .into_iter()
            .map(|t| t.name.as_str().to_owned())
            .collect();
        Ok::<_, ProfileResolveError>(ProfileResolveError::UndeclaredArtifactType {
            name: artifact_type.to_owned(),
            declared,
        })
    };
    let Ok(type_name) = ProfileName::parse(artifact_type) else {
        return Err(undeclared().await?);
    };
    let declared_type = match settings.artifact_type_get(&type_name).await {
        Ok(t) => t,
        Err(ArtifactTypeError::NotFound { .. }) => return Err(undeclared().await?),
        Err(ArtifactTypeError::Settings(e)) => return Err(ProfileResolveError::Settings(e)),
        Err(other) => {
            return Err(ProfileResolveError::Settings(SettingsError::CorruptRow(
                other.to_string(),
            )));
        }
    };
    let Some(split) = declared_type.split else {
        return Err(ProfileResolveError::TypeDeclaresNoSplit {
            artifact_type: declared_type.name.as_str().to_owned(),
        });
    };
    let shipped = shipped_layer(settings).await?;
    let group = declared_group(settings, prompt_set, &shipped).await?;
    let serves = settings.prompt_group_types(&group).await?;
    if !serves.contains(&declared_type.name) {
        return Err(ProfileResolveError::PromptSetWrongType {
            set: group.as_str().to_owned(),
            artifact_type: declared_type.name.as_str().to_owned(),
            serves: serves.iter().map(|s| s.as_str().to_owned()).collect(),
        });
    }
    Ok(IngestDeclaration {
        artifact_type: ArtifactTypeCover {
            name: declared_type.name.as_str().to_owned(),
            covers: declared_type.covers.into_iter().collect(),
            split,
        },
        gate: IngestPromptGate {
            taxonomy: taxonomy.clone(),
            profile: resolve_declared_profile(settings, group.as_str()).await?,
            action: action.to_owned(),
        },
    })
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
        let bodies = || MissingBodies(vec![MissingBody::bare("code.Function", "summarize")]);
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
                ProfileResolveError::UndeclaredArtifactType {
                    name: "novel".into(),
                    declared: vec!["code".into()],
                },
                true,
            ),
            (
                ProfileResolveError::PromptSetWrongType {
                    set: "books".into(),
                    artifact_type: "code".into(),
                    serves: vec!["ebook".into()],
                },
                true,
            ),
            (
                ProfileResolveError::TypeDeclaresNoSplit {
                    artifact_type: "notes".into(),
                },
                true,
            ),
            (
                ProfileResolveError::Taxonomy(ConfigError::MissingKey("prompts.node_types".into())),
                false,
            ),
            (
                ProfileResolveError::StoredTaxonomy(SettingsError::CorruptRow("torn".into())),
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
            (
                ProfileResolveError::Shipped(Box::new(
                    hylla_workflow::SeedError::UndescribedComponent("x".into()),
                )),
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
            ProfileResolveError::UndeclaredArtifactType { .. } => 10,
            ProfileResolveError::PromptSetWrongType { .. } => 11,
            ProfileResolveError::Shipped(_) => 12,
            ProfileResolveError::TypeDeclaresNoSplit { .. } => 13,
            ProfileResolveError::StoredTaxonomy(_) => 14,
        }
    }

    #[test]
    fn every_variant_lands_on_its_declared_side() {
        let cases = every_variant_with_its_side();
        let covered: BTreeSet<usize> = cases.iter().map(|(e, _)| variant_index(e)).collect();
        assert_eq!(
            covered,
            (0..15).collect::<BTreeSet<_>>(),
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

    fn shipped() -> Taxonomy {
        Taxonomy::shipped().expect("the shipped taxonomy reads")
    }

    /// A declared container label resolves through the namespace fallback
    /// whatever word the user chose for it, and the artifact node every ingest
    /// mints reaches a coordinate of its own.
    #[test]
    fn the_builders_own_kinds_reach_a_prompt_coordinate() {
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
    }

    /// The shipped unit rules and containers, as a seeded install holds them.
    async fn seeded_units() -> (
        hylla_ingest::EmbeddingUnits,
        hylla_ingest::builder::LanguageContainers,
    ) {
        let db = settings().await;
        db.seed_default_ingest_declarations()
            .await
            .expect("seed the shipped unit declarations");
        let units = hylla_ingest::EmbeddingUnits::new(db.unit_rules_all().await.expect("rules"))
            .expect("one declaration per language");
        let containers = db
            .unit_language_containers()
            .await
            .expect("read the declared containers");
        (units, containers)
    }

    /// The plan a walk over `files` (`path`, `source`) produces.
    fn plan_for(
        files: &[(&str, &str)],
        units: &hylla_ingest::EmbeddingUnits,
        containers: &hylla_ingest::builder::LanguageContainers,
    ) -> IngestPlan {
        let walked: Vec<hylla_ingest::WalkedFile> = files
            .iter()
            .map(|(p, _)| {
                let path = camino::Utf8PathBuf::from(*p);
                hylla_ingest::WalkedFile {
                    route: hylla_ingest::router::route(&path).expect("a parseable fixture"),
                    path,
                }
            })
            .collect();
        let read = |path: &camino::Utf8Path| -> std::io::Result<Vec<u8>> {
            files
                .iter()
                .find(|(p, _)| *p == path.as_str())
                .map(|(_, src)| src.as_bytes().to_vec())
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        };
        hylla_ingest::plan_kinds(
            &hylla_ingest::FileParser::new(),
            &walked,
            &read,
            units,
            containers,
        )
        .expect("every fixture file parses")
    }

    const PYTHON: (&str, &str) = ("app/main.py", "def f():\n    return 1\n");
    const TYPESCRIPT: (&str, &str) = ("web/index.ts", "export function f() {\n  return 1;\n}\n");
    const RUST_FNS: (&str, &str) = (
        "src/lib.rs",
        "pub fn a() -> u32 {\n    1\n}\n\npub fn b() {}\n",
    );

    /// A gate over `group` in `db`, under the shipped taxonomy.
    async fn gate(db: &SettingsDb, group: &str) -> IngestPromptGate {
        IngestPromptGate {
            taxonomy: shipped(),
            profile: resolve_declared_profile(db, group)
                .await
                .expect("the profile resolves"),
            action: SUMMARIZE_ACTION.to_owned(),
        }
    }

    /// Every coordinate `plan` reaches, read off an EMPTY profile's refusal —
    /// the gate's own answer to "what does this ingest need".
    async fn needed(plan: &IngestPlan) -> BTreeSet<String> {
        let db = settings().await;
        db.group_create(&name("empty")).await.expect("create");
        match gate(&db, "empty").await.check_plan(plan) {
            Err(ProfileResolveError::MissingTemplate { missing, .. }) => missing
                .as_slice()
                .iter()
                .map(|m| m.node_type.clone())
                .collect(),
            other => panic!("an empty profile must miss every coordinate: {other:?}"),
        }
    }

    /// A mixed Python + TypeScript walk needs EXACTLY those
    /// languages' coordinates plus the artifact's, and nothing from any other
    /// language the taxonomy declares.
    #[tokio::test]
    async fn a_python_and_typescript_walk_needs_exactly_their_coordinates() {
        let (units, containers) = seeded_units().await;
        let mixed = plan_for(&[PYTHON, TYPESCRIPT], &units, &containers);
        let python = plan_for(&[PYTHON], &units, &containers);
        let typescript = plan_for(&[TYPESCRIPT], &units, &containers);

        let need = needed(&mixed).await;
        let mut union = needed(&python).await;
        union.extend(needed(&typescript).await);
        assert_eq!(
            need, union,
            "the mixed walk needs a key neither language brought"
        );
        assert!(need.contains("code.function"), "{need:?}");
        for foreign in [
            "code.impl_block",
            "code.macro",
            "markdown.document",
            "paper.paper",
        ] {
            assert!(
                !need.contains(foreign),
                "{foreign} demanded of py+ts: {need:?}"
            );
        }

        // The accept half: a profile holding exactly that set passes.
        let db = settings().await;
        let group = name("py-ts");
        db.group_create(&group).await.expect("create");
        for key in &need {
            db.prompt_upsert(
                &[],
                &group,
                key,
                SUMMARIZE_ACTION,
                &format!("summarize {key}"),
            )
            .await
            .expect("seed body");
        }
        gate(&db, "py-ts")
            .await
            .check_plan(&mixed)
            .expect("exactly the planned bodies serve the plan");
    }

    /// The refusal names the kind, the key, the language that brought it in,
    /// and the saved profiles that hold a body for it.
    #[tokio::test]
    async fn a_missing_body_is_refused_naming_kind_key_language_and_holders() {
        let (units, containers) = seeded_units().await;
        let plan = plan_for(&[RUST_FNS], &units, &containers);
        let db = settings().await;
        seed_full_profile(&db, &name("rust-project"), "holder").await;
        seed_full_profile(&db, &name("math-books"), "accept").await;
        db.prompt_delete(&name("math-books"), "code.function", SUMMARIZE_ACTION)
            .await
            .expect("delete one body");

        let err = gate(&db, "math-books")
            .await
            .check_plan(&plan)
            .expect_err("the rust walk needs code.function");
        let rendered = err.to_string();
        for part in [
            "math-books",
            "code.function",
            "code.function_item",
            "rust files",
            "rust-project",
        ] {
            assert!(rendered.contains(part), "{part:?} unnamed in: {rendered}");
        }
        match &err {
            ProfileResolveError::MissingTemplate { missing, .. } => {
                assert_eq!(missing.as_slice().len(), 1, "{rendered}");
                // The shipped `default` stands beneath the rows, so it holds one
                // too.
                assert_eq!(
                    missing.as_slice()[0].held_by,
                    vec![name("default"), name("rust-project")]
                );
            }
            other => panic!("expected a missing-template refusal, got {other:?}"),
        }
    }

    /// "And nothing else": under the SHIPPED rules a crate of
    /// functions owes the function, file, any declared container and artifact
    /// coordinates, and no body for a trait or macro it does not hold.
    #[tokio::test]
    async fn a_functions_only_crate_needs_only_the_kinds_it_holds() {
        let (units, containers) = seeded_units().await;
        let plan = plan_for(&[RUST_FNS], &units, &containers);
        let mut expected: BTreeSet<String> = [
            hylla_ingest::builder::ARTIFACT_KIND,
            hylla_model::node::SOURCE_FILE_KIND,
            "code.function_item",
        ]
        .map(str::to_owned)
        .into();
        if let Some(container) = containers.get("rust") {
            expected.insert(format!(
                "{}{}",
                hylla_ingest::builder::CONTAINER_KIND_PREFIX,
                container.kind
            ));
        }
        let raw: BTreeSet<String> = plan.kinds().map(|(k, _)| k.to_owned()).collect();
        assert_eq!(raw, expected);

        let taxonomy = shipped();
        let key = |raw: &str| {
            taxonomy
                .required_coordinate_for_kind(raw, SUMMARIZE_ACTION)
                .expect("declared")
                .map(|(key, _)| key)
        };
        let need = needed(&plan).await;
        for absent in ["code.trait_item", "code.macro_definition"] {
            let absent_key = key(absent).expect("the shipped rules summarize it");
            assert!(
                !need.contains(&absent_key),
                "{absent} is not in the crate yet {absent_key} is demanded: {need:?}"
            );
        }
        assert_eq!(
            need,
            raw.iter().filter_map(|k| key(k)).collect::<BTreeSet<_>>()
        );
    }

    /// A body row written past the store's own guard, the way a hand edit of
    /// `settings.db` reaches the gate.
    async fn tampered_profile(body: &str) -> (tempfile::TempDir, SettingsDb) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("settings.db");
        seed_full_profile(&db, &name("math-books"), "accept").await;
        // Counted from the rows the statement itself returned.
        let changed: Vec<String> = rusqlite::Connection::open(path.as_std_path())
            .expect("open settings file")
            .prepare(
                "UPDATE prompt_templates SET template = ?1 \
                 WHERE prompt_group = ?2 AND node_type = ?3 AND action = ?4 \
                 RETURNING node_type",
            )
            .expect("prepare the tampering")
            .query_map(
                rusqlite::params![body, "math-books", "code.function", SUMMARIZE_ACTION],
                |row| row.get(0),
            )
            .expect("tamper the row")
            .collect::<Result<_, _>>()
            .expect("tampered rows");
        assert_eq!(
            changed,
            ["code.function"],
            "no row was tampered, so nothing is tested"
        );
        (dir, db)
    }

    /// The two defect branches of the gate, each against the SAME plan and a
    /// profile identical but for one tampered body; the untampered profile is
    /// the control that passes.
    #[tokio::test]
    async fn a_blank_or_unservable_body_is_refused_naming_its_coordinate() {
        let (units, containers) = seeded_units().await;
        let plan = plan_for(&[RUST_FNS], &units, &containers);
        let (_control_dir, control) = tampered_profile("accept: still a body").await;
        gate(&control, "math-books")
            .await
            .check_plan(&plan)
            .expect("the control profile serves");

        let (_blank_dir, blank) = tampered_profile("   \n\t ").await;
        match gate(&blank, "math-books").await.check_plan(&plan) {
            Err(ProfileResolveError::BlankTemplate { blank, .. }) => {
                assert_eq!(blank.as_slice().len(), 1, "{blank}");
                assert_eq!(blank.as_slice()[0].node_type, "code.function");
            }
            other => panic!("expected a blank-template refusal, got {other:?}"),
        }

        let unfenced = format!("summarize this: {}", hylla_llm::fence::UNTRUSTED_SLOT);
        let (_unservable_dir, unservable) = tampered_profile(&unfenced).await;
        match gate(&unservable, "math-books").await.check_plan(&plan) {
            Err(ProfileResolveError::UnservableTemplate { unservable, .. }) => {
                assert_eq!(unservable.as_slice().len(), 1, "{unservable}");
                assert_eq!(unservable.as_slice()[0].node_type, "code.function");
            }
            other => panic!("expected an unservable-template refusal, got {other:?}"),
        }
    }

    /// Declares `group` and gives every required coordinate a body carrying
    /// `mark`, so two profiles covering the same coordinates stay
    /// distinguishable by BODY rather than by count.
    async fn seed_full_profile(db: &SettingsDb, group: &ProfileName, mark: &str) {
        db.group_create(group).await.expect("create profile");
        for (node_type, action) in shipped().required_coordinates() {
            db.prompt_upsert(
                &[],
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

        let resolved = resolve_declared_profile(&db, "math-books")
            .await
            .expect("a fully covered profile resolves");
        let controlled = resolve_declared_profile(&db, "rust-project")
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

    /// An undeclared profile is its own refusal: creating it and writing a body
    /// under it are different fixes.
    #[tokio::test]
    async fn an_undeclared_profile_is_refused_as_a_missing_profile() {
        let db = settings().await;

        let err = resolve_declared_profile(&db, "math-books")
            .await
            .expect_err("no such profile");

        assert!(
            matches!(&err, ProfileResolveError::MissingGroup { group } if group == &name("math-books")),
            "got {err:?}"
        );
    }

    /// EXACT after NFC: a case variant is a DIFFERENT profile and is
    /// refused, never folded onto the declared one's bodies.
    #[tokio::test]
    async fn a_case_variant_is_a_different_profile_and_is_refused() {
        let db = settings().await;
        seed_full_profile(&db, &name("math-books"), "accept").await;

        let err = resolve_declared_profile(&db, "Math-Books")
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
                .prompt_upsert(&[], &group, &node_type, &action, &body)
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
            resolve_declared_profile(&db, "math-books")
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
                &[],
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
        let resolved = resolve_declared_profile(&db, "math-books")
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
        db.prompt_upsert(&[], &group, &node_type, &action, &fenced)
            .await
            .expect("the same body inside its fence is a template");
        assert_eq!(
            resolve_declared_profile(&db, "math-books")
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

        let err = resolve_declared_profile(&db, "   ")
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

    /// THE ROUTE: a stored redeclaration reaches the taxonomy and CHANGES
    /// what the kind resolves to. Control is the same taxonomy built with no
    /// settings.db, which must keep the shipped coordinate — without it a
    /// declaration that did nothing would look identical to one that worked.
    #[tokio::test]
    async fn a_stored_declaration_overrides_the_shipped_kind_and_the_shipped_one_is_the_control() {
        let db = settings().await;
        db.prompt_node_type_upsert(
            OVERRIDDEN_RAW,
            &hylla_config::NodeType {
                semantic: "operator-fn".to_owned(),
                required: vec![hylla_config::RequiredPrompt {
                    action: SUMMARIZE.to_owned(),
                    key: "operator.function".to_owned(),
                }],
            },
        )
        .await
        .expect("store the declaration");

        let declared = Taxonomy::resolve(Some(&db))
            .await
            .expect("the declaration reads");

        assert_eq!(
            declared
                .required_coordinate_for_kind(OVERRIDDEN_RAW, SUMMARIZE)
                .expect("resolves"),
            Some(("operator.function".to_owned(), SUMMARIZE.to_owned())),
            "the stored declaration did not reach the taxonomy"
        );
        assert_eq!(
            Taxonomy::resolve(None)
                .await
                .expect("the shipped taxonomy reads")
                .required_coordinate_for_kind(OVERRIDDEN_RAW, SUMMARIZE)
                .expect("resolves"),
            Some(shipped_coordinate())
        );
        assert_ne!(shipped_coordinate().0, "operator.function");

        // Whole-table precedence would leave the row's ONE kind as the entire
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

    /// THE STORED ROUTE: a settings.db row a running process already holds a
    /// declaration for is honoured on the next resolution, with no restart.
    #[tokio::test]
    async fn a_stored_row_written_after_the_declaration_is_read_wins_at_once() {
        let db = settings().await;
        let declaration = TaxonomyDeclaration::resolve().expect("the declaration reads");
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

        let taxonomy = Taxonomy::over(&declaration, Some(&db))
            .await
            .expect("every layer reads");

        assert_eq!(
            taxonomy
                .required_coordinate_for_kind(OVERRIDDEN_RAW, SUMMARIZE)
                .expect("resolves"),
            Some(("stored.function".to_owned(), SUMMARIZE.to_owned())),
            "the stored row did not win over the declaration read before it"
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

        let taxonomy = Taxonomy::resolve(Some(&db))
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

    /// The shipped `default` resolves on a store nothing ever
    /// seeded, serving the SHIPPED bodies, and the read writes no row. The
    /// control is a name nothing ships, which the same store still refuses.
    #[tokio::test]
    async fn the_shipped_default_resolves_on_an_unseeded_store_and_writes_nothing() {
        let db = settings().await;
        let default = name(hylla_settings::DEFAULT_PROFILE.as_str());
        let (components, _) = hylla_workflow::shipped_prompt_seeds().expect("shipped");
        let component = components
            .iter()
            .find(|c| c.name == default)
            .expect("`default` ships");
        assert!(!component.bodies.is_empty(), "nothing to compare");

        let resolved = resolve_declared_profile(&db, default.as_str())
            .await
            .expect("the shipped default resolves with no seed");
        assert_eq!(resolved.len(), component.bodies.len());
        for body in &component.bodies {
            assert_eq!(
                resolved.body(&body.node_type, &body.action),
                Some(body.template.as_str()),
                "{}/{} is not the shipped body",
                body.node_type,
                body.action
            );
        }

        let (key, served) =
            resolve_node_body(&shipped(), &db, &default, OVERRIDDEN_RAW, SUMMARIZE_ACTION)
                .await
                .expect("the per-node path layers the shipped body too")
                .expect("a function is summarized");
        assert_eq!(Some(served.as_str()), resolved.body(&key, SUMMARIZE_ACTION));

        assert!(db.group_list(None).await.expect("list").items.is_empty());
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "resolving created a row"
        );
        assert!(matches!(
            resolve_declared_profile(&db, "not-shipped").await,
            Err(ProfileResolveError::MissingGroup { .. })
        ));
    }

    /// A stored row shadows the shipped body, and a shipped body the user
    /// deleted stays deleted: the layer never resurrects it.
    #[tokio::test]
    async fn a_row_shadows_the_shipped_body_and_a_deleted_one_stays_deleted() {
        let db = settings().await;
        hylla_workflow::seed_shipped_defaults(&db)
            .await
            .expect("seed as an older install did");
        let default = name(hylla_settings::DEFAULT_PROFILE.as_str());
        let (key, action) = shipped_coordinate();

        db.prompt_upsert(&[], &default, &key, &action, "my own body")
            .await
            .expect("edit");
        let edited = resolve_node_body(&shipped(), &db, &default, OVERRIDDEN_RAW, &action)
            .await
            .expect("resolves")
            .expect("summarized");
        assert_eq!(edited.1, "my own body");

        assert!(
            db.prompt_delete(&default, &key, &action)
                .await
                .expect("delete")
        );
        assert!(
            matches!(
                resolve_node_body(&shipped(), &db, &default, OVERRIDDEN_RAW, &action).await,
                Err(ProfileResolveError::MissingTemplate { .. })
            ),
            "a deleted shipped body came back"
        );
        assert_eq!(
            resolve_declared_profile(&db, default.as_str())
                .await
                .expect("resolves")
                .body(&key, &action),
            None
        );
    }

    /// A settings.db holding the shipped types, a `books` set serving only
    /// `ebook`, and a `math-books` set serving `code`.
    async fn typed_settings() -> SettingsDb {
        let db = settings().await;
        db.seed_default_artifact_types().await.expect("seed types");
        seed_full_profile(&db, &name("math-books"), "accept").await;
        db.prompt_group_types_set(&name("math-books"), &[name("code")])
            .await
            .expect("serve code");
        db.group_create(&name("books")).await.expect("books");
        db.prompt_group_types_set(&name("books"), &[name("ebook")])
            .await
            .expect("serve ebook");
        db
    }

    async fn declare(
        db: &SettingsDb,
        artifact_type: &str,
        set: &str,
    ) -> Result<IngestDeclaration, ProfileResolveError> {
        resolve_ingest_declaration(&shipped(), db, artifact_type, set, SUMMARIZE).await
    }

    /// A set declared for another type refuses before a single body is read:
    /// `books` holds no body at all, and the refusal is still the type one.
    #[tokio::test]
    async fn wrong_type_refuses_before_reading_bodies() {
        let db = typed_settings().await;
        let err = declare(&db, "code", "books")
            .await
            .expect_err("books serves ebook");
        match &err {
            ProfileResolveError::PromptSetWrongType {
                set,
                artifact_type,
                serves,
            } => {
                assert_eq!((set.as_str(), artifact_type.as_str()), ("books", "code"));
                assert_eq!(serves, &["ebook"]);
            }
            other => panic!("expected PromptSetWrongType, got {other:?}"),
        }
        assert!(err.is_declaration_refusal());
        let text = err.to_string();
        for part in ["books", "code", "ebook"] {
            assert!(text.contains(part), "{part:?} missing: {text}");
        }
        let ok = declare(&db, "code", "math-books").await.expect("served");
        assert_eq!(ok.group().as_str(), "math-books");
        assert_eq!(ok.artifact_type().name, "code");
        assert!(ok.artifact_type().covers.contains("rust"));
    }

    /// The declaration carries the type's own break points to the pipeline,
    /// and a type with none declared refuses by name before any body is read.
    #[tokio::test]
    async fn the_types_split_reaches_the_declaration_and_none_refuses() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_artifact_types().await.expect("seed types");
        seed_full_profile(&db, &name("math-books"), "accept").await;
        db.prompt_group_types_set(&name("math-books"), &[name("code")])
            .await
            .expect("serve code");
        let code = db.artifact_type_get(&name("code")).await.expect("code");
        let split = hylla_model::TypeSplit {
            splitter: hylla_model::Splitter::Paragraphs,
            max_chars: std::num::NonZeroUsize::new(1500).expect("positive"),
        };
        db.artifact_type_update(&name("code"), &code.description, &code.covers, split)
            .await
            .expect("declare a split");
        let ok = declare(&db, "code", "math-books").await.expect("served");
        assert_eq!(ok.artifact_type().split, split);

        // The row an earlier release left: settings.db is a file, so a second
        // connection stands in for it.
        let left: Vec<String> = rusqlite::Connection::open(path.as_std_path())
            .expect("open settings file")
            .prepare(
                "UPDATE artifact_types SET splitter = NULL, split_max_chars = NULL
                 WHERE name = 'code' RETURNING name",
            )
            .expect("prepare the old row")
            .query_map((), |row| row.get(0))
            .expect("a row an earlier release left")
            .collect::<Result<_, _>>()
            .expect("changed rows");
        assert_eq!(left, ["code"], "no row was changed, so nothing is tested");
        let err = declare(&db, "code", "math-books")
            .await
            .expect_err("no split declared");
        assert!(
            matches!(&err, ProfileResolveError::TypeDeclaresNoSplit { artifact_type } if artifact_type == "code"),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal());
        assert!(err.to_string().contains("split_max_chars"), "{err}");
    }

    #[tokio::test]
    async fn an_undeclared_type_refuses_naming_the_declared_ones() {
        let db = typed_settings().await;
        for bad in ["novel", "   "] {
            match declare(&db, bad, "math-books").await {
                Err(ProfileResolveError::UndeclaredArtifactType { name, declared }) => {
                    assert_eq!(name, bad);
                    assert_eq!(declared, ["code", "docs", "ebook", "paper"]);
                }
                other => panic!("expected UndeclaredArtifactType, got {other:?}"),
            }
        }
    }

    /// No recorded pin and no per-type default is ever read: both are set to
    /// a DIFFERENT set, and the declaration still names the set it was given.
    #[tokio::test]
    async fn no_recorded_pin_is_ever_a_default() {
        let db = typed_settings().await;
        seed_full_profile(&db, &name("rust-project"), "control").await;
        db.prompt_group_types_set(&name("rust-project"), &[name("code")])
            .await
            .expect("serve code");
        db.artifact_prompt_profile_set("github.com/hylla-io/pinned", "main", &name("rust-project"))
            .await
            .expect("pin");
        db.artifact_type_default_prompt_set(&name("code"), &name("rust-project"))
            .await
            .expect("per-type default");
        let declared = declare(&db, "code", "math-books").await.expect("declared");
        assert_eq!(declared.group().as_str(), "math-books");
        let (key, action) = shipped_coordinate();
        assert_eq!(
            declared.gate().profile().body(&key, &action),
            Some(format!("accept: {key}/{action}").as_str())
        );
    }
}
