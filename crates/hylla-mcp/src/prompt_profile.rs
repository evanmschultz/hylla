//! The profile an ingest DECLARES, resolved against the bodies that profile
//! holds in settings.db.
//!
//! # Why here
//!
//! Prompt templates key on `(profile, node_type, action)` (DL-253), and until
//! something chooses a profile the first half of that key never varies: the
//! axis is expressible and unreachable. Ingest is where the choice belongs —
//! it is the moment a user says what this corpus IS (`math-books`,
//! `rust-project`) — and this crate is the only ingest host that can read
//! settings.db, exactly as it already does for language servers and embedding
//! units.
//!
//! # Fail loud, never borrow
//!
//! A profile declaring no body for a node type REFUSES naming both. Serving
//! another profile's body would run a prompt the user never wrote under a name
//! they did, and no downstream reader could tell which body produced the
//! summary. There is no generic fallback, and an undeclared profile resolves
//! nothing rather than reaching for the reserved `default` one, which holds no
//! summarize body for any node type.
//!
//! # Bound
//!
//! Coverage is required over the WHOLE declared taxonomy, not over the kinds
//! one walk happens to mint. A walk's kinds are known only after it runs, and a
//! body discovered missing then leaves a published, partly-summarizable graph —
//! the state the refusal exists to prevent. Entries requiring no template (a
//! namespace fallback) are excluded, because nothing selects a body for them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use hylla_config::{Cascade, ConfigError, PROMPT_TAXONOMY_DEFAULTS_TOML};
use hylla_settings::{ProfileName, ProfileNameError, PromptGroupError, SettingsDb, SettingsError};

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

    /// The body this profile holds for a node of RAW kind `raw_kind`.
    ///
    /// PER NODE, not per run: the kind in hand picks the coordinate, so two
    /// nodes of different kinds in one run get the two bodies someone wrote for
    /// them. A run-wide selection would run one kind's prompt over every node
    /// and make editing the others pointless.
    ///
    /// `Ok(None)` means the taxonomy asks nothing of this kind for `action` —
    /// a graph-only node, which is never summarized.
    ///
    /// # Errors
    /// [`ProfileResolveError::UndeclaredKind`] for a kind no layer declares;
    /// [`ProfileResolveError::MissingTemplate`] naming the profile and the
    /// coordinate when the kind requires one this profile holds no body at.
    /// Never another kind's body, and never a generic one.
    pub fn body_for_kind(
        &self,
        raw_kind: &str,
        action: &str,
    ) -> Result<Option<&str>, ProfileResolveError> {
        Ok(self
            .prompt_for_kind(raw_kind, action)?
            .map(|(_, body)| body))
    }

    /// As [`Self::body_for_kind`], plus the registry key the body was filed
    /// under — the coordinate every other per-kind declaration (granularity)
    /// keys on too.
    ///
    /// # Errors
    /// As [`Self::body_for_kind`].
    pub fn prompt_for_kind(
        &self,
        raw_kind: &str,
        action: &str,
    ) -> Result<Option<(String, &str)>, ProfileResolveError> {
        let Some((node_type, action)) = required_coordinate_for_kind(raw_kind, action)? else {
            return Ok(None);
        };
        match self.body(&node_type, &action) {
            Some(body) => Ok(Some((node_type, body))),
            None => Err(ProfileResolveError::MissingTemplate {
                group: self.group.clone(),
                missing: MissingBodies(vec![MissingBody { node_type, action }]),
            }),
        }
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

/// Every `(registry key, action)` the declared taxonomy requires a body for,
/// deduplicated: many raw kinds may require one key, and that is ONE
/// coordinate, not many.
///
/// The key comes from the taxonomy's own `required[].key`, never from the
/// `semantic` name beside it: the declaration carries the key column precisely
/// so no consumer derives a rival spelling. `semantic` reads `function` where
/// every shipped body is filed under `code.function`, so deriving from it
/// refuses every coordinate on a fresh install.
///
/// Public because it is the question an editing surface asks — what must a
/// profile cover before an ingest may declare it — and a second enumeration
/// beside this one would drift from what the resolver enforces.
///
/// # Errors
/// [`ProfileResolveError::Taxonomy`] when the declaration does not read.
pub fn required_coordinates() -> Result<BTreeSet<(String, String)>, ProfileResolveError> {
    let cascade = Cascade::standard(PROMPT_TAXONOMY_DEFAULTS_TOML, None)?;
    let declared = hylla_config::resolve_declared_node_types(&cascade)?.value;
    let mut coordinates = BTreeSet::new();
    for node_type in declared.into_values() {
        for required in node_type.required {
            coordinates.insert((required.key, required.action));
        }
    }
    Ok(coordinates)
}

/// The `(registry key, action)` coordinate one RAW ingest kind requires, or the
/// reason it requires none.
///
/// The whole per-NODE half of DL-253 turns on this: a body is selected by the
/// kind of the node in hand, so the raw kind is carried all the way to the
/// registry key rather than being decided once per run.
///
/// `Ok(None)` means the declared taxonomy classes the kind as owing no body for
/// `action` — a graph-only node absorbed by a namespace fallback, which is
/// never summarized and so is never offered a prompt.
///
/// # Errors
/// [`ProfileResolveError::UndeclaredKind`] when no layer declares the kind and
/// its namespace declares no fallback; [`ProfileResolveError::Taxonomy`] when
/// the declaration does not read.
pub fn required_coordinate_for_kind(
    raw_kind: &str,
    action: &str,
) -> Result<Option<(String, String)>, ProfileResolveError> {
    let cascade = Cascade::standard(PROMPT_TAXONOMY_DEFAULTS_TOML, None)?;
    let settings = BTreeMap::new();
    let resolved = hylla_config::prompts::resolve_node_type(raw_kind, &cascade, &settings)
        .map_err(|source| ProfileResolveError::UndeclaredKind {
            raw_kind: raw_kind.to_owned(),
            source: Box::new(source),
        })?;
    Ok(resolved
        .value
        .required
        .into_iter()
        .find(|r| r.action == action)
        .map(|r| (r.key, r.action)))
}

/// Refuses when a kind the per-language unit declaration SUMMARIZES reaches no
/// prompt coordinate.
///
/// The taxonomy's namespace fallback exists for graph-only kinds and requires
/// nothing, so on its own it cannot tell a graph-only kind from a summarized
/// one nobody mapped. The unit declaration can: it is the declared list of
/// summarized kinds, so crossing the two is what makes coverage checkable
/// before an ingest publishes nodes no agent can be asked about.
///
/// # Errors
/// [`ProfileResolveError::UnpromptedUnitKinds`] naming every such kind;
/// [`ProfileResolveError::UndeclaredKind`] for a kind the taxonomy cannot
/// resolve at all; [`ProfileResolveError::Taxonomy`] when it does not read.
pub fn check_summarized_kind_coverage(
    rules: &[hylla_model::UnitRules],
    action: &str,
) -> Result<(), ProfileResolveError> {
    let mut unprompted = BTreeSet::new();
    for language in rules {
        for (kind, class) in language.iter() {
            if class == hylla_model::UnitClass::GraphOnly {
                continue;
            }
            let raw = if kind == hylla_model::node::SOURCE_FILE_KIND {
                kind.to_owned()
            } else {
                format!("code.{kind}")
            };
            if required_coordinate_for_kind(&raw, action)?.is_none() {
                unprompted.insert(raw);
            }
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

/// The prompt an agent receives for one node: `body` as the directive, and
/// `grounding` — the node's content and its children's and dependencies'
/// summaries — as fenced untrusted data.
///
/// Two body shapes, told apart by the content slot. A body declaring the slot
/// interpolates, so its own fence must enclose the slot or the body is refused,
/// never repaired. A body with no slot is a directive delivered as written, and
/// the fence is composed after it around the data, so no corpus byte can reach
/// the instruction side either way.
///
/// # Errors
/// [`hylla_llm::prompts::PromptError::UnfencedContent`] for a slot-bearing body
/// whose fence does not enclose every slot.
pub fn render_node_prompt(
    body: &str,
    grounding: &str,
) -> Result<String, hylla_llm::prompts::PromptError> {
    if body.contains(hylla_llm::fence::UNTRUSTED_SLOT) {
        hylla_llm::prompts::render::checked_render(body, grounding)
    } else {
        Ok(hylla_llm::fence::fence_untrusted(body, grounding))
    }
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
/// coordinate it holds no body for; [`ProfileResolveError::Taxonomy`],
/// [`ProfileResolveError::Settings`] or [`ProfileResolveError::Group`] for a
/// declaration or storage fault.
pub async fn resolve_declared_profile(
    settings: &SettingsDb,
    declared: &str,
) -> Result<ResolvedProfile, ProfileResolveError> {
    let group = ProfileName::parse(declared).map_err(|source| ProfileResolveError::Name {
        declared: declared.to_owned(),
        source,
    })?;

    match settings.group_get(&group).await {
        Ok(_) => {}
        Err(PromptGroupError::NotFound { name }) => {
            return Err(ProfileResolveError::MissingGroup { group: name });
        }
        Err(PromptGroupError::Settings(source)) => {
            return Err(ProfileResolveError::Settings(source));
        }
        Err(in_use @ PromptGroupError::InUse { .. }) => {
            return Err(ProfileResolveError::Group(in_use));
        }
    }

    let mut bodies = BTreeMap::new();
    let mut missing = Vec::new();
    for (node_type, action) in required_coordinates()? {
        match settings.prompt_get(&group, &node_type, &action).await {
            Ok(row) => {
                bodies.insert((node_type, action), row.template);
            }
            Err(SettingsError::PromptNotFound { .. }) => {
                missing.push(MissingBody { node_type, action });
            }
            Err(other) => return Err(ProfileResolveError::Settings(other)),
        }
    }

    if !missing.is_empty() {
        missing.sort();
        return Err(ProfileResolveError::MissingTemplate {
            group,
            missing: MissingBodies(missing),
        });
    }

    Ok(ResolvedProfile { group, bodies })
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

    /// Declares `group` and gives every required coordinate a body carrying
    /// `mark`, so two profiles covering the same coordinates stay
    /// distinguishable by BODY rather than by count.
    async fn seed_full_profile(db: &SettingsDb, group: &ProfileName, mark: &str) {
        db.group_create(group).await.expect("create profile");
        for (node_type, action) in required_coordinates().expect("the shipped taxonomy reads") {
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

        let resolved = resolve_declared_profile(&db, "math-books")
            .await
            .expect("a fully covered profile resolves");
        let controlled = resolve_declared_profile(&db, "rust-project")
            .await
            .expect("the control profile resolves too");

        assert_eq!(resolved.group(), &accept);
        assert_eq!(controlled.group(), &control);
        assert!(!resolved.is_empty(), "the taxonomy requires coordinates");
        for (node_type, action) in required_coordinates().expect("the shipped taxonomy reads") {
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
        let (node_type, action) = required_coordinates()
            .expect("the shipped taxonomy reads")
            .into_iter()
            .next()
            .expect("the taxonomy requires at least one coordinate");
        db.prompt_delete(&group, &node_type, &action)
            .await
            .expect("delete one body");

        let err = resolve_declared_profile(&db, "math-books")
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

        let err = resolve_declared_profile(&db, "math-books")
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

        let err = resolve_declared_profile(&db, "Math-Books")
            .await
            .expect_err("case folding would silently serve another profile's bodies");

        assert!(
            matches!(&err, ProfileResolveError::MissingGroup { group } if group.as_str() == "Math-Books"),
            "got {err:?}"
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
}
