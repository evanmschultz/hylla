//! Making this app the active one, or drawing the eye to it. Every call that
//! can do it is here, and a build that runs unseen (`notices::runs_unseen`)
//! makes none of them: an active test app puts its window over the
//! developer's work, and his window manager follows it to the workspace it is
//! parked on, moving his screen. A window kept over every other, or a dock
//! icon bouncing, pulls at him the same way. Such a build still shows its
//! windows; it only never asks to be in front.

/// Whether the build named `identifier` may make itself the active app.
#[must_use]
pub fn may_activate(identifier: &str) -> bool {
    !crate::notices::runs_unseen(identifier)
}

/// Whether the build named `identifier` runs as an accessory app: no Dock
/// icon, not in Cmd-Tab, and never made active by launching. Its windows still
/// show, so a WebDriver run can drive them.
#[must_use]
pub fn runs_as_accessory(identifier: &str) -> bool {
    !may_activate(identifier)
}

/// The bundle id this process runs under, else `compiled`, the identifier the
/// build was compiled with. They differ when a suite wraps the compiled app in
/// a bundle of its own id (`app.hylla.test.bg-<port>`), and the wrapper's id is
/// the one that says whether this run is a test.
#[must_use]
pub fn launch_identity(compiled: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        let bundled = objc2_foundation::NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string())
            .filter(|id| !id.is_empty());
        if let Some(id) = bundled {
            return id;
        }
    }
    compiled.to_owned()
}

/// Runs `raise` when the build named `identifier` [`may_activate`]. Returns
/// whether it ran.
///
/// # Errors
/// What `raise` returns.
pub fn raise_unless_unseen<E>(
    identifier: &str,
    raise: impl FnOnce() -> Result<(), E>,
) -> Result<bool, E> {
    if !may_activate(identifier) {
        log::info!("focus: a build that runs unseen never brings itself forward");
        return Ok(false);
    }
    raise().map(|()| true)
}

/// What the functions here do to a window. A trait so a test can watch which
/// calls they make through the functions themselves: a test process has no
/// window to watch come forward. Each method is one window call, no more.
pub trait Window {
    /// The identifier of the build the window belongs to.
    fn build_identifier(&self) -> String;
    /// Shows it, without making the app active.
    ///
    /// # Errors
    /// The window could not be shown.
    fn show_window(&self) -> tauri::Result<()>;
    /// Makes it the key window of the active app.
    ///
    /// # Errors
    /// The window could not be focused.
    fn make_key(&self) -> tauri::Result<()>;
    /// Keeps it over every other window, or not.
    ///
    /// # Errors
    /// The window's level could not be set.
    fn keep_on_top(&self, on_top: bool) -> tauri::Result<()>;
    /// Bounces the dock icon once.
    ///
    /// # Errors
    /// The request could not be made.
    fn bounce_dock(&self) -> tauri::Result<()>;
}

impl<R: tauri::Runtime> Window for tauri::WebviewWindow<R> {
    fn build_identifier(&self) -> String {
        use tauri::Manager as _;
        launch_identity(&self.app_handle().config().identifier)
    }
    fn show_window(&self) -> tauri::Result<()> {
        self.show()
    }
    fn make_key(&self) -> tauri::Result<()> {
        self.set_focus()
    }
    fn keep_on_top(&self, on_top: bool) -> tauri::Result<()> {
        self.set_always_on_top(on_top)
    }
    fn bounce_dock(&self) -> tauri::Result<()> {
        self.request_user_attention(Some(tauri::UserAttentionType::Informational))
    }
}

/// Shows `window` and, unless the build runs unseen, makes it the key window
/// of the active app.
///
/// # Errors
/// The window could not be shown or focused.
pub fn bring_forward(window: &impl Window) -> tauri::Result<()> {
    window.show_window()?;
    raise_unless_unseen(&window.build_identifier(), || window.make_key()).map(|_| ())
}

/// Keeps `window` over the app's main window, unless the build runs unseen:
/// there it would sit over the developer's own windows too.
///
/// # Errors
/// The window's level could not be set.
pub fn float_over_main(window: &impl Window) -> tauri::Result<()> {
    window.keep_on_top(may_activate(&window.build_identifier()))
}

/// Bounces the dock icon, unless the build runs unseen. Returns whether it
/// bounced.
///
/// # Errors
/// The request could not be made.
pub fn call_attention(window: &impl Window) -> tauri::Result<bool> {
    raise_unless_unseen(&window.build_identifier(), || window.bounce_dock())
}

/// The page's way to bring its own window forward, under the same rule.
#[tauri::command]
pub fn focus_this_window(window: tauri::WebviewWindow) -> Result<(), String> {
    bring_forward(&window).map_err(|e| e.to_string())
}

/// The page's way to bounce the dock icon, under the same rule.
#[tauri::command]
pub fn call_attention_to_window(window: tauri::WebviewWindow) -> Result<(), String> {
    call_attention(&window)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What [`at_launch`] sets on an app as it is built. A trait for the same
/// reason as [`Window`].
pub trait Launch: Sized {
    /// Whether finishing the launch makes the app active over the others.
    #[must_use]
    fn activate_at_launch(self, activate: bool) -> Self;
}

impl<R: tauri::Runtime> Launch for tauri::Builder<R> {
    fn activate_at_launch(self, activate: bool) -> Self {
        #[cfg(target_os = "macos")]
        {
            self.activate_ignoring_other_apps(activate)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = activate; // WHY: only macOS activates an app at launch.
            self
        }
    }
}

/// `builder` set to activate at launch only when the build named `identifier`
/// [`may_activate`]. Left alone, AppKit's launch makes the app active over
/// whatever the developer has in front, `open -g` or not.
#[must_use]
pub fn at_launch<B: Launch>(builder: B, identifier: &str) -> B {
    builder.activate_at_launch(may_activate(identifier))
}

/// What [`before_run`] sets on a built app. A trait for the same reason as
/// [`Window`].
pub trait Policy {
    /// Makes the app an accessory app from the moment its launch finishes.
    fn run_as_accessory(&mut self);
}

impl<R: tauri::Runtime> Policy for tauri::App<R> {
    fn run_as_accessory(&mut self) {
        #[cfg(target_os = "macos")]
        self.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

/// `app`, made an accessory app when the build named `identifier`
/// [`runs_as_accessory`]. Called between `build` and `run`: the policy is then
/// held until AppKit finishes launching and applied before its one activation
/// call. Setup is too late; it runs after that call.
#[must_use]
pub fn before_run<A: Policy>(mut app: A, identifier: &str) -> A {
    if runs_as_accessory(identifier) {
        app.run_as_accessory();
    }
    app
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    const LANE: &str = "app.hylla.test.carddrop";
    const SHOWN: [&str; 2] = ["app.hylla", "app.hylla.dev"];

    /// A window that records each call made on it.
    struct Seen {
        identifier: &'static str,
        calls: RefCell<Vec<String>>,
    }

    impl Seen {
        fn new(identifier: &'static str) -> Self {
            Self {
                identifier,
                calls: RefCell::new(Vec::new()),
            }
        }
        fn record(&self, call: &str) -> tauri::Result<()> {
            self.calls.borrow_mut().push(call.to_owned());
            Ok(())
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl Window for Seen {
        fn build_identifier(&self) -> String {
            self.identifier.to_owned()
        }
        fn show_window(&self) -> tauri::Result<()> {
            self.record("show")
        }
        fn make_key(&self) -> tauri::Result<()> {
            self.record("make key")
        }
        fn keep_on_top(&self, on_top: bool) -> tauri::Result<()> {
            self.record(&format!("on top {on_top}"))
        }
        fn bounce_dock(&self) -> tauri::Result<()> {
            self.record("bounce dock")
        }
    }

    /// An app builder that records what it is told about activating.
    #[derive(Debug, PartialEq)]
    struct Launched(Option<bool>);

    impl Launch for Launched {
        fn activate_at_launch(self, activate: bool) -> Self {
            Self(Some(activate))
        }
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_lane_test_build_never_brings_itself_forward() {
        let mut raised = false;
        let ran = raise_unless_unseen(LANE, || {
            raised = true;
            Ok::<(), ()>(())
        });
        assert_eq!(ran, Ok(false));
        assert!(!raised, "a test build asked to be the active app");
        assert!(!may_activate(LANE));
    }

    #[test]
    fn the_real_app_brings_itself_forward_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let mut raised = false;
            let ran = raise_unless_unseen(shown, || {
                raised = true;
                Ok::<(), ()>(())
            });
            assert_eq!(ran, Ok(!driven), "{shown}");
            assert_eq!(raised, !driven, "{shown}");
            assert_eq!(may_activate(shown), !driven, "{shown}");
        }
    }

    #[test]
    fn a_failed_raise_is_passed_up() {
        let ran = raise_unless_unseen("app.hylla", || Err("no window"));
        if cfg!(feature = "wdio") {
            assert_eq!(ran, Ok(false));
        } else {
            assert_eq!(ran, Err("no window"));
        }
    }

    #[test]
    fn bring_forward_shows_a_test_build_and_never_makes_it_key() {
        let window = Seen::new(LANE);
        bring_forward(&window).expect("brought forward");
        assert_eq!(window.calls(), strs(&["show"]));
    }

    #[test]
    fn bring_forward_makes_the_real_app_key_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            bring_forward(&window).expect("brought forward");
            let want: &[&str] = if driven {
                &["show"]
            } else {
                &["show", "make key"]
            };
            assert_eq!(window.calls(), strs(want), "{shown}");
        }
    }

    #[test]
    fn a_test_build_window_never_floats_over_the_others() {
        let window = Seen::new(LANE);
        float_over_main(&window).expect("level set");
        assert_eq!(window.calls(), strs(&["on top false"]));
    }

    #[test]
    fn the_real_app_settings_window_floats_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            float_over_main(&window).expect("level set");
            assert_eq!(
                window.calls(),
                vec![format!("on top {}", !driven)],
                "{shown}"
            );
        }
    }

    #[test]
    fn a_test_build_never_bounces_the_dock() {
        let window = Seen::new(LANE);
        assert!(!call_attention(&window).expect("asked"));
        assert_eq!(window.calls(), Vec::<String>::new());
    }

    #[test]
    fn the_real_app_bounces_the_dock_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            assert_eq!(call_attention(&window).expect("asked"), !driven, "{shown}");
            let want: &[&str] = if driven { &[] } else { &["bounce dock"] };
            assert_eq!(window.calls(), strs(want), "{shown}");
        }
    }

    #[test]
    fn a_test_build_is_told_not_to_activate_at_launch() {
        assert_eq!(at_launch(Launched(None), LANE), Launched(Some(false)));
    }

    #[test]
    fn the_real_app_activates_at_launch_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            assert_eq!(
                at_launch(Launched(None), shown),
                Launched(Some(!driven)),
                "{shown}"
            );
        }
    }

    /// A built app that records whether it was made an accessory.
    #[derive(Debug, PartialEq)]
    struct Built(bool);

    impl Policy for Built {
        fn run_as_accessory(&mut self) {
            self.0 = true;
        }
    }

    /// The lane builds `lanes.py app` makes and the ones the Tauri suites wrap
    /// (`background::launch`).
    const UNSEEN: [&str; 3] = [LANE, "app.hylla.test.shared", "app.hylla.test.bg-49651"];

    #[test]
    fn a_test_build_runs_as_an_accessory() {
        for unseen in UNSEEN {
            assert!(runs_as_accessory(unseen), "{unseen}");
            assert_eq!(before_run(Built(false), unseen), Built(true), "{unseen}");
        }
    }

    #[test]
    fn the_real_app_stays_a_regular_app_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            assert_eq!(runs_as_accessory(shown), driven, "{shown}");
            assert_eq!(before_run(Built(false), shown), Built(driven), "{shown}");
        }
    }

    /// A test binary runs as no bundle, so the compiled identifier stands.
    #[test]
    fn an_unbundled_process_keeps_its_compiled_identifier() {
        for id in SHOWN.iter().chain(&UNSEEN) {
            assert_eq!(launch_identity(id), *id);
        }
    }

    fn files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                files(&path, exts, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
            {
                out.push(path);
            }
        }
    }

    /// Lines of the files under `dir` holding any of `calls`, apart from the
    /// files `allowed` names.
    fn callers(dir: &Path, exts: &[&str], calls: &[&str], allowed: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        files(dir, exts, &mut found);
        assert!(!found.is_empty(), "no source read under {}", dir.display());
        let mut hits = Vec::new();
        for path in found {
            let name = path.to_string_lossy();
            if allowed.iter().any(|a| name.ends_with(a)) {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source");
            for (n, line) in text.lines().enumerate() {
                if calls.iter().any(|c| line.contains(c)) {
                    hits.push(format!("{name}:{}: {}", n + 1, line.trim()));
                }
            }
        }
        hits
    }

    /// Every way the backend can make the app active or pull the eye to it,
    /// in each spelling: a method call, a path call such as
    /// `WebviewWindow::set_focus(&w)`, a builder flag, and AppKit's own
    /// selectors through objc2 or `msg_send!`.
    const BACKEND_CALLS: [&str; 14] = [
        "set_focus(",
        "activate_ignoring_other_apps(",
        "activateIgnoringOtherApps",
        "activateWithOptions",
        ".activate(",
        "::activate(",
        "activate]",
        "activate:",
        "request_user_attention(",
        "requestUserAttention",
        "always_on_top(",
        "makeKeyAndOrderFront",
        "orderFrontRegardless",
        "UserAttentionType",
    ];

    /// The scan finds each spelling it lists: a scan that matched nothing it
    /// was handed would pass any source.
    #[test]
    fn the_backend_scan_sees_every_spelling() {
        let dir = tempfile::tempdir().expect("dir");
        let samples = [
            "w.set_focus()",
            "tauri::WebviewWindow::set_focus(&w)",
            "builder.activate_ignoring_other_apps(true)",
            "app.activateIgnoringOtherApps(true)",
            "running.activateWithOptions(opts)",
            "NSApplication::sharedApplication(mtm).activate()",
            "NSApplication::activate(&app)",
            "msg_send![app, activate]",
            "msg_send![app, activate: true]",
            "w.request_user_attention(None)",
            "app.requestUserAttention(kind)",
            "WebviewWindowBuilder::new(a, l, u).always_on_top(true)",
            "w.makeKeyAndOrderFront(None)",
            "w.orderFrontRegardless()",
        ];
        for (i, sample) in samples.iter().enumerate() {
            std::fs::write(dir.path().join(format!("s{i}.rs")), sample).expect("sample");
        }
        let hits = callers(dir.path(), &["rs"], &BACKEND_CALLS, &[]);
        assert_eq!(hits.len(), samples.len(), "{}", hits.join("\n"));
    }

    /// Every such call goes through this module, so the rule above covers
    /// each one.
    #[test]
    fn nothing_in_the_backend_activates_the_app_but_this_module() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let hits = callers(&src, &["rs"], &BACKEND_CALLS, &["src/focus.rs"]);
        assert!(
            hits.is_empty(),
            "activates the app outside focus.rs:\n{}",
            hits.join("\n")
        );
    }

    /// Every way the backend can put a window or a dialog in front: a native
    /// dialog, or showing a window, which on macOS orders it front and makes
    /// it key.
    const SHOW_CALLS: [&str; 5] = [
        "dialog()",
        "MessageDialog",
        ".show(",
        "::show(",
        "set_visible(",
    ];

    /// The calls of [`SHOW_CALLS`] outside this module, each gated: `(file,
    /// line, why)`. A line listed here that is gone fails too, so the list
    /// never outlives the call it excuses.
    const GATED_SHOWS: [(&str, &str, &str); 5] = [
        (
            "src/notices/mod.rs",
            ".show()",
            "a system notice off macOS, posted only through post_unless_unseen",
        ),
        (
            "src/refusal.rs",
            "use tauri_plugin_dialog::{DialogExt, MessageDialogKind};",
            "the native dialog's import",
        ),
        (
            "src/refusal.rs",
            ".dialog()",
            "only for DialogMode::Native, which a build that runs unseen never gets",
        ),
        (
            "src/refusal.rs",
            ".kind(MessageDialogKind::Error)",
            "the same native dialog",
        ),
        (
            "src/refusal.rs",
            ".show(move |_| then()),",
            "the same native dialog",
        ),
    ];

    /// Lines of `hits` that no `(file, line)` of `gated` excuses, and the
    /// entries of `gated` no hit matched.
    fn ungated(hits: &[String], gated: &[(&str, &str, &str)]) -> (Vec<String>, Vec<String>) {
        let excuses = |hit: &str, (file, line, _): &(&str, &str, &str)| {
            hit.split_once(": ").is_some_and(|(at, text)| {
                text == *line && at.rsplit_once(':').is_some_and(|(f, _)| f.ends_with(file))
            })
        };
        let open = hits
            .iter()
            .filter(|h| !gated.iter().any(|g| excuses(h, g)))
            .cloned()
            .collect();
        let stale = gated
            .iter()
            .filter(|g| !hits.iter().any(|h| excuses(h, g)))
            .map(|(f, l, _)| format!("{f}: {l}"))
            .collect();
        (open, stale)
    }

    #[test]
    fn the_show_scan_sees_every_spelling_and_excuses_only_listed_lines() {
        let dir = tempfile::tempdir().expect("dir");
        let samples = [
            "app.dialog().message(t).show(|_| ())",
            "MessageDialogBuilder::new(d, t, m)",
            "w.show()",
            "WebviewWindow::show(&w)",
            "w.set_visible(true)",
        ];
        for (i, sample) in samples.iter().enumerate() {
            std::fs::write(dir.path().join(format!("s{i}.rs")), sample).expect("sample");
        }
        let hits = callers(dir.path(), &["rs"], &SHOW_CALLS, &[]);
        assert_eq!(hits.len(), samples.len(), "{}", hits.join("\n"));
        let gated = [("s2.rs", "w.show()", "a sample"), ("gone.rs", "x", "stale")];
        let (open, stale) = ungated(&hits, &gated);
        assert_eq!(open.len(), samples.len() - 1, "{open:#?}");
        assert!(open.iter().all(|h| !h.contains("s2.rs")), "{open:#?}");
        assert_eq!(stale, ["gone.rs: x"]);
    }

    /// No window or dialog comes forward in the backend but through this
    /// module or a call gated on the build running unseen.
    #[test]
    fn nothing_in_the_backend_shows_a_window_ungated() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let hits = callers(&src, &["rs"], &SHOW_CALLS, &["src/focus.rs"]);
        let (open, stale) = ungated(&hits, &GATED_SHOWS);
        assert!(
            open.is_empty(),
            "shows a window or dialog ungated, outside focus.rs:\n{}",
            open.join("\n")
        );
        assert!(stale.is_empty(), "excused lines that are gone: {stale:#?}");
    }

    /// AppKit makes an app active as it finishes launching unless told not
    /// to, so every app this crate builds is told through [`at_launch`].
    #[test]
    fn every_app_built_here_asks_before_activating_at_launch() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let own = ["src/focus.rs"];
        let builders = callers(&src, &["rs"], &["tauri::Builder::default()"], &own);
        let asked = callers(&src, &["rs"], &["focus::at_launch("], &own);
        let policed = callers(&src, &["rs"], &["focus::before_run("], &own);
        assert!(!builders.is_empty(), "no app builder found to check");
        assert_eq!(
            (builders.len(), builders.len()),
            (asked.len(), policed.len()),
            "built:\n{}\nasked at launch:\n{}\npolicy set before run:\n{}",
            builders.join("\n"),
            asked.join("\n"),
            policed.join("\n")
        );
    }

    /// The page cannot focus, float or bounce its window itself: its ways
    /// are `focus_this_window` and `call_attention_to_window`, under the same
    /// rule, and the permissions for the direct calls are never granted.
    #[test]
    fn nothing_in_the_page_pulls_a_window_forward_directly() {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut hits: Vec<String> = callers(
            &app.join("src"),
            &["ts", "tsx"],
            &[
                ".setFocus(",
                "plugin:window|set_focus",
                "requestUserAttention",
                "plugin:window|request_user_attention",
                "setAlwaysOnTop",
                "plugin:window|set_always_on_top",
            ],
            &[],
        )
        .into_iter()
        .filter(|h| !h.contains(".test."))
        .collect();
        let caps = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        hits.extend(callers(
            &caps,
            &["json"],
            &[
                "allow-set-focus",
                "allow-request-user-attention",
                "allow-set-always-on-top",
            ],
            &[],
        ));
        assert!(
            hits.is_empty(),
            "the page can pull a window forward directly:\n{}",
            hits.join("\n")
        );
    }
}
