//! `hylla skill <skill-path>` — runs a [`hylla_skill::SkillDef`] TOML
//! file against the storage backend, printing the resulting
//! [`hylla_skill::SkillResult`] (group + findings + suggested_next +
//! unknowns — never a verdict, SPEC §1.1.20).

use std::num::NonZeroU32;

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use hylla_model::{ArtifactRef, EdgeQuery, NodeId, Scope, SnapshotPredicate};
use hylla_skill::{GraphSource, ScopeRegistry, SkillDef, run_skill};
use hylla_storage_sqlite::{SqliteError, SqliteStorage};
use serde::Serialize;

use crate::cmd::common;

/// The `skill` subcommand tree: `run` a skill def against the graph, or `install` Hylla's
/// generated usage skill (DL-88, SPEC §6.14).
#[derive(Debug, Args)]
pub struct SkillCommand {
    /// Which skill action to run.
    #[command(subcommand)]
    pub action: SkillAction,
}

/// `hylla skill` actions.
#[derive(Debug, clap::Subcommand)]
pub enum SkillAction {
    /// Run a skill definition TOML against the graph (group + findings + suggested_next +
    /// unknowns — never a verdict).
    Run(SkillArgs),
    /// Render Hylla's onboarding usage skill, persist it to settings.db, and write it to an
    /// explicit `--dest`.
    Install(SkillInstallArgs),
}

/// The settings.db key + report name for the human onboarding usage skill.
const ONBOARDING_SKILL_NAME: &str = "onboarding";

/// CLI arguments for `hylla skill`.
#[derive(Debug, Args)]
pub struct SkillArgs {
    /// Path to a skill definition TOML file (see [`hylla_skill::SkillDef`]).
    pub skill_path: Utf8PathBuf,
    /// The artifact the skill def's `scope_key` resolves to.
    #[arg(long)]
    pub artifact_id: String,
    /// The artifact's branch.
    #[arg(long, default_value = "main")]
    pub branch: String,
    /// BFS seed node ids (typically a prior `hylla search`/ingest result).
    /// Repeat `--seed` for multiple seeds.
    #[arg(long = "seed")]
    pub seeds: Vec<String>,
}

/// One suggested follow-up, wire-shaped for `--json` — mirrors
/// [`hylla_skill::SuggestedNext`] field-for-field.
#[derive(Debug, Serialize)]
pub struct SuggestedNextReport {
    /// The node just outside the group's boundary.
    pub node: String,
    /// The kind of the edge that leads to it.
    pub via_edge_kind: String,
}

/// `hylla skill`'s typed result — group + findings + suggested_next +
/// unknowns, matching [`hylla_skill::SkillResult`]'s own "never a
/// verdict" contract field-for-field.
#[derive(Debug, Serialize)]
pub struct SkillReport {
    /// Nodes visited, in BFS discovery order.
    pub nodes: Vec<String>,
    /// The bound this walk was run with.
    pub bound: u32,
    /// True when more nodes were reachable than `bound` allowed in.
    pub truncated: bool,
    /// Observations surfaced while building the group.
    pub findings: Vec<String>,
    /// Deterministic follow-up candidates.
    pub suggested_next: Vec<SuggestedNextReport>,
    /// Free-text gaps the caller should know about.
    pub unknowns: Vec<String>,
}

/// The page size this adapter drains `outgoing_edges` with — an internal
/// implementation detail (not a caller-visible cap): every page is fetched
/// and concatenated until the backend reports no more, so the result is
/// always the COMPLETE edge set regardless of this value (SPEC §1.1.22 NO
/// SILENT CAPS — this is cursor-draining, not truncation).
const EDGE_DRAIN_PAGE_SIZE: u32 = 500;

/// Adapts `&SqliteStorage` to [`GraphSource`] — the same one-line-forwarding
/// pattern `hylla-mcp`'s own `hylla_skill_run` tool uses, duplicated here
/// (rather than shared) because `hylla-mcp`'s adapter is private to that
/// crate and this CLI has no dependency-direction reason to expose it.
/// Drains `SqliteStorage::edges_page` in a loop (rather than the `Storage`
/// trait's `edges()` `BoxStream`) so this crate never needs `futures` as a
/// direct dependency for a single call site.
struct StorageSource<'a>(&'a SqliteStorage);

impl GraphSource for StorageSource<'_> {
    type Error = SqliteError;

    async fn outgoing_edges(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
        let limit = NonZeroU32::new(EDGE_DRAIN_PAGE_SIZE).expect("page size constant is non-zero");
        let mut edges = Vec::new();
        let mut after = None;
        loop {
            let page = self
                .0
                .edges_page(
                    EdgeQuery {
                        scope: Some(scope.clone()),
                        from: Some(id.clone()),
                        snapshot: at,
                        ..Default::default()
                    },
                    limit,
                    after,
                )
                .await?;
            let truncated = page.truncated;
            let next = page.next_cursor;
            edges.extend(page.items);
            if !truncated {
                break;
            }
            after = next;
        }
        Ok(edges)
    }

    async fn node_exists_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> Result<bool, Self::Error> {
        // Drain `nodes_page` (not the `Storage` trait's `BoxStream`, same
        // no-`futures`-dep rationale as `outgoing_edges`), matching `id`.
        // Detects an endpoint whose window closed at the pin while the incident
        // edge's window is still open. Storage owns the band rule, so existence
        // is exactly presence in this read at this pin — a Rust-side band test
        // would only make the answer disagree with the read it derives from
        // (`GraphSource`'s band-rule MUST-NOT).
        let limit = NonZeroU32::new(EDGE_DRAIN_PAGE_SIZE).expect("page size constant is non-zero");
        let mut after = None;
        loop {
            let page = self
                .0
                .nodes_page(
                    hylla_model::NodeQuery {
                        scope: Some(scope.clone()),
                        snapshot: at,
                        ..Default::default()
                    },
                    limit,
                    after,
                )
                .await?;
            if page.items.iter().any(|n| &n.core.id == id) {
                return Ok(true);
            }
            if !page.truncated {
                return Ok(false);
            }
            after = page.next_cursor;
        }
    }
}

/// Converts a wire-supplied raw id string into a [`NodeId`]. `NodeId`
/// derives `Deserialize` as a validation-free newtype over a `SmolStr`, so
/// round-tripping through `serde_json` is the only public way to build one
/// from an already-formed id string (the other public constructor,
/// `NodeIdBuilder`, composes a *new* id from segments — not what a seed
/// coming from a prior search/ingest result needs).
fn parse_node_id(raw: String) -> NodeId {
    serde_json::from_value(serde_json::Value::String(raw))
        .expect("NodeId's Deserialize is a validation-free newtype over a String")
}

/// Runs `args.skill_path` against the corpus `env` and its rows declare.
pub async fn run(env: &common::HostEnv, args: SkillArgs) -> anyhow::Result<SkillReport> {
    let storage = common::open_storage(env).await?;

    let toml = std::fs::read_to_string(&args.skill_path)
        .with_context(|| format!("read skill definition file {}", args.skill_path))?;
    let skill_def = SkillDef::from_toml(&toml).context("parse skill definition TOML")?;

    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let mut scopes = ScopeRegistry::new();
    scopes.register(skill_def.scope_key.clone(), Scope::Artifact(artifact));

    let seeds: Vec<NodeId> = args.seeds.into_iter().map(parse_node_id).collect();

    let source = StorageSource(&storage);
    // The CLI is the unbounded/manual skill surface (no lagom pin): read HEAD.
    // The authority-pinned path is the MCP `hylla_skill_run` tool.
    let result = run_skill(&source, &scopes, &skill_def, &seeds, None)
        .await
        .context("run skill")?;

    Ok(SkillReport {
        nodes: result
            .group
            .nodes
            .into_iter()
            .map(|n| n.to_string())
            .collect(),
        bound: result.group.bound.get(),
        truncated: result.group.truncated,
        findings: result.findings.into_iter().map(|f| f.message).collect(),
        suggested_next: result
            .suggested_next
            .into_iter()
            .map(|s| SuggestedNextReport {
                node: s.node.to_string(),
                via_edge_kind: s.via_edge_kind,
            })
            .collect(),
        unknowns: result.unknowns,
    })
}

/// CLI arguments for `hylla skill install`.
#[derive(Debug, Args)]
pub struct SkillInstallArgs {
    /// Destination path to write the rendered onboarding skill to. REQUIRED — a missing
    /// `--dest` is a clap error, never a silent default location (NO SILENT CAPS, and no
    /// surprise write under `cwd`/the data dir).
    #[arg(long)]
    pub dest: Utf8PathBuf,
}

/// `hylla skill install`'s typed result — where the rendered skill was persisted + written,
/// and its byte length. Serializable for `--json`.
#[derive(Debug, Serialize)]
pub struct SkillInstallReport {
    /// The settings.db skill name (PK) the content was upserted under.
    pub name: String,
    /// The `--dest` the rendered skill was written to.
    pub dest: String,
    /// Byte length of the rendered content (same bytes at `dest` and in settings.db).
    pub bytes: usize,
    /// The settings.db path the canonical editable copy was persisted to.
    pub settings_db: String,
}

impl SkillInstallReport {
    /// Print the typed install result: pretty JSON under `--json`, else a human summary line.
    ///
    /// This command prints its OWN report (dispatch returns `Ok(None)`) rather than routing
    /// through the shared [`crate::report::Report`] seam — that enum lives in `report.rs`,
    /// outside this unit's file scope; `serve` already establishes the print-then-`None`
    /// dispatch shape, so the deviation is contained + precedented.
    pub fn print(&self, json: bool) {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(self).expect("SkillInstallReport always serializes")
            );
        } else {
            println!(
                "installed usage skill '{}' ({} bytes) -> {} (persisted to {})",
                self.name, self.bytes, self.dest, self.settings_db
            );
        }
    }
}

/// Renders Hylla's onboarding usage skill (REAL generated content, never a stub — SPEC §6.14),
/// persists the canonical editable copy to settings.db, and writes the same bytes to the
/// explicit `--dest`. Prints a typed [`SkillInstallReport`] (`--json`-able) itself and returns
/// `Ok(())` — dispatch maps this to `Ok(None)` (no shared `Report`).
pub async fn install(
    env: &common::HostEnv,
    args: SkillInstallArgs,
    json: bool,
) -> anyhow::Result<()> {
    // The generated-content source of truth (hylla-mcp, above this crate — the CLI already deps
    // it for `serve`; the harness layer may NOT, hence the opaque byte hand-off there).
    let content = hylla_mcp::skills_content::render_onboarding_skill();

    // Resolve the settings.db path (data-dir authority) but DO NOT persist yet. ORDER is
    // load-bearing (S11): the user-visible --dest artifact must land DURABLY BEFORE we record
    // the install in settings.db, so a failed dest write can never leave a settings.db row that
    // claims an install which never reached disk (failed install ≠ no install).
    let dirs = common::root_dirs(env)?;
    let settings_db = dirs.settings_db.path.clone();

    // (1) Write the rendered skill to --dest ATOMICALLY (temp + fsync + rename + parent fsync,
    // S12): an interrupt/crash mid-write can never expose a truncated/partial dest — the rename
    // publishes only the complete bytes, and a failure leaves dest at its prior contents or
    // absent. Parent created if absent.
    if let Some(parent) = args.dest.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for --dest {}", args.dest))?;
    }
    write_atomic(&args.dest, content.as_bytes())
        .with_context(|| format!("write onboarding skill to {}", args.dest))?;

    // (2) Only AFTER the dest is durably in place, persist the canonical editable copy to
    // settings.db (parent created on a fresh install, mirroring `common::open_trust_gate`).
    if let Some(parent) = settings_db.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for settings db {settings_db}"))?;
    }
    let db = common::open_settings_at(&common::build_cascade(env)?, &settings_db).await?;
    db.skills_set(ONBOARDING_SKILL_NAME, &content)
        .await
        .context("persist onboarding usage skill to settings.db")?;

    SkillInstallReport {
        name: ONBOARDING_SKILL_NAME.to_string(),
        dest: args.dest.to_string(),
        bytes: content.len(),
        settings_db: settings_db.to_string(),
    }
    .print(json);
    Ok(())
}

/// Durably publish `bytes` at `dest` with all-or-nothing visibility (S12): write a sibling temp
/// file, `fsync` its contents, `rename` it over `dest` (atomic same-dir replace), then `fsync`
/// the parent directory so the new dirent survives a crash. A failure at any step leaves `dest`
/// either its prior contents or absent — NEVER a truncated/partial file. Sibling temp (same
/// dir) keeps the rename atomic rather than a cross-device copy; the temp is cleaned up
/// best-effort on error (it never becomes visible as `dest`, so no partial dest can leak).
fn write_atomic(dest: &Utf8Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;

    let parent = dest.parent().filter(|p| !p.as_str().is_empty());
    let file_name = dest.file_name().unwrap_or("skill");
    // Unique sibling temp name (pid + nanos) — avoids clobbering a concurrent installer's temp.
    let tmp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let tmp = match parent {
        Some(p) => p.join(&tmp_name),
        None => Utf8PathBuf::from(&tmp_name),
    };

    // Write + fsync the temp's contents in a closed scope so the handle is flushed before rename.
    let write_result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(tmp.as_std_path())?;
        f.write_all(bytes)?;
        f.sync_all()
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(tmp.as_std_path()); // cleanup only; original error wins
        return Err(e);
    }
    if let Err(e) = std::fs::rename(tmp.as_std_path(), dest.as_std_path()) {
        let _ = std::fs::remove_file(tmp.as_std_path()); // cleanup only; original error wins
        return Err(e);
    }
    // fsync the parent dir so the rename (new dirent) is durable, not just cached.
    if let Some(p) = parent {
        std::fs::File::open(p.as_std_path())?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage::{WorkingOpen, WorkingSetOp};
    use hylla_test_support::fixtures::make_node;
    use pretty_assertions::assert_eq;

    use super::*;
    use hylla_settings::SettingsDb;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/cli-skill-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: hylla_test_support::fixtures::fixture_axes(),
            enrichment: None,
        }
    }

    fn imports_edge(artifact: &ArtifactRef, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: hylla_test_support::fixtures::fixture_axes(),
        }
    }

    /// A `region_hash` CAS anchor for the working-overlay row.
    const REGION_HEX: &str = "ea797be75ac87c05";

    /// The band fixture this adapter's endpoint gate is read against: a legacy
    /// band-0 raw row (`Snapshot::new(1)`, applied FIRST because `apply` is
    /// forward-only), committed band 1, a SCALED in-flight overlay minted through
    /// the production `advance_working_set` leg, then committed band 2. Returns
    /// the legacy row and the overlay row.
    ///
    /// WHY a real overlay and not a raw sub-SCALE mint: `Snapshot::is_working` is
    /// true for a legacy raw value too, so a `Snapshot::new` "working" row would
    /// exercise the LEGACY class while claiming to be the working band. Plain
    /// `apply` and the `VeracityWrite` CAS arm reject a scaled working row
    /// outright, so the row storage's committed-pin guard excludes reaches the
    /// store only through `advance_working_set` or the `Structural` CAS arm —
    /// which admits working-band NODES as the legitimate GDD edit path. This
    /// fixture takes the `advance_working_set` leg.
    ///
    /// WHY band 2 exists: at a `committed(1)` pin the overlay at `working(1,1)` is
    /// already excluded by the window's `version_start <= pin` arm, so that pin
    /// cannot tell the band clause apart from ordinary window ordering. A pin
    /// ABOVE the overlay's start is what puts the band clause in reach; which
    /// exclusion actually fires is pinned down by the stored-start assertion
    /// below TOGETHER WITH the HEAD positive control in the test.
    async fn band_fixture(artifact: &ArtifactRef) -> (SqliteStorage, Node, Node) {
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        let legacy = make_node(artifact, "legacy.rs", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                position: hylla_test_support::fixtures::fixture_position(),
                evict_file_paths: Vec::new(),
                nodes: vec![legacy.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply legacy raw band");

        let committed = make_node(artifact, "a.rs", Snapshot::committed(1).unwrap().value());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                position: hylla_test_support::fixtures::fixture_position(),
                evict_file_paths: Vec::new(),
                nodes: vec![committed],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed band 1");

        let working = Snapshot::working(1, 1).unwrap();
        let w = hylla_test_support::fixtures::make_located_node(
            artifact,
            "w.rs",
            working.value(),
            REGION_HEX,
        );
        storage
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                position: hylla_test_support::fixtures::fixture_position(),
                node: w.clone(),
            })])
            .await
            .expect("advance working set");

        // The doc argument above holds only while the STORED overlay start sits
        // below the pin, so read it back rather than trusting the mint. A bare
        // reorder of the band-2 apply above this open does NOT reach here: the
        // open's band would no longer be the artifact's session band and the
        // adapter rejects it loudly with zero writes. What this catches is that
        // reorder CARRIED THROUGH — re-minting the overlay in the band the
        // reorder binds the session to, which stores a start ABOVE the pin and
        // would let the negative arm below pass on the window bound instead of
        // the band clause.
        //
        // Sole exclusion is this assertion PLUS this read itself: the start under
        // the pin rules out the window-start explanation, and the unpinned
        // `get_node` below already forces the rest — resolving the same id in the
        // same scope rules out a closed window and a mismatched scope, artifact or
        // branch. It reads the pre-band-2 state, so the test's own HEAD control is
        // what carries that reading past the last fixture write.
        let stored = storage
            .get_node(&scope, &w.core.id)
            .await
            .expect("stored overlay read");
        assert!(
            stored.version.version_start.value() < Snapshot::committed(2).unwrap().value(),
            "the stored overlay must start BELOW the committed(2) pin, or the band clause is not the sole exclusion: {:?}",
            stored.version.version_start
        );

        // Band 2 lands AFTER the overlay opened: `advance_working_set` binds a
        // session to the CURRENT committed band, so within this two-band fixture
        // that is the ordering that leaves the overlay BELOW a committed pin.
        let later = make_node(
            artifact,
            "later.rs",
            Snapshot::committed(2).unwrap().value(),
        );
        storage
            .apply(ChangeSet {
                scope,
                position: hylla_test_support::fixtures::fixture_position(),
                evict_file_paths: Vec::new(),
                nodes: vec![later],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed band 2");

        (storage, legacy, w)
    }

    /// ORACLE: the CLI `GraphSource` forwards the band question to storage rather
    /// than deciding it. At a committed pin the legacy band-0 raw row IS present
    /// in storage's own read, so this endpoint gate must report it; the scaled
    /// in-flight overlay is excluded by storage's band clause, so it must not.
    /// A Rust-side `is_working` skip cannot tell those two apart (both are
    /// "working" by that predicate) and reddens the legacy arm.
    #[tokio::test]
    async fn node_exists_at_reports_the_legacy_raw_row_and_not_the_overlay_at_a_committed_pin() {
        let artifact = artifact();
        let (storage, legacy, w) = band_fixture(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let source = StorageSource(&storage);
        let pin = SnapshotPredicate::at(Snapshot::committed(2).unwrap());

        assert!(
            source
                .node_exists_at(&scope, &legacy.core.id, Some(pin))
                .await
                .expect("legacy endpoint read"),
            "storage keeps a legacy band-0 raw row at a committed pin, so the endpoint gate must report it"
        );
        assert!(
            !source
                .node_exists_at(&scope, &w.core.id, Some(pin))
                .await
                .expect("overlay endpoint read"),
            "storage's own band clause excludes another session's scaled overlay at a committed pin"
        );
        // Positive control on the arm above: the overlay row EXISTS and is
        // pageable, so its absence at the pin is the pin excluding it rather than
        // a fixture that never wrote it.
        assert!(
            source
                .node_exists_at(&scope, &w.core.id, None)
                .await
                .expect("overlay HEAD read"),
            "the overlay row must be readable at HEAD, or the committed-pin arm proves nothing"
        );
    }

    /// Real, in-process SQLite-backed proof: a skill def file on disk, seeded
    /// graph data, and a real bounded-BFS skill run producing group +
    /// suggested_next with no verdict field anywhere in the report type.
    ///
    /// `run` opens its own fresh in-memory storage per call (via
    /// `common::open_storage`), so a store seeded here cannot be handed to
    /// a later `run(...)` call over the same handle. This test therefore
    /// exercises `run_skill` (the exact call `run` itself delegates to,
    /// using this module's own `StorageSource` adapter) against a
    /// hand-opened, hand-seeded store — the real engine call, proven
    /// against real storage, without that process-boundary mismatch.
    #[tokio::test]
    async fn skill_run_returns_a_bounded_graph_group_from_a_real_skill_def_file() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let edges = vec![imports_edge(&artifact, &a, &b)];

        let config_dir = tempfile::tempdir().unwrap();
        let skill_path =
            camino::Utf8PathBuf::from_path_buf(config_dir.path().join("skill.toml")).unwrap();
        std::fs::write(
            &skill_path,
            "name = \"trace-imports\"\nscope_key = \"target\"\nedge_kinds = [\"imports\"]\nbound = 50\n",
        )
        .unwrap();

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage
            .apply(ChangeSet {
                scope,
                position: hylla_test_support::fixtures::fixture_position(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges,
            })
            .await
            .expect("apply");

        let skill_def =
            SkillDef::from_toml(&std::fs::read_to_string(&skill_path).unwrap()).unwrap();
        let mut scopes = ScopeRegistry::new();
        scopes.register(
            skill_def.scope_key.clone(),
            Scope::Artifact(artifact.clone()),
        );
        let source = StorageSource(&storage);
        let result = run_skill(
            &source,
            &scopes,
            &skill_def,
            std::slice::from_ref(&a.core.id),
            None,
        )
        .await
        .expect("run_skill");

        assert_eq!(result.group.nodes, vec![a.core.id, b.core.id]);
        assert!(!result.group.truncated);
    }

    /// Acceptance (f): `skill install` writes the REAL rendered onboarding skill (non-stub) to
    /// `--dest` AND persists the byte-exact copy to the settings.db resolved under the data root.
    #[tokio::test]
    async fn install_writes_real_render_to_dest_and_persists_to_settings_db() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        let config = common::HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(root.clone()).unwrap(),
        );
        let dest =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("out/onboarding.md")).unwrap();

        install(&config, SkillInstallArgs { dest: dest.clone() }, true)
            .await
            .expect("install");

        let expected = hylla_mcp::skills_content::render_onboarding_skill();
        // REAL render, non-stub: dest bytes equal the generated content (parent dir created too).
        let on_disk = std::fs::read_to_string(dest.as_std_path()).unwrap();
        assert_eq!(on_disk, expected, "dest holds the real rendered skill");
        assert!(
            on_disk.contains("Getting started with Hylla"),
            "non-stub generated content"
        );

        // Persisted byte-exact to the settings.db under the resolved data root.
        let settings_db = camino::Utf8PathBuf::from_path_buf(root.join("settings.db")).unwrap();
        let db = SettingsDb::open(&settings_db)
            .await
            .expect("open settings.db");
        let stored = db
            .skills_get("onboarding")
            .await
            .expect("get")
            .expect("persisted row");
        assert_eq!(stored.content, expected, "settings.db copy is byte-exact");
    }

    /// S11: dest-first ordering means a FAILED dest write leaves NO settings.db row (failed
    /// install ≠ recorded install). Inject failure via a read-only parent so the dest subdir
    /// (and thus the dest) cannot be created; assert install errors and settings.db never
    /// materializes an onboarding row.
    #[cfg(unix)]
    #[tokio::test]
    async fn install_dest_write_failure_leaves_no_settings_db_row() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        let config = common::HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(root.clone()).unwrap(),
        );

        // Read-only parent → create_dir_all of the dest's subdir fails, so the dest write fails
        // BEFORE any settings.db touch.
        let ro = dir.path().join("readonly");
        std::fs::create_dir(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        let dest = camino::Utf8PathBuf::from_path_buf(ro.join("sub/onboarding.md")).unwrap();

        let err = install(&config, SkillInstallArgs { dest }, true)
            .await
            .expect_err("dest write into a read-only dir must fail");
        assert!(
            err.chain()
                .any(|c| c.to_string().contains("onboarding") || c.to_string().contains("--dest")),
            "expected dest-write context in the error chain, got: {err:#}"
        );

        // Dest-first ordering proof: settings.db never came into existence (DB step unreached),
        // so there is categorically no persisted onboarding row.
        assert!(
            !root.join("settings.db").exists(),
            "failed dest write must not persist a settings.db (no DB row)"
        );

        // Restore perms so tempdir cleanup can remove the read-only dir.
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// S12: a successful install publishes the dest ATOMICALLY and leaves no `.tmp-*` residue —
    /// the temp file is renamed away, never left beside the dest.
    #[tokio::test]
    async fn install_leaves_no_temp_residue_beside_dest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("state");
        let config = common::HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(root.clone()).unwrap(),
        );
        let out = dir.path().join("out");
        let dest = camino::Utf8PathBuf::from_path_buf(out.join("onboarding.md")).unwrap();

        install(&config, SkillInstallArgs { dest: dest.clone() }, true)
            .await
            .expect("install");

        assert!(dest.as_std_path().is_file(), "dest published");
        let residue: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(
            residue.is_empty(),
            "no atomic-write temp residue left: {residue:?}"
        );
    }

    #[tokio::test]
    async fn run_rejects_a_skill_def_file_that_does_not_exist() {
        let config_dir = tempfile::tempdir().unwrap();
        let root = camino::Utf8PathBuf::from_path_buf(config_dir.path().to_path_buf()).unwrap();
        // `:memory:` keeps the corpus off disk; the data root keeps settings.db
        // off the real root, which the corpus row does not move.
        SettingsDb::open(&root.join("settings.db"))
            .await
            .expect("open settings.db")
            .setting_set(
                hylla_config::STORAGE_ROW,
                &serde_json::json!({"db_path": ":memory:"}),
            )
            .await
            .expect("write the storage row");

        let err = run(
            &common::HostEnv::with_data_dir(&root),
            SkillArgs {
                skill_path: camino::Utf8PathBuf::from_path_buf(
                    config_dir.path().join("missing.toml"),
                )
                .unwrap(),
                artifact_id: "github.com/hylla-io/cli-skill-fixture".to_string(),
                branch: "main".to_string(),
                seeds: Vec::new(),
            },
        )
        .await
        .expect_err("missing skill definition file must be an error");
        assert!(
            err.downcast_ref::<std::io::Error>().is_some(),
            "expected the root cause to be the io::Error from a missing skill definition file, got: {err:#}"
        );
    }
}
