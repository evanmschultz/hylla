//! `cargo xtask explain-serve [--port 8765] [--lan] [--root <folder>]`: serves the explainer pages
//! agents write for the developer, from `<main checkout>/.hylla/explain/site` by default, also when
//! run from a lane.
//!
//! It is a small static server on std alone. GET and HEAD only. Each request reads its file from
//! disk again (`Cache-Control: no-store`), so an edited page shows on reload. A path is decoded,
//! refused when it holds NUL, a backslash, an empty, `.` or `..` part or an absolute part, then
//! canonicalized and served only under the canonical root, so a symlink out of the root is refused.
//! A folder URL serves its `index.html`; no folder is ever listed. The `Host` header must name this
//! machine ([`host_allowed`]), which stops DNS rebinding. `/` and `/index.json` list the pages from
//! each folder's `meta.json`, built on each request.
//!
//! The edges (the listener, the socket, the clock) stay in [`serve`] and [`handle_connection`]; the
//! rules are plain functions over a request and a root folder.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// The port the developer's iPad already knows.
pub const DEFAULT_PORT: u16 = 8765;
/// The pages' home under the main checkout. Git ignores it (`/.hylla/*`).
const SITE: &str = ".hylla/explain/site";
/// The longest request head read; a longer one is answered 431.
const MAX_HEAD: usize = 16 * 1024;
/// How long one connection may take to send its whole request head.
const READ_LIMIT: Duration = Duration::from_secs(10);
/// How long one response may take to leave.
const WRITE_LIMIT: Duration = Duration::from_secs(30);
/// Connections served at once; one more is answered 503 and closed.
const MAX_CONNECTIONS: usize = 32;

const USAGE: &str = "usage: cargo xtask explain-serve [--port 8765] [--lan] [--root <folder>]";

/// The command line, parsed.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    port: u16,
    lan: bool,
    root: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Options> {
    let mut opts = Options {
        port: DEFAULT_PORT,
        lan: false,
        root: None,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--port" => {
                let v = it.next().context(USAGE)?;
                opts.port = v
                    .parse()
                    .with_context(|| format!("--port {v}: not a port number\n{USAGE}"))?;
            }
            "--lan" => opts.lan = true,
            "--root" => opts.root = Some(PathBuf::from(it.next().context(USAGE)?)),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    Ok(opts)
}

/// What one server serves.
#[derive(Debug, Clone)]
pub struct Site {
    /// The canonical root folder.
    root: PathBuf,
    /// The port the listener holds; a `Host` header that names a port must name this one.
    port: u16,
    /// Bound on every address: the address a client reached is an allowed `Host` too.
    lan: bool,
    /// This Mac's own Bonjour name, lower case and without `.local`: the one `.local` name an
    /// allowed `Host` may give. `None` allows no `.local` name.
    local_name: Option<String>,
    read_limit: Duration,
}

impl Site {
    fn new(root: &Path, port: u16, lan: bool) -> Result<Self> {
        let root = std::fs::canonicalize(root)
            .with_context(|| format!("the root folder {} cannot be read", root.display()))?;
        if !root.is_dir() {
            bail!("the root {} is not a folder", root.display());
        }
        Ok(Self {
            root,
            port,
            lan,
            local_name: None,
            read_limit: READ_LIMIT,
        })
    }
}

/// `cargo xtask explain-serve`. `workspace` is the checkout it runs in; the default root is the
/// main checkout's site folder, which a lane shares.
pub fn run(workspace: &Path, args: &[String]) -> Result<()> {
    let opts = parse_args(args)?;
    let root = match opts.root {
        Some(root) => root,
        None => crate::gate_stamp::main_checkout(workspace)?.join(SITE),
    };
    let ip = if opts.lan {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let listener = TcpListener::bind((ip, opts.port))
        .with_context(|| format!("binding {ip}:{}", opts.port))?;
    let port = listener.local_addr()?.port();
    let mut site = Site::new(&root, port, opts.lan)?;
    site.local_name = this_mac_name();
    println!("explain-serve: {}", site.root.display());
    println!("explain-serve: http://127.0.0.1:{port}/");
    match &site.local_name {
        Some(name) => println!("explain-serve: also as http://{name}.local:{port}/"),
        None => println!(
            "explain-serve: this Mac's local name cannot be read (scutil --get LocalHostName), so \
             no .local name is allowed"
        ),
    }
    if opts.lan {
        println!("explain-serve: on the network too, by this Mac's .local name or its address");
    }
    serve(listener, Arc::new(site))
}

/// Accepts connections until the listener fails, one thread each, at most [`MAX_CONNECTIONS`].
fn serve(listener: TcpListener, site: Arc<Site>) -> Result<()> {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            // Out of file descriptors, say: wait a little rather than spin a core on the error.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let _ = stream.set_write_timeout(Some(WRITE_LIMIT));
            let _ = write_response(&mut stream, &Response::text(503, "busy\n"), false);
            continue;
        }
        let site = Arc::clone(&site);
        let slot = Slot(Arc::clone(&active));
        std::thread::spawn(move || {
            let _slot = slot;
            handle_connection(stream, &site);
        });
    }
    Ok(())
}

/// One held connection slot, given back when its thread ends.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves one request on one connection, then closes it. A client that sends no full head within
/// the read limit, counted from its first read, is dropped.
fn handle_connection(mut stream: TcpStream, site: &Site) {
    let _ = stream.set_write_timeout(Some(WRITE_LIMIT));
    let local_ip = if site.lan {
        stream.local_addr().ok().map(|a| a.ip())
    } else {
        None
    };
    let response = match read_head(&mut stream, site.read_limit, &mut Instant::now) {
        Ok(Some(head)) => match parse_head(&head) {
            Ok(req) => {
                let response = respond(site, &req, local_ip);
                println!("{} {} {}", req.method, req.target, response.status);
                let head_only = req.method == "HEAD";
                let _ = write_response(&mut stream, &response, head_only);
                return;
            }
            Err(response) => response,
        },
        Ok(None) => return,
        Err(HeadError::TooLong) => Response::text(431, "request head too long\n"),
        Err(HeadError::Io) => return,
    };
    let _ = write_response(&mut stream, &response, false);
}

enum HeadError {
    TooLong,
    Io,
}

/// A source of request bytes whose each read waits at most a given time.
trait HeadSource {
    fn read_within(&mut self, buf: &mut [u8], wait: Duration) -> std::io::Result<usize>;
}

impl HeadSource for TcpStream {
    fn read_within(&mut self, buf: &mut [u8], wait: Duration) -> std::io::Result<usize> {
        self.set_read_timeout(Some(wait))?;
        self.read(buf)
    }
}

/// The request head, up to its blank line. `None` when the client closed first. The whole head
/// must come within `limit` of the first read, by the clock `now`, however the client spaces its
/// bytes.
fn read_head(
    src: &mut impl HeadSource,
    limit: Duration,
    now: &mut dyn FnMut() -> Instant,
) -> Result<Option<String>, HeadError> {
    let deadline = now() + limit;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        let left = deadline.saturating_duration_since(now());
        if left.is_zero() {
            return Err(HeadError::Io);
        }
        let n = match src.read_within(&mut chunk, left) {
            Ok(0) => return Ok(None),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(HeadError::Io),
        };
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = find_head_end(&buf) {
            buf.truncate(end);
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if buf.len() > MAX_HEAD {
            return Err(HeadError::TooLong);
        }
    }
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// One parsed request head.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    method: String,
    target: String,
    host: Option<String>,
}

fn parse_head(head: &str) -> Result<Request, Response> {
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or_default();
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Response::text(400, "bad request line\n"));
    };
    if target.chars().any(char::is_control) {
        return Err(Response::text(400, "a control character in the target\n"));
    }
    if !version.starts_with("HTTP/1.") {
        return Err(Response::text(400, "HTTP/1.x only\n"));
    }
    let host = lines.find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("host")
            .then(|| value.trim().to_owned())
    });
    Ok(Request {
        method: method.to_owned(),
        target: target.to_owned(),
        host,
    })
}

/// One response.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Response {
    status: u16,
    content_type: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            headers: Vec::new(),
            body,
        }
    }

    fn text(status: u16, body: &str) -> Self {
        Self::new(
            status,
            "text/plain; charset=utf-8",
            body.as_bytes().to_vec(),
        )
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        301 => "Moved Permanently",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

fn write_response(out: &mut impl Write, r: &Response, head_only: bool) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n",
        r.status,
        reason(r.status),
        r.content_type,
        r.body.len()
    );
    for (name, value) in &r.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    if !head_only {
        out.write_all(&r.body)?;
    }
    out.flush()
}

/// The answer to one request. `local_ip` is the address the client reached, given only with
/// `--lan`.
fn respond(site: &Site, req: &Request, local_ip: Option<IpAddr>) -> Response {
    if req.method != "GET" && req.method != "HEAD" {
        let mut r = Response::text(405, "GET and HEAD only\n");
        r.headers.push(("Allow", "GET, HEAD".to_owned()));
        return r;
    }
    if !req
        .host
        .as_deref()
        .is_some_and(|h| host_allowed(h, site.port, local_ip, site.local_name.as_deref()))
    {
        return Response::text(403, "this Host is not allowed\n");
    }
    let path = req.target.split(['?', '#']).next().unwrap_or_default();
    match path {
        "/" => {
            return match read_index(&site.root) {
                Ok(pages) => Response::new(
                    200,
                    "text/html; charset=utf-8",
                    index_html(&pages, site.root.join("index.html").is_file()).into_bytes(),
                ),
                Err(e) => Response::text(500, &format!("{e:#}\n")),
            };
        }
        "/index.json" => {
            return match read_index(&site.root) {
                Ok(pages) => {
                    Response::new(200, "application/json", index_json(&pages).into_bytes())
                }
                Err(e) => Response::text(500, &format!("{e:#}\n")),
            };
        }
        _ => {}
    }
    match resolve(&site.root, path) {
        Resolved::File(file) => match std::fs::read(&file) {
            Ok(body) => Response::new(200, content_type(&file), body),
            Err(_) => Response::text(404, "not found\n"),
        },
        Resolved::Redirect(to) => {
            let mut r = Response::text(301, "moved\n");
            r.headers.push(("Location", to));
            r
        }
        Resolved::NotFound => Response::text(404, "not found\n"),
        Resolved::Refused(why) => Response::text(400, &format!("refused: {why}\n")),
        Resolved::Outside => Response::text(403, "outside the root\n"),
    }
}

/// Whether a `Host` header names this machine: `127.0.0.1`, `localhost`, `[::1]`, this Mac's own
/// `<local_name>.local`, and with `--lan` the very address the client reached (`local_ip`). Each
/// with no port or with this server's port. Any other name, such as one a rebinding DNS answer or
/// another device's `.local` announcement points here, is refused.
fn host_allowed(host: &str, port: u16, local_ip: Option<IpAddr>, local_name: Option<&str>) -> bool {
    let Some((name, given_port)) = split_host(host) else {
        return false;
    };
    if given_port.is_some_and(|p| p != port) {
        return false;
    }
    let name = name.to_ascii_lowercase();
    if matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]") {
        return true;
    }
    if let Some(label) = name.strip_suffix(".local") {
        return local_name.is_some_and(|own| !own.is_empty() && own.eq_ignore_ascii_case(label));
    }
    let bare = name.trim_start_matches('[').trim_end_matches(']');
    local_ip.is_some_and(|ip| bare.parse::<IpAddr>().is_ok_and(|named| named == ip))
}

/// This Mac's Bonjour name (`scutil --get LocalHostName`), lower case; `None` when it cannot be
/// read.
fn this_mac_name() -> Option<String> {
    let out = std::process::Command::new("scutil")
        .args(["--get", "LocalHostName"])
        .output()
        .ok()?;
    let name = String::from_utf8(out.stdout)
        .ok()?
        .trim()
        .to_ascii_lowercase();
    (out.status.success()
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    .then_some(name)
}

/// A `Host` value's name and port; `None` when it is malformed.
fn split_host(host: &str) -> Option<(&str, Option<u16>)> {
    let host = host.trim();
    let (name, port) = if host.starts_with('[') {
        let end = host.find(']')? + 1;
        let rest = &host[end..];
        let port = match rest {
            "" => None,
            _ => Some(rest.strip_prefix(':')?),
        };
        (&host[..end], port)
    } else {
        match host.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        }
    };
    if name.is_empty() {
        return None;
    }
    let port = match port {
        None => None,
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => Some(p.parse().ok()?),
        Some(_) => return None,
    };
    Some((name, port))
}

/// Where a URL path leads under the root.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolved {
    File(PathBuf),
    /// A folder named without its last `/`: the browser is sent to the form with it, so the page's
    /// relative links work.
    Redirect(String),
    NotFound,
    /// The path is malformed or climbs: NUL, a backslash, a bad escape, an empty, `.` or `..` part,
    /// or an absolute part.
    Refused(&'static str),
    /// The path exists but leads out of the root, through a symlink.
    Outside,
}

/// Resolves a URL path (query and fragment already cut off) under the canonical `root`.
fn resolve(root: &Path, raw: &str) -> Resolved {
    let Some(decoded) = percent_decode(raw) else {
        return Resolved::Refused("a bad escape");
    };
    if decoded.contains('\0') {
        return Resolved::Refused("a NUL");
    }
    if decoded.contains('\\') {
        return Resolved::Refused("a backslash");
    }
    let Some(rest) = decoded.strip_prefix('/') else {
        return Resolved::Refused("not an absolute path");
    };
    let parts: Vec<&str> = rest.split('/').collect();
    let last = parts.len() - 1;
    let mut rel = PathBuf::new();
    for (at, part) in parts.iter().enumerate() {
        match *part {
            "" if at == last => {}
            "" => return Resolved::Refused("an empty or absolute part"),
            "." | ".." => return Resolved::Refused("a dot part"),
            p => rel.push(p),
        }
    }
    if rel.is_absolute() {
        return Resolved::Refused("an absolute part");
    }
    let Ok(full) = std::fs::canonicalize(root.join(&rel)) else {
        return Resolved::NotFound;
    };
    if !full.starts_with(root) {
        return Resolved::Outside;
    }
    if full.is_file() {
        return Resolved::File(full);
    }
    if !full.is_dir() {
        return Resolved::NotFound;
    }
    if !decoded.ends_with('/') {
        return Resolved::Redirect(format!("{raw}/"));
    }
    match std::fs::canonicalize(full.join("index.html")) {
        Ok(index) if !index.starts_with(root) => Resolved::Outside,
        Ok(index) if index.is_file() => Resolved::File(index),
        _ => Resolved::NotFound,
    }
}

/// Decodes `%XX` escapes. `None` for a broken escape or bytes that are not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("woff2") => "font/woff2",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A page folder's `meta.json`. Every field may be missing.
#[derive(Debug, Default, Deserialize)]
struct Meta {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    card: Option<String>,
    #[serde(default)]
    card_title: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

/// One row of the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Page {
    /// The folder's name: the page is at `/<slug>/`.
    slug: String,
    href: String,
    title: String,
    card: Option<String>,
    card_title: Option<String>,
    date: Option<String>,
    /// `ok`, `no meta` or `bad meta`.
    meta: &'static str,
}

/// Every real folder under `root` (but hidden ones and symlinks), newest first by `date`, then by name; a folder
/// with no readable `meta.json` is listed by its name.
fn read_index(root: &Path) -> Result<Vec<Page>> {
    let mut pages = Vec::new();
    for entry in std::fs::read_dir(root).with_context(|| format!("listing {}", root.display()))? {
        let entry = entry?;
        let Ok(slug) = entry.file_name().into_string() else {
            continue;
        };
        // `file_type` does not follow a symlink, so a linked folder, which may lead out of the root,
        // is not listed.
        if slug.starts_with('.') || !entry.file_type()?.is_dir() {
            continue;
        }
        let (meta, state) = match std::fs::read_to_string(entry.path().join("meta.json")) {
            Ok(text) => match serde_json::from_str::<Meta>(&text) {
                Ok(meta) => (meta, "ok"),
                Err(_) => (Meta::default(), "bad meta"),
            },
            Err(_) => (Meta::default(), "no meta"),
        };
        pages.push(Page {
            href: format!("/{}/", url_escape(&slug)),
            title: meta.title.unwrap_or_else(|| slug.clone()),
            slug,
            card: meta.card,
            card_title: meta.card_title,
            date: meta.date,
            meta: state,
        });
    }
    pages.sort_by(|a, b| {
        b.date
            .is_some()
            .cmp(&a.date.is_some())
            .then_with(|| b.date.cmp(&a.date))
            .then_with(|| a.slug.cmp(&b.slug))
    });
    Ok(pages)
}

fn index_json(pages: &[Page]) -> String {
    serde_json::json!({ "pages": pages }).to_string()
}

/// The index page: one small self-contained page in the explainers' styling.
fn index_html(pages: &[Page], options_index: bool) -> String {
    let mut rows = String::new();
    for p in pages {
        let mut facts = Vec::new();
        if let Some(date) = &p.date {
            facts.push(html_escape(date));
        }
        match (&p.card_title, &p.card) {
            (Some(t), Some(c)) => facts.push(format!(
                "card: {} <code>{}</code>",
                html_escape(t),
                html_escape(c)
            )),
            (None, Some(c)) => facts.push(format!("card: <code>{}</code>", html_escape(c))),
            (Some(t), None) => facts.push(format!("card: {}", html_escape(t))),
            (None, None) => {}
        }
        if p.meta != "ok" {
            facts.push(format!("<span class=\"flag\">{}</span>", p.meta));
        }
        rows.push_str(&format!(
            "<li><a href=\"{}\">{}</a><div class=\"facts\">{}</div></li>\n",
            html_escape(&p.href),
            html_escape(&p.title),
            facts.join(" · ")
        ));
    }
    if pages.is_empty() {
        rows.push_str("<li>No pages yet.</li>\n");
    }
    let options = if options_index {
        "<p class=\"facts\">The first site's own index, with its five options: \
         <a href=\"/index.html\">/index.html</a></p>\n"
    } else {
        ""
    };
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>Explainers</title>\n<style>{INDEX_CSS}</style></head>\n\
         <body><main><h1>Explainers</h1>\n<p class=\"facts\">Newest first. Each page explains one \
         thing for one card.</p>\n<ul>\n{rows}</ul>\n{options}</main></body></html>\n"
    )
}

const INDEX_CSS: &str = ":root{--bg:#fbfaf7;--ink:#1d1f23;--muted:#5b6068;--accent:#2f5d9e;\
--line:#e4e0d6}*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--ink);\
font:17px/1.5 -apple-system,BlinkMacSystemFont,\"Segoe UI\",Roboto,sans-serif}\
main{max-width:46rem;margin:0 auto;padding:1.5rem 1rem 3rem}h1{font-size:1.6rem;margin:.5rem 0}\
ul{list-style:none;padding:0;margin:1rem 0}li{border-top:1px solid var(--line);padding:.75rem 0}\
a{color:var(--accent);font-weight:600;display:inline-block;min-height:44px;line-height:44px}\
.facts{color:var(--muted);font-size:1rem}.flag{color:#8a4b00;font-weight:600}\
code{font-size:.9em}";

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Escapes a folder name for a URL path part: everything but unreserved bytes.
fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
