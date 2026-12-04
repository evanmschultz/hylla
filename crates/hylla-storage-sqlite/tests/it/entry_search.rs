//! The thread entries whose text holds typed words, across every card, on both
//! board-file formats: one row per entry, each with its card, no board-change
//! line, walks that join to the whole list, and what each format's index
//! holds. Real files; costs are the adapter's own read counters.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{BoardFormat, CasDriftCause, Storage, WorkEntryHit, WorkEntryWalk};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::create_compact_at;
use hylla_test_support::fixtures::make_node;

const FORMATS: [BoardFormat; 2] = [BoardFormat::Legacy, BoardFormat::Compact];

/// A board file of `format`, opened the way a board opens it.
async fn board(path: &Path, format: BoardFormat) -> SqliteStorage {
    if format == BoardFormat::Compact {
        create_compact_at(path).expect("compact file");
    }
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open store");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("declare contention");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    assert_eq!(store.board_format(), Some(format));
    store
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(segment).build()
}

/// A work row of `kind` named `name`, its stored JSON `content`.
fn row(kind: &str, name: &str, content: &serde_json::Value, at: Snapshot) -> Node {
    let mut node = make_node(&artifact(), &format!("{kind}/{name}"), at.value());
    node.core.kind = format!("work.{kind}").into();
    node.core.name = name.into();
    node.core.content = Some(content.to_string());
    node
}

fn card(name: &str, at: Snapshot) -> Node {
    row(
        "card",
        name,
        &serde_json::json!({"author": "writer", "title": format!("Card {name}"), "body": "", "column": "todo"}),
        at,
    )
}

/// An entry of `kind` by `author` saying `body`.
fn entry(kind: &str, name: &str, author: &str, body: &str, at: Snapshot) -> Node {
    row(
        kind,
        name,
        &serde_json::json!({"author": author, "body": body}),
        at,
    )
}

fn edge(from: &NodeId, relation: &str, to: &NodeId, at: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(relation.into()),
        scope: scope(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(at),
    }
}

/// Lands one batch one band above the high-water mark. Returns where.
async fn land(
    store: &SqliteStorage,
    build: impl Fn(Snapshot) -> (Vec<Node>, Vec<Edge>),
) -> Snapshot {
    const TRIES: usize = 200;
    for _ in 0..TRIES {
        let high = store.high_water(&scope()).await.expect("high water");
        let at = Snapshot::committed(high.band() + 1).expect("committed");
        let (nodes, edges) = build(at);
        let landed = store
            .apply_forward(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await;
        match landed {
            Err(SqliteError::CasDrift {
                cause: CasDriftCause::StaleSnapshot,
                ..
            }) => {}
            other => {
                other.expect("the batch lands");
                return at;
            }
        }
    }
    panic!("{TRIES} tries all refused as stale");
}

/// Card `a`, and on it a comment `c{n}` saying `body` for each body.
async fn comments(store: &SqliteStorage, bodies: &[&str]) {
    land(store, |at| (vec![card("a", at)], Vec::new())).await;
    for (n, body) in bodies.iter().enumerate() {
        let name = format!("c{n}");
        land(store, |at| {
            (
                vec![entry("comment", &name, "writer", body, at)],
                vec![edge(
                    &id(&format!("comment/{name}")),
                    "on",
                    &id("card/a"),
                    at,
                )],
            )
        })
        .await;
    }
}

/// One walk at the newest pin for the hits on the cards named in `offered`.
async fn walk(
    store: &SqliteStorage,
    whole: &[&str],
    prefix: Option<&str>,
    offered: &[&str],
    want: u32,
    skip: u64,
) -> WorkEntryWalk {
    let at = store.high_water(&scope()).await.expect("pin");
    let whole: Vec<String> = whole.iter().map(|w| (*w).to_owned()).collect();
    let offered: HashSet<NodeId> = offered.iter().map(|name| id(name)).collect();
    Storage::work_entry_hits(
        store,
        &scope(),
        &whole,
        prefix,
        at,
        Arc::new(offered),
        want,
        skip,
    )
    .await
    .expect("walk")
}

/// The `rows` hits on card `a` that follow the first `offset` index hits.
async fn hits(
    store: &SqliteStorage,
    whole: &[&str],
    prefix: Option<&str>,
    offset: u64,
    rows: u32,
) -> Vec<WorkEntryHit> {
    walk(store, whole, prefix, &["card/a"], rows, offset)
        .await
        .hits
}

fn on_a(name: &str) -> WorkEntryHit {
    WorkEntryHit {
        id: id(name),
        card: id("card/a"),
    }
}

#[tokio::test]
async fn a_rare_word_finds_its_one_entry_with_its_card() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(
            &store,
            &[
                "the plan is ready",
                "zymurgy is the rare word here",
                "more plan",
            ],
        )
        .await;
        let (rows, steps) = (
            store.reader_payload_row_count(),
            store.reader_vm_step_count(),
        );
        let found = hits(&store, &["zymurgy"], None, 0, 50).await;
        println!(
            "ENTRY_SEARCH {format:?} rare payload_rows={} vm_steps={}",
            store.reader_payload_row_count() - rows,
            store.reader_vm_step_count() - steps
        );
        assert_eq!(found, [on_a("comment/c1")], "{format:?}");
        assert_eq!(
            hits(&store, &[], Some("zym"), 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: a beginning"
        );
        assert_eq!(
            hits(&store, &["rare", "zymurgy"], None, 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: every word"
        );
        assert!(
            hits(&store, &["zymurgy", "plan"], None, 0, 50)
                .await
                .is_empty(),
            "{format:?}: no entry holds both"
        );
        assert!(
            hits(&store, &["qqnothing"], None, 0, 50).await.is_empty(),
            "{format:?}"
        );
        assert!(
            hits(&store, &[], None, 0, 50).await.is_empty(),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn an_answer_carries_the_card_of_its_question() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &[]).await;
        land(&store, |at| {
            let mut question = entry("question", "q", "writer", "which way", at);
            question.core.content = Some(
                serde_json::json!({"author": "writer", "title": "Which way", "body": "say"})
                    .to_string(),
            );
            (
                vec![question],
                vec![edge(&id("question/q"), "on", &id("card/a"), at)],
            )
        })
        .await;
        land(&store, |at| {
            (
                vec![entry("answer", "q", "writer", "the quokka way", at)],
                vec![edge(&id("answer/q"), "answers", &id("question/q"), at)],
            )
        })
        .await;
        assert_eq!(
            hits(&store, &["quokka"], None, 0, 50).await,
            [on_a("answer/q")],
            "{format:?}"
        );
        assert_eq!(
            hits(&store, &["which"], None, 0, 50).await,
            [on_a("question/q")],
            "{format:?}: a question's title is its text"
        );
        assert!(
            hits(&store, &["card"], None, 0, 50).await.is_empty(),
            "{format:?}: a card's own title is never an entry's"
        );
    }
}

#[tokio::test]
async fn a_board_change_line_is_never_a_hit() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &["a plain xylograph remark"]).await;
        land(&store, |at| {
            let change = row(
                "comment",
                "moved",
                &serde_json::json!({
                    "author": "writer",
                    "body": "moved the xylograph card",
                    "change": {"action": "moved", "from": "todo", "to": "doing"},
                }),
                at,
            );
            (
                vec![change],
                vec![edge(&id("comment/moved"), "on", &id("card/a"), at)],
            )
        })
        .await;
        assert_eq!(
            hits(&store, &["xylograph"], None, 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_word_held_only_by_metadata_is_a_hit_only_where_the_text_cannot_rule_it_out() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &[]).await;
        land(&store, |at| {
            (
                vec![
                    entry("comment", "m", "zebrawriter", "plain words", at),
                    entry("comment", "u", "zebrawriter", "plain wörds", at),
                ],
                vec![
                    edge(&id("comment/m"), "on", &id("card/a"), at),
                    edge(&id("comment/u"), "on", &id("card/a"), at),
                ],
            )
        })
        .await;
        let found = hits(&store, &["zebrawriter"], None, 0, 50).await;
        match format {
            // The Compact index holds the text alone.
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => assert!(found.is_empty(), "{found:?}"),
            // The Legacy index holds the stored JSON. A row whose own text is
            // plain ASCII and lacks the word is dropped in the statement; any
            // other is left for the caller's check of the text.
            BoardFormat::Legacy => assert_eq!(found, [on_a("comment/u")]),
        }
        for prefix in ["au", "bo"] {
            let found = hits(&store, &[], Some(prefix), 0, 50).await;
            match format {
                BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
                BoardFormat::Compact => assert!(found.is_empty(), "{prefix}: {found:?}"),
                BoardFormat::Legacy => {
                    assert_eq!(found, [on_a("comment/u")], "{prefix}: a stored key alone");
                }
            }
        }
    }
}

/// A word whose own text is not plain ASCII is still a hit: SQLite folds the
/// case of ASCII letters only, so the statement leaves such a row to the
/// caller's check.
#[tokio::test]
async fn a_word_in_text_beyond_ascii_is_a_hit() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &["the ÉLAN plan", "die Straße plan"]).await;
        assert_eq!(
            hits(&store, &["elan"], None, 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}: an accented capital"
        );
        assert_eq!(
            hits(&store, &[], Some("éla"), 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}: an accented beginning"
        );
        assert_eq!(
            hits(&store, &["straße"], None, 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: a word beyond ASCII"
        );
    }
}

/// A word holding a mark that stored JSON escapes is still a hit: the Legacy
/// statement never looks for it in the row's JSON, where it is written
/// otherwise. A word in capitals is looked for in lower case.
#[tokio::test]
async fn a_word_with_a_mark_json_escapes_is_a_hit() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &["we say\"cheese here", "a back\\slash here"]).await;
        assert_eq!(
            hits(&store, &["say\"cheese"], None, 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}: a double quote"
        );
        assert_eq!(
            hits(&store, &["back\\slash"], None, 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: a backslash"
        );
        assert_eq!(
            hits(&store, &["CHEESE"], None, 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}: capitals"
        );
    }
}

/// A word that begins a later line is a hit on both formats, after a line
/// break, a tab, and a carriage return with a line feed; every word asked must
/// still be held.
#[tokio::test]
async fn a_word_at_the_start_of_a_later_line_is_a_hit() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(
            &store,
            &[
                "Done.\nPlan ready",
                "Done.\n\tplan indented",
                "Done.\r\nplan with a carriage return",
                "Done.\nPlan later",
            ],
        )
        .await;
        let mut whole = hits(&store, &["plan"], None, 0, 50).await;
        whole.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        let every: Vec<WorkEntryHit> = (0..4).map(|n| on_a(&format!("comment/c{n}"))).collect();
        assert_eq!(whole, every, "{format:?}: whole");
        let mut begun = hits(&store, &[], Some("pla"), 0, 50).await;
        begun.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        assert_eq!(begun, every, "{format:?}: a beginning");
        assert_eq!(
            hits(&store, &["ready"], Some("pla"), 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}: every word"
        );
        assert_eq!(
            hits(&store, &["plan", "indented"], None, 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: every word, after a tab"
        );
    }
}

/// A beginning whose form with an `n` or a `t` in front is a common word: on
/// the old format the index finds `that` for `hat` and `the` for `he`. The
/// statement keeps only the row that holds the word at a word's start, so a
/// walk finds that one hit and none of the others.
#[tokio::test]
async fn a_beginning_inside_a_common_word_finds_only_its_true_hit() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        let mut bodies = vec!["and that is that"; 20];
        bodies.extend(["the plan, then the rest"; 20]);
        bodies.push("Done.\nhatch opens");
        bodies.push("we say hello");
        comments(&store, &bodies).await;
        assert_eq!(
            hits(&store, &[], Some("hat"), 0, 50).await,
            [on_a("comment/c40")],
            "{format:?}: hat"
        );
        assert_eq!(
            hits(&store, &[], Some("he"), 0, 50).await,
            [on_a("comment/c41")],
            "{format:?}: he"
        );
        assert_eq!(
            hits(&store, &["hatch"], None, 0, 50).await,
            [on_a("comment/c40")],
            "{format:?}: hatch, whole"
        );
    }
}

/// Every way the caller's check can start a word, at the start of a title, at
/// the start of a body, and after each mark below in either, is a hit on both
/// formats: the statement is never stricter than the check. The check splits
/// text on every character that is not a letter or a digit; stored JSON
/// writes some of those as an escape that ends in a letter or a digit.
///
/// The Legacy index asks for a word with an `n` or a `t` in front only, so it
/// never names a word right after a lone `\r`, `\b`, `\f` or `\u00XX` escape;
/// those marks are asked of the Compact file alone here, and the own-text
/// clause's unit test shows the statement keeps them.
#[tokio::test]
async fn a_word_after_any_mark_is_a_hit() {
    let mut marks: Vec<String> = (0x20u8..0x7f)
        .filter(|b| !b.is_ascii_alphanumeric())
        .map(|b| char::from(b).to_string())
        .collect();
    assert_eq!(marks.len(), 33, "space and the 32 ASCII marks");
    for mark in ["\n", "\t", "\r\n", "\u{7f}", "\n\t"] {
        marks.push(mark.to_owned());
    }
    let unnamed_by_legacy = ["\r", "\u{8}", "\u{c}", "\u{1}", "\u{1f}"];
    for format in FORMATS {
        let mut marks = marks.clone();
        if format == BoardFormat::Compact {
            marks.extend(unnamed_by_legacy.map(str::to_owned));
        }
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &[]).await;
        let mut texts: Vec<(Option<String>, String)> = vec![
            (Some("hello there".to_owned()), "body".to_owned()),
            (None, "hello there".to_owned()),
            (Some("Title".to_owned()), "hello there".to_owned()),
        ];
        for mark in &marks {
            texts.push((None, format!("x{mark}hello")));
            texts.push((None, format!("{mark}hello")));
            texts.push((Some(format!("x{mark}hello")), String::new()));
            texts.push((Some(format!("{mark}Hello")), "x".to_owned()));
        }
        land(&store, |at| {
            let mut nodes = Vec::new();
            let mut edges = Vec::new();
            for (n, (title, body)) in texts.iter().enumerate() {
                let name = format!("m{n}");
                let content = match title {
                    Some(title) => {
                        serde_json::json!({"author": "writer", "title": title, "body": body})
                    }
                    None => serde_json::json!({"author": "writer", "body": body}),
                };
                nodes.push(row("question", &name, &content, at));
                edges.push(edge(
                    &id(&format!("question/{name}")),
                    "on",
                    &id("card/a"),
                    at,
                ));
            }
            (nodes, edges)
        })
        .await;
        let all = u32::try_from(texts.len()).expect("few");
        let mut missed = Vec::new();
        for (whole, prefix) in [(&["hello"][..], None), (&[][..], Some("he"))] {
            let mut found: Vec<String> = hits(&store, whole, prefix, 0, all + 1)
                .await
                .into_iter()
                .map(|hit| hit.id.as_str().to_owned())
                .collect();
            found.sort();
            for (n, text) in texts.iter().enumerate() {
                let want = id(&format!("question/m{n}")).as_str().to_owned();
                if found.binary_search(&want).is_err() {
                    missed.push((whole, prefix, text));
                }
            }
        }
        assert!(missed.is_empty(), "{format:?}: no hit for {missed:?}");
    }
}

/// A word right after a line break or a control character is a hit, and a
/// word inside a longer one is not: in stored JSON the first follows an
/// escape that ends in a letter or a digit, the second only a letter.
#[tokio::test]
async fn a_word_right_after_an_escape_is_a_hit_but_not_inside_a_word() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(
            &store,
            &[
                "Done.\nhello",
                "Done.\n\thello",
                "the other",
                "nhello thello",
            ],
        )
        .await;
        let mut found = hits(&store, &[], Some("he"), 0, 50).await;
        found.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        assert_eq!(
            found,
            [on_a("comment/c0"), on_a("comment/c1")],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn walks_join_to_the_whole_list_in_rank_order() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        let bodies: Vec<String> = (0..7)
            .map(|n| format!("ocelot {}", "filler ".repeat(n)))
            .collect();
        let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
        comments(&store, &bodies).await;
        let whole = hits(&store, &["ocelot"], None, 0, 50).await;
        assert_eq!(whole.len(), 7, "{format:?}");
        let mut joined = Vec::new();
        let mut sizes = Vec::new();
        let mut skip = 0;
        loop {
            let part = walk(&store, &["ocelot"], None, &["card/a"], 3, skip).await;
            sizes.push((part.hits.len(), part.walked, part.ended));
            skip += part.walked;
            joined.extend(part.hits);
            if part.ended {
                break;
            }
        }
        // A walk that stops because it holds enough has not seen the end,
        // even when the hit it stopped on was the last.
        assert_eq!(
            sizes,
            [(3, 3, false), (3, 3, false), (1, 1, true)],
            "{format:?}"
        );
        assert_eq!(joined, whole, "{format:?}");
        let full = walk(&store, &["ocelot"], None, &["card/a"], 7, 0).await;
        assert_eq!(
            (full.hits.len(), full.walked, full.ended),
            (7, 7, false),
            "{format:?}: enough kept on the last hit is not the end"
        );
        let after = walk(&store, &["ocelot"], None, &["card/a"], 1, 7).await;
        assert_eq!(
            (after.hits.len(), after.walked, after.ended),
            (0, 0, true),
            "{format:?}: nothing follows the last hit"
        );
        assert_eq!(
            whole.first(),
            Some(&on_a("comment/c0")),
            "{format:?}: the shortest text ranks first"
        );
    }
}

/// Card `a` and card `b` hold the word turn about. A walk for `b` alone
/// passes `a`'s hits, counts them as walked, and joins to `b`'s hits in the
/// rank order of the whole list.
#[tokio::test]
async fn a_walk_for_one_card_passes_the_hits_on_the_others_and_counts_them() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        land(&store, |at| {
            (vec![card("a", at), card("b", at)], Vec::new())
        })
        .await;
        for n in 0..8 {
            let name = format!("c{n}");
            let on = if n % 2 == 0 { "card/a" } else { "card/b" };
            let body = format!("ocelot {}", "filler ".repeat(n));
            land(&store, |at| {
                (
                    vec![entry("comment", &name, "writer", &body, at)],
                    vec![edge(&id(&format!("comment/{name}")), "on", &id(on), at)],
                )
            })
            .await;
        }
        let both = walk(&store, &["ocelot"], None, &["card/a", "card/b"], 50, 0).await;
        assert_eq!(
            (both.hits.len(), both.walked, both.ended),
            (8, 8, true),
            "{format:?}"
        );
        let on_b: Vec<WorkEntryHit> = both
            .hits
            .iter()
            .filter(|hit| hit.card == id("card/b"))
            .cloned()
            .collect();
        assert_eq!(on_b.len(), 4, "{format:?}");

        // The shortest text ranks first and it is on `a`, so two hits on `b`
        // lie four hits deep.
        let first = walk(&store, &["ocelot"], None, &["card/b"], 2, 0).await;
        assert_eq!(first.hits, on_b[..2], "{format:?}");
        assert_eq!(
            (first.walked, first.ended),
            (4, false),
            "{format:?}: the hits passed on `a` are walked too"
        );
        let rest = walk(&store, &["ocelot"], None, &["card/b"], 50, first.walked).await;
        assert_eq!(rest.hits, on_b[2..], "{format:?}: no hit twice, none lost");
        assert_eq!((rest.walked, rest.ended), (4, true), "{format:?}");

        let none = walk(&store, &["ocelot"], None, &[], 50, 0).await;
        assert_eq!(
            (none.hits.len(), none.walked, none.ended),
            (0, 8, true),
            "{format:?}: no card offered keeps nothing and still walks to the end"
        );
    }
}

/// More than a thousand hits: one walk names them all, losing none and
/// repeating none, and a walk told to skip most of them starts where it was
/// told.
#[tokio::test]
async fn a_long_walk_names_every_hit_once_and_a_deep_skip_starts_where_told() {
    const HITS: usize = 1_100;
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        land(&store, |at| (vec![card("a", at)], Vec::new())).await;
        land(&store, |at| {
            let names: Vec<String> = (0..HITS).map(|n| format!("c{n}")).collect();
            (
                names
                    .iter()
                    .map(|name| entry("comment", name, "writer", "ocelot", at))
                    .collect(),
                names
                    .iter()
                    .map(|name| edge(&id(&format!("comment/{name}")), "on", &id("card/a"), at))
                    .collect(),
            )
        })
        .await;
        let whole = walk(&store, &["ocelot"], None, &["card/a"], u32::MAX, 0).await;
        assert_eq!(
            (whole.hits.len(), whole.walked, whole.ended),
            (HITS, HITS as u64, true),
            "{format:?}"
        );
        let ids: HashSet<&NodeId> = whole.hits.iter().map(|hit| &hit.id).collect();
        assert_eq!(ids.len(), HITS, "{format:?}: no hit twice");

        let near = walk(&store, &["ocelot"], None, &["card/a"], 1_080, 10).await;
        assert_eq!(
            near.hits,
            whole.hits[10..1_090],
            "{format:?}: a long walk after a short skip"
        );
        assert_eq!((near.walked, near.ended), (1_080, false), "{format:?}");
        let past = walk(&store, &["ocelot"], None, &["card/a"], 100, 1_050).await;
        assert_eq!(past.hits, whole.hits[1_050..], "{format:?}: a deep skip");
        assert_eq!((past.walked, past.ended), (50, true), "{format:?}");

        let none = walk(&store, &["ocelot"], None, &[], 1, 0).await;
        assert_eq!(
            (none.hits.len(), none.walked, none.ended),
            (0, HITS as u64, true),
            "{format:?}: a walk that keeps nothing still ends"
        );
    }
}

#[tokio::test]
async fn a_hit_whose_card_tie_is_gone_is_walked_and_never_kept() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &["the pangolin stays"]).await;
        let tie = edge(&id("comment/c0"), "on", &id("card/a"), Snapshot::new(0));
        let opened = store.edges(hylla_model::EdgeQuery {
            scope: Some(scope()),
            from: Some(id("comment/c0")),
            ..hylla_model::EdgeQuery::default()
        });
        let opened: Vec<Edge> = futures::TryStreamExt::try_collect(opened)
            .await
            .expect("edges");
        assert_eq!(opened.len(), 1, "{format:?}");
        let start = opened[0].version.snapshot_start;
        land(&store, |at| {
            let mut closed = tie.clone();
            closed.version = SnapshotWindow {
                snapshot_start: start,
                snapshot_end: Some(at),
            };
            (Vec::new(), vec![closed])
        })
        .await;
        let found = walk(&store, &["pangolin"], None, &["card/a"], 50, 0).await;
        assert_eq!(
            (found.hits.as_slice(), found.walked, found.ended),
            (&[][..], 1, true),
            "{format:?}: a hit on no card is on no offered card"
        );
    }
}
