//! Authority-mint BOUNDARY e2e (unit G14-D, AC7) — env-UN-gated, deterministic.
//!
//! Drives the FULL pipeline hylla-harness owns for a bound spawn using REAL
//! lagom-core functions + REAL on-disk mint persistence (a seeded [`RunDir`]):
//!
//!   [`SpawnScope`] → [`compile_authority_overlay`] → [`mint_and_seed`] (persist
//!   `mint.json` to `<rundir>/lagom/`) → [`load_mint`] + [`refire`] → lagom
//!   `project` (agent-visible surface) + lagom `rewrite` (upstream call).
//!
//! # Why this substrate, not a real `hylla serve` subprocess
//! The task allows a real `hylla serve` binary OR, absent an un-gated spawn
//! pattern, an in-process bound server. hylla-harness deliberately does NOT
//! depend on `hylla-mcp`/`hylla-storage-libsql` (H8 boundary discipline) and no
//! un-gated `hylla serve` authority-binding harness pattern exists; adding those
//! deps would couple this crate to `hylla-mcp` (under concurrent G14-B4 change).
//! So the boundary is exercised at the EXACT enforcement primitive lagom gives a
//! bound spawn — schema projection (the agent cannot FORM a cross-scope call) +
//! call rewrite (a forged branch/snapshot is OVERWRITTEN before it reaches the
//! upstream). The libsql read-rejection half (a bound call naming another
//! branch/future snapshot → typed authority error) is locked by the real-libsql
//! `authority_gate` suite in `hylla-mcp` (G14-B2). Together they cover AC7.
//!
//! The pin is STRUCTURAL prevention: with `version_pin` pinned, the agent cannot
//! even express a future snapshot (the arg is gone from the schema) — a stronger
//! guarantee than a runtime rejection.

use camino::Utf8PathBuf;
use hylla_harness::rundir::RunDir;
use hylla_harness::{
    Policy, SnapshotPin, SpawnScope, ToolDef, UpstreamCommand, compile_authority_overlay,
    load_mint, mint_and_seed, refire, verify_authority_pins,
};
use lagom_core::{ToolCall, project, rewrite};
use serde_json::json;

/// Sealed researcher-shaped ceiling keeping one bounded read tool.
fn sealed_base() -> Policy {
    serde_json::from_value(json!({
        "default_presence": "drop",
        "tools": { "hylla_search": { "presence": "keep" } }
    }))
    .unwrap()
}

/// Live upstream surface: `hylla_search` exposes the full authority triple + the
/// optional `version_range` guard + a free `query`.
fn upstream() -> Vec<ToolDef> {
    vec![ToolDef::new(
        "hylla_search",
        Some("Bounded search over the graph.".into()),
        json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "artifact_id": {"type": "string"},
                "branch": {"type": "string"},
                "version_pin": {"type": "string"},
                "version_range": {"type": "string"}
            },
            "required": ["query", "artifact_id", "branch", "version_pin"]
        }),
    )]
}

fn upstream_cmd() -> UpstreamCommand {
    UpstreamCommand {
        command: "hylla".into(),
        args: vec!["serve".into()],
        env: vec![],
    }
}

/// AC7 end-to-end: mint a bound authority overlay, persist it, refire it off
/// disk, and prove the refired projection both HIDES the pinned scope (structural
/// prevention) and OVERWRITES a forged cross-scope call (reveals nothing).
#[tokio::test]
async fn bound_mint_refires_and_pins_every_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base_dir = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
    let run = RunDir::new(&base_dir, "run-g14d")
        .seed()
        .await
        .expect("seed");

    let scope = SpawnScope {
        workflow_id: "wf-authority".into(),
        artifact_id: "github.com/me/foo".into(),
        branch: "main".into(),
        snapshot: SnapshotPin::Concrete(5),
        card: None,
        node: None,
    };
    let base = sealed_base();
    let up = upstream();

    // Compile → the version_range pin-to-absent gap is surfaced (AC3), not hacked.
    let compiled = compile_authority_overlay(&scope, &base, &up).expect("compile");
    assert!(
        compiled
            .capability_gaps
            .iter()
            .any(|g| g.arg == "version_range"),
        "version_range capability gap must be surfaced"
    );

    // Mint + persist to <rundir>/lagom/mint.json.
    let gate = mint_and_seed(
        &run,
        "wf-authority",
        &base,
        Some(&compiled.overlay),
        upstream_cmd(),
        "hylla",
    )
    .await
    .expect("mint+seed");
    assert!(gate.record_path.is_file(), "mint.json persisted");

    // Refire off disk — byte-identical resolved policy (the serve input).
    let loaded = load_mint(&gate.record_path).await.expect("load");
    let resolved = refire(&loaded);

    // The persisted record's pins match the intended scope (AC4).
    verify_authority_pins(&scope, &base, &up, &loaded).expect("pins survived");

    // Agent-visible surface: the pinned triple is GONE — a bound agent cannot
    // even NAME another branch or a future snapshot (structural prevention).
    let projected = project(&up, &resolved.policy);
    let def = projected
        .iter()
        .find(|d| d.name == "hylla_search")
        .expect("search kept");
    let props = def.input_schema["properties"].as_object().unwrap();
    assert!(!props.contains_key("artifact_id"), "artifact_id hidden");
    assert!(!props.contains_key("branch"), "branch hidden");
    assert!(!props.contains_key("version_pin"), "version_pin hidden");
    assert!(props.contains_key("query"), "query still settable");

    // A forged call (another branch + a FUTURE snapshot) is OVERWRITTEN to the
    // pinned scope before it reaches the upstream — reveals nothing.
    let forged = ToolCall::new(
        "hylla_search",
        json!({
            "query": "exfiltrate",
            "artifact_id": "github.com/evil/other",
            "branch": "attacker",
            "version_pin": "snapshot:99999"
        }),
    );
    let upstream_call = rewrite(&forged, &resolved.policy).expect("rewrite");
    assert_eq!(upstream_call.name, "hylla_search");
    assert_eq!(
        upstream_call.arguments["artifact_id"],
        json!("github.com/me/foo")
    );
    assert_eq!(upstream_call.arguments["branch"], json!("main"));
    assert_eq!(upstream_call.arguments["version_pin"], json!("snapshot:5"));
    assert_eq!(upstream_call.arguments["query"], json!("exfiltrate"));
}
