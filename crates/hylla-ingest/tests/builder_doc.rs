//! Fast integration tier (SPEC "fast" = in-process SQLite, real bage parse,
//! real markdown/PDF fixtures, no Docker) for U2.5's doc builders:
//! [`hylla_ingest::builder::doc::DocBuilder`] (markdown §6.9 section
//! slug-chain, rename alias) against a REAL [`SqliteStorage`]-backed slot
//! registry, and [`hylla_ingest::builder::docload::DocLoadBuilder`]
//! (`doc.Doc`->`doc.Page` spine) against a REAL `PdfiumDocLoader` +
//! `FsBlobStore`.

use camino::Utf8PathBuf;
use hylla_ingest::builder::{DocBuilder, DocLoadBuilder, NodeLookup};
use hylla_model::{ArtifactRef, Node, NodeId, Scope, Snapshot};
use hylla_storage_sqlite::{SqliteError, SqliteStorage};
use tempfile::TempDir;

/// Adapts [`SqliteStorage::get_node`] to the `Option`-returning [`NodeLookup`]
/// port — identical bridge to `tests/builder_code.rs`'s own `StoreReader`
/// (kept local rather than shared: each integration test binary is
/// self-contained per this crate's existing convention).
struct StoreReader<'a>(&'a SqliteStorage);

#[async_trait::async_trait]
impl NodeLookup for StoreReader<'_> {
    type Error = SqliteError;

    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, SqliteError> {
        match self.0.get_node(scope, id).await {
            Ok(node) => Ok(Some(node)),
            Err(SqliteError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

fn write_markdown(dir: &TempDir, content: &str) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("README.md")).expect("utf8 path");
    std::fs::write(&path, content).expect("write fixture");
    path
}

#[tokio::test]
async fn builder_doc_markdown_fixture_yields_a_nested_section_chain_with_slugs() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    let path = write_markdown(
        &dir,
        "# Title\n\nIntro.\n\n## Installation\n\nSteps.\n\n### Quick Start\n\nGo.\n\n## Usage\n\nUse it.\n",
    );

    let out = DocBuilder::new(&reader)
        .build_file(&artifact, Snapshot::new(1), &path)
        .await
        .expect("build markdown file");

    let sections: Vec<_> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "doc.Section")
        .collect();
    assert_eq!(sections.len(), 4, "Title, Installation, Quick Start, Usage");

    let quick_start = sections
        .iter()
        .find(|n| n.core.name.as_str() == "Quick Start")
        .expect("Quick Start section present");
    assert!(
        quick_start.core.id.as_str().ends_with("/quick-start"),
        "leaf slug segment derives from the heading title: {}",
        quick_start.core.id
    );
    assert!(
        quick_start
            .core
            .id
            .as_str()
            .contains("/README.md/title/installation/"),
        "nested slug chain includes every ancestor section's slug: {}",
        quick_start.core.id
    );
    assert!(
        quick_start.core.locator.is_some(),
        "markdown is byte-addressable: sections carry a locator"
    );

    let usage_id = sections
        .iter()
        .find(|n| n.core.name.as_str() == "Usage")
        .expect("Usage section present")
        .core
        .id
        .clone();
    assert!(
        out.edges
            .iter()
            .any(|e| e.label() == "contains" && e.to == usage_id),
        "Usage is contains-linked from its parent"
    );
}

/// Regression for the phantom-preamble-section bug: tree-sitter-md wraps
/// ANY content preceding the first heading in its own synthetic `section`
/// node with no `*_heading` child. `DocBuilder` must skip that wrapper
/// entirely (no empty-slug `doc.Section`, no ordinal shift) rather than
/// mint it as sibling 0 ahead of the real "Title" section.
#[tokio::test]
async fn builder_doc_preamble_before_first_heading_does_not_mint_a_phantom_section() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc-preamble", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    let path = write_markdown(
        &dir,
        "![badge](https://example.com/badge.svg)\n\nSome preamble text.\n\n# Title\n\nBody.\n",
    );

    let out = DocBuilder::new(&reader)
        .build_file(&artifact, Snapshot::new(1), &path)
        .await
        .expect("build markdown file with preamble");

    let sections: Vec<_> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "doc.Section")
        .collect();
    assert_eq!(
        sections.len(),
        1,
        "only the real 'Title' heading yields a doc.Section, no phantom preamble node: {sections:?}"
    );
    assert!(
        sections.iter().all(|n| !n.core.name.as_str().is_empty()),
        "no doc.Section has an empty name/slug"
    );

    let title = &sections[0];
    assert_eq!(title.core.name.as_str(), "Title");
    assert!(
        title.core.id.as_str().ends_with("/title"),
        "the real heading keeps ordinal 0's slug segment, not shifted past a phantom: {}",
        title.core.id
    );
    assert!(
        !title.core.id.as_str().ends_with('/'),
        "no bare trailing slash from an empty phantom slug segment: {}",
        title.core.id
    );
}

/// Regression for the same bug in the fully headless case: a markdown file
/// with no heading anywhere must yield zero `doc.Section` nodes, not one
/// empty-slug phantom whose id is the file id with a bare trailing slash.
#[tokio::test]
async fn builder_doc_headless_markdown_yields_no_phantom_section() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc-headless", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    let path = write_markdown(&dir, "Just a paragraph, no heading at all.\n");

    let out = DocBuilder::new(&reader)
        .build_file(&artifact, Snapshot::new(1), &path)
        .await
        .expect("build headless markdown file");

    let sections: Vec<_> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "doc.Section")
        .collect();
    assert!(
        sections.is_empty(),
        "headless markdown has no headings, so no doc.Section nodes: {sections:?}"
    );
}

#[tokio::test]
async fn builder_doc_heading_rename_reingest_keeps_the_primary_id_and_mints_an_alias_edge() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc-rename", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    let path_v1 = write_markdown(&dir, "# Title\n\n## Overview\n\nBody.\n");
    let out_v1 = DocBuilder::new(&reader)
        .build_file(&artifact, Snapshot::new(1), &path_v1)
        .await
        .expect("build v1");
    let overview_id = out_v1
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "doc.Section" && n.core.name.as_str() == "Overview")
        .expect("Overview section present")
        .core
        .id
        .clone();

    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    // v2 renames "Overview" -> "Summary" in place.
    let path_v2 = write_markdown(&dir, "# Title\n\n## Summary\n\nBody.\n");
    let out_v2 = DocBuilder::new(&reader)
        .build_file(&artifact, Snapshot::new(2), &path_v2)
        .await
        .expect("build v2");

    let renamed_id = out_v2
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "doc.Section" && n.core.name.as_str() == "Summary")
        .expect("renamed section present")
        .core
        .id
        .clone();
    assert_eq!(
        renamed_id, overview_id,
        "the primary id stays anchored to the first-encountered slug across a rename"
    );

    let alias_edges: Vec<_> = out_v2
        .edges
        .iter()
        .filter(|e| e.label() == "renamed-to")
        .collect();
    assert_eq!(alias_edges.len(), 1, "exactly one rename alias edge");
    assert_eq!(alias_edges[0].from, overview_id);
    assert_ne!(alias_edges[0].to, overview_id);
}

/// A heading renamed again and again keeps its first id, and the alias edge
/// each build mints runs from that id; renamed back, it mints none.
#[tokio::test]
async fn builder_doc_heading_renamed_repeatedly_keeps_its_first_id() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc-renames", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let reader = StoreReader(&storage);
    let path = camino::Utf8Path::new("README.md");

    let mut first_id: Option<NodeId> = None;
    for (n, title) in ["Overview", "Summary", "Recap", "Digest", "Overview"]
        .into_iter()
        .enumerate()
    {
        let src = format!("# Title\n\n## {title}\n\nBody.\n");
        let out = DocBuilder::new(&reader)
            .build_bytes(&artifact, Snapshot::new(n as i64 + 1), path, src.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("build {title}: {e}"));
        let id = out
            .nodes
            .iter()
            .find(|n| n.core.kind.as_str() == "doc.Section" && n.core.name.as_str() == title)
            .unwrap_or_else(|| panic!("{title} section present"))
            .core
            .id
            .clone();
        let first = first_id.get_or_insert_with(|| id.clone()).clone();
        assert_eq!(id, first, "{title} keeps the first id");

        let aliases: Vec<_> = out
            .edges
            .iter()
            .filter(|e| e.label() == "renamed-to")
            .map(|e| (e.from.clone(), e.to.clone()))
            .collect();
        if title == "Overview" {
            assert!(aliases.is_empty(), "{title}: {aliases:?}");
        } else {
            assert_eq!(aliases.len(), 1, "{title}: {aliases:?}");
            assert_eq!(
                aliases[0].0, first,
                "{title}: the alias runs from the first id"
            );
            assert!(
                aliases[0]
                    .1
                    .as_str()
                    .ends_with(&format!("/{}", title.to_lowercase())),
                "{title}: the alias runs to the current name: {aliases:?}"
            );
        }

        storage
            .apply(hylla_model::ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec![path.to_owned()],
                nodes: out.nodes,
                edges: out.edges,
            })
            .await
            .unwrap_or_else(|e| panic!("apply {title}: {e}"));
    }
}

/// Builds a minimal-but-valid single-page PDF (correct byte-offset `xref`
/// table) containing `body_text` as its page content stream — the same
/// hand-built-fixture technique `hylla_doc::loader`'s own tests use.
fn minimal_pdf_bytes(body_text: &str) -> Vec<u8> {
    let mut buf: Vec<u8> = Vec::new();
    buf.extend_from_slice(b"%PDF-1.4\n");

    let stream = format!("BT /F1 24 Tf 20 100 Td ({body_text}) Tj ET");
    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n"
            .to_string(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
            stream.len()
        ),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
    ];

    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(buf.len());
        buf.extend_from_slice(object.as_bytes());
    }

    let xref_offset = buf.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in &offsets {
        xref.push_str(&format!("{offset:010} 00000 n \n"));
    }
    buf.extend_from_slice(xref.as_bytes());

    buf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF",
            objects.len() + 1
        )
        .as_bytes(),
    );

    buf
}

/// The real end-to-end acceptance proof: bind the native pdfium library,
/// load a hand-built fixture PDF, and assert the `doc.Doc`/`doc.Page`
/// spine, `contains` edges, and blob refs + page text all landed.
///
/// `#[ignore]`d (never a silent skip counted as PASS) because it needs the
/// native pdfium dynamic library on disk, which this workspace does not
/// vendor — see `hylla_doc::PDFIUM_MAC_ARM64_DOWNLOAD_URL`. Run via
/// `cargo nextest run -p hylla-ingest --run-ignored ignored-only builder_doc`
/// with `HYLLA_PDFIUM_LIB_DIR` set to the extracted library's directory.
#[tokio::test]
#[ignore = "requires the native pdfium dynamic library on disk; see \
            hylla_doc::PDFIUM_MAC_ARM64_DOWNLOAD_URL, extract it, and set \
            HYLLA_PDFIUM_LIB_DIR before running with --run-ignored ignored-only"]
async fn builder_doc_pdf_fixture_yields_doc_and_page_nodes_with_blob_refs_and_page_text() {
    let lib_dir = std::env::var("HYLLA_PDFIUM_LIB_DIR")
        .expect("HYLLA_PDFIUM_LIB_DIR must be set to run this ignored test");
    let lib_dir = Utf8PathBuf::from(lib_dir);
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::PDF_GATE_DEFAULTS_TOML)
            .expect("shipped pdf gate definition parses"),
    );
    let caps = hylla_doc::PdfGateCaps::from_declared(
        &hylla_config::resolve_pdf_gate_caps(&cascade).expect("shipped caps resolve"),
    )
    .expect("caps fit usize");
    let loader =
        hylla_doc::PdfiumDocLoader::bind_at(&lib_dir, caps).expect("bind native pdfium library");

    let blob_dir = TempDir::new().expect("tempdir");
    let blob_root =
        Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 tempdir");
    let blobs = hylla_blob_fs::FsBlobStore::new(blob_root);

    let src_dir = TempDir::new().expect("tempdir");
    let pdf_path = Utf8PathBuf::from_path_buf(src_dir.path().join("doc.pdf")).expect("utf8 path");
    std::fs::write(&pdf_path, minimal_pdf_bytes("Hello Hylla")).expect("write fixture");

    let artifact = ArtifactRef::new("github.com/me/doc-pdf", "main").unwrap();
    let out = DocLoadBuilder::new(&loader)
        .build_file(&artifact, Snapshot::new(1), &pdf_path, &blobs)
        .await
        .expect("build pdf doc load output");

    let doc_node = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "doc.Doc")
        .expect("doc.Doc root present");
    assert!(
        doc_node.core.locator.is_none(),
        "PDF is non-byte-addressable"
    );
    assert_eq!(
        out.raw.as_ref().unwrap().content_type.as_str(),
        "application/pdf"
    );

    let page_nodes: Vec<_> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "doc.Page")
        .collect();
    assert_eq!(page_nodes.len(), 1, "fixture has exactly one page");
    assert!(page_nodes[0].core.locator.is_none());

    let contains = out
        .edges
        .iter()
        .find(|e| e.label() == "contains" && e.from == doc_node.core.id)
        .expect("contains edge from doc.Doc to its page");
    assert_eq!(contains.to, page_nodes[0].core.id);

    assert_eq!(out.pages.len(), 1);
    assert_eq!(out.pages[0].node_id, page_nodes[0].core.id);
    assert_eq!(out.pages[0].image.content_type.as_str(), "image/png");
    assert!(out.pages[0].image.byte_len > 0);
    assert!(
        out.pages[0].text.contains("Hello Hylla"),
        "page text carries the extracted content: {:?}",
        out.pages[0].text
    );

    // Stored once: the page's text lives in its chunk, not on the page too.
    assert_eq!(page_nodes[0].core.content, None);
    let chunks: Vec<_> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "doc.Chunk")
        .collect();
    assert_eq!(chunks.len(), 1, "no declared size keeps the page whole");
    assert_eq!(
        chunks[0].core.content.as_deref(),
        Some(out.pages[0].text.as_str())
    );
}
