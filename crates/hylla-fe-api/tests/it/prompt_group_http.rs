//! The prompt registry is only group-scoped if the TRANSPORT carries the group.
//!
//! Two groups holding different bodies for the SAME node type and action are
//! the oracle: a shim that drops the group compiles, answers 200, and silently
//! serves one group's body to the other. A single-group test cannot see that,
//! so every case here drives the REAL devserver binary over a bound loopback
//! socket against that process's own isolated settings db.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The one `(node_type, action)` every case reuses: the group is the ONLY axis
/// under test, so holding the rest of the key fixed is what makes a
/// group-blind lookup observable.
const NODE_TYPE: &str = "code.fn";
const ACTION: &str = "summarize";
const GROUP_A: &str = "math-books";
const GROUP_B: &str = "chem-epub";
const BODY_A: &str = "grounded summary for a mathematics corpus";
const BODY_B: &str = "grounded summary for a chemistry corpus";

/// Kills the devserver on scope exit; a leaked child holds the port and the
/// next run reads as a bind failure rather than the real defect.
struct ServerGuard(Child);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.0.wait();
    }
}

/// A port the OS just confirmed free. Binding then dropping leaves a small race,
/// which is why the caller still waits for the child to answer.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("loopback bind for port selection")
        .local_addr()
        .expect("bound listener has an address")
        .port()
}

/// One request, one connection; status code and body out. `Connection: close`
/// so the read terminates on the server's own EOF without parsing a length.
fn request(addr: SocketAddr, method: &str, target: &str, body: Option<&str>) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout is settable");
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(b) = body {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    stream
        .write_all(req.as_bytes())
        .expect("request writes to an open socket");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .expect("devserver responds and closes");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let line = text.lines().next().unwrap_or_default().to_owned();
    let status: u16 = line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no status code in response line {line:?}"));
    let payload = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_owned())
        .unwrap_or_default();
    (status, payload)
}

/// Starts the real `devserver` bin on a free loopback port with a COMPLETE
/// embedding declaration — Hylla ships no default route, so an incomplete one is
/// a refusal to start, not a fallback. No `--settings-db`, so the process opens
/// its own in-memory settings db and cannot observe another test's rows. The two
/// components every case writes into are created over the wire first: a body
/// is written only into a component that exists.
fn start_devserver() -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let child = crate::devserver_command()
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
        .stdout(Stdio::null())
        .spawn()
        .expect("devserver binary spawns");
    let mut guard = ServerGuard(child);

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(Some(st)) = guard.0.try_wait() {
            panic!("devserver exited before binding: {st}");
        }
        if TcpStream::connect(addr).is_ok() {
            for group in [GROUP_A, GROUP_B] {
                let (status, body) = create_group(addr, group);
                assert_eq!(status, 204, "POST /prompt_group for {group} failed: {body}");
            }
            return (guard, addr);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("devserver never bound {addr}");
}

/// `POST /prompt_group` for one described component.
fn create_group(addr: SocketAddr, group: &str) -> (u16, String) {
    let payload = serde_json::json!({"name": group, "description": "Probe prompts."}).to_string();
    request(addr, "POST", "/prompt_group", Some(&payload))
}

/// `POST /prompt` for one group; asserts the write itself succeeded so a later
/// read failure cannot be blamed on a write that never landed.
fn write_template(addr: SocketAddr, group: &str, template: &str) {
    let payload = serde_json::json!({
        "prompt_group": group,
        "node_type": NODE_TYPE,
        "action": ACTION,
        "template": template,
    })
    .to_string();
    let (status, body) = request(addr, "POST", "/prompt", Some(&payload));
    assert_eq!(status, 204, "POST /prompt for {group} failed: {body}");
}

/// `GET /prompt_template` for one group, as a status + parsed-body pair.
fn read_template(addr: SocketAddr, group: &str) -> (u16, String) {
    let target =
        format!("/prompt_template?prompt_group={group}&node_type={NODE_TYPE}&action={ACTION}");
    request(addr, "GET", &target, None)
}

/// A `String` field of a JSON object, or a panic naming what was actually there.
fn field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("expected string field {key:?} in {v}"))
        .to_owned()
}

mod real_program {
    use super::*;

    /// THE ORACLE. Two groups, same `(node_type, action)`, different bodies: each
    /// read returns ITS OWN body. A lookup that drops the group returns the other
    /// group's body and fails here, which a single-group round-trip could not see.
    #[test]
    fn two_groups_hold_different_bodies_for_one_node_type_and_action() {
        let (_server, addr) = start_devserver();
        write_template(addr, GROUP_A, BODY_A);
        write_template(addr, GROUP_B, BODY_B);

        for (group, want, other) in [(GROUP_A, BODY_A, BODY_B), (GROUP_B, BODY_B, BODY_A)] {
            let (status, body) = read_template(addr, group);
            assert_eq!(status, 200, "GET for {group} failed: {body}");
            let row: Value =
                serde_json::from_str(&body).expect("single-template read returns JSON");
            assert_eq!(field(&row, "template"), want, "{group} served a wrong body");
            assert_ne!(field(&row, "template"), other, "{group} served {other:?}");
            assert_eq!(field(&row, "prompt_group"), group);
            assert_eq!(field(&row, "node_type"), NODE_TYPE);
            assert_eq!(field(&row, "action"), ACTION);
        }
    }

    /// A delete is scoped to ONE group. The surviving row is READ BACK rather than
    /// merely counted, so a delete that removes both — or reports 204 while
    /// removing nothing — is separated from a correct one.
    #[test]
    fn deleting_one_group_leaves_the_sibling_group_readable() {
        let (_server, addr) = start_devserver();
        write_template(addr, GROUP_A, BODY_A);
        write_template(addr, GROUP_B, BODY_B);

        let target =
            format!("/prompt?prompt_group={GROUP_A}&node_type={NODE_TYPE}&action={ACTION}");
        let (status, body) = request(addr, "DELETE", &target, None);
        assert_eq!(status, 204, "DELETE for {GROUP_A} failed: {body}");

        let (gone_status, gone_body) = read_template(addr, GROUP_A);
        assert_eq!(
            gone_status, 404,
            "the deleted group must be gone, got {gone_body}"
        );

        let (kept_status, kept_body) = read_template(addr, GROUP_B);
        assert_eq!(
            kept_status, 200,
            "deleting {GROUP_A} removed {GROUP_B}: {kept_body}"
        );
        let row: Value = serde_json::from_str(&kept_body).expect("surviving read returns JSON");
        assert_eq!(field(&row, "template"), BODY_B);
        assert_eq!(field(&row, "prompt_group"), GROUP_B);
    }

    /// Every listed row reports the group it is STORED under, checked by RANGING
    /// over whatever the surface returns rather than by naming groups: each row's
    /// reported group is used as the scope of a second list, and the row must
    /// reappear there. A row carrying a wrong or invented group vanishes from its
    /// own scope and fails.
    ///
    /// COVERAGE LIMIT: it cannot see a group no row uses, and it says nothing about
    /// group NAMING rules, which are storage-side.
    #[test]
    fn every_listed_row_reports_its_own_group() {
        let (_server, addr) = start_devserver();
        write_template(addr, GROUP_A, BODY_A);
        write_template(addr, GROUP_B, BODY_B);

        let (status, body) = request(addr, "GET", "/prompt", None);
        assert_eq!(status, 200, "GET /prompt failed: {body}");
        let rows: Vec<Value> = serde_json::from_str(&body).expect("list returns a JSON array");
        assert!(
            !rows.is_empty(),
            "the ranging check needs rows to range over"
        );

        for row in &rows {
            let group = field(row, "prompt_group");
            assert!(!group.is_empty(), "a listed row reported a blank group");
            let scoped_target = format!("/prompt?prompt_group={group}");
            let (scoped_status, scoped_body) = request(addr, "GET", &scoped_target, None);
            assert_eq!(scoped_status, 200, "scoped list failed: {scoped_body}");
            let scoped: Vec<Value> =
                serde_json::from_str(&scoped_body).expect("scoped list returns a JSON array");
            assert!(
                scoped.contains(row),
                "row {row} claims group {group:?} but does not appear in that group's own list"
            );
        }
    }

    /// A read naming a group that holds no such template is a LOUD refusal naming
    /// that group — and it is distinguishable on the wire from the empty successful
    /// list the same missing group yields on the list surface. Answering the read
    /// from another group's body, or with a bare empty 200, fails here.
    #[test]
    fn a_group_miss_is_a_typed_refusal_not_an_empty_success() {
        let (_server, addr) = start_devserver();
        write_template(addr, GROUP_A, BODY_A);

        let (status, body) = read_template(addr, GROUP_B);
        assert_eq!(status, 404, "a group miss must refuse, got body {body}");
        assert!(
            body.contains(GROUP_B),
            "the refusal must name the group the lookup used: {body}"
        );
        assert!(
            !body.contains(BODY_A),
            "the refusal must not carry another group's body: {body}"
        );

        // The contrast that makes the refusal meaningful: the SAME missing group on
        // the list surface is a successful empty answer, so status alone separates
        // "no such template" from "nothing to list".
        let (list_status, list_body) = request(
            addr,
            "GET",
            &format!("/prompt?prompt_group={GROUP_B}"),
            None,
        );
        assert_eq!(list_status, 200, "an empty scope still lists: {list_body}");
        let empty: Vec<Value> =
            serde_json::from_str(&list_body).expect("list returns a JSON array");
        assert!(empty.is_empty(), "expected no rows, got {list_body}");
        assert_ne!(status, list_status);
    }

    /// No keyed route picks a component for the caller, and none writes into one
    /// that does not exist. A write, read or delete naming no `prompt_group` is a
    /// 400 naming the field; a write naming an absent component is a 404 naming it.
    /// Neither left a row: the list is exactly what it was.
    #[test]
    fn a_prompt_call_must_name_an_existing_component() {
        let (_server, addr) = start_devserver();
        let (_, before) = request(addr, "GET", "/prompt", None);

        let unnamed = serde_json::json!({
            "node_type": NODE_TYPE, "action": ACTION, "template": BODY_A,
        })
        .to_string();
        let (status, body) = request(addr, "POST", "/prompt", Some(&unnamed));
        assert_eq!(status, 400, "a write naming no component: {body}");
        assert!(
            body.contains("prompt_group"),
            "the refusal must name the field: {body}"
        );
        for (method, target) in [("GET", "/prompt_template"), ("DELETE", "/prompt")] {
            let target = format!("{target}?node_type={NODE_TYPE}&action={ACTION}");
            let (status, body) = request(addr, method, &target, None);
            assert_eq!(status, 400, "{method} {target} naming no component: {body}");
        }

        let absent = serde_json::json!({
            "prompt_group": "no-such-component", "node_type": NODE_TYPE,
            "action": ACTION, "template": BODY_A,
        })
        .to_string();
        let (status, body) = request(addr, "POST", "/prompt", Some(&absent));
        assert_eq!(status, 404, "a write into an absent component: {body}");
        assert!(
            body.contains("no-such-component"),
            "the refusal must name it: {body}"
        );

        let (_, after) = request(addr, "GET", "/prompt", None);
        assert_eq!(after, before, "a refused write left a row");
    }

    /// A component is created once, with a description: a taken
    /// name is a 409 naming it, a blank description a 400, and a body written into
    /// the new component lands. The refused creates made no component: a body for
    /// the undescribed name is still refused 404.
    #[test]
    fn a_component_is_created_once_and_described() {
        let (_server, addr) = start_devserver();

        let (status, body) = create_group(addr, GROUP_A);
        assert_eq!(status, 409, "a second create of {GROUP_A}: {body}");
        assert!(body.contains(GROUP_A), "the refusal must name it: {body}");

        let blank = serde_json::json!({"name": "undescribed", "description": "  "}).to_string();
        let (status, body) = request(addr, "POST", "/prompt_group", Some(&blank));
        assert_eq!(status, 400, "a blank description: {body}");

        let (status, body) = create_group(addr, "fresh-component");
        assert_eq!(status, 204, "a new name: {body}");
        write_template(addr, "fresh-component", BODY_A);

        let orphan = serde_json::json!({
            "prompt_group": "undescribed", "node_type": NODE_TYPE,
            "action": ACTION, "template": BODY_A,
        })
        .to_string();
        let (status, body) = request(addr, "POST", "/prompt", Some(&orphan));
        assert_eq!(status, 404, "the refused create made a component: {body}");
    }

    /// GUARD, not an oracle: the prompt routes answer FROM THE ROUTER.
    ///
    /// Routed-vs-unrouted, not handler success — a missing query parameter yields
    /// an extractor 400, which only a REGISTERED path can produce. Deleting a
    /// `.route()` turns each into a router 404/405 and this goes red. It says
    /// nothing about handler correctness, which the cases above own.
    #[test]
    fn prompt_routes_answer_from_the_router() {
        let (_server, addr) = start_devserver();

        let cases: &[(&str, &str, Option<&str>, u16)] = &[
            ("GET", "/prompt", None, 200),
            ("POST", "/prompt", Some("{}"), 400),
            ("DELETE", "/prompt", None, 400),
            ("GET", "/prompt_template", None, 400),
            ("POST", "/prompt_group", Some("{}"), 400),
        ];

        for (method, target, body, want) in cases {
            let (got, payload) = request(addr, method, target, *body);
            assert_eq!(
                got, *want,
                "{method} {target}: expected {want} from a REGISTERED route, got {got} \
             (404/405 = the .route() registration is missing): {payload}"
            );
        }
    }
}
