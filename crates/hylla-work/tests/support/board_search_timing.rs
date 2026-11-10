//! Loopback timing observations, not a model-quality or authentication tier.
//! The observation budget belongs to this fixture, not to product policy.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::TryStreamExt;
use hylla_model::{EdgeQuery, NodeId, NodeQuery};
use hylla_test_support::fixture_server::{
    EmbeddingsCall, EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
};

use super::*;

const CARDS: usize = 30;
const PIECES: usize = CARDS * 5;
const BATCH_ITEMS: usize = 25;
const REQUEST_TIMEOUT_MS: u64 = 2_000;
const REPLY_DELAY: Duration = Duration::from_millis(60);
const OBSERVATION_BUDGET: Duration = Duration::from_millis(250);
const QUERY: &str = "timingfixture";

type Manifest = BTreeMap<NodeId, (String, MatchField, String)>;

async fn populate(work: &WorkGraph) -> Manifest {
    populate_cards(work, CARDS).await
}

async fn populate_cards(work: &WorkGraph, cards: usize) -> Manifest {
    let mut manifest = Manifest::new();
    for i in 0..cards {
        let key = format!("timing-{i:02}");
        let token = if i % 10 == 0 {
            QUERY
        } else {
            "unrelatedfixture"
        };
        let title = format!("card {i}");
        let body = format!("{token} body {i}");
        let c = card(work, &key, "backlog", &title, &body).await;
        assert_eq!(
            c.id,
            work.id_for(WorkNodeKind::Card, &key).expect("card id")
        );
        manifest.insert(
            c.id.clone(),
            (key.clone(), MatchField::Body, format!("{title}\n\n{body}")),
        );
        for (kind, suffix, field) in [
            (WorkNodeKind::Comment, "comment", MatchField::Comment),
            (WorkNodeKind::Outcome, "outcome", MatchField::Outcome),
        ] {
            let piece_key = format!("{key}-{suffix}");
            let text = format!("{token} {suffix} {i}");
            let n = note(work, kind, &piece_key, &c, &text).await;
            assert_eq!(n.id, work.id_for(kind, &piece_key).expect("piece id"));
            manifest.insert(n.id, (key.clone(), field, text));
        }
        let question_key = format!("{key}-question");
        let title = format!("question {i}");
        let body = format!("{token} question body {i}");
        let q = ask(work, &question_key, &c, &title, &body).await;
        assert_eq!(
            q.id,
            work.id_for(WorkNodeKind::Question, &question_key)
                .expect("question id")
        );
        manifest.insert(
            q.id.clone(),
            (
                key.clone(),
                MatchField::Question,
                format!("{title}\n\n{body}"),
            ),
        );
        let text = format!("{token} answer {i}");
        let answer = work.answer(&q, orch(), &text).await.expect("answer");
        manifest.insert(answer.id, (key, MatchField::Answer, text));
    }
    assert_eq!(manifest.len(), cards * 5, "five distinct pieces per card");
    manifest
}

async fn verify_manifest(work: &WorkGraph, manifest: &Manifest) {
    let rows: Vec<hylla_model::Node> = work
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("stored nodes");
    let ids: BTreeSet<_> = rows.iter().map(|n| n.core.id.clone()).collect();
    assert_eq!(ids.len(), rows.len(), "no duplicate open node identity");
    let links: Vec<hylla_model::Edge> = work
        .storage()
        .edges(EdgeQuery::default())
        .try_collect()
        .await
        .expect("stored edges");
    let mut counts = BTreeMap::new();
    for (id, (key, field, text)) in manifest {
        assert!(ids.contains(id), "missing row {id}");
        *counts.entry(*field).or_insert(0) += 1;
        let node = work.node(id).await.expect("stored piece");
        let stored = match &node.title {
            Some(title) => format!("{title}\n\n{}", node.body),
            None => node.body.clone(),
        };
        assert_eq!(&stored, text, "{id}");
        let (kind, target) = match field {
            MatchField::Body => continue,
            MatchField::Answer => (
                WorkEdgeKind::Answers,
                work.id_for(WorkNodeKind::Question, &format!("{key}-question"))
                    .expect("question id"),
            ),
            _ => (
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, key).expect("card id"),
            ),
        };
        assert!(
            links.iter().any(|e| e.from == *id
                && e.to == target
                && e.relation_kind.as_deref() == Some(kind.as_str())),
            "{id} must belong to {target} through {kind:?}"
        );
    }
    for field in [
        MatchField::Body,
        MatchField::Comment,
        MatchField::Question,
        MatchField::Answer,
        MatchField::Outcome,
    ] {
        assert_eq!(counts.get(&field), Some(&(manifest.len() / 5)), "{field:?}");
    }
}

fn model(base_url: &str) -> BoardEmbedder {
    let mut declared = cascade();
    declared.push(Layer::defaults(&format!(
        "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
         max_batch_items = {BATCH_ITEMS}\n[providers.fx]\nbase_url = \"{base_url}/v1\"\n\
         auth_mode = \"none\"\ntimeout_ms = {REQUEST_TIMEOUT_MS}\nconnect_timeout_ms = {REQUEST_TIMEOUT_MS}\n"
    )).expect("timing declaration"));
    BoardEmbedder::resolve(&declared, "embed_board").expect("production embedding route")
}

fn mixed() -> BoardSearch {
    search(Some(BoardQuery::Mixed {
        text: QUERY.to_owned(),
        weights: mixed_weights(1.0, 1.0),
    }))
}

fn keyword_pieces(manifest: &Manifest) -> BTreeSet<NodeId> {
    manifest
        .iter()
        .filter(|(_, (_, _, text))| text.split_whitespace().any(|t| t == QUERY))
        .map(|(id, _)| id.clone())
        .collect()
}

fn similarities(manifest: &Manifest) -> BTreeMap<NodeId, f64> {
    let query = bag_of_words_vector(QUERY, DIM as usize);
    manifest
        .iter()
        .map(|(id, (_, _, text))| {
            let vector = bag_of_words_vector(text, DIM as usize);
            let dot: f64 = query
                .iter()
                .zip(&vector)
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum();
            let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
            (id.clone(), dot / (norm(&query) * norm(&vector)))
        })
        .collect()
}

fn verify_page(page: &BoardSearchPage, manifest: &Manifest, keyword_only: bool) {
    verify_mode_page(page, manifest, true, !keyword_only);
}

fn verify_mode_page(
    page: &BoardSearchPage,
    manifest: &Manifest,
    keyword_enabled: bool,
    vector_enabled: bool,
) {
    let keyword_ids = keyword_pieces(manifest);
    let cards = manifest.len() / 5;
    assert_eq!(
        keyword_ids.len(),
        cards.div_ceil(10) * 5,
        "every tenth card has five keyword-positive pieces"
    );
    let scores = similarities(manifest);
    let mut best = BTreeMap::<&str, f64>::new();
    for (id, (key, _, _)) in manifest {
        let score = scores[id];
        best.entry(key)
            .and_modify(|s| *s = s.max(score))
            .or_insert(score);
    }
    let keyword_cards: BTreeSet<_> = keyword_ids
        .iter()
        .map(|id| manifest[id].0.as_str())
        .collect();
    let vector_cards: BTreeSet<_> = best
        .iter()
        .filter(|(_, score)| **score >= KEEP_ALL)
        .map(|(key, _)| *key)
        .collect();
    assert_eq!(vector_cards.len(), cards);
    assert!(
        vector_cards.difference(&keyword_cards).count() > 0,
        "meaning must include cards which keyword search cannot return"
    );
    let expected = match (keyword_enabled, vector_enabled) {
        (true, true) => keyword_cards.union(&vector_cards).copied().collect(),
        (true, false) => keyword_cards,
        (false, true) => vector_cards,
        (false, false) => unreachable!("measurement requires a search leg"),
    };
    assert_eq!(keys(page).into_iter().collect::<BTreeSet<_>>(), expected);
    assert_eq!(page.cards.len(), expected.len());
    assert_eq!(page.matched, expected.len());
    assert!(!page.truncated && page.next_cursor.is_none());
    assert!(page.report.not_embedded.is_empty());
    let mut actual_keyword = BTreeSet::new();
    for c in &page.cards {
        let mut vector_reasons = 0;
        for reason in &c.reasons {
            let (key, field, _) = manifest.get(&reason.node).expect("known piece identity");
            assert_eq!(key, &c.key, "piece belongs to its manifest card");
            assert_eq!(*field, reason.field);
            match reason.via {
                MatchVia::Keyword => {
                    assert!(
                        actual_keyword.insert(reason.node.clone()),
                        "duplicate keyword piece"
                    );
                }
                MatchVia::Vector => {
                    vector_reasons += 1;
                    assert!(vector_enabled);
                    assert!(
                        (scores[&reason.node] - best[c.key.as_str()]).abs() < 1e-5,
                        "vector reason must be one of the independently nearest pieces"
                    );
                    assert!((reason.score - scores[&reason.node]).abs() < 1e-5);
                }
            }
        }
        assert_eq!(vector_reasons, usize::from(vector_enabled));
    }
    let expected_keyword = if keyword_enabled {
        keyword_ids
    } else {
        BTreeSet::new()
    };
    assert_eq!(
        actual_keyword, expected_keyword,
        "exact keyword piece membership"
    );
}

fn verify_embedding_rows(dir: &tempfile::TempDir, manifest: &Manifest, populated: bool) {
    // A separate read-only connection observes durable rows, not the search's in-hand cache.
    let db = rusqlite::Connection::open_with_flags(
        dir.path().join("work.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("owned fixture database");
    let mut statement = db
        .prepare("SELECT node_id, facet, embedding, version_end FROM node_embeddings")
        .expect("embedding rows");
    let rows: Vec<(String, String, Vec<u8>, Option<i64>)> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("read durable embeddings")
        .collect::<Result<_, _>>()
        .expect("decode rows");
    if !populated {
        assert!(
            rows.is_empty(),
            "failed cold embedding must leave no durable cache"
        );
        return;
    }
    assert_eq!(rows.len(), manifest.len());
    let by_id: BTreeMap<_, _> = manifest
        .iter()
        .map(|(id, piece)| (id.as_str(), piece))
        .collect();
    let mut identities = BTreeSet::new();
    for (id, facet, bytes, end) in rows {
        assert!(
            identities.insert(id.clone()),
            "duplicate embedding identity"
        );
        let (_, _, text) = by_id
            .get(id.as_str())
            .expect("embedding belongs to a manifest piece, never the query");
        assert_eq!(facet, "content");
        assert_eq!(end, None, "embedding window remains open");
        assert_eq!(bytes.len(), DIM as usize * size_of::<f32>());
        let actual: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect();
        assert_eq!(
            actual,
            bag_of_words_vector(text, DIM as usize),
            "stored vector for {id}"
        );
    }
    assert_eq!(
        identities,
        manifest.keys().map(|id| id.as_str().to_owned()).collect()
    );
}

fn verify_calls(calls: &[EmbeddingsCall], manifest: &Manifest) {
    assert_eq!(calls.len(), 1 + manifest.len().div_ceil(BATCH_ITEMS));
    assert_eq!(calls.last().expect("query").inputs, vec![QUERY]);
    assert!(calls.iter().all(|c| c.model == FIXTURE_MODEL));
    let batches = &calls[..calls.len() - 1];
    assert!(batches.iter().all(|c| c.inputs.len() == BATCH_ITEMS));
    let sent: Vec<_> = batches
        .iter()
        .flat_map(|c| c.inputs.iter().cloned())
        .collect();
    let expected: BTreeSet<_> = manifest.values().map(|(_, _, text)| text.clone()).collect();
    assert_eq!(sent.len(), manifest.len());
    assert_eq!(
        sent.into_iter().collect::<BTreeSet<_>>(),
        expected,
        "every independently declared piece sent exactly once"
    );
}

#[derive(Clone, Copy, Debug)]
enum TimingMode {
    Keyword,
    Vector,
    Mixed,
}

impl TimingMode {
    fn query(self) -> BoardSearch {
        match self {
            Self::Keyword => search(keyword(QUERY)),
            Self::Vector => search(Some(BoardQuery::Vector(QUERY.to_owned()))),
            Self::Mixed => mixed(),
        }
    }

    fn verify(self, page: &BoardSearchPage, manifest: &Manifest) {
        verify_mode_page(
            page,
            manifest,
            !matches!(self, Self::Vector),
            !matches!(self, Self::Keyword),
        );
    }
}

#[derive(Default)]
struct TimingSamples {
    durations: Vec<Duration>,
    requests: Vec<usize>,
}

impl TimingSamples {
    fn record(&mut self, elapsed: Duration, requests: usize) {
        self.durations.push(elapsed);
        self.requests.push(requests);
    }

    fn report(&self, cards: usize, mode: TimingMode, state: &str, expected: usize) {
        assert_eq!(self.durations.len(), expected);
        assert_eq!(self.requests.len(), expected);
        let mut sorted = self.durations.clone();
        sorted.sort_unstable();
        let nearest_rank = |percent: usize| sorted[(percent * sorted.len()).div_ceil(100) - 1];
        eprintln!(
            "immediate-provider distribution: cards={cards} pieces={} mode={mode:?} state={state} sample_count={expected} nearest_rank_p50_ns={} nearest_rank_p95_ns={} max_ns={} raw_durations={:?} actual_requests_per_sample={:?} actual_total_requests={}",
            cards * 5,
            nearest_rank(50).as_nanos(),
            nearest_rank(95).as_nanos(),
            sorted.last().expect("samples").as_nanos(),
            self.durations,
            self.requests,
            self.requests.iter().sum::<usize>()
        );
    }
}

/// Immediate loopback replies isolate local pipeline cost, not remote model latency.
/// The unbounded lower-level search is measurement only, not deadline acceptance.
#[tokio::test]
#[ignore = "representative measurement: parent must queue twelve fresh SQLite fixtures explicitly"]
async fn immediate_provider_cold_and_warm_distributions_at_30_and_3000_cards() {
    const COLD_SAMPLES: usize = 3;
    const WARM_SAMPLES: usize = 20;
    const MODES: [TimingMode; 3] = [TimingMode::Keyword, TimingMode::Vector, TimingMode::Mixed];
    eprintln!(
        "immediate-provider limits: model={FIXTURE_MODEL} dim={DIM} threshold={KEEP_ALL} batch_items={BATCH_ITEMS} max_input_tokens=8192 max_batch_tokens=100000 request_timeout_ms={REQUEST_TIMEOUT_MS} connect_timeout_ms={REQUEST_TIMEOUT_MS}; synthetic deterministic bag-of-words loopback, no deliberate delay, no auth/paid/live/private provider; all timings exclude fixture setup, query construction, request-log reads and verification; warm modes share one unchanged fully embedded database per size; keyword warm precedes embedding; cold means fresh database/vector cache, not OS/process cache; not remote-provider latency, model quality, a reliable population-tail estimate, production deadline acceptance or a default recommendation"
    );
    for cards in [30_usize, 3_000] {
        let pieces = cards * 5;
        let mut cold_samples: [TimingSamples; 3] =
            std::array::from_fn(|_| TimingSamples::default());
        let mut warm_samples: [TimingSamples; 3] =
            std::array::from_fn(|_| TimingSamples::default());
        for cold_mode in [TimingMode::Vector, TimingMode::Mixed] {
            let mode_index = if matches!(cold_mode, TimingMode::Vector) {
                1
            } else {
                2
            };
            for sample in 0..COLD_SAMPLES {
                let dir = tempfile::tempdir().expect("fresh measurement database");
                let work = open(&dir).await;
                let manifest = populate_cards(&work, cards).await;
                assert_eq!(manifest.len(), pieces);
                verify_manifest(&work, &manifest).await;
                let (url, calls) = spawn_embeddings_server(|call| {
                    EmbeddingsReply::Vectors(
                        call.inputs
                            .iter()
                            .map(|text| bag_of_words_vector(text, DIM as usize))
                            .collect(),
                    )
                });
                let vectors = BoardVectors::open(&work, &cascade(), model(&url), KEEP_ALL)
                    .await
                    .expect("measurement vectors");
                verify_embedding_rows(&dir, &manifest, false);

                // Keyword does not mutate the cache, so its cold samples can share these fixtures.
                let keyword_query = TimingMode::Keyword.query();
                let start = Instant::now();
                let keyword_page = work
                    .search_board(&keyword_query, Some(&vectors))
                    .await
                    .expect("independent keyword control");
                let elapsed = start.elapsed();
                let requests = calls.lock().expect("request log").len();
                assert_eq!(requests, 0);
                if mode_index == 1 {
                    cold_samples[0].record(elapsed, requests);
                }
                verify_page(&keyword_page, &manifest, true);
                assert_eq!(keyword_page.report.embedded_now, 0);
                let negative_keys: BTreeSet<_> = (0..cards)
                    .filter(|i| i % 10 != 0)
                    .map(|i| format!("timing-{i:02}"))
                    .collect();
                assert!(
                    keyword_page
                        .cards
                        .iter()
                        .all(|c| !negative_keys.contains(&c.key))
                );
                let complement = work
                    .search_board(&search(keyword("unrelatedfixture")), Some(&vectors))
                    .await
                    .expect("keyword-negative cards have independent positive control");
                assert_eq!(
                    keys(&complement)
                        .into_iter()
                        .map(str::to_owned)
                        .collect::<BTreeSet<_>>(),
                    negative_keys
                );
                assert_eq!(complement.cards.len(), cards - cards.div_ceil(10));
                assert_eq!(complement.matched, complement.cards.len());
                assert!(!complement.truncated && complement.next_cursor.is_none());
                let absent = work
                    .search_board(&search(keyword("absentmeasurementtoken")), Some(&vectors))
                    .await
                    .expect("absent keyword control");
                assert!(absent.cards.is_empty());
                assert_eq!(absent.matched, 0);
                assert!(!absent.truncated && absent.next_cursor.is_none());
                assert!(calls.lock().expect("request log").is_empty());

                let shared_warm_fixture = mode_index == 1 && sample == 0;
                if shared_warm_fixture {
                    for _ in 0..WARM_SAMPLES {
                        let query = TimingMode::Keyword.query();
                        let before = calls.lock().expect("request log").len();
                        let start = Instant::now();
                        let page = work
                            .search_board(&query, Some(&vectors))
                            .await
                            .expect("warm keyword");
                        let elapsed = start.elapsed();
                        let requests = calls.lock().expect("request log").len() - before;
                        assert_eq!(requests, 0, "warm keyword must not use HTTP");
                        TimingMode::Keyword.verify(&page, &manifest);
                        assert_eq!(page.report.embedded_now, 0);
                        warm_samples[0].record(elapsed, requests);
                    }
                }
                verify_embedding_rows(&dir, &manifest, false);
                assert!(calls.lock().expect("request log").is_empty());
                let query = cold_mode.query();
                let start = Instant::now();
                let work = embedding_work(&work, &url, 8192, NonZeroUsize::new(BATCH_ITEMS)).await;
                work.prepare_board_embeddings()
                    .await
                    .expect("cold durable preparation");
                work.stop_board_write_embeddings()
                    .await
                    .expect("join cold preparation");
                let cold = work
                    .search_board(&query, Some(&vectors))
                    .await
                    .expect("cold measurement");
                let elapsed = start.elapsed();
                let requests = calls.lock().expect("request log").len();
                cold_mode.verify(&cold, &manifest);
                assert_eq!(cold.report.embedded_now, 0);
                assert_eq!(manifest.len(), pieces);
                verify_embedding_rows(&dir, &manifest, true);
                verify_calls(&calls.lock().expect("request log"), &manifest);
                cold_samples[mode_index].record(elapsed, requests);

                // Both vector modes read the same fully embedded, unchanged graph.
                if shared_warm_fixture {
                    for _ in 0..WARM_SAMPLES {
                        for (index, mode) in MODES.iter().copied().enumerate().skip(1) {
                            let query = mode.query();
                            let before = calls.lock().expect("request log").len();
                            let start = Instant::now();
                            let page = work
                                .search_board(&query, Some(&vectors))
                                .await
                                .expect("warm measurement");
                            let elapsed = start.elapsed();
                            let log = calls.lock().expect("request log");
                            let requests = log.len() - before;
                            assert_eq!(requests, 1);
                            let call = log.last().expect("warm query request");
                            assert_eq!(call.inputs, vec![QUERY]);
                            assert_eq!(call.model, FIXTURE_MODEL);
                            drop(log);
                            mode.verify(&page, &manifest);
                            assert_eq!(page.report.embedded_now, 0);
                            verify_embedding_rows(&dir, &manifest, true);
                            warm_samples[index].record(elapsed, requests);
                        }
                    }
                }
            }
        }
        for (index, mode) in MODES.iter().copied().enumerate() {
            cold_samples[index].report(cards, mode, "cold", COLD_SAMPLES);
            warm_samples[index].report(cards, mode, "warm", WARM_SAMPLES);
        }
    }
}

#[tokio::test]
async fn delayed_successful_batches_outlive_fixture_budget_then_mixed_is_query_only() {
    let dir = tempfile::tempdir().expect("fresh timing database");
    let work = open(&dir).await;
    let manifest = populate(&work).await;
    verify_manifest(&work, &manifest).await;
    let delays = Arc::new(Mutex::new(Vec::new()));
    let observed = delays.clone();
    let (url, calls) = spawn_embeddings_server(move |call| {
        let start = Instant::now();
        std::thread::sleep(REPLY_DELAY);
        observed.lock().expect("delay log").push(start.elapsed());
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|text| bag_of_words_vector(text, DIM as usize))
                .collect(),
        )
    });
    let vectors = BoardVectors::open(&work, &cascade(), model(&url), KEEP_ALL)
        .await
        .expect("vectors");

    let keyword = work
        .search_board(&search(keyword(QUERY)), Some(&vectors))
        .await
        .expect("keyword without HTTP");
    verify_page(&keyword, &manifest, true);
    verify_embedding_rows(&dir, &manifest, false);
    assert!(calls.lock().expect("request log").is_empty());

    // Preparation owns provider catch-up; search owns only the query.
    let start = Instant::now();
    let work = embedding_work(&work, &url, 8192, NonZeroUsize::new(BATCH_ITEMS)).await;
    work.prepare_board_embeddings()
        .await
        .expect("durable preparation");
    work.stop_board_write_embeddings()
        .await
        .expect("join preparation");
    let page = work
        .search_board(&mixed(), Some(&vectors))
        .await
        .expect("all requests succeed");
    let elapsed = start.elapsed();
    verify_page(&page, &manifest, false);
    verify_embedding_rows(&dir, &manifest, true);
    assert_eq!(page.report.embedded_now, 0);
    assert_eq!(manifest.len(), PIECES);
    verify_calls(&calls.lock().expect("request log"), &manifest);
    let durations = delays.lock().expect("delay log").clone();
    eprintln!(
        "timing characterization: cards={CARDS} pieces={PIECES} elapsed={elapsed:?} observation_budget={OBSERVATION_BUDGET:?} requests={} provider_delays={durations:?}",
        durations.len()
    );
    assert!(
        durations
            .iter()
            .all(|d| *d < Duration::from_millis(REQUEST_TIMEOUT_MS))
    );
    assert!(
        elapsed > OBSERVATION_BUDGET,
        "successful individual requests can exceed the fixture observation budget in aggregate"
    );

    let before = calls.lock().expect("request log").len();
    let warm = work
        .search_board(&mixed(), Some(&vectors))
        .await
        .expect("warm mixed");
    verify_page(&warm, &manifest, false);
    verify_embedding_rows(&dir, &manifest, true);
    assert_eq!(warm.report.embedded_now, 0);
    let log = calls.lock().expect("request log");
    assert_eq!(log.len(), before + 1);
    assert_eq!(log.last().expect("query request").inputs, vec![QUERY]);
}

#[tokio::test]
async fn failed_cold_batch_retries_all_pieces_then_mixed_becomes_query_only() {
    let dir = tempfile::tempdir().expect("fresh retry database");
    let work = open(&dir).await;
    let manifest = populate(&work).await;
    verify_manifest(&work, &manifest).await;
    let (url, calls) = spawn_embeddings_server(|call| {
        if call.call == 3 {
            EmbeddingsReply::Status(
                503,
                r#"{"error":{"message":"fixture one-shot failure"}}"#.to_owned(),
            )
        } else {
            EmbeddingsReply::Vectors(
                call.inputs
                    .iter()
                    .map(|text| bag_of_words_vector(text, DIM as usize))
                    .collect(),
            )
        }
    });
    let vectors = BoardVectors::open(&work, &cascade(), model(&url), KEEP_ALL)
        .await
        .expect("vectors");
    let work = embedding_work(&work, &url, 8192, NonZeroUsize::new(BATCH_ITEMS)).await;
    let error = work
        .prepare_board_embeddings()
        .await
        .expect_err("third request fails");
    assert!(
        matches!(error, hylla_work::BoardWriteEmbedFailure::Failed { .. }),
        "{error:?}"
    );
    work.stop_board_write_embeddings()
        .await
        .expect("join failed preparation");
    assert_eq!(calls.lock().expect("request log").len(), 3);
    verify_embedding_rows(&dir, &manifest, false);

    let work = embedding_work(&work, &url, 8192, NonZeroUsize::new(BATCH_ITEMS)).await;
    work.prepare_board_embeddings()
        .await
        .expect("retry durable preparation");
    work.stop_board_write_embeddings()
        .await
        .expect("join retry");
    let retry = work
        .search_board(&mixed(), Some(&vectors))
        .await
        .expect("query after retry");
    verify_embedding_rows(&dir, &manifest, true);
    verify_page(&retry, &manifest, false);
    assert_eq!(
        retry.report.embedded_now, 0,
        "durable retry completed before search"
    );
    {
        let log = calls.lock().expect("request log");
        verify_calls(&log[3..], &manifest);
        assert_eq!(
            log[1].inputs.len(),
            BATCH_ITEMS,
            "successful batch before failure"
        );
        assert_eq!(log[2].inputs.len(), BATCH_ITEMS, "failed batch");
    }
    let before = calls.lock().expect("request log").len();
    let warm = work
        .search_board(&mixed(), Some(&vectors))
        .await
        .expect("warm after retry");
    verify_page(&warm, &manifest, false);
    verify_embedding_rows(&dir, &manifest, true);
    assert_eq!(warm.report.embedded_now, 0);
    let log = calls.lock().expect("request log");
    assert_eq!(log.len(), before + 1);
    assert_eq!(log.last().expect("query request").inputs, vec![QUERY]);
    eprintln!(
        "retry characterization: cards={CARDS} pieces={PIECES} requests={} (failed=3 retry=7 warm=1)",
        log.len()
    );
}
