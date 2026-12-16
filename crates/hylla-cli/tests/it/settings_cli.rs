//! `hylla settings` through the real binary, with no config file: reads mint
//! nothing, writes validate before they land, and what is stored is exactly
//! what the operator set.

use std::path::Path;

use camino::Utf8PathBuf;
use hylla_settings::SettingsDb;
use serde_json::{Value, json};

use crate::settings_rows;

use settings_rows::{hylla, settings_set, try_settings_set};

fn json_out(data_dir: &Path, args: &[&str]) -> Value {
    let out = hylla(data_dir)
        .arg("--json")
        .arg("settings")
        .args(args)
        .output()
        .expect("run hylla settings");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json report")
}

fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    row["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|f| f["key"] == json!(key))
        .unwrap_or_else(|| panic!("no {key}: {row}"))
}

fn settings_db(data_dir: &Path) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(data_dir.join("settings.db")).expect("utf8")
}

async fn stored(data_dir: &Path, key: &str) -> Option<Value> {
    SettingsDb::open(&settings_db(data_dir))
        .await
        .expect("open settings.db")
        .setting_get(key)
        .await
        .expect("read row")
        .map(|e| e.value)
}

fn refused(data_dir: &Path, key: &str, value: &str) -> String {
    let out = try_settings_set(data_dir, key, value);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(!out.status.success(), "{key} {value} must refuse");
    stderr
}

#[tokio::test(flavor = "multi_thread")]
async fn phone_link_reset_removes_only_the_whole_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let key = hylla_settings::PHONE_LINK_KEY;
    let link = hylla_settings::shipped_phone_link().expect("shipped declaration");
    let value = serde_json::to_string(&link).expect("json");
    settings_set(data, key, &value);
    let before = stored(data, key).await.expect("stored phone link");
    let reset = json_out(data, &["reset", key]);
    assert_eq!(reset["removed"], json!(true), "{reset}");
    assert_eq!(stored(data, key).await, None);
    settings_set(data, key, &value);
    for field in ["enabled", "not_a_field"] {
        let out = hylla(data)
            .args(["settings", "reset", key, field])
            .output()
            .expect("run field reset");
        assert!(!out.status.success(), "field reset must refuse");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains("whole"), "{error}");
        assert_eq!(stored(data, key).await, Some(before.clone()));
    }
    let reset = json_out(data, &["reset", key]);
    assert_eq!(reset["removed"], json!(true), "{reset}");
    assert_eq!(stored(data, key).await, None);
    let again = json_out(data, &["reset", key]);
    assert_eq!(again["removed"], json!(false), "{again}");
}

#[tokio::test(flavor = "multi_thread")]
async fn get_reads_a_shipped_agent_type_from_an_existing_unseeded_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = SettingsDb::open(&settings_db(dir.path()))
        .await
        .expect("open");
    assert!(
        db.agent_type_get_by_name("builder")
            .await
            .unwrap()
            .is_none()
    );
    let row = json_out(dir.path(), &["get", "agent_types/builder"]);
    assert_eq!(field(&row, "agent_types/builder.name")["value"], "builder");
    assert_eq!(
        field(&row, "agent_types/builder.start_profile")["value"],
        "claude-code"
    );
    assert!(
        db.agent_type_get_by_name("builder")
            .await
            .unwrap()
            .is_none(),
        "get stored the shipped builder declaration"
    );
    assert_eq!(field(&row, "agent_types/builder.name")["source"], "shipped");

    db.seed_default_agent_types().await.unwrap();
    let builder = db.agent_type_get_by_name("builder").await.unwrap().unwrap();
    assert!(db.agent_type_delete(&builder.id).await.unwrap());
    let error = failed_output(dir.path(), &["get", "agent_types/builder"]);
    assert!(error.contains("no agent type"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_accepts_a_model_less_type_when_only_an_optional_component_uses_model() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    seeded(data, true).await;
    let db = SettingsDb::open(&settings_db(data)).await.unwrap();
    let builder = db.agent_type_get_by_name("builder").await.unwrap().unwrap();
    let mut edited = builder.declaration.stated();
    edited.model = Some(String::new());
    db.agent_type_upsert(Some(&builder.id), &edited)
        .await
        .unwrap();
    let profile = json!({"before_text":"", "components":[
        {"component":"claude-program", "optional":false},
        {"component":"claude-model", "optional":true}
    ]});
    settings_set(data, "start_profiles/optional-model", &profile.to_string());
    settings_set(
        data,
        "agent_types/builder",
        r#"{"start_profile":"optional-model"}"#,
    );
    let got = json_out(data, &["get", "agent_types/builder"]);
    assert_eq!(
        field(&got, "agent_types/builder.start_profile")["value"],
        "optional-model"
    );
}

#[test]
fn settings_refuses_a_missing_type_and_non_json_profile_input() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let key = "agent_types/builder";
    settings_set(data, key, r#"{"start_profile":"codex"}"#);
    for (target, patch, reason) in [
        (
            "agent_types/no-such-type",
            r#"{"start_profile":"claude-code"}"#,
            "no agent type",
        ),
        (key, "not JSON", "give only start_profile as a string"),
    ] {
        let error = refused(data, target, patch);
        assert!(error.contains(reason), "{error}");
        let got = json_out(data, &["get", key]);
        assert_eq!(
            field(&got, "agent_types/builder.start_profile")["value"],
            "codex"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_type_profile_settings_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let key = "agent_types/builder";
    let row = json_out(dir.path(), &["get", key]);
    assert_eq!(field(&row, "agent_types/builder.name")["value"], "builder");
    assert_eq!(
        field(&row, "agent_types/builder.start_profile")["value"],
        "claude-code"
    );
    assert!(!settings_db(dir.path()).exists(), "get created settings.db");
    for profile in ["codex", "claude-code", "codex"] {
        settings_set(
            dir.path(),
            key,
            &json!({"start_profile": profile}).to_string(),
        );
        let got = json_out(dir.path(), &["get", key]);
        assert_eq!(
            field(&got, "agent_types/builder.start_profile")["value"],
            profile
        );
        assert_eq!(
            field(&got, "agent_types/builder.model")["value"],
            field(&row, "agent_types/builder.model")["value"]
        );
    }
    for (patch, reason) in [
        (
            json!({"start_profile":"absent-profile"}),
            "no start profile named",
        ),
        (
            json!({"start_profile":"claude-code", "model":"other"}),
            "only start_profile",
        ),
    ] {
        let error = refused(dir.path(), key, &patch.to_string());
        assert!(error.contains(reason), "{error}");
        let got = json_out(dir.path(), &["get", key]);
        assert_eq!(
            field(&got, "agent_types/builder.start_profile")["value"],
            "codex"
        );
    }
    let db = SettingsDb::open(&settings_db(dir.path()))
        .await
        .expect("settings");
    let builder = db.agent_type_get_by_name("builder").await.unwrap().unwrap();
    let mut edited = builder.declaration.stated();
    edited.model = Some("chosen-model".to_owned());
    db.agent_type_upsert(Some(&builder.id), &edited)
        .await
        .unwrap();
    json_out(dir.path(), &["reset", key]);
    let got = json_out(dir.path(), &["get", key]);
    assert_eq!(
        field(&got, "agent_types/builder.start_profile")["value"],
        "claude-code"
    );
    assert_eq!(
        field(&got, "agent_types/builder.model")["value"],
        "chosen-model"
    );
    json_out(
        dir.path(),
        &["reset", &format!("agent_types/{}", builder.id)],
    );
    let got = json_out(dir.path(), &["get", key]);
    assert_eq!(
        field(&got, "agent_types/builder.model")["value"],
        field(&row, "agent_types/builder.model")["value"]
    );
    edited.name = "custom".to_owned();
    edited.model = Some(String::new());
    db.agent_type_upsert(None, &edited).await.unwrap();
    let custom = "agent_types/custom";
    let before = json_out(dir.path(), &["get", custom]);
    let error = refused(dir.path(), custom, r#"{"start_profile":"claude-code"}"#);
    assert!(error.contains("needs a model"), "{error}");
    let reset = hylla(dir.path())
        .args(["settings", "reset", custom])
        .output()
        .unwrap();
    assert!(!reset.status.success());
    let error = String::from_utf8_lossy(&reset.stderr);
    assert!(
        error.contains("refused to reset `agent_types/custom`; nothing was written"),
        "{error}"
    );
    assert!(
        error.contains("no shipped start profile") && error.contains("set agent_types/custom"),
        "{error}"
    );
    assert_eq!(json_out(dir.path(), &["get", custom]), before);
}

#[test]
fn list_on_a_fresh_root_reads_shipped_and_mints_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let report = json_out(dir.path(), &["list"]);
    let notify = report["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["key"] == json!("notify"))
        .expect("notify listed");
    let enabled = field(notify, "notify.enabled");
    assert_eq!(enabled["value"], json!(false), "{report}");
    assert_eq!(enabled["source"], json!("shipped"), "{report}");
    assert!(
        !settings_db(dir.path()).exists(),
        "a read verb created settings.db"
    );
}

#[test]
fn get_on_a_fresh_root_reads_shipped_and_mints_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let got = json_out(dir.path(), &["get", "notify"]);
    assert_eq!(field(&got, "notify.enabled")["source"], json!("shipped"));
    assert!(
        !settings_db(dir.path()).exists(),
        "a read verb created settings.db"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn reset_refuses_a_field_the_row_cannot_hold() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    settings_rows::declare_embedding(data);
    for (key, bad) in [
        ("models.embed_content", "embedding_dimm"),
        ("providers.fixture", "base_urll"),
        ("notify", "urll"),
    ] {
        let before = stored(data, key).await;
        let out = hylla(data)
            .args(["settings", "reset", key, bad])
            .output()
            .expect("run hylla settings reset");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{key} {bad} must refuse");
        assert!(stderr.contains("is not a field of"), "{key}: {stderr}");
        assert_eq!(stored(data, key).await, before, "{key}: a refusal wrote");
    }
    json_out(data, &["reset", "models.embed_content", "margin"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn set_get_refuse_and_reset_notify() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let declared = json!({"enabled": true, "kind": "ntfy", "url": "https://ntfy.sh/t",
                          "timeout_ms": 5000, "connect_timeout_ms": 3000});
    settings_set(data, "notify", &declared.to_string());

    let got = json_out(data, &["get", "notify"]);
    for (key, value) in declared.as_object().expect("object") {
        let f = field(&got, &format!("notify.{key}"));
        assert_eq!(&f["value"], value, "{got}");
        assert_eq!(f["source"], json!("settings:notify"), "{got}");
    }
    assert_eq!(field(&got, "notify.token_env_var")["value"], Value::Null);
    assert_eq!(stored(data, "notify").await, Some(declared.clone()));

    let stderr = refused(data, "notify", r#"{"timeout_ms":0}"#);
    assert!(stderr.contains("notify.timeout_ms"), "{stderr}");
    assert_eq!(
        stored(data, "notify").await,
        Some(declared.clone()),
        "a refusal wrote"
    );

    let stderr = refused(data, "notify", r#"{"urll":"x"}"#);
    assert!(stderr.contains("unknown field"), "{stderr}");
    assert!(stderr.contains("urll"), "{stderr}");
    assert_eq!(stored(data, "notify").await, Some(declared));

    json_out(data, &["reset", "notify"]);
    assert_eq!(stored(data, "notify").await, None);
    let got = json_out(data, &["get", "notify"]);
    assert_eq!(field(&got, "notify.enabled")["source"], json!("shipped"));
}

/// The browser timer ceiling is the longest wait stored; one above is refused
/// by name before any write.
#[tokio::test(flavor = "multi_thread")]
async fn the_ingest_wait_write_holds_the_timer_ceiling_and_refuses_above_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let at = json!({"timeout_ms": 2_147_483_647_i64});
    settings_set(data, "ingest.wait", &at.to_string());
    assert_eq!(stored(data, "ingest.wait").await, Some(at.clone()));

    let stderr = refused(data, "ingest.wait", r#"{"timeout_ms":2147483648}"#);
    assert!(stderr.contains("ingest.wait.timeout_ms"), "{stderr}");
    assert!(stderr.contains("2147483647"), "{stderr}");
    assert_eq!(
        stored(data, "ingest.wait").await,
        Some(at),
        "a refusal wrote"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_keeps_the_row_sparse_and_reset_field_removes_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    settings_set(data, "notify", r#"{"timeout_ms":5000}"#);
    settings_set(data, "notify", r#"{"connect_timeout_ms":3000}"#);
    assert_eq!(
        stored(data, "notify").await,
        Some(json!({"timeout_ms": 5000, "connect_timeout_ms": 3000}))
    );
    json_out(data, &["reset", "notify", "timeout_ms"]);
    assert_eq!(
        stored(data, "notify").await,
        Some(json!({"connect_timeout_ms": 3000}))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn model_and_provider_rows_are_whole_and_validated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    settings_rows::declare_embedding(data);
    assert!(stored(data, "models.embed_content").await.is_some());
    assert!(stored(data, "providers.fixture").await.is_some());

    let stderr = refused(
        data,
        "models.embed_content",
        r#"{"model":"fixture/x","embedding_dimm":8}"#,
    );
    assert!(stderr.contains("embedding_dimm"), "{stderr}");
    let stderr = refused(
        data,
        "providers.fixture",
        r#"{"base_url":"http://127.0.0.1:1/v1","auth_mode":"none","timeout_ms":0,"connect_timeout_ms":1}"#,
    );
    assert!(stderr.contains("providers.fixture.timeout_ms"), "{stderr}");

    let got = json_out(data, &["get", "models.embed_content"]);
    assert_eq!(
        field(&got, "models.embed_content.embedding_dim")["source"],
        json!("settings:models.embed_content")
    );
}

/// Every lagom ceiling a route names is a settings row.
/// A fresh root reads the shipped definition and mints nothing; `set` stores a
/// whole document after lagom's own reader and the sealed rule accept it; `get`
/// shows what is stored and where it came from; `reset` returns to shipped.
#[tokio::test(flavor = "multi_thread")]
async fn a_lagom_policy_is_a_settings_row_read_set_and_reset() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    const KEY: &str = "lagom.policy.summary";

    let got = json_out(data, &["get", KEY]);
    assert_eq!(
        field(&got, "lagom.policy.summary.origin")["value"],
        "default"
    );
    assert_eq!(field(&got, KEY)["source"], "shipped", "{got}");
    assert!(
        field(&got, KEY)["value"]["tools"]["hylla_submit_summary"].is_object(),
        "{got}"
    );
    let listed = json_out(data, &["list"]);
    let keys: Vec<&str> = listed["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|r| r["key"].as_str())
        .collect();
    for shipped in ["lagom.policy.orchestrator", KEY, "deny_set.claude-summary"] {
        assert!(keys.contains(&shipped), "{shipped} not listed: {keys:?}");
    }
    assert!(
        !settings_db(data).exists(),
        "a read verb created settings.db"
    );

    let sealed = json!({"lagom_policy": 1, "default_presence": "drop", "tools": {"hylla_search": {"presence": "keep"}}});
    for (bad, needle) in [
        (
            json!({"lagom_policy": 1, "default_presence": "keep"}).to_string(),
            "open",
        ),
        (json!({"lagom_policy": 1}).to_string(), "default_presence"),
        (
            json!({"lagom_policy": 2, "default_presence": "drop"}).to_string(),
            "format 2",
        ),
        (
            json!({"lagom_policy": 1, "default_presence": "drop", "toolz": {}}).to_string(),
            "toolz",
        ),
        ("summary.toml".to_owned(), "not JSON"),
    ] {
        let stderr = refused(data, KEY, &bad);
        assert!(stderr.contains(needle), "{bad}: {stderr}");
        assert!(stderr.contains("nothing was written"), "{stderr}");
        assert_eq!(stored(data, KEY).await, None, "{bad}: a refusal wrote");
    }

    settings_set(data, KEY, &sealed.to_string());
    // Stored in lagom's canonical form: every rule spelled out, so the row reads the same
    // whichever lagom writes it next.
    let canonical = json!({"lagom_policy": 1, "default_presence": "drop", "tools":
        {"hylla_search": {"presence": "keep", "description": "passthrough"}}});
    assert_eq!(stored(data, KEY).await, Some(canonical.clone()));
    let got = json_out(data, &["get", KEY]);
    assert_eq!(
        field(&got, "lagom.policy.summary.origin")["value"],
        "changed"
    );
    assert_eq!(field(&got, KEY)["value"], canonical, "{got}");
    assert_eq!(
        field(&got, KEY)["source"],
        format!("settings:{KEY}"),
        "{got}"
    );

    json_out(data, &["reset", KEY]);
    assert_eq!(stored(data, KEY).await, None, "reset deletes the row");
    let got = json_out(data, &["get", KEY]);
    assert_eq!(
        field(&got, "lagom.policy.summary.origin")["value"],
        "default"
    );
}

/// A deny set is a settings row too, and its env switches are screened at the
/// write: a name off the list is refused naming the variable, never its value.
#[tokio::test(flavor = "multi_thread")]
async fn a_deny_set_is_a_settings_row_and_an_env_value_is_screened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    const KEY: &str = "deny_set.mine";

    let stderr = refused(
        data,
        KEY,
        r#"{"deny":[],"settings":{"env":{"ANTHROPIC_API_KEY":"sk-cli-leak"}}}"#,
    );
    assert!(stderr.contains("ANTHROPIC_API_KEY"), "{stderr}");
    assert!(!stderr.contains("sk-cli-leak"), "{stderr}");

    let declared = json!({"deny": ["Bash"], "argv_allow": ["claude"]});
    settings_set(data, KEY, &declared.to_string());
    assert_eq!(stored(data, KEY).await, Some(declared.clone()));
    let got = json_out(data, &["get", KEY]);
    assert_eq!(field(&got, "deny_set.mine.origin")["value"], "custom");
    assert_eq!(field(&got, KEY)["value"], declared);

    let out = hylla(data)
        .args(["settings", "get", "deny_set.no-such"])
        .output()
        .expect("run hylla settings get");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("hylla settings list"),
        "an unknown name points at the list"
    );
}

/// One bad `lagom.policy.*` row does not take `list` down: the others still show, and the bad
/// row is named as invalid with its reason and the fix. `get` on it still refuses.
#[tokio::test(flavor = "multi_thread")]
async fn list_names_a_bad_lagom_row_and_still_shows_the_others() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    const BAD: &str = "lagom.policy.broken";
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .setting_set(BAD, &json!({"lagom_policy": 1, "default_presence": "keep"}))
        .await
        .expect("a row another build wrote");

    let listed = json_out(data, &["list"]);
    let rows = listed["rows"].as_array().expect("rows");
    let keys: Vec<&str> = rows.iter().filter_map(|r| r["key"].as_str()).collect();
    for good in ["notify", "lagom.policy.summary", "deny_set.claude-summary"] {
        assert!(keys.contains(&good), "{good} not listed: {keys:?}");
    }
    let bad = rows
        .iter()
        .find(|r| r["key"] == json!(BAD))
        .unwrap_or_else(|| panic!("{BAD} not named: {keys:?}"));
    assert_eq!(field(bad, "lagom.policy.broken.origin")["value"], "invalid");
    let error = field(bad, "lagom.policy.broken.error")["value"]
        .as_str()
        .expect("reason");
    assert!(error.contains("open"), "{error}");
    assert!(
        error.contains("hylla settings reset lagom.policy.broken"),
        "{error}"
    );

    let out = hylla(data)
        .args(["settings", "get", BAD])
        .output()
        .expect("run hylla settings get");
    assert!(!out.status.success(), "get on a bad row must refuse");
}

/// A stored declaration that does not read refuses the command naming the row
/// and its reason once, then the exact commands that clear it, which work.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_stored_row_refuses_with_the_command_that_clears_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .setting_set("explorer", &json!({"protected_paths": "~/x"}))
        .await
        .expect("the raw row store takes any JSON");

    let out = hylla(data)
        .args(["settings", "list"])
        .output()
        .expect("run hylla settings list");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "a broken row must refuse: {stderr}");
    let root = format!("HYLLA_DATA_DIR='{}'", data.display());
    for want in [
        "\nexplorer: ".to_owned(),
        format!("{root} hylla settings reset explorer\n"),
        format!("{root} hylla settings set explorer '<json>'"),
    ] {
        assert!(stderr.contains(&want), "missing {want:?} in:\n{stderr}");
    }
    assert_eq!(
        (
            stderr.matches("expected a sequence").count(),
            stderr.matches("not a valid declaration").count()
        ),
        (1, 0),
        "the reason is said once, in its own words:\n{stderr}"
    );

    let json = refused_json(data, &["list"]);
    assert_eq!(
        (&json["error"]["type"], &json["error"]["key"]),
        (&json!("invalid_setting"), &json!("explorer")),
        "{json}"
    );

    json_out(data, &["reset", "explorer"]);
    json_out(data, &["list"]);
}

/// The developer's upgrade, through the real binary: a hand-added rust server is kept as an
/// edit, every open says so on stderr naming both commands, `review` shows both sides, and
/// `reset` brings the shipped row back so the warning stops.
#[test]
fn a_kept_edit_is_warned_reviewed_and_reset() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let run = |args: &[&str]| {
        let out = hylla(data).args(args).output().expect("run hylla");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    run(&[
        "lsp",
        "add",
        "rust",
        "--command",
        "rust-analyzer",
        "--arg",
        "--root-marker",
        "Cargo.toml",
        "--root-marker",
        "Cargo.lock",
    ]);

    let warned = run(&["lsp", "list"]);
    assert!(
        warned.contains("lsp_servers/rust keeps your edit")
            && warned.contains("hylla settings review")
            && warned.contains("hylla settings reset lsp_servers/rust"),
        "{warned}"
    );
    let review = json_out(data, &["review"]);
    let rows = review["rows"].as_array().expect("rows");
    let ids: Vec<&str> = rows.iter().filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(ids, ["lsp_servers/rust"], "{review}");
    assert_eq!(
        rows[0]["yours"]["root_markers"],
        json!(["Cargo.toml", "Cargo.lock"])
    );
    assert_ne!(rows[0]["shipped"], rows[0]["yours"]);

    run(&["settings", "reset", "lsp_servers/rust"]);
    let review = json_out(data, &["review"]);
    assert_eq!(review["rows"], json!([]), "{review}");
    let quiet = run(&["lsp", "list"]);
    assert!(!quiet.contains("keeps your edit"), "{quiet}");

    // One plain sentence, said once, on both doors.
    for (args, id) in [
        (
            &["settings", "reset", "lsp_servers/zig"][..],
            "lsp_servers/zig",
        ),
        (&["lsp", "reset", "zig"][..], "lsp_servers/zig"),
        (&["settings", "reset", "nope/x"][..], "nope/x"),
    ] {
        let out = hylla(data).args(args).output().expect("run hylla reset");
        assert!(
            !out.status.success(),
            "{args:?}: a row nothing ships must refuse"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        let sentence = format!(
            "error: `{id}` has no shipped default to reset to; \
             `hylla settings review` lists settings you can reset\n"
        );
        assert!(stderr.ends_with(&sentence), "{args:?}: {stderr}");
        assert_eq!(
            stderr.matches("has no shipped default").count(),
            1,
            "{args:?}: {stderr}"
        );
    }
}

/// The attachment size limit is a whole row the CLI reads, sets and resets:
/// a fresh root reads the shipped limit and mints nothing, a zero or an
/// unknown field writes nothing, and reset returns to the shipped limit rather
/// than to no limit, which would refuse every attach.
#[tokio::test(flavor = "multi_thread")]
async fn the_attachment_limit_is_read_set_and_reset() {
    const KEY: &str = "board.attachment_limits";
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let shipped = hylla_settings::shipped_attachment_limits()
        .expect("shipped")
        .max_bytes
        .get();

    let got = json_out(data, &["get", KEY]);
    assert_eq!(
        field(&got, "board.attachment_limits.max_bytes")["value"],
        json!(shipped)
    );
    assert_eq!(
        field(&got, "board.attachment_limits.max_bytes")["source"],
        "shipped"
    );
    let listed = json_out(data, &["list"]);
    assert!(
        listed["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|r| r["key"] == json!(KEY)),
        "{listed}"
    );
    assert!(
        !settings_db(data).exists(),
        "a read verb created settings.db"
    );

    settings_set(data, KEY, r#"{"max_bytes": 5242880}"#);
    assert_eq!(
        stored(data, KEY).await,
        Some(json!({"max_bytes": 5_242_880}))
    );
    let got = json_out(data, &["get", KEY]);
    let max = field(&got, "board.attachment_limits.max_bytes");
    assert_eq!(max["value"], json!(5_242_880));
    assert_eq!(max["source"], format!("settings:{KEY}"));

    for bad in [
        r#"{"max_bytes": 0}"#,
        r#"{"max_bytes": 5, "maxbytes": 1}"#,
        r#"{}"#,
        "5MB",
    ] {
        let stderr = refused(data, KEY, bad);
        assert!(stderr.contains("nothing was written"), "{bad}: {stderr}");
        assert_eq!(
            stored(data, KEY).await,
            Some(json!({"max_bytes": 5_242_880})),
            "{bad}: a refusal wrote"
        );
    }

    json_out(data, &["reset", KEY]);
    assert_eq!(stored(data, KEY).await, Some(json!({"max_bytes": shipped})));
}

/// `hylla settings <verb> concepts.analogy_policy ... --expected <read>`.
fn thresholds_cli(data: &Path, args: &[&str], read: &str) -> std::process::Output {
    hylla(data)
        .arg("settings")
        .args(args)
        .args(["--expected", read])
        .output()
        .expect("run hylla settings")
}

/// The per-model concept-link thresholds are a whole row the CLI reads, sets
/// and resets. Hylla ships none, so a fresh root reads them unset and mints
/// nothing; a score outside 0 to 1, a zero budget, a blank model, a control
/// character in a model id, a missing or unknown field writes nothing and
/// says what the row takes; reset removes the row rather than inventing one.
/// Every write names the row it read, and one built on an older read writes
/// nothing and says to read again.
#[tokio::test(flavor = "multi_thread")]
async fn the_concept_link_thresholds_are_read_set_and_reset() {
    const KEY: &str = "concepts.analogy_policy";
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let ok = |out: std::process::Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let refusal = |out: std::process::Output| {
        assert!(!out.status.success(), "must refuse");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };

    // `get` prints the row exactly as --expected takes it: `null` while unset.
    let printed = |data: &Path| {
        let out = hylla(data)
            .args(["settings", "get", KEY])
            .output()
            .expect("run hylla settings get");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .expect("utf8")
            .trim_end()
            .to_owned()
    };
    let got = json_out(data, &["get", KEY]);
    assert_eq!(
        (&got["action"], &got["row"], &got["source"]),
        (&json!("get"), &Value::Null, &Value::Null),
        "{got}"
    );
    assert_eq!(printed(data), "null");
    let listed = json_out(data, &["list"]);
    assert!(
        listed["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|r| r["key"] == json!(KEY)),
        "{listed}"
    );
    assert!(
        !settings_db(data).exists(),
        "a read verb created settings.db"
    );

    let declared = json!({
        "thresholds": {"openai/text-embedding-3-small": {"embed": 0.4, "judge": 0.0},
                       "z-ai/glm-5.3-flash": {"embed": 0.0, "judge": 0.75}},
        "budget": 25,
    });
    // No --expected at all: a write that names no read is refused.
    let stderr = refused(data, KEY, &declared.to_string());
    assert!(stderr.contains("--expected"), "{stderr}");
    assert!(!settings_db(data).exists(), "a refusal created settings.db");
    // With no row stored, an --expected naming one was never a read of this
    // row: the refusal says it does not match, not that it changed.
    let named = json!({"thresholds": {"m": {"embed": 0.5, "judge": 0.5}}, "budget": 5}).to_string();
    for (args, done) in [
        (vec!["set", KEY, named.as_str()], "written"),
        (vec!["reset", KEY], "removed"),
    ] {
        let stderr = refusal(thresholds_cli(data, &args, &named));
        assert_eq!(
            stderr.trim_end(),
            format!(
                "error: Nothing was {done}: the --expected value does not match what is \
                 stored, and no `concepts.analogy_policy` row is stored; pass --expected null."
            ),
            "{args:?}"
        );
        assert_eq!(stored(data, KEY).await, None, "{args:?}");
    }
    ok(thresholds_cli(
        data,
        &["set", KEY, &declared.to_string()],
        "null",
    ));
    assert_eq!(stored(data, KEY).await, Some(declared.clone()));

    // Read before the write above: it names no row, so nothing is written.
    let older = json!({"thresholds": {"m": {"embed": 0.5, "judge": 0.5}}, "budget": 5});
    let older_text = older.to_string();
    for (args, read) in [
        (vec!["set", KEY, older_text.as_str()], "null"),
        (vec!["set", KEY, older_text.as_str()], older_text.as_str()),
        (vec!["reset", KEY], "null"),
    ] {
        let stderr = refusal(thresholds_cli(data, &args, read));
        assert!(
            stderr.contains("changed since you read it") && stderr.contains("--expected"),
            "{args:?}: {stderr}"
        );
        assert_eq!(stored(data, KEY).await, Some(declared.clone()), "{args:?}");
    }
    // An --expected that is not JSON, and a reset given a field: each one
    // plain sentence, nothing written.
    let not_json = serde_json::from_str::<Value>("{").expect_err("not JSON");
    for (args, done) in [
        (vec!["set", KEY, older_text.as_str()], "written"),
        (vec!["reset", KEY], "removed"),
    ] {
        let stderr = refusal(thresholds_cli(data, &args, "{"));
        assert_eq!(
            stderr.trim_end(),
            format!(
                "error: Nothing was {done}: --expected is not JSON ({not_json}); pass the \
                 row exactly as `hylla settings get concepts.analogy_policy` prints it."
            ),
            "{args:?}"
        );
    }
    let stderr = refusal(thresholds_cli(
        data,
        &["reset", KEY, "budget"],
        &declared.to_string(),
    ));
    assert_eq!(
        stderr.trim_end(),
        "error: Nothing was removed: `concepts.analogy_policy` is reset whole, so reset \
         takes no field, not `budget`."
    );
    assert_eq!(stored(data, KEY).await, Some(declared.clone()));
    let stderr = refusal(thresholds_cli(
        data,
        &["set", "board.sessions", "{}"],
        "null",
    ));
    assert!(stderr.contains("--expected is taken only by"), "{stderr}");
    let got = json_out(data, &["get", KEY]);
    assert_eq!(got["row"], declared, "{got}");
    assert_eq!(got["source"], format!("settings:{KEY}"));
    // One line, the whole row and nothing else, so it can be copied as is.
    let copied = printed(data);
    assert!(!copied.contains('\n'), "{copied}");
    assert_eq!(
        serde_json::from_str::<Value>(&copied).expect("get prints JSON"),
        declared
    );

    for bad in [
        r#"{"thresholds": {"m": {"embed": 1.5, "judge": 0.5}}, "budget": 5}"#,
        r#"{"thresholds": {"m": {"embed": -0.1, "judge": 0.5}}, "budget": 5}"#,
        r#"{"thresholds": {"m": {"embed": 0.5, "judge": 0.5}}, "budget": 0}"#,
        r#"{"thresholds": {"": {"embed": 0.5, "judge": 0.5}}, "budget": 5}"#,
        r#"{"thresholds": {"m": {"embed": 0.5}}, "budget": 5}"#,
        r#"{"thresholds": {}, "budget": 5, "judge_agent_type": "j"}"#,
        "{\"thresholds\": {\"m\\tx\": {\"embed\": 0.5, \"judge\": 0.5}}, \"budget\": 5}",
        "not json",
    ] {
        let stderr = refusal(thresholds_cli(
            data,
            &["set", KEY, bad],
            &declared.to_string(),
        ));
        assert!(stderr.contains("nothing was written"), "{bad}: {stderr}");
        assert_eq!(
            stored(data, KEY).await,
            Some(declared.clone()),
            "{bad}: a refusal wrote"
        );
    }
    let stderr = refusal(thresholds_cli(
        data,
        &[
            "set",
            KEY,
            r#"{"thresholds": {"m": {"embed": 2, "judge": 0}}, "budget": 1}"#,
        ],
        &declared.to_string(),
    ));
    assert!(
        stderr.contains("from 0 to 1") && stderr.contains("\"budget\""),
        "the refusal names the range and the row's shape: {stderr}"
    );
    let stderr = refusal(thresholds_cli(
        data,
        &[
            "set",
            KEY,
            "{\"thresholds\": {\"m\\u0000\": {\"embed\": 0.5, \"judge\": 0.5}}, \"budget\": 5}",
        ],
        &declared.to_string(),
    ));
    assert!(stderr.contains("control character"), "{stderr}");

    // What `get` printed is what --expected takes: a change written against
    // it lands, and the next `get` is what the reset names.
    let changed = json!({"thresholds": {"m": {"embed": 0.25, "judge": 0.5}}, "budget": 4});
    ok(thresholds_cli(
        data,
        &["set", KEY, &changed.to_string()],
        &copied,
    ));
    assert_eq!(stored(data, KEY).await, Some(changed.clone()));

    // A reset on a stale read, and one with no read: each one sentence that
    // says nothing was removed and what to run, Hylla's own wording not
    // trailing after it.
    let stale = refusal(thresholds_cli(data, &["reset", KEY], &copied));
    assert_eq!(
        stale.trim_end(),
        "error: Nothing was removed because `concepts.analogy_policy` changed since you \
         read it; run `hylla settings get concepts.analogy_policy` and pass what it \
         prints as --expected."
    );
    let out = hylla(data)
        .args(["settings", "reset", KEY])
        .output()
        .expect("run hylla settings reset");
    let bare = refusal(out);
    assert_eq!(
        bare.trim_end(),
        "error: Nothing was removed: `concepts.analogy_policy` needs --expected, the row \
         exactly as `hylla settings get concepts.analogy_policy` prints it (null when \
         none is set)."
    );
    assert_eq!(stored(data, KEY).await, Some(changed));

    ok(thresholds_cli(data, &["reset", KEY], &printed(data)));
    assert_eq!(stored(data, KEY).await, None);
    assert_eq!(printed(data), "null");
}

/// The default board recipients are a whole row the CLI reads, sets and
/// resets: a fresh root reads the shipped list and mints nothing, an empty
/// list or a blank, padded or repeated name writes nothing, and reset returns
/// to the shipped list.
#[tokio::test(flavor = "multi_thread")]
async fn the_default_board_recipients_are_read_set_and_reset() {
    const KEY: &str = "board.recipients";
    const FIELD: &str = "board.recipients.default";
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let shipped = hylla_settings::shipped_board_recipients()
        .expect("shipped")
        .default;

    let got = json_out(data, &["get", KEY]);
    assert_eq!(field(&got, FIELD)["value"], json!(shipped));
    assert_eq!(field(&got, FIELD)["source"], "shipped");
    let listed = json_out(data, &["list"]);
    assert!(
        listed["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|r| r["key"] == json!(KEY)),
        "{listed}"
    );
    assert!(
        !settings_db(data).exists(),
        "a read verb created settings.db"
    );

    settings_set(data, KEY, r#"{"default": ["planner", "builder"]}"#);
    let mine = json!({"default": ["planner", "builder"]});
    assert_eq!(stored(data, KEY).await, Some(mine.clone()));
    let got = json_out(data, &["get", KEY]);
    assert_eq!(field(&got, FIELD)["value"], json!(["planner", "builder"]));
    assert_eq!(field(&got, FIELD)["source"], format!("settings:{KEY}"));

    for bad in [
        r#"{"default": []}"#,
        r#"{"default": [""]}"#,
        r#"{"default": ["  "]}"#,
        r#"{"default": [" planner"]}"#,
        r#"{"default": ["a", "a"]}"#,
        r#"{"default": ["a"], "to": ["b"]}"#,
        r#"{}"#,
        "orchestrator",
    ] {
        let stderr = refused(data, KEY, bad);
        assert!(stderr.contains("nothing was written"), "{bad}: {stderr}");
        assert_eq!(
            stored(data, KEY).await,
            Some(mine.clone()),
            "{bad}: a refusal wrote"
        );
    }

    json_out(data, &["reset", KEY]);
    assert_eq!(stored(data, KEY).await, Some(json!({"default": shipped})));
}

/// The board's older names are a whole row the CLI reads, sets and resets: a
/// fresh root reads the shipped aliases and mints nothing, an alias of
/// itself, of an alias, or outside the name set writes nothing, and reset
/// returns to the shipped aliases.
#[tokio::test(flavor = "multi_thread")]
async fn the_board_aliases_are_read_set_and_reset() {
    const KEY: &str = "board.aliases";
    const FIELD: &str = "board.aliases.aliases";
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let shipped = hylla_settings::shipped_board_aliases()
        .expect("shipped")
        .aliases;

    let got = json_out(data, &["get", KEY]);
    assert_eq!(field(&got, FIELD)["value"], json!(shipped));
    assert_eq!(field(&got, FIELD)["source"], "shipped");
    assert!(
        !settings_db(data).exists(),
        "a read verb created settings.db"
    );

    settings_set(data, KEY, r#"{"aliases": {"old-planner": "planner"}}"#);
    let mine = json!({"aliases": {"old-planner": "planner"}});
    assert_eq!(stored(data, KEY).await, Some(mine.clone()));
    let got = json_out(data, &["get", KEY]);
    assert_eq!(field(&got, FIELD)["source"], format!("settings:{KEY}"));

    for bad in [
        r#"{"aliases": {"a": "a"}}"#,
        r#"{"aliases": {"a": "b", "b": "c"}}"#,
        r#"{"aliases": {"Old": "planner"}}"#,
        r#"{"aliases": {"a": ""}}"#,
        r#"{"to": {}}"#,
        "orch",
    ] {
        let stderr = refused(data, KEY, bad);
        assert!(stderr.contains("nothing was written"), "{bad}: {stderr}");
        assert_eq!(
            stored(data, KEY).await,
            Some(mine.clone()),
            "{bad}: a refusal wrote"
        );
    }

    json_out(data, &["reset", KEY]);
    assert_eq!(stored(data, KEY).await, Some(json!({"aliases": shipped})));
}

#[test]
fn an_unknown_key_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stderr = refused(dir.path(), "notfy", "{}");
    assert!(stderr.contains("`notfy` is not a settings row"), "{stderr}");
}

/// A key that names no row and holds key-like text is refused by `get` and by `set` without
/// the text being shown: the fixed label `<key>` stands for it.
///
/// Red: in `classify` in `crates/hylla-cli/src/cmd/settings.rs`, in the last `bail!`, change
/// `settings_key_shown(key),` to `key,`.
#[test]
fn an_unknown_key_that_holds_key_like_text_is_refused_and_never_shown() {
    let dir = tempfile::tempdir().expect("tempdir");
    let typed = format!("sk-ant-{}", "FAKEfake0".repeat(3));
    for args in [
        vec!["get", typed.as_str()],
        vec!["set", typed.as_str(), "{}"],
    ] {
        let said = failed_output(dir.path(), &args);
        assert!(!said.contains(&typed), "{said}");
        assert!(said.contains("`<key>` is not a settings row"), "{said}");
    }
}

/// The language-server session bounds are read, set field by field and reset
/// through the operator door every ingest refusal names: a fresh root reads
/// the shipped row and mints nothing; a set merges the named fields and is
/// read back by the ingest's own reader; an unknown field or a value of the
/// wrong kind writes nothing; reset returns one field, or the whole row, to
/// what Hylla ships, never to no row.
#[tokio::test(flavor = "multi_thread")]
async fn the_session_bounds_are_read_set_by_field_and_reset() {
    const KEY: &str = "lsp.session_bounds";
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let shipped = hylla_settings::shipped_lsp_session_bounds().expect("shipped");

    let got = json_out(data, &["get", KEY]);
    let ready = field(&got, "lsp.session_bounds.ready_deadline_ms");
    assert_eq!(ready["value"], json!(shipped.ready_deadline_ms));
    assert_eq!(ready["source"], "shipped");
    let listed = json_out(data, &["list"]);
    for key in [KEY, "lsp.session_pool"] {
        assert!(
            listed["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .any(|r| r["key"] == json!(key)),
            "{key} unlisted: {listed}"
        );
    }
    assert!(
        !settings_db(data).exists(),
        "a read verb created settings.db"
    );

    settings_set(data, KEY, r#"{"ready_deadline_ms": 300000}"#);
    let read = || async {
        SettingsDb::open(&settings_db(data))
            .await
            .expect("open settings.db")
            .lsp_session_bounds()
            .await
            .expect("the ingest's reader accepts the row")
            .expect("the row is declared")
    };
    let raised = hylla_settings::LspSessionBounds {
        ready_deadline_ms: 300_000,
        ..shipped
    };
    assert_eq!(read().await, raised);
    let got = json_out(data, &["get", KEY]);
    let ready = field(&got, "lsp.session_bounds.ready_deadline_ms");
    assert_eq!(ready["value"], json!(300_000));
    assert_eq!(ready["source"], format!("settings:{KEY}"));

    for bad in [
        r#"{"ready_deadline": 5}"#,
        r#"{"ready_deadline_ms": "5s"}"#,
        r#"{"ready_deadline_ms": -1}"#,
        r#"{"ready_deadline_ms": null}"#,
        "300000",
    ] {
        let stderr = refused(data, KEY, bad);
        assert!(stderr.contains("nothing was written"), "{bad}: {stderr}");
        assert_eq!(read().await, raised, "{bad}: a refusal wrote");
    }
    let stderr = refused(data, KEY, r#"{"ready_deadline": 5}"#);
    assert!(stderr.contains("ready_deadline_ms"), "{stderr}");

    json_out(data, &["reset", KEY, "ready_deadline_ms"]);
    assert_eq!(read().await, shipped);
    settings_set(data, KEY, r#"{"call_timeout_ms": 1, "exit_poll_ms": 2}"#);
    json_out(data, &["reset", KEY]);
    assert_eq!(read().await, shipped);
    let out = hylla(data)
        .args(["settings", "reset", KEY, "ready_deadline"])
        .output()
        .expect("run hylla settings reset");
    assert!(!out.status.success(), "an unknown field resets nothing");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is not a field of"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `--json` on a refused write or reset of a session row: the error object
/// for a caller to branch on, typed `invalid_setting` with the row and why.
fn refused_json(data_dir: &Path, args: &[&str]) -> Value {
    let out = hylla(data_dir)
        .arg("--json")
        .arg("settings")
        .args(args)
        .output()
        .expect("run hylla settings");
    assert!(!out.status.success(), "{args:?} must refuse");
    let json: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: no JSON error ({e}): {:?}", out.stdout));
    assert_eq!(json["kind"], "Error", "{args:?}: {json}");
    json
}

/// Every refusal `settings set` and `settings reset` give a session row is a
/// typed `--json` error naming the row, never `other`; a zero wait names its
/// field, and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn every_session_row_refusal_is_typed_and_a_zero_wait_names_its_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    const BOUNDS: &str = "lsp.session_bounds";
    const POOL: &str = "lsp.session_pool";
    settings_set(data, POOL, r#"{"query_in_flight": 3}"#);
    let before = (stored(data, BOUNDS).await, stored(data, POOL).await);
    let cases: &[(&[&str], Option<&str>)] = &[
        (&["set", BOUNDS, r#"{"ready_deadline": 5}"#], None),
        (&["set", BOUNDS, r#"{"ready_deadline_ms": "5s"}"#], None),
        (&["set", BOUNDS, r#"{"ready_deadline_ms": -1}"#], None),
        (&["set", BOUNDS, r#"{"ready_deadline_ms": null}"#], None),
        (&["set", BOUNDS, "300000"], None),
        (&["set", BOUNDS, "not json"], None),
        (
            &["set", BOUNDS, r#"{"call_timeout_ms": 0}"#],
            Some("call_timeout_ms"),
        ),
        (
            &["set", BOUNDS, r#"{"ready_deadline_ms": 0}"#],
            Some("ready_deadline_ms"),
        ),
        (&["set", POOL, r#"{"query_in_flight": 0}"#], None),
        (&["set", POOL, r#"{"query_parallelism": 0}"#], None),
        (&["reset", BOUNDS, "ready_deadline"], None),
        (&["reset", POOL, "query_window"], None),
    ];
    for (args, names) in cases {
        let json = refused_json(data, args);
        let key = args[1];
        assert_eq!(json["error"]["type"], "invalid_setting", "{args:?}: {json}");
        assert_eq!(json["error"]["key"], key, "{args:?}: {json}");
        let detail = json["error"]["detail"].as_str().expect("detail");
        if let Some(field) = names {
            assert!(detail.contains(field), "{args:?}: {detail}");
        }
        assert!(
            json["message"]
                .as_str()
                .is_some_and(|m| m.contains("nothing was written")),
            "{args:?}: {json}"
        );
    }
    assert_eq!(
        (stored(data, BOUNDS).await, stored(data, POOL).await),
        before,
        "a refusal wrote"
    );
}

/// The pool row: a zero window writes nothing, and a row saved without a
/// field the reader now requires — which refuses every ingest by name — is
/// repaired by setting that one field.
#[tokio::test(flavor = "multi_thread")]
async fn the_session_pool_is_set_by_field_and_a_row_missing_one_is_repaired() {
    const KEY: &str = "lsp.session_pool";
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let shipped = hylla_settings::shipped_lsp_session_pool().expect("shipped");
    settings_set(data, KEY, r#"{"query_in_flight": 3}"#);
    let read = || async {
        SettingsDb::open(&settings_db(data))
            .await
            .expect("open settings.db")
            .lsp_session_pool()
            .await
    };
    let three = hylla_settings::LspSessionPoolPolicy {
        query_in_flight: std::num::NonZeroUsize::new(3).expect("nonzero"),
        ..shipped
    };
    assert_eq!(read().await.expect("readable"), Some(three));
    for bad in [r#"{"query_in_flight": 0}"#, r#"{"query_parallelism": 0}"#] {
        refused(data, KEY, bad);
        assert_eq!(
            read().await.expect("readable"),
            Some(three),
            "{bad}: a refusal wrote"
        );
    }

    let db = SettingsDb::open(&settings_db(data)).await.expect("open");
    db.setting_set(
        KEY,
        &json!({"idle_timeout_ms": 5, "max_idle_sessions": 1, "query_parallelism": 2}),
    )
    .await
    .expect("write the older row");
    drop(db);
    let err = read().await.expect_err("the older row is refused");
    assert!(
        err.to_string()
            .contains("hylla settings set lsp.session_pool"),
        "the refusal names no command: {err}"
    );
    settings_set(data, KEY, r#"{"query_in_flight": 4}"#);
    assert_eq!(
        read().await.expect("repaired"),
        Some(hylla_settings::LspSessionPoolPolicy {
            idle_timeout_ms: 5,
            max_idle_sessions: 1,
            query_parallelism: std::num::NonZeroUsize::new(2).expect("nonzero"),
            query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
        })
    );
}

/// What `hylla settings` with `args` wrote to both streams, after it failed.
fn failed_output(data_dir: &Path, args: &[&str]) -> String {
    let out = hylla(data_dir)
        .arg("settings")
        .args(args)
        .output()
        .expect("run hylla settings");
    assert!(!out.status.success(), "{args:?} must fail");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// What a `set` that succeeds says to a person.
fn said_by_set(data_dir: &Path, key: &str, value: &str) -> String {
    let out = try_settings_set(data_dir, key, value);
    assert!(
        out.status.success(),
        "{key}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A start component's key whose name part holds key-like text, made up for this test.
fn key_like_component_key() -> (String, String) {
    let typed = format!("sk-ant-{}", "FAKEfake0".repeat(3));
    (format!("start_components/{typed}"), typed)
}

/// A refused `set` of a start component never shows key-like text typed in the key's name
/// part: a fixed label stands for the key. A refused set of a real component names its key.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Set` arm's start
/// component branch, change `let shown = settings_key_shown(&key);` to `let shown = &key;`.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_set_of_a_start_component_never_shows_key_like_text_in_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let (key, typed) = key_like_component_key();
    let value = json!({ "words": [[{ "text": "claude" }]] }).to_string();
    let said = failed_output(data, &["set", key.as_str(), value.as_str()]);
    assert!(!said.contains(&typed), "{said}");
    assert!(said.contains("refused `start_components/<name>`"), "{said}");

    let real = "start_components/claude-program";
    let breaks = json!({ "words": [[{ "text": "-oops" }]] }).to_string();
    let said = failed_output(data, &["set", real, breaks.as_str()]);
    assert!(
        said.contains("refused `start_components/claude-program`"),
        "{said}"
    );
}

/// A failed `get` of a start component never shows key-like text typed in the key's name
/// part. A failed get of a well-named component that does not exist names its key.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Get` arm, change
/// `format!("read \`{}\`", settings_key_shown(&key))` to `format!("read \`{key}\`")`.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_get_of_a_start_component_never_shows_key_like_text_in_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let (key, typed) = key_like_component_key();
    let said = failed_output(data, &["get", key.as_str()]);
    assert!(!said.contains(&typed), "{said}");
    assert!(said.contains("read `start_components/<name>`"), "{said}");

    let said = failed_output(data, &["get", "start_components/no-such-component"]);
    assert!(
        said.contains("read `start_components/no-such-component`"),
        "{said}"
    );
}

/// A `set` of a start component from a file that cannot be read never shows key-like text
/// typed in the key's name part.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Set` arm, where the
/// file is read, change `let shown = settings_key_shown(&key);` to `let shown = &key;`.
#[test]
fn a_set_from_an_unreadable_file_never_shows_key_like_text_in_a_start_component_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key, typed) = key_like_component_key();
    let missing = dir.path().join("no-such-file.json");
    let missing = missing.to_str().expect("utf8");
    let said = failed_output(dir.path(), &["set", key.as_str(), "--file", missing]);
    assert!(!said.contains(&typed), "{said}");
    assert!(said.contains("for `start_components/<name>`"), "{said}");
}

/// A start component is read and set by its key: `set` stores the words through the store's
/// own checks and `get` prints them back whole, in the shape `set` takes. A set says whether
/// it made the component, replaced it, or changed nothing. A set that would
/// break a start profile that names the component is refused, names that profile, and writes
/// nothing.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Set` arm, change
/// `if let Some(name) = key.strip_prefix(START_COMPONENT_KEY_PREFIX) {` to
/// `if let Some(name) = key.strip_prefix("no such prefix/") {`.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_component_is_set_and_read_back_by_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let key = "start_components/claude-program";
    let wrapped = json!({ "words": [[{ "text": "ful" }], [{ "text": "claude" }]] });
    let value = wrapped.to_string();
    let set = json_out(data, &["set", key, value.as_str()]);
    assert_eq!(set["stored"], wrapped, "{set}");
    assert_eq!(set["made"], json!(false), "{set}");
    let got = json_out(data, &["get", key]);
    assert_eq!(got["row"], wrapped, "{got}");

    let own = "start_components/my-program";
    let set = json_out(data, &["set", own, value.as_str()]);
    assert_eq!(set["made"], json!(true), "{set}");
    let got = json_out(data, &["get", own]);
    assert_eq!(got["row"], wrapped, "{got}");
    let said = said_by_set(data, own, value.as_str());
    assert!(
        said.starts_with("no change to start_components/my-program: "),
        "{said}"
    );
    let other = json!({ "words": [[{ "text": "claude" }]] });
    let said = said_by_set(data, own, &other.to_string());
    assert!(
        said.starts_with("replaced start_components/my-program: "),
        "{said}"
    );
    let line = format!("  words: {} -> {}", wrapped["words"], other["words"]);
    assert!(said.lines().any(|l| l == line), "{said}");
    let set = json_out(data, &["set", own, value.as_str()]);
    assert_eq!(set["previous"], other, "{set}");
    assert_eq!(
        set["changes"],
        json!([{ "field": "words", "old": other["words"], "new": wrapped["words"] }]),
        "{set}"
    );

    let breaks = json!({ "words": [[{ "text": "-oops" }]] }).to_string();
    let stderr = refused(data, key, &breaks);
    assert!(stderr.contains("\"claude-code\""), "{stderr}");
    let got = json_out(data, &["get", key]);
    assert_eq!(got["row"], wrapped, "a refusal wrote nothing: {got}");
}

/// A start profile's key whose name part holds key-like text, made up for this test.
fn key_like_profile_key() -> (String, String) {
    let typed = format!("sk-ant-{}", "FAKEfake0".repeat(3));
    (format!("start_profiles/{typed}"), typed)
}

/// A refused `set` of a start profile never shows key-like text typed in the key's name part:
/// a fixed label stands for the key. A refused set of a real profile names its key.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Set` arm's start
/// profile branch, change `let shown = settings_key_shown(&key);` to `let shown = &key;`.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_set_of_a_start_profile_never_shows_key_like_text_in_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let (key, typed) = key_like_profile_key();
    let place = json!({ "component": "claude-program", "optional": false });
    let declared = json!({ "before_text": "", "components": [&place] });
    let value = declared.to_string();
    let said = failed_output(data, &["set", key.as_str(), value.as_str()]);
    assert!(!said.contains(&typed), "{said}");
    assert!(said.contains("refused `start_profiles/<name>`"), "{said}");

    let real = "start_profiles/claude-code";
    let declared = json!({ "before_text": "export A=1", "components": [&place] });
    let shell = declared.to_string();
    let said = failed_output(data, &["set", real, shell.as_str()]);
    assert!(
        said.contains("refused `start_profiles/claude-code`"),
        "{said}"
    );
}

/// A failed `get` of a start profile never shows key-like text typed in the key's name part.
/// A failed get of a well-named profile that does not exist names its key.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Get` arm's start
/// profile branch, change `format!("read \`{}\`", settings_key_shown(&key))` to
/// `format!("read \`{key}\`")`.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_get_of_a_start_profile_never_shows_key_like_text_in_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let (key, typed) = key_like_profile_key();
    let said = failed_output(data, &["get", key.as_str()]);
    assert!(!said.contains(&typed), "{said}");
    assert!(said.contains("read `start_profiles/<name>`"), "{said}");

    let said = failed_output(data, &["get", "start_profiles/no-such-profile"]);
    assert!(
        said.contains("read `start_profiles/no-such-profile`"),
        "{said}"
    );
}

/// A start profile is set and read by its key: `set` makes it through the store's own
/// checks and says so, `get` prints it back whole, in the shape `set` takes. A set the store refuses
/// exits non-zero and writes nothing.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Set` arm, change
/// `if let Some(name) = key.strip_prefix(START_PROFILE_KEY_PREFIX) {` to
/// `if let Some(name) = key.strip_prefix("no such prefix/") {`.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_profile_is_set_and_read_back_by_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let shipped = json_out(data, &["get", "start_profiles/claude-code"]);
    let mut declaration = shipped["row"].clone();
    declaration["before_text"] = json!("CLAUDE_CONFIG_DIR=$HOME/.claude-other");
    let key = "start_profiles/claude-other";
    let value = declaration.to_string();
    let said = said_by_set(data, key, value.as_str());
    assert!(
        said.starts_with("made start_profiles/claude-other: "),
        "{said}"
    );
    let set = json_out(data, &["set", key, value.as_str()]);
    assert_eq!(set["stored"], declaration, "{set}");
    assert_eq!(set["made"], json!(false), "{set}");
    let got = json_out(data, &["get", key]);
    assert_eq!(got["row"], declaration, "{got}");

    let mut missing = declaration.clone();
    missing["components"][0]["component"] = json!("no-such-component");
    let stderr = refused(data, key, &missing.to_string());
    assert!(stderr.contains("\"no-such-component\""), "{stderr}");
    let got = json_out(data, &["get", key]);
    assert_eq!(got["row"], declaration, "a refusal wrote nothing: {got}");
}

/// A set that replaces a stored start profile names each field it changes, with the stored
/// value and then the new one, read before the write; a field one side lacks shows as unset.
/// The JSON form carries the replaced row and the same changes.
///
/// Red: in `start_row_report` in `crates/hylla-cli/src/cmd/settings.rs`, change
/// `|previous| field_changes(previous, &set.stored)` to `|_| Vec::new()`.
#[tokio::test(flavor = "multi_thread")]
async fn a_set_that_replaces_a_start_profile_shows_each_changed_field_old_then_new() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let shipped = json_out(data, &["get", "start_profiles/claude-code"]);
    let mut first = shipped["row"].clone();
    first["before_text"] = json!("CLAUDE_CONFIG_DIR=$HOME/.claude-500000");
    let key = "start_profiles/claude-other";
    let said = said_by_set(data, key, &first.to_string());
    assert!(
        said.starts_with("made start_profiles/claude-other: "),
        "{said}"
    );

    let mut second = first.clone();
    second["before_text"] = json!("CLAUDE_CONFIG_DIR=$HOME/.claude-733000");
    let said = said_by_set(data, key, &second.to_string());
    assert!(
        said.starts_with("replaced start_profiles/claude-other: "),
        "{said}"
    );
    let line = "  before_text: \"CLAUDE_CONFIG_DIR=$HOME/.claude-500000\" -> \
                \"CLAUDE_CONFIG_DIR=$HOME/.claude-733000\"";
    assert!(said.lines().any(|l| l == line), "{said}");
    assert!(
        !said.contains("components:"),
        "an unchanged field is not shown: {said}"
    );

    let mut third = second.clone();
    third["before_text"] = json!("CLAUDE_CONFIG_DIR=$HOME/.claude-300000");
    let set = json_out(data, &["set", key, &third.to_string()]);
    assert_eq!(set["made"], json!(false), "{set}");
    assert_eq!(set["stored"], third, "{set}");
    assert_eq!(set["previous"], second, "{set}");
    assert_eq!(
        set["changes"],
        json!([{
            "field": "before_text",
            "old": "CLAUDE_CONFIG_DIR=$HOME/.claude-733000",
            "new": "CLAUDE_CONFIG_DIR=$HOME/.claude-300000",
        }]),
        "{set}"
    );
    let got = json_out(data, &["get", key]);
    assert_eq!(got["row"], third, "{got}");

    let mut fourth = third.clone();
    fourth["model"] = json!("claude-opus-5-5");
    let said = said_by_set(data, key, &fourth.to_string());
    assert!(
        said.lines()
            .any(|l| l == "  model: unset -> \"claude-opus-5-5\""),
        "a field the stored row lacks shows as unset: {said}"
    );
}

/// A set whose row equals the stored start profile says "no change" and names the key; its
/// JSON form has no changes and the replaced row equal to the stored one.
///
/// Red: in `SettingsReport::human` in `crates/hylla-cli/src/cmd/settings.rs`, change
/// `} if changes.is_empty() => format!("no change to {key}: {stored}"),` to
/// `} if false => format!("no change to {key}: {stored}"),`.
#[tokio::test(flavor = "multi_thread")]
async fn a_set_of_an_equal_start_profile_says_no_change_and_names_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db")
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    let key = "start_profiles/claude-code";
    let shipped = json_out(data, &["get", key])["row"].clone();
    let said = said_by_set(data, key, &shipped.to_string());
    assert!(
        said.starts_with("no change to start_profiles/claude-code: "),
        "{said}"
    );
    assert!(!said.contains(" -> "), "{said}");
    let set = json_out(data, &["set", key, &shipped.to_string()]);
    assert_eq!(set["made"], json!(false), "{set}");
    assert_eq!(set["changes"], json!([]), "{set}");
    assert_eq!(set["previous"], set["stored"], "{set}");
}

/// A settings.db under `data` with the shipped start rows, and with `types` the shipped agent
/// types, whose start profile is `claude-code`. Returns the id of the type `researcher` then.
async fn seeded(data: &Path, types: bool) -> Option<String> {
    let db = SettingsDb::open(&settings_db(data))
        .await
        .expect("open settings.db");
    db.seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    if !types {
        return None;
    }
    db.seed_default_agent_types()
        .await
        .expect("the shipped agent types");
    let researcher = db
        .agent_type_get_by_name("researcher")
        .await
        .expect("read the type")
        .expect("the shipped type");
    Some(researcher.id)
}

/// Writes `sql` straight into settings.db, for the rows of a project no command here makes.
fn raw(data: &Path, sql: &str) {
    let conn = rusqlite::Connection::open(settings_db(data)).expect("open settings.db");
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .expect("a busy timeout");
    conn.execute_batch(sql).expect("a raw write");
}

/// A project component `name` of `project`, as a launch's save writes one.
fn project_component(data: &Path, project: &str, name: &str) {
    raw(
        data,
        &format!(
            r#"INSERT INTO project_start_components (project, name, words, created_at, updated_at)
               VALUES ('{project}', '{name}', '[[{{"text":"--verbose"}}]]',
                   '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')"#
        ),
    );
}

/// A project profile `name` of `project` that names the shipped program component.
fn project_profile(data: &Path, project: &str, name: &str) {
    raw(
        data,
        &format!(
            r#"INSERT INTO project_start_profiles (project, name, before_text, components,
                   created_at, updated_at)
               VALUES ('{project}', '{name}', '',
                   '[{{"component":"claude-program","optional":false}}]',
                   '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')"#
        ),
    );
}

/// The agent type `type_id` starts with `profile` in `project`.
fn project_type_profile(data: &Path, project: &str, type_id: &str, profile: &str) {
    raw(
        data,
        &format!(
            "INSERT INTO project_type_profiles (project, agent_type, profile, updated_at)
             VALUES ('{project}', '{type_id}', '{profile}', '2026-01-01T00:00:00Z')"
        ),
    );
}

/// A folder that is the root of a git repository, and the key its project's start rows are
/// held by, as a launch started there finds it.
fn repository(dir: &Path) -> (std::path::PathBuf, String) {
    let root = dir.join("repo");
    std::fs::create_dir_all(root.join(".git")).expect("a .git folder");
    let key = hylla_runtime::start_scope(root.to_str().expect("utf8"))
        .project_key()
        .expect("the folder is in a project")
        .to_owned();
    (root, key)
}

/// `hylla --json settings <args>` run in the folder `here`, which must succeed.
fn json_in(data_dir: &Path, here: &Path, args: &[&str]) -> Value {
    let out = hylla(data_dir)
        .current_dir(here)
        .arg("--json")
        .arg("settings")
        .args(args)
        .output()
        .expect("run hylla settings");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json report")
}

/// What `hylla settings <args>` run in the folder `here` wrote to both streams, after it
/// failed.
fn failed_in(data_dir: &Path, here: &Path, args: &[&str]) -> String {
    let out = hylla(data_dir)
        .current_dir(here)
        .arg("settings")
        .args(args)
        .output()
        .expect("run hylla settings");
    assert!(!out.status.success(), "{args:?} must fail");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The keys of the rows a `list` report holds.
fn listed_keys(report: &Value) -> Vec<String> {
    report["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| r["key"].as_str().expect("a key").to_owned())
        .collect()
}

/// A start component and a start profile the user made are deleted by their keys, and a get
/// then says each is not there. A second delete finds nothing and says so. `list` shows the
/// user's start rows, the shipped ones among them.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Delete` arm, change
/// `db.start_profile_remove(project.as_deref(), name).await` to
/// `Ok::<_, hylla_settings::StartRowDeleteError>(true)`.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_row_you_made_is_deleted_and_a_get_then_says_it_is_not_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    seeded(data, false).await;
    let shipped = json_out(data, &["get", "start_profiles/claude-code"]);
    let profile = shipped["row"].to_string();
    settings_set(data, "start_profiles/mine", &profile);
    let words = json!({ "words": [[{ "text": "--verbose" }]] }).to_string();
    settings_set(data, "start_components/my-words", &words);
    let listed = listed_keys(&json_out(data, &["list"]));
    for key in [
        "start_components/my-words",
        "start_components/claude-program",
        "start_profiles/mine",
        "start_profiles/claude-code",
    ] {
        assert!(listed.iter().any(|k| k == key), "{key}: {listed:?}");
    }

    let deleted = json_out(data, &["delete", "start_profiles/mine"]);
    assert_eq!(deleted["removed"], json!(true), "{deleted}");
    assert_eq!(deleted["project"], Value::Null, "{deleted}");
    let said = failed_output(data, &["get", "start_profiles/mine"]);
    assert!(said.contains("no start profile named \"mine\""), "{said}");

    let deleted = json_out(data, &["delete", "start_components/my-words"]);
    assert_eq!(deleted["removed"], json!(true), "{deleted}");
    let said = failed_output(data, &["get", "start_components/my-words"]);
    assert!(
        said.contains("no start component named \"my-words\""),
        "{said}"
    );

    let again = json_out(data, &["delete", "start_profiles/mine"]);
    assert_eq!(again["removed"], json!(false), "{again}");
    let said = failed_output(data, &["delete", "notify"]);
    assert!(said.contains("is no start row"), "{said}");
}

/// Each refused delete names who holds the row and writes nothing: a profile an agent type
/// starts with, a profile a project's choice of a type's profile names, a component a profile
/// names, a row Hylla ships, and a project's profile a type starts with in that project when the
/// user's rows hold none of that name.
///
/// Red: in `start_profile_remove` in `crates/hylla-settings/src/start_rows/by_key.rs`, in the
/// `None` arm, delete the line `refuse_named(name.clone(), types, project_types)?;`.
#[tokio::test(flavor = "multi_thread")]
async fn each_refused_delete_names_who_holds_the_row_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let researcher = seeded(data, true).await.expect("the researcher's id");
    let folder = tempfile::tempdir().expect("tempdir");
    let (repo, project) = repository(folder.path());

    let shipped = json_out(data, &["get", "start_profiles/claude-code"]);
    let said = failed_output(data, &["delete", "start_profiles/claude-code"]);
    assert!(
        said.contains("refused to delete `start_profiles/claude-code`"),
        "{said}"
    );
    assert!(said.contains("\"builder\""), "{said}");
    assert!(said.contains("\"researcher\""), "{said}");
    let got = json_out(data, &["get", "start_profiles/claude-code"]);
    assert_eq!(got["row"], shipped["row"], "a refusal wrote: {got}");

    let program = json!({ "words": [[{ "text": "claude" }]] });
    settings_set(data, "start_components/my-program", &program.to_string());
    let mut mine = shipped["row"].clone();
    mine["components"][0]["component"] = json!("my-program");
    settings_set(data, "start_profiles/mine", &mine.to_string());
    let said = failed_output(data, &["delete", "start_components/my-program"]);
    assert!(said.contains("\"mine\""), "{said}");
    let got = json_out(data, &["get", "start_components/my-program"]);
    assert_eq!(got["row"], program, "a refusal wrote: {got}");

    project_type_profile(data, "/gone/project", &researcher, "mine");
    let said = failed_output(data, &["delete", "start_profiles/mine"]);
    assert!(said.contains("\"researcher\""), "{said}");
    assert!(said.contains("/gone/project"), "{said}");
    let got = json_out(data, &["get", "start_profiles/mine"]);
    assert_eq!(got["row"], mine, "a refusal wrote: {got}");

    let codex = json_out(data, &["get", "start_profiles/codex"]);
    let said = failed_output(data, &["delete", "start_profiles/codex"]);
    assert!(said.contains("Hylla ships"), "{said}");
    assert!(
        said.contains("hylla settings reset start_profiles/codex"),
        "{said}"
    );
    let got = json_out(data, &["get", "start_profiles/codex"]);
    assert_eq!(got["row"], codex["row"], "a refusal wrote: {got}");

    project_profile(data, &project, "project-only");
    project_type_profile(data, &project, &researcher, "project-only");
    let said = failed_in(
        data,
        &repo,
        &["delete", "start_profiles/project-only", "--project"],
    );
    assert!(said.contains("\"researcher\""), "{said}");
    let kept = json_in(data, &repo, &["list", "--project"]);
    assert!(
        listed_keys(&kept).contains(&"start_profiles/project-only".to_owned()),
        "a refusal wrote: {kept}"
    );
}

/// A project's row is deleted with --project, in a folder of that project, and the user's row
/// of the same name stays. `list --project` names the project and shows its rows.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/settings.rs`, in the `Delete` arm, change
/// `Some(folder_project()?)` to `None`.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_row_is_deleted_with_project_and_the_users_row_of_that_name_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    seeded(data, false).await;
    let folder = tempfile::tempdir().expect("tempdir");
    let (repo, project) = repository(folder.path());
    let shipped = json_out(data, &["get", "start_profiles/claude-code"]);
    settings_set(data, "start_profiles/mine", &shipped["row"].to_string());
    project_profile(data, &project, "mine");

    let listed = json_in(data, &repo, &["list", "--project"]);
    assert_eq!(listed["project"], json!(project), "{listed}");
    assert_eq!(listed_keys(&listed), ["start_profiles/mine"], "{listed}");

    let deleted = json_in(data, &repo, &["delete", "start_profiles/mine", "--project"]);
    assert_eq!(deleted["removed"], json!(true), "{deleted}");
    assert_eq!(deleted["project"], json!(project), "{deleted}");
    let listed = json_in(data, &repo, &["list", "--project"]);
    assert!(listed_keys(&listed).is_empty(), "{listed}");
    let got = json_out(data, &["get", "start_profiles/mine"]);
    assert_eq!(got["row"], shipped["row"], "the user's row stays: {got}");
}

/// `forget` removes every start row of one project and says how many, leaves another
/// project's rows alone, and refuses a key that holds none. `list` names each project that
/// keeps start rows, so a gone project's key can be found.
///
/// Red: in `project_start_rows_forget_kept` in
/// `crates/hylla-settings/src/start_rows/by_key.rs`, change `forgotten.rows() == 0` to
/// `false`.
#[tokio::test(flavor = "multi_thread")]
async fn forget_removes_only_that_projects_rows_and_refuses_a_key_that_holds_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    seeded(data, false).await;
    let folder = tempfile::tempdir().expect("tempdir");
    let (repo, project) = repository(folder.path());
    for key in [project.as_str(), "/gone/project"] {
        project_component(data, key, "words");
        project_profile(data, key, "mine");
    }
    let listed = json_out(data, &["list"]);
    let projects = listed["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["key"] == json!("start_row_projects"))
        .expect("the projects listed");
    let keys = &field(projects, "start_row_projects")["value"];
    assert!(
        keys.as_array()
            .expect("keys")
            .contains(&json!("/gone/project")),
        "{keys}"
    );

    let forgot = json_out(data, &["forget", "--project-key", "/gone/project"]);
    assert_eq!(forgot["removed"], json!(2), "{forgot}");
    assert_eq!(forgot["components"], json!(1), "{forgot}");
    assert_eq!(forgot["profiles"], json!(1), "{forgot}");
    let kept = json_in(data, &repo, &["list", "--project"]);
    assert_eq!(
        listed_keys(&kept),
        ["start_components/words", "start_profiles/mine"],
        "{kept}"
    );

    let said = failed_output(data, &["forget", "--project-key", "/gone/project"]);
    assert!(said.contains("keeps no start rows"), "{said}");
    let said = failed_output(data, &["forget"]);
    assert!(said.contains("--project"), "{said}");

    let forgot = json_in(data, &repo, &["forget", "--project"]);
    assert_eq!(forgot["removed"], json!(2), "{forgot}");
    assert_eq!(forgot["project"], json!(project), "{forgot}");
    let kept = json_in(data, &repo, &["list", "--project"]);
    assert!(listed_keys(&kept).is_empty(), "{kept}");
}
