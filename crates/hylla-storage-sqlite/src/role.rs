//! Role proof precedes all persistent repair. Side-table projections are not graph rows.

use hylla_model::{GraphRole, GraphRoleError, WORK_ARTIFACT_ID, WORK_BRANCH};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::{SqliteError, schema};

fn present(conn: &Connection, table: &str) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |row| row.get(0),
    )?)
}

fn has_domain(conn: &Connection, table: &str) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name='temporal_domain')",
        [table],
        |row| row.get(0),
    )?)
}

fn stored_role(conn: &Connection) -> Result<Option<GraphRole>, SqliteError> {
    if !present(conn, "graph_role_meta")? {
        return Ok(None);
    }
    let rows = conn
        .prepare("SELECT singleton, role FROM graph_role_meta")?
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    match rows.as_slice() {
        [(1, role)] if role == GraphRole::Work.as_str() => Ok(Some(GraphRole::Work)),
        [(1, role)] if role == GraphRole::Corpus.as_str() => Ok(Some(GraphRole::Corpus)),
        _ => Err(
            GraphRoleError::InvalidStamp(format!("expected one role row, found {rows:?}")).into(),
        ),
    }
}

pub(crate) fn validate_stamp(conn: &Connection, declared: GraphRole) -> Result<(), SqliteError> {
    let stored = stored_role(conn)?.ok_or(GraphRoleError::MissingStamp)?;
    if stored != declared {
        return Err(GraphRoleError::Mismatch { declared, stored }.into());
    }
    Ok(())
}

/// The same predicate proves historical rows and guards future graph writes.
fn scope_predicate(role: GraphRole, prefix: &str) -> String {
    let kind = format!("{prefix}scope_kind");
    let id = format!("{prefix}artifact_id");
    let branch = format!("{prefix}branch");
    match role {
        GraphRole::Work => {
            format!("{kind}='artifact' AND {id}='{WORK_ARTIFACT_ID}' AND {branch}='{WORK_BRANCH}'")
        }
        GraphRole::Corpus => {
            let valid = |column: &str| {
                format!(
                    "typeof({column})='text' AND length({column})>0 AND instr({column},char(0))=0 AND {column} NOT GLOB ('*[' || char(1) || '-' || char(31) || char(127) || ']*')"
                )
            };
            format!(
                "(({kind}='corpus' AND {id}='' AND {branch}='') OR ({kind}='artifact' AND {id}<>'{WORK_ARTIFACT_ID}' AND ({}) AND ({})))",
                valid(&id),
                valid(&branch)
            )
        }
    }
}

fn prove_rows(
    conn: &Connection,
    role: GraphRole,
    allow_missing_domain: bool,
) -> Result<(), SqliteError> {
    for table in ["nodes", "edges"] {
        if !present(conn, table)? {
            continue;
        }
        let domain = has_domain(conn, table)?;
        if !domain && !allow_missing_domain {
            return Err(
                GraphRoleError::InvalidStamp(format!("{table} lacks temporal_domain")).into(),
            );
        }
        let predicate = scope_predicate(role, "");
        let domain_predicate = if domain {
            format!(" AND temporal_domain='{}'", role.temporal_domain())
        } else {
            String::new()
        };
        let identity = if table == "nodes" {
            "quote(node_id)"
        } else {
            "quote(from_id)||' -> '||quote(to_id)||'/'||quote(edge_family)||'/'||quote(relation_kind)"
        };
        let offending: Option<String> = conn.query_row(
            &format!("SELECT quote(scope_kind)||'/'||quote(artifact_id)||'@'||quote(branch)||' '||{identity}||' edit='||quote(edit_start) FROM {table} WHERE (({predicate}){domain_predicate}) IS NOT TRUE LIMIT 1"),
            [], |row| row.get(0),
        ).optional()?;
        if let Some(identity) = offending {
            return Err(GraphRoleError::Identity {
                role,
                table: table.into(),
                identity,
                detail: "scope triple or temporal domain does not belong to this role".into(),
            }
            .into());
        }
    }
    Ok(())
}

pub(crate) fn validate_read_only(conn: &Connection, role: GraphRole) -> Result<(), SqliteError> {
    schema::read_schema_version(conn)?;
    validate_stamp(conn, role)?;
    schema::require_temporal_shape_for_classification(conn, false)
}

pub(crate) fn classify(conn: &mut Connection, role: GraphRole) -> Result<(), SqliteError> {
    // Compatible stamped opens need no write lock or history scan.
    schema::read_schema_version(conn)?;
    if stored_role(conn)?.is_some() {
        validate_stamp(conn, role)?;
        return schema::require_temporal_shape_for_classification(conn, false);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    schema::read_schema_version(&tx)?;
    if stored_role(&tx)?.is_some() {
        validate_stamp(&tx, role)?;
        schema::require_temporal_shape_for_classification(&tx, false)?;
        return Ok(tx.commit()?);
    }
    schema::require_temporal_shape_for_classification(&tx, true)?;
    prove_rows(&tx, role, true)?;
    for table in ["nodes", "edges"] {
        if present(&tx, table)? && !has_domain(&tx, table)? {
            tx.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN temporal_domain TEXT NOT NULL DEFAULT '{}' CHECK(temporal_domain IN ('corpus','work_edit'));",
                role.temporal_domain(),
            ))?;
        }
    }
    tx.execute_batch(concat!(
        "CREATE TABLE graph_role_meta (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            role TEXT NOT NULL CHECK(role IN ('work','corpus')),
            uuid TEXT NOT NULL UNIQUE ",
        hylla_sqlite::uuid_v4_default!(),
        ");",
    ))?;
    tx.execute(
        "INSERT INTO graph_role_meta(singleton,role) VALUES(1,?1)",
        [role.as_str()],
    )?;
    tx.execute_batch(
        "CREATE TRIGGER graph_role_meta_no_insert BEFORE INSERT ON graph_role_meta BEGIN SELECT RAISE(ABORT,'graph role is immutable'); END;
         CREATE TRIGGER graph_role_meta_no_update BEFORE UPDATE ON graph_role_meta BEGIN SELECT RAISE(ABORT,'graph role is immutable'); END;
         CREATE TRIGGER graph_role_meta_no_delete BEFORE DELETE ON graph_role_meta BEGIN SELECT RAISE(ABORT,'graph role is immutable'); END;",
    )?;
    install_graph_guards(&tx, role)?;
    Ok(tx.commit()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(conn: &Connection, domain: bool) {
        for (table, identity) in [
            ("nodes", "node_id TEXT NOT NULL"),
            (
                "edges",
                "from_id TEXT NOT NULL, to_id TEXT NOT NULL, edge_family TEXT NOT NULL, relation_kind TEXT NOT NULL",
            ),
        ] {
            conn.execute_batch(&format!(
                "CREATE TABLE {table}(scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                 {identity}, version_start INTEGER NOT NULL, version_end INTEGER NOT NULL,
                 git_start INTEGER NOT NULL, git_end INTEGER NOT NULL,
                 snapshot_start INTEGER NOT NULL, snapshot_end INTEGER NOT NULL,
                 edit_start INTEGER NOT NULL, edit_end INTEGER{}, PRIMARY KEY(scope_kind,artifact_id,branch,edit_start));",
                 if domain { ", temporal_domain TEXT NOT NULL" } else { "" },
            )).unwrap();
        }
    }

    fn insert(conn: &Connection, table: &str, artifact: &str, branch: &str, edit: i64) {
        let (columns, values) = if table == "nodes" {
            ("node_id", "'node'")
        } else {
            (
                "from_id,to_id,edge_family,relation_kind",
                "'from','to','depends_on','calls'",
            )
        };
        conn.execute(&format!(
            "INSERT INTO {table}(scope_kind,artifact_id,branch,{columns},version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,edit_end)
             VALUES('artifact',?1,?2,{values},0,1,0,1,0,1,?3,?3+1)"
        ), rusqlite::params![artifact, branch, edit]).unwrap();
    }

    fn dump(conn: &Connection) -> Vec<String> {
        let mut dump = conn
            .prepare("SELECT quote(type)||quote(name)||quote(sql) FROM sqlite_master ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let tables = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for table in tables {
            let columns = conn
                .prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")
                .unwrap()
                .query_map([&table], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let values = columns
                .iter()
                .map(|column| format!("quote(\"{column}\")"))
                .collect::<Vec<_>>()
                .join("||'|'||");
            dump.extend(
                conn.prepare(&format!("SELECT {values} FROM \"{table}\" ORDER BY rowid"))
                    .unwrap()
                    .query_map([], |row| row.get::<_, String>(0))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap(),
            );
        }
        dump.push(
            conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap()
                .to_string(),
        );
        dump
    }

    #[test]
    fn mismatch_both_directions_changes_no_bytes_and_stamp_is_immutable() {
        for role in [GraphRole::Work, GraphRole::Corpus] {
            let mut conn = Connection::open_in_memory().unwrap();
            classify(&mut conn, role).unwrap();
            let before = dump(&conn);
            let other = if role == GraphRole::Work {
                GraphRole::Corpus
            } else {
                GraphRole::Work
            };
            assert!(matches!(
                classify(&mut conn, other),
                Err(SqliteError::GraphRole(GraphRoleError::Mismatch { .. }))
            ));
            assert_eq!(dump(&conn), before);
            classify(&mut conn, role).unwrap();
            assert_eq!(dump(&conn), before);
            for sql in [
                "UPDATE graph_role_meta SET role='corpus'",
                "DELETE FROM graph_role_meta",
                "INSERT OR REPLACE INTO graph_role_meta VALUES(1,'work')",
            ] {
                assert!(conn.execute_batch(sql).is_err(), "{sql}");
                assert_eq!(dump(&conn), before);
            }
        }
    }

    #[test]
    fn every_historical_table_and_branch_is_proved_before_changes() {
        for table in ["nodes", "edges"] {
            for role in [GraphRole::Work, GraphRole::Corpus] {
                let mut conn = Connection::open_in_memory().unwrap();
                history(&conn, false);
                let accepted = if role == GraphRole::Work {
                    WORK_ARTIFACT_ID
                } else {
                    "fixture"
                };
                insert(&conn, "nodes", accepted, WORK_BRANCH, 1);
                insert(&conn, table, WORK_ARTIFACT_ID, "other", 2);
                let before = dump(&conn);
                let error = classify(&mut conn, role).unwrap_err();
                assert!(matches!(
                    &error,
                    SqliteError::GraphRole(GraphRoleError::Identity { .. })
                ));
                assert!(error.to_string().contains("other"));
                assert_eq!(dump(&conn), before);
            }
        }
    }

    #[test]
    fn unknown_scope_and_missing_axes_refuse_without_repair() {
        for table in ["nodes", "edges"] {
            let mut conn = Connection::open_in_memory().unwrap();
            history(&conn, false);
            insert(&conn, table, "fixture", "main", 1);
            conn.execute(&format!("UPDATE {table} SET scope_kind='unknown'"), [])
                .unwrap();
            let before = dump(&conn);
            assert!(matches!(
                classify(&mut conn, GraphRole::Corpus),
                Err(SqliteError::GraphRole(GraphRoleError::Identity { .. }))
            ));
            assert_eq!(dump(&conn), before);
        }
        let mut conn = Connection::open_in_memory().unwrap();
        history(&conn, false);
        conn.execute_batch("ALTER TABLE edges DROP COLUMN git_end")
            .unwrap();
        let before = dump(&conn);
        assert!(matches!(
            classify(&mut conn, GraphRole::Corpus),
            Err(SqliteError::IncompatibleTemporalSchema { .. })
        ));
        assert_eq!(dump(&conn), before);
    }

    #[test]
    fn first_backfill_is_uniform_and_atomic_across_both_tables() {
        for role in [GraphRole::Work, GraphRole::Corpus] {
            let mut conn = Connection::open_in_memory().unwrap();
            history(&conn, false);
            let artifact = if role == GraphRole::Work {
                WORK_ARTIFACT_ID
            } else {
                "fixture"
            };
            for table in ["nodes", "edges"] {
                insert(&conn, table, artifact, WORK_BRANCH, 1);
            }
            // A late failure must roll back both ALTERs and the stamp.
            conn.execute_batch(
                "CREATE VIEW graph_role_meta AS SELECT 1 AS singleton, 'work' AS role",
            )
            .unwrap();
            let before = dump(&conn);
            assert!(classify(&mut conn, role).is_err());
            assert_eq!(dump(&conn), before);
            conn.execute_batch("DROP VIEW graph_role_meta").unwrap();
            classify(&mut conn, role).unwrap();
            for table in ["nodes", "edges"] {
                let domain: String = conn
                    .query_row(&format!("SELECT temporal_domain FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_eq!(domain, role.temporal_domain());
                assert!(
                    conn.execute(
                        &format!(
                            "UPDATE {table} SET artifact_id='forbidden',temporal_domain='wrong'"
                        ),
                        []
                    )
                    .is_err()
                );
            }
            validate_read_only(&conn, role).unwrap();
        }
    }

    #[tokio::test]
    async fn file_reopens_preserve_role_and_mismatches_preserve_exact_bytes() {
        for role in [GraphRole::Work, GraphRole::Corpus] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("graph.db");
            let store = crate::SqliteStorage::open_local(&path, role, None)
                .await
                .unwrap();
            drop(store);
            let before = std::fs::read(&path).unwrap();
            let other = if role == GraphRole::Work {
                GraphRole::Corpus
            } else {
                GraphRole::Work
            };
            assert!(matches!(
                crate::SqliteStorage::open_local(&path, other, None).await,
                Err(SqliteError::GraphRole(GraphRoleError::Mismatch { .. }))
            ));
            assert_eq!(std::fs::read(&path).unwrap(), before);
            let store = crate::SqliteStorage::open_read_only(&path, role)
                .await
                .unwrap();
            drop(store);
            let store = crate::SqliteStorage::open_local(&path, role, None)
                .await
                .unwrap();
            drop(store);
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn newer_schema_and_unstamped_read_only_refuse_without_writes() {
        let mut conn = Connection::open_in_memory().unwrap();
        let before = dump(&conn);
        assert!(matches!(
            validate_read_only(&conn, GraphRole::Corpus),
            Err(SqliteError::GraphRole(GraphRoleError::MissingStamp))
        ));
        assert_eq!(dump(&conn), before);
        conn.execute_batch("PRAGMA user_version=999").unwrap();
        let before = dump(&conn);
        assert!(matches!(
            classify(&mut conn, GraphRole::Corpus),
            Err(SqliteError::SchemaTooNew { .. })
        ));
        assert_eq!(dump(&conn), before);
    }
}

pub(crate) fn install_graph_guards(conn: &Connection, role: GraphRole) -> Result<(), SqliteError> {
    for table in ["nodes", "edges"] {
        if !present(conn, table)? {
            continue;
        }
        let predicate = scope_predicate(role, "NEW.");
        for action in ["INSERT", "UPDATE"] {
            conn.execute_batch(&format!(
                "CREATE TRIGGER IF NOT EXISTS {table}_graph_role_{action} BEFORE {action} ON {table}
                 WHEN (({predicate}) AND NEW.temporal_domain='{}') IS NOT TRUE
                 BEGIN SELECT RAISE(ABORT,'graph row violates immutable graph role'); END;",
                role.temporal_domain(),
            ))?;
        }
    }
    Ok(())
}
