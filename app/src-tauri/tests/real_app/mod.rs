//! Launches the REAL desktop app built with `--features wdio` and talks W3C
//! WebDriver to the server it runs inside itself. macOS ships no WKWebView
//! WebDriver, so this is the only way a test reaches the real window, webview
//! and `invoke()`.
//!
//! The app starts in the BACKGROUND (`background::launch`): its window shows
//! behind the developer's work and never takes his keyboard.

#![allow(dead_code)]

pub(crate) use crate::background;
pub mod clipboard;

use std::path::Path;
use std::time::{Duration, Instant};

use background::free_port;
pub use background::Reaped;

/// This package's dir as the test runner names it (`background::manifest_dir`).
pub fn manifest_dir() -> std::path::PathBuf {
    background::manifest_dir()
}

/// Drop fixtures must be outside system temp: files in temp are copied on
/// drop. Hosted builds can use Cargo's local folder, external lanes cannot.
pub fn fixture_root() -> &'static Path {
    let cargo = Path::new(env!("CARGO_TARGET_TMPDIR"));
    #[cfg(target_os = "macos")]
    if !background::internal_path(cargo) {
        let dir = background::shared_dir();
        assert!(
            !dir.starts_with(std::env::temp_dir()),
            "set CASCADE_SCRATCH_ROOT to internal test storage outside system temp"
        );
        return dir;
    }
    cargo
}

/// Path to a binary built with `--features wdio`.
pub const BIN_ENV: &str = "HYLLA_REALAPP_BIN";

/// Panics as an owned deadline that ran out, led by the shared marker
/// (`app/tests/fixture-bound-protocol.json`). It is the only panic the gate's
/// load-flake step reads as a timeout (`xtask/src/gate_flakes.rs`), so only a
/// deadline this harness owns may raise it, never a wrong value.
pub fn bound_expired(detail: &str) -> ! {
    let protocol: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixture-bound-protocol.json"))
            .expect("the fixture bound wire declaration");
    let marker = protocol["timeout"].as_str().expect("its timeout marker");
    panic!(
        "{marker}: {}",
        detail.replace(marker, "fixture bound expiry")
    )
}

/// The wdio binary. An opt-in test is `#[ignore]`d, so a default run reports it
/// SKIPPED; one asked for with `--run-ignored` must run, so a missing binary
/// fails it as NOT RUN rather than passing it.
pub fn wdio_bin(test: &str) -> String {
    std::env::var(BIN_ENV).unwrap_or_else(|_| {
        panic!("NOT RUN {test}: set {BIN_ENV} to a binary built with --features wdio")
    })
}

/// The bundle id a launch runs as.
enum As<'a> {
    /// The next one this test mints.
    Next,
    /// One this test minted, claimed afresh.
    Id(&'a str),
    /// One an earlier launch handed over, its claim still held.
    #[cfg(target_os = "macos")]
    Held(background::HeldId),
}

/// One running app and one WebDriver session on it.
pub struct RealApp {
    pub app: Reaped,
    client: reqwest::Client,
    base: String,
    session: String,
}

impl RealApp {
    /// Starts `bin` on `data_dir` and opens a session once its WebDriver answers.
    /// The app gets a home of its own, removed when it stops.
    pub async fn launch(bin: &str, data_dir: &Path) -> Self {
        Self::start(bin, data_dir, As::Next, None).await
    }

    /// Starts a quit fixture whose caller retains its directories until verified teardown.
    pub async fn launch_quit(bin: &str, data: &Path, home: &Path) -> Self {
        Self::start_with(bin, data, As::Next, Some(home), true, &[]).await
    }

    /// [`Self::launch`] with `env` added to the app's environment, for a
    /// `wdio` fault the app reads once at start.
    pub async fn launch_with_env(
        bin: &str,
        data_dir: &Path,
        env: &[(&'static str, String)],
    ) -> Self {
        Self::start_with(bin, data_dir, As::Next, None, false, env).await
    }

    /// [`Self::launch`] under the bundle id `id`, which must be one
    /// [`background::next_launch_id`] minted.
    #[cfg(target_os = "macos")]
    pub async fn launch_as(bin: &str, data_dir: &Path, id: &str) -> Self {
        Self::start(bin, data_dir, As::Id(id), None).await
    }

    /// [`Self::launch`] with `home` as the app's HOME, which the caller owns
    /// and which outlives the app. A relaunch on the same data dir needs it:
    /// the app restores its saved tabs, whose folders are in the first
    /// launch's home, and a home made per launch is gone by then.
    pub async fn launch_in_home(bin: &str, data_dir: &Path, home: &Path) -> Self {
        Self::start(bin, data_dir, As::Next, Some(home)).await
    }

    /// Starts `bin` again after `before` has exited by itself, on the same
    /// data dir, home and bundle id. WebKit keeps a page's localStorage under
    /// the bundle id, and each launch mints a new one, so only this relaunch
    /// sees what the first launch's page stored.
    #[cfg(target_os = "macos")]
    pub async fn relaunch(bin: &str, data_dir: &Path, before: Reaped) -> Self {
        // Not dropped: the drop removes what macOS keeps under the id, the
        // web view's store among it. Its claim on the id passes to this
        // launch, whose drop clears the id's state.
        let quit = before.quit_fixture();
        let held = before.hand_over();
        let id = held.id().to_owned();
        let home = held.home().to_path_buf();
        // LaunchServices lists a quit app under its id, pid and all, for a
        // moment after the process is gone, and a launch under the id refuses
        // while it does.
        let deadline = Instant::now() + Duration::from_secs(30);
        while !background::app_pids(&id).is_empty() {
            assert!(
                Instant::now() < deadline,
                "LaunchServices still lists {id} 30s after it quit"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Self::start_with(bin, data_dir, As::Held(held), Some(&home), quit, &[]).await
    }

    async fn start(bin: &str, data_dir: &Path, id: As<'_>, home: Option<&Path>) -> Self {
        Self::start_with(bin, data_dir, id, home, false, &[]).await
    }

    async fn start_with(
        bin: &str,
        data_dir: &Path,
        id: As<'_>,
        home: Option<&Path>,
        quit: bool,
        extra_env: &[(&'static str, String)],
    ) -> Self {
        let started = Instant::now();
        let port = free_port();
        let base = format!("http://127.0.0.1:{port}");
        let mut env = vec![
            ("TAURI_WEBDRIVER_PORT", port.to_string()),
            ("HYLLA_DATA_DIR", data_dir.display().to_string()),
        ];
        if quit {
            env.push(("HYLLA_WDIO_QUIT_FIXTURE", "1".to_owned()));
        }
        env.extend(extra_env.iter().cloned());
        if let Some(home) = home {
            env.push(("HOME", home.display().to_string()));
        }
        #[cfg(target_os = "macos")]
        let mut app = match id {
            As::Held(held) => background::launch_held(
                Path::new(bin),
                &env,
                None,
                held,
                background::FirstLook::AtOnce,
            ),
            As::Id(id) => background::launch_as(Path::new(bin), &env, None, id),
            As::Next => background::launch(Path::new(bin), &env, None),
        };
        #[cfg(not(target_os = "macos"))]
        let mut app = {
            assert!(
                matches!(id, As::Next),
                "only a macOS launch has a bundle id"
            );
            background::launch(Path::new(bin), &env, None)
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("client");
        wait_for_status(&client, &base, &mut app).await;
        let session_requested = started.elapsed();
        let url = format!("{base}/session");
        let response = client
            .post(&url)
            .header("content-type", "application/json")
            .body(
                serde_json::json!({ "capabilities": { "alwaysMatch": {}, "firstMatch": [{}] } })
                    .to_string(),
            )
            .send()
            .await
            .unwrap_or_else(|error| {
                // Capture before Reaped drops the owned app and its default log.
                let pid = app.pid;
                let alive = app.alive();
                eprintln!(
                    "session-create failed: pid={pid:?} bundle={:?} alive={alive} error={error:?}\napp output:\n{}",
                    app.bundle_id(),
                    app.output()
                );
                request_failed(&format!("POST {url}"), &error)
            });
        let text = response
            .text()
            .await
            .unwrap_or_else(|error| request_failed(&format!("POST {url} body"), &error));
        let session: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("POST {url} -> {text}: {error}"));
        let session = session["value"]["sessionId"]
            .as_str()
            .unwrap_or_else(|| {
                panic!(
                    "no sessionId in {session}; requested {session_requested:?} after launch began, \
                     answered at {:?}\napp output:\n{}",
                    started.elapsed(),
                    app.output()
                )
            })
            .to_owned();
        let mut real = Self {
            app,
            client,
            base,
            session,
        };
        // WebDriver answers before the window has loaded the app's page, and a
        // page with no IPC bridge yet fails a test's first `invoke`.
        let within = Duration::from_secs(60);
        let deadline = Instant::now() + within;
        loop {
            let value = real
                .run_async(
                    "const done = arguments[arguments.length - 1];
                     done({ ok: document.readyState === 'complete'
                         && typeof window.__TAURI_INTERNALS__?.invoke === 'function',
                       url: location.href, state: document.readyState });",
                )
                .await;
            if value["ok"] == serde_json::Value::Bool(true) {
                break;
            }
            if Instant::now() >= deadline {
                // Capture before Reaped drops the owned app and its default log.
                let pid = real.app.pid;
                let alive = real.app.alive();
                eprintln!(
                    "page-readiness failed: pid={pid:?} bundle={:?} alive={alive}\napp output:\n{}",
                    real.app.bundle_id(),
                    real.app.output()
                );
                until_ok_expired(
                    &format!("the app's page and its IPC bridge: not within {within:?}"),
                    &value,
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        real
    }

    /// Scrolls the page by `dy` at viewport point (`x`, `y`) through this
    /// app's WebDriver session, never the host's pointer.
    pub async fn wheel(&self, x: i64, y: i64, dy: i64) {
        let payload = serde_json::json!({"actions":[{"type":"wheel","id":"thread-wheel","actions":[{"type":"scroll","origin":"viewport","x":x,"y":y,"deltaX":0,"deltaY":dy,"duration":200}]}]});
        // A string body: the tests' reqwest is built without its `json` feature.
        let response = self
            .client
            .post(format!("{}/session/{}/actions", self.base, self.session))
            .header("Content-Type", "application/json")
            .body(payload.to_string())
            .send()
            .await
            .expect("send wheel action");
        let status = response.status();
        let text = response.text().await.expect("wheel response");
        let value: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|_| panic!("wheel response: {status} {text}"));
        assert!(
            status.is_success() && value.pointer("/value/error").is_none(),
            "wheel action: {status} {value}"
        );
    }

    /// The app's WebDriver, `http://127.0.0.1:<port>`, for a client of its own.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Runs `script` in the page with WebDriver's async arm; the script hands
    /// its answer to the callback it receives last.
    pub async fn run_async(&self, script: &str) -> serde_json::Value {
        self.run_async_with(script, serde_json::json!([])).await
    }

    /// [`Self::run_async`] with `args` as the script's leading arguments.
    pub async fn run(&self, script: &str) -> serde_json::Value {
        let answer = post_json(
            &self.client,
            format!("{}/session/{}/execute/sync", self.base, self.session),
            serde_json::json!({ "script": script, "args": [] }),
        )
        .await;
        answer["value"].clone()
    }

    pub async fn run_async_with(&self, script: &str, args: serde_json::Value) -> serde_json::Value {
        let answer = post_json(
            &self.client,
            format!("{}/session/{}/execute/async", self.base, self.session),
            serde_json::json!({ "script": script, "args": args }),
        )
        .await;
        answer["value"].clone()
    }

    /// [`Self::run_async_with`], with a WebDriver that stops answering
    /// reported, not panicked on: for a script that may end the app.
    pub async fn try_run_async_with(
        &self,
        script: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let url = format!("{}/session/{}/execute/async", self.base, self.session);
        let sent = self
            .client
            .post(&url)
            .header("content-type", "application/json")
            .body(serde_json::json!({ "script": script, "args": args }).to_string())
            .send()
            .await
            .map_err(|e| format!("POST {url}: {e}"))?;
        let text = sent
            .text()
            .await
            .map_err(|e| format!("POST {url} body: {e}"))?;
        let answer: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("POST {url} -> {text}: {e}"))?;
        Ok(answer["value"].clone())
    }

    /// Re-runs `script` until its answer carries `"ok": true`, or panics with
    /// the last answer once `within` has passed ([`until_ok_expired`]).
    pub async fn until_ok(&self, what: &str, within: Duration, script: &str) -> serde_json::Value {
        let deadline = Instant::now() + within;
        loop {
            let value = self.run_async(script).await;
            if value["ok"] == serde_json::Value::Bool(true) {
                return value;
            }
            if Instant::now() >= deadline {
                until_ok_expired(&format!("{what}: not within {within:?}"), &value);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Sends `input` through AppKit (`src/wdio_native.rs`): WebDriver's own
    /// actions are page events and never reach WebKit's key equivalents or
    /// menus. Returns what AppKit reported, read from `report`.
    pub async fn native_input(&self, report: &Path, input: serde_json::Value) -> serde_json::Value {
        // A report left from an earlier input would be read as this one's.
        let _ = std::fs::remove_file(report);
        let asked = self
            .run_async_with(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
                   { event: 'wdio-native-input', payload: { input: arguments[0], report: arguments[1] } })
                   .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
                serde_json::json!([input, report.display().to_string()]),
            )
            .await;
        assert_eq!(asked["ok"], serde_json::Value::Bool(true), "{asked}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(text) = std::fs::read_to_string(report) {
                let answer: serde_json::Value = serde_json::from_str(&text).expect("report json");
                assert!(answer.get("error").is_none(), "native input: {answer}");
                return answer;
            }
            assert!(Instant::now() < deadline, "native input {input}: no report");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The project the desktop has open, as `hylla_open_project` answers.
    pub async fn opened_project(&self) -> Option<String> {
        let answer = self
            .run_async(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('hylla_open_project')
                   .then((open) => done({ ok: true, open }), (e) => done({ ok: false, error: String(e) }));",
            )
            .await;
        assert_eq!(answer["ok"], serde_json::Value::Bool(true), "{answer}");
        answer["open"]["project"].as_str().map(str::to_owned)
    }

    /// Makes `dir`, the folder the app's terminal works in, a repository, as
    /// `git init` does, and panics unless the app opens it as the project the
    /// next time its window comes back, with nothing else done.
    ///
    /// The terminal's folder is offered at launch, refused while it is no
    /// repository, and offered again when the window comes back. The window's
    /// `focus` event is raised in the page: making the real window key would
    /// take the developer's keyboard, which no test may do.
    pub async fn make_repository_and_come_back(&self, dir: &Path) {
        let want = dir.display().to_string();
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("a named folder")
            .to_owned();
        // The terminal works in `dir`: the window is titled after its name,
        // and the tab the app saves names its whole path. The name alone
        // matched a restored tab whose folder, of the same name, was gone.
        self.until_ok(
            "the terminal works in the folder",
            Duration::from_secs(30),
            &format!(
                "const done = arguments[arguments.length - 1];
                 const name = {};
                 const want = {};
                 window.__TAURI_INTERNALS__.invoke('hylla_app_store_entries', {{ store: 'spaces' }}).then((entries) => {{
                   const saved = new Map(entries);
                   const state = saved.get('state:' + saved.get('activeId'));
                   const tabs = (state?.tabs ?? []).filter((t) => t.kind === 'terminal');
                   const tab = state?.tabs?.[state.activeTabIndex]?.kind === 'terminal'
                     ? state.tabs[state.activeTabIndex] : tabs[0];
                   const leaves = (node) => node?.kind === 'leaf' ? [node] : (node?.children ?? []).flatMap(leaves);
                   const all = leaves(tab?.tree);
                   const cwd = (all.find((l) => l.active) ?? all[0])?.cwd ?? null;
                   done({{ ok: document.title.startsWith(name) && cwd === want, title: document.title, cwd }});
                 }}, (e) => done({{ ok: false, error: String(e) }}));",
                serde_json::to_string(&name).expect("json"),
                serde_json::to_string(&want).expect("json")
            ),
        )
        .await;
        // Wait for the folder's offer to be answered, and refused: an offer
        // still on its way when `.git` appears would open it, with no moment
        // offering it again. The launch offer may have gone before this can
        // watch it, so the page is told its window came back until an offer
        // it watched comes back refused; the page offers the folder again
        // only once its last offer was refused, so none is then on its way.
        // Offers are watched on `fetch`, which Tauri's IPC calls by name for
        // each command (`ipc://localhost/<command>`): its `invoke` is a
        // property that cannot be replaced.
        self.until_ok(
            "the folder was offered and refused",
            Duration::from_secs(30),
            &format!(
                "const done = arguments[arguments.length - 1];
                 const want = {};
                 const w = window;
                 if (!w.__realappOffers) {{
                   const inner = w.fetch.bind(w);
                   w.__realappOffers = [];
                   w.fetch = (url, init) => {{
                     const sent = inner(url, init);
                     if (String(url).endsWith('/hylla_open_project_set')) {{
                       let dir = null;
                       try {{ dir = JSON.parse(init?.body ?? 'null')?.dir ?? null; }} catch {{}}
                       const offer = {{ dir, state: 'on its way' }};
                       w.__realappOffers.push(offer);
                       sent.then((r) => r.clone().json().then((body) => {{
                         offer.state = r.headers.get('Tauri-Response') === 'ok' ? 'opened'
                           : body?.choose_project === true ? 'refused' : 'failed: ' + JSON.stringify(body);
                       }}), (e) => {{ offer.state = 'failed: ' + String(e); }});
                     }}
                     return sent;
                   }};
                 }}
                 const offers = w.__realappOffers.filter((o) => o.dir === want);
                 const failed = offers.find((o) => o.state !== 'refused' && o.state !== 'on its way');
                 if (failed) {{ done({{ ok: false, error: failed.state, offers }}); return; }}
                 if (offers.some((o) => o.state === 'refused')) {{ done({{ ok: true, offers }}); return; }}
                 if (!offers.some((o) => o.state === 'on its way')) w.dispatchEvent(new Event('focus'));
                 done({{ ok: false, offers }});",
                serde_json::to_string(&want).expect("json")
            ),
        )
        .await;
        let before = self.opened_project().await;
        assert_ne!(
            before.as_deref(),
            Some(want.as_str()),
            "{want} opened before it was a repository"
        );
        std::fs::create_dir_all(dir.join(".git")).expect("a repository");
        let raised = self
            .run_async(
                "const done = arguments[arguments.length - 1];
                 window.dispatchEvent(new Event('focus'));
                 done({ ok: true });",
            )
            .await;
        assert_eq!(raised["ok"], serde_json::Value::Bool(true), "{raised}");
        self.until_project(dir, "the window came back").await;
    }

    /// Panics unless the app has `dir` open as its project within 20 s;
    /// `after` says what should have opened it.
    pub async fn until_project(&self, dir: &Path, after: &str) {
        let want = dir.display().to_string();
        let within = Duration::from_secs(20);
        let deadline = Instant::now() + within;
        let first = self.opened_project().await;
        loop {
            let open = self.opened_project().await;
            if open.as_deref() == Some(want.as_str()) {
                return;
            }
            if Instant::now() >= deadline {
                project_wait_expired(
                    &format!("{after} and {want} is not the project within {within:?}"),
                    first.as_deref(),
                    open.as_deref(),
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Writes the real window's pixels to `path`.
    ///
    /// Refuses when the page is not visible: WebKit stops painting a hidden or
    /// occluded window, so its pixels would show an earlier state than the DOM
    /// the test just asserted on.
    pub async fn screenshot(&self, path: &Path) {
        let seen = self
            .run_async(
                "const done = arguments[arguments.length - 1];
                 requestAnimationFrame(() => done({ visibility: document.visibilityState }));
                 setTimeout(() => done({ visibility: document.visibilityState, painted: false }), 2000);",
            )
            .await;
        assert!(
            seen["visibility"] == "visible" && seen.get("painted").is_none(),
            "the window is not painting ({seen}); a screenshot now would show a stale frame. \
             Uncover some of its window and re-run; never bring it to the front."
        );
        let b64 = self.window_png_b64().await;
        std::fs::write(path, decode_b64(&b64)).expect("write screenshot");
        println!("screenshot: {}", path.display());
    }

    /// Drives the window labelled `handle` from now on (W3C Switch To
    /// Window), once it is open: a window just asked for opens a moment later.
    pub async fn switch_to(&self, handle: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let body = self
                .client
                .get(format!(
                    "{}/session/{}/window/handles",
                    self.base, self.session
                ))
                .send()
                .await
                .expect("window handles")
                .text()
                .await
                .expect("window handles body");
            let handles: serde_json::Value =
                serde_json::from_str(&body).expect("window handles json");
            if handles["value"]
                .as_array()
                .is_some_and(|hs| hs.iter().any(|h| h == handle))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no window {handle} within 20s: {handles}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        post_json(
            &self.client,
            format!("{}/session/{}/window", self.base, self.session),
            serde_json::json!({ "handle": handle }),
        )
        .await;
    }

    /// The window's pixels as WebDriver hands them over, a base64 PNG, with no
    /// check that the window paints: for a test whose subject is that check.
    pub async fn window_png_b64(&self) -> String {
        let body = self
            .client
            .get(format!("{}/session/{}/screenshot", self.base, self.session))
            .send()
            .await
            .expect("screenshot")
            .text()
            .await
            .expect("screenshot body");
        let encoded: serde_json::Value = serde_json::from_str(&body).expect("screenshot json");
        encoded["value"]
            .as_str()
            .expect("screenshot base64")
            .to_owned()
    }

    /// Ends the session; the app stops when this value drops.
    pub async fn end(self) -> Reaped {
        // Best effort: the app is killed on drop whether or not this lands.
        let _ = self
            .client
            .delete(format!("{}/session/{}", self.base, self.session))
            .send()
            .await;
        self.app
    }
}

/// Where the specs write the screenshots they take, when set. Read them.
pub const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

/// Longer than every spec's own timeouts together; a run past it is stuck.
const SPEC_RUN_LIMIT: Duration = Duration::from_secs(900);

/// Runs the vitest `specs` (relative to `app/`) against one app of their own,
/// started in the background on a throwaway home and data dir and stopped
/// after. Every spec must run and every test in it pass: a spec's own SKIP is
/// a spec that saw no app, and proved nothing.
///
/// WHY one app per call and not one for every spec: vitest runs spec files in
/// parallel, and two specs driving one app's focus, windows and AppKit keys at
/// once break each other.
pub async fn run_specs(test: &str, specs: &[&str]) {
    run_specs_as(test, specs, Writer::None).await;
}

/// Who besides the person changes what the specs read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// Nobody: the specs drive the app alone.
    None,
    /// An orchestrator, through `hylla serve` on the app's own data dir, as
    /// the board specs write cards, questions and comments. The CLI is the
    /// app binary itself under the name `hylla`, as "Install hylla command"
    /// links it (`src/main.rs`), so it is built from the same tree.
    Orchestrator,
}

/// [`run_specs`], with `writer` given what it needs: for an orchestrator,
/// `HYLLA_REALAPP_DATA_DIR` (the app's data dir) and `HYLLA_REALAPP_CLI`.
pub async fn run_specs_as(test: &str, specs: &[&str], writer: Writer) {
    let data = tempfile::tempdir().expect("data dir");
    run_specs_in(test, specs, data.path(), &[], writer, Ending::Runs, None).await;
}

/// A diagnostic selects one exact case without weakening the full-suite check.
pub async fn run_case_as(test: &str, spec: &str, case: &str, writer: Writer) {
    let data = tempfile::tempdir().expect("data dir");
    run_specs_in(
        test,
        &[spec],
        data.path(),
        &[],
        writer,
        Ending::Runs,
        Some(case),
    )
    .await;
}

/// [`run_specs`] on `data`, a data dir the caller has already seeded, with
/// `env` set for the specs as well.
pub async fn run_specs_on(test: &str, specs: &[&str], data: &Path, env: &[(&str, &Path)]) {
    run_specs_in(test, specs, data, env, Writer::None, Ending::Runs, None).await;
}

/// [`run_specs_as`] on `data`, a data dir the caller has already seeded.
pub async fn run_specs_on_as(test: &str, specs: &[&str], data: &Path, writer: Writer) {
    run_specs_in(test, specs, data, &[], writer, Ending::Runs, None).await;
}

/// [`run_specs`] for specs that end the app themselves, as an install's
/// update does: the app must be gone when they finish. They are given its data
/// directory as `HYLLA_REALAPP_DATA_DIR`.
pub async fn run_specs_quitting(test: &str, specs: &[&str]) {
    let data = tempfile::tempdir().expect("data dir");
    let env = [("HYLLA_REALAPP_DATA_DIR", data.path())];
    run_specs_in(
        test,
        specs,
        data.path(),
        &env,
        Writer::None,
        Ending::Quits,
        None,
    )
    .await;
}

/// How the app stands once the specs finish.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// Still running: a spec that ended it failed.
    Runs,
    /// Gone: the specs end it, and one still running failed.
    Quits,
}

/// How long a fresh app's page is given to become visible.
const VISIBLE_WITHIN: Duration = Duration::from_secs(10);

/// Why specs cannot run on a page whose `document.visibilityState` is
/// `state`, or `None` when they can. WebKit freezes animations in a hidden
/// page, so a popover or dialog that closes never leaves it, and every spec
/// after the first fails far from that cause.
pub fn hidden_page_refusal(test: &str, state: &serde_json::Value) -> Option<String> {
    (state != "visible").then(|| {
        format!(
            "{test}: NOT RUN: the test app's page is not visible (document.visibilityState is \
             {state}). WebKit freezes animations in a hidden page, so a popover or dialog that \
             closes stays drawn, and the specs would fail on that. Make the test window \
             visible on a screen and run again."
        )
    })
}

/// Waits for `app`'s page to be visible, and fails at once naming it when it
/// does not become so.
async fn require_visible(app: &RealApp, test: &str) {
    let deadline = Instant::now() + VISIBLE_WITHIN;
    loop {
        let state = app.run("return document.visibilityState").await;
        let Some(refusal) = hidden_page_refusal(test, &state) else {
            return;
        };
        if Instant::now() > deadline {
            panic!("{refusal}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn run_specs_in(
    test: &str,
    specs: &[&str],
    data: &Path,
    env: &[(&str, &Path)],
    writer: Writer,
    ending: Ending,
    case: Option<&str>,
) {
    let bin = wdio_bin(test);
    println!("{test}: fresh spec launch starting: {specs:?}");
    let app = RealApp::launch(&bin, data).await;
    require_visible(&app, test).await;
    // The specs open a session of their own.
    let base = app.base().to_owned();
    let mut running = app.end().await;
    let ran = Specs {
        test,
        specs,
        bin: &bin,
        data,
        env,
        writer,
    }
    .run_selected(&base, running.home(), case)
    .await;
    // A spec that timed out on an app that had died would otherwise read as
    // the page's fault.
    let still = running.alive();
    let gone = (!still && ending == Ending::Runs).then(|| running.exit_report());
    running.stop();
    if let Some(gone) = gone {
        panic!("while the specs ran, {gone}");
    }
    assert!(
        !(still && ending == Ending::Quits),
        "{test}: the specs were to end the app, and it still ran"
    );
    // Browser/setup failures cannot satisfy the negative observer control.
    if let Some(case) = case {
        ran.check_case(specs[0], case);
    } else {
        ran.check();
    }
    if case.is_some_and(|name| name.contains("isolated=true")) {
        let mut declaration = hylla_config::Cascade::new();
        declaration.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("storage defaults"),
        );
        declaration.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("work defaults"),
        );
        let path =
            camino::Utf8PathBuf::from_path_buf(data.join("work.db")).expect("owned work path");
        let graph = hylla_work::WorkGraph::open_at(&path, &declaration)
            .await
            .expect("owned diagnostic graph");
        let evidence: serde_json::Value = serde_json::from_slice(
            &std::fs::read(data.join("isolated-recovery-evidence.json"))
                .expect("isolated observation evidence"),
        )
        .expect("typed evidence JSON");
        if case.is_some_and(|name| name.contains("across fixture notice")) {
            assert_eq!(
                evidence.get("hold_error"),
                Some(&serde_json::Value::Null),
                "native hold evidence overflow or collection failure"
            );
            let hold: Vec<comment_hold::Evidence> =
                serde_json::from_value(evidence["hold"].clone()).expect("native hold evidence");
            println!("native recovery hold evidence: {}", evidence["hold"]);
            comment_hold::require_explicit_release(
                &hold,
                evidence["card"].as_str().expect("fixture card"),
                evidence["hold_id"].as_str().expect("fixture hold"),
            )
            .expect("native explicit release cause");
        }
        let forbidden =
            case.is_some_and(|name| name.contains("with a forbidden committed comment"));
        if forbidden {
            recovery_oracle::require_committed_offender(&graph, &evidence).await;
        }
        let offender = evidence["offender"]["id"].as_str().map(str::to_owned);
        // Keep the actual observer call shared: omitting it must make the negative fail.
        let observed = tokio::spawn(async move {
            recovery_oracle::check_recovery(&graph, &evidence).await;
        })
        .await;
        if forbidden {
            let rejected = observed.expect_err("observer accepted forbidden committed change");
            assert!(
                rejected.is_panic(),
                "observer task did not panic: {rejected}"
            );
            let payload = rejected.into_panic();
            let text = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .expect("observer assertion text");
            assert!(
                text.contains("non-Notice added during recovery")
                    && text.contains(offender.as_deref().expect("offender identity")),
                "unexpected observer rejection: {text}"
            );
        } else if let Err(error) = observed {
            if error.is_panic() {
                std::panic::resume_unwind(error.into_panic());
            }
            panic!("observer task failed: {error}");
        }
    }
}

/// One vitest run of real-app specs, against an app the caller launched.
pub struct Specs<'a> {
    pub test: &'a str,
    /// Relative to `app/`.
    pub specs: &'a [&'a str],
    /// The wdio binary, which is also the orchestrator's CLI.
    pub bin: &'a str,
    /// The app's data dir; vitest's report is written in it.
    pub data: &'a Path,
    /// Set for the specs as well.
    pub env: &'a [(&'a str, &'a Path)],
    pub writer: Writer,
}

/// What a [`Specs`] run left, to check once the caller has seen the app.
pub struct Ran {
    test: String,
    specs: Vec<String>,
    status: std::process::ExitStatus,
    report: std::path::PathBuf,
}

impl Specs<'_> {
    /// Runs the specs against the app serving WebDriver at `base`, whose HOME
    /// is `home`, and returns once vitest exits.
    pub async fn run(&self, base: &str, home: &Path) -> Ran {
        self.run_selected(base, home, None).await
    }

    async fn run_selected(&self, base: &str, home: &Path, case: Option<&str>) -> Ran {
        let Self {
            test,
            specs,
            bin,
            data,
            env,
            writer,
        } = *self;
        // The folder the app opens its file list on, inside its own home.
        let workspace = home.join("workspace");
        // Kept until the run ends: the CLI the specs spawn lives in it.
        let cli_dir = tempfile::tempdir().expect("cli dir");
        let cli = cli_dir.path().join("hylla");
        if writer == Writer::Orchestrator {
            #[cfg(unix)]
            std::os::unix::fs::symlink(bin, &cli)
                .unwrap_or_else(|e| panic!("link {} as {}: {e}", bin, cli.display()));
            #[cfg(not(unix))]
            panic!("NOT RUN {test}: the CLI-as-hylla link is unix-only");
        }
        let cli = (writer == Writer::Orchestrator).then_some(cli.as_path());
        let status = spawn_vitest(specs, base, &workspace, data, env, cli, case).await;
        Ran {
            test: test.to_owned(),
            specs: specs.iter().map(|s| (*s).to_owned()).collect(),
            status,
            report: data.join("vitest.json"),
        }
    }
}

async fn spawn_vitest(
    specs: &[&str],
    base: &str,
    workspace: &Path,
    data: &Path,
    env: &[(&str, &Path)],
    cli: Option<&Path>,
    case: Option<&str>,
) -> std::process::ExitStatus {
    let app_dir = manifest_dir()
        .parent()
        .expect("app/src-tauri has a parent")
        .to_path_buf();
    let vitest = app_dir.join("node_modules/.bin/vitest");
    assert!(
        vitest.exists(),
        "NOT RUN: {} is missing; run `pnpm install --frozen-lockfile` in app/",
        vitest.display()
    );
    let report = data.join("vitest.json");
    let mut command = std::process::Command::new(&vitest);
    command
        .current_dir(&app_dir)
        .arg("run")
        .args(specs)
        // A stray `.only` would narrow the run to itself.
        .arg("--allowOnly=false")
        .args(["--reporter=default", "--reporter=json"])
        .arg(format!("--outputFile.json={}", report.display()))
        .env("HYLLA_REALAPP_WEBDRIVER", base)
        .env("HYLLA_REALAPP_HOME", workspace)
        .env_remove("HYLLA_REALAPP_DATA_DIR")
        .env_remove("HYLLA_REALAPP_CLI")
        .env_remove("HYLLA_REALAPP_SHOTS")
        .env_remove("HYLLA_REALAPP_PICTURES");
    command.args(diagnostic::case_args(case));
    // Under the gate's load-flake step, the gate's own second report too: vitest's JSON report
    // cannot show an error outside a test, and beside a timeout that would read as the timeout.
    if std::env::var_os(REPORT_DIR_ENV).is_some() {
        let reporter = std::env::var(GATE_REPORTER_ENV)
            .unwrap_or_else(|_| panic!("{REPORT_DIR_ENV} is set and {GATE_REPORTER_ENV} is not"));
        command
            .arg(format!("--reporter={reporter}"))
            .env("GATE_FLAKES_VITEST_REPORT", gate_report(&report));
    }
    if let Some(cli) = cli {
        command
            .env("HYLLA_REALAPP_DATA_DIR", data)
            .env("HYLLA_REALAPP_CLI", cli);
    }
    if let Ok(shots) = std::env::var(SHOT_DIR_ENV) {
        command.env("HYLLA_REALAPP_SHOTS", shots);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    // A report left by an earlier run on this data dir would be read as this one's.
    let _ = std::fs::remove_file(&report);
    let _ = std::fs::remove_file(gate_report(&report));
    let mut child = command.spawn().expect("start vitest");
    let deadline = Instant::now() + SPEC_RUN_LIMIT;
    loop {
        if let Some(status) = child.try_wait().expect("vitest status") {
            return status;
        }
        if Instant::now() > deadline {
            // Best effort: the run has already failed, and the drop of the
            // app stops what it was driving.
            let _ = child.kill();
            panic!("vitest ran past {SPEC_RUN_LIMIT:?}; stopped");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[path = "../../src/wdio_comment_hold.rs"]
mod comment_hold;
#[path = "diagnostic.rs"]
mod diagnostic;
mod recovery_oracle;

/// Where, when set, each test keeps the vitest report it is judged on, as
/// `<test>.json`, replaced by each later check. The gate's load-flake step
/// reads it (`xtask/src/gate_flakes.rs`): the report itself sits in the
/// test's data dir, which goes when the test ends. A tooling knob, so it
/// stays out of the `HYLLA_` names the app reads as configuration.
pub const REPORT_DIR_ENV: &str = "XTASK_REALAPP_REPORT_DIR";

/// The gate's second vitest reporter (`xtask/src/gate_flakes_vitest_reporter.mjs`), which the
/// step writes out and names here whenever it sets [`REPORT_DIR_ENV`].
pub const GATE_REPORTER_ENV: &str = "XTASK_REALAPP_GATE_REPORTER";

/// Where the gate's second report of the run reporting to `report` goes.
fn gate_report(report: &Path) -> std::path::PathBuf {
    report.with_extension("gate.json")
}

impl Ran {
    /// Keeps both reports in [`REPORT_DIR_ENV`] before they are judged, as `<test>.json` and
    /// `<test>.gate.json`.
    fn keep(&self) {
        // With no report, the check fails on its own words, and nothing is kept.
        let Ok(dir) = std::env::var(REPORT_DIR_ENV) else {
            return;
        };
        if !self.report.exists() {
            return;
        }
        let dir = Path::new(&dir);
        for (from, to) in [
            (self.report.clone(), format!("{}.json", self.test)),
            (
                gate_report(&self.report),
                format!("{}.gate.json", self.test),
            ),
        ] {
            let to = dir.join(to);
            // A second report that is missing is kept missing: the gate reads that as real.
            if !from.exists() {
                let _ = std::fs::remove_file(&to);
                continue;
            }
            std::fs::create_dir_all(dir)
                .and_then(|()| std::fs::copy(&from, &to).map(drop))
                .unwrap_or_else(|e| panic!("keep {} as {}: {e}", from.display(), to.display()));
        }
    }

    fn check_case(self, spec: &str, case: &str) {
        self.keep();
        let text = std::fs::read_to_string(&self.report)
            .unwrap_or_else(|e| panic!("no vitest report at {}: {e}", self.report.display()));
        diagnostic::validate(self.status.success(), &text, spec, case)
            .unwrap_or_else(|e| panic!("{}: {e}", self.test));
        println!("{}: exactly one selected case passed: {case}", self.test);
    }

    /// Panics unless every spec ran and every test in them passed: a spec's
    /// own SKIP is a spec that saw no app, and proved nothing.
    pub fn check(self) {
        self.keep();
        let Self {
            test,
            specs,
            status,
            report,
        } = self;
        let text = std::fs::read_to_string(&report)
            .unwrap_or_else(|e| panic!("no vitest report at {}: {e}", report.display()));
        let summary: serde_json::Value = serde_json::from_str(&text).expect("vitest report json");
        let count = |key: &str| summary[key].as_u64().unwrap_or(u64::MAX);
        let (total, passed) = (count("numTotalTests"), count("numPassedTests"));
        println!(
            "{test}: {passed} of {total} passed, {} failed, {} skipped",
            count("numFailedTests"),
            count("numPendingTests")
        );
        assert!(status.success(), "vitest exited {status}");
        let declared = declared_skips(&summary, &specs);
        assert!(
            total > 0 && passed + declared == total,
            "{passed} of {total} passed, {declared} declared skips; every other one must run and pass"
        );
        for spec in &specs {
            assert!(
                summary["testResults"].as_array().is_some_and(|files| files
                    .iter()
                    .any(|f| f["name"]
                        .as_str()
                        .is_some_and(|n| n.ends_with(spec.as_str())))),
                "{spec} did not run"
            );
        }
    }
}

/// Rare-edge tests turned off under the MVP order, each by spec file, exact title and the
/// release card that turns it back on. Only these may skip; any other skip still fails the run.
const DECLARED_SKIPS: &[(&str, &str, &str)] = &[
    (
        "tests/real-app/board.test.ts",
        "keeps every sampled fold bar inside both clipping edges during native resize and sidebar entrance, light and dark",
        "carddetail-resize-transient-overflow-2026-10-31",
    ),
    (
        "tests/real-app/type-look.test.ts",
        "the light code view's text meets WCAG AA colour contrast",
        "651322e6-d734-48a8-b321-d5f6795b3298",
    ),
];

/// How many tests in `summary` skipped by a [`DECLARED_SKIPS`] entry of one of `specs`. Panics
/// on a declared test that ran, so a fixed test cannot stay declared.
fn declared_skips(summary: &serde_json::Value, specs: &[String]) -> u64 {
    let mut skipped = 0;
    for file in summary["testResults"].as_array().into_iter().flatten() {
        let name = file["name"].as_str().unwrap_or_default();
        for (spec, title, card) in DECLARED_SKIPS {
            if !name.ends_with(spec) || !specs.iter().any(|s| s.as_str() == *spec) {
                continue;
            }
            for case in file["assertionResults"].as_array().into_iter().flatten() {
                if case["title"].as_str() != Some(title) {
                    continue;
                }
                let state = case["status"].as_str().unwrap_or_default();
                assert!(
                    matches!(state, "skipped" | "pending"),
                    "{spec}: \"{title}\" is a declared skip (card {card}) but {state}: \
                     remove it from DECLARED_SKIPS"
                );
                skipped += 1;
            }
        }
    }
    skipped
}

async fn wait_for_status(client: &reqwest::Client, base: &str, app: &mut Reaped) {
    let within = Duration::from_secs(90);
    let deadline = Instant::now() + within;
    loop {
        if !app.alive() {
            panic!("before serving WebDriver, {}", app.exit_report());
        }
        // What the app answered this time, if it answered: an error status
        // from a live app is its own failure, and only no answer is the clock's.
        let answered = match client.get(format!("{base}/status")).send().await {
            Ok(resp) if resp.status().is_success() => return,
            Ok(resp) => Some(resp.status()),
            Err(_) => None,
        };
        if Instant::now() >= deadline {
            let what = format!("no WebDriver /status at {base} within {within:?}");
            match answered {
                Some(status) => panic!("{what}: it answered {status}"),
                None => bound_expired(&what),
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn post_json(
    client: &reqwest::Client,
    url: String,
    body: serde_json::Value,
) -> serde_json::Value {
    let text = client
        .post(&url)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap_or_else(|e| request_failed(&format!("POST {url}"), &e))
        .text()
        .await
        .unwrap_or_else(|e| request_failed(&format!("POST {url} body"), &e));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("POST {url} -> {text}: {e}"))
}

/// Panics for an [`RealApp::until_ok`] wait whose last answer was `last`: as
/// a bound expiry only when that answer was a plain not-yet, `"ok": false`
/// with no error. A rejected invoke or a script error answered something
/// else, and that is a failure of its own, never the clock's.
pub fn until_ok_expired(what: &str, last: &serde_json::Value) -> ! {
    let not_yet =
        last.get("ok") == Some(&serde_json::Value::Bool(false)) && last.get("error").is_none();
    if not_yet {
        bound_expired(&format!("{what}; last answer {last}"));
    }
    panic!("{what}; last answer {last}")
}

/// Panics for a wait on a project that did not open: as a bound expiry only
/// while nothing is open or nothing changed since the wait began (`first`).
/// Another project open is a wrong value, never the clock's.
pub fn project_wait_expired(what: &str, first: Option<&str>, open: Option<&str>) -> ! {
    if open.is_none() || open == first {
        bound_expired(&format!("{what}: {open:?}"));
    }
    panic!("{what}: another project is open: {open:?}")
}

/// Panics for a WebDriver request that failed: as a bound expiry only when
/// the client's own timeout ran out. A refused connection is what a dead app
/// gives, so it stays a plain failure.
pub fn request_failed(what: &str, e: &reqwest::Error) -> ! {
    if e.is_timeout() {
        bound_expired(&format!("{what}: {e}"));
    }
    panic!("{what}: {e}")
}

/// Standard base64 with no dependency: the screenshot is the only decoder this
/// tier needs, and a new dependency for it would outweigh sixteen lines.
fn decode_b64(input: &str) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for byte in input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
    {
        let index = TABLE
            .iter()
            .position(|c| *c == byte)
            .unwrap_or_else(|| panic!("not base64: {byte:?}")) as u32;
        acc = (acc << 6) | index;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}
