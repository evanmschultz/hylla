//! Falsification probes for the (scope-chain, name, kind) terminal identity
//! key (G3-R2 final fix) — attacks go DEEPER than the shipped repros: trait
//! impls, module scopes, 3-level same-name nesting, and adversarial cases
//! where the parsed-side chain derivation itself can be wrong. Fixtures are
//! minted from REAL pre-edit bage `read_blocks` output (same source ingest
//! trusts) and edits land through a REAL `bage::session::Session` — no
//! hand-built spans, no mocks.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::inspect::{Block, OpenedFile, read_blocks};
use bage::parser::{Adapter, Lang, ParserPort as _};
use bage::region::hash_region;
use bage::session::Session;
use camino::Utf8PathBuf;
use hylla_model::{
    ArtifactRef, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/me/foo", "main").unwrap()
}

/// Real bage blocks for `src` as `path` — the same outline ingest mints
/// nodes from, so probe fixtures carry bage's OWN names/kinds/spans.
fn blocks_of(path: &str, src: &str) -> Vec<Block> {
    let lang = Lang::for_path(path);
    let tree = Adapter::new().parse(lang, src.as_bytes()).expect("parse");
    read_blocks(
        &OpenedFile {
            path: path.to_string(),
            lang,
            tree,
        },
        false,
    )
}

/// One open-at-v1 node minted from a real pre-edit bage block (kind =
/// `code.<grammar_kind>`, name = bage's own block name) — exactly what
/// ingest would have stored.
fn node_from_block(
    artifact: &ArtifactRef,
    path: &Utf8PathBuf,
    src: &str,
    b: &Block,
    seg: &str,
) -> Node {
    mk_node(
        artifact,
        path,
        src,
        seg,
        &format!("code.{}", b.kind),
        if b.name.is_empty() {
            "anonymous"
        } else {
            &b.name
        },
        (b.start_byte, b.end_byte),
    )
}

fn mk_node(
    artifact: &ArtifactRef,
    path: &Utf8PathBuf,
    src: &str,
    seg: &str,
    kind: &str,
    name: &str,
    (s, e): (usize, usize),
) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(seg).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: kind.into(),
            name: name.into(),
            locator: Some(Locator {
                file_path: path.clone(),
                start_byte: s as u64,
                end_byte: e as u64,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 0,
                region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
            }),
            content: None,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        enrichment: None,
    }
}

/// Drives one REAL bage edit of `locator`'s region, returning the genuine
/// `EditResult` (two-phase prepare/commit, same as the Coordinator).
fn bage_edit(locator: &Locator, new_text: &str) -> bage::region::EditResult {
    let wal = tempfile::tempdir().unwrap();
    let session = Session::new(
        Box::new(Adapter::new()),
        Box::new(XxHasher),
        wal.path().into(),
    );
    let plan = session
        .prepare(
            &[bage::region::Edit {
                region: hylla_gdd::resolve::locator_to_region(locator),
                new_text: new_text.to_string(),
            }],
            std::slice::from_ref(&hylla_gdd::resolve::locator_to_anchor(locator)),
        )
        .unwrap();
    session.commit(&plan).unwrap().remove(0)
}

/// Finds the block with `kind` + `name`, nth occurrence (0-based).
fn find_block<'a>(blocks: &'a [Block], kind: &str, name: &str, nth: usize) -> &'a Block {
    blocks
        .iter()
        .filter(|b| b.kind == kind && b.name == name)
        .nth(nth)
        .unwrap_or_else(|| panic!("no block kind={kind} name={name} nth={nth} in {blocks:?}"))
}

/// PROBE 1 (trait-impl scopes): `impl Foo for S {{ fn m }}` + `impl Bar for
/// S {{ fn m }}` — same (name, kind) methods in two impl scopes. The edit
/// deletes Foo's method AND rewrites Bar's method body, so content-hash
/// contention has NO verbatim survivor to lean on: the chain component of
/// the key alone must close the dead method and refresh Bar's.
#[tokio::test]
async fn probe_trait_impl_scoped_deletion_resolves_by_chain_alone() {
    const SRC: &str = "struct S;\n\nimpl Foo for S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n\nimpl Bar for S {\n    fn m(&self) -> i32 {\n        2\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
    let file_node = mk_node(
        &artifact,
        &path,
        SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, SRC.len()),
    );
    let impl_foo = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "impl_item", "Foo", 0),
        "lib.rs/implFoo",
    );
    let impl_bar = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "impl_item", "Bar", 0),
        "lib.rs/implBar",
    );
    let m_foo = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/implFoo/m",
    );
    let m_bar = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 1),
        "lib.rs/implBar/m",
    );
    let (file_id, m_foo_id, m_bar_id) = (
        file_node.core.id.clone(),
        m_foo.core.id.clone(),
        m_bar.core.id.clone(),
    );

    let post_text = SRC
        .replacen(
            "impl Foo for S {\n    fn m(&self) -> i32 {\n        1\n    }\n}",
            "impl Foo for S {}",
            1,
        )
        .replacen("        2\n", "        4\n", 1);
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), &post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, impl_foo, impl_bar, m_foo, m_bar],
        &edit,
        &post,
        Snapshot::new(2),
    )
    .expect("trait-impl scopes resolve by chain, no contention needed");

    let out_foo = cs.nodes.iter().find(|n| n.core.id == m_foo_id).unwrap();
    assert!(
        !out_foo.version.is_open(),
        "Foo's dead method must CLOSE, not refresh onto Bar's method"
    );
    let out_bar = cs.nodes.iter().find(|n| n.core.id == m_bar_id).unwrap();
    assert!(out_bar.version.is_open(), "Bar's edited method refreshed");
    let lb = out_bar.core.locator.as_ref().unwrap();
    assert_eq!(
        lb.start_byte,
        post_text.find("fn m(&self)").unwrap() as u64,
        "Bar's method refreshed to its live span"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// PROBE 2 (module scopes, pure chain — no hash tiebreak): `mod a {{ fn m }}`
/// + `mod b {{ fn m }}`; the edit deletes a::m AND rewrites b::m's body.
/// a::m's stored chain `[mod a]` must reject b's surviving block (`[mod b]`)
/// by container NAME, closing a::m; b::m refreshes despite its changed hash.
#[tokio::test]
async fn probe_module_scoped_deletion_resolves_by_chain_alone() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n\nmod b {\n    fn m() -> i32 {\n        2\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
    let file_node = mk_node(
        &artifact,
        &path,
        SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, SRC.len()),
    );
    let mod_a = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "a", 0),
        "lib.rs/a",
    );
    let mod_b = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "b", 0),
        "lib.rs/b",
    );
    let m_a = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/a/m",
    );
    let m_b = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 1),
        "lib.rs/b/m",
    );
    let (file_id, m_a_id, m_b_id) = (
        file_node.core.id.clone(),
        m_a.core.id.clone(),
        m_b.core.id.clone(),
    );

    let post_text = SRC
        .replacen(
            "mod a {\n    fn m() -> i32 {\n        1\n    }\n}",
            "mod a {}",
            1,
        )
        .replacen("        2\n", "        3\n", 1);
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), &post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, mod_a, mod_b, m_a, m_b],
        &edit,
        &post,
        Snapshot::new(2),
    )
    .expect("module scopes resolve by chain alone");

    let out_a = cs.nodes.iter().find(|n| n.core.id == m_a_id).unwrap();
    assert!(!out_a.version.is_open(), "a::m deleted → CLOSED");
    let out_b = cs.nodes.iter().find(|n| n.core.id == m_b_id).unwrap();
    assert!(out_b.version.is_open(), "b::m survives edited");
    assert_eq!(
        out_b.core.locator.as_ref().unwrap().start_byte,
        post_text.find("fn m() -> i32").unwrap() as u64
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// PROBE 3 (3-level same-name same-kind nesting, delete middle): `mod m {{
/// mod m {{ mod m {{}} }} }}` → `mod m {{ mod m {{}} }}`. The post state is
/// GENUINELY ambiguous (middle-deleted vs inner-deleted are
/// indistinguishable) and no content hash matches any claimant — the fold
/// must fail LOUD (Contested/Ambiguous), never silently pick a winner.
#[tokio::test]
async fn probe_three_level_same_name_middle_deletion_fails_loud() {
    const SRC: &str = "mod m {\n    mod m {\n        mod m {}\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
    let file_node = mk_node(
        &artifact,
        &path,
        SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, SRC.len()),
    );
    let outer = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "m", 0),
        "lib.rs/m0",
    );
    let mid = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "m", 1),
        "lib.rs/m1",
    );
    let inner = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "m", 2),
        "lib.rs/m2",
    );
    let file_id = file_node.core.id.clone();

    let post_text = "mod m {\n    mod m {}\n}\n";
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), post_text);
    let post = std::fs::read(&path).unwrap();

    let err = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, outer, mid, inner],
        &edit,
        &post,
        Snapshot::new(2),
    )
    .expect_err("genuinely ambiguous middle-deletion must fail LOUD, never guess");
    assert!(
        matches!(
            err,
            hylla_gdd::ReingestError::ContestedContained { .. }
                | hylla_gdd::ReingestError::AmbiguousContained { .. }
        ),
        "{err}"
    );
}

/// PROBE 4 (ATTACK — parsed-chain mis-derivation): a whole-file edit whose
/// post-edit CONTAINER block happens to span the ENTIRE changed range (the
/// file's trailing newline was dropped). `block_scope_chain` excludes any
/// block spanning `[changed_start, changed_end)` as "the edited region
/// itself", so the surviving method's parsed chain loses its REAL `mod
/// inner` container while its stored chain keeps it — chain mismatch → zero
/// candidates → the LIVE `fn m` is silently CLOSED (data loss). The stored
/// side keeps `inner` because only an exact `(old_start, old_end)` span is
/// excluded there — an asymmetric exclusion.
#[tokio::test]
#[ignore = "FALSIFIED G3-R2 wave-3: live fn m silently CLOSED — block_scope_chain's whole-range \
            exclusion drops a REAL container; un-ignore with the fix"]
async fn probe_container_spanning_whole_changed_range_must_not_close_live_child() {
    const SRC: &str = "mod inner {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
    let file_node = mk_node(
        &artifact,
        &path,
        SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, SRC.len()),
    );
    let inner = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "inner", 0),
        "lib.rs/inner",
    );
    let m = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/inner/m",
    );
    let (file_id, inner_id, m_id) = (
        file_node.core.id.clone(),
        inner.core.id.clone(),
        m.core.id.clone(),
    );

    // Whole-file edit: body 1→2, trailing newline DROPPED, so the post-edit
    // `mod inner` block spans exactly [0, post.len()) == the changed range.
    let post_text = "mod inner {\n    fn m() -> i32 {\n        2\n    }\n}";
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), post_text);
    let post = std::fs::read(&path).unwrap();
    assert_eq!(post, post_text.as_bytes());

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, inner, m],
        &edit,
        &post,
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_inner = cs.nodes.iter().find(|n| n.core.id == inner_id).unwrap();
    assert!(out_inner.version.is_open(), "mod inner survives");
    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        out_m.version.is_open(),
        "fn m is ALIVE in the post-edit file (same inner::m path) — closing it silently is data loss"
    );
    assert_eq!(
        out_m.core.locator.as_ref().unwrap().start_byte,
        post_text.find("fn m").unwrap() as u64
    );
}

/// PROBE 5 (subsequence acceptance of a DEEPER scope): stored `a::m` (chain
/// `[mod a]`), the edit wraps the fn in a NEW `mod b` → post path is
/// `a::b::m`, a DIFFERENT fully-qualified identity. The stored chain `[a]`
/// is a subsequence of the parsed `[a, b]`, so the fold silently refreshes
/// the old identity onto the deeper decl instead of closing it — identity
/// drift the ordered-subsequence rule cannot reject by construction.
#[tokio::test]
#[ignore = "FALSIFIED G3-R2 wave-3 (severity: dev ruling needed): ordered-subsequence chain match \
            silently relocates a::m onto NEW deeper path a::b::m; un-ignore with the ruling/fix"]
async fn probe_wrapping_in_a_new_module_must_not_keep_the_old_identity() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
    let file_node = mk_node(
        &artifact,
        &path,
        SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, SRC.len()),
    );
    let mod_a = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "a", 0),
        "lib.rs/a",
    );
    let m = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/a/m",
    );
    let (file_id, m_id) = (file_node.core.id.clone(), m.core.id.clone());

    let post_text =
        "mod a {\n    mod b {\n        fn m() -> i32 {\n            1\n        }\n    }\n}\n";
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, mod_a, m],
        &edit,
        &post,
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "a::m's qualified path changed to a::b::m — the OLD identity must close, not silently \
         relocate one scope deeper (got span {:?})",
        out_m
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
}

/// No two OPEN output rows may share a byte span — the duplicate-span
/// corruption every G3-R2 fix round has been about.
fn assert_no_duplicate_open_spans(nodes: &[Node]) {
    let open_spans: Vec<(u64, u64)> = nodes
        .iter()
        .filter(|n| n.version.is_open())
        .map(|n| {
            let l = n.core.locator.as_ref().unwrap();
            (l.start_byte, l.end_byte)
        })
        .collect();
    let mut deduped = open_spans.clone();
    deduped.sort_unstable();
    deduped.dedup();
    assert_eq!(
        deduped.len(),
        open_spans.len(),
        "no two open rows share a span: {open_spans:?}"
    );
}
