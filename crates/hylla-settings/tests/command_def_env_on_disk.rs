//! A saved workflow command holds env variable NAMES only, and a declaration the spawn could not
//! run as written is refused before it reaches `settings.db`.
//!
//! File-backed, because an in-memory database writes no bytes to search. Every string here is
//! synthetic.

use camino::Utf8PathBuf;
use hylla_settings::{CommandDefinition, CommandPolicy, SettingsDb, SettingsError};

const ARTIFACTS: [&str; 4] = [
    "settings.db",
    "settings.db-wal",
    "settings.db-shm",
    "settings.db-journal",
];

fn found(dir: &Utf8PathBuf, needle: &str) -> bool {
    ARTIFACTS.iter().any(|name| {
        std::fs::read(dir.join(name).as_std_path())
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
    })
}

fn def(id: &str, argv: &[&str], cwd: &str, env_names: &[&str]) -> CommandDefinition {
    CommandDefinition {
        id: id.to_owned(),
        argv: argv.iter().map(|a| (*a).to_owned()).collect(),
        cwd: cwd.into(),
        env_names: env_names.iter().map(|n| (*n).to_owned()).collect(),
    }
}

/// The type has no field that could carry a value: this destructure stops compiling when one is
/// added.
#[test]
fn a_command_definition_has_no_env_value_field() {
    let CommandDefinition {
        id: _,
        argv: _,
        cwd: _,
        env_names: _,
    } = def("x", &["/bin/echo"], "/", &[]);
}

#[tokio::test]
async fn names_land_and_undeclarable_shapes_are_refused_before_any_write() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
    let db = SettingsDb::open(dir.join("settings.db"))
        .await
        .expect("open");

    // Control: a saved definition's argv and env NAMES are on disk and read back verbatim.
    let saved = def(
        "control-cmd",
        &["/bin/echo", "SYNTHETIC_ARGV_CONTROL"],
        "/",
        &["SYNTHETIC_NAME_CONTROL"],
    );
    db.command_def_upsert(&saved).await.expect("save");
    assert_eq!(
        db.command_def_get("control-cmd").await.expect("read"),
        Some(saved)
    );
    assert!(found(&dir, "SYNTHETIC_ARGV_CONTROL"));
    assert!(found(&dir, "SYNTHETIC_NAME_CONTROL"));

    // A program found through PATH needs PATH declared, because the spawn clears the env.
    let relative = def("relative", &["echo", "hi"], "/", &[]);
    let err = db.command_def_upsert(&relative).await.expect_err("refused");
    assert!(
        matches!(&err, SettingsError::InvalidCommandDefinition { id, .. } if id == "relative"),
        "{err:?}"
    );
    assert!(err.is_declaration_refusal());
    let with_path = def("relative", &["echo", "hi"], "/", &["PATH"]);
    db.command_def_upsert(&with_path)
        .await
        .expect("PATH declared");

    for (id, refused) in [
        ("empty", def("empty", &[], "/", &[])),
        ("cwd", def("cwd", &["/bin/echo"], "relative/dir", &[])),
        ("blank", def("  ", &["/bin/echo"], "/", &[])),
        (
            "bad-name",
            def(
                "bad-name",
                &["/bin/echo"],
                "/",
                &["synthetic-not-a-name-zq"],
            ),
        ),
    ] {
        let err = db
            .command_def_upsert(&refused)
            .await
            .expect_err("refused before any write");
        assert!(
            matches!(err, SettingsError::InvalidCommandDefinition { .. }),
            "{id}: {err:?}"
        );
        assert_eq!(
            db.command_def_get(&refused.id).await.expect("read"),
            None,
            "{id}"
        );
    }
    assert!(!found(&dir, "synthetic-not-a-name-zq"));

    // Listing drains every row; delete removes one.
    let listed = db.command_def_list(None).await.expect("list");
    assert_eq!(listed.items.len(), 2);
    assert!(!listed.truncated);
    assert!(db.command_def_delete("relative").await.expect("delete"));
    assert_eq!(db.command_def_get("relative").await.expect("read"), None);
}

#[tokio::test]
async fn the_command_policy_reads_the_shipped_seed_until_declared() {
    let db = SettingsDb::open_in_memory().await.expect("open");
    assert_eq!(
        db.command_policy().await.expect("shipped"),
        CommandPolicy { deny: Vec::new() }
    );
    let declared = CommandPolicy {
        deny: vec!["rm".to_owned(), "/usr/bin/curl".to_owned()],
    };
    db.command_policy_set(&declared).await.expect("declare");
    assert_eq!(db.command_policy().await.expect("read"), declared);

    let blank = CommandPolicy {
        deny: vec![" ".to_owned()],
    };
    let err = db
        .command_policy_set(&blank)
        .await
        .expect_err("blank entry");
    assert!(err.is_declaration_refusal(), "{err:?}");
    assert_eq!(db.command_policy().await.expect("unchanged"), declared);
}
