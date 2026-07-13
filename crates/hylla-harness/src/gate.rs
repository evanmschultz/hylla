//! lagom gatekeeper seam (unit H6) — the per-spawn mint → persist → refire
//! lifecycle over lagom's narrow-only projection engine (SPEC §14.1;
//! §1.1.28-29 sandboxed spawns).
//!
//! Every harness spawn gets an EPHEMERAL sealed MCP projection: a sealed
//! integrator `base` policy (the ceiling every role starts from —
//! `packaging/lagom/{researcher,enrichment,gdd-editor}.toml`) narrowed by an
//! optional per-agent `overlay`, resolved once via [`lagom_core::mint`] into a
//! [`MintRecord`]. The record is persisted to `<rundir>/lagom/mint.json` so the
//! run is **refirable** — [`refire`] reproduces the exact projection
//! byte-for-byte even after the on-disk config drifts (SPEC §8.2). The seeded
//! `.mcp.json` entry references ONLY that per-run minted record (never the
//! shared packaging TOML), so a spawn can never inherit a wider surface than the
//! one minted for it.
//!
//! **Boundary.** This module accepts a pre-built `base: &Policy` and an optional
//! pre-built `overlay: &Policy`. Loading `base` from `packaging/lagom/*.toml`
//! (lagom's flat human TOML surface) is the canonical `lagom_config::load`'s job
//! — a dep the workflow lane wires in; the recipe→overlay compiler is likewise
//! the workflow lane's. This crate stays on `lagom-core` (transport-less, pure)
//! so the gate seam is testable with zero I/O beyond the run-dir writes.
//!
//! **Narrow-only, two ways.** (1) [`mint_gate`] surfaces any *widening* overlay
//! as a typed [`GateError::Widen`] (lagom's `merge` IS the sandbox enforcement,
//! SPEC §5.2). (2) [`verify_narrows`] is a defense-in-depth pre-serve check: it
//! projects both policies against the live upstream `tools/list` and asserts the
//! minted surface is a subset of the base surface, catching any widening a
//! hand-built [`MintRecord`] might smuggle past the merge gate.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::AsyncWriteExt;

use crate::rundir::SeededRunDir;

pub use lagom_core::{MintRecord, Policy, ResolvedPolicy, ToolDef, UpstreamCommand, refire};
use lagom_core::{mint, project};

/// Filename of the persisted mint record inside `<rundir>/lagom/`.
const MINT_FILE: &str = "mint.json";

/// The lagom binary a seeded `.mcp.json` entry launches (wraps the upstream
/// `hylla serve` child; SPEC §14.1 isolation).
const LAGOM_CMD: &str = "lagom";

/// Failures across the mint → persist → refire → verify lifecycle. Typed
/// variants (never string-matched) per the workspace error policy; callers
/// branch on the kind (HYLLA.md §8).
#[derive(Debug, Error)]
pub enum GateError {
    /// The overlay attempted to *widen* the sealed base (re-keep a dropped tool,
    /// loosen a constraint, unpin an arg). This IS the sandbox enforcement —
    /// widening is rejected at mint time (SPEC §5.2). Wraps lagom's
    /// [`lagom_core::MergeError`].
    #[error("overlay widens sealed base policy: {0}")]
    Widen(#[from] lagom_core::MergeError),

    /// Defense-in-depth: the minted projection exposes a downstream tool the base
    /// projection does not — a narrow-only violation [`verify_narrows`] caught
    /// against the live upstream surface before serve. Carries the offending
    /// tool name(s).
    #[error("minted projection widens base surface; extra tool(s): {0}")]
    ProjectionWidens(String),

    /// Serializing the [`MintRecord`] to JSON failed (should be infallible for a
    /// well-formed record; surfaced rather than unwrapped).
    #[error("serializing mint record: {0}")]
    Serialize(#[source] serde_json::Error),

    /// Writing the mint record to `<rundir>/lagom/mint.json` failed.
    #[error("persisting mint record to {path}: {source}")]
    Persist {
        /// The record path that failed to write.
        path: Utf8PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Reading a persisted mint record from disk failed.
    #[error("reading mint record {path}: {source}")]
    Read {
        /// The record path that failed to read.
        path: Utf8PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// A persisted mint record was not valid [`MintRecord`] JSON.
    #[error("parsing mint record {path}: {source}")]
    Parse {
        /// The record path whose contents were malformed.
        path: Utf8PathBuf,
        /// The underlying JSON error.
        #[source]
        source: serde_json::Error,
    },
}

/// A minted, persisted, seed-ready gate for one spawn — the bundle
/// [`mint_and_seed`] returns.
///
/// Groups the three artifacts a spawn needs: the [`MintRecord`] (provenance +
/// resolved policy), the on-disk `mint.json` path it was persisted to, and the
/// `.mcp.json` `mcpServers` seed referencing that path. Feed [`Self::mcp_seed`]
/// straight into a profile's [`crate::profile::ConfigSeed::mcp_seed`].
#[derive(Debug, Clone)]
pub struct MintedGate {
    /// The resolved projection + provenance minted for this spawn.
    pub record: MintRecord,
    /// Absolute path the record was persisted to (`<rundir>/lagom/mint.json`).
    pub record_path: Utf8PathBuf,
    /// The `{"mcpServers": {…}}` seed referencing ONLY [`Self::record_path`].
    pub mcp_seed: Value,
}

/// Mint an ephemeral projection for one spawn: narrow `base` by an optional
/// `overlay`, recording provenance for refire (SPEC §8.1-8.2).
///
/// A *widening* overlay is rejected as [`GateError::Widen`] — the sandbox
/// enforcement (SPEC §5.2). Deterministic: identical inputs mint a
/// byte-identical [`MintRecord`], the precondition [`refire`] relies on.
pub fn mint_gate(
    run_id: impl Into<String>,
    base: &Policy,
    overlay: Option<&Policy>,
    upstream: UpstreamCommand,
) -> Result<MintRecord, GateError> {
    Ok(mint(run_id, base, overlay, upstream)?)
}

/// Persist a [`MintRecord`] to `<rundir>/lagom/mint.json` (created + fsynced),
/// returning its path (SPEC §8.2).
///
/// `run` is a [`SeededRunDir`] by type-state, so `lagom/` provably exists (unit
/// H2) — this never races a half-created tree. Written pretty for auditability;
/// the refire roundtrip is byte-identical at the [`ResolvedPolicy`] layer
/// regardless of on-disk formatting.
pub async fn persist_mint(
    run: &SeededRunDir,
    record: &MintRecord,
) -> Result<Utf8PathBuf, GateError> {
    let path = run.lagom().join(MINT_FILE);
    let bytes = serde_json::to_vec_pretty(record).map_err(GateError::Serialize)?;
    let persist_err = |source: std::io::Error| GateError::Persist {
        path: path.clone(),
        source,
    };
    let mut file = tokio::fs::File::create(path.as_std_path())
        .await
        .map_err(persist_err)?;
    file.write_all(&bytes).await.map_err(persist_err)?;
    // fsync: the seeded `.mcp.json` will point `lagom refire` at this record, so
    // it must be durable before the spawn that reads it can run.
    file.sync_all().await.map_err(persist_err)?;
    Ok(path)
}

/// Load a [`MintRecord`] persisted by [`persist_mint`] (the refire input,
/// SPEC §8.2).
pub async fn load_mint(path: impl AsRef<Utf8Path>) -> Result<MintRecord, GateError> {
    let path = path.as_ref();
    let bytes = tokio::fs::read(path.as_std_path())
        .await
        .map_err(|source| GateError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    serde_json::from_slice(&bytes).map_err(|source| GateError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Assert the minted policy's projected surface is a SUBSET of the base's —
/// narrow-only, checked against the live upstream `tools/list` (SPEC §5.2,
/// §5.3).
///
/// Defense-in-depth beyond [`mint_gate`]'s merge gate: projects `base` and
/// `minted` against the same probed `upstream` surface and errors
/// ([`GateError::ProjectionWidens`]) if the minted projection exposes any
/// downstream (post-rename) tool name the base projection does not. A pass means
/// the minted surface can never let an agent *see* a tool the sealed ceiling
/// dropped.
pub fn verify_narrows(
    upstream: &[ToolDef],
    base: &Policy,
    minted: &Policy,
) -> Result<(), GateError> {
    let base_names: BTreeSet<String> = project(upstream, base)
        .into_iter()
        .map(|d| d.name)
        .collect();
    let extra: Vec<String> = project(upstream, minted)
        .into_iter()
        .map(|d| d.name)
        .filter(|name| !base_names.contains(name))
        .collect();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(GateError::ProjectionWidens(extra.join(", ")))
    }
}

/// Build the `.mcp.json` `mcpServers` seed for a minted spawn: a single entry
/// keyed by `server_name` launching `lagom refire --record <mint.json> --
/// <upstream>` (SPEC §14.1).
///
/// **Refire, not `serve --config`.** The per-run artifact is a [`MintRecord`]
/// (JSON), not a `lagom.toml`; only `lagom refire --record` consumes it, and
/// only refire reproduces the minted projection byte-for-byte (`serve --config`
/// re-resolves + drift-validates against the live upstream, which is not the
/// byte-identical guarantee this seam promises — SPEC §8.2). The trailing `--`
/// upstream is the record's own recorded launch command, passed explicitly so
/// the entry is self-documenting and the binary is relocatable.
///
/// The result shape (`{"mcpServers": {<name>: {"command", "args"}}}`) is exactly
/// what [`crate::profile::ConfigSeed::mcp_seed`] carries and the harness adapters
/// consume — references ONLY `mint_record_path`, never a shared packaging file.
pub fn seed_mcp_config(
    server_name: &str,
    mint_record_path: &Utf8Path,
    upstream: &UpstreamCommand,
) -> Value {
    let mut args: Vec<Value> = vec![
        json!("refire"),
        json!("--record"),
        json!(mint_record_path.as_str()),
        json!("--"),
        json!(upstream.command),
    ];
    args.extend(upstream.args.iter().map(|a| json!(a)));
    json!({
        "mcpServers": {
            server_name: {
                "command": LAGOM_CMD,
                "args": args,
            }
        }
    })
}

/// One-call gate for a spawn: mint `base`↓`overlay`, persist to
/// `<rundir>/lagom/mint.json`, and build the refire seed referencing it.
///
/// Returns a [`MintedGate`] bundling the record, its path, and the
/// `mcpServers` seed. Widening overlays fail as [`GateError::Widen`] before any
/// disk write. The narrow-only projection check ([`verify_narrows`]) stays a
/// SEPARATE caller step because it needs the live upstream `tools/list`, probed
/// at spawn — not available here.
pub async fn mint_and_seed(
    run: &SeededRunDir,
    run_id: impl Into<String>,
    base: &Policy,
    overlay: Option<&Policy>,
    upstream: UpstreamCommand,
    server_name: &str,
) -> Result<MintedGate, GateError> {
    let record = mint_gate(run_id, base, overlay, upstream)?;
    let record_path = persist_mint(run, &record).await?;
    let mcp_seed = seed_mcp_config(server_name, &record_path, &record.resolved.upstream);
    Ok(MintedGate {
        record,
        record_path,
        mcp_seed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rundir::RunDir;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    /// Sealed base keeping only `search` (`hylla_search` stand-in); everything
    /// else dropped — the researcher-role ceiling shape.
    fn sealed_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "search": { "presence": "keep" } }
        }))
        .unwrap()
    }

    /// Legal narrowing overlay: additionally drop `search` (narrower still).
    fn narrowing_overlay() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "search": { "presence": "drop" } }
        }))
        .unwrap()
    }

    /// Illegal widening overlay: re-key a dropped-by-default tool to `keep`.
    fn widening_overlay() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "ingest": { "presence": "keep" } }
        }))
        .unwrap()
    }

    fn upstream() -> UpstreamCommand {
        UpstreamCommand {
            command: "hylla".into(),
            args: vec!["serve".into()],
            env: vec![],
        }
    }

    /// Two upstream tools; a sealed base keeps `search` only, so the base
    /// projection = {search} and any minted projection must stay within it.
    fn upstream_defs() -> Vec<ToolDef> {
        vec![
            ToolDef::new("search", Some("Search.".into()), json!({"type": "object"})),
            ToolDef::new("ingest", Some("Ingest.".into()), json!({"type": "object"})),
        ]
    }

    async fn seeded() -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let run = RunDir::new(&base, "run-gate-1").seed().await.expect("seed");
        (tmp, run)
    }

    #[test]
    fn mint_gate_narrows_base_with_overlay() {
        let record =
            mint_gate("r", &sealed_base(), Some(&narrowing_overlay()), upstream()).unwrap();
        assert_eq!(
            record.resolved.policy.tools["search"].presence,
            Some(lagom_core::Presence::Drop)
        );
        assert_eq!(record.resolved.upstream, upstream());
    }

    #[test]
    fn mint_gate_rejects_widening_overlay_as_typed_error() {
        let err =
            mint_gate("r", &sealed_base(), Some(&widening_overlay()), upstream()).unwrap_err();
        assert!(matches!(err, GateError::Widen(_)), "got {err:?}");
    }

    #[test]
    fn mint_gate_without_overlay_is_base() {
        let record = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        assert_eq!(record.resolved.policy, sealed_base());
    }

    #[tokio::test]
    async fn persist_writes_to_rundir_lagom_mint_json() {
        let (_tmp, run) = seeded().await;
        let record = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        let path = persist_mint(&run, &record).await.unwrap();
        assert_eq!(path, run.lagom().join("mint.json"));
        assert!(path.is_file(), "mint.json must exist at {path}");
    }

    /// ACCEPTANCE: mint → persist → refire roundtrip yields a byte-identical
    /// `ResolvedPolicy` (SPEC §8.2).
    #[tokio::test]
    async fn mint_persist_refire_roundtrip_is_byte_identical() {
        let (_tmp, run) = seeded().await;
        let record =
            mint_gate("r", &sealed_base(), Some(&narrowing_overlay()), upstream()).unwrap();
        let path = persist_mint(&run, &record).await.unwrap();

        let loaded = load_mint(&path).await.unwrap();
        let refired = refire(&loaded);

        assert_eq!(
            serde_json::to_string(&refired).unwrap(),
            serde_json::to_string(&record.resolved).unwrap(),
            "refired ResolvedPolicy must be byte-identical to the minted one"
        );
        // And the whole record round-trips losslessly through disk.
        assert_eq!(loaded, record);
    }

    /// Refire is deterministic: repeated refires of the same record are
    /// byte-identical (the retry contract).
    #[tokio::test]
    async fn refire_is_deterministic_across_retries() {
        let (_tmp, run) = seeded().await;
        let record = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        let path = persist_mint(&run, &record).await.unwrap();
        let a = refire(&load_mint(&path).await.unwrap());
        let b = refire(&load_mint(&path).await.unwrap());
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
    }

    #[tokio::test]
    async fn load_missing_record_is_read_error() {
        let (_tmp, run) = seeded().await;
        let missing = run.lagom().join("mint.json");
        let err = load_mint(&missing).await.unwrap_err();
        assert!(matches!(err, GateError::Read { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn load_malformed_record_is_parse_error() {
        let (_tmp, run) = seeded().await;
        let path = run.lagom().join("mint.json");
        tokio::fs::write(path.as_std_path(), b"not json")
            .await
            .unwrap();
        let err = load_mint(&path).await.unwrap_err();
        assert!(matches!(err, GateError::Parse { .. }), "got {err:?}");
    }

    /// ACCEPTANCE: a minted projection ⊆ the base projection passes; a minted
    /// projection exposing a tool the base dropped fails as a typed widening.
    #[test]
    fn verify_narrows_accepts_subset_and_rejects_superset() {
        let base = sealed_base();
        // Minted = base further narrowed (drops search too): {} ⊆ {search}. OK.
        let minted_ok = mint_gate("r", &base, Some(&narrowing_overlay()), upstream())
            .unwrap()
            .resolved
            .policy;
        assert!(verify_narrows(&upstream_defs(), &base, &minted_ok).is_ok());

        // A hand-built "minted" policy that keeps `ingest` (which base drops) —
        // simulates a widening slipping past the merge gate. Must be caught.
        let widened: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": {
                "search": { "presence": "keep" },
                "ingest": { "presence": "keep" }
            }
        }))
        .unwrap();
        let err = verify_narrows(&upstream_defs(), &base, &widened).unwrap_err();
        match err {
            GateError::ProjectionWidens(tools) => assert!(tools.contains("ingest"), "{tools}"),
            other => panic!("expected ProjectionWidens, got {other:?}"),
        }
    }

    /// ACCEPTANCE: the seed references ONLY the minted record (refire --record),
    /// launches `lagom`, trails the recorded upstream, and is consumable by the
    /// harness adapters' isolation extractor as exactly one server.
    #[test]
    fn seed_references_only_minted_record_and_is_adapter_shaped() {
        let record_path = Utf8Path::new("/runs/run-gate-1/lagom/mint.json");
        let seed = seed_mcp_config("hylla", record_path, &upstream());

        let entry = &seed["mcpServers"]["hylla"];
        assert_eq!(entry["command"], json!(LAGOM_CMD));
        assert_eq!(
            entry["args"],
            json!([
                "refire",
                "--record",
                "/runs/run-gate-1/lagom/mint.json",
                "--",
                "hylla",
                "serve"
            ])
        );
        // References the per-run minted record, never a shared packaging TOML.
        let text = serde_json::to_string(&seed).unwrap();
        assert!(
            !text.contains("packaging/lagom"),
            "must not reference shared base config"
        );
        assert!(
            text.contains("mint.json"),
            "must reference the minted record"
        );

        // The adapters' isolation extractor accepts it as exactly one server.
        let servers = crate::adapters::support::mcp_servers(&seed).expect("valid seed shape");
        assert_eq!(servers.len(), 1);
        assert!(servers.contains_key("hylla"));
    }

    #[tokio::test]
    async fn mint_and_seed_bundles_record_path_and_seed() {
        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(&run, "r", &sealed_base(), None, upstream(), "hylla")
            .await
            .unwrap();
        assert_eq!(gate.record_path, run.lagom().join("mint.json"));
        assert!(gate.record_path.is_file());
        // Seed points at the persisted record.
        let args = &gate.mcp_seed["mcpServers"]["hylla"]["args"];
        assert_eq!(args[2], json!(gate.record_path.as_str()));
        // Persisted record refires byte-identically to the bundled one.
        let refired = refire(&load_mint(&gate.record_path).await.unwrap());
        assert_eq!(
            serde_json::to_string(&refired).unwrap(),
            serde_json::to_string(&gate.record.resolved).unwrap()
        );
    }

    #[tokio::test]
    async fn mint_and_seed_rejects_widening_before_write() {
        let (_tmp, run) = seeded().await;
        let err = mint_and_seed(
            &run,
            "r",
            &sealed_base(),
            Some(&widening_overlay()),
            upstream(),
            "hylla",
        )
        .await
        .unwrap_err();
        assert!(matches!(err, GateError::Widen(_)), "got {err:?}");
        // No record written — the widening aborted before persist.
        assert!(!run.lagom().join("mint.json").exists());
    }
}
