//! `--seed-concepts <path>`: writes the concept groups a DECLARED file names
//! into the corpus through `hylla_concept::handlers::submit_concepts` — the
//! same handler `hylla_submit_concepts` calls.
//!
//! WHY A DECLARATION RATHER THAN AN EXTRACTION RUN: a real concept group is an
//! embeddings PREFILTER plus an LLM pairwise VERDICT, so minting one needs a
//! configured model. A browser tier that dialled a model would gate on the
//! model's mood. This path therefore takes the VERDICTS as input and performs
//! only the write, which is why the file's own `honesty` field states what the
//! seeded groups do and do not represent — see `fixtures/e2e-seed-concepts.json`.
//!
//! WHY THE PRODUCTION HANDLER: writing `concept.Concept` rows and `expresses`
//! edges here would mint a shape nothing in the product produces, and a test
//! resting on it would pass over a corpus the product cannot build.
//!
//! Members are declared by file and name, never by node id: ids are derived
//! from paths the ingest model may re-shape, and a stale id resolves to nothing
//! while reading like a corpus with no such member. A declaration matching
//! anything but exactly one live node FAILS LOUD naming what it matched.

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_concept::handlers::{SubmitConceptRequest, submit_concepts};
use hylla_model::{ArtifactRef, NodeId, NodeQuery, Scope, Snapshot};
use hylla_storage::Storage;
use serde::Deserialize;

use crate::BoxError;

/// One declared member: the file it lives in, its display name, and optionally
/// its structural kind when the name alone is ambiguous.
#[derive(Debug, Deserialize)]
pub(crate) struct MemberDecl {
    file_path: Utf8PathBuf,
    name: String,
    #[serde(default)]
    kind: Option<String>,
}

/// One declared concept plus the nodes a verdict placed in its group.
#[derive(Debug, Deserialize)]
pub(crate) struct ConceptDecl {
    name: String,
    summary: String,
    domain: String,
    members: Vec<MemberDecl>,
}

/// The whole declaration file.
#[derive(Debug, Deserialize)]
pub(crate) struct ConceptSeedDecl {
    artifact_id: String,
    branch: String,
    /// Declared shared-corpus mint position, independent of artifact membership.
    corpus_position: hylla_model::IngestPosition,
    /// What the seeded groups do and do not represent. Read back into the log
    /// so the caveat reaches whoever reads a run, not only whoever opens the
    /// file.
    honesty: String,
    concepts: Vec<ConceptDecl>,
}

/// Reads `--seed-concepts <path>` from the raw arg list, mirroring the flag
/// scan the rest of this bin uses. Absent = no concept seeding; present with no
/// value is a loud usage error.
pub(crate) fn seed_concepts_arg() -> Result<Option<Utf8PathBuf>, BoxError> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--seed-concepts" {
            let value = args.next().ok_or(
                "--seed-concepts requires a path argument, e.g. --seed-concepts \
                 fixtures/e2e-seed-concepts.json",
            )?;
            return Ok(Some(Utf8PathBuf::from(value)));
        }
    }
    Ok(None)
}

/// Resolves the one live node in `artifact` that `member` names.
///
/// Anything but exactly one match is an error: zero means the declaration has
/// drifted from the tree, and several mean the declaration cannot say which
/// node a verdict was about.
async fn resolve_member(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
    member: &MemberDecl,
) -> Result<NodeId, BoxError> {
    let mut nodes = storage.nodes(NodeQuery {
        scope: Some(Scope::Artifact(artifact.clone())),
        kinds: member.kind.iter().map(|k| k.as_str().into()).collect(),
        file_path: Some(member.file_path.clone()),
        snapshot: None,
        axes: None,
    });
    let mut matched = Vec::new();
    let mut seen_in_file = 0usize;
    while let Some(node) = nodes.next().await {
        let node = node?;
        seen_in_file += 1;
        if node.core.name.as_str() == member.name {
            matched.push((node.core.id, node.core.kind));
        }
    }
    match matched.len() {
        1 => Ok(matched.remove(0).0),
        0 => Err(format!(
            "concept seed member {name:?} in {path} matched no live node ({seen_in_file} live \
             nodes in that file{kind}); the declaration has drifted from the ingested tree",
            name = member.name,
            path = member.file_path,
            kind = member
                .kind
                .as_ref()
                .map_or_else(String::new, |k| format!(" of kind {k:?}")),
        )
        .into()),
        _ => Err(format!(
            "concept seed member {name:?} in {path} matched {count} live nodes ({kinds}); declare \
             a `kind` so the membership names one node",
            name = member.name,
            path = member.file_path,
            count = matched.len(),
            kinds = matched
                .iter()
                .map(|(_, kind)| kind.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        )
        .into()),
    }
}

/// The committed snapshot the `expresses` edges open at: the artifact's own
/// HEAD, so an edge never opens at a band the corpus has not reached.
///
/// A WORKING head refuses. `expresses` edges minted onto a GDD overlay would
/// vanish with it, and a seed that reported success over vanishing rows is the
/// silent false-pass this refusal exists to prevent.
async fn edge_snapshot(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<Snapshot, BoxError> {
    let head = storage
        .graph_head(Some(Scope::Artifact(artifact.clone())))
        .await?;
    let snapshot = Snapshot(head.max_snapshot);
    if head.max_snapshot == 0 {
        return Err(format!(
            "artifact {artifact} holds no open nodes, so there is nothing for a concept to be \
             expressed by; ingest it before seeding concepts"
        )
        .into());
    }
    if snapshot.is_working() {
        return Err(format!(
            "artifact {artifact} HEAD is the working band ({raw}); seeding concepts onto a GDD \
             overlay would lose them when it is abandoned",
            raw = head.max_snapshot,
        )
        .into());
    }
    Ok(snapshot)
}

/// Writes every declared concept group in `path` through the production
/// submission handler.
pub(crate) async fn seed_concepts(
    storage: &dyn Storage,
    path: &Utf8PathBuf,
) -> Result<(), BoxError> {
    let bytes = std::fs::read(path.as_std_path())
        .map_err(|e| format!("--seed-concepts cannot read {path}: {e}"))?;
    let decl: ConceptSeedDecl = serde_json::from_slice(&bytes)
        .map_err(|e| format!("--seed-concepts cannot decode {path}: {e}"))?;
    let artifact = ArtifactRef::new(&decl.artifact_id, &decl.branch)?;
    let snapshot = edge_snapshot(storage, &artifact).await?;

    let mut requests = Vec::with_capacity(decl.concepts.len());
    for concept in &decl.concepts {
        let mut node_ids = Vec::with_capacity(concept.members.len());
        for member in &concept.members {
            node_ids.push(resolve_member(storage, &artifact, member).await?);
        }
        requests.push(SubmitConceptRequest {
            name: concept.name.as_str().into(),
            summary: concept.summary.as_str().into(),
            domain: concept.domain.as_str().into(),
            node_ids,
        });
    }

    let position = match storage.ingest_producer_state(&artifact).await? {
        hylla_storage::IngestProducerState::Published(provenance) => provenance.position,
        hylla_storage::IngestProducerState::FreshScope => {
            return Err(format!("artifact {artifact} has no published ingest position; ingest it before seeding concepts").into());
        }
    };
    let outcomes = submit_concepts(
        storage,
        &artifact,
        snapshot,
        position,
        decl.corpus_position,
        requests,
    )
    .await?;
    for outcome in &outcomes {
        tracing::info!(
            slug = %outcome.slug,
            sense_id = %outcome.sense_id,
            created = outcome.created,
            expresses_written = outcome.expresses_written,
            "seeded concept group"
        );
    }
    tracing::info!(
        concepts = outcomes.len(),
        %artifact,
        honesty = %decl.honesty,
        "concept seed landed"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use hylla_model::{ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, SnapshotWindow};
    use hylla_search::analytics::get_concept_group;
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;

    fn position() -> hylla_model::IngestPosition {
        hylla_model::IngestPosition {
            release: hylla_model::ReleasePosition {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                value: 1 << 42,
                draft: false,
            },
            git: Some(37),
            snapshot: hylla_model::IngestCount::try_from(1).unwrap(),
        }
    }

    #[test]
    fn shipped_declaration_has_an_independent_valid_corpus_position() {
        let decl: ConceptSeedDecl = serde_json::from_str(include_str!(
            "../../../../../fixtures/e2e-seed-concepts.json"
        ))
        .expect("shipped declaration decodes");
        decl.corpus_position
            .validate()
            .expect("valid corpus position");
        assert_eq!(
            decl.corpus_position.release.scheme,
            hylla_model::ReleaseAxisScheme::ReleaseDraft
        );
        assert_eq!(decl.corpus_position.git, None);
        assert_ne!(decl.corpus_position, position());
        assert_eq!(decl.concepts.len(), 3);
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("hylla-fixture/e2e-seed", "main").expect("literal artifact")
    }

    /// A located, content-bearing declaration node in `file`, the shape
    /// `resolve_member` reads — the locator is what puts it in the indexed
    /// `file_path` column the resolution query filters on.
    ///
    /// `kind` is an id segment so one file can hold two nodes of one name, which
    /// is the ambiguity the resolution refuses.
    fn decl_node(file: &str, name: &str, kind: &str) -> Node {
        let artifact = artifact();
        let hash = HashHex::parse("0123456789abcdef").expect("literal digest");
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment(file)
                    .segment(name)
                    .segment(kind)
                    .build(),
                scope: Scope::Artifact(artifact),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: Utf8PathBuf::from(file),
                    start_byte: 0,
                    end_byte: 1,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 1,
                    region_hash: hash.clone(),
                    file_raw_hash: hash.clone(),
                    file_norm_hash: hash,
                }),
                content: Some(format!("fn {name}() {{}}")),
                ..Default::default()
            },
            axes: hylla_model::AxisWindows::open(position()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
            enrichment: None,
        }
    }

    async fn store_with(nodes: Vec<Node>) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("store");
        storage
            .configure_embedding_dim(8.try_into().expect("dim"))
            .expect("dim");
        Storage::ensure_schema(&storage).await.expect("schema");
        if nodes.is_empty() {
            return storage;
        }
        let candidate = Snapshot::committed(1).expect("first publication");
        let request_digest = hylla_storage::IngestDigest::new("a".repeat(64)).unwrap();
        storage
            .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
                position_request: hylla_storage::IngestPositionRequest {
                    scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                    release: Some(position().release.value),
                    git: hylla_storage::IngestGit::Tip {
                        hash: "c".repeat(40),
                        ordinal: 37,
                    },
                },
                artifact: artifact(),
                expected_base: None,
                expected_mutation_epoch: storage
                    .artifact_mutation_epoch(&artifact())
                    .await
                    .unwrap(),
                candidate,
                publication_mapping: None,
                request_digest: request_digest.clone(),
                write_digest: hylla_storage::IngestDigest::new("b".repeat(64)).unwrap(),
                changes: ChangeSet {
                    position: position(),
                    scope: Scope::Artifact(artifact()),
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges: Vec::new(),
                },
                retained_summary_invalidations: Vec::new(),
                embeddings: Vec::new(),
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .expect("apply");
        storage
            .finalize_ingest_candidate(hylla_storage::IngestFinalize {
                artifact: artifact(),
                candidate,
                publication_mapping: None,
                request_digest,
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![1],
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("publish");
        storage
    }

    /// A declaration written for one test is gone once that test's process
    /// has ended.
    #[test]
    fn a_written_declaration_leaves_nothing_behind() {
        for test in [
            "a_declared_group_is_readable_back_as_a_concept_group",
            "a_member_matching_two_live_nodes_refuses_and_writes_nothing",
            "seeding_an_artifact_with_no_open_nodes_refuses",
            "a_member_naming_no_live_node_refuses_and_writes_nothing",
        ] {
            let left = hylla_test_support::tmp_leak::left_in_tmp(
                &format!("concept_seed::tests::{test}"),
                false,
            );
            assert_eq!(
                left,
                Vec::<String>::new(),
                "{test}: a declaration outlived it"
            );
        }
    }

    fn write_decl(dir: &Utf8PathBuf, body: &str) -> Utf8PathBuf {
        let path = dir.join("concepts.json");
        std::fs::write(path.as_std_path(), body).expect("write decl");
        path
    }

    #[tokio::test]
    async fn a_declared_group_is_readable_back_as_a_concept_group() {
        let storage = store_with(vec![
            decl_node("src/pricing.rs", "apply", "code.function_item"),
            decl_node("src/inventory.rs", "total_cents", "code.function_item"),
        ])
        .await;
        let held = tempfile::tempdir().expect("tempdir");
        let dir = Utf8PathBuf::from_path_buf(held.path().to_path_buf()).expect("utf8 tempdir");
        let path = write_decl(
            &dir,
            r#"{
              "artifact_id": "hylla-fixture/e2e-seed",
              "branch": "main",
              "corpus_position": {
                "release": { "scheme": "release_draft", "value": 1, "draft": true },
                "git": null,
                "snapshot": 1
              },
              "honesty": "declared verdicts, not model-derived",
              "concepts": [{
                "name": "Monetary amount",
                "summary": "money handled as whole minor units",
                "domain": "commerce",
                "members": [
                  {"file_path": "src/pricing.rs", "name": "apply"},
                  {"file_path": "src/inventory.rs", "name": "total_cents"}
                ]
              }]
            }"#,
        );

        seed_concepts(&storage, &path).await.expect("seed");

        let groups = get_concept_group(&storage).await.expect("groups");
        assert_eq!(groups.len(), 1, "one declared concept = one group");
        assert_eq!(groups[0].slug, "monetary-amount");
        assert_eq!(
            groups[0].members.len(),
            2,
            "both declared members express the concept: {:?}",
            groups[0].members
        );
    }

    /// The shipped fixture declares `apply` in `src/pricing.rs` and leans on
    /// `kind` to say which node it means. Drop the `kind` and the name matches
    /// two live nodes — the seed must say so rather than pick one, because a
    /// silently chosen member puts a verdict on a node no verdict was about.
    #[tokio::test]
    async fn a_member_matching_two_live_nodes_refuses_and_writes_nothing() {
        let storage = store_with(vec![
            decl_node("src/pricing.rs", "apply", "code.function_item"),
            decl_node("src/pricing.rs", "apply", "code.impl_item"),
        ])
        .await;
        let held = tempfile::tempdir().expect("tempdir");
        let dir = Utf8PathBuf::from_path_buf(held.path().to_path_buf()).expect("utf8 tempdir");
        let path = write_decl(
            &dir,
            r#"{
              "artifact_id": "hylla-fixture/e2e-seed",
              "branch": "main",
              "corpus_position": {
                "release": { "scheme": "release_draft", "value": 1, "draft": true },
                "git": null,
                "snapshot": 1
              },
              "honesty": "declared verdicts, not model-derived",
              "concepts": [{
                "name": "Proportional reduction",
                "summary": "a reduction applied to an amount",
                "domain": "commerce",
                "members": [{"file_path": "src/pricing.rs", "name": "apply"}]
              }]
            }"#,
        );

        let err = seed_concepts(&storage, &path)
            .await
            .expect_err("an ambiguous member must refuse");
        let message = err.to_string();
        assert!(
            message.contains("matched 2 live nodes"),
            "refusal must count the matches: {message}"
        );
        assert!(
            message.contains("code.function_item") && message.contains("code.impl_item"),
            "refusal must name the kinds that would disambiguate: {message}"
        );
        assert!(
            get_concept_group(&storage)
                .await
                .expect("groups")
                .is_empty(),
            "a refused seed writes no concept"
        );
    }

    /// A concept is expressed BY nodes, so seeding before the ingest has nothing
    /// to attach to, and the refusal says the operator skipped the ingest.
    ///
    /// The member resolution would also refuse — every declared member is
    /// missing from an empty artifact — but it names the wrong cause, sending a
    /// reader to edit a declaration that is correct. This locks the DIAGNOSIS,
    /// which is the only thing the earlier refusal buys.
    #[tokio::test]
    async fn seeding_an_artifact_with_no_open_nodes_refuses() {
        let storage = store_with(Vec::new()).await;
        let held = tempfile::tempdir().expect("tempdir");
        let dir = Utf8PathBuf::from_path_buf(held.path().to_path_buf()).expect("utf8 tempdir");
        let path = write_decl(
            &dir,
            r#"{
              "artifact_id": "hylla-fixture/e2e-seed",
              "branch": "main",
              "corpus_position": {
                "release": { "scheme": "release_draft", "value": 1, "draft": true },
                "git": null,
                "snapshot": 1
              },
              "honesty": "declared verdicts, not model-derived",
              "concepts": [{
                "name": "Monetary amount",
                "summary": "money handled as whole minor units",
                "domain": "commerce",
                "members": [{"file_path": "src/pricing.rs", "name": "apply"}]
              }]
            }"#,
        );

        let err = seed_concepts(&storage, &path)
            .await
            .expect_err("an un-ingested artifact must refuse");
        let message = err.to_string();
        assert!(
            message.contains("holds no open nodes") && message.contains("ingest it before"),
            "refusal must name the missing ingest: {message}"
        );
        assert!(
            get_concept_group(&storage)
                .await
                .expect("groups")
                .is_empty(),
            "a refused seed writes no concept"
        );
    }

    #[tokio::test]
    async fn a_member_naming_no_live_node_refuses_and_writes_nothing() {
        let storage = store_with(vec![decl_node(
            "src/pricing.rs",
            "apply",
            "code.function_item",
        )])
        .await;
        let held = tempfile::tempdir().expect("tempdir");
        let dir = Utf8PathBuf::from_path_buf(held.path().to_path_buf()).expect("utf8 tempdir");
        let path = write_decl(
            &dir,
            r#"{
              "artifact_id": "hylla-fixture/e2e-seed",
              "branch": "main",
              "corpus_position": {
                "release": { "scheme": "release_draft", "value": 1, "draft": true },
                "git": null,
                "snapshot": 1
              },
              "honesty": "declared verdicts, not model-derived",
              "concepts": [{
                "name": "Monetary amount",
                "summary": "money handled as whole minor units",
                "domain": "commerce",
                "members": [{"file_path": "src/pricing.rs", "name": "gone"}]
              }]
            }"#,
        );

        let err = seed_concepts(&storage, &path)
            .await
            .expect_err("a drifted member must refuse");
        let message = err.to_string();
        assert!(
            message.contains("gone") && message.contains("matched no live node"),
            "refusal must name the member: {message}"
        );
        assert!(
            get_concept_group(&storage)
                .await
                .expect("groups")
                .is_empty(),
            "a refused seed writes no concept"
        );
    }
}
