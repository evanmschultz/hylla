//! A code language whose server is absent is NOT ingested; the error goes all
//! the way up naming the server and how to install it (DL-348 item 1).
//!
//! Contract later units must meet, because these tests read it:
//! - the refusal's error chain has one message naming the declared server
//!   command and containing the word `install` (any case);
//! - a declared server entry (`LspServer`, read via `lsp_list`) has a non-empty
//!   `command` and carries an install hint whose `Debug` rendering contains
//!   `install`, for each of `rust`, `python`, `typescript`, `javascript`, `go`;
//! - a server that never answers `initialize` is refused with an error naming
//!   its command.

mod support;

use clap::Parser;
use support::*;

/// A command no machine ships, so the declared server is certainly absent.
const ABSENT_SERVER: &str = "hylla-foundation-absent-language-server";

fn names_server_and_install(text: &str, server: &str) -> bool {
    text.contains(server) && text.to_ascii_lowercase().contains("install")
}

#[tokio::test(flavor = "multi_thread")]
async fn ingest_refuses_when_server_absent_names_server_and_install_hint() {
    let world = Foundation::new();
    world.declare_server("rust", ABSENT_SERVER, &[]).await;
    let result = world.ingest().await;
    let typed = result
        .as_ref()
        .err()
        .and_then(|e| {
            e.chain()
                .find(|c| names_server_and_install(&c.to_string(), ABSENT_SERVER))
        })
        .map(ToString::to_string);
    assert!(
        typed.is_some(),
        "ingest with rust's declared server `{ABSENT_SERVER}` absent did not refuse with an error \
         naming the server and an install hint; got {:?}",
        result
            .map(|r| r.ingest.nodes_written)
            .map_err(|e| format!("{e:#}"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_ingest_leaves_store_untouched() {
    let world = Foundation::new();
    world.declare_server("rust", ABSENT_SERVER, &[]).await;
    let refused = world.ingest().await.is_err();
    let written = world.nodes().await.len();
    assert!(
        refused && written == 0,
        "ingest with rust's server absent must refuse before any write; refused={refused}, \
         nodes written={written}"
    );
}

/// A server that starts but never answers `initialize` is a loud refusal,
/// never a hang and never an ingest without its edges.
#[tokio::test(flavor = "multi_thread")]
async fn ingest_refuses_when_server_never_ready() {
    let world = Foundation::new();
    world.declare_server("rust", "sleep", &["3600"]).await;
    let result = world.ingest().await;
    let named = result
        .as_ref()
        .err()
        .is_some_and(|e| format!("{e:#}").contains("sleep"));
    assert!(
        named,
        "ingest with rust's declared server `sleep 3600` (never ready) did not refuse naming it; \
         got {:?}",
        result
            .map(|r| r.ingest.nodes_written)
            .map_err(|e| format!("{e:#}"))
    );
}

/// The user sees the refusal exactly as the `hylla` binary renders it.
#[tokio::test(flavor = "multi_thread")]
async fn cli_ingest_missing_server_error_reaches_user_with_install_hint() {
    let world = Foundation::new();
    world.declare_server("rust", ABSENT_SERVER, &[]).await;
    let mut argv = vec![
        "hylla",
        "--config",
        world.config.as_str(),
        "ingest",
        "repo",
        world.repo_root().as_str(),
        "--mode",
        "embeddings",
        "--artifact-id",
        ARTIFACT_ID,
        "--branch",
        BRANCH,
        "--type",
        ARTIFACT_TYPE,
        "--prompt-profile",
        PROMPT_SET,
    ];
    for pattern in FIXTURE_IGNORE {
        argv.extend(["--ignore", pattern]);
    }
    let cli = hylla_cli::cmd::Cli::try_parse_from(argv).expect("setup: parse hylla ingest argv");
    let rendered = match hylla_cli::cmd::run(cli).await {
        Ok(_) => "hylla ingest exited successfully".to_owned(),
        Err(e) => format!("{e:#}"),
    };
    assert!(
        names_server_and_install(&rendered, ABSENT_SERVER),
        "`hylla ingest` with rust's server absent must print the server and an install hint; \
         printed: {rendered}"
    );
}

/// Rust, Python, TypeScript, JavaScript and Go each ship a declared server
/// command and install hint as a seeded, user-editable definition.
#[tokio::test(flavor = "multi_thread")]
async fn each_code_language_declares_command_and_install_hint() {
    let world = Foundation::new();
    let declared = world.declared_servers().await;
    let missing: Vec<&str> = ["rust", "python", "typescript", "javascript", "go"]
        .into_iter()
        .filter(|lang| {
            !declared.iter().any(|s| {
                s.language == *lang
                    && !s.command.is_empty()
                    && format!("{s:?}").to_ascii_lowercase().contains("install")
            })
        })
        .collect();
    assert!(
        missing.is_empty(),
        "a fresh data dir declares no server + install hint for {missing:?}; declared: {declared:?}"
    );
}
