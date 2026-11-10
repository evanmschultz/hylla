//! Admission declarations must be readable without opening any Hylla database.

use hylla_config::{Cascade, ConfigError, Layer, Provenance, resolve_root_admission};

const WAIT_KEY: &str = "storage.admission.wait_ms";
const RETRY_KEY: &str = "storage.admission.retry_ms";

fn declared(body: &str) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(body).unwrap());
    cascade
}

#[test]
fn absent_admission_policy_is_not_a_compiled_fallback_or_the_sql_lock_budget() {
    let empty = Cascade::new();
    assert!(
        matches!(resolve_root_admission(&empty), Err(ConfigError::MissingKey(key)) if key == WAIT_KEY)
    );
    let sql_only = declared(
        "[storage.write]\nbusy_timeout_ms = 5000\nmax_attempts = 8\nbase_backoff_ms = 10\nmax_backoff_ms = 500\n",
    );
    assert!(
        matches!(resolve_root_admission(&sql_only), Err(ConfigError::MissingKey(key)) if key == WAIT_KEY)
    );
    let wait_only = declared("[storage.admission]\nwait_ms = 19\n");
    assert!(
        matches!(resolve_root_admission(&wait_only), Err(ConfigError::MissingKey(key)) if key == RETRY_KEY)
    );
    let retry_only = declared("[storage.admission]\nretry_ms = 7\n");
    assert!(
        matches!(resolve_root_admission(&retry_only), Err(ConfigError::MissingKey(key)) if key == WAIT_KEY)
    );
}

#[test]
fn malformed_and_negative_values_fail_on_the_exact_admission_key() {
    for (body, key) in [
        ("wait_ms = 'later'\nretry_ms = 7", WAIT_KEY),
        ("wait_ms = 19\nretry_ms = 1.5", RETRY_KEY),
        ("wait_ms = true\nretry_ms = 7", WAIT_KEY),
    ] {
        let cascade = declared(&format!("[storage.admission]\n{body}\n"));
        assert!(
            matches!(resolve_root_admission(&cascade), Err(ConfigError::Deserialize { key: actual, .. }) if actual == key)
        );
    }
    for (body, key) in [
        ("wait_ms = -1\nretry_ms = 7", WAIT_KEY),
        ("wait_ms = 19\nretry_ms = -1", RETRY_KEY),
    ] {
        let cascade = declared(&format!("[storage.admission]\n{body}\n"));
        assert!(
            matches!(resolve_root_admission(&cascade), Err(ConfigError::InvalidCap { key: actual, value: -1 }) if actual == key)
        );
    }
}

#[test]
fn explicit_values_and_bootstrap_environment_override_are_consumed_with_provenance() {
    let mut cascade = declared("[storage.admission]\nwait_ms = 19\nretry_ms = 7\n");
    let policy = resolve_root_admission(&cascade).unwrap();
    assert_eq!(policy.wait_ms.value, 19);
    assert_eq!(policy.retry_ms.value, 7);
    assert_eq!(policy.wait_ms.provenance, Provenance::Default);
    cascade.push(Layer::from_pairs(
        [
            (
                "HYLLA_STORAGE__ADMISSION__WAIT_MS".to_owned(),
                "31".to_owned(),
            ),
            (
                "HYLLA_STORAGE__ADMISSION__RETRY_MS".to_owned(),
                "2".to_owned(),
            ),
        ]
        .into_iter(),
    ));
    let policy = resolve_root_admission(&cascade).unwrap();
    assert_eq!(policy.wait_ms.value, 31);
    assert_eq!(policy.retry_ms.value, 2);
    assert_eq!(
        policy.wait_ms.provenance,
        Provenance::Env("HYLLA_STORAGE__ADMISSION__WAIT_MS".to_owned())
    );
    assert_eq!(
        policy.retry_ms.provenance,
        Provenance::Env("HYLLA_STORAGE__ADMISSION__RETRY_MS".to_owned())
    );
}

#[test]
fn shipped_loader_declares_admission_and_keeps_operator_overrides() {
    let mut layers = Cascade::new();
    hylla_config::push_shipped_defaults(&mut layers).unwrap();
    let document = declared(&hylla_config::shipped_defaults_document());
    for cascade in [&layers, &document] {
        let policy = resolve_root_admission(cascade).expect("shipped admission declaration");
        assert_eq!(policy.wait_ms.value, 5000);
        assert_eq!(policy.retry_ms.value, 50);
        assert_eq!(policy.wait_ms.provenance, Provenance::Default);
        assert_eq!(policy.retry_ms.provenance, Provenance::Default);
    }
    layers.push(Layer::defaults("[storage.admission]\nwait_ms = 29\nretry_ms = 3\n").unwrap());
    let operator = resolve_root_admission(&layers).unwrap();
    assert_eq!(operator.wait_ms.value, 29);
    assert_eq!(operator.retry_ms.value, 3);
}

#[test]
fn declared_zero_wait_and_retry_remain_zero() {
    let cascade = declared("[storage.admission]\nwait_ms = 0\nretry_ms = 0\n");
    let policy = resolve_root_admission(&cascade).unwrap();
    assert_eq!(policy.wait_ms.value, 0);
    assert_eq!(policy.retry_ms.value, 0);
}
