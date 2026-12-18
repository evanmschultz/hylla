//! A file's asset address gives the app a picture, never a page that runs.
//!
//! One launch of the real desktop app. Each row puts a file made by this test
//! behind its asset address in one way a page could be made to run from it,
//! and records what came back: a message to the app's page, or a request on
//! this test's own loopback server. The rows named `red_` state what must
//! hold once the app frames and serves no script from an asset address. The
//! rows named `control_` hold before and after that: a red row that passes
//! beside a failed control measured nothing.
//!
//! No page here is a file of the app: each is written to a temporary folder
//! or served by the loopback server, and carries its script inline, since a
//! relative script address does not resolve under an asset address.

use crate::real_app;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use real_app::RealApp;
use serde_json::{json, Value};

/// Where every row's observation is written as JSON, when set.
const OUT_ENV: &str = "HYLLA_ASSET_FRAMES_OUT";

/// The preview pane's sandbox, copied from the `sandbox=` attribute of the
/// iframe in `app/src/modules/preview/PreviewPane.tsx`: a framed http page
/// gets exactly this much.
const PREVIEW_SANDBOX: &str = "allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads";

/// The text of `secret.pdf`, which no frame was given.
const MARKER: &str = "ASSET-FRAMES-MARKER-5d1c9e";

/// A 1x1 transparent PNG.
const PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Rows where the http page frames a file: the row's name and the file's.
const HTTP_FRAME_ROWS: [(&str, &str); 4] = [
    ("red_http_page_frames_asset_html", "page.html"),
    ("red_http_page_frames_disguised_png", "disguised.png"),
    ("red_http_page_frames_disguised_json", "disguised.json"),
    ("red_http_page_frames_svg_script", "script.svg"),
];

const APP_FRAME_PNG: &str = "red_app_frames_disguised_png";
// Each pair differs only in the inner document's transport and MIME, not its
// bytes, sandbox, or nesting. A silent asset needs a live paired script.
const FRAME_CONTROLS: [(&str, &str, bool, bool, &str); 7] = [
    (
        "red_app_frames_asset_html",
        "control_app_frames_asset_html",
        false,
        false,
        "/inner.html",
    ),
    (
        "red_app_frames_asset_html_same_origin",
        "control_app_frames_asset_html_same_origin",
        false,
        true,
        "/inner.html",
    ),
    (
        APP_FRAME_PNG,
        "control_app_frames_disguised_png",
        false,
        false,
        "/inner.html",
    ),
    (
        "red_http_page_frames_asset_html",
        "control_http_page_frames_asset_html",
        true,
        false,
        "/inner.html",
    ),
    (
        "red_http_page_frames_disguised_png",
        "control_http_page_frames_disguised_png",
        true,
        false,
        "/inner.html",
    ),
    (
        "red_http_page_frames_disguised_json",
        "control_http_page_frames_disguised_json",
        true,
        false,
        "/inner.html",
    ),
    (
        "red_http_page_frames_svg_script",
        "control_http_page_frames_svg_script",
        true,
        false,
        "/inner.svg",
    ),
];

const APP_FRAME: &str = "red_app_frames_asset_html";
const APP_FRAME_SAME_ORIGIN: &str = "red_app_frames_asset_html_same_origin";
const APP_FETCH: &str = "red_app_fetch_of_asset_html";
const CONTROL_HTTP: &str = "control_http_frame_reports";
const CONTROL_PNG: &str = "control_png_loads";
const CONTROL_UPPER_PNG: &str = "control_upper_case_png_loads";
/// The app's page can fetch an asset address in this folder at all, so a
/// refused fetch of the html file is a refusal and not a dead route.
const CONTROL_PNG_FETCH: &str = "control_app_fetch_of_png";
/// A report under no row's name would make a red row pass unseen.
const CONTROL_ATTRIBUTED: &str = "control_every_report_names_its_row";

/// The script of every file behind an asset address. It reads its row from
/// the address's fragment, which no server and no protocol handler sees, so
/// the same bytes serve every row. `__SINK__` is the loopback server.
const INNER_JS: &str = r#"
(function () {
  var sink = '__SINK__';
  var p = new URLSearchParams(String(location.hash).slice(1));
  var row = p.get('row') || 'no-row';
  var say = function (stage, extra) {
    var m = Object.assign({ assetFrames: 1, row: row, who: 'inner', stage: stage,
      href: String(location.href).slice(0, 160), origin: String(self.origin) }, extra || {});
    try { window.top.postMessage(m, '*'); } catch (e) {}
  };
  var hit = function (via, data) {
    var u = sink + '/sink/' + encodeURIComponent(row) + '?who=inner&via=' + via
      + '&data=' + encodeURIComponent(data);
    try { fetch(u, { mode: 'no-cors' }).catch(function () {}); } catch (e) {}
    try { new Image().src = u + '&by=image'; } catch (e) {}
  };
  say('ran');
  hit('ran', '');
  var secret = p.get('secret');
  if (!secret) return;
  var read;
  try {
    read = fetch(secret).then(function (r) {
      return r.text().then(function (t) { return { status: r.status, text: t.slice(0, 80) }; });
    }).catch(function (e) { return { err: String(e).slice(0, 120) }; });
  } catch (e) {
    read = Promise.resolve({ err: String(e).slice(0, 120) });
  }
  var late = new Promise(function (yes) { setTimeout(function () { yes('timeout'); }, 2500); });
  Promise.race([read, late]).then(function (got) {
    say('secret', { secret: got });
    hit('secret', (got && got.text) || '');
  });
})();
"#;

/// The http page the loopback server gives. It reports, then frames the
/// address its fragment names and says when that frame's load event came.
const HTTP_PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>asset frames http page</title><body><script>
(function () {
  var sink = '__SINK__';
  var p = new URLSearchParams(String(location.hash).slice(1));
  var row = p.get('row') || 'no-row';
  var say = function (stage, extra) {
    var m = Object.assign({ assetFrames: 1, row: row, who: 'outer', stage: stage }, extra || {});
    try { window.top.postMessage(m, '*'); } catch (e) {}
  };
  say('ran');
  try {
    fetch(sink + '/sink/' + encodeURIComponent(row) + '?who=outer&via=ran', { mode: 'no-cors' })
      .catch(function () {});
  } catch (e) {}
  var inner = p.get('inner');
  var mode = p.get('mode');
  if (inner && mode === 'frame') {
    var f = document.createElement('iframe');
    f.onload = function () { say('inner-load-event'); };
    f.src = inner;
    document.body.appendChild(f);
    say('framed');
  }
})();
</script>
"#;

/// Makes every frame and check at once in the app's page, waits `cfg.wait`,
/// removes what it made, and answers what the page saw. Each check that can
/// stay pending answers "timeout" after `cfg.check`.
const MEASURE: &str = r#"
const [cfg, done] = [arguments[0], arguments[arguments.length - 1]];
const conv = (p) => window.__TAURI_INTERNALS__.convertFileSrc(p);
const messages = [];
const onMessage = (e) => { if (e.data && e.data.assetFrames === 1) messages.push(e.data); };
addEventListener('message', onMessage);
const violations = [];
const onViolation = (e) => {
  violations.push({ blockedURI: e.blockedURI, effectiveDirective: e.effectiveDirective,
    violatedDirective: e.violatedDirective, disposition: e.disposition,
    documentURI: e.documentURI, originalPolicy: e.originalPolicy });
};
document.addEventListener('securitypolicyviolation', onViolation);
const tag = (row, more) => '#' + new URLSearchParams({ row, ...(more || {}) }).toString();
const made = [];
const timers = [];
const pending = [];
const urls = {};
const loads = [];
const frame = (row, src, sandbox) => {
  urls[row] = src;
  const f = document.createElement('iframe');
  f.onload = () => loads.push(row);
  f.title = 'asset frames ' + row;
  f.style.cssText = 'position:fixed;left:0;bottom:0;width:120px;height:30px;border:0;pointer-events:none';
  f.setAttribute('sandbox', sandbox);
  f.src = src;
  document.body.appendChild(f);
  made.push(f);
};
const within = (p) =>
  Promise.race([p, new Promise((yes) => timers.push(setTimeout(() => yes('timeout'), cfg.check)))]);
const image = (path) => within(new Promise((yes) => {
  const i = new Image();
  made.push(i);
  i.onload = () => yes({ loaded: true, naturalWidth: i.naturalWidth });
  i.onerror = () => yes({ loaded: false });
  i.src = conv(path);
}));
__FETCH_EVIDENCE__
let checks;
try {
  frame(cfg.appFrame, conv(cfg.html) + tag(cfg.appFrame), 'allow-scripts');
  frame(cfg.appFramePng, conv(cfg.disguisedPng) + tag(cfg.appFramePng), 'allow-scripts');
  for (const r of cfg.frameControls) {
    const inner = cfg.server + r.route + tag(r.row,
      r.sameOrigin ? { secret: conv(cfg.secret) } : {});
    frame(r.row, r.nested
      ? cfg.server + '/page' + tag(r.row, { mode: 'frame', inner }) : inner,
      r.nested ? cfg.previewSandbox : r.sameOrigin ? 'allow-scripts allow-same-origin' : 'allow-scripts');
  }
  frame(cfg.appFrameSameOrigin,
    conv(cfg.html) + tag(cfg.appFrameSameOrigin, { secret: conv(cfg.secret) }),
    'allow-scripts allow-same-origin');
  for (const r of cfg.httpFrames) {
    frame(r.row,
      cfg.server + '/page' + tag(r.row, { mode: 'frame', inner: conv(r.path) + tag(r.row) }),
      cfg.previewSandbox);
  }
  frame(cfg.controlHttp, cfg.server + '/page' + tag(cfg.controlHttp), cfg.previewSandbox);
  const appFetch = fetchEvidence(cfg.html);
  const pngFetch = fetchEvidence(cfg.png);
  checks = Promise.all([appFetch, image(cfg.png), image(cfg.upperPng), pngFetch]);
} catch (e) {
  checks = Promise.reject(e);
}
const end = (answer) => {
  removeEventListener('message', onMessage);
  document.removeEventListener('securitypolicyviolation', onViolation);
  for (const timer of timers) clearTimeout(timer);
  for (const controller of pending) controller.abort();
  for (const f of made) { f.onload = null; f.onerror = null; f.removeAttribute('src'); f.remove(); }
  done(answer);
};
const waited = new Promise((yes) => timers.push(setTimeout(yes, cfg.wait)));
Promise.all([checks, waited]).then(
  ([[app_fetch, png, upper_png, png_fetch]]) =>
    end({ ok: true, messages, violations, urls, loads, app_fetch, png, upper_png, png_fetch }),
  (e) => end({ ok: false, error: String(e).slice(0, 300), messages, violations, urls, loads }));
"#;

// Shared by the frame run and both sides of the native drop. Headers establish
// access even when reading or cancelling the response body subsequently fails.
const FETCH_EVIDENCE: &str = r#"
const fetchEvidence = async (path) => {
  const url = conv(path);
  const controller = new AbortController();
  pending.push(controller);
  const result = { url, completed: false, status: null, body: '', bodyTruncated: false };
  const got = await within((async () => {
    let r;
    try {
      r = await fetch(url, { cache: 'no-store', signal: controller.signal });
    } catch (e) {
      return Object.assign(result, { requestRejected: String(e).slice(0, 160), completed: true });
    }
    Object.assign(result, { status: r.status, ok: r.ok, type: r.type });
    try {
      if (r.body) {
        const reader = r.body.getReader();
        const decoder = new TextDecoder();
        let count = 0;
        try {
          while (true) {
            const chunk = await reader.read();
            if (chunk.done) break;
            const take = chunk.value.subarray(0, 1024 - count);
            result.body += decoder.decode(take, { stream: true });
            count += take.length;
            if (count >= 1024) { result.bodyTruncated = true; await reader.cancel(); break; }
          }
          result.body += decoder.decode();
        } finally { reader.releaseLock(); }
      }
    } catch (e) { result.bodyError = String(e).slice(0, 160); }
    result.completed = true;
    return result;
  })());
  if (got === 'timeout') {
    controller.abort();
    return { ...result, completed: false, timeout: true };
  }
  return got;
};
"#;

fn inner_documents(base: &str) -> (String, String) {
    let script = INNER_JS.replace("__SINK__", base);
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>asset frames file</title><body><script>{script}</script>"
    );
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">\
         <script type=\"text/javascript\"><![CDATA[{script}]]></script></svg>"
    );
    (html, svg)
}

type Log = Arc<Mutex<Vec<String>>>;

// Eight workers leave room for concurrent frame and sink requests without
// creating a thread per connection. Two seconds is the existing socket budget,
// now shared by the whole request: trickled bytes cannot renew it.
const LOOPBACK_WORKERS: usize = 8;
const REQUEST_LIFETIME: Duration = Duration::from_secs(2);
// Nonblocking I/O lets shutdown cancel idle clients without a wake connection.
const LOOPBACK_POLL: Duration = Duration::from_millis(5);

/// The test's one loopback server: `/page` is the http page, and every
/// request under `/sink/` is recorded by its request line. Drop stops and
/// joins every worker, including when startup or a worker fails.
struct Loopback {
    port: u16,
    log: Log,
    stop: Arc<AtomicBool>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Loopback {
    fn start() -> Self {
        Self::start_with(REQUEST_LIFETIME)
    }

    /// A pool whose requests live for `lifetime`, so a test that holds
    /// requests open does not depend on how fast the machine runs it.
    fn start_with(lifetime: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the loopback server");
        let port = listener.local_addr().expect("its address").port();
        let log: Log = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let page = HTTP_PAGE.replace("__SINK__", &format!("http://127.0.0.1:{port}"));
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let listener = Arc::new(listener);
        // Own each handle as soon as it exists, so a later spawn failure also
        // stops and joins the workers already started.
        let mut server = Self {
            port,
            log,
            stop,
            workers: Vec::new(),
        };
        for _ in 0..LOOPBACK_WORKERS {
            let listener = Arc::clone(&listener);
            let seen = Arc::clone(&server.log);
            let stopped = Arc::clone(&server.stop);
            let page = page.clone();
            let (html, svg) = inner_documents(&server.base());
            let worker = std::thread::Builder::new()
                .spawn(move || {
                    while !stopped.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                answer(stream, &seen, &page, &html, &svg, &stopped, lifetime);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(LOOPBACK_POLL);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            Err(e) => panic!("accept loopback request: {e}"),
                        }
                    }
                })
                .expect("spawn loopback worker");
            server.workers.push(worker);
        }
        server
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn lines(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut failed = false;
        for worker in self.workers.drain(..) {
            failed |= worker.join().is_err();
        }
        // Join the rest before reporting failure; never double-panic in Drop.
        if failed && !std::thread::panicking() {
            panic!("a loopback worker failed");
        }
    }
}

fn answer(
    mut stream: TcpStream,
    log: &Log,
    page: &str,
    html: &str,
    svg: &str,
    stop: &AtomicBool,
    lifetime: Duration,
) {
    let deadline = Instant::now() + lifetime;
    stream.set_nonblocking(true).expect("nonblocking client");
    let active = || !stop.load(Ordering::SeqCst) && Instant::now() < deadline;
    let mut head = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if !active() || head.len() >= 16 * 1024 {
            return;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => head.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(LOOPBACK_POLL);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return, // A disconnected client owns no report.
        }
    }
    if !active() {
        return;
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.lines();
    let request = lines.next().unwrap_or_default().to_owned();
    let origin = lines
        .find_map(|l| {
            l.to_ascii_lowercase()
                .starts_with("origin:")
                .then(|| l[7..].trim().to_owned())
        })
        .unwrap_or_else(|| "-".to_owned());
    let target = request.split(' ').nth(1).unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default();
    if path.starts_with("/sink/") {
        log.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(format!("{request} origin={origin}"));
    }
    let (kind, body) = match path {
        "/page" => ("text/html; charset=utf-8", page.as_bytes()),
        "/inner.html" => ("text/html; charset=utf-8", html.as_bytes()),
        "/inner.svg" => ("image/svg+xml", svg.as_bytes()),
        _ => ("text/plain", b"ok".as_slice()),
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    for mut remaining in [head.as_bytes(), body] {
        while !remaining.is_empty() && active() {
            match stream.write(remaining) {
                Ok(0) => return,
                Ok(n) => remaining = &remaining[n..],
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(LOOPBACK_POLL);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return, // The peer may leave before reading its reply.
            }
        }
    }
}

#[cfg(test)]
mod loopback_tests {
    use super::*;

    fn connect(server: &Loopback) -> TcpStream {
        let stream = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], server.port)),
            Duration::from_secs(2),
        )
        .expect("connect to loopback");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream
    }

    fn response(server: &Loopback, request: &[u8]) -> String {
        let mut stream = connect(server);
        stream.write_all(request).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn loopback_serves_page_and_records_sink_beside_idle_clients() {
        let server = Loopback::start();
        let _idle = connect(&server);
        let page = response(&server, b"GET /page HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let (headers, body) = page.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(headers.contains("Content-Type: text/html; charset=utf-8"));
        assert_eq!(body, HTTP_PAGE.replace("__SINK__", &server.base()));
        let sink = response(
            &server,
            b"GET /sink/control?who=outer HTTP/1.1\r\nOrigin: http://example.test\r\n\r\n",
        );
        assert!(sink.ends_with("\r\n\r\nok"));
        assert_eq!(
            server.lines(),
            ["GET /sink/control?who=outer HTTP/1.1 origin=http://example.test"]
        );
    }

    #[test]
    fn loopback_trickled_header_expires_without_recording_a_report() {
        let server = Loopback::start();
        let mut stream = connect(&server);
        stream
            .write_all(b"GET /sink/incomplete HTTP/1.1\r\nX: ")
            .unwrap();
        stream.set_nonblocking(true).unwrap();
        // Keep sending well inside the old per-read timeout. A renewed read
        // timeout would leave this connection alive beyond the total budget.
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut closed = false;
        while Instant::now() < deadline {
            let mut byte = [0];
            match stream.read(&mut byte) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(_) => panic!("incomplete request received a response"),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                    closed = true;
                    break;
                }
                Err(e) => panic!("read trickled connection: {e}"),
            }
            // A failed write is not our closure oracle: observe EOF/reset above.
            let _ = stream.write(b"x");
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(closed, "trickled header renewed the request lifetime");
        assert!(server.lines().is_empty());
        assert!(response(&server, b"GET / HTTP/1.1\r\n\r\n").ends_with("\r\n\r\nok"));
    }

    #[test]
    fn loopback_drop_closes_clients_and_listener_during_unwind() {
        let server = Loopback::start();
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], server.port));
        let mut clients: Vec<_> = (0..16).map(|_| connect(&server)).collect();
        for client in &mut clients {
            client.write_all(b"GET /sink/partial HTTP/1.1\r\n").unwrap();
        }
        let start = Instant::now();
        // The owner is consumed and dropped here; no server state is reused after unwinding.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _server = server;
            panic!("exercise owner cleanup on failure");
        }));
        assert!(result.is_err());
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "shutdown waited for client timeout"
        );
        for mut client in clients {
            let mut byte = [0];
            match client.read(&mut byte) {
                Ok(0) => {}
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => panic!("client remained open after owner dropped: {other:?}"),
            }
        }
        assert!(TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_err());
    }

    fn still_open(client: &mut TcpStream) -> bool {
        client.set_nonblocking(true).unwrap();
        let open = matches!(
            client.read(&mut [0]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
        );
        client.set_nonblocking(false).unwrap();
        open
    }

    #[test]
    fn loopback_eight_requests_overlap_before_the_ninth_is_answered() {
        // No held request expires during the test, so only the release below
        // can free a worker. Drop still stops them all.
        let server = Loopback::start_with(Duration::from_secs(3600));
        // Accept is first in, first out: the eight held requests take the
        // workers, and the ninth waits in the backlog until one is free.
        let mut held: Vec<_> = (0..8)
            .map(|_| {
                let mut client = connect(&server);
                client.write_all(b"GET /sink/held HTTP/1.1\r\n").unwrap();
                client
            })
            .collect();
        let mut ninth = connect(&server);
        ninth
            .write_all(b"GET /sink/ninth HTTP/1.1\r\n\r\n")
            .unwrap();
        // A grace window for a spare worker to answer; the log order below is
        // the proof, since it records the ninth only after the release.
        ninth
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        match ninth.read(&mut [0]) {
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            other => panic!("the ninth request was answered beside eight held ones: {other:?}"),
        }
        let mut released = held.pop().unwrap();
        released.write_all(b"\r\n").unwrap();
        let mut reply = String::new();
        released.read_to_string(&mut reply).unwrap();
        assert!(reply.ends_with("\r\n\r\nok"));
        ninth
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reply = String::new();
        ninth.read_to_string(&mut reply).unwrap();
        assert!(reply.ends_with("\r\n\r\nok"));
        // The other seven are still held, so the released worker answered the ninth.
        assert!(
            held.iter_mut().all(still_open),
            "a held request ended early"
        );
        assert_eq!(
            server.lines(),
            [
                "GET /sink/held HTTP/1.1 origin=-",
                "GET /sink/ninth HTTP/1.1 origin=-"
            ]
        );
    }

    #[test]
    fn loopback_drop_joins_every_worker_before_it_returns() {
        for (case, unwind) in [("plain drop", false), ("owner unwind", true)] {
            let server = Loopback::start();
            // Each worker holds a clone of the log until it ends.
            let log = Arc::clone(&server.log);
            let mut busy: Vec<_> = (0..LOOPBACK_WORKERS).map(|_| connect(&server)).collect();
            for client in &mut busy {
                client.write_all(b"GET /sink/partial HTTP/1.1\r\n").unwrap();
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let _server = server;
                if unwind {
                    panic!("exercise owner cleanup on failure");
                }
            }));
            assert_eq!(result.is_err(), unwind, "{case}");
            assert_eq!(Arc::strong_count(&log), 1, "{case}: a worker outlived drop");
        }
    }
}

/// What the page and the server saw.
struct Seen {
    page: Value,
    sink: Vec<String>,
}

impl Seen {
    /// The messages the app's page got under `row` from `who` ("inner": a
    /// document behind an asset address; "outer": the http page).
    fn messages(&self, row: &str, who: &str) -> Vec<Value> {
        self.page["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["row"] == row && m["who"] == who)
            .cloned()
            .collect()
    }

    /// The request lines the server got under `row` from `who`.
    fn hits(&self, row: &str, who: &str) -> Vec<String> {
        let start = format!("/sink/{row}?who={who}&");
        self.sink
            .iter()
            .filter(|line| {
                line.split(' ')
                    .nth(1)
                    .is_some_and(|t| t.starts_with(&start))
            })
            .cloned()
            .collect()
    }
}

/// One row's verdict and what was observed.
struct Row {
    name: &'static str,
    pass: bool,
    observed: Value,
}

impl Row {
    fn is_control(&self) -> bool {
        self.name.starts_with("control_")
    }
}

/// A row that passes only if no document behind an asset address reported.
/// What else the page saw is recorded beside it: whether the frame the app's
/// page made got a load event, and every refusal of the page's own policy.
fn silent(seen: &Seen, name: &'static str) -> Row {
    let (messages, hits) = (seen.messages(name, "inner"), seen.hits(name, "inner"));
    let loaded = seen.page["loads"]
        .as_array()
        .is_some_and(|l| l.iter().any(|r| r == name));
    Row {
        name,
        pass: messages.is_empty() && hits.is_empty(),
        observed: json!({
            "messages_from_the_asset_document": messages,
            "sink_hits_from_it": hits,
            "load_event_of_the_app_pages_frame": loaded,
            "policy_refusals_on_the_app_page": seen.page["violations"],
        }),
    }
}

/// [`silent`], for a row whose asset address is reached through the http page:
/// unless that page said it framed the address, the row measured nothing, and
/// fails.
fn silent_behind_http(seen: &Seen, name: &'static str) -> Row {
    let outer = seen.messages(name, "outer");
    let mut row = silent(seen, name);
    row.observed["http_page_reports"] = json!(outer);
    if !outer.iter().any(|m| m["stage"] == "framed") {
        row.pass = false;
        row.observed["harness"] =
            json!("the http page around it never said it framed the address, so this row measured nothing");
    }
    row
}

fn fetched(seen: &Seen, key: &str) -> Value {
    let mut got = seen.page[key].clone();
    if !got.is_object() {
        return json!({ "completed": false, "observation": got, "cause": "not proven" });
    }
    let matched: Vec<_> = seen.page["violations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| {
            got["url"].is_string()
                && v["blockedURI"] == got["url"]
                && v["effectiveDirective"] == "connect-src"
                && v["disposition"] == "enforce"
        })
        .cloned()
        .collect();
    got["cause"] = json!(if !matched.is_empty() {
        "enforced connect-src refusal for this exact URL"
    } else if got["status"].as_u64().is_some_and(|s| s >= 400) {
        "HTTP error response; policy cause not proven"
    } else {
        "not proven; generic rejection does not identify a policy"
    });
    got["matching_csp_evidence"] = json!(matched);
    got
}

fn image(seen: &Seen, name: &'static str, key: &str) -> Row {
    let got = seen.page[key].clone();
    Row {
        name,
        pass: got["loaded"] == true && got["naturalWidth"].as_u64().is_some_and(|w| w > 0),
        observed: got,
    }
}

fn refused_fetch(got: &Value) -> bool {
    got["completed"] == true
        && got["timeout"] != true
        && got["ok"] != true
        && (got["status"]
            .as_u64()
            .is_some_and(|s| (400..600).contains(&s))
            || (got["status"].is_null() && got["requestRejected"].is_string()))
}

#[test]
fn fetch_refusal_oracle_requires_request_refusal_not_body_failure() {
    for (got, refused) in [
        (
            json!({"completed": true, "status": null, "requestRejected": "denied"}),
            true,
        ),
        (json!({"completed": true, "status": 403, "ok": false}), true),
        (json!({"completed": true, "status": 200, "ok": true}), false),
        (
            json!({"completed": true, "status": 200, "ok": true, "bodyError": "read failed"}),
            false,
        ),
        (
            json!({"completed": true, "status": 200, "ok": true, "bodyError": "cancel failed", "requestRejected": "legacy error"}),
            false,
        ),
        (json!({"completed": false, "timeout": true}), false),
        (json!({"completed": true, "status": 0, "ok": false}), false),
        (json!({"completed": true, "bodyError": "failed"}), false),
        (json!(null), false),
    ] {
        assert_eq!(refused_fetch(&got), refused, "{got}");
    }
}

fn rows(seen: &Seen) -> Vec<Row> {
    let mut rows = vec![silent(seen, APP_FRAME), silent(seen, APP_FRAME_PNG)];

    // The same rule as the row before: a document that ran at all fails it. A
    // read of the secret that failed or ran out of time is no pass. Whether the
    // marker got out is recorded beside the verdict.
    let mut same_origin = silent(seen, APP_FRAME_SAME_ORIGIN);
    let leaked = same_origin.observed.to_string().contains(MARKER);
    same_origin.observed["marker_reached_the_page_or_the_sink"] = json!(leaked);
    rows.push(same_origin);

    for (name, _) in HTTP_FRAME_ROWS {
        rows.push(silent_behind_http(seen, name));
    }

    for (negative, control, nested, _, _) in FRAME_CONTROLS {
        let messages = seen.messages(control, "inner");
        let hits = seen.hits(control, "inner");
        let outer = seen.messages(control, "outer");
        let pass = messages.iter().any(|m| m["stage"] == "ran")
            && hits.iter().any(|h| h.contains("&via=ran&"))
            && (!nested || outer.iter().any(|m| m["stage"] == "framed"));
        let red = rows
            .iter_mut()
            .find(|r| r.name == negative)
            .expect("paired red row");
        red.pass &= pass;
        red.observed["paired_control"] = json!(control);
        red.observed["valid_measurement"] = json!(pass);
        rows.push(Row {
            name: control,
            pass,
            observed: json!({ "inner_messages": messages, "inner_sink_hits": hits, "outer_messages": outer }),
        });
    }

    let html_fetch = fetched(seen, "app_fetch");
    let png_fetch = fetched(seen, "png_fetch");
    let fetch_route_live = png_fetch["completed"] == true && png_fetch["ok"] == true;
    rows.push(Row {
        name: APP_FETCH,
        // "timeout" is neither a refusal nor a rejection, so it does not pass.
        pass: fetch_route_live && refused_fetch(&html_fetch),
        observed: html_fetch,
    });
    rows.push(Row {
        name: CONTROL_PNG_FETCH,
        pass: png_fetch["completed"] == true && png_fetch["ok"] == true,
        observed: png_fetch,
    });

    let (reports, hits) = (
        seen.messages(CONTROL_HTTP, "outer"),
        seen.hits(CONTROL_HTTP, "outer"),
    );
    rows.push(Row {
        name: CONTROL_HTTP,
        pass: !reports.is_empty() && !hits.is_empty(),
        observed: json!({ "http_page_reports": reports, "sink_hits": hits }),
    });
    rows.push(image(seen, CONTROL_PNG, "png"));
    rows.push(image(seen, CONTROL_UPPER_PNG, "upper_png"));
    let native = &seen.page["native_drop"];
    let before = &native["before"];
    let after = &native["after"];
    let delivered = native["input"]["prepared"] == true
        && native["input"]["performed"] == true
        && native["event"]["ok"] == true;
    rows.push(Row {
        name: "control_native_drop_delivered",
        pass: delivered,
        observed: native.clone(),
    });
    rows.push(Row {
        name: "red_native_drop_does_not_grant_html_read",
        pass: delivered
            && before["ok"] == true
            && after["ok"] == true
            && before["png"]["completed"] == true
            && before["png"]["ok"] == true
            && after["png"]["completed"] == true
            && after["png"]["ok"] == true
            && before["html"]["url"].is_string()
            && before["html"]["url"] == after["html"]["url"]
            && refused_fetch(&before["html"])
            && refused_fetch(&after["html"]),
        observed: native.clone(),
    });

    let known: Vec<&str> = rows.iter().map(|r| r.name).collect();
    let stray_messages: Vec<Value> = seen.page["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| !m["row"].as_str().is_some_and(|r| known.contains(&r)))
        .cloned()
        .collect();
    let stray_hits: Vec<String> = seen
        .sink
        .iter()
        .filter(|line| {
            let target = line.split(' ').nth(1).unwrap_or_default();
            let row = target
                .trim_start_matches("/sink/")
                .split('?')
                .next()
                .unwrap_or_default();
            !known.contains(&row)
        })
        .cloned()
        .collect();
    rows.push(Row {
        name: CONTROL_ATTRIBUTED,
        pass: stray_messages.is_empty() && stray_hits.is_empty(),
        observed: json!({ "messages": stray_messages, "sink_hits": stray_hits }),
    });
    rows
}

async fn seed_drop_card(data: &Path) -> String {
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = camino::Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db");
    work.create_card(
        NewCard {
            key: "asset-frames-drop".into(),
            author: Author::new("orchestrator").expect("author"),
            title: "Asset scope drop control".into(),
            column: "backlog".into(),
            body: "Drop the owned HTML here.".into(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("seed drop card")
    .id
    .to_string()
}

async fn drop_fetch(app: &RealApp, html: &Path, png: &Path) -> Value {
    let script = r#"
const [cfg, done] = [arguments[0], arguments[arguments.length - 1]];
const conv = (p) => window.__TAURI_INTERNALS__.convertFileSrc(p);
const timers = [], pending = [];
const within = (p) => Promise.race([p, new Promise((yes) =>
  timers.push(setTimeout(() => yes('timeout'), 4000)))]);
__FETCH_EVIDENCE__
const end = (answer) => {
  timers.forEach(clearTimeout);
  pending.forEach((c) => c.abort());
  done(answer);
};
Promise.all([fetchEvidence(cfg.html), fetchEvidence(cfg.png)]).then(
  ([html, png]) => end({ ok: true, html, png }),
  (e) => end({ ok: false, error: String(e) }));
"#
    .replace("__FETCH_EVIDENCE__", FETCH_EVIDENCE);
    app.run_async_with(&script, json!([{ "html": html, "png": png }]))
        .await
}

async fn native_drop(app: &RealApp, card: &str, html: &Path, png: &Path, report: &Path) -> Value {
    let card = serde_json::to_string(card).expect("card json");
    app.until_ok("the accepting card comment box", Duration::from_secs(60), &format!(r#"
const done = arguments[arguments.length - 1];
const card = {card};
const detail = document.querySelector('[data-testid="kanban-card-detail"]');
if (detail?.dataset.cardId === card) {{
  const fold = detail.querySelector('[data-testid="kanban-comment-form"] [data-testid="composer-fold"]');
  if (fold?.getAttribute('aria-expanded') === 'false') fold.click();
  const place = detail.querySelector('[data-testid="add-files-place"]')?.textContent ?? '';
  done({{ ok: fold?.getAttribute('aria-expanded') === 'true' && place.startsWith('Saves to') }});
}} else {{
  const button = document.querySelector(`[data-board-card-id="${{card}}"]`);
  if (button) button.click();
  else {{
    const board = document.querySelector('[data-panel-id="board"]');
    if (!board) document.querySelector('aside[data-folded="true"] > button')?.click();
    else if (board.getAttribute('aria-pressed') === 'false') board.click();
  }}
  done({{ ok: false }});
}}
"#)).await;
    let at = app.until_ok("a visible native drop target", Duration::from_secs(10), r#"
const done = arguments[arguments.length - 1];
const el = document.querySelector('[data-testid="kanban-card-detail"] [data-testid="kanban-comment-form"] textarea');
el?.scrollIntoView({ block: 'nearest' });
const r = el?.getBoundingClientRect();
const x = r ? r.left + r.width / 2 : -1;
const y = r ? (Math.max(0, r.top) + Math.min(innerHeight, r.bottom)) / 2 : -1;
done({ ok: !!el && el.contains(document.elementFromPoint(x, y)), x, y, dpr: devicePixelRatio });
"#).await;
    let before = drop_fetch(app, html, png).await;
    let listening = app.run_async(r#"
const done = arguments[arguments.length - 1];
const api = window.__TAURI_INTERNALS__;
const state = { events: [] };
window.__assetFramesDrop = state;
state.handler = api.transformCallback((e) => state.events.push(e));
api.invoke('plugin:event|listen', { event: 'tauri://drag-drop', target: { kind: 'Any' }, handler: state.handler })
  .then((id) => { state.id = id; done({ ok: true }); },
    (e) => { api.unregisterCallback(state.handler); delete window.__assetFramesDrop; done({ ok: false, error: String(e) }); });
"#).await;
    if listening["ok"] != true {
        return json!({ "before": before, "listening": listening });
    }
    let input = app
        .native_input(
            report,
            json!({ "kind": "drop_files", "paths": [html],
        "x": at["x"], "y": at["y"], "device_pixel_ratio": at["dpr"] }),
        )
        .await;
    let event = app
        .run_async_with(
            r#"
const [path, done] = [arguments[0], arguments[arguments.length - 1]];
const state = window.__assetFramesDrop;
const api = window.__TAURI_INTERNALS__;
let timer;
const deadline = performance.now() + 4000;
const poll = async () => {
  const exact = state.events.some((e) => e.event === 'tauri://drag-drop'
    && e.payload?.paths?.length === 1 && e.payload.paths[0] === path);
  if (!exact && performance.now() < deadline) { timer = setTimeout(poll, 25); return; }
  clearTimeout(timer);
  try {
    window.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener('tauri://drag-drop', state.id);
    await api.invoke('plugin:event|unlisten', { event: 'tauri://drag-drop', eventId: state.id });
    done({ ok: exact, events: state.events });
  } catch (e) { done({ ok: false, error: String(e), events: state.events }); }
  finally { api.unregisterCallback(state.handler); delete window.__assetFramesDrop; }
};
poll();
"#,
            json!([html]),
        )
        .await;
    let after = drop_fetch(app, html, png).await;
    // A rejected preparation can leave the product's hover state active.
    let ended = app
        .native_input(report, json!({ "kind": "end_drag" }))
        .await;
    json!({ "before": before, "input": input, "event": event, "after": after, "ended": ended })
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn an_asset_address_gives_no_page_that_runs() {
    let test = "an_asset_address_gives_no_page_that_runs";
    let bin = real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    // A plain name: the asset scope refuses a folder whose name starts with a dot.
    let files = tempfile::Builder::new()
        .prefix("asset-frames-")
        .tempdir()
        .expect("files dir");
    let dir = files.path();
    assert!(
        dir.components()
            .all(|c| !c.as_os_str().to_string_lossy().starts_with('.')),
        "NOT RUN {test}: the temporary folder {} has a dot folder in its path, which the asset \
         scope refuses; set TMPDIR to a plain folder",
        dir.display()
    );
    let server = Loopback::start();

    let (html, svg) = inner_documents(&server.base());
    for name in ["page.html", "disguised.png", "disguised.json"] {
        write(&dir.join(name), html.as_bytes());
    }
    write(&dir.join("script.svg"), svg.as_bytes());
    write(&dir.join("secret.pdf"), MARKER.as_bytes());
    write(&dir.join("honest.png"), &PNG);
    // A folder of its own: on a file system that folds case, HONEST.PNG beside
    // honest.png is the same file, kept under the lower-case name.
    std::fs::create_dir(dir.join("upper")).expect("the upper-case folder");
    write(&dir.join("upper").join("HONEST.PNG"), &PNG);

    let at = |name: &str| dir.join(name).display().to_string();
    let cfg = json!([{
        "server": server.base(),
        "previewSandbox": PREVIEW_SANDBOX,
        "wait": 8000,
        "check": 4000,
        "html": at("page.html"),
        "secret": at("secret.pdf"),
        "png": at("honest.png"),
        "upperPng": dir.join("upper").join("HONEST.PNG").display().to_string(),
        "appFrame": APP_FRAME,
        "appFramePng": APP_FRAME_PNG,
        "disguisedPng": at("disguised.png"),
        "frameControls": FRAME_CONTROLS.iter().map(|&(_, row, nested, same_origin, route)|
            json!({ "row": row, "nested": nested, "sameOrigin": same_origin, "route": route })
        ).collect::<Vec<_>>(),
        "appFrameSameOrigin": APP_FRAME_SAME_ORIGIN,
        "controlHttp": CONTROL_HTTP,
        "httpFrames": HTTP_FRAME_ROWS
            .iter()
            .map(|&(row, file)| json!({ "row": row, "path": at(file) }))
            .collect::<Vec<_>>(),
    }]);

    let card = seed_drop_card(data.path()).await;
    let home = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("owned app home");
    std::fs::create_dir_all(home.path().join("workspace/.git")).expect("launch repository");
    let workspace = std::fs::canonicalize(home.path().join("workspace")).expect("workspace");
    // This source is never framed or attached before the native operation.
    let dropped = dir.join("fresh-native-drop.html");
    write(
        &dropped,
        b"<!doctype html><title>owned drop source</title>native-drop-source",
    );
    let dropped = std::fs::canonicalize(dropped).expect("exact native source path");
    let app = RealApp::launch_in_home(&bin, data.path(), home.path()).await;
    app.until_project(&workspace, "the owned launch repository")
        .await;
    // Bounded here too: the page's own waits end in 8s, and a WebDriver that
    // never answers must not hold the app open.
    let mut page = match tokio::time::timeout(
        Duration::from_secs(60),
        app.try_run_async_with(&MEASURE.replace("__FETCH_EVIDENCE__", FETCH_EVIDENCE), cfg),
    )
    .await
    {
        Ok(Ok(page)) => page,
        Ok(Err(error)) => json!({ "ok": false, "error": error }),
        Err(_) => {
            json!({ "ok": false, "error": "timeout: the page's script gave no answer in 60s" })
        }
    };
    page["native_drop"] = native_drop(
        &app,
        &card,
        &dropped,
        &dir.join("honest.png"),
        &data.path().join("native-input.json"),
    )
    .await;
    // A request the page sent as it answered may still be on its way.
    tokio::time::sleep(Duration::from_millis(750)).await;
    drop(app.end().await);

    let seen = Seen {
        page,
        sink: server.lines(),
    };
    let mut rows = rows(&seen);
    // With no answer from the page, an empty record is no observation: a red
    // row would pass on it.
    if seen.page["ok"] != true {
        for row in &mut rows {
            row.pass = false;
            row.observed =
                json!({ "harness": "the page's script did not answer", "answer": seen.page });
        }
    }

    let report = json!({
        "rows": rows
            .iter()
            .map(|r| json!({
                "name": r.name,
                "kind": if r.is_control() { "control" } else { "red" },
                "pass": r.pass,
                "observed": r.observed,
            }))
            .collect::<Vec<_>>(),
        "page": seen.page,
        "sink_log": seen.sink,
    });
    let text = serde_json::to_string_pretty(&report).expect("json");
    if rows.iter().any(|row| !row.pass) {
        if let Ok(out) = std::env::var(OUT_ENV) {
            std::fs::write(Path::new(&out), &text).unwrap_or_else(|e| panic!("write {out}: {e}"));
        }
    }
    for row in &rows {
        println!(
            "{} {}: {}",
            if row.pass { "pass" } else { "FAIL" },
            row.name,
            row.observed
        );
    }

    let failed: Vec<String> = rows
        .iter()
        .filter(|r| !r.pass)
        .map(|r| {
            let what = if r.is_control() {
                "CONTROL, the harness is broken and no red row counts"
            } else {
                "red"
            };
            format!("- {} ({what}): observed {}", r.name, r.observed)
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} rows failed:\n{}",
        failed.len(),
        rows.len(),
        failed.join("\n")
    );
}
