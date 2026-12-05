use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use super::*;

/// A site over a temp root: `a/index.html`, `a/x.txt`, `a/inner` (a symlink to `x.txt`), `out` (a
/// symlink to a folder beside the root), and `secret.txt` beside the root.
fn fixture() -> (tempfile::TempDir, Site) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("site");
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::write(root.join("a/index.html"), "<p>a</p>").unwrap();
    std::fs::write(root.join("a/x.txt"), "x").unwrap();
    std::fs::create_dir_all(tmp.path().join("beside")).unwrap();
    std::fs::write(tmp.path().join("beside/secret.txt"), "secret").unwrap();
    std::fs::write(tmp.path().join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("beside"), root.join("out")).unwrap();
    std::os::unix::fs::symlink("x.txt", root.join("a/inner")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("secret.txt"), root.join("b/index.html")).unwrap();
    let site = Site::new(&root, 8765, false).unwrap();
    (tmp, site)
}

#[test]
fn paths_resolve_only_inside_the_root() {
    let (_tmp, site) = fixture();
    let root = site.root.clone();
    let file = |p: &str| Resolved::File(root.join(p));
    let cases: Vec<(&str, &str, Resolved)> = vec![
        ("a file", "/a/x.txt", file("a/x.txt")),
        ("a folder serves its index", "/a/", file("a/index.html")),
        (
            "a folder with no slash",
            "/a",
            Resolved::Redirect("/a/".into()),
        ),
        ("a symlink inside the root", "/a/inner", file("a/x.txt")),
        ("an escaped letter", "/a/%78.txt", file("a/x.txt")),
        ("missing", "/nope.html", Resolved::NotFound),
        (
            "a symlinked folder out of the root",
            "/out/",
            Resolved::Outside,
        ),
        (
            "traversal",
            "/../secret.txt",
            Resolved::Refused("a dot part"),
        ),
        (
            "traversal deeper",
            "/a/../../secret.txt",
            Resolved::Refused("a dot part"),
        ),
        (
            "encoded traversal",
            "/a/%2e%2e/%2E%2E/secret.txt",
            Resolved::Refused("a dot part"),
        ),
        (
            "encoded slash and dots",
            "/a/..%2f..%2fsecret.txt",
            Resolved::Refused("a dot part"),
        ),
        ("a dot part", "/./a/x.txt", Resolved::Refused("a dot part")),
        ("NUL", "/a/x.txt%00", Resolved::Refused("a NUL")),
        (
            "NUL before a name",
            "/a/%00../x.txt",
            Resolved::Refused("a NUL"),
        ),
        (
            "absolute",
            "//etc/passwd",
            Resolved::Refused("an empty or absolute part"),
        ),
        (
            "encoded absolute",
            "/%2Fetc%2Fpasswd",
            Resolved::Refused("an empty or absolute part"),
        ),
        (
            "an empty part",
            "/a//x.txt",
            Resolved::Refused("an empty or absolute part"),
        ),
        (
            "a backslash",
            "/a%5c..%5csecret.txt",
            Resolved::Refused("a backslash"),
        ),
        ("a bad escape", "/a/%zz", Resolved::Refused("a bad escape")),
        ("a cut escape", "/a/%2", Resolved::Refused("a bad escape")),
        (
            "bytes that are not UTF-8",
            "/a/%ff",
            Resolved::Refused("a bad escape"),
        ),
        (
            "not a path",
            "a/x.txt",
            Resolved::Refused("not an absolute path"),
        ),
        (
            "a symlink out of the root",
            "/out/secret.txt",
            Resolved::Outside,
        ),
        ("a folder index that links out", "/b/", Resolved::Outside),
    ];
    let mut wrong = Vec::new();
    for (name, path, want) in cases {
        let got = resolve(&site.root, path);
        if got != want {
            wrong.push(format!("{name}: {path} gave {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_host_must_name_this_machine() {
    let lan = Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)));
    let lan6 = Some(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 7)));
    let own = Some("evans-macbook");
    let cases: Vec<(&str, Option<IpAddr>, bool)> = vec![
        ("127.0.0.1", None, true),
        ("127.0.0.1:8765", None, true),
        ("localhost", None, true),
        ("LOCALHOST:8765", None, true),
        ("[::1]:8765", None, true),
        ("Evans-MacBook.local", None, true),
        ("evans-macbook.local:8765", None, true),
        ("evans-macbook.local:8766", None, false),
        ("other-mac.local", None, false),
        ("evans-macbook.evil.local", None, false),
        ("x.evans-macbook.local", None, false),
        ("127.0.0.1:8766", None, false),
        ("localhost:", None, false),
        ("localhost:80x", None, false),
        (".local", None, false),
        ("-x.local", None, false),
        ("a b.local", None, false),
        ("evil.example", None, false),
        ("localhost.evil.example", None, false),
        ("evil.local.example", None, false),
        ("", None, false),
        ("192.168.1.20:8765", None, false),
        ("192.168.1.20:8765", lan, true),
        ("192.168.1.20", lan, true),
        ("192.168.1.21:8765", lan, false),
        ("[fe80::7]:8765", lan6, true),
        ("fe80::7", lan6, false),
        ("evil.example:8765", lan, false),
    ];
    let mut wrong = Vec::new();
    for (host, ip, want) in cases {
        if host_allowed(host, 8765, ip, own) != want {
            wrong.push(format!("{host:?} with {ip:?}: want {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // With this Mac's name unknown, no .local name is allowed.
    assert!(!host_allowed("evans-macbook.local", 8765, None, None));
    assert!(host_allowed("localhost", 8765, None, None));
}

#[test]
fn arguments_parse() {
    let args = |s: &[&str]| s.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        parse_args(&args(&[])).unwrap(),
        Options {
            port: 8765,
            lan: false,
            root: None
        }
    );
    assert_eq!(
        parse_args(&args(&["--port", "9000", "--lan", "--root", "/x"])).unwrap(),
        Options {
            port: 9000,
            lan: true,
            root: Some("/x".into())
        }
    );
    for bad in [&["--port"][..], &["--port", "x"], &["--root"], &["--open"]] {
        assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
    }
}

fn write_meta(root: &Path, slug: &str, meta: &str) {
    std::fs::create_dir_all(root.join(slug)).unwrap();
    std::fs::write(root.join(slug).join("meta.json"), meta).unwrap();
}

#[test]
fn the_index_lists_each_folder_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_meta(
        root,
        "older",
        r#"{"title":"Older <b>page</b>","card":"c1","card_title":"Card one","date":"2026-11-30","slug":"older"}"#,
    );
    write_meta(
        root,
        "newer",
        r#"{"title":"Newer","card":"c2","card_title":"Card two","date":"2026-12-04","slug":"newer"}"#,
    );
    std::fs::create_dir_all(root.join("bare")).unwrap();
    write_meta(root, "broken", "{not json");
    std::fs::create_dir_all(root.join(".hidden")).unwrap();
    std::fs::write(root.join("loose.html"), "x").unwrap();
    // A symlinked folder out of the root: its meta.json must not reach the index.
    let outside = tempfile::tempdir().unwrap();
    write_meta(
        outside.path(),
        "far",
        r#"{"title":"Far away","card":"c9","date":"2026-12-31"}"#,
    );
    std::os::unix::fs::symlink(outside.path().join("far"), root.join("linked")).unwrap();

    let pages = read_index(root).unwrap();
    let got: Vec<(&str, &str, &str)> = pages
        .iter()
        .map(|p| (p.slug.as_str(), p.title.as_str(), p.meta))
        .collect();
    assert_eq!(
        got,
        [
            ("newer", "Newer", "ok"),
            ("older", "Older <b>page</b>", "ok"),
            ("bare", "bare", "no meta"),
            ("broken", "broken", "bad meta"),
        ]
    );
    assert_eq!(pages[0].href, "/newer/");
    assert_eq!(pages[0].card.as_deref(), Some("c2"));

    let html = index_html(&pages, true);
    assert!(html.contains("Older &lt;b&gt;page&lt;/b&gt;"), "{html}");
    assert!(!html.contains("<b>page"), "{html}");
    assert!(html.contains("no meta"), "{html}");
    assert!(html.contains("href=\"/index.html\""), "{html}");
    assert!(html.find("Newer").unwrap() < html.find("Older").unwrap());
    assert!(!index_html(&pages, false).contains("/index.html"));

    let json: serde_json::Value = serde_json::from_str(&index_json(&pages)).unwrap();
    assert_eq!(json["pages"][0]["slug"], "newer");
    assert_eq!(json["pages"][2]["meta"], "no meta");
    assert_eq!(json["pages"][2]["date"], serde_json::Value::Null);
}

fn get(method: &str, target: &str) -> Request {
    Request {
        method: method.into(),
        target: target.into(),
        host: Some("127.0.0.1:8765".into()),
    }
}

#[test]
fn only_get_and_head_are_served() {
    let (_tmp, site) = fixture();
    for method in ["POST", "PUT", "DELETE", "OPTIONS", "PATCH"] {
        let r = respond(&site, &get(method, "/a/x.txt"), None);
        assert_eq!(r.status, 405, "{method}");
        assert!(
            r.headers.contains(&("Allow", "GET, HEAD".to_owned())),
            "{method}"
        );
    }
    let r = respond(&site, &get("HEAD", "/a/x.txt"), None);
    assert_eq!((r.status, r.body.as_slice()), (200, &b"x"[..]));
}

#[test]
fn each_request_reads_the_file_again() {
    let (_tmp, site) = fixture();
    let page = site.root.join("a/index.html");
    let first = respond(&site, &get("GET", "/a/?v=1"), None);
    assert_eq!(first.body, b"<p>a</p>");
    assert_eq!(first.content_type, "text/html; charset=utf-8");
    std::fs::write(&page, "<p>edited</p>").unwrap();
    let second = respond(&site, &get("GET", "/a/"), None);
    assert_eq!(second.body, b"<p>edited</p>");
}

#[test]
fn responses_by_case() {
    let (_tmp, site) = fixture();
    let mut no_host = get("GET", "/a/x.txt");
    no_host.host = None;
    let mut bad_host = get("GET", "/a/x.txt");
    bad_host.host = Some("evil.example".into());
    let cases: Vec<(&str, Request, u16)> = vec![
        ("the index", get("GET", "/"), 200),
        ("the index as JSON", get("GET", "/index.json"), 200),
        ("a file", get("GET", "/a/x.txt"), 200),
        ("a folder", get("GET", "/a"), 301),
        ("missing", get("GET", "/nope"), 404),
        ("traversal", get("GET", "/a/%2e%2e/%2e%2e/secret.txt"), 400),
        ("out of the root", get("GET", "/out/secret.txt"), 403),
        ("no Host", no_host, 403),
        ("a foreign Host", bad_host, 403),
    ];
    let mut wrong = Vec::new();
    for (name, req, want) in cases {
        let got = respond(&site, &req, None).status;
        if got != want {
            wrong.push(format!("{name}: {got}, want {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let r = respond(&site, &get("GET", "/a"), None);
    assert!(r.headers.contains(&("Location", "/a/".to_owned())));
}

#[test]
fn content_types_by_extension() {
    let cases = [
        ("p.html", "text/html; charset=utf-8"),
        ("p.JS", "text/javascript; charset=utf-8"),
        ("p.css", "text/css; charset=utf-8"),
        ("p.json", "application/json"),
        ("p.svg", "image/svg+xml"),
        ("p.png", "image/png"),
        ("p.jpg", "image/jpeg"),
        ("p.woff2", "font/woff2"),
        ("p.txt", "text/plain; charset=utf-8"),
        ("p.bin", "application/octet-stream"),
        ("p", "application/octet-stream"),
    ];
    for (name, want) in cases {
        assert_eq!(content_type(Path::new(name)), want, "{name}");
    }
}

#[test]
fn request_heads_parse() {
    let req = parse_head("GET /a/ HTTP/1.1\r\nUser-Agent: t\r\nhost: localhost:8765").unwrap();
    assert_eq!(
        req,
        Request {
            method: "GET".into(),
            target: "/a/".into(),
            host: Some("localhost:8765".into())
        }
    );
    for bad in [
        "GET /a/",
        "GET /a b HTTP/1.1",
        "GET /a/ SPDY/3",
        "",
        "GET /a\nLocation:x HTTP/1.1",
        "GET /a\x7f HTTP/1.1",
    ] {
        assert_eq!(parse_head(bad).unwrap_err().status, 400, "{bad:?}");
    }
}

/// Serves one connection on a real listener on `127.0.0.1:0` and returns what the client read.
fn exchange(site: &Site, request: &[u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let site = site.clone();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &site);
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client.write_all(request).unwrap();
    let mut out = String::new();
    client.read_to_string(&mut out).unwrap();
    server.join().unwrap();
    out
}

#[test]
fn a_real_connection_gets_the_index_with_no_store() {
    let (_tmp, site) = fixture();
    let out = exchange(&site, b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
    assert!(out.contains("Cache-Control: no-store\r\n"), "{out}");
    assert!(out.contains("<h1>Explainers</h1>"), "{out}");
}

#[test]
fn a_real_head_request_gets_no_body() {
    let (_tmp, site) = fixture();
    let out = exchange(&site, b"HEAD /a/x.txt HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
    assert!(out.contains("Content-Length: 1\r\n"), "{out}");
    assert!(out.ends_with("\r\n\r\n"), "{out}");
}

#[test]
fn a_real_request_with_a_foreign_host_is_refused() {
    let (_tmp, site) = fixture();
    let out = exchange(
        &site,
        b"GET /a/x.txt HTTP/1.1\r\nHost: evil.example:8765\r\n\r\n",
    );
    assert!(out.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{out}");
    assert!(!out.ends_with("\r\n\r\nx"), "{out}");
}

#[test]
fn a_real_head_too_long_is_refused() {
    let (_tmp, site) = fixture();
    // One byte over the limit, so the server has read all of it when it answers.
    let mut req = b"GET / HTTP/1.1\r\nX: ".to_vec();
    req.extend(std::iter::repeat_n(b'a', MAX_HEAD + 1 - req.len()));
    let out = exchange(&site, &req);
    assert!(out.starts_with("HTTP/1.1 431 "), "{out}");
}

/// A client that connects and sends nothing is dropped at the read limit, while it still holds
/// the connection open.
#[test]
fn a_silent_client_is_dropped_at_the_read_limit() {
    let (_tmp, mut site) = fixture();
    site.read_limit = Duration::from_millis(50);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (stream, _) = listener.accept().unwrap();
    handle_connection(stream, &site);
    drop(client);
}

/// A request source that gives one byte per read, while a fake clock moves `step` per read.
struct Trickle {
    bytes: Vec<u8>,
    at: usize,
}

impl HeadSource for Trickle {
    fn read_within(&mut self, buf: &mut [u8], wait: Duration) -> std::io::Result<usize> {
        assert!(!wait.is_zero(), "a read was given no time");
        match self.bytes.get(self.at) {
            Some(b) => {
                buf[0] = *b;
                self.at += 1;
                Ok(1)
            }
            None => Ok(0),
        }
    }
}

/// The limit holds the whole head: a client that sends one byte per read, each well inside the
/// limit, is still dropped once the head as a whole has taken longer.
#[test]
fn the_read_limit_holds_the_whole_head() {
    let start = Instant::now();
    let cases: Vec<(&str, u64, bool)> = vec![
        (
            "one byte a second, a head of 18 bytes, limit 10 s",
            1000,
            false,
        ),
        (
            "one byte every 100 ms, done in 1.8 s, limit 10 s",
            100,
            true,
        ),
    ];
    let mut wrong = Vec::new();
    for (name, step_ms, want_head) in cases {
        let mut src = Trickle {
            bytes: b"GET / HTTP/1.1\r\n\r\n".to_vec(),
            at: 0,
        };
        let mut ticks = 0u64;
        let mut clock = || {
            let t = start + Duration::from_millis(step_ms * ticks);
            ticks += 1;
            t
        };
        let got = read_head(&mut src, Duration::from_secs(10), &mut clock);
        let ok = match got {
            Ok(Some(head)) => want_head && head == "GET / HTTP/1.1",
            Err(HeadError::Io) => !want_head,
            _ => false,
        };
        if !ok {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
