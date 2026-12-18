//! A route saved in Settings must be usable by the board in the same app process.

#![cfg(target_os = "macos")]

use crate::real_app;

use std::time::Duration;

use hylla_test_support::fixture_server::spawn_bag_of_words_embeddings_server;
use real_app::{wdio_bin, RealApp, SHOT_DIR_ENV};
use serde_json::{json, Value};

async fn visible(app: &RealApp, selector: &str) {
    app.until_ok(
        selector,
        Duration::from_secs(20),
        &format!(
            "const done = arguments[arguments.length - 1];
             const e = document.querySelector({});
             done({{ ok: !!e && !e.disabled && e.getClientRects().length > 0 }});",
            serde_json::to_string(selector).expect("selector JSON")
        ),
    )
    .await;
}

async fn click(app: &RealApp, selector: &str) {
    visible(app, selector).await;
    let result = app
        .run_async_with(
            "const [selector, done] = arguments;
         const e = document.querySelector(selector);
         e.scrollIntoView({ block: 'center' });
         e.click(); done(true);",
            json!([selector]),
        )
        .await;
    assert_eq!(result, true);
}

async fn select_tab(app: &RealApp, selector: &str, destination: &str) {
    visible(app, selector).await;
    // Radix tabs activate on focus or Enter, not on the button's click event alone.
    let result = app
        .run_async_with(
            "const [selector, done] = arguments;
         const e = document.querySelector(selector);
         e.scrollIntoView({ block: 'center' });
         e.focus();
         e.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
         done(document.activeElement === e);",
            json!([selector]),
        )
        .await;
    assert_eq!(result, true, "tab must receive focus: {selector}");
    app.until_ok(
        &format!("selected tab {selector} and destination {destination}"),
        Duration::from_secs(20),
        &format!(
            "const done = arguments[arguments.length - 1];
             const tab = document.querySelector({});
             const panel = document.getElementById(tab?.getAttribute('aria-controls'));
             const destination = panel?.querySelector({});
             done({{ ok: tab?.getAttribute('aria-selected') === 'true'
               && panel?.getAttribute('role') === 'tabpanel'
               && panel?.getAttribute('aria-labelledby') === tab.id
               && panel.getClientRects().length > 0
               && !!destination && destination.getClientRects().length > 0,
               selected: tab?.getAttribute('aria-selected'),
               panel: panel?.id, destination: !!destination }});",
            serde_json::to_string(selector).expect("tab selector JSON"),
            serde_json::to_string(destination).expect("destination selector JSON"),
        ),
    )
    .await;
}

async fn fill(app: &RealApp, selector: &str, value: &str) {
    visible(app, selector).await;
    app.run_async_with(
        "const [selector, value, done] = arguments;
         const e = document.querySelector(selector);
         e.focus();
         Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, value);
         e.dispatchEvent(new Event('input', { bubbles: true }));
         done(true);",
        json!([selector, value]),
    )
    .await;
}

async fn choose(app: &RealApp, selector: &str, name: &str) {
    visible(app, selector).await;
    app.run_async_with(
        "const [selector, done] = arguments;
         const e = document.querySelector(selector);
         e.focus();
         e.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
         done(true);",
        json!([selector]),
    )
    .await;
    app.until_ok(
        name,
        Duration::from_secs(20),
        &format!(
            "const done = arguments[arguments.length - 1];
             done({{ ok: [...document.querySelectorAll('[role=option]')]
               .some(e => e.textContent.trim() === {} && e.getClientRects().length > 0) }});",
            serde_json::to_string(name).expect("option JSON")
        ),
    )
    .await;
    app.run_async_with(
        "const [name, done] = arguments;
         const e = [...document.querySelectorAll('[role=option]')]
           .find(e => e.textContent.trim() === name);
         e.focus();
         e.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
         done(true);",
        json!([name]),
    )
    .await;
}

async fn read(app: &RealApp, command: &str) -> Value {
    let result = app
        .run_async_with(
            "const [command, done] = arguments;
         window.__TAURI_INTERNALS__.invoke(command)
           .then(value => done({ ok: true, value }))
           .catch(error => done({ ok: false, error }));",
            json!([command]),
        )
        .await;
    assert_eq!(result["ok"], true, "{result}");
    result["value"].clone()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN and HYLLA_REALAPP_SHOT_DIR, run with --run-ignored only"]
async fn real_app_settings_route_enables_board_meaning_without_restart() {
    let bin = wdio_bin("real_app_board_search_setup");
    let shots = std::path::PathBuf::from(
        std::env::var(SHOT_DIR_ENV).expect("declare a retained screenshot directory"),
    );
    assert!(
        shots.is_dir(),
        "screenshot directory must exist: {}",
        shots.display()
    );
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("disposable data");
    let provider = spawn_bag_of_words_embeddings_server(16, None, "unused-refusal-marker");
    // No route is seeded: startup must precede both Settings writes.
    let app = RealApp::launch(&bin, data.path()).await;
    click(&app, "button[aria-label=Settings]").await;
    app.switch_to("settings").await;
    select_tab(
        &app,
        "[data-settings-tab=models]",
        "[data-testid=embed-route-edit]",
    )
    .await;
    let models = read(&app, "hylla_model_settings_list").await;
    assert!(
        !models
            .as_array()
            .expect("model rows")
            .iter()
            .any(|row| row["algo_id"] == "embed_content"),
        "fresh route required: {models}"
    );
    let providers = read(&app, "hylla_provider_settings_list").await;
    assert!(
        !providers
            .as_array()
            .expect("provider rows")
            .iter()
            .any(|row| row["provider_id"] == "setup_fixture"),
        "fresh provider required: {providers}"
    );
    let initial = read(&app, "hylla_board_search_settings_get").await;
    assert_eq!(
        initial["embeddings"], false,
        "fresh board declaration: {initial}"
    );

    click(&app, "[data-testid=embed-route-edit]").await;
    fill(&app, "#embed-field-model", "setup_fixture/bag-of-words").await;
    fill(
        &app,
        "#embed-field-base_url",
        &format!("{}/v1", provider.base_url),
    )
    .await;
    choose(&app, "#embed-field-auth_mode", "Nothing — open endpoint").await;
    fill(&app, "#embed-field-embedding_dim", "16").await;
    click(&app, "button[aria-label='Show limits and timeouts']").await;
    fill(&app, "#embed-field-max_input_tokens", "8192").await;
    fill(&app, "#embed-field-tokenizer", "cl100k_base").await;
    choose(&app, "#embed-field-fallback_policy", "Skip it and say so").await;
    fill(&app, "#embed-field-timeout_ms", "5000").await;
    fill(&app, "#embed-field-connect_timeout_ms", "5000").await;
    click(&app, "[data-testid=embed-route-save]").await;
    app.until_ok(
        "saved route summary",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         done({ ok: !document.querySelector('[data-testid=embed-route-form]')
           && document.querySelector('[data-testid=embed-route-summary]')?.textContent
             .includes('setup_fixture/bag-of-words'),
           error: document.querySelector('[data-testid=embed-route-error]')?.textContent });",
    )
    .await;
    let models = read(&app, "hylla_model_settings_list").await;
    let model = models
        .as_array()
        .expect("model rows")
        .iter()
        .find(|row| row["algo_id"] == "embed_content")
        .expect("UI saved model");
    assert_eq!(model["setting"]["model"], "setup_fixture/bag-of-words");
    assert_eq!(model["setting"]["embedding_dim"], 16);
    let providers = read(&app, "hylla_provider_settings_list").await;
    let stored = providers
        .as_array()
        .expect("provider rows")
        .iter()
        .find(|row| row["provider_id"] == "setup_fixture")
        .expect("UI saved provider");
    assert_eq!(
        stored["setting"]["base_url"],
        format!("{}/v1", provider.base_url)
    );
    assert_eq!(stored["setting"]["auth_mode"], "none");
    app.screenshot(&shots.join("settings-route-saved.png"))
        .await;

    // Mounting Board after the save reads the current model list, without restarting Hylla.
    select_tab(
        &app,
        "[data-settings-tab=board]",
        "[data-testid=board-search-setting]",
    )
    .await;
    choose(
        &app,
        "[data-testid=board-search-model]",
        "Content embedding model",
    )
    .await;
    app.until_ok("board model saved while meaning is off", Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('hylla_board_search_settings_get')
           .then(value => done({ ok: value.embedding_model === 'embed_content' && !value.embeddings, value }))
           .catch(error => done({ ok: false, error }));").await;
    fill(&app, "[data-testid=board-search-closeness]", "-1").await;
    app.run_async(
        "const done = arguments[arguments.length - 1];
        document.querySelector('[data-testid=board-search-closeness]').blur(); done(true);",
    )
    .await;
    app.until_ok(
        "closeness saved",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('hylla_board_search_settings_get')
           .then(value => done({ ok: value.similarity_threshold === -1, value }))
           .catch(error => done({ ok: false, error }));",
    )
    .await;
    click(&app, "[data-testid=board-search-meaning]").await;
    let outcome = app
        .until_ok(
            "meaning enabled or visible refusal",
            Duration::from_secs(20),
            "const done = arguments[arguments.length - 1];
         const row = document.querySelector('[data-testid=board-search-setting]');
         const enabled = row?.querySelector('[data-testid=board-search-meaning]')
           ?.getAttribute('aria-checked') === 'true';
         const alert = row?.querySelector('[role=alert][data-tone=error]');
         done({ ok: enabled || !!alert, enabled, error: alert?.textContent });",
        )
        .await;
    app.screenshot(&shots.join("settings-board-meaning-result.png"))
        .await;
    let stored = read(&app, "hylla_board_search_settings_get").await;
    // Capture and end the disposable app before asserting, including on the expected refusal.
    drop(app.end().await);
    assert_eq!(
        outcome["enabled"], true,
        "same-process UI enable refused: {outcome}; readback: {stored}"
    );
    assert_eq!(stored["embeddings"], true, "{stored}");
    assert_eq!(stored["embedding_model"], "embed_content", "{stored}");
    assert_eq!(stored["similarity_threshold"], -1, "{stored}");
}
