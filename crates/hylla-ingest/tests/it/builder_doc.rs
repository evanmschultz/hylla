//! Fast integration tier ("fast" = in-process SQLite, real bage parse,
//! real markdown/PDF fixtures, no Docker) for U2.5's doc builders:
//! [`hylla_ingest::builder::doc::DocBuilder`] (markdown section
//! slug-chain, ids by path) applied to a REAL [`SqliteStorage`], and
//! [`hylla_ingest::builder::docload::DocLoadBuilder`]
//! (`doc.Doc`->`doc.Page` spine) against a REAL `PdfiumDocLoader` +
//! `FsBlobStore` wherever the native pdfium library is present.

use camino::Utf8PathBuf;
use hylla_ingest::SplitSize;
use hylla_ingest::builder::{DocBuilder, DocLoadBuilder};
use hylla_model::{ArtifactRef, NodeId, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// The size the text no section holds is cut at.
fn size() -> SplitSize {
    SplitSize::declared(std::num::NonZeroUsize::new(4000).expect("positive"))
}

fn write_markdown(dir: &TempDir, content: &str) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("README.md")).expect("utf8 path");
    std::fs::write(&path, content).expect("write fixture");
    path
}

#[tokio::test]
async fn builder_doc_markdown_fixture_yields_a_nested_section_chain_with_slugs() {
    let artifact = ArtifactRef::new("github.com/me/doc", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_markdown(
        &dir,
        "# Title\n\nIntro.\n\n## Installation\n\nSteps.\n\n### Quick Start\n\nGo.\n\n## Usage\n\nUse it.\n",
    );

    let out = DocBuilder::new(size())
        .build_file(&artifact, Snapshot::new(1), &path)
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
/// entirely (no empty-slug `doc.Section`) rather than
/// mint it as sibling 0 ahead of the real "Title" section.
#[tokio::test]
async fn builder_doc_preamble_before_first_heading_does_not_mint_a_phantom_section() {
    let artifact = ArtifactRef::new("github.com/me/doc-preamble", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_markdown(
        &dir,
        "![badge](https://example.com/badge.svg)\n\nSome preamble text.\n\n# Title\n\nBody.\n",
    );

    let out = DocBuilder::new(size())
        .build_file(&artifact, Snapshot::new(1), &path)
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
        "the real heading's slug segment is its own title, not shifted past a phantom: {}",
        title.core.id
    );
    assert!(
        !title.core.id.as_str().ends_with('/'),
        "no bare trailing slash from an empty phantom slug segment: {}",
        title.core.id
    );
    let chunks: Vec<Option<&str>> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "plain-text.Chunk")
        .map(|n| n.core.content.as_deref())
        .collect();
    assert_eq!(
        chunks,
        [Some(
            "![badge](https://example.com/badge.svg)\n\nSome preamble text.\n\n"
        )],
        "the preamble is the file's own text, cut into a chunk"
    );
}

/// A heading made only of inline HTML still gives a section with a name, so
/// the build's change set applies: an empty name fails the whole apply
/// (card 2c3c83d3-9de5-40e0-ad26-522b7e34a312).
#[tokio::test]
async fn builder_doc_a_heading_of_tags_only_gives_a_named_section_that_applies() {
    let cases: &[(&str, &str)] = &[
        ("an empty anchor", "## <a id=\"x\"></a>\n"),
        ("a logo image", "# <img src=\"logo.svg\" alt=\"X\">\n"),
        ("a comment", "## <!-- note -->\n"),
    ];
    for (n, (name, src)) in cases.iter().enumerate() {
        let storage = store().await;
        let artifact = ArtifactRef::new(format!("github.com/me/doc-tags-{n}"), "main").unwrap();
        let out = DocBuilder::new(size())
            .build_bytes(
                &artifact,
                Snapshot::new(1),
                camino::Utf8Path::new("README.md"),
                src.as_bytes(),
            )
            .unwrap_or_else(|e| panic!("{name}: build: {e}"));
        let titles: Vec<&str> = out
            .nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == "doc.Section")
            .map(|n| n.core.name.as_str())
            .collect();
        assert_eq!(titles.len(), 1, "{name}: {titles:?}");
        assert!(!titles[0].is_empty(), "{name}: the section has a name");
        storage
            .apply(hylla_model::ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: out.nodes,
                edges: out.edges,
            })
            .await
            .unwrap_or_else(|e| panic!("{name}: apply: {e}"));
    }
}

/// Regression for the same bug in the fully headless case: a markdown file
/// with no heading anywhere must yield zero `doc.Section` nodes, not one
/// empty-slug phantom whose id is the file id with a bare trailing slash.
#[tokio::test]
async fn builder_doc_headless_markdown_yields_no_phantom_section() {
    let artifact = ArtifactRef::new("github.com/me/doc-headless", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_markdown(&dir, "Just a paragraph, no heading at all.\n");

    let out = DocBuilder::new(size())
        .build_file(&artifact, Snapshot::new(1), &path)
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

/// A Markdown file with no heading is cut into plain-text chunks under its
/// file node, and the build applies to a real store with the chunk readable
/// at head.
#[tokio::test]
async fn builder_doc_headless_markdown_is_cut_into_chunks_that_apply() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc-headless-chunks", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let src = "Just a paragraph, no heading at all.\n";
    let out = DocBuilder::new(size())
        .build_bytes(
            &artifact,
            Snapshot::new(1),
            camino::Utf8Path::new("NOTES.md"),
            src.as_bytes(),
        )
        .expect("build headless markdown");
    let chunk = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "plain-text.Chunk")
        .expect("the file's text is a chunk")
        .core
        .id
        .clone();
    assert_eq!(
        chunk.as_str(),
        "github.com/me/doc-headless-chunks@main/NOTES.md/chunk-0"
    );
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .expect("apply");
    let head = storage
        .get_node(&scope, &chunk)
        .await
        .expect("chunk at head");
    assert_eq!(head.core.content.as_deref(), Some(src));
}

/// A renamed heading is a new node at its new path: its id and its child's
/// change, and no alias edge is minted.
#[tokio::test]
async fn builder_doc_heading_rename_reingest_opens_a_new_id_and_mints_no_alias_edge() {
    let artifact = ArtifactRef::new("github.com/me/doc-rename", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let section = |out: &hylla_ingest::builder::DocBuildOutput, name: &str| -> NodeId {
        out.nodes
            .iter()
            .find(|n| n.core.kind.as_str() == "doc.Section" && n.core.name.as_str() == name)
            .unwrap_or_else(|| panic!("{name} section present"))
            .core
            .id
            .clone()
    };

    let path_v1 = write_markdown(&dir, "# Title\n\n## Overview\n\n### Detail\n\nBody.\n");
    let out_v1 = DocBuilder::new(size())
        .build_file(&artifact, Snapshot::new(1), &path_v1)
        .expect("build v1");

    // v2 renames "Overview" -> "Summary" in place.
    let path_v2 = write_markdown(&dir, "# Title\n\n## Summary\n\n### Detail\n\nBody.\n");
    let out_v2 = DocBuilder::new(size())
        .build_file(&artifact, Snapshot::new(2), &path_v2)
        .expect("build v2");

    let (overview, summary) = (section(&out_v1, "Overview"), section(&out_v2, "Summary"));
    assert!(overview.as_str().ends_with("/title/overview"), "{overview}");
    assert!(summary.as_str().ends_with("/title/summary"), "{summary}");
    let (detail_v1, detail_v2) = (section(&out_v1, "Detail"), section(&out_v2, "Detail"));
    assert_eq!(detail_v1.as_str(), format!("{overview}/detail"));
    assert_eq!(
        detail_v2.as_str(),
        format!("{summary}/detail"),
        "a child's path holds its renamed parent"
    );
    assert_eq!(section(&out_v1, "Title"), section(&out_v2, "Title"));
    assert!(
        out_v2.edges.iter().all(|e| e.label() != "renamed-to"),
        "no alias edge: {:?}",
        out_v2.edges
    );
}

/// A heading renamed again and again is, each time, the node at the path its
/// current title mints; renamed back, it is the first node again.
#[tokio::test]
async fn builder_doc_heading_renamed_repeatedly_is_the_node_at_each_new_path() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/doc-renames", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let path = camino::Utf8Path::new("README.md");

    for (n, title) in ["Overview", "Summary", "Recap", "Digest", "Overview"]
        .into_iter()
        .enumerate()
    {
        let src = format!("# Title\n\n## {title}\n\nBody.\n");
        let out = DocBuilder::new(size())
            .build_bytes(&artifact, Snapshot::new(n as i64 + 1), path, src.as_bytes())
            .unwrap_or_else(|e| panic!("build {title}: {e}"));
        let id = out
            .nodes
            .iter()
            .find(|n| n.core.kind.as_str() == "doc.Section" && n.core.name.as_str() == title)
            .unwrap_or_else(|| panic!("{title} section present"))
            .core
            .id
            .clone();
        assert_eq!(
            id.as_str(),
            format!(
                "github.com/me/doc-renames@main/README.md/title/{}",
                title.to_lowercase()
            ),
            "{title} is the node at its own path"
        );
        assert!(
            out.edges.iter().all(|e| e.label() != "renamed-to"),
            "{title}: no alias edge"
        );

        storage
            .apply(hylla_model::ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec![path.to_owned()],
                nodes: out.nodes,
                edges: out.edges,
            })
            .await
            .unwrap_or_else(|e| panic!("apply {title}: {e}"));
        let head = storage
            .get_node(&scope, &id)
            .await
            .unwrap_or_else(|e| panic!("{title} is open at head: {e}"));
        assert_eq!(head.core.name.as_str(), title);
    }
}

/// The real end-to-end acceptance proof: bind the native pdfium library,
/// load a hand-built fixture PDF, and assert the `doc.Doc`/`doc.Page`
/// spine, `contains` edges, and blob refs + page text all landed.
///
/// pdfium comes from the shared test finder (`hylla_test_support::pdfium`).
#[tokio::test]
async fn builder_doc_pdf_fixture_yields_doc_and_page_nodes_with_blob_refs_and_page_text() {
    let Some(loader) = hylla_ingest::testing::pdfium_loader_or_skip(
        "builder_doc_pdf_fixture_yields_doc_and_page_nodes_with_blob_refs_and_page_text",
    ) else {
        return;
    };

    let blob_dir = TempDir::new().expect("tempdir");
    let blob_root =
        Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 tempdir");
    let blobs = hylla_blob_fs::FsBlobStore::new(blob_root);

    let src_dir = TempDir::new().expect("tempdir");
    let pdf_path = Utf8PathBuf::from_path_buf(src_dir.path().join("doc.pdf")).expect("utf8 path");
    std::fs::write(
        &pdf_path,
        hylla_test_support::pdf::minimal_pdf_bytes("Hello Hylla"),
    )
    .expect("write fixture");

    let artifact = ArtifactRef::new("github.com/me/doc-pdf", "main").unwrap();
    let out = DocLoadBuilder::new(loader)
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
