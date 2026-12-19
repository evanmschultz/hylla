//! The devserver answers a card end to end: the REAL devserver binary, started over a declared
//! data dir holding a run suspended at its gate, resumes that run on a `POST /card_answer`, its
//! agent reaching the real `hylla serve`, and returns each refusal at its own status. With no
//! declared data dir it refuses answers naming the key to declare.

#[path = "../../../hylla-cli/tests/support/card_run.rs"]
mod card_run;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use card_run::{
    ANSWER, Fixture, HOUR_MS, RUN_ID, Upstream, data_dir, racing_answer_landed,
    suspended_with_question,
};
use hylla_work::{Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkNodeKind};
use serde_json::{Value, json};

const RACED_RUN_ID: &str = "run-card-answer-raced";

/// The run fixture, its route naming the `hylla` binary by path: the devserver serves no MCP.
async fn declared() -> Fixture {
    Fixture::declare_over(HOUR_MS, Upstream::Named).await
}

/// Kills the devserver on scope exit; a leaked child holds the port and the stores.
struct ServerGuard(Child);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("loopback bind for port selection")
        .local_addr()
        .expect("bound listener has an address")
        .port()
}

/// One JSON POST, `(status, body)` out. `Connection: close` so the read ends on the server's EOF.
fn post(addr: SocketAddr, target: &str, body: &Value) -> (u16, Value) {
    let body = body.to_string();
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .expect("read timeout is settable");
    let req = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).expect("request writes");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("devserver responds");
    let text = String::from_utf8(raw).expect("utf8 response");
    let (head, body) = text.split_once("\r\n\r\n").expect("header/body split");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no status code in {head:?}"));
    let json = serde_json::from_str(body).unwrap_or_else(|e| panic!("body {body:?}: {e}"));
    (status, json)
}

/// Starts the devserver with a complete embedding declaration, over the data dir `data` when
/// one is given.
fn start_devserver(data: Option<&Path>) -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let mut command = crate::devserver_command();
    if let Some(data) = data {
        command.env("HYLLA_DATA_DIR", data);
    }
    command
        .env("HYLLA_FE_API_ADDR", addr.to_string())
        .env("HYLLA_MODELS__EMBED_CONTENT__MODEL", "fixture/embed")
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", "8")
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", "32768")
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env(
            "HYLLA_PROVIDERS__FIXTURE__BASE_URL",
            "http://127.0.0.1:1/v1",
        )
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .stdout(Stdio::null());
    let mut guard = ServerGuard(command.spawn().expect("devserver binary spawns"));
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(Some(st)) = guard.0.try_wait() {
            panic!("devserver exited before binding: {st}");
        }
        if TcpStream::connect(addr).is_ok() {
            return (guard, addr);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("devserver never bound {addr}");
}

/// The default recipient every devserver seeds into a fresh `settings.db`.
fn shipped_default() -> String {
    hylla_settings::shipped_board_recipients()
        .expect("shipped recipients")
        .default
        .remove(0)
}

fn answer(card: &str, question: &str, text: &str) -> Value {
    json!({"card_id": card, "question_id": question, "text": text, "to": [shipped_default()]})
}

mod real_program {
    use super::*;

    /// A devserver whose cascade declares no data dir has no run stores open, so an answer is
    /// refused 501 naming the declaration to add; nothing on the real data dir is opened.
    #[test]
    fn devserver_without_a_declared_data_dir_refuses_answers_naming_the_key() {
        let (_server, addr) = start_devserver(None);
        let (status, body) = post(
            addr,
            "/card_answer",
            &json!({"card_id": "c", "question_id": "q", "text": "t", "to": [shipped_default()]}),
        );
        assert_eq!(status, 501, "{body}");
        let message = body["error"].as_str().expect("typed body");
        assert!(
            message.contains("data_dir") && message.contains("HYLLA_DATA_DIR"),
            "{message}"
        );
    }

    /// The devserver refuses a card, a comment or an answer that names no one, or
    /// names someone nobody can pick, each 400 before anything is written; the
    /// error a refused pick carries is the person's own words. One that names a
    /// pickable recipient lands with exactly those names, and one with no
    /// recipients field at all (an older client) lands addressed as the composer
    /// addresses it untouched.
    #[tokio::test(flavor = "multi_thread")]
    async fn devserver_refuses_an_empty_or_unknown_recipient_and_defaults_a_missing_one() {
        let fixture = declared().await;
        let work = fixture.work().await;
        let author = || Author::new("orchestrator").expect("author");
        let card = work
            .create_card(
                NewCard {
                    key: "to-http".to_owned(),
                    author: author(),
                    title: "who gets it".to_owned(),
                    column: "todo".to_owned(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("board card");
        let mut questions = Vec::new();
        for key in ["q-to-http", "q-to-http-old"] {
            let question = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Question,
                        key: key.to_owned(),
                        author: author(),
                        body: "which?".to_owned(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .expect("a question on it");
            questions.push(question.id.to_string());
        }
        let card_id = card.id.to_string();
        drop(work);
        let (_server, addr) = start_devserver(Some(&data_dir(fixture.tmp.path())));
        // A column every settings.db declares from its first migration.
        let column = "backlog";

        let routes = |to: Option<Value>, tag: &str, question_id: &str| {
            let mut bodies = [
                (
                    "/card_create",
                    json!({"key": format!("new-card{tag}"), "title": "New", "column": column}),
                ),
                (
                    "/card_comment",
                    json!({"card_id": card_id, "key": format!("c-to{tag}"), "text": "see this"}),
                ),
                (
                    "/card_answer",
                    json!({"card_id": card_id, "question_id": question_id, "text": "this one"}),
                ),
            ];
            if let Some(to) = to {
                for (_, body) in &mut bodies {
                    body["to"] = to.clone();
                }
            }
            bodies
        };
        for (what, to, words) in [
            ("empty", json!([]), "Pick who gets this."),
            (
                "unknown",
                json!(["stranger"]),
                "No one here is called stranger. Pick from the list.",
            ),
        ] {
            for (route, body) in routes(Some(to), "", &questions[0]) {
                let (status, reply) = post(addr, route, &body);
                assert_eq!(status, 400, "{what} {route}: {reply}");
                let error = reply["error"].as_str().expect("typed body");
                assert_eq!(error, words, "{what} {route}");
            }
        }
        let work = fixture.work().await;
        assert!(
            work.nodes_of(WorkNodeKind::Comment)
                .await
                .expect("comments")
                .is_empty()
                && work
                    .nodes_of(WorkNodeKind::Answer)
                    .await
                    .expect("answers")
                    .is_empty()
                && work
                    .nodes_of(WorkNodeKind::Card)
                    .await
                    .expect("cards")
                    .len()
                    == 1,
            "a refused write landed"
        );

        let to = json!([shipped_default()]);
        for (route, body) in routes(Some(to), "", &questions[0]) {
            let (status, reply) = post(addr, route, &body);
            assert_eq!(status, 200, "{route}: {reply}");
        }
        for (route, body) in routes(None, "-old", &questions[1]) {
            let (status, reply) = post(addr, route, &body);
            assert_eq!(status, 200, "missing {route}: {reply}");
        }
        let mut landed: Vec<Vec<String>> = Vec::new();
        // Who wrote each, as the row holds it: this handle looks no id up.
        let mut writers: Vec<(String, Option<String>)> = Vec::new();
        for kind in [WorkNodeKind::Comment, WorkNodeKind::Answer] {
            for node in work.nodes_of(kind).await.expect("nodes") {
                writers.push((
                    node.author.as_str().to_owned(),
                    node.author.id().map(str::to_owned),
                ));
                landed.push(node.to);
            }
        }
        for key in ["new-card", "new-card-old"] {
            let made = work
                .node(&work.id_for(WorkNodeKind::Card, key).expect("id"))
                .await
                .expect("the new card");
            writers.push((
                made.author.as_str().to_owned(),
                made.author.id().map(str::to_owned),
            ));
            landed.push(made.to);
        }
        // Every write through the devserver's board, and every answer through its
        // answer runner, stores the person's own kept id.
        let person = fixture
            .settings()
            .await
            .setting_get(&format!(
                "{}{}",
                hylla_settings::BOARD_AUTHOR_KEY_PREFIX,
                hylla_work::DEVELOPER
            ))
            .await
            .expect("read")
            .expect("the person's id is kept")
            .value["uuid"]
            .as_str()
            .expect("an id")
            .to_owned();
        assert_eq!(
            writers,
            vec![(hylla_work::DEVELOPER.to_owned(), Some(person)); 6]
        );
        // Stored by the one name it currently goes by, through the shipped aliases.
        let current = hylla_settings::BoardNames::new(
            hylla_settings::shipped_board_aliases().expect("shipped aliases"),
            Vec::new(),
        )
        .current(&shipped_default())
        .to_owned();
        assert_eq!(landed, vec![vec![current]; 6]);
    }

    /// THE NAMED TEST. Over a declared data dir the devserver resumes the suspended run to
    /// completion (200), and refuses a blank answer 400, an unknown card or a question from another
    /// card 404, and a gate already answered, whether by an earlier request or a racer whose answer
    /// landed first, 409.
    #[tokio::test(flavor = "multi_thread")]
    async fn devserver_answer_on_a_suspended_run_completes_it_and_refusals_carry_their_status() {
        let fixture = declared().await;
        let (card, question) = suspended_with_question(&fixture, RUN_ID).await;
        let (raced_card, raced_question) = suspended_with_question(&fixture, RACED_RUN_ID).await;
        racing_answer_landed(&fixture, RACED_RUN_ID, &raced_question).await;

        // No lagom row and no policy file anywhere: the run's ceiling and floor resolve from
        // settings.db, the ceiling from its shipped definition.
        let (_server, addr) = start_devserver(Some(&data_dir(fixture.tmp.path())));

        let refusals = [
            ("blank", answer(&card, &question, "  "), 400),
            (
                "unknown card",
                answer("hylla.work@main/card/no-such-card", &question, ANSWER),
                404,
            ),
            (
                "question on another card",
                answer(&card, &raced_question, ANSWER),
                404,
            ),
            (
                "racer landed first",
                answer(&raced_card, &raced_question, ANSWER),
                409,
            ),
        ];
        for (name, body, want) in &refusals {
            let (status, body) = post(addr, "/card_answer", body);
            assert_eq!(status, *want, "{name}: {body}");
            assert!(body["error"].is_string(), "{name}: typed body {body}");
        }

        let (status, body) = post(addr, "/card_answer", &answer(&card, &question, ANSWER));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["run_id"], RUN_ID, "{body}");
        assert_eq!(body["run_status"], "completed", "{body}");

        let (status, body) = post(addr, "/card_answer", &answer(&card, &question, "again"));
        assert_eq!(status, 409, "a second answer to an answered gate: {body}");
    }

    /// A board card has no run, so the devserver takes its answer (200, no run named), and refuses a
    /// second answer 409, a blank one 400 and an unknown question 404.
    #[tokio::test(flavor = "multi_thread")]
    async fn devserver_answers_a_board_card_question() {
        let fixture = declared().await;
        let work = fixture.work().await;
        let author = || Author::new("orchestrator").expect("author");
        let card = work
            .create_card(
                NewCard {
                    key: "board-http".to_owned(),
                    author: author(),
                    title: "pick a name".to_owned(),
                    column: "todo".to_owned(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("board card");
        let question = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: "q-board-http".to_owned(),
                    author: author(),
                    body: "which name?".to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("a question on it");
        drop(work);
        let (card, question) = (card.id.as_str(), question.id.as_str());
        let (_server, addr) = start_devserver(Some(&data_dir(fixture.tmp.path())));

        let (status, body) = post(addr, "/card_answer", &answer(card, question, "   "));
        assert_eq!(status, 400, "blank: {body}");
        let (status, body) = post(
            addr,
            "/card_answer",
            &answer(card, "hylla.work@main/question/nope", ANSWER),
        );
        assert_eq!(status, 404, "unknown question: {body}");

        let (status, body) = post(addr, "/card_answer", &answer(card, question, ANSWER));
        assert_eq!(status, 200, "{body}");
        assert!(body["answer_id"].is_string(), "{body}");
        assert_eq!(
            (&body["run_id"], &body["step_key"], &body["run_status"]),
            (&Value::Null, &Value::Null, &Value::Null),
            "a board answer resumes no run: {body}"
        );

        let (status, body) = post(addr, "/card_answer", &answer(card, question, "again"));
        assert_eq!(status, 409, "a second answer: {body}");
        let message = body["error"].as_str().expect("typed body");
        assert!(message.contains("already answered"), "{message}");
    }
}
