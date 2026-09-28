//! Locks `hylla_runtime::upstream::probe_upstream_tools` against the REAL `hylla serve` binary:
//! every tool definition it returns must carry a non-empty JSON-object `input_schema`.
//!
//! WHY THE SCHEMA IS THE ORACLE: `ToolDef`'s serde default substitutes `{}` for a missing schema,
//! and a schema-less definition reaches `compile_authority_overlay` as a tool with no authority
//! argument, so nothing is pinned. A lost schema is therefore a lost argument pin with no refusal
//! anywhere — the exact silent authority loss this probe exists to prevent.
//!
//! Lives here rather than in `hylla-runtime` because `CARGO_BIN_EXE_hylla` is defined only for
//! `hylla-cli`'s own test targets. Spawn shape follows `lagom_compat.rs`; the handshake itself is
//! the production probe's, not a second copy of it.

use std::time::Duration;

use hylla_runtime::upstream::{UpstreamCommand, probe_upstream_tools};

/// The probe drives a full spawn plus handshake, so the ceiling must cover a cold process start
/// on a loaded machine. It bounds a HANG; it is not a latency budget.
const CEILING: Duration = Duration::from_secs(60);

/// Declares the real binary as an upstream over a throwaway in-memory corpus, probes it, and
/// asserts the schema property over EVERY definition returned.
///
/// The assertion deliberately RANGES over whatever the server advertises: no name list, no count.
/// The registry moves, and pinning today's inventory would lock this to the inventory instead of
/// to the property. Non-emptiness is asserted separately so a zero-length result cannot satisfy
/// the range vacuously.
#[test]
fn upstream_tools_probe_returns_every_input_schema_intact() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    // Root the trust store `serve` wires under a tmp `data_dir` so this never contends on the
    // shared platform settings.db with a sibling serve test; the corpus stays in-memory.
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // Serve RESOLVES the embedding declaration and refuses to start without one; only an
            // ingest would dial the route, and this run never ingests.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");

    let upstream = UpstreamCommand {
        command: env!("CARGO_BIN_EXE_hylla").to_owned(),
        args: vec![
            "--config".to_owned(),
            config_path.to_str().expect("utf8 config path").to_owned(),
            "serve".to_owned(),
        ],
        env: Vec::new(),
    };

    let tools = probe_upstream_tools(&upstream, config_dir.path(), CEILING)
        .expect("the real binary answers the probe");

    assert!(
        !tools.is_empty(),
        "the probe returned no tool definitions at all, so the schema range is vacuous"
    );

    for tool in &tools {
        let schema = tool.input_schema.as_object().unwrap_or_else(|| {
            panic!(
                "{}: input_schema is not a JSON object: {}",
                tool.name, tool.input_schema
            )
        });
        assert!(
            !schema.is_empty(),
            "{}: input_schema is the empty object — the schema was dropped in transit and the \
             serde default filled it in, which downstream pins nothing",
            tool.name
        );
    }
}
