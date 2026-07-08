//! The DGraph predicate schema this adapter's write side (`apply`, artifact
//! CRUD — see the module docs on those, once landed) reads and writes
//! against.
//!
//! DGraph has no composite primary key the way `hylla-storage-turso`'s SQL
//! schema does (`PRIMARY KEY (scope_kind, artifact_id, branch, node_id,
//! version_start)`, `schema.rs` in that crate) — every DGraph node is
//! identified by an opaque `uid`, and identity-triple lookups must go
//! through an indexed predicate instead. This schema mirrors the turso
//! adapter's three logical tables (`artifacts`, `nodes`, `edges`) as three
//! DGraph types, each carrying a single `hylla.identity` string predicate
//! (`@index(exact)`, `@upsert`) that encodes the same composite key turso
//! uses as its `PRIMARY KEY`:
//!
//! - artifact identity: `"<artifact_id>|<branch>"`
//! - node identity (one row per version window): `"<scope_kind>|<artifact_id>|<branch>|<node_id>|<version_start>"`
//! - edge identity (one row per version window): `"<scope_kind>|<artifact_id>|<branch>|<from_id>|<to_id>|<kind>|<version_start>"`
//!
//! `@upsert` on `hylla.identity` is what makes DGraph check this predicate
//! for conflicting concurrent transactions touching the same identity string
//! — the mechanism `retry`'s aborted-txn retry loop (once landed) exists to
//! handle, since an `@upsert`-indexed predicate is exactly what can cause
//! DGraph to abort a transaction at commit time.
//!
//! # Window-closing via query `@filter`, never mutation `@if`
//!
//! The acceptance contract for this unit requires window-closing (finding
//! the currently-open row for an identity and closing it) to happen via a
//! DQL upsert block's QUERY `@filter` clause — e.g. `@filter(NOT
//! has(hylla.version_end))` inside the block's `func: eq(hylla.node_identity,
//! $id)` query — rather than a mutation's conditional `@if(...)` directive.
//! This is a deliberate loud-over-silent choice: an upsert block's `@if`
//! guards whether the MUTATION runs at all, and a `@if` that evaluates false
//! makes DGraph silently skip the mutation with a normal (non-error)
//! response — indistinguishable, from the caller's side, from "there was
//! nothing to do". Expressing the same guard in the query's `@filter`
//! instead means the query result itself (how many nodes matched) is what
//! the write path inspects: zero matches when a caller expected an existing
//! open window is a condition `apply`/artifact-CRUD (once landed) can detect
//! and turn into a loud typed error, instead of a mutation quietly no-op'ing.
//!
//! `hylla.version_start`/`hylla.version_end` both carry `@index(int)` so a
//! future `as_of_version` read (`U6.3`) can filter on them directly.

use crate::{DgraphClient, DgraphClientError};

/// The full DQL schema this adapter's write side depends on, applied via
/// [`ensure_schema`]'s `Alter` RPC.
///
/// Grouped by the three logical entities this adapter tracks — artifacts
/// (bookkeeping), nodes, and edges — mirroring `hylla-storage-turso::schema`'s
/// three tables one-for-one so the two adapters stay conceptually aligned
/// even though DGraph's uid/predicate model has no literal "table".
pub const SCHEMA_DQL: &str = r#"
hylla.identity: string @index(exact) @upsert .

hylla.artifact_id: string @index(exact) .
hylla.branch: string @index(exact) .
hylla.display_name: string .
hylla.latest_version: int .

hylla.scope_kind: string @index(exact) .
hylla.node_id: string @index(exact) .
hylla.kind: string @index(exact) .
hylla.name: string .
hylla.file_path: string @index(exact) .
hylla.locator_json: string .
hylla.version_start: int @index(int) .
hylla.version_end: int @index(int) .
hylla.enrichment_json: string .
hylla.content: string .

hylla.from_id: string @index(exact) .
hylla.to_id: string @index(exact) .
hylla.edge_kind: string @index(exact) .
hylla.algo_provenance: string .
hylla.confidence: float .
hylla.confidence_tier: string @index(exact) .

type HyllaArtifact {
    hylla.identity
    hylla.artifact_id
    hylla.branch
    hylla.display_name
    hylla.latest_version
}

type HyllaNode {
    hylla.identity
    hylla.scope_kind
    hylla.artifact_id
    hylla.branch
    hylla.node_id
    hylla.kind
    hylla.name
    hylla.file_path
    hylla.locator_json
    hylla.version_start
    hylla.version_end
    hylla.enrichment_json
    hylla.content
}

type HyllaEdge {
    hylla.identity
    hylla.scope_kind
    hylla.artifact_id
    hylla.branch
    hylla.from_id
    hylla.to_id
    hylla.edge_kind
    hylla.algo_provenance
    hylla.confidence
    hylla.confidence_tier
    hylla.version_start
    hylla.version_end
}
"#;

/// Idempotently applies [`SCHEMA_DQL`] via `client`'s `Alter` RPC.
///
/// Safe to call on an already-initialized DGraph instance — DGraph's `Alter`
/// RPC is itself idempotent for an unchanged schema (see
/// [`DgraphClient::ensure_schema`]'s own doc comment), so this may be called
/// on every adapter startup the same way `hylla-storage-turso`'s
/// `ensure_schema` is.
///
/// # Errors
/// Propagates [`DgraphClientError`] from the underlying `Alter` RPC (a
/// transport failure, or a malformed schema the server rejects).
pub async fn ensure_schema(client: &mut DgraphClient) -> Result<(), DgraphClientError> {
    client.ensure_schema(SCHEMA_DQL).await
}

/// Renders an artifact's identity string: `"<artifact_id>|<branch>"`.
///
/// `|` is safe as a separator because [`hylla_model::ArtifactRef::new`]
/// rejects empty `artifact_id`/`branch` at construction (never ambiguous
/// with an empty segment), and neither field is user-controlled to contain
/// this exact adapter-internal delimiter in a way that could collide two
/// distinct refs (an artifact id containing a literal `|` would need to
/// collide on both sides of the split to produce the same identity string,
/// which `ArtifactRef` equality already treats as the same ref).
pub fn artifact_identity(r: &hylla_model::ArtifactRef) -> String {
    format!("{}|{}", r.artifact_id, r.branch)
}

/// Renders `scope`'s `(scope_kind, artifact_id, branch)` columns the same
/// way `hylla-storage-turso`'s `scope_columns` does for SQL, so node/edge
/// identity strings built from this stay aligned with `artifact_identity`'s
/// separator convention. Corpus scope has no artifact identity, so its
/// `artifact_id`/`branch` segments are empty strings rather than omitted —
/// keeping the identity string's field count constant regardless of scope
/// kind, matching the turso adapter's non-nullable-columns rationale.
pub fn scope_identity_segments(scope: &hylla_model::Scope) -> (&'static str, &str, &str) {
    match scope {
        hylla_model::Scope::Artifact(r) => ("artifact", r.artifact_id.as_str(), r.branch.as_str()),
        hylla_model::Scope::Corpus => ("corpus", "", ""),
    }
}

/// Renders a node's identity string: one row per version window, per this
/// module's doc comment —
/// `"<scope_kind>|<artifact_id>|<branch>|<node_id>|<version_start>"`.
pub fn node_identity(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &str,
    version_start: i64,
) -> String {
    format!("{scope_kind}|{artifact_id}|{branch}|{node_id}|{version_start}")
}

/// Renders an edge's identity string: one row per version window —
/// `"<scope_kind>|<artifact_id>|<branch>|<from_id>|<to_id>|<kind>|<version_start>"`.
#[allow(clippy::too_many_arguments)]
pub fn edge_identity(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    from_id: &str,
    to_id: &str,
    kind: &str,
    version_start: i64,
) -> String {
    format!("{scope_kind}|{artifact_id}|{branch}|{from_id}|{to_id}|{kind}|{version_start}")
}

/// Escapes `s` as a DQL/RDF double-quoted string literal (used both inside a
/// DQL query's `eq(predicate, "...")` function arguments and inside an
/// N-Quads mutation's object literal) — escapes the two characters that
/// would otherwise terminate or corrupt the literal (`"` and `\`) plus a
/// literal newline, then wraps the result in quotes.
pub fn dql_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn artifact_identity_joins_id_and_branch() {
        let r = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        assert_eq!(artifact_identity(&r), "github.com/me/foo|main");
    }

    #[test]
    fn distinct_artifacts_produce_distinct_identities() {
        let a = ArtifactRef::new("github.com/me/a", "main").unwrap();
        let b = ArtifactRef::new("github.com/me/b", "main").unwrap();
        assert_ne!(artifact_identity(&a), artifact_identity(&b));
    }

    #[test]
    fn scope_identity_segments_artifact_scope() {
        let r = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let scope = Scope::Artifact(r);
        let (kind, id, branch) = scope_identity_segments(&scope);
        assert_eq!(kind, "artifact");
        assert_eq!(id, "github.com/me/foo");
        assert_eq!(branch, "main");
    }

    #[test]
    fn scope_identity_segments_corpus_scope_is_empty_strings() {
        let (kind, id, branch) = scope_identity_segments(&Scope::Corpus);
        assert_eq!(kind, "corpus");
        assert_eq!(id, "");
        assert_eq!(branch, "");
    }

    #[test]
    fn node_identity_joins_every_segment_including_version_start() {
        assert_eq!(
            node_identity("artifact", "github.com/me/foo", "main", "thing", 1),
            "artifact|github.com/me/foo|main|thing|1"
        );
    }

    #[test]
    fn edge_identity_joins_every_segment_including_version_start() {
        assert_eq!(
            edge_identity(
                "artifact",
                "github.com/me/foo",
                "main",
                "a",
                "b",
                "imports",
                1
            ),
            "artifact|github.com/me/foo|main|a|b|imports|1"
        );
    }

    #[test]
    fn dql_string_literal_wraps_a_plain_string_in_quotes() {
        assert_eq!(dql_string_literal("thing"), "\"thing\"");
    }

    #[test]
    fn dql_string_literal_escapes_quotes_and_backslashes() {
        assert_eq!(
            dql_string_literal(r#"say "hi" \ bye"#),
            r#""say \"hi\" \\ bye""#
        );
    }

    #[test]
    fn schema_dql_declares_every_upsert_identity_predicate() {
        // The load-bearing predicate `retry`/`apply` (once landed) will
        // condition every upsert on — proven present with the exact
        // `@upsert` index this unit's window-closing design depends on.
        assert!(SCHEMA_DQL.contains("hylla.identity: string @index(exact) @upsert ."));
    }

    /// dgraph tier: proves the schema this module documents actually
    /// `Alter`s cleanly against a real `dgraph/standalone:v25.3.5` — not
    /// exercised on the fast unit tier (`#[ignore]`), so a skipped run
    /// reports SKIP rather than a false PASS. Run with:
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn ensure_schema_applies_cleanly_against_real_dgraph() {
        let container = hylla_test_support::containers::start_dgraph()
            .await
            .expect("start dgraph/standalone container");
        let port = container
            .get_host_port_ipv4(hylla_test_support::containers::DGRAPH_GRPC_PORT)
            .await
            .expect("mapped grpc port");

        let mut client = DgraphClient::connect(format!("http://127.0.0.1:{port}"))
            .await
            .expect("connect to dgraph");

        ensure_schema(&mut client)
            .await
            .expect("ensure_schema should apply cleanly");
        // Idempotent: applying again must not error.
        ensure_schema(&mut client)
            .await
            .expect("second ensure_schema should also apply cleanly");
    }
}
