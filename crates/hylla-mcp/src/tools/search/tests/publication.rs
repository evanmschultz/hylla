use pretty_assertions::assert_eq;

use super::*;

#[tokio::test]
async fn function_text_comes_from_the_nested_pieces_at_publication() {
    let expected = "pub fn lighthouse() -> usize {\n    fn inner() -> usize { 42 }\n    inner()\n}";
    let (graph, id) = published_function(expected).await;
    let output = graph.run_node_full(detail(&id)).await.unwrap();
    assert_eq!(output.content.as_deref(), Some(expected));
}

#[tokio::test]
async fn split_file_source_preserves_detail_when_text_is_unavailable() {
    use hylla_gdd::text_units::hash_region;
    use hylla_model::{HashHex, node::SOURCE_FILE_KIND};

    let artifact = artifact();
    let row = |id: &str, kind: &str, start: u64, text: &str, stored: bool| {
        let mut node = make_located_node(&artifact, id, 1_000_000, REGION_HEX);
        node.core.kind = kind.into();
        node.core.content = stored.then(|| text.to_owned());
        let span = node.core.locator.as_mut().unwrap();
        span.file_path = "example.rb".into();
        span.start_byte = start;
        span.end_byte = start + text.len() as u64;
        span.region_hash = HashHex::parse(hash_region(text.as_bytes(), 0, text.len())).unwrap();
        node
    };
    let target = row("f", "code.method", 0, "def f; end", false);
    for (case, reason) in [
        ("split", None),
        ("edit", Some("hash")),
        ("hidden", Some("scope")),
        ("lossy", Some("byte")),
        ("hole", Some("gap")),
    ] {
        let mut scope = ScopeBinding::unrestricted();
        let mut leaf = row("body", "code.body", 5, "; end", true);
        match case {
            "edit" => leaf.core.content = Some("; OLD".into()),
            "hidden" => {
                scope.kinds_deny.insert("code.body".into());
            }
            "lossy" => leaf.core.content = Some("� end".into()),
            "hole" => leaf.core.locator.as_mut().unwrap().start_byte = 6,
            _ => {}
        }
        let graph = server_with(
            vec![
                row("file_0", SOURCE_FILE_KIND, 0, "def f", false),
                row("file_1", SOURCE_FILE_KIND, 5, "; end", false),
                target.clone(),
                row("header", "code.header", 0, "def f", true),
                leaf,
            ],
            scope,
        )
        .await;
        let output = graph
            .run_node_full(detail(target.core.id.as_str()))
            .await
            .unwrap();
        let wire = serde_json::to_value(&output).unwrap();
        assert_eq!(output.kind, "code.method");
        assert_eq!(output.locator.unwrap().end_byte, 10);
        if let Some(reason) = reason {
            assert!(output.content.is_none(), "{case}: {wire}");
            assert!(
                wire["content_unavailable"]
                    .as_str()
                    .unwrap()
                    .contains(reason),
                "{case}: {wire}"
            );
        } else {
            assert_eq!(output.content.as_deref(), Some("def f; end"));
            assert!(wire["content_unavailable"].is_null());
        }
    }
}

#[tokio::test]
async fn split_function_text_is_whole_by_plain_or_piece_id() {
    let expected = format!(
        "pub fn lighthouse() {{\n{} }}",
        "    // light\n".repeat(850)
    );
    let (graph, piece) = published_function(&expected).await;
    let (plain, _) = piece.rsplit_once('_').expect("a split id");
    for id in [piece.as_str(), plain] {
        let output = graph.run_node_full(detail(id)).await.unwrap();
        assert_eq!(
            output.content.as_deref().map(str::len),
            Some(expected.len()),
            "{id}"
        );
        assert_eq!(output.content.as_deref(), Some(expected.as_str()));
        assert_eq!(output.piece_count, 3);
        assert_eq!(
            serde_json::to_value(&output).unwrap()["piece_ids"],
            serde_json::json!([
                format!("{plain}_0"),
                format!("{plain}_1"),
                format!("{plain}_2")
            ])
        );
        assert_eq!(output.locator.unwrap().end_byte, expected.len() as u64);
    }
}

#[tokio::test]
async fn split_function_calls_are_one_link_from_any_piece() {
    use hylla_search::analytics::{Direction, TraversalBounds, neighbourhood};
    let source = format!(
        "pub fn lighthouse() {{\n{} }}",
        "    // light\n".repeat(850)
    );
    let (graph, piece) = published_function(&source).await;
    let base = parse_node_id(piece.rsplit_once('_').unwrap().0);
    let scope = Scope::Artifact(artifact());
    let caller = node(&artifact(), "caller", "code.Function", "caller");
    let callee = node(&artifact(), "callee", "code.Function", "callee");
    let calls = |from, to| Edge {
        from,
        to,
        scope: scope.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: caller.version,
    };
    let a = caller.core.id.clone();
    let b = callee.core.id.clone();
    let edges = vec![
        calls(a.clone(), base.piece(0)),
        calls(a.clone(), base.piece(1)),
        calls(base.piece(2), b.clone()),
    ];
    graph
        .storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![],
            nodes: vec![caller, callee],
            edges,
        })
        .await
        .unwrap();
    let at = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
    for start in [
        base.piece(0),
        base.piece(1),
        base.piece(2),
        base.clone(),
        a.clone(),
        b.clone(),
    ] {
        let bounds = TraversalBounds {
            direction: Direction::Both,
            edge_kinds: vec!["calls".into()],
            max_hops: 2.try_into().unwrap(),
            max_nodes: 3.try_into().unwrap(),
            max_edges_per_node: 1.try_into().unwrap(),
        };
        // A text search can also seed the graph with several pieces at once.
        let mut seeds = vec![start.clone()];
        if start == base.piece(1) {
            seeds.push(base.piece(2));
        }
        let walk = neighbourhood(graph.storage(), &scope, at, &seeds, &bounds)
            .await
            .unwrap();
        let focus = if start == a || start == b {
            base.piece(0)
        } else {
            start.clone()
        };
        let links: Vec<_> = walk.edges.iter().map(|e| (&e.from, &e.to)).collect();
        assert_eq!(links.len(), 2, "{start}: {links:?}");
        assert!(
            links.contains(&(&a, &focus)) && links.contains(&(&focus, &b)),
            "{start}: {links:?}"
        );
        assert_eq!(walk.truncation, Default::default());
    }
}

#[tokio::test]
async fn function_pages_keep_the_original_snapshot_and_utf8_lines() {
    let first_line = "pub fn lighthouse() {\n";
    let expected = format!("{first_line}    // {}\n}}", "é".repeat(18000));
    let (graph, id) = published_function(&expected).await;
    let plain = id.rsplit_once('_').unwrap().0;
    let first = serde_json::to_value(graph.run_node_full(detail(plain)).await.unwrap()).unwrap();
    assert_eq!(first["truncated"], true);
    assert_eq!(first["content"], first_line);
    assert_eq!(first["total_bytes"], expected.len());
    assert_eq!(first["remaining_bytes"], expected.len() - first_line.len());
    graph
        .storage()
        .advance_artifact_latest_version(&artifact(), Snapshot::committed(2).unwrap())
        .await
        .unwrap();
    let resume = |node: &str, page: &serde_json::Value| {
        let artifact = artifact();
        serde_json::from_value(serde_json::json!({
            "id": node, "artifact_id": artifact.artifact_id, "branch": artifact.branch,
            "version_pin": "snapshot:1000000", "cursor":page["next_cursor"]
        }))
        .unwrap()
    };
    let wrong = graph
        .run_node_full(resume("other", &first))
        .await
        .unwrap_err();
    assert!(wrong.to_string().contains("node"), "{wrong}");
    let mut altered = first.clone();
    let token = first["next_cursor"].as_str().unwrap();
    altered["next_cursor"] = token.replacen("1000000:", "2000000:", 1).into();
    assert_ne!(altered, first);
    let error: rmcp::ErrorData = graph
        .run_node_full(resume(plain, &altered))
        .await
        .unwrap_err()
        .into();
    assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
    assert_eq!(error.data.unwrap()["hylla_error"], "invalid-query");
    let returned = first["id"].as_str().unwrap();
    assert_ne!(plain, returned);
    let second =
        serde_json::to_value(graph.run_node_full(resume(returned, &first)).await.unwrap()).unwrap();
    assert_eq!(second["read_at"], 1_000_000);
    let middle = second["content"].as_str().unwrap();
    assert_eq!(middle.len(), 32767);
    let last = serde_json::to_value(
        graph
            .run_node_full(resume(&format!("{plain}_1"), &second))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(last["read_at"], 1_000_000);
    assert_eq!(last["remaining_bytes"], 0);
    assert_eq!(last["truncated"], false);
    assert!(last["next_cursor"].is_null());
    assert_eq!(
        format!("{first_line}{middle}{}", last["content"].as_str().unwrap()),
        expected
    );
}

fn detail(id: &str) -> crate::tools::read::NodeFullParams {
    let artifact = artifact();
    serde_json::from_value(serde_json::json!({
        "id": id, "artifact_id": artifact.artifact_id, "branch": artifact.branch,
        "version_pin": "snapshot:1000000"
    }))
    .unwrap()
}

async fn published_function(expected: &str) -> (HyllaServer, String) {
    let artifact = artifact();
    let repo = tempfile::tempdir().unwrap();
    let source = repo.path().join("lib.rs");
    std::fs::write(&source, format!("{expected}\n")).unwrap();
    std::fs::write(
        repo.path().join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n",
    )
    .unwrap();
    let storage = SqliteStorage::open_in_memory().await.unwrap();
    storage.ensure_schema().await.unwrap();
    storage.ensure_search_schema().await.unwrap();
    let blobs = tempfile::tempdir().unwrap();
    hylla_ingest::IngestPipeline::<_, hylla_doc::PdfiumDocLoader, _>::new(
        storage.clone(),
        None,
        hylla_blob_fs::FsBlobStore::new(
            camino::Utf8PathBuf::from_path_buf(blobs.path().to_owned()).unwrap(),
        ),
    )
    .with_structural_only()
    .with_language_servers(crate::testing::serverless_languages())
    .with_embedding_units(crate::testing::shipped_embedding_units())
    .ingest(
        camino::Utf8Path::from_path(repo.path()).unwrap(),
        artifact.clone(),
        Snapshot::committed(1).unwrap(),
    )
    .await
    .unwrap();
    std::fs::write(&source, "pub fn lighthouse() {}\n").unwrap();
    let graph = HyllaServer::new(published_scope(&artifact), Arc::new(storage));
    let result = graph
        .run_search(params_at("lighthouse", &artifact, "snapshot:1000000"))
        .await
        .unwrap();
    let function = result
        .items
        .iter()
        .find(|hit| hit.name == "lighthouse")
        .unwrap_or_else(|| panic!("missing outer function: {result:?}"));
    (graph, function.id.clone())
}

#[test]
fn published_graph_vector_refusals_keep_the_remedy_on_the_wire() {
    for (reason, expected) in [
        (ToolError::PendingIngest, "an ingest is being stored"),
        (ToolError::OpenEdit, "an edit of this graph is open"),
        (
            ToolError::UnpublishedRows,
            "an orch or the developer must inspect the graph",
        ),
    ] {
        let wire: rmcp::ErrorData = reason.into();
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{expected}"
        );
        assert!(
            wire.message.contains(expected) && wire.message.contains("search by keyword"),
            "{wire:?}"
        );
    }
}

async fn refusal_for_newer_rows(publish: bool) -> ToolError {
    let artifact = artifact();
    let (_, storage, _blobs) = ingested_server(&artifact).await;
    let second = Snapshot::committed(2).unwrap();
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            nodes: vec![node_at(
                &artifact,
                "later.rs",
                "code.Function",
                "later",
                second,
            )],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
    let store = crate::testing::Faulty::over(Arc::new(storage.clone()));
    if publish {
        let target = artifact.clone();
        *store.before_ingest_state.lock().unwrap() = Some(Box::pin(async move {
            storage
                .advance_artifact_latest_version(&target, second)
                .await
                .unwrap();
        }));
    }
    let graph = HyllaServer::new(published_scope(&artifact), Arc::new(store));
    graph
        .run_search(SearchParams {
            mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
            ..params_at("greet", &artifact, "snapshot:1000000")
        })
        .await
        .unwrap_err()
}

#[tokio::test]
async fn publication_during_diagnosis_returns_the_stale_tag() {
    let error: rmcp::ErrorData = refusal_for_newer_rows(true).await.into();
    assert_eq!(error.data.unwrap()["hylla_error"], "stale-publication");
}

#[tokio::test]
async fn unpublished_rows_without_a_writer_need_inspection() {
    let error = refusal_for_newer_rows(false).await.to_string();
    assert!(
        error.contains("rows newer than the published graph")
            && error.contains("search by keyword")
            && error.contains("orch or the developer"),
        "{error}"
    );
    assert!(!error.contains("ask again"));
}

#[tokio::test]
async fn published_vectors_bound_guard_work_over_closed_history() {
    let artifact = artifact();
    let (_, storage, _blobs) = ingested_server(&artifact).await;
    let graph = HyllaServer::new(published_scope(&artifact), Arc::new(storage.clone()));
    for band in [1, 2] {
        let snapshot = Snapshot::committed(band).unwrap();
        let nodes = (0..4096)
            .map(|i| {
                node_at(
                    &artifact,
                    &format!("history{i}"),
                    "code.Function",
                    "history",
                    snapshot,
                )
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                nodes,
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .unwrap();
    }
    storage
        .advance_artifact_latest_version(&artifact, Snapshot::committed(2).unwrap())
        .await
        .unwrap();
    let before = storage.reader_high_water_query_count();
    let answer = graph
        .run_search(SearchParams {
            mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
            ..params_at("greet", &artifact, "snapshot:1000000")
        })
        .await
        .unwrap();
    assert!(!answer.items.is_empty());
    // One indexed statement per table, before and after retrieval.
    assert_eq!(storage.reader_high_water_query_count() - before, 4);
}

#[tokio::test]
async fn published_vectors_follow_the_checkpoint_not_the_open_row_maximum() {
    use hylla_storage::{IngestCheckpointState, IngestFinalize};

    #[derive(Clone, Copy, Debug)]
    enum Case {
        Unchanged,
        Deletion,
        Accept,
        Drop,
    }

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let first = Snapshot::committed(1).unwrap();
    let second = Snapshot::committed(2).unwrap();
    let pin = format!("snapshot:{}", first.value());
    let probe = "zzqvectoronlyprobeterm";
    let search = || SearchParams {
        mode: Some(SearchMode::Vector(VectorMode { k: 64 })),
        ..params_at(probe, &artifact, &pin)
    };
    let query = || {
        serde_json::from_value(serde_json::json!({
            "artifact_id": artifact.artifact_id.to_string(),
            "branch": artifact.branch.to_string(),
            "version_pin": pin,
            "vector": {"text": probe},
        }))
        .expect("vector-only query")
    };

    for case in [Case::Unchanged, Case::Deletion, Case::Accept, Case::Drop] {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_search_schema().await.unwrap();
        let repo = tempfile::tempdir().unwrap();
        let blobs = tempfile::tempdir().unwrap();
        let root = camino::Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).unwrap();
        for (file, name) in [("lib.rs", "greet"), ("gone.rs", "farewell")] {
            std::fs::write(
                root.join(file),
                format!("pub fn {name}() -> &'static str {{\n    \"hello\"\n}}\n"),
            )
            .unwrap();
        }
        let pipeline = hylla_ingest::IngestPipeline::<_, hylla_doc::PdfiumDocLoader, _>::new(
            storage.clone(),
            None,
            hylla_blob_fs::FsBlobStore::new(
                camino::Utf8PathBuf::from_path_buf(blobs.path().to_path_buf()).unwrap(),
            ),
        )
        .with_language_servers(crate::testing::serverless_languages())
        .with_content_embedding(crate::testing::content_embedding_runtime())
        .with_embedding_units(crate::testing::shipped_embedding_units());
        pipeline
            .ingest(&root, artifact.clone(), first)
            .await
            .unwrap();
        let graph = HyllaServer::new(published_scope(&artifact), Arc::new(storage.clone()));
        let head = || storage.graph_head(Some(scope.clone()));
        let expected = match case {
            Case::Unchanged => {
                let report = pipeline
                    .ingest(&root, artifact.clone(), second)
                    .await
                    .unwrap();
                assert!(report.unchanged.nodes > 0);
                assert_eq!(head().await.unwrap().max_snapshot, first.value());
                second
            }
            Case::Deletion => {
                let before = graph.run_search(search()).await.unwrap();
                assert!(before.items.iter().any(|hit| hit.name == "farewell"));
                crate::testing::apply_pending_candidate(
                    &storage,
                    &artifact,
                    vec![],
                    vec!["gone.rs".into()],
                )
                .await;
                let pending = storage.ingest_checkpoint(&artifact).await.unwrap().unwrap();
                assert_eq!(pending.state, IngestCheckpointState::Applied);
                assert!(pending.apply_report.windows_closed > 0);
                assert_eq!(head().await.unwrap().max_snapshot, first.value());
                assert_eq!(
                    storage
                        .get_artifact(&artifact)
                        .await
                        .unwrap()
                        .latest_version,
                    first
                );
                for (tool, error) in [
                    ("search", graph.run_search(search()).await.unwrap_err()),
                    ("query", graph.run_query(query()).await.unwrap_err()),
                ] {
                    assert!(
                        matches!(error, ToolError::PendingIngest),
                        "{tool}: {error:?}"
                    );
                }
                storage
                    .finalize_ingest_candidate(IngestFinalize {
                        artifact: artifact.clone(),
                        candidate: second,
                        publication_mapping: pending.publication_mapping,
                        request_digest: pending.request_digest,
                        payload_version: pending.payload_version,
                        result_receipt: vec![1],
                        split_label: None,
                        structural_only: false,
                    })
                    .await
                    .unwrap();
                assert_eq!(head().await.unwrap().max_snapshot, first.value());
                second
            }
            Case::Accept | Case::Drop => {
                let seed = make_located_node(&artifact, "wip.rs", first.value(), REGION_HEX);
                storage
                    .apply(ChangeSet {
                        scope: scope.clone(),
                        evict_file_paths: vec![],
                        nodes: vec![seed],
                        edges: vec![],
                    })
                    .await
                    .unwrap();
                let mut edit = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
                edit.core.name = "workinginflightname".into();
                storage
                    .advance_working(WorkingAdvance {
                        node: edit,
                        expected_snapshot: first,
                        expected_region_hash: HashHex::parse(REGION_HEX).unwrap(),
                    })
                    .await
                    .unwrap();
                for error in [
                    graph.run_search(search()).await.unwrap_err(),
                    graph.run_query(query()).await.unwrap_err(),
                ] {
                    assert!(error.to_string().contains("an edit of this graph is open; search by keyword, or ask again when it is accepted or dropped"), "{error}");
                }
                let keyword = graph
                    .run_search(params_at("greet", &artifact, &pin))
                    .await
                    .unwrap();
                assert!(keyword.items.iter().any(|hit| hit.name == "greet"));
                if matches!(case, Case::Accept) {
                    storage
                        .promote_working(hylla_storage::PromoteWorking {
                            artifact: artifact.clone(),
                            band: 1,
                            version: None,
                            label: None,
                            git_hash: None,
                        })
                        .await
                        .unwrap();
                    second
                } else {
                    storage.abandon_working_band(&artifact).await.unwrap();
                    assert_eq!(storage.high_water(&scope).await.unwrap(), first);
                    first
                }
            }
        };
        let hits = graph
            .run_search(search())
            .await
            .unwrap_or_else(|e| panic!("{case:?}: {e}"));
        let answer = graph
            .run_query(query())
            .await
            .unwrap_or_else(|e| panic!("{case:?}: {e}"));
        assert_eq!(answer.read_at, expected.value(), "{case:?}");
        assert!(
            hits.limited.is_none() && answer.limited.is_none(),
            "{case:?}"
        );
        assert!(answer.vector.is_some(), "{case:?}");
        assert!(hits.items.iter().any(|hit| hit.name == "greet"), "{case:?}");
        assert!(
            answer
                .items
                .iter()
                .any(|hit| hit.name == "greet" && hit.parts.vector.is_some()),
            "{case:?}"
        );
        if matches!(case, Case::Deletion) {
            assert!(!hits.items.iter().any(|hit| hit.name == "farewell"));
            assert!(!answer.items.iter().any(|hit| hit.name == "farewell"));
        }
    }
}
