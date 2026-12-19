//! A start on a seeded file writes nothing, so it must take no write lock: a
//! rival holding one cannot hold it up. A start with something to write still
//! writes it, alone or racing another start.

use std::time::Duration;

use hylla_config::DataFlavor;
use serde_json::json;

use crate::db::Value;
use crate::retry::contention::{hold_write_lock_forever, open_contending_pair, release_write_lock};
use crate::{
    AgentExit, AgentHost, BodySeed, ComponentSeed, Description, NewAgentRecord, ProfileName,
    ProfileSeed, SettingsDb, SettingsError, ShortId,
};

/// Sets every start records keys in, from the shipped files and [`prompts`].
const RECORDED_SETS: [&str; 14] = [
    "settings",
    "unit_kind_rules",
    "unit_language_rules",
    "lsp_servers",
    "artifact_types",
    "harness_profiles",
    "agent_routes",
    "agent_types",
    "workflow_composites",
    "prompt_groups",
    "prompt_templates",
    "prompt_profiles",
    "start_components",
    "start_profiles",
];

/// What one start's seeds reported, and how many rows they wrote.
#[derive(Debug, PartialEq)]
struct Start {
    written: usize,
    reports: Vec<String>,
}

fn name(raw: &str) -> ProfileName {
    ProfileName::parse(raw).expect("name")
}

fn describe(raw: &str) -> Description {
    Description::parse(raw).expect("description")
}

/// The prompt rows a start seeds: one component with two bodies, one profile.
fn prompts() -> (Vec<ComponentSeed>, Vec<ProfileSeed>) {
    let body = |node_type: &str, template: &str| BodySeed {
        node_type: node_type.into(),
        action: "summarize".into(),
        template: template.into(),
    };
    (
        vec![ComponentSeed {
            name: name("rust"),
            description: describe("shipped rust"),
            bodies: vec![
                body("code.function", "fn v1"),
                body("code.module", "mod v1"),
            ],
        }],
        vec![ProfileSeed {
            name: name("code"),
            description: describe("shipped profile code"),
            components: vec![name("rust")],
        }],
    )
}

/// Every seed `open_settings_db` and `hylla serve` run, in their order, then the lost pass
/// the hosts run after them, over an empty hosts folder of its own. The workflow crate's seed
/// is stood in for by its three calls on fixture data; `composite` is the version of the one
/// shipped composite.
async fn start(db: &SettingsDb, composite: i64) -> Result<Start, SettingsError> {
    let mut written = 0;
    let mut reports = Vec::new();
    let ingest = db.seed_default_ingest_declarations().await?;
    written += ingest.written;
    reports.push(format!("{ingest:?}"));
    let counted = [
        db.seed_question_link(DataFlavor::Stable).await?,
        db.seed_default_attachment_limits().await?,
        db.seed_default_attachment_folder().await?,
        db.seed_default_unsent_upload_keep().await?,
        db.seed_default_board_search().await?,
        db.seed_default_board_catchup().await?,
        db.seed_default_board_embed().await?,
        db.seed_default_board_delivery().await?,
        db.seed_default_board_settled().await?,
        db.seed_default_board_aliases().await?,
        db.seed_default_board_recipients().await?,
        db.seed_default_board_sync().await?,
        db.seed_default_archive_purge().await?,
    ];
    written += counted.iter().sum::<usize>();
    reports.push(format!("{counted:?}"));
    let colours = db.seed_default_board_column_colours().await?;
    written += colours.updated;
    reports.push(format!("{colours:?}"));
    let counted = [
        db.seed_default_board_sessions().await?,
        db.seed_default_board_fresh_or_kept().await?,
        db.seed_default_board_queue().await?,
        db.seed_default_terminal_sessions().await?,
    ];
    written += counted.iter().sum::<usize>();
    reports.push(format!("{counted:?}"));
    let (components, profiles) = prompts();
    let prompt = db.seed_prompt_defaults(&components, &profiles).await?;
    written += prompt.components_inserted + prompt.bodies_inserted + prompt.profiles_inserted;
    reports.push(format!("{prompt:?}"));
    let definition = json!({ "id": "wf-a", "nodes": [] });
    let inserted = db
        .workflow_insert_if_absent("wf-a", "A", 1, &definition)
        .await?;
    written += usize::from(inserted);
    reports.push(format!("{inserted:?}"));
    let composites = db
        .composite_seed_shipped(&[("c".to_owned(), json!({ "v": composite }))])
        .await?;
    written += composites.inserted + composites.updated.len();
    reports.push(format!("{composites:?}"));
    let routes = db.seed_default_agent_routes().await?;
    written += routes.written();
    reports.push(format!("{routes:?}"));
    let agent_types = db.seed_default_agent_types().await?;
    written += agent_types.written();
    reports.push(format!("{agent_types:?}"));
    let start_rows = db.seed_default_start_rows().await?;
    assert_eq!(
        start_rows.held_back, None,
        "the shipped start rows are not held back"
    );
    written += start_rows.report.written();
    reports.push(format!("{start_rows:?}"));
    let counted = [
        db.seed_default_enrichment_claim_policy().await?,
        db.seed_default_notices().await?,
    ];
    written += counted.iter().sum::<usize>();
    reports.push(format!("{counted:?}"));
    let hosts = tempfile::tempdir().expect("tempdir");
    let lost = db.agent_records_lost_pass(hosts.path(), None).await?;
    written += lost.marked_lost.len();
    reports.push(lost.to_string());
    Ok(Start { written, reports })
}

/// Every row of every table as text, sorted. Without `exact`, the columns a
/// seed fills from the clock or at random (`*_at`, `uuid`) are left out, so two
/// files seeded at different times compare by what they hold.
async fn dump(db: &SettingsDb, exact: bool) -> Vec<String> {
    db.conn()
        .with_conn(move |conn| {
            let mut tables = conn.prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )?;
            let tables = tables
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut out = Vec::new();
            for table in tables {
                let mut rows = conn.prepare(&format!("SELECT * FROM \"{table}\""))?;
                let names = rows.column_names();
                let names: Vec<String> = names.into_iter().map(str::to_owned).collect();
                let width = names.len();
                let rows = rows
                    .query_map([], |row| {
                        (0..width)
                            .map(|i| row.get::<_, Value>(i))
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for row in rows {
                    let kept: Vec<String> = names
                        .iter()
                        .zip(row)
                        .filter(|(n, _)| exact || !(n.ends_with("_at") || *n == "uuid"))
                        .map(|(n, v)| format!("{n}={v:?}"))
                        .collect();
                    out.push(format!("{table}: {}", kept.join(", ")));
                }
            }
            out.sort();
            Ok::<_, SettingsError>(out)
        })
        .await
        .expect("dump every table")
}

/// A handle that never waits inside SQLite for a rival's lock: a write-lock
/// take under a held lock then spends the shared budget at once and fails
/// with [`SettingsError::LockRetryExhausted`].
async fn no_wait(db: &SettingsDb) {
    db.conn()
        .busy_timeout(Duration::ZERO)
        .await
        .expect("no in-statement wait");
}

/// A warm start completes, with the same reports, while a rival connection
/// holds the file's write lock for the whole start.
///
/// What this proves: the contender waits for no lock inside SQLite, and every
/// write-lock take (an `IMMEDIATE` begin, or an autocommit write) under the
/// rival's lock fails loud with [`SettingsError::LockRetryExhausted`]. So a
/// start that finishes took no write lock in any seed, and every read-only
/// pass settled its seed: a failed one would have gone to the write pass and
/// failed there. The exact dump shows it changed no row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warm_start_takes_no_write_lock() {
    let (_dir, holder, contender) = open_contending_pair().await;
    no_wait(&contender).await;
    let cold = start(&contender, 1).await.expect("a cold start seeds");
    assert!(cold.written > 0, "the cold start writes the shipped rows");
    let warm = start(&contender, 1).await.expect("a warm start");
    assert_eq!(warm.written, 0, "a warm start has nothing to write");
    let before = dump(&contender, true).await;

    hold_write_lock_forever(&holder).await;
    let held = tokio::time::timeout(Duration::from_secs(5), start(&contender, 1))
        .await
        .expect("a warm start must not hang on a held lock")
        .expect("a warm start takes no write lock");
    assert_eq!(
        held, warm,
        "the read-only passes answer as the write passes did"
    );
    assert_eq!(dump(&contender, true).await, before, "and change no row");
    release_write_lock(&holder).await;
}

mod real_wait {
    use super::*;

    /// The lost pass over a record whose host lives takes no write lock: under the rival's held
    /// lock it reads, finds the host alive and returns. Its control: once the host is gone the
    /// same pass has a record to mark, so under the held lock it fails loud, and once the lock is
    /// gone it marks the record. Fails when the pass opens a write transaction before it has
    /// proven a host gone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_lost_pass_over_a_live_host_takes_no_write_lock() {
        let (_dir, holder, contender) = open_contending_pair().await;
        no_wait(&contender).await;
        start(&contender, 1).await.expect("a cold start seeds");
        let type_id: String = contender
            .conn()
            .query("SELECT uuid FROM agent_types ORDER BY name", ())
            .await
            .expect("read")
            .next()
            .expect("a shipped agent type")
            .get(0)
            .expect("uuid");
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        let short_id = ShortId::parse("aaaaaa").expect("a short id");
        contender
            .agent_record_save(&NewAgentRecord {
                short_id: short_id.clone(),
                name: "builder-1".to_owned(),
                type_id,
                terminal: None,
                start_folder: "/agents/aaaaaa".into(),
                hylla_made_start_folder: true,
                working_folder: None,
                started_at: time::OffsetDateTime::from_unix_timestamp(1_800_000_000)
                    .expect("a time"),
                host: host.mark(),
            })
            .await
            .expect("saved");
        let before = dump(&contender, true).await;

        hold_write_lock_forever(&holder).await;
        let live = tokio::time::timeout(
            Duration::from_secs(5),
            contender.agent_records_lost_pass(hosts.path(), None),
        )
        .await
        .expect("must not hang")
        .expect("a pass over a live host takes no write lock");
        assert!(live.marked_lost.is_empty(), "{live}");
        assert_eq!(live.hosts_live, usize::from(cfg!(unix)), "{live}");
        assert_eq!(dump(&contender, true).await, before, "and changes no row");

        drop(host);
        if cfg!(unix) {
            let refused = tokio::time::timeout(
                Duration::from_secs(5),
                contender.agent_records_lost_pass(hosts.path(), None),
            )
            .await
            .expect("must not hang");
            assert!(
                matches!(refused, Err(SettingsError::LockRetryExhausted { .. })),
                "a pass with a record to mark must take the lock, got {refused:?}"
            );
        }
        release_write_lock(&holder).await;
        let marked = contender
            .agent_records_lost_pass(hosts.path(), None)
            .await
            .expect("the next pass writes");
        let want = if cfg!(unix) {
            vec![short_id]
        } else {
            Vec::new()
        };
        assert_eq!(marked.marked_lost, want, "{marked}");
    }

    /// The end of a terminal no living or lost agent holds takes no write lock: under the rival's
    /// held lock it reads, finds no holder and returns, for a plain tab no record names and for a
    /// tab a starting record holds. Its control: once that record is living the same end has a
    /// record to write, so under the held lock it fails loud, and once the lock is gone it ends the
    /// record. Fails when the end of every plain tab opens a write transaction.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_end_of_a_terminal_no_agent_holds_takes_no_write_lock() {
        let (_dir, holder, contender) = open_contending_pair().await;
        no_wait(&contender).await;
        start(&contender, 1).await.expect("a cold start seeds");
        let type_id: String = contender
            .conn()
            .query("SELECT uuid FROM agent_types ORDER BY name", ())
            .await
            .expect("read")
            .next()
            .expect("a shipped agent type")
            .get(0)
            .expect("uuid");
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        let short_id = ShortId::parse("aaaaaa").expect("a short id");
        contender
            .agent_record_save(&NewAgentRecord {
                short_id: short_id.clone(),
                name: "builder-1".to_owned(),
                type_id,
                terminal: Some("term-1".to_owned()),
                start_folder: "/agents/aaaaaa".into(),
                hylla_made_start_folder: true,
                working_folder: None,
                started_at: time::OffsetDateTime::from_unix_timestamp(1_800_000_000)
                    .expect("a time"),
                host: host.mark(),
            })
            .await
            .expect("saved");
        let ended_at = time::OffsetDateTime::from_unix_timestamp(1_800_000_100).expect("a time");
        let before = dump(&contender, true).await;

        hold_write_lock_forever(&holder).await;
        for terminal in ["term-9", "term-1"] {
            let none = tokio::time::timeout(
                Duration::from_secs(5),
                contender.agent_record_end_holding_terminal(terminal, ended_at, AgentExit::Unknown),
            )
            .await
            .expect("must not hang")
            .unwrap_or_else(|e| {
                panic!("{terminal}: an end with no holder takes no write lock: {e}")
            });
            assert_eq!(none, None, "{terminal}");
        }
        assert_eq!(dump(&contender, true).await, before, "and changes no row");

        release_write_lock(&holder).await;
        contender
            .agent_record_mark_living(&short_id)
            .await
            .expect("living");
        hold_write_lock_forever(&holder).await;
        let refused = tokio::time::timeout(
            Duration::from_secs(5),
            contender.agent_record_end_holding_terminal("term-1", ended_at, AgentExit::Unknown),
        )
        .await
        .expect("must not hang");
        assert!(
            matches!(refused, Err(SettingsError::LockRetryExhausted { .. })),
            "an end with a holder must take the lock, got {refused:?}"
        );
        release_write_lock(&holder).await;
        let ended = contender
            .agent_record_end_holding_terminal("term-1", ended_at, AgentExit::Unknown)
            .await
            .expect("the next end writes")
            .expect("its holder");
        assert_eq!(ended.agent.short_id, short_id);
    }

    /// What a newer build has to write still lands; the read-only pass does not
    /// hide it. One kind at a time, each on a warm file:
    /// - a `settings` key never recorded, as a key a newer build adds;
    /// - an lsp record whose hash is not the shipped one, where only the record is
    ///   written;
    /// - a changed shipped composite, which an unedited row moves to.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_a_newer_build_ships_is_written_on_the_next_start() {
        let (_dir, holder, contender) = open_contending_pair().await;
        no_wait(&contender).await;
        start(&contender, 1).await.expect("seed");
        let (key, value, lsp_key, lsp_hash) = tamper_targets(&contender).await;

        for sql in [
            "DELETE FROM shipped_seed_rows WHERE seed_set = 'settings' AND seed_key = ?1",
            "DELETE FROM settings WHERE key = ?1",
        ] {
            contender
                .conn()
                .execute(sql, [Value::Text(key.clone())])
                .await
                .expect("model a key a newer build adds");
        }
        let landed = refused_then_written(&holder, &contender, 1).await;
        assert_eq!(landed.written, 1, "only the new key is written");

        contender
            .conn()
            .execute(
                "UPDATE shipped_seed_rows SET seeded_hash = NULL
                 WHERE seed_set = 'lsp_servers' AND seed_key = ?1",
                [Value::Text(lsp_key.clone())],
            )
            .await
            .expect("model a record from before hashes were kept");
        let landed = refused_then_written(&holder, &contender, 1).await;
        assert_eq!(landed.written, 0, "only the record is written, no row");

        let landed = refused_then_written(&holder, &contender, 2).await;
        assert_eq!(
            landed.written, 1,
            "the unedited composite moves to the new body"
        );

        let (key_again, value_again, lsp_key_again, lsp_hash_again) =
            tamper_targets(&contender).await;
        assert_eq!(
            (key_again, value_again),
            (key, value),
            "the key is back as shipped"
        );
        assert_eq!(
            (lsp_key_again, lsp_hash_again),
            (lsp_key, lsp_hash),
            "the record holds the shipped hash again"
        );
        assert_eq!(start(&contender, 2).await.expect("warm").written, 0);
    }
}

/// A fresh file seeds as before, and seeding it again changes nothing at all:
/// the rows and records the first start wrote are every row the second finds.
#[tokio::test]
async fn a_fresh_file_seeds_once_and_a_second_start_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
    let db = SettingsDb::open(&path).await.expect("open");
    let cold = start(&db, 1).await.expect("seed");
    assert!(cold.written > 0, "the shipped rows land");
    let seeded = dump(&db, true).await;
    for set in RECORDED_SETS {
        let recorded = format!("seed_set=Text(\"{set}\")");
        assert!(
            seeded
                .iter()
                .any(|row| row.starts_with("shipped_seed_rows:") && row.contains(&recorded)),
            "set {set} is recorded"
        );
    }
    let again = start(&db, 1).await.expect("reseed");
    assert_eq!(again.written, 0);
    assert_eq!(dump(&db, true).await, seeded);
}

/// The first `settings` key seeded, its value, and the lsp record's hash.
async fn tamper_targets(db: &SettingsDb) -> (String, Value, String, Value) {
    let first = |sql: &'static str| async move {
        db.conn()
            .query(sql, ())
            .await
            .expect("read")
            .next()
            .expect("a row")
    };
    let key = first(
        "SELECT seed_key FROM shipped_seed_rows WHERE seed_set = 'settings' ORDER BY seed_key",
    )
    .await
    .get::<String>(0)
    .expect("key");
    let value = db
        .conn()
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            [Value::Text(key.clone())],
        )
        .await
        .expect("read")
        .next()
        .expect("seeded row")
        .get::<Value>(0)
        .expect("value");
    let lsp = first(
        "SELECT seed_key, seeded_hash FROM shipped_seed_rows
         WHERE seed_set = 'lsp_servers' ORDER BY seed_key",
    )
    .await;
    (
        key,
        value,
        lsp.get::<String>(0).expect("lsp key"),
        lsp.get::<Value>(1).expect("lsp hash"),
    )
}

/// A start that has something to write: under the rival's held lock it fails
/// loud, because it must take the lock; once the lock is gone it writes.
async fn refused_then_written(
    holder: &SettingsDb,
    contender: &SettingsDb,
    composite: i64,
) -> Start {
    hold_write_lock_forever(holder).await;
    let refused = tokio::time::timeout(Duration::from_secs(5), start(contender, composite))
        .await
        .expect("must not hang");
    assert!(
        matches!(refused, Err(SettingsError::LockRetryExhausted { .. })),
        "a start with something to write must take the lock, got {refused:?}"
    );
    release_write_lock(holder).await;
    start(contender, composite)
        .await
        .expect("the next start writes")
}

/// Two handles starting on one fresh file at once both succeed, and the file
/// then holds what one start alone writes, each row written once.
///
/// The handles wait inside SQLite as production's declared default does, so
/// the loser of each race waits for the winner's commit, finds the rows
/// recorded and writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_starts_racing_on_a_fresh_file_seed_it_once() {
    let (_dir, a, b) = open_contending_pair().await;
    for db in [&a, &b] {
        db.conn()
            .busy_timeout(Duration::from_millis(5_000))
            .await
            .expect("the declared wait");
    }
    let (first, second) = tokio::join!(start(&a, 1), start(&b, 1));
    let (first, second) = (first.expect("one start"), second.expect("the other"));

    let alone_dir = tempfile::tempdir().expect("tempdir");
    let alone_path =
        camino::Utf8PathBuf::from_path_buf(alone_dir.path().join("settings.db")).expect("utf8");
    let alone = SettingsDb::open(&alone_path).await.expect("open");
    let single = start(&alone, 1).await.expect("one start alone");

    assert_eq!(first.written + second.written, single.written);
    assert_eq!(dump(&a, false).await, dump(&alone, false).await);
}
