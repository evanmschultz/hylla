//! Every kind ingest can mint and then SUMMARIZE resolves to a prompt body
//! through the SAME path a run takes: a real `settings.db` seeded by the
//! production pass, a declared profile, and the node's own raw kind.
//!
//! WHY NOT THE ASSET. `hylla-ingest`'s taxonomy suite grades a kind against the
//! shipped JSON. That proves the asset carries the key; it does not prove a
//! seeded install can hand an agent the body, which is the thing an editor
//! edits. Here the registry is the DATABASE, reached through
//! [`resolve_node_body`] — the function the enrichment tool calls.
//!
//! The population is the DECLARATION, not a hand-list: the per-language unit
//! rules ingest classifies against, plus every exact taxonomy entry, so a kind
//! added to either is graded where it is written.

use hylla_config::cascade::Cascade;
use hylla_config::layers::Layer;
use hylla_config::prompts::{PROMPT_TAXONOMY_DEFAULTS_TOML, resolve_declared_node_types};
use hylla_mcp::prompt_profile::{
    ProfileResolveError, Taxonomy, resolve_declared_profile, resolve_ingest_profile,
    resolve_node_body,
};
use hylla_model::UnitClass;
use hylla_settings::{DEFAULT_PROFILE, SettingsDb};

const SUMMARIZE: &str = "summarize";

/// The body a node of RAW kind `raw` is served, through the production per-node
/// call.
async fn body_for(
    db: &SettingsDb,
    taxonomy: &Taxonomy,
    raw: &str,
) -> Result<Option<String>, ProfileResolveError> {
    Ok(
        resolve_node_body(taxonomy, db, &DEFAULT_PROFILE, raw, SUMMARIZE)
            .await?
            .map(|(_, body)| body),
    )
}

/// The shipped declaration alone: this suite grades what a FRESH INSTALL holds,
/// so an operator layer would change the very population it asserts over.
fn shipped_taxonomy() -> Taxonomy {
    Taxonomy::shipped().expect("the shipped taxonomy reads")
}

/// A `settings.db` holding exactly what a fresh install holds: the shipped
/// definitions and prompt rows, written by the production seeding pass.
async fn seeded_settings() -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("settings.db");
    hylla_workflow::seed_shipped_defaults(&db)
        .await
        .expect("the shipped defaults seed");
    db
}

/// A fresh install's own default profile is registered, so the per-kind reads
/// below start from a profile an ingest can name.
async fn the_whole_profile_serves(db: &SettingsDb) {
    resolve_declared_profile(db, DEFAULT_PROFILE.as_str())
        .await
        .expect("a fresh install's own default profile resolves");
}

/// The ingest gate a rust walk runs under the default profile.
async fn rust_walk_gate(db: &SettingsDb) -> Result<(), ProfileResolveError> {
    db.seed_default_ingest_declarations()
        .await
        .expect("seed the shipped unit declarations");
    let units = hylla_ingest::EmbeddingUnits::new(db.unit_rules_all().await.expect("rules"))
        .expect("one declaration per language");
    let containers = db
        .unit_language_containers()
        .await
        .expect("read the declared containers");
    let path = camino::Utf8PathBuf::from("src/lib.rs");
    let walked = [hylla_ingest::WalkedFile {
        route: hylla_ingest::router::route(&path),
        path,
    }];
    let plan = hylla_ingest::plan_kinds(
        &hylla_ingest::FileParser::new(),
        &walked,
        &|_| Ok(b"pub fn f() -> u32 {\n    1\n}\n".to_vec()),
        &units,
        &containers,
    )
    .expect("the walk parses");
    let artifact = hylla_model::ArtifactRef::new("github.com/hylla-io/rust-walk", "main")
        .expect("artifact ref");
    resolve_ingest_profile(
        &shipped_taxonomy(),
        db,
        &artifact,
        Some(DEFAULT_PROFILE.as_str()),
        SUMMARIZE,
    )
    .await?
    .expect("a declared profile yields a gate")
    .check_plan(&plan)
}

/// Every raw kind the shipped declaration says ingest summarizes.
///
/// Two sources, because they cover different halves: the per-language unit
/// rules mint the `code.*` grammar kinds, and the taxonomy's exact entries
/// carry the file holder, the markdown spine and the paged document spine that
/// no grammar spells.
fn summarized_raw_kinds() -> Vec<String> {
    let mut kinds = Vec::new();

    let rules = hylla_settings::shipped_unit_rules().expect("shipped unit rules parse");
    assert!(!rules.is_empty(), "nothing was enumerated");
    for language in &rules {
        for (kind, class) in language.iter() {
            if class == UnitClass::GraphOnly {
                continue;
            }
            kinds.push(if kind == hylla_model::node::SOURCE_FILE_KIND {
                kind.to_string()
            } else {
                format!("code.{kind}")
            });
        }
    }

    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML).expect("shipped taxonomy parses"));
    let declared = resolve_declared_node_types(&cascade).expect("shipped taxonomy resolves");
    for raw in declared.value.keys() {
        // A namespace fallback absorbs the graph-only kinds, which are never
        // summarized and so owe no body.
        if raw.ends_with(".*") {
            continue;
        }
        kinds.push(raw.clone());
    }

    kinds.sort();
    kinds.dedup();
    kinds
}

/// TOTALITY: a new kind cannot ship unprompted.
#[tokio::test]
async fn every_summarized_kind_resolves_a_body_from_a_seeded_install() {
    let db = seeded_settings().await;
    the_whole_profile_serves(&db).await;
    let taxonomy = shipped_taxonomy();
    let kinds = summarized_raw_kinds();
    assert!(kinds.len() > 20, "only {} kinds enumerated", kinds.len());

    let mut gaps: Vec<String> = Vec::new();
    for raw in &kinds {
        match body_for(&db, &taxonomy, raw).await {
            Ok(Some(body)) => assert!(!body.is_empty(), "{raw} resolved an empty body"),
            Ok(None) => gaps.push(format!("{raw}: the taxonomy asks nothing of it")),
            Err(why) => gaps.push(format!("{raw}: {why}")),
        }
    }

    assert!(
        gaps.is_empty(),
        "{n} of {total} summarized kinds reach no prompt body:\n  {joined}",
        n = gaps.len(),
        total = kinds.len(),
        joined = gaps.join("\n  ")
    );
}

/// DIFFERENT KINDS GET DIFFERENT BODIES. Totality alone passes for a resolver
/// that returned one body for everything, which is the defect this exists to
/// catch.
#[tokio::test]
async fn two_kinds_of_one_run_resolve_the_bodies_written_for_them() {
    let db = seeded_settings().await;
    let taxonomy = shipped_taxonomy();
    let function = body_for(&db, &taxonomy, "code.function_item")
        .await
        .expect("a declared kind resolves")
        .expect("a summarized kind owes a body");
    let module = body_for(&db, &taxonomy, "code.mod_item")
        .await
        .expect("a declared kind resolves")
        .expect("a summarized kind owes a body");

    assert_ne!(
        function, module,
        "one body served both kinds — resolution is not per kind"
    );
    assert_eq!(
        function,
        db.prompt_get(&DEFAULT_PROFILE, "code.function", SUMMARIZE)
            .await
            .expect("the registry row")
            .template,
        "the function node did not get the row someone edits for functions"
    );

    // MANY-TO-ONE is deliberate: three grammars spell one job, and all three
    // must land on the one body, not on three.
    for alias in ["code.function_declaration", "code.arrow_function"] {
        assert_eq!(
            body_for(&db, &taxonomy, alias)
                .await
                .expect("declared")
                .expect("owes a body"),
            function,
            "{alias} is the same job as code.function_item and must share its body"
        );
    }
}

/// A MISSING coordinate REFUSES, naming the profile and the coordinate —
/// never another kind's body and never a generic one.
#[tokio::test]
async fn a_missing_body_refuses_naming_the_profile_and_the_coordinate() {
    let db = seeded_settings().await;
    db.prompt_delete(&DEFAULT_PROFILE, "code.function", SUMMARIZE)
        .await
        .expect("delete one body");

    // BOTH paths, because they refuse at different moments: the gate before an
    // ingest publishes, and the per-node read when that node is asked for.
    let gate = rust_walk_gate(&db)
        .await
        .expect_err("a profile missing a body a rust walk needs cannot serve it");
    let node = body_for(&db, &shipped_taxonomy(), "code.function_item")
        .await
        .expect_err("a node whose own body is gone cannot be served");
    for err in [gate, node] {
        let rendered = err.to_string();
        for half in ["default", "code.function", SUMMARIZE] {
            assert!(rendered.contains(half), "{half:?} unnamed in {rendered}");
        }
    }
}

/// The control on the grader: a kind no layer declares is REFUSED by the same
/// function that accepts the declared ones, or every assertion above holds for
/// any input.
#[tokio::test]
async fn an_undeclared_kind_is_refused_by_the_same_function() {
    let db = seeded_settings().await;
    let taxonomy = shipped_taxonomy();
    // `sql.` is not a declared namespace, so no fallback absorbs it either.
    let err = body_for(&db, &taxonomy, "sql.deliberately_undeclared_kind")
        .await
        .expect_err("an undeclared kind must not resolve a body");
    assert!(
        matches!(&err, ProfileResolveError::UndeclaredKind { raw_kind, .. }
            if raw_kind == "sql.deliberately_undeclared_kind"),
        "got {err:?}"
    );

    assert!(
        body_for(&db, &taxonomy, "code.function_item").await.is_ok(),
        "the accept half must pass, or the refusal above proves nothing"
    );
}
