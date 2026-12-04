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
    let lang = Lang::for_file(path, src.as_bytes());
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
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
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
        find_block(&blocks, "impl_item", "<S as Foo>", 0),
        "lib.rs/implFoo",
    );
    let impl_bar = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "impl_item", "<S as Bar>", 0),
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
        &hylla_ingest::parser::Attaching::shipped(),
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
        line_start(&post_text, post_text.find("fn m(&self)").unwrap()),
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
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("module scopes resolve by chain alone");

    let out_a = cs.nodes.iter().find(|n| n.core.id == m_a_id).unwrap();
    assert!(!out_a.version.is_open(), "a::m deleted → CLOSED");
    let out_b = cs.nodes.iter().find(|n| n.core.id == m_b_id).unwrap();
    assert!(out_b.version.is_open(), "b::m survives edited");
    assert_eq!(
        out_b.core.locator.as_ref().unwrap().start_byte,
        line_start(&post_text, post_text.find("fn m() -> i32").unwrap())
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
        &hylla_ingest::parser::Attaching::shipped(),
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
        &hylla_ingest::parser::Attaching::shipped(),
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
        line_start(post_text, post_text.find("fn m").unwrap())
    );
}

/// PROBE 5 (subsequence acceptance of a DEEPER scope): stored `a::m` (chain
/// `[mod a]`), the edit wraps the fn in a NEW `mod b` → post path is
/// `a::b::m`, a DIFFERENT fully-qualified identity. The stored chain `[a]`
/// is a subsequence of the parsed `[a, b]`, so the fold silently refreshes
/// the old identity onto the deeper decl instead of closing it — identity
/// drift the ordered-subsequence rule cannot reject by construction.
#[tokio::test]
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
        &hylla_ingest::parser::Attaching::shipped(),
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

/// PROBE 5 boundary (must NOT over-tighten): the mirror image of PROBE5 —
/// wrapping `a::m` in a NEW OUTER module `outer` → post path `outer::a::m`.
/// The new scope sits ABOVE the node's deepest tracked container `a` (not
/// below it), which is INDISTINGUISHABLE from a genuinely untracked
/// pre-existing ancestor (partial ingest). Per F13 the subsequence allowance
/// survives there, so `a::m` MUST still refresh onto its live span — the
/// close-old rule fires ONLY for a scope inserted BELOW the innermost tracked
/// container (PROBE5), never for outer/middle sparsity. Guards the
/// "over-tightening closes live identities on partial-ingest graphs" risk.
#[tokio::test]
async fn probe_wrapping_in_a_new_outer_module_still_refreshes_the_identity() {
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
    let (file_id, m_a_id, m_id) = (
        file_node.core.id.clone(),
        mod_a.core.id.clone(),
        m.core.id.clone(),
    );

    // Wrap the WHOLE `mod a { .. }` in a new outer module — m's tracked chain
    // is still `[mod a]`; parse emits `[outer, a]`, innermost `a` unchanged.
    let post_text =
        "mod outer {\n    mod a {\n        fn m() -> i32 {\n            1\n        }\n    }\n}\n";
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_a = cs.nodes.iter().find(|n| n.core.id == m_a_id).unwrap();
    assert!(out_a.version.is_open(), "mod a survives (outer wrap)");
    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        out_m.version.is_open(),
        "a::m's innermost scope is UNCHANGED (still mod a); an added OUTER scope \
         is sparse-tolerant per F13 — refresh, do NOT close"
    );
    assert_eq!(
        out_m.core.locator.as_ref().unwrap().start_byte,
        line_start(post_text, post_text.find("fn m() -> i32").unwrap()),
        "a::m refreshed to its live post-edit span"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// PROBE 5 discriminator-defeat (QA-PROBE-F1, F13): stored `p::a::m` with the
/// WHOLE container set tracked (file + `mod p` + `mod a` + `m`); the edit wraps
/// `fn m` in a NEW `mod a` INSIDE the tracked `mod a` → post path `p::a::a::m`.
/// The new inner scope SHADOWS the tracked innermost `a`, so a `(kind, name)`
/// innermost anchor cannot tell the interposed container from the tracked one
/// and silently relocates `m` one scope deeper instead of closing it. Per F13,
/// a fully-tracked parsed container set demands segment-exact/depth-exact chain
/// equality — the deepened path is a DIFFERENT identity, the old `m` MUST CLOSE.
/// This fixture is the exact same-name-wrap the positional anchor must reject.
#[tokio::test]
async fn probe_same_name_inner_wrap_on_tracked_chain_must_close_old_identity() {
    const SRC: &str =
        "mod p {\n    mod a {\n        fn m() -> i32 {\n            1\n        }\n    }\n}\n";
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
    let mod_p = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "p", 0),
        "lib.rs/p",
    );
    let mod_a = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "a", 0),
        "lib.rs/p/a",
    );
    let m = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/p/a/m",
    );
    let (file_id, p_id, a_id, m_id) = (
        file_node.core.id.clone(),
        mod_p.core.id.clone(),
        mod_a.core.id.clone(),
        m.core.id.clone(),
    );

    // Wrap `fn m` in a NEW `mod a` nested inside the tracked `mod a` — every
    // pre-edit container (p, a) is tracked, so the parsed set is fully tracked
    // and the new inner `a` sits BELOW the deepest tracked scope.
    let post_text = "mod p {\n    mod a {\n        mod a {\n            fn m() -> i32 {\n                1\n            }\n        }\n    }\n}\n";
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, mod_p, mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "p::a::m's qualified path deepened to p::a::a::m (same-name inner wrap, fully-tracked \
         chain) — the OLD identity must CLOSE, not silently relocate onto the deeper decl \
         (got span {:?})",
        out_m
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    // The tracked containers themselves survive: `mod p` and the OUTER `mod a`
    // are still at their (refreshed) paths — the greedy anchor rejects only
    // the deepened child, never its live ancestors. `mod a` must land on the
    // OUTER parsed `a`, not the shadowing inner one.
    let out_p = cs.nodes.iter().find(|n| n.core.id == p_id).unwrap();
    assert!(out_p.version.is_open(), "mod p survives the inner wrap");
    let out_a = cs.nodes.iter().find(|n| n.core.id == a_id).unwrap();
    assert!(
        out_a.version.is_open(),
        "outer mod a survives the inner wrap"
    );
    assert_eq!(
        out_a.core.locator.as_ref().unwrap().start_byte,
        line_start(post_text, post_text.find("mod a").unwrap()),
        "tracked mod a refreshed onto the OUTER parsed `mod a`, not the shadow"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round3 counterexample A (SCOPE-named edit target, rename + wrap):
/// stored `mod a { fn m }`, the coordinator names `mod a` as the edit target
/// and rewrites its region to `mod b { mod c { fn m } }`. The post-edit block
/// spanning the changed range is `mod b` (name b ≠ stored a), so the old
/// exact-span + (kind,name) `edited_block_index` returned `None`, which the
/// `qualified_candidates` None-arm mis-read as a file-root edit and
/// sparse-tolerantly REFRESHED `m` onto `b::c::m`. Per F13 + the module doc a
/// named scope whose block cannot re-anchor is [`ScopeLost`] → its direct child
/// `m` MUST CLOSE, regardless of which node the coordinator named.
#[tokio::test]
async fn probe_scope_target_renamed_and_wrapped_closes_child() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let (mod_a_id, m_id) = (mod_a.core.id.clone(), m.core.id.clone());

    // The coordinator edits mod a's OWN region → rename to `mod b` + a new
    // inner `mod c` wrapping the fn. Edit target = mod a (not the file).
    let new_text =
        "mod b {\n    mod c {\n        fn m() -> i32 {\n            1\n        }\n    }\n}";
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), new_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "mod a was renamed/wrapped (ScopeLost) — its child a::m MUST CLOSE, never sparse-refresh \
         onto b::c::m (got span {:?})",
        out_m
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round3 counterexample B (SCOPE-named edit target, wrap + trailing content,
/// NO rename): stored `mod a { fn m }`, the coordinator rewrites `mod a`'s
/// region to `mod a { mod c { fn m } } // tail`. The re-parsed `mod a` block now
/// ends BEFORE `changed_end` (the trailing comment is inside the changed range),
/// so the old `end_byte == changed_end` predicate failed → `None` → the same
/// wrong sparse-refresh path. The relaxed start/containment anchor
/// ([`ScopeAnchored`]) must still find `mod a`, and since `m` now nests in the
/// new `mod c` (not directly in `mod a`) its path deepened → CLOSE.
#[tokio::test]
async fn probe_scope_target_wrap_with_trailing_content_closes_child() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let (mod_a_id, m_id) = (mod_a.core.id.clone(), m.core.id.clone());

    // Wrap the fn in a new inner `mod c` AND append a trailing comment INSIDE
    // the replaced region, so the re-parsed `mod a` block ends before the edit's
    // changed_end (the old exact-end predicate mis-read this as no block).
    let new_text =
        "mod a {\n    mod c {\n        fn m() -> i32 {\n            1\n        }\n    }\n} // tail";
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), new_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "trailing content shortened mod a's block but it still re-anchors (ScopeAnchored); a::m \
         deepened to a::c::m and MUST CLOSE, not sparse-refresh (got span {:?})",
        out_m
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round3 control (must NOT over-tighten): the SAME wrap shape as the two
/// counterexamples but with a genuine FILE-ROOT edit target. Stored `fn m` at
/// the source-file root (no tracked scope container); the coordinator edits the
/// WHOLE file, wrapping `m` in a new outer `mod`. Because the edit target is the
/// source-file node ([`FileRoot`]), a new OUTER scope is indistinguishable from
/// an untracked pre-existing ancestor (partial ingest) — the sparse-tolerant arm
/// stands and `m` MUST still REFRESH onto its live span. Locks that the fix
/// closes only the ScopeLost/ScopeAnchored holes, never file-root sparsity.
#[tokio::test]
async fn probe_file_root_edit_still_sparse_refreshes_child() {
    const SRC: &str = "fn m() -> i32 {\n    1\n}\n";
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
    let m = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/m",
    );
    let (file_id, m_id) = (file_node.core.id.clone(), m.core.id.clone());

    // Whole-FILE edit wrapping the root fn in a new outer module — edit target
    // is the source-file node, so `m` has no tracked scope container.
    let post_text = "mod outer {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("fold succeeds");

    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        out_m.version.is_open(),
        "file-root edit is sparse-tolerant — an added OUTER scope must REFRESH m, not close it"
    );
    assert_eq!(
        out_m.core.locator.as_ref().unwrap().start_byte,
        line_start(post_text, post_text.find("fn m").unwrap()),
        "m refreshed to its live post-edit span"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round5 D1a (dup same-(kind,name) in-span, live child in the SECOND twin):
/// stored `mod a { fn m }`; the coordinator names `mod a` as the edit target and
/// rewrites its region into `mod a {} \n\n mod a { fn m }` — TWO `mod a` blocks
/// with an IDENTICAL fully-qualified identity (both chain `[]`). The old
/// outermost `min_by` silently picked the FIRST (empty) twin, so the live `a::m`
/// nesting in the SECOND twin found no matching container and was SILENTLY
/// CLOSED (data loss). Per F13 + the module doc this is a typed ambiguity —
/// [`ReingestError::AmbiguousEditTarget`] — never a silent pick, and the live
/// child is not closed (the whole fold rejects, nothing committed).
#[tokio::test]
async fn probe_dup_scope_target_first_twin_empty_fails_loud() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let mod_a_id = mod_a.core.id.clone();

    // Rewrite `mod a`'s region into an EMPTY `mod a` + a second `mod a` holding
    // the fn — two identically-qualified blocks in the changed span.
    let new_text = "mod a {}\n\nmod a {\n    fn m() -> i32 {\n        1\n    }\n}";
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), new_text);
    let post = std::fs::read(&path).unwrap();

    let err = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect_err("two identically-qualified `mod a` blocks are ambiguous — fail loud, never pick");
    assert!(
        matches!(
            err,
            hylla_gdd::ReingestError::AmbiguousEditTarget { count: 2, .. }
        ),
        "{err}"
    );
}

/// V5-round5 D1b (dup same-(kind,name) in-span, `fn m` in BOTH twins): the same
/// rewrite but with `fn m` in EACH `mod a` twin — the min_by silent-first-pick
/// would have refreshed `a::m` onto the first chain. Two blocks with identical
/// fully-qualified identity → [`ReingestError::AmbiguousEditTarget`], no silent
/// first-pick.
#[tokio::test]
async fn probe_dup_scope_target_both_twins_populated_fails_loud() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let mod_a_id = mod_a.core.id.clone();

    let new_text = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n\nmod a {\n    fn m() -> i32 {\n        2\n    }\n}";
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), new_text);
    let post = std::fs::read(&path).unwrap();

    let err = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect_err("identically-qualified twins, both populated — fail loud, never silent first-pick");
    assert!(
        matches!(
            err,
            hylla_gdd::ReingestError::AmbiguousEditTarget { count: 2, .. }
        ),
        "{err}"
    );
}

/// V5-round5 D2 (edit target deleted to empty): stored `mod a { fn m }`; the
/// coordinator deletes `mod a`'s whole region (new text `""`). The edited node
/// had NO delete detection and refreshed UNCONDITIONALLY, leaving `mod a` OPEN
/// at a zero-length span — a phantom node whose bytes no longer exist. The fix
/// CLOSES the edited node AND its contained child `m`, never a refresh-at-(0,0).
#[tokio::test]
async fn probe_edit_target_deleted_to_empty_closes_node_and_child() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let (mod_a_id, m_id) = (mod_a.core.id.clone(), m.core.id.clone());

    // Delete `mod a`'s whole region — the region becomes empty.
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), "");
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("deleted edit target folds — closes, never errors");

    let out_a = cs.nodes.iter().find(|n| n.core.id == mod_a_id).unwrap();
    assert!(
        !out_a.version.is_open(),
        "deleted edit target CLOSED, not left open at a zero-length span (got {:?})",
        out_a
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    assert_eq!(out_a.version.snapshot_end, Some(Snapshot::new(2)));
    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "contained child of the deleted target also CLOSES"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round7 D1 (COMMENT-ONLY region delete): stored `mod a { fn m }`; the
/// coordinator rewrites `mod a`'s whole region to a pure comment `// gone`. The
/// old textual empty/whitespace test did NOT classify a comment as a deletion,
/// so the `mod a` node REFRESHED onto the comment bytes (phantom open) while its
/// child `m` closed via ScopeLost — a duplicate corruption class of D2. The fix
/// anchors deletion on "no surviving parsed decl for the edited (kind,name)":
/// the comment emits no `mod a` block → the edited node AND its child CLOSE.
#[tokio::test]
async fn probe_comment_only_region_delete_closes_node_and_child() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let (mod_a_id, m_id) = (mod_a.core.id.clone(), m.core.id.clone());

    // Rewrite `mod a`'s whole region to a PURE COMMENT — non-empty,
    // non-whitespace bytes, yet no `mod a` declaration survives.
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), "// gone");
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("comment-only delete folds — closes, never errors");

    let out_a = cs.nodes.iter().find(|n| n.core.id == mod_a_id).unwrap();
    assert!(
        !out_a.version.is_open(),
        "mod a rewritten to a comment (no surviving decl) — CLOSED, not refreshed onto comment \
         bytes (got {:?})",
        out_a
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    assert_eq!(out_a.version.snapshot_end, Some(Snapshot::new(2)));
    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "child of the comment-deleted target also CLOSES"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round7 D2 (twin ambiguity with ZERO tracked children): stored `mod a`
/// with NO tracked contained child; the coordinator rewrites its region into two
/// identically-qualified `mod a { fn m }` twins. The empty-`contained`
/// early-return in `reingest_contained_group` skipped the ambiguity gate, so the
/// edited node silently refreshed across both twins. The hoisted classify runs
/// regardless of child count → [`ReingestError::AmbiguousEditTarget`].
#[tokio::test]
async fn probe_dup_scope_target_zero_children_fails_loud() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
    let mod_a = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "mod_item", "a", 0),
        "lib.rs/a",
    );
    let mod_a_id = mod_a.core.id.clone();

    // Two identically-qualified `mod a` twins — but the child `m` is NOT tracked
    // (only `mod a` is passed), so `contained` is empty.
    let new_text = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n\nmod a {\n    fn m() -> i32 {\n        2\n    }\n}";
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), new_text);
    let post = std::fs::read(&path).unwrap();

    let err = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect_err(
        "dup twins with zero tracked children must still fail loud, never silently refresh",
    );
    assert!(
        matches!(
            err,
            hylla_gdd::ReingestError::AmbiguousEditTarget { count: 2, .. }
        ),
        "{err}"
    );
}

/// V5-round7 D3 (KIND-CHANGE breaks identity): stored `mod a { fn m }`; the
/// coordinator rewrites `mod a`'s region to `fn a() {}` — same NAME, different
/// KIND. No `mod_item a` declaration survives, so the edited node's identity is
/// broken → CLOSE, never a mis-anchored refresh leaving kind=mod_item over fn
/// bytes. The child `m` (its scope gone) closes too.
#[tokio::test]
async fn probe_kind_change_closes_old_identity() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let (mod_a_id, m_id) = (mod_a.core.id.clone(), m.core.id.clone());

    // Rewrite `mod a` into `fn a` — same name, KIND changed (mod_item→function).
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), "fn a() {}");
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("kind-change folds — closes the broken identity");

    let out_a = cs.nodes.iter().find(|n| n.core.id == mod_a_id).unwrap();
    assert!(
        !out_a.version.is_open(),
        "mod a → fn a is a kind change (identity broken) — CLOSE, not refresh as mod_item over fn \
         bytes (got {:?})",
        out_a
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "child of the kind-changed scope closes"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
}

/// V5-round7 D3 (RENAME onto an existing tracked sibling): stored `mod a { fn m
/// }` with a disjoint tracked sibling `mod b {}`; the coordinator names `mod a`
/// as the edit target and rewrites ITS region to `mod b {}` — a rename colliding
/// with the sibling's name. No `mod a` declaration survives in the changed span
/// → the edited node CLOSES (identity broken), never left as `name=a` anchored
/// onto the new `mod b` bytes alongside the real `b` node. The disjoint sibling
/// `mod b` shifts + survives; the child `m` closes.
#[tokio::test]
async fn probe_rename_onto_existing_sibling_closes_old_identity() {
    const SRC: &str = "mod a {\n    fn m() -> i32 {\n        1\n    }\n}\n\nmod b {}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let blocks = blocks_of("lib.rs", SRC);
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
    let m = node_from_block(
        &artifact,
        &path,
        SRC,
        find_block(&blocks, "function_item", "m", 0),
        "lib.rs/a/m",
    );
    let (mod_a_id, mod_b_id, m_id) = (
        mod_a.core.id.clone(),
        mod_b.core.id.clone(),
        m.core.id.clone(),
    );

    // Edit target = mod a's OWN region (not the file) → rename to `mod b {}`.
    // The original `mod b` sits OUTSIDE the changed span, so it folds as a
    // disjoint sibling shift, never a re-parsed candidate for `mod a`.
    let edit = bage_edit(mod_a.core.locator.as_ref().unwrap(), "mod b {}");
    let post = std::fs::read(&path).unwrap();

    let cs = hylla_gdd::reingest_intersection_changeset(
        scope,
        &mod_a_id,
        &[mod_a, mod_b, m],
        &edit,
        &post,
        &hylla_ingest::parser::Attaching::shipped(),
        Snapshot::new(2),
    )
    .expect("rename-into-sibling folds");

    let out_a = cs.nodes.iter().find(|n| n.core.id == mod_a_id).unwrap();
    assert!(
        !out_a.version.is_open(),
        "renamed `mod a` (no `mod a` survivor) — CLOSE, never left as name=a over `mod b` bytes \
         (got {:?})",
        out_a
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
    );
    let out_b = cs.nodes.iter().find(|n| n.core.id == mod_b_id).unwrap();
    assert!(
        out_b.version.is_open(),
        "the real disjoint `mod b` survives"
    );
    let out_m = cs.nodes.iter().find(|n| n.core.id == m_id).unwrap();
    assert!(
        !out_m.version.is_open(),
        "child of the renamed scope closes"
    );
    assert_no_duplicate_open_spans(&cs.nodes);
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

/// Where the line holding byte `at` of `text` starts: an item starts at the
/// start of its line, indentation and the block above it included.
fn line_start(text: &str, at: usize) -> u64 {
    text[..at].rfind('\n').map_or(0, |i| i + 1) as u64
}
