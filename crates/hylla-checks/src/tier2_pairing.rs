//! Native tier-2 graph-nav pairing checks (SPEC §6.12 / §6.7.8).
//!
//! [`GraphCheck`]s over S2b's tier-2 analysis-substrate nodes (`code.<Family>`,
//! §6.7.8): a resource/lock *acquired* in some declared unit with no *release*
//! anywhere in that SAME unit is a prevent-before-it-happens finding (skill
//! idiom: "resource opened, never released"). Every finding is exactly that — a
//! falsifiable, located, reason-carrying [`Finding`] to REVIEW, never a verdict
//! (provider-not-decider, §1.1.20).
//!
//! A site's scope is the nearest ancestor the declared unit rules class `unit`
//! ([`DeclaredUnits`]): statements between the site and that unit are
//! graph-only structure, never a scope of their own, and which kinds are units
//! is the user's declaration, never a kind list compiled here. The site
//! reaches that ancestry over its own [`ANNOTATES_VERB`] edge — a marker is
//! not a piece of the text and so is not a `contains` child (DL-348 item 7) —
//! and every step above it is containment.
//!
//! Pairing is CONTAINMENT-PRESENCE only, by deliberate design: a scope with ≥1
//! acquisition and ZERO matching releases flags each acquisition. Per-function
//! CFG dominance (does *this* acquire's release post-dominate it on every path?)
//! is DEFERRED — see the orch DEFERRED row. Presence pairing therefore also
//! deliberately does NOT flag a scope that has *any* release of the right family
//! (a 2-acquire/1-release scope yields nothing here — CFG would be needed to
//! prove the second leaks), so this check under-reports rather than fabricating
//! per-resource matches it cannot ground.
//!
//! Reads the graph through [`Storage`] ONLY — never a subprocess, never a linter
//! (§1.1.14). The tier-2 kind strings are the byte-for-byte contract emitted by
//! `hylla-ingest`'s `code` builder (`family_kind`), so a rename on either side
//! is a wire break both sides' tests lock.

use std::collections::BTreeMap;

use async_trait::async_trait;
use futures::StreamExt;
use hylla_findings::{Finding, Severity, SourceLocation};
use hylla_model::edge::ANNOTATES_VERB;
use hylla_model::{ArtifactRef, EdgeFamily, EdgeQuery, Node, NodeId, NodeQuery, Scope};
use hylla_storage::Storage;

use crate::graphcheck::{CheckError, GraphCheck};
use crate::unit_scope::{DeclaredUnits, UnitScopeError};

/// Tool name stamped on every finding these checks emit — same value the
/// topology check uses so a consumer filtering by tool sees all of Hylla's
/// native checks uniformly alongside wrapped external scanners.
const TOOL_NAME: &str = "hylla-checks";

/// `code.<Family>` kind of a resource acquisition site (`File::open`, etc.).
const RESOURCE_ACQUIRE: &str = "code.ResourceAcquisition";
/// `code.<Family>` kind of a resource release site (`drop`, `close`).
const RESOURCE_RELEASE: &str = "code.ResourceRelease";
/// `code.<Family>` kind of a deferred cleanup site (`defer`/`Drop` scope guard).
const DEFER: &str = "code.Defer";
/// `code.<Family>` kind of a lock acquisition site (`lock()`, `read()`).
const LOCK_ACQUIRE: &str = "code.LockAcquire";
/// `code.<Family>` kind of a lock release site (explicit `unlock`).
const LOCK_RELEASE: &str = "code.LockRelease";
/// `code.<Family>` kind of a task spawn site (`thread::spawn`, `tokio::spawn`).
const SPAWN: &str = "code.Spawn";
/// The artifact's nodes plus each node's containment parent — what a site's
/// declared unit is resolved over.
struct Scopes {
    /// `id -> node` for every node in the artifact.
    nodes: BTreeMap<NodeId, Node>,
    /// `child id -> the node above it`: its containment parent, or for a
    /// marker the node it annotates.
    parents: BTreeMap<NodeId, NodeId>,
}

impl Scopes {
    /// Drains the artifact's node + `Contains`-edge streams into an
    /// in-memory containment index. Cursor-drained (never a silent cap): the
    /// whole artifact graph is read, matching the topology check's shape.
    async fn load(store: &dyn Storage, artifact: &ArtifactRef) -> Result<Self, CheckError> {
        let scope = Scope::Artifact(artifact.clone());

        let mut nodes: BTreeMap<NodeId, Node> = BTreeMap::new();
        let mut node_stream = store.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = node_stream.next().await {
            let node = node?;
            nodes.insert(node.core.id.clone(), node);
        }
        drop(node_stream);

        let mut parents: BTreeMap<NodeId, NodeId> = BTreeMap::new();
        let mut edge_stream = store.edges(EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = edge_stream.next().await {
            let edge = edge?;
            // A marker's own step up is `annotates` (it is no node's piece);
            // every step above it is containment.
            let (child, above) = match edge.edge_family {
                EdgeFamily::Contains => (edge.to, edge.from),
                EdgeFamily::DependsOn if edge.relation_kind.as_deref() == Some(ANNOTATES_VERB) => {
                    (edge.from, edge.to)
                }
                _ => continue,
            };
            match parents.get(&child) {
                Some(first) if *first != above => {
                    return Err(UnitScopeError::AmbiguousParent {
                        node: child,
                        first: first.clone(),
                        second: above,
                    }
                    .into());
                }
                Some(_) => {}
                None => {
                    parents.insert(child, above);
                }
            }
        }
        drop(edge_stream);

        Ok(Self { nodes, parents })
    }

    /// Groups every site whose kind is in `kinds` under its nearest declared
    /// unit, keyed by that unit's id. A site no unit encloses (file scope) is
    /// in no group.
    fn unit_groups(
        &self,
        units: &DeclaredUnits,
        kinds: &[&str],
    ) -> Result<BTreeMap<&NodeId, (&Node, Vec<&Node>)>, UnitScopeError> {
        let mut groups: BTreeMap<&NodeId, (&Node, Vec<&Node>)> = BTreeMap::new();
        for (id, site) in &self.nodes {
            if !kinds.contains(&site.core.kind.as_str()) {
                continue;
            }
            if let Some(unit) = units.enclosing_unit(id, &self.nodes, &self.parents)? {
                groups
                    .entry(&unit.core.id)
                    .or_insert_with(|| (unit, Vec::new()))
                    .1
                    .push(site);
            }
        }
        Ok(groups)
    }
}

/// The [`SourceLocation`] of a tier-2 site: its exact acquisition/spawn locator
/// (byte-derived line/col). Tier-2 nodes always carry a locator (they are
/// byte-addressable sites), but the fallback keeps the finding falsifiable-by-
/// path even if a future locator-less family appears.
fn site_location(node: &Node) -> SourceLocation {
    match node.core.locator.as_ref() {
        Some(l) => SourceLocation {
            file_path: l.file_path.clone(),
            start_line: Some(l.start_line),
            start_column: Some(l.start_col),
        },
        None => SourceLocation {
            file_path: Default::default(),
            start_line: None,
            start_column: None,
        },
    }
}

/// Emits one finding per acquisition site in any declared unit that contains
/// ≥1 site of an `acquire` kind and ZERO sites of any `release` kind — the
/// shared presence-pairing core for the resource and lock checks.
fn unpaired_findings(
    scopes: &Scopes,
    units: &DeclaredUnits,
    acquire: &str,
    release: &[&str],
    rule_id: &str,
    extra_reason: Option<&str>,
) -> Result<Vec<Finding>, CheckError> {
    let mut kinds = vec![acquire];
    kinds.extend_from_slice(release);
    let mut findings = Vec::new();
    for (parent, kids) in scopes.unit_groups(units, &kinds)?.into_values() {
        let has_release = kids.iter().any(|k| release.contains(&k.core.kind.as_str()));
        if has_release {
            continue;
        }
        for site in kids.iter().filter(|k| k.core.kind.as_str() == acquire) {
            let mut reasons = vec![format!(
                "{acq_kind} `{site}` in unit `{scope}` ({scope_kind}) has no {rel} \
                 in the same declared unit",
                acq_kind = acquire,
                site = site.core.name,
                scope = parent.core.name,
                scope_kind = parent.core.kind,
                rel = release.join(" / "),
            )];
            if let Some(extra) = extra_reason {
                reasons.push(extra.to_string());
            }
            findings.push(Finding {
                tool_name: TOOL_NAME.to_string(),
                rule_id: rule_id.to_string(),
                level: Severity::Warning,
                reasons,
                source_location: Some(site_location(site)),
            });
        }
    }
    Ok(findings)
}

/// Flags a `code.ResourceAcquisition` whose enclosing declared unit holds no
/// `code.ResourceRelease` **or** `code.Defer` — a resource opened and
/// (by containment presence) never released.
///
/// Presence-only (see module doc): a scope with any release/defer of that
/// family is cleared. CFG dominance is DEFERRED, so this under-reports rather
/// than guessing per-resource matches.
///
/// RAII nuance is recorded in every finding's `reasons`, mirroring
/// [`LockBalanceCheck`]: in RAII languages (Rust `File`/`Drop`, C++ RAII
/// wrappers) the value's `Drop` releases the resource with NO explicit release
/// SITE, so a "missing release" is frequently a FALSE POSITIVE — a review
/// signal, never a verdict.
pub struct ResourceLeakCheck {
    units: DeclaredUnits,
}

impl ResourceLeakCheck {
    /// Pairs within the nearest enclosing unit `units` declares.
    pub fn declared(units: DeclaredUnits) -> Self {
        Self { units }
    }
}

#[async_trait]
impl GraphCheck for ResourceLeakCheck {
    fn name(&self) -> &str {
        "tier2.resource-acquire-without-release"
    }

    fn doc(&self) -> &str {
        "Flags a resource acquisition (code.ResourceAcquisition) whose enclosing declared unit \
         contains no code.ResourceRelease/code.Defer. Containment-presence pairing only \
         (per-path CFG dominance deferred) — a scope with any matching release is cleared. HIGH \
         false-positive rate in RAII languages (value Drop releases with no explicit release \
         site) — every finding records this in reasons[]; it is a review signal, never a verdict."
    }

    async fn run(
        &self,
        store: &dyn Storage,
        artifact: &ArtifactRef,
    ) -> Result<Vec<Finding>, CheckError> {
        let scopes = Scopes::load(store, artifact).await?;
        unpaired_findings(
            &scopes,
            &self.units,
            RESOURCE_ACQUIRE,
            &[RESOURCE_RELEASE, DEFER],
            "tier2/resource-acquire-without-release",
            Some(
                "RAII nuance: in RAII languages the value's Drop releases the resource with no \
                 explicit code.ResourceRelease site — a missing release may be a false positive.",
            ),
        )
    }
}

/// Flags a `code.LockAcquire` whose enclosing declared unit holds no
/// `code.LockRelease`.
///
/// RAII nuance is recorded in every finding's `reasons`: in RAII languages
/// (Rust `MutexGuard`, C++ `lock_guard`) the guard's `Drop` releases the lock
/// with no explicit release SITE, so a "missing release" here is frequently a
/// FALSE POSITIVE — the finding says so, and stays a review signal, not a
/// verdict.
pub struct LockBalanceCheck {
    units: DeclaredUnits,
}

impl LockBalanceCheck {
    /// Pairs within the nearest enclosing unit `units` declares.
    pub fn declared(units: DeclaredUnits) -> Self {
        Self { units }
    }
}

#[async_trait]
impl GraphCheck for LockBalanceCheck {
    fn name(&self) -> &str {
        "tier2.lock-acquire-without-release"
    }

    fn doc(&self) -> &str {
        "Flags a lock acquisition (code.LockAcquire) whose enclosing declared unit contains no \
         code.LockRelease. HIGH false-positive rate in RAII languages (guard Drop \
         releases with no explicit release site) — every finding records this in reasons[]; \
         it is a review signal, never a verdict."
    }

    async fn run(
        &self,
        store: &dyn Storage,
        artifact: &ArtifactRef,
    ) -> Result<Vec<Finding>, CheckError> {
        let scopes = Scopes::load(store, artifact).await?;
        unpaired_findings(
            &scopes,
            &self.units,
            LOCK_ACQUIRE,
            &[LOCK_RELEASE],
            "tier2/lock-acquire-without-release",
            Some(
                "RAII nuance: in RAII languages the guard's Drop releases the lock with no \
                 explicit code.LockRelease site — a missing release may be a false positive.",
            ),
        )
    }
}

/// Flags every `code.Spawn` site as a task whose join/await must be verified.
///
/// HEURISTIC with real false-positive risk: Hylla's tier-2 substrate has NO
/// join/await family yet, so a spawn CANNOT be paired against its join here —
/// this flags the presence of a spawn for a human to confirm it is joined,
/// nothing more. Join-family detection is DEFERRED; until then this is a
/// presence-of-spawn signal, never a leak verdict.
pub struct SpawnHygieneCheck {
    units: DeclaredUnits,
}

impl SpawnHygieneCheck {
    /// Reports each spawn against the nearest enclosing unit `units` declares.
    pub fn declared(units: DeclaredUnits) -> Self {
        Self { units }
    }
}

#[async_trait]
impl GraphCheck for SpawnHygieneCheck {
    fn name(&self) -> &str {
        "tier2.spawn-without-join"
    }

    fn doc(&self) -> &str {
        "Flags every code.Spawn site for join/await review. HEURISTIC: no join/await tier-2 \
         family exists yet, so spawns cannot be auto-paired — this is a presence-of-spawn signal \
         with high false-positive risk (deferred: join-family detection), never a verdict."
    }

    async fn run(
        &self,
        store: &dyn Storage,
        artifact: &ArtifactRef,
    ) -> Result<Vec<Finding>, CheckError> {
        let scopes = Scopes::load(store, artifact).await?;
        let mut findings = Vec::new();
        for (parent, kids) in scopes.unit_groups(&self.units, &[SPAWN])?.into_values() {
            for site in kids {
                findings.push(Finding {
                    tool_name: TOOL_NAME.to_string(),
                    rule_id: "tier2/spawn-without-join".to_string(),
                    level: Severity::Note,
                    reasons: vec![
                        format!(
                            "code.Spawn `{site}` in scope `{scope}` ({scope_kind}) — verify the \
                             spawned task is joined/awaited",
                            site = site.core.name,
                            scope = parent.core.name,
                            scope_kind = parent.core.kind,
                        ),
                        "HEURISTIC: no join/await tier-2 family exists yet, so this spawn cannot \
                         be auto-paired — high false-positive risk (deferred)."
                            .to_string(),
                    ],
                    source_location: Some(site_location(site)),
                });
            }
        }
        Ok(findings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units() -> DeclaredUnits {
        DeclaredUnits::new(Vec::new(), |_| None).expect("no languages")
    }

    #[test]
    fn names_and_docs_are_stable_and_non_empty() {
        let checks: [Box<dyn GraphCheck>; 3] = [
            Box::new(ResourceLeakCheck::declared(units())),
            Box::new(LockBalanceCheck::declared(units())),
            Box::new(SpawnHygieneCheck::declared(units())),
        ];
        for check in &checks {
            let name = check.name();
            assert!(name.starts_with("tier2."), "stable tier2 prefix: {name}");
            assert!(!check.doc().is_empty());
        }
    }

    #[test]
    fn lock_check_records_raii_false_positive_nuance_in_doc() {
        assert!(
            LockBalanceCheck::declared(units())
                .doc()
                .contains("false-positive"),
            "RAII FP nuance must be stated in doc()"
        );
    }

    #[test]
    fn resource_check_records_raii_false_positive_nuance_in_doc() {
        assert!(
            ResourceLeakCheck::declared(units())
                .doc()
                .contains("false-positive"),
            "RAII FP nuance must be stated in the resource-leak doc() (S3a parity)"
        );
    }
}
