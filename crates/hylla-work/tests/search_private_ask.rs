//! A card's automatic question keeps the card's title and text as they were
//! at ask time. Text written while the card sat in a private column is the
//! person's alone (DL-574 item 3), so an agent's board search must never find
//! it, count it or show it, even after the card leaves that column. Real
//! `work.db` and `settings.db`; the agent search is the one the MCP tool runs.
//! Vectors come from the loopback bag-of-words provider over the real HTTP
//! client, since the subject is which text is sent and ranked, not meaning.
//! Card search-question-text-from-private-ask-2026-11-06.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_test_support::fixture_server::{BagOfWordsServer, spawn_bag_of_words_embeddings_server};
use hylla_work::{
    Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchAnswer, BoardSearchRequest,
    BoardVectors, DeclaredColumns, MatchField, NewCard, NewQuestion, SearchMode, WorkGraph,
    WorkLimits, WorkNode, board_columns, search_board_as_declared, search_board_withholding,
};

/// Only in the card's private-era text, so a hit can come from nowhere else.
const PRIVATE_WORD: &str = "zyxquartzprivate";
/// Only in the card's current text, so the agent's search can be seen to hit.
const PUBLIC_WORD: &str = "zyxquartzpublic";
/// Only on a card that sits in the private column now.
const NOW_PRIVATE_WORD: &str = "zyxquartznowprivate";
/// Only in the answer to the automatic question.
const ANSWER_WORD: &str = "zyxquartzanswer";
/// Only in a question asked on the card by hand.
const EXPLICIT_WORD: &str = "zyxquartzexplicit";

const DIM: u32 = 16;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn person() -> Author {
    Author::new("orchestrator").expect("author")
}

fn keyword(word: &str) -> BoardSearchRequest {
    BoardSearchRequest {
        query: Some(word.to_owned()),
        mode: Some(SearchMode::Keyword),
        ..BoardSearchRequest::default()
    }
}

/// What an agent searches: the person's private columns withheld, read from
/// settings.db exactly as the MCP board search tool reads them.
async fn agent_search(work: &WorkGraph, settings: &SettingsDb, word: &str) -> BoardSearchAnswer {
    let withheld: BTreeSet<String> = board_columns(settings).await.expect("columns").private();
    search_board_withholding(
        work,
        Some(settings),
        Some(&cascade()),
        keyword(word),
        withheld,
    )
    .await
    .expect("agent search")
}

async fn person_search(work: &WorkGraph, settings: &SettingsDb, word: &str) -> BoardSearchAnswer {
    search_board_as_declared(work, Some(settings), Some(&cascade()), keyword(word))
        .await
        .expect("person search")
}

/// A board with a private `ideas` column.
struct Board {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
    columns: DeclaredColumns,
    limits: WorkLimits,
}

async fn board() -> Board {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db")
        .with_board_settings(&settings)
        .await
        .expect("board settings");
    settings
        .seed_default_board_search()
        .await
        .expect("board search setting");
    settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let columns = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    Board {
        _dir: dir,
        work,
        settings,
        columns,
        limits,
    }
}

impl Board {
    async fn card(&self, key: &str, column: &str, body: String) -> WorkNode {
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: person(),
                    title: "A plan".to_owned(),
                    column: column.to_owned(),
                    body,
                    to: Vec::new(),
                },
                &self.columns,
            )
            .await
            .expect("card")
    }

    /// A card asked about while private, then edited and sent to the
    /// backlog: its automatic question still stores the private-era words.
    /// Returns the card as moved and that question.
    async fn asked_while_private(&self) -> (WorkNode, WorkNode) {
        let card = self
            .card("secret", "ideas", format!("the {PRIVATE_WORD} idea"))
            .await;
        let question = self
            .work
            .ask_about_card(&card, person(), &self.limits, None)
            .await
            .expect("ask while private");
        let edited = self
            .work
            .revise(&card, person(), format!("the {PUBLIC_WORD} idea"))
            .await
            .expect("edit away the private word");
        let moved = self
            .work
            .move_card(&edited, person(), "backlog", &self.columns)
            .await
            .expect("move out of the private column");
        assert_eq!(moved.column.as_deref(), Some("backlog"));
        let current = format!("{:?} {}", moved.title, moved.body);
        assert!(
            !current.contains(PRIVATE_WORD),
            "the card's current text must not hold the private word, or a hit proves nothing"
        );
        (moved, question)
    }
}

/// The private word is nowhere in what the agent gets back: no card, no
/// match, no count, no text.
fn assert_never_seen(found: &BoardSearchAnswer, word: &str) {
    assert!(found.cards.is_empty(), "agent got a hit: {found:?}");
    assert_eq!(found.matched, 0, "agent got a match count: {found:?}");
    assert_eq!(
        found.filtered.keyword_hits_read, 0,
        "agent got a count of index hits on the word: {found:?}"
    );
    assert_eq!(
        found.filtered.metadata_only_hits, 0,
        "agent got a count of index hits on the word: {found:?}"
    );
    let shown = serde_json::to_string(found).expect("answer as json");
    assert!(
        !shown.contains(word),
        "the word is in a reason, snippet or title the agent sees: {shown}"
    );
}

#[tokio::test]
async fn an_agent_search_never_finds_words_a_question_kept_from_a_private_card() {
    let b = board().await;
    let (card, _) = b.asked_while_private().await;

    // Control: the person's search finds the private word, and only through
    // the stored question, so the leak this test guards against is real data.
    let seen = person_search(&b.work, &b.settings, PRIVATE_WORD).await;
    assert_eq!(seen.cards.len(), 1, "person: {seen:?}");
    assert_eq!(seen.cards[0].id, card.id);
    assert!(
        seen.cards[0]
            .reasons
            .iter()
            .all(|r| r.field == MatchField::Question),
        "the private word lives only in the question: {seen:?}"
    );

    // Control: the agent's search does hit this card, on its current text.
    let public = agent_search(&b.work, &b.settings, PUBLIC_WORD).await;
    assert_eq!(public.cards.len(), 1, "agent, current text: {public:?}");
    assert_eq!(public.cards[0].id, card.id);

    // The rule: the private-era text is nowhere in what the agent gets back.
    let found = agent_search(&b.work, &b.settings, PRIVATE_WORD).await;
    assert_never_seen(&found, PRIVATE_WORD);
}

#[tokio::test]
async fn a_word_on_a_card_private_now_is_not_even_counted_for_an_agent() {
    let b = board().await;
    let card = b
        .card("draft", "ideas", format!("the {NOW_PRIVATE_WORD} draft"))
        .await;
    b.work
        .ask_about_card(&card, person(), &b.limits, None)
        .await
        .expect("ask while private");

    // Control: the index does hold the word, so a zero below is the rule.
    let seen = person_search(&b.work, &b.settings, NOW_PRIVATE_WORD).await;
    assert_eq!(seen.cards.len(), 1, "person: {seen:?}");
    assert!(
        seen.filtered.keyword_hits_read >= 1,
        "person reads the index hits: {seen:?}"
    );

    let found = agent_search(&b.work, &b.settings, NOW_PRIVATE_WORD).await;
    assert_never_seen(&found, NOW_PRIVATE_WORD);
}

/// Only in the name of a file on a comment on a private card.
const FILE_WORD: &str = "zyxquartzfilename";
/// Only in the answer to a question asked by hand on a private card.
const PRIVATE_ANSWER_WORD: &str = "zyxquartzprivateanswer";

/// A file's name is searchable text. On a card in a private column it is the
/// person's alone, so an agent's search neither finds nor counts it.
#[tokio::test]
async fn a_file_name_on_a_private_card_is_not_even_counted_for_an_agent() {
    use hylla_work::{AttachPolicy, AttachmentFile, NewWorkNode, WorkEdgeKind, WorkNodeKind};

    let b = board().await;
    let card = b.card("filed", "ideas", "the plain draft".to_owned()).await;
    let said = b
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "filed-said".to_owned(),
                author: person(),
                body: "see the file".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    // Apart from the stores: nothing in Hylla's own data folder is attached.
    let outside = tempfile::tempdir().expect("files folder");
    let file = outside.path().join(format!("{FILE_WORD}.md"));
    std::fs::write(&file, b"line 1\n").expect("a file");
    let probed = AttachmentFile::probe(
        &file,
        None,
        &AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero")),
    )
    .expect("probe");
    b.work
        .attach(&said.id, person(), probed)
        .await
        .expect("attached");

    // Control: the index holds the name, and it is on this card.
    let seen = person_search(&b.work, &b.settings, FILE_WORD).await;
    assert_eq!(seen.cards.len(), 1, "person: {seen:?}");
    assert_eq!(seen.cards[0].id, card.id);
    assert!(
        seen.filtered.keyword_hits_read >= 1,
        "person reads the index hits: {seen:?}"
    );
    assert!(
        seen.cards[0]
            .reasons
            .iter()
            .all(|r| r.field == MatchField::Attachment),
        "the word lives only in the file's name: {seen:?}"
    );

    let found = agent_search(&b.work, &b.settings, FILE_WORD).await;
    assert_never_seen(&found, FILE_WORD);
}

/// An answer on a private card is the person's alone, like the question it
/// answers: an agent's search neither finds nor counts its words.
#[tokio::test]
async fn an_answer_on_a_private_card_is_not_even_counted_for_an_agent() {
    let b = board().await;
    let card = b.card("asked", "ideas", "the plain draft".to_owned()).await;
    let question = b
        .work
        .ask(
            &card.id,
            NewQuestion {
                key: "asked-by-hand".to_owned(),
                author: person(),
                title: "Which way".to_owned(),
                body: "which way now".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &b.limits,
            &[],
        )
        .await
        .expect("explicit question");
    b.work
        .answer(
            &question,
            person(),
            format!("{PRIVATE_ANSWER_WORD} is the way"),
        )
        .await
        .expect("answer");

    // Control: the index holds the answer, and it is on this card.
    let seen = person_search(&b.work, &b.settings, PRIVATE_ANSWER_WORD).await;
    assert_eq!(seen.cards.len(), 1, "person: {seen:?}");
    assert_eq!(seen.cards[0].id, card.id);
    assert!(
        seen.cards[0]
            .reasons
            .iter()
            .all(|r| r.field == MatchField::Answer),
        "the word lives only in the answer: {seen:?}"
    );

    let found = agent_search(&b.work, &b.settings, PRIVATE_ANSWER_WORD).await;
    assert_never_seen(&found, PRIVATE_ANSWER_WORD);
}

#[tokio::test]
async fn an_agent_search_still_finds_the_answer_to_an_automatic_question() {
    let b = board().await;
    let (card, question) = b.asked_while_private().await;
    let answer = b
        .work
        .answer(&question, person(), format!("{ANSWER_WORD} is the reply"))
        .await
        .expect("answer");

    let found = agent_search(&b.work, &b.settings, ANSWER_WORD).await;
    assert_eq!(found.cards.len(), 1, "agent, answer text: {found:?}");
    assert_eq!(found.cards[0].id, card.id);
    assert!(
        found.cards[0]
            .reasons
            .iter()
            .any(|r| r.field == MatchField::Answer && r.node == answer.id),
        "the answer itself matched: {found:?}"
    );

    // Answered, the question's stored words stay out of the agent's reach.
    let hidden = agent_search(&b.work, &b.settings, PRIVATE_WORD).await;
    assert_never_seen(&hidden, PRIVATE_WORD);
}

#[tokio::test]
async fn an_explicit_question_on_the_same_card_stays_searchable_for_an_agent() {
    let b = board().await;
    let (card, _) = b.asked_while_private().await;
    let explicit = b
        .work
        .ask(
            &card.id,
            NewQuestion {
                key: "by-hand".to_owned(),
                author: person(),
                title: "Which way".to_owned(),
                body: format!("is {EXPLICIT_WORD} the way"),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &b.limits,
            &[],
        )
        .await
        .expect("explicit question");

    let found = agent_search(&b.work, &b.settings, EXPLICIT_WORD).await;
    assert_eq!(found.cards.len(), 1, "agent, explicit question: {found:?}");
    assert_eq!(found.cards[0].id, card.id);
    assert!(
        found.cards[0]
            .reasons
            .iter()
            .any(|r| r.field == MatchField::Question && r.node == explicit.id),
        "the explicit question matched: {found:?}"
    );
}

/// The board model routed to `fixture`, through the one embedding route.
fn embedder(fixture: &BagOfWordsServer) -> BoardEmbedder {
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/fixture-bag-of-words\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("the declared route resolves: {}", e.explain()))
}

#[tokio::test]
async fn an_agent_vector_search_never_sends_or_ranks_an_automatic_question() {
    let b = board().await;
    let (card, question) = b.asked_while_private().await;
    // The provider refuses any request carrying the private word, so a
    // refusal count proves whether that text was ever sent to the model.
    let fixture: Arc<BagOfWordsServer> =
        spawn_bag_of_words_embeddings_server(DIM as usize, None, PRIVATE_WORD);
    let vectors = BoardVectors::open(&b.work, &cascade(), embedder(&fixture), -1.0)
        .await
        .expect("vectors");
    let withheld = board_columns(&b.settings).await.expect("columns").private();
    let query = || Some(BoardQuery::Vector("the idea plan".to_owned()));

    let agent = b
        .work
        .search_board(
            &BoardSearch {
                query: query(),
                withheld,
                agent: true,
                ..BoardSearch::default()
            },
            Some(&vectors),
        )
        .await
        .expect("agent vector search");
    assert_eq!(
        fixture.refused_sends.load(Ordering::SeqCst),
        0,
        "the question's stored words were sent to the model"
    );
    assert!(
        agent.cards.iter().any(|c| c.id == card.id),
        "the card still ranks on its own words: {agent:?}"
    );
    assert!(
        agent
            .cards
            .iter()
            .flat_map(|c| &c.reasons)
            .all(|r| r.node != question.id),
        "the question was ranked: {agent:?}"
    );
    assert!(
        !agent.report.not_embedded.contains(&question.id),
        "the question was named to the agent: {agent:?}"
    );
    let shown = serde_json::to_string(&agent).expect("page as json");
    assert!(!shown.contains(PRIVATE_WORD), "{shown}");

    // Control: the person's search does send the question's stored words.
    let seen = b
        .work
        .search_board(
            &BoardSearch {
                query: query(),
                ..BoardSearch::default()
            },
            Some(&vectors),
        )
        .await
        .expect("person vector search");
    assert!(
        fixture.refused_sends.load(Ordering::SeqCst) > 0,
        "the person's search sends the question: {seen:?}"
    );
    assert!(
        seen.report.not_embedded.contains(&question.id),
        "the person's search names the refused question: {seen:?}"
    );
}
