//! `hylla settings` through the real binary, with no config file: reads mint
//! nothing, writes validate before they land, and what is stored is exactly
//! what the operator set.

use std::path::Path;

use camino::Utf8PathBuf;
use hylla_settings::SettingsDb;
use serde_json::{Value, json};

mod settings_rows;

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

/// DL-390: the lagom policy root is a row `hylla settings set` writes, read
/// back naming the row; a relative root is refused before anything lands.
#[tokio::test(flavor = "multi_thread")]
async fn the_lagom_policy_root_is_a_settings_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let root = data.join("policies");
    let declared = json!({"policy_root": root.to_str().expect("utf8")});

    let got = json_out(data, &["get", "lagom"]);
    assert_eq!(
        field(&got, "lagom.policy_root")["value"],
        Value::Null,
        "{got}"
    );

    let stderr = refused(data, "lagom", r#"{"policy_root":"packaging/lagom"}"#);
    assert!(stderr.contains("relative"), "{stderr}");
    assert_eq!(stored(data, "lagom").await, None, "a refusal wrote");

    settings_set(data, "lagom", &declared.to_string());
    assert_eq!(stored(data, "lagom").await, Some(declared));
    let got = json_out(data, &["get", "lagom"]);
    let f = field(&got, "lagom.policy_root");
    assert_eq!(f["value"], json!(root.to_str().expect("utf8")), "{got}");
    assert_eq!(f["source"], json!("settings:lagom"), "{got}");
}

#[test]
fn an_unknown_key_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stderr = refused(dir.path(), "notfy", "{}");
    assert!(stderr.contains("not a settings row"), "{stderr}");
}
