//! Hylla on the phone: the Tauri v2 iOS shell hosting the Hylla app. Native surfaces are the
//! encrypted desktop link (device identity and link commands, keys held in the Keychain),
//! Apple's viewer for marking up a file from a card (`markup`), and `tauri-plugin-store`, which
//! the app uses only to delete the pairing link an older build kept.

pub mod declaration;
pub mod link_commands;
pub mod link_identity;
pub mod link_pace;
pub mod link_retry;
pub mod link_route;
pub mod markup;
#[cfg(test)]
mod markup_contract;
pub mod offline;
pub mod phone_lock;
pub mod push;
pub mod question_link;
pub mod recovery;

/// Every shipped declaration into a store holding none of it, and a retired seeded retry count
/// up to the shipped one, then the lock that store declares, then a retired unlock method moved
/// to the shipped one for the next launch — after the parse, so this launch tells the owner it
/// changed. A shipped default that cannot be read stops the boot rather than seed nothing. `file`
/// is a parameter so a test drives the real boot against its own store rather than the phone's.
fn boot<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    file: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    use tauri_plugin_store::StoreExt;
    let store = app.store(file)?;
    let mut writes = phone_lock::seed(|key| store.get(key))?;
    writes.extend(link_retry::seed(|key| store.get(key))?);
    writes.extend(link_retry::lift(|key| store.get(key))?);
    writes.extend(link_route::seed(|key| store.get(key))?);
    writes.extend(offline::seed(|key| store.get(key))?);
    for (key, value) in &writes {
        store.set(*key, value.clone());
    }
    let declaration = phone_lock::LockDeclaration::parse(|key| store.get(key));
    let retired = phone_lock::retire(|key| store.get(key));
    for (key, value) in &retired {
        store.set(*key, value.clone());
    }
    if !writes.is_empty() || !retired.is_empty() {
        store.save()?;
    }
    app.manage(phone_lock::PhoneLock::new(declaration));
    Ok(())
}

/// The phone's opener, with no click handler of its own in the webview. The
/// plugin's default handler opens a `target=_blank` or Ctrl- or Shift-clicked
/// link straight away, so the app's own confirm dialog would never be asked.
fn opener<R: tauri::Runtime>() -> impl tauri::plugin::Plugin<R> {
    tauri_plugin_opener::Builder::new()
        .open_js_links_on_click(false)
        .build()
}

/// The shipped app, built and not yet looping: the store plugin, the boot hook,
/// the state every link command reads, and the handler list. [`run`] holds no
/// composition of its own, so there is none for a test to miss and none that can
/// drift from what the phone launches.
fn shipped<R: tauri::Runtime>(
    builder: tauri::Builder<R>,
    context: tauri::Context<R>,
) -> tauri::Result<tauri::App<R>> {
    builder
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(opener())
        .plugin(
            tauri::plugin::Builder::<R>::new("scheme-guard")
                .on_navigation(|view, url| {
                    use tauri::Manager;
                    question_link::page_allowed(
                        url,
                        question_link::scheme_of(view.app_handle().config()).as_deref(),
                    )
                })
                .build(),
        )
        // Push delivery never grants a pairing offer.
        .plugin(hylla_push::init(question_link::on_tapped))
        .setup(|app| {
            use tauri::Manager;
            // The unsent words typed on this phone, in its own data folder. A
            // store that cannot open is said by every box; the boot goes on.
            let data = app.path().app_data_dir().map_err(|e| e.to_string());
            app.state::<recovery::RecoveryState>()
                .open(data.as_deref().map_err(String::clone));
            boot(app.handle(), phone_lock::STORE)
        })
        .manage(link_identity::Secrets::new(std::sync::Arc::new(
            link_identity::Keychain,
        )))
        .manage(link_commands::LinkSession::default())
        .manage(question_link::Pending::default())
        .manage(markup::OpenMarkup::default())
        .manage(recovery::RecoveryState::default())
        .invoke_handler(tauri::generate_handler![
            recovery::hylla_recovery_load,
            recovery::hylla_recovery_write,
            recovery::hylla_recovery_delete,
            recovery::hylla_recovery_remove_unreadable,
            markup::markup_stage,
            markup::markup_open,
            markup::markup_pending,
            markup::markup_read,
            markup::markup_discard,
            link_identity::link_device_public_key,
            link_commands::link_pair,
            link_commands::link_pair_cancel,
            link_commands::link_pair_cleaned,
            link_commands::link_pair_validate,
            link_commands::link_open,
            link_commands::link_path,
            link_commands::link_repin,
            link_commands::link_send,
            link_commands::link_close,
            link_commands::link_abandon,
            link_commands::link_forget,
            link_commands::link_status,
            phone_lock::phone_unlock,
            phone_lock::phone_lock_state,
            push::push_device_token,
            question_link::question_link_take
        ])
        .build(context)
}

/// App entry. On iOS the `mobile_entry_point` attribute exports this as the
/// symbol the generated Xcode project's `main` calls; desktop `main.rs` calls
/// it directly. Panics if the app fails to build — there is no caller to hand
/// an error to. `Builder::run` is `build` then `App::run`, taken apart here so
/// the composition sits behind a call a test can make and the loop it cannot.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // The scanner ships no desktop target, so the host build carries no camera.
    #[cfg(target_os = "ios")]
    let builder = builder
        .plugin(tauri_plugin_barcode_scanner::init())
        .plugin(tauri_plugin_hylla_markup::init());
    let app = shipped(builder, tauri::generate_context!())
        .expect("error while building tauri application");
    #[cfg(target_os = "ios")]
    question_link::install_scene_urls(app.handle());
    app.run(on_event);
}

/// The loop's only listener: a URL iOS opened the app with.
fn on_event<R: tauri::Runtime>(app: &tauri::AppHandle<R>, event: tauri::RunEvent) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    if let tauri::RunEvent::Opened { urls } = &event {
        question_link::on_opened(app, urls);
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let _ = (app, event);
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{json, Value};
    use tauri::{
        test::{mock_builder, mock_context, noop_assets, MockRuntime},
        Manager,
    };

    use super::*;

    /// A store file of this test's own, so the boot under test reads an empty
    /// one however often the suite runs.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("hylla-mobile-{name}-{}.json", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Self(path)
        }

        fn file(&self) -> &str {
            self.0.to_str().expect("temp dir is utf-8")
        }

        /// What the NEXT launch reads: a seed the shell never saved is a seed
        /// the phone loses.
        fn saved(&self) -> HashMap<String, Value> {
            let bytes = std::fs::read(&self.0).expect("boot saved the store");
            serde_json::from_slice(&bytes).expect("the store is a JSON object")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A failing test's store is worth no more than its path, printed above.
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// `HOME` is one per process and the path resolver reads it on every call,
    /// so a test that sets it holds this until it is done.
    static HOME_HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A `HOME` of a test's own, for every test that drives the shipped
    /// composition (here and in `markup_contract`): its stores and its markup
    /// folders resolve under the app-data directory, and that must never be the
    /// phone owner's, nor another test's that deletes it on drop.
    pub(crate) struct ScratchHome {
        pub(crate) path: std::path::PathBuf,
        previous: Option<std::ffi::OsString>,
        // Dropped after `drop` has put `HOME` back and removed the dir.
        _held: std::sync::MutexGuard<'static, ()>,
    }

    impl ScratchHome {
        pub(crate) fn new(name: &str) -> Self {
            // A test that panicked while holding it has already put `HOME` back.
            let held = HOME_HELD
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let path = std::env::temp_dir()
                .join(format!("hylla-mobile-home-{name}-{}", std::process::id()));
            // Left by an earlier run that died before its drop; absent is the usual case.
            let _ = std::fs::remove_dir_all(&path);
            let previous = std::env::var_os("HOME");
            std::env::set_var("HOME", &path);
            Self {
                path,
                previous,
                _held: held,
            }
        }
    }

    impl Drop for ScratchHome {
        fn drop(&mut self) {
            match &self.previous {
                Some(home) => std::env::set_var("HOME", home),
                None => std::env::remove_var("HOME"),
            }
            // Nothing reads the dir after the test; a failed removal only leaves temp files.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn app() -> tauri::App<MockRuntime> {
        mock_builder()
            .plugin(tauri_plugin_store::Builder::new().build())
            .build(mock_context(noop_assets()))
            .expect("mock app")
    }

    /// The OS hand-off at the end of the phone's opener, stood in for so that no
    /// test opens anything on the host it runs on. It registers as the `opener`
    /// plugin itself, so Tauri's ACL and the capability's scope reach it exactly
    /// as they reach the real command. It decides each URL by the opener's own
    /// rule (a deny wins; else an allow must match the URL by glob, with no
    /// program named) and records each URL it lets through where the real
    /// command would hand it to the OS.
    mod os_edge {
        use std::sync::Mutex;

        use serde_json::Value;
        use tauri::{
            ipc::{CommandArg, CommandItem, CommandScope, GlobalScope, Invoke},
            plugin::TauriPlugin,
            scope::fs::Pattern,
            test::MockRuntime,
            Manager,
        };

        /// Each URL that got past the scope, in order.
        #[derive(Default)]
        pub(super) struct Reached(pub(super) Mutex<Vec<String>>);

        /// The allow and deny entries Tauri resolved for the last call.
        #[derive(Default)]
        pub(super) struct Granted(pub(super) Mutex<(Vec<Value>, Vec<Value>)>);

        /// An entry naming a program never matches here; the test's exact
        /// check of the granted scope refuses any such entry.
        fn matches(entry: &Value, url: &str, with: Option<&str>) -> bool {
            let pattern = entry["url"].as_str().map(Pattern::new);
            matches!(pattern, Some(Ok(p)) if p.matches(url))
                && entry.get("app").is_none()
                && with.is_none()
        }

        /// A scope entry exactly as the capability wrote it.
        #[derive(Debug, serde::Deserialize)]
        #[serde(transparent)]
        pub(super) struct Entry(Value);

        /// `open_url`'s arguments, read as the real command reads them. Written
        /// by hand because `#[tauri::command]` takes the plugin's name from the
        /// crate it is compiled in: here it would read the app's global scope,
        /// not the opener's, and refuse every link.
        fn open_url(invoke: &Invoke<MockRuntime>) -> Result<(), String> {
            let item = |key| CommandItem {
                plugin: Some("opener"),
                name: "open_url",
                key,
                message: &invoke.message,
                acl: &invoke.acl,
            };
            let failed = |e: tauri::ipc::InvokeError| e.0.to_string();
            let command_scope =
                CommandScope::<Entry>::from_command(item("command_scope")).map_err(failed)?;
            let global_scope =
                GlobalScope::<Entry>::from_command(item("global_scope")).map_err(failed)?;
            let url = String::from_command(item("url")).map_err(failed)?;
            let with = Option::<String>::from_command(item("with")).map_err(failed)?;
            let webview = invoke.message.webview();
            let allows: Vec<Value> = command_scope
                .allows()
                .iter()
                .chain(global_scope.allows())
                .map(|entry| entry.0.clone())
                .collect();
            let denies: Vec<Value> = command_scope
                .denies()
                .iter()
                .chain(global_scope.denies())
                .map(|entry| entry.0.clone())
                .collect();
            let allowed = !denies.iter().any(|e| matches(e, &url, with.as_deref()))
                && allows.iter().any(|e| matches(e, &url, with.as_deref()));
            // Named apart from the real command's refusal, so an answer always
            // says which of the two gave it.
            let refusal = format!(
                "OS stand-in: not allowed to open url {url}; allows {allows:?}, denies {denies:?}"
            );
            *webview.state::<Granted>().0.lock().expect("granted") = (allows, denies);
            if !allowed {
                return Err(refusal);
            }
            webview
                .state::<Reached>()
                .0
                .lock()
                .expect("reached")
                .push(url);
            Ok(())
        }

        pub(super) fn plugin() -> TauriPlugin<MockRuntime> {
            tauri::plugin::Builder::new("opener")
                .invoke_handler(|invoke| {
                    if invoke.message.command() != "open_url" {
                        return false;
                    }
                    match open_url(&invoke) {
                        Ok(()) => invoke.resolver.resolve(()),
                        Err(refusal) => invoke.resolver.reject(refusal),
                    }
                    true
                })
                .build()
        }
    }

    /// One opener call from the main window, through the shipped capability and
    /// Tauri's own ACL.
    fn opener_call(webview: &tauri::WebviewWindow<MockRuntime>, cmd: &str, body: Value) -> String {
        let request = tauri::webview::InvokeRequest {
            cmd: format!("plugin:opener|{cmd}"),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().expect("mock ipc url"),
            body: tauri::ipc::InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        };
        // The ACL says "not allowed", the opener's scope "Not allowed".
        match tauri::test::get_ipc_response(webview, request) {
            Ok(body) => format!("ok: {body:?}"),
            Err(e) => format!("{e:?}").to_lowercase(),
        }
    }

    /// A link tapped on the phone opens on the phone, and the phone's opener
    /// takes web, mail and phone links only: no file, no script, no reveal.
    /// No call here can reach the host's own opener: the shipped plugin gets
    /// only bodies Tauri refuses before its command runs, and every URL goes to
    /// the OS stand-in that replaces it.
    #[test]
    fn the_phone_opener_takes_web_links_and_nothing_else() {
        let _home = ScratchHome::new("opener-acl");
        let mut context = tauri::generate_context!(test = true);
        context.config_mut().identifier = "io.hylla.mobile.opener-acl-test".into();
        let app = shipped(mock_builder(), context).expect("shipped phone composition");
        let webview = match app.get_webview_window("main") {
            Some(webview) => webview,
            None => tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                .build()
                .expect("mock webview"),
        };

        // The shipped plugin is wired: `open_url` passes the ACL and fails at
        // its missing argument, before its body runs.
        let granted = opener_call(&webview, "open_url", json!({}));
        assert!(
            !granted.contains("not allowed") && granted.contains("url"),
            "open_url is no longer granted to the phone: {granted}"
        );
        // Bodies with no path, so a command the ACL wrongly let through still
        // stops at its missing argument and opens nothing.
        for cmd in ["reveal_item_in_dir", "open_path"] {
            let refused = opener_call(&webview, cmd, json!({}));
            assert!(
                refused.contains("not allowed"),
                "the phone's opener grants {cmd}: {refused}"
            );
        }

        app.manage(os_edge::Reached::default());
        app.manage(os_edge::Granted::default());
        app.handle()
            .plugin(os_edge::plugin())
            .expect("the OS stand-in takes the opener's place");
        // Before any URL the scope grants: a body every scope refuses, answered
        // by the stand-in's own words, proves the shipped command is gone.
        let swapped = opener_call(
            &webview,
            "open_url",
            json!({ "url": "hylla-acl-never://x", "with": "hylla-no-such-program" }),
        );
        assert!(
            swapped.contains("os stand-in"),
            "the shipped opener still answers: {swapped}"
        );

        let opens = [
            "https://example.com/hylla",
            "http://example.com/",
            "mailto:someone@example.com",
            "tel:+15550100",
        ];
        for url in opens {
            let answer = opener_call(&webview, "open_url", json!({ "url": url }));
            assert!(
                answer.starts_with("ok"),
                "the phone's opener refused {url}: {answer}"
            );
        }
        for body in [
            json!({ "url": "file:///hylla-opener-acl-probe" }),
            json!({ "url": "javascript:alert(1)" }),
            json!({ "url": "hylla://open" }),
            json!({ "url": "data:text/html,hylla" }),
            json!({ "url": "ftp://example.com/" }),
            json!({ "url": "https://example.com/", "with": "Safari" }),
        ] {
            let refused = opener_call(&webview, "open_url", body.clone());
            assert!(
                refused.contains("not allowed"),
                "the phone's opener would hand {body} to the OS: {refused}"
            );
        }
        let reached = app.state::<os_edge::Reached>().0.lock().unwrap().clone();
        assert_eq!(
            reached, opens,
            "only the four web, mail and phone links reach the OS"
        );

        // The whole scope the capability grants, so a widened entry fails here
        // even for a URL no probe above names.
        let (allows, denies) = app.state::<os_edge::Granted>().0.lock().unwrap().clone();
        let mut allows: Vec<String> = allows.iter().map(Value::to_string).collect();
        allows.sort();
        assert_eq!(
            allows,
            [
                r#"{"url":"http://*"}"#,
                r#"{"url":"https://*"}"#,
                r#"{"url":"mailto:*"}"#,
                r#"{"url":"tel:*"}"#,
            ],
            "the phone's opener scope changed"
        );
        assert!(
            denies.is_empty(),
            "the phone's opener gained deny entries: {denies:?}"
        );
    }

    /// No link on the phone opens without the app's confirm dialog. The
    /// opener's own click handler is a script Tauri injects into every page
    /// from the plugin's `initialization_script_2`; with one there, a
    /// `target=_blank` or Ctrl- or Shift-clicked link opens with no dialog.
    #[test]
    fn the_phone_opener_injects_no_click_handler_into_the_webview() {
        use tauri::plugin::Plugin;

        // The plugin's default carries the handler, so this oracle can see one.
        let default = tauri_plugin_opener::init::<MockRuntime>().initialization_script_2();
        let handler = default.map(|s| s.script).unwrap_or_default();
        assert!(
            handler.contains("addEventListener(\"click\"")
                && handler.contains("plugin:opener|open_url"),
            "the opener's default no longer injects its click handler: {handler:?}"
        );

        let shipped = opener::<MockRuntime>();
        assert_eq!(shipped.name(), "opener", "the phone ships another plugin");
        let injected = shipped.initialization_script_2().map(|s| s.script);
        assert_eq!(
            injected, None,
            "the phone's opener injects a click handler that skips the confirm dialog"
        );
    }

    fn defaults(json: &str) -> HashMap<String, Value> {
        serde_json::from_str(json).expect("shipped default is a JSON object")
    }

    /// The boot the shell runs, against a real store. Every shipped declaration
    /// must reach it: one dropped from this composition leaves the phone with a
    /// setting it has no screen to write, and nothing else would notice.
    #[test]
    fn boot_writes_every_shipped_declaration_into_a_fresh_store() {
        let scratch = Scratch::new("boot-fresh");
        let app = app();

        boot(app.handle(), scratch.file()).expect("boot");

        let saved = scratch.saved();
        for (keys, default) in [
            (phone_lock::KEYS.as_slice(), phone_lock::SHIPPED_DEFAULT),
            (link_retry::KEYS.as_slice(), link_retry::SHIPPED_DEFAULT),
            (link_route::KEYS.as_slice(), link_route::SHIPPED_DEFAULT),
            (offline::KEYS.as_slice(), offline::SHIPPED_DEFAULT),
        ] {
            let want = defaults(default);
            for key in keys {
                assert_eq!(saved.get(*key), want.get(*key), "{key} was not booted");
            }
        }
        // The lock the boot manages is parsed from that store, so a lock
        // declaration that never landed refuses every link command.
        app.state::<phone_lock::PhoneLock>()
            .declaration()
            .expect("the booted store declares the lock");
    }

    /// The two declarations are seeded apart: a phone that has only ever
    /// declared its lock still owes a redial budget, and a composition that
    /// stops at the first non-empty seed would strand it.
    #[test]
    fn a_store_holding_one_declaration_still_gets_the_other() {
        let scratch = Scratch::new("boot-partial");
        let held = json!({ phone_lock::KEY_ENABLED: false });
        std::fs::write(&scratch.0, held.to_string()).expect("seed the held store");

        let app = app();
        boot(app.handle(), scratch.file()).expect("boot");

        let saved = scratch.saved();
        let want = defaults(link_retry::SHIPPED_DEFAULT);
        for key in link_retry::KEYS {
            assert_eq!(saved.get(key), want.get(key), "{key} was not booted");
        }
        assert_eq!(
            saved.get(phone_lock::KEY_ENABLED),
            Some(&json!(false)),
            "the user's own lock declaration was overwritten"
        );
        assert!(!saved.contains_key(phone_lock::KEY_KEYCHAIN_POLICY));
    }

    /// A phone that already holds its redial bounds still gets the route look, which a later
    /// build added: seeded with them, it would never reach a phone set up before it.
    #[test]
    fn a_store_holding_the_redial_bounds_still_gets_the_route_look() {
        let scratch = Scratch::new("boot-route");
        let held = defaults(link_retry::SHIPPED_DEFAULT);
        std::fs::write(
            &scratch.0,
            serde_json::to_string(&held).expect("the held store"),
        )
        .expect("seed the held store");

        let app = app();
        boot(app.handle(), scratch.file()).expect("boot");

        let saved = scratch.saved();
        let want = defaults(link_route::SHIPPED_DEFAULT);
        assert_eq!(
            saved.get(link_route::KEY_PATH_CHECK_MS),
            want.get(link_route::KEY_PATH_CHECK_MS)
        );
    }

    /// A phone paired under a retired retry count still holds it, and gives up before a
    /// restarting desktop answers. Its boot lifts the count to the shipped one and saves it; a
    /// count the user holds, and every other declaration, stays as it was.
    #[test]
    fn a_retired_retry_count_is_lifted_at_boot_and_a_users_count_is_not() {
        let want = defaults(link_retry::SHIPPED_DEFAULT);

        let scratch = Scratch::new("boot-lift");
        let mut held = want.clone();
        held.insert(
            link_retry::KEY_RETRY_ATTEMPTS.into(),
            json!(link_retry::RETIRED_RETRY_ATTEMPTS[0]),
        );
        held.insert(link_retry::KEY_RETRY_FIRST_MS.into(), json!(700));
        held.insert(phone_lock::KEY_ENABLED.into(), json!(false));
        std::fs::write(&scratch.0, json!(held).to_string()).expect("seed the held store");
        boot(app().handle(), scratch.file()).expect("boot");
        let saved = scratch.saved();
        assert_eq!(
            saved.get(link_retry::KEY_RETRY_ATTEMPTS),
            want.get(link_retry::KEY_RETRY_ATTEMPTS),
            "the retired count was not lifted"
        );
        assert_eq!(saved.get(link_retry::KEY_RETRY_FIRST_MS), Some(&json!(700)));
        assert_eq!(saved.get(phone_lock::KEY_ENABLED), Some(&json!(false)));

        let scratch = Scratch::new("boot-keep");
        let mut held = want.clone();
        held.insert(link_retry::KEY_RETRY_ATTEMPTS.into(), json!(20));
        held.insert(phone_lock::KEY_ENABLED.into(), json!(false));
        std::fs::write(&scratch.0, json!(held).to_string()).expect("seed the held store");
        boot(app().handle(), scratch.file()).expect("boot");
        assert_eq!(
            scratch.saved().get(link_retry::KEY_RETRY_ATTEMPTS),
            Some(&json!(20)),
            "the user's count was changed"
        );
    }

    /// A store still holding the retired Face ID only method: the boot that finds it
    /// refuses the lock in plain words and saves the shipped method, so the NEXT
    /// launch unlocks. Moved before the parse, the owner is never told; never saved,
    /// the phone stays locked for good.
    #[test]
    fn a_retired_unlock_method_is_refused_once_and_the_next_boot_unlocks() {
        let scratch = Scratch::new("boot-retired");
        let (retired, _) = phone_lock::RETIRED_KEYCHAIN_POLICY_VALUES[0];
        // Every other declaration already held, so no seed write can carry the move to disk.
        let mut held = defaults(link_retry::SHIPPED_DEFAULT);
        held.insert(phone_lock::KEY_ENABLED.into(), json!(true));
        held.insert(phone_lock::KEY_KEYCHAIN_POLICY.into(), json!(retired));
        std::fs::write(&scratch.0, json!(held).to_string()).expect("seed the held store");

        let first = app();
        boot(first.handle(), scratch.file()).expect("boot");
        let err = first
            .state::<phone_lock::PhoneLock>()
            .declaration()
            .expect_err("the retired method was accepted")
            .clone();
        assert!(
            matches!(err, phone_lock::LockDeclarationError::Retired { .. }),
            "{err:?}"
        );
        let want = defaults(phone_lock::SHIPPED_DEFAULT);
        let saved = scratch.saved();
        assert_eq!(
            saved.get(phone_lock::KEY_KEYCHAIN_POLICY),
            want.get(phone_lock::KEY_KEYCHAIN_POLICY),
            "the retired method was not moved for the next launch"
        );
        assert_eq!(saved.get(phone_lock::KEY_ENABLED), Some(&json!(true)));
        drop(first);

        let second = app();
        boot(second.handle(), scratch.file()).expect("second boot");
        let declared = second
            .state::<phone_lock::PhoneLock>()
            .declaration()
            .expect("the next launch parses")
            .clone();
        assert_eq!(
            declared.keychain_policy,
            phone_lock::KeychainPolicy::UserPresence
        );
    }

    /// The composition `run` ships, driven through the real setup hook to the
    /// real store path. Nothing else observes that line: drop it, or point it at
    /// another file, and a fresh install parses no declaration, so `PhoneLock`
    /// takes its locked arm and every link command is refused for good.
    ///
    /// The builder handed in is BARE. Adding the store plugin here would supply
    /// the one thing the boot hook needs, so dropping it from the shipped
    /// composition would leave every test green and every phone unbooted.
    #[test]
    fn the_shipped_composition_boots_the_store_the_webview_reads() {
        let home = ScratchHome::new("boot");

        let mut context = mock_context(noop_assets());
        context.config_mut().identifier = "io.hylla.mobile.boot-test".into();
        let mut app = shipped(mock_builder(), context).expect("mock app");

        // Before the hook runs, so a HOME the path resolver ignored fails here
        // rather than in the phone owner's own app-data directory.
        let dir = app.path().app_data_dir().expect("app data dir");
        assert!(dir.starts_with(&home.path), "boot would write to {dir:?}");
        // The mock runtime's iteration is a no-op. It is here because `build`
        // defers the setup hook and the hook is the whole subject.
        #[allow(deprecated)]
        app.run_iteration(|_, _| {});

        let bytes = std::fs::read(dir.join(phone_lock::STORE))
            .expect("the shipped boot saved the store the webview reads");
        let saved: HashMap<String, Value> =
            serde_json::from_slice(&bytes).expect("the store is a JSON object");
        for (keys, default) in [
            (phone_lock::KEYS.as_slice(), phone_lock::SHIPPED_DEFAULT),
            (link_retry::KEYS.as_slice(), link_retry::SHIPPED_DEFAULT),
            (link_route::KEYS.as_slice(), link_route::SHIPPED_DEFAULT),
            (offline::KEYS.as_slice(), offline::SHIPPED_DEFAULT),
        ] {
            let want = defaults(default);
            for key in keys {
                assert_eq!(saved.get(*key), want.get(*key), "{key} was not booted");
            }
        }
        app.state::<phone_lock::PhoneLock>()
            .declaration()
            .expect("the shipped boot manages a declared lock");
        // Unmanaged, every command taking one is refused at the IPC boundary
        // for a reason no screen can act on, and no test of a command's own
        // logic sees it: the composition is where they are supplied.
        app.state::<link_identity::Secrets>();
        app.state::<link_commands::LinkSession>();
        app.state::<markup::OpenMarkup>();
        // The setup hook opened the phone's own recovery store, under its own
        // data directory, and handed it to the commands: without it every box
        // on the phone says its words are not kept. A folder alone is not
        // enough, so the managed store is asked to load and keep a box.
        let store = app
            .state::<recovery::RecoveryState>()
            .store()
            .unwrap_or_else(|e| panic!("the shipped setup left no open recovery store: {e}"));
        let epoch = store.load().expect("the managed store loads").epoch;
        let record = hylla_recovery::Record {
            key: "comment/boot".into(),
            generation: hylla_recovery::Generation { epoch, seq: 1 },
            moved_from: None,
            body: serde_json::json!({ "text": "typed at boot" }),
        };
        assert_eq!(
            hylla_recovery::answer_write(&store, &record).expect("the managed store writes"),
            hylla_recovery::WriteAnswer::Written
        );
        let kept = std::fs::read_dir(dir.join(recovery::DIR))
            .unwrap_or_else(|e| panic!("no recovery folder under {dir:?}: {e}"))
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().ends_with(".json"));
        assert!(
            kept,
            "the managed store wrote outside {dir:?}/{}",
            recovery::DIR
        );
    }

    /// A cold start opens the URL before the webview listens: the shipped
    /// composition holds it until the webview takes it, once, parsed against
    /// the scheme this build's config declares.
    #[test]
    fn an_opened_link_waits_for_the_webview_and_is_taken_once() {
        let _home = ScratchHome::new("link");

        let mut context = mock_context(noop_assets());
        context.config_mut().identifier = "io.hylla.mobile.link-test".into();
        context
            .config_mut()
            .plugins
            .0
            .insert(question_link::CONFIG_KEY.into(), json!({"scheme": "hylla"}));
        let app = shipped(mock_builder(), context).expect("mock app");

        let opened: tauri::Url = "hylla://question?id=hylla-work%40main%2Fquestion%2Fq1"
            .parse()
            .unwrap();
        on_event(app.handle(), tauri::RunEvent::Opened { urls: vec![opened] });

        let take = || question_link::question_link_take(app.state());
        assert_eq!(
            take(),
            Some(question_link::OpenedLink::Question {
                id: "hylla-work@main/question/q1".into()
            })
        );
        assert_eq!(take(), None, "a link is taken once");
    }

    /// A tapped Apple push hands over the link the desktop put in it. The
    /// shipped composition opens it exactly as a link iOS opened the app with:
    /// held for the webview, read against this build's own scheme, and a link
    /// that is not this build's, or not a link at all, opens nothing.
    #[test]
    fn a_tapped_push_opens_its_link_through_the_opened_link_route() {
        let _home = ScratchHome::new("tap");

        let mut context = mock_context(noop_assets());
        context.config_mut().identifier = "io.hylla.mobile.tap-test".into();
        context
            .config_mut()
            .plugins
            .0
            .insert(question_link::CONFIG_KEY.into(), json!({"scheme": "hylla"}));
        let app = shipped(mock_builder(), context).expect("mock app");
        let take = || question_link::question_link_take(app.state());

        let mut seen = Vec::new();
        for link in [
            "hylla://question?id=hylla-work%40main%2Fquestion%2Fq1",
            "hylla://terminal?id=4&pid=812",
            "other://question?id=q1",
            "not a link",
        ] {
            question_link::on_tapped(app.handle(), link);
            seen.push(take());
        }

        assert_eq!(
            seen,
            [
                Some(question_link::OpenedLink::Question {
                    id: "hylla-work@main/question/q1".into()
                }),
                Some(question_link::OpenedLink::Terminal { id: 4, pid: 812 }),
                Some(question_link::OpenedLink::Unknown),
                Some(question_link::OpenedLink::Unknown),
            ]
        );
        assert_eq!(take(), None, "a tap is taken once");
    }

    /// Every command name the webview calls. Restated here on purpose: the
    /// handler list is a macro, so a name can only be checked against a second
    /// copy — which at least makes dropping one a two-site edit rather than the
    /// silent deletion of a screen's only route to the phone.
    const COMMANDS: [&str; 26] = [
        "hylla_recovery_load",
        "hylla_recovery_write",
        "hylla_recovery_delete",
        "hylla_recovery_remove_unreadable",
        "markup_stage",
        "markup_open",
        "markup_pending",
        "markup_read",
        "markup_discard",
        "link_device_public_key",
        "link_pair",
        "link_pair_cancel",
        "link_pair_cleaned",
        "link_pair_validate",
        "link_open",
        "link_path",
        "link_repin",
        "link_send",
        "link_close",
        "link_abandon",
        "link_forget",
        "link_status",
        "phone_unlock",
        "phone_lock_state",
        "push_device_token",
        "question_link_take",
    ];

    fn invoke(webview: &tauri::WebviewWindow<MockRuntime>, cmd: &str) -> String {
        let request = tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().expect("mock ipc url"),
            body: tauri::ipc::InvokeBody::default(),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        };
        match tauri::test::get_ipc_response(webview, request) {
            Ok(body) => format!("{body:?}"),
            Err(e) => format!("{e:?}"),
        }
    }

    /// A name missing from the shipped handler list is a screen that can never
    /// work — the phone calls it, the webview is told the command does not
    /// exist, and every Rust test of the command itself still passes.
    #[test]
    fn every_command_the_webview_calls_is_registered() {
        let _home = ScratchHome::new("handlers");

        let mut context = mock_context(noop_assets());
        context.config_mut().identifier = "io.hylla.mobile.handler-test".into();
        let app = shipped(mock_builder(), context).expect("mock app");
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock webview");

        // The oracle read against a name nobody registered: without this, a
        // refusal tauri stopped spelling this way would pass every name below.
        let absent = invoke(&webview, "link_no_such_command");
        assert!(
            absent.contains("not found"),
            "an unregistered command no longer reads as missing: {absent}"
        );
        for cmd in COMMANDS {
            let answer = invoke(&webview, cmd);
            assert!(
                !answer.contains("not found"),
                "`{cmd}` is not in the shipped handler list: {answer}"
            );
        }
    }
}
