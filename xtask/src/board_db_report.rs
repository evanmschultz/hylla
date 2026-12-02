//! `cargo xtask board-db-report <path>`: what a copy of the board's `work.db`
//! holds, and where its bytes go.
//!
//! It reads a copy, never the live file: a path inside the app's data folder or
//! the backups folder is refused before anything is opened, and so is a file with
//! a write-ahead log beside it, whose pending pages an immutable read would not
//! see. The file is opened read-only and immutable, with `query_only` on. FTS5's
//! own check needs a writable handle, so it runs on a clone made beside the copy
//! and removed after.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags};

/// The folder that holds copies of the app's data, which this never reads.
const BACKUPS_FOLDER: &str = "HyllaBackups";

/// `cargo xtask board-db-report <path>`.
pub fn run(args: &[String]) -> Result<()> {
    let [path] = args else {
        bail!("usage: cargo xtask board-db-report <path to a copy of work.db>");
    };
    let path = refuse_live(Path::new(path))?;
    print!("{}", read(&path)?);
    Ok(())
}

/// The canonical path, once it is known to be none of the app's live files.
fn refuse_live(path: &Path) -> Result<PathBuf> {
    let canonical = path
        .canonicalize()
        .with_context(|| format!("no file at {}", path.display()))?;
    for part in canonical.components() {
        let part = part.as_os_str().to_string_lossy();
        // The app's data folder and its dev twin both begin with the app id.
        if part.starts_with(hylla_config::HYLLA_APP_ID) || part == BACKUPS_FOLDER {
            bail!(
                "{} is inside the app's data or backups folder; copy the file elsewhere and report on the copy",
                path.display()
            );
        }
    }
    let mut wal = canonical.clone().into_os_string();
    wal.push("-wal");
    if std::fs::metadata(&wal).is_ok_and(|m| m.len() > 0) {
        bail!(
            "{} has a write-ahead log beside it, whose pages an immutable read would miss; \
             checkpoint the copy first",
            path.display()
        );
    }
    Ok(canonical)
}

/// `path` as an SQLite URI: `?`, `#` and `%` would otherwise start its query.
fn uri(path: &Path) -> String {
    let mut out = String::from("file:");
    for c in path.to_string_lossy().chars() {
        match c {
            '%' => out.push_str("%25"),
            '?' => out.push_str("%3f"),
            '#' => out.push_str("%23"),
            c => out.push(c),
        }
    }
    out.push_str("?mode=ro&immutable=1");
    out
}

fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("open {} read-only", path.display()))?;
    conn.pragma_update(None, "query_only", true)
        .context("set query_only")?;
    Ok(conn)
}

/// Rows, open rows and closed rows of one group, and its content bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub rows: i64,
    pub open: i64,
    pub closed: i64,
    pub content_bytes: i64,
}

/// What [`read`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub page_size: i64,
    pub page_count: i64,
    pub freelist_count: i64,
    pub auto_vacuum: i64,
    /// `(page bytes, payload bytes)` by table or index, from `dbstat`.
    pub objects: BTreeMap<String, (i64, i64)>,
    pub kinds: BTreeMap<String, Counts>,
    pub relations: BTreeMap<String, Counts>,
    /// `None` when the file has no `node_embeddings` table.
    pub embeddings: Option<Embeddings>,
    pub integrity: Vec<String>,
    /// `None` when the file has no `nodes_fts` table.
    pub fts_integrity: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Embeddings {
    pub all: Counts,
    /// By the kind of the node each vector is for; `(none)` for a vector whose
    /// node has no row.
    pub by_kind: BTreeMap<String, Counts>,
}

fn has_table(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get(0),
    )?)
}

/// The name of `table`'s snapshot window end column: `snapshot_end`, or
/// `version_end` in a copy made before the column was renamed, which this
/// report reads as it is and never migrates.
fn end_column(conn: &Connection, table: &str) -> Result<&'static str> {
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get(0))?
        .collect::<Result<_, _>>()
        .with_context(|| format!("the columns of {table}"))?;
    ["snapshot_end", "version_end"]
        .into_iter()
        .find(|name| columns.iter().any(|c| c == name))
        .with_context(|| format!("{table} has no snapshot_end or version_end column"))
}

/// `(group, rows, open rows, content bytes)` for each row `sql` returns.
fn counts(conn: &Connection, sql: &str) -> Result<BTreeMap<String, Counts>> {
    let mut statement = conn.prepare(sql).with_context(|| sql.to_owned())?;
    let rows = statement.query_map([], |r| {
        let rows: i64 = r.get(1)?;
        let open: i64 = r.get::<_, Option<i64>>(2)?.unwrap_or(0);
        Ok((
            r.get::<_, String>(0)?,
            Counts {
                rows,
                open,
                closed: rows - open,
                content_bytes: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            },
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// A clone of the copy, removed with its journal files when dropped.
struct Clone(PathBuf);

impl Drop for Clone {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            // A file the check never made is not there to remove.
            let _ = std::fs::remove_file(path);
        }
    }
}

/// FTS5's own `'integrity-check'` result. The command is spelled as an insert,
/// which a read-only connection refuses, and `PRAGMA integrity_check` misses a
/// damaged document-size table that this command finds. So it runs on a clone
/// beside the copy, made and removed here; the copy is never opened to write.
fn fts_check(path: &Path) -> Result<String> {
    let mut clone = path.as_os_str().to_owned();
    clone.push(".fts-check");
    let clone = PathBuf::from(clone);
    if clone.exists() {
        bail!(
            "{} is in the way of the full-text check's clone; remove it first",
            clone.display()
        );
    }
    std::fs::copy(path, &clone).with_context(|| format!("clone {}", path.display()))?;
    let clone = Clone(clone);
    let conn = Connection::open(&clone.0).context("open the clone")?;
    Ok(
        match conn.execute(
            "INSERT INTO nodes_fts(nodes_fts, rank) VALUES ('integrity-check', 1)",
            [],
        ) {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.to_string(),
        },
    )
}

/// Reads the report from the file at `path`, which [`run`] has already judged
/// safe to open.
pub fn read(path: &Path) -> Result<Report> {
    let conn = open(path)?;
    let pragma = |name: &str| -> Result<i64> {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .with_context(|| format!("PRAGMA {name}"))
    };
    let objects = conn
        .prepare("SELECT name, sum(pgsize), sum(payload) FROM dbstat GROUP BY name")?
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<Result<_, _>>()
        .context("dbstat")?;
    let kinds = counts(
        &conn,
        &format!(
            "SELECT kind, count(*), sum({} IS NULL), sum(length(content)) FROM nodes GROUP BY kind",
            end_column(&conn, "nodes")?
        ),
    )?;
    let relations = counts(
        &conn,
        &format!(
            "SELECT relation_kind, count(*), sum({} IS NULL), 0 FROM edges GROUP BY relation_kind",
            end_column(&conn, "edges")?
        ),
    )?;
    let embeddings = if has_table(&conn, "node_embeddings")? {
        let by_kind = counts(
            &conn,
            &format!(
                "SELECT coalesce(n.kind, '(none)'), count(*), sum(e.{} IS NULL), sum(length(e.embedding)) \
                 FROM node_embeddings e \
                 LEFT JOIN (SELECT DISTINCT node_id, kind FROM nodes) n ON n.node_id = e.node_id \
                 GROUP BY 1",
                end_column(&conn, "node_embeddings")?
            ),
        )?;
        let all = by_kind.values().fold(Counts::default(), |a, c| Counts {
            rows: a.rows + c.rows,
            open: a.open + c.open,
            closed: a.closed + c.closed,
            content_bytes: a.content_bytes + c.content_bytes,
        });
        Some(Embeddings { all, by_kind })
    } else {
        None
    };
    let integrity = conn
        .prepare("PRAGMA integrity_check")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()
        .context("integrity_check")?;
    let fts_integrity = if has_table(&conn, "nodes_fts")? {
        Some(fts_check(path)?)
    } else {
        None
    };
    Ok(Report {
        page_size: pragma("page_size")?,
        page_count: pragma("page_count")?,
        freelist_count: pragma("freelist_count")?,
        auto_vacuum: pragma("auto_vacuum")?,
        objects,
        kinds,
        relations,
        embeddings,
        integrity,
        fts_integrity,
    })
}

fn mb(bytes: i64) -> f64 {
    bytes as f64 / 1_000_000.0
}

/// `bytes` names what the last column counts; `None` leaves it out.
fn counts_table(
    f: &mut fmt::Formatter<'_>,
    title: &str,
    bytes: Option<&str>,
    rows: &BTreeMap<String, Counts>,
) -> fmt::Result {
    writeln!(f, "\n{title}")?;
    write!(
        f,
        "  {:<32} {:>10} {:>10} {:>10}",
        "", "rows", "open", "closed"
    )?;
    match bytes {
        Some(label) => writeln!(f, " {label:>12}")?,
        None => writeln!(f)?,
    }
    for (name, c) in rows {
        let name = if name.is_empty() { "(none)" } else { name };
        write!(
            f,
            "  {name:<32} {:>10} {:>10} {:>10}",
            c.rows, c.open, c.closed
        )?;
        match bytes {
            Some(_) => writeln!(f, " {:>12.1}", mb(c.content_bytes))?,
            None => writeln!(f)?,
        }
    }
    Ok(())
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "page_size {}  page_count {}  freelist_count {} ({:.1} MB free)  auto_vacuum {}",
            self.page_size,
            self.page_count,
            self.freelist_count,
            mb(self.freelist_count * self.page_size),
            self.auto_vacuum
        )?;
        writeln!(
            f,
            "\ndbstat, largest first\n  {:<44} {:>10} {:>12}",
            "table or index", "MB", "payload MB"
        )?;
        let mut objects: Vec<_> = self.objects.iter().collect();
        objects.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(b.0)));
        for (name, (pages, payload)) in objects {
            writeln!(
                f,
                "  {name:<44} {:>10.1} {:>12.1}",
                mb(*pages),
                mb(*payload)
            )?;
        }
        counts_table(f, "nodes by kind", Some("content MB"), &self.kinds)?;
        counts_table(f, "edges by relation", None, &self.relations)?;
        match &self.embeddings {
            Some(e) => {
                let mut all = BTreeMap::new();
                all.insert("every vector".to_owned(), e.all);
                counts_table(f, "node_embeddings", Some("vector MB"), &all)?;
                counts_table(
                    f,
                    "node_embeddings by node kind",
                    Some("vector MB"),
                    &e.by_kind,
                )?;
            }
            None => writeln!(f, "\nnode_embeddings: no table")?,
        }
        writeln!(f, "\nPRAGMA integrity_check: {}", self.integrity.join("; "))?;
        match &self.fts_integrity {
            Some(result) => writeln!(f, "FTS5 integrity-check: {result}"),
            None => writeln!(f, "FTS5 integrity-check: no nodes_fts table"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_work::{
        Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph,
        WorkNodeKind,
    };

    const CARDS: i64 = 3;

    /// A board the real writes make: three cards in one column, so its column node
    /// has three versions and two of them closed; on the first card a plain comment
    /// and an addressed one with both receipts. Then three vectors: an open and a
    /// closed one for the first card, and one whose node has no row.
    async fn fixture(dir: &Path) -> PathBuf {
        let path = dir.join("work.db");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).unwrap());
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let work = WorkGraph::open_at(&Utf8PathBuf::try_from(path.clone()).unwrap(), &cascade)
            .await
            .unwrap();
        let writer = Author::new("writer").unwrap();
        let columns = DeclaredColumns::new(["backlog"]).unwrap();
        let mut first = None;
        for i in 0..CARDS {
            let card = work
                .create_card(
                    NewCard {
                        key: format!("card-{i}"),
                        author: writer.clone(),
                        title: format!("Card {i}"),
                        column: "backlog".to_owned(),
                        body: "body".to_owned(),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .unwrap();
            first.get_or_insert(card.id);
        }
        let first = first.unwrap();
        for (key, to) in [("plain", vec![]), ("addressed", vec!["orch".to_owned()])] {
            let comment = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: key.to_owned(),
                        author: writer.clone(),
                        body: "a remark".to_owned(),
                        to: to.clone(),
                    },
                    &[(WorkEdgeKind::On, first.clone())],
                )
                .await
                .unwrap();
            if !to.is_empty() {
                let orch = Author::new("orch").unwrap();
                for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
                    work.record_receipt(&comment.id, &orch, stage)
                        .await
                        .unwrap();
                }
            }
        }
        drop(work);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE node_embeddings (scope_kind TEXT, artifact_id TEXT, branch TEXT, node_id TEXT,
                 facet TEXT, embedding BLOB, snapshot_start INTEGER, snapshot_end INTEGER);",
        )
        .unwrap();
        for (node, end) in [
            (first.as_str(), None),
            (first.as_str(), Some(2)),
            ("no-such-node", None),
        ] {
            conn.execute(
                "INSERT INTO node_embeddings VALUES ('artifact', 'hylla.work', 'main', ?1, 'content', zeroblob(16), 1, ?2)",
                rusqlite::params![node, end],
            )
            .unwrap();
        }
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        drop(conn);
        path
    }

    fn counts(rows: i64, open: i64) -> (i64, i64, i64) {
        (rows, open, rows - open)
    }

    fn shape(c: &Counts) -> (i64, i64, i64) {
        (c.rows, c.open, c.closed)
    }

    #[tokio::test]
    async fn the_report_counts_what_the_fixture_holds() {
        let dir = tempfile::tempdir().unwrap();
        let path = refuse_live(&fixture(dir.path()).await).unwrap();
        let report = read(&path).unwrap();

        let kinds: BTreeMap<&str, _> = report
            .kinds
            .iter()
            .map(|(k, c)| (k.as_str(), shape(c)))
            .collect();
        assert_eq!(
            kinds,
            BTreeMap::from([
                ("work.card", counts(CARDS, CARDS)),
                ("work.column", counts(CARDS, 1)),
                ("work.comment", counts(2, 2)),
                ("work.receipt", counts(2, 2)),
            ])
        );
        assert!(report.kinds.values().all(|c| c.content_bytes > 0));
        let relations: BTreeMap<&str, _> = report
            .relations
            .iter()
            .map(|(k, c)| (k.as_str(), shape(c)))
            .collect();
        assert_eq!(
            relations,
            BTreeMap::from([("on", counts(2, 2)), ("receipt_of", counts(2, 2))])
        );

        let embeddings = report.embeddings.as_ref().expect("the vectors");
        assert_eq!(shape(&embeddings.all), counts(3, 2));
        assert_eq!(embeddings.all.content_bytes, 48);
        let by_kind: BTreeMap<&str, _> = embeddings
            .by_kind
            .iter()
            .map(|(k, c)| (k.as_str(), shape(c)))
            .collect();
        assert_eq!(
            by_kind,
            BTreeMap::from([("(none)", counts(1, 1)), ("work.card", counts(2, 1))])
        );

        // Every page is either one dbstat names or a free one.
        let named: i64 = report.objects.values().map(|(pages, _)| pages).sum();
        assert_eq!(
            named + report.freelist_count * report.page_size,
            report.page_count * report.page_size
        );
        assert!(
            report.objects.contains_key("nodes") && report.objects.contains_key("nodes_fts_data")
        );
        assert_eq!(report.integrity, ["ok"]);
        assert_eq!(report.fts_integrity.as_deref(), Some("ok"));

        let printed = report.to_string();
        for line in [
            "nodes by kind",
            "edges by relation",
            "node_embeddings by node kind",
            "FTS5 integrity-check: ok",
        ] {
            assert!(printed.contains(line), "{line} in\n{printed}");
        }
    }

    /// A copy made before the snapshot window columns were renamed names them
    /// `version_start` and `version_end`; the report reads either shape and
    /// counts the same rows open and closed.
    #[tokio::test]
    async fn the_report_reads_a_copy_in_either_column_shape() {
        let dir = tempfile::tempdir().unwrap();
        let current = fixture(dir.path()).await;
        let older_dir = dir.path().join("older");
        std::fs::create_dir(&older_dir).unwrap();
        let older = older_dir.join("work.db");
        std::fs::copy(&current, &older).unwrap();
        let conn = Connection::open(&older).unwrap();
        for table in ["nodes", "edges", "node_embeddings"] {
            for (new, old) in [
                ("snapshot_start", "version_start"),
                ("snapshot_end", "version_end"),
            ] {
                conn.execute_batch(&format!("ALTER TABLE {table} RENAME COLUMN {new} TO {old}"))
                    .unwrap();
            }
        }
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        drop(conn);

        let mut reports = Vec::new();
        for (shape, path) in [("current", &current), ("older", &older)] {
            let report = read(&refuse_live(path).unwrap())
                .unwrap_or_else(|error| panic!("{shape}: {error:#}"));
            reports.push((shape, report));
        }
        let (_, current) = &reports[0];
        assert_eq!(
            current.kinds["work.column"],
            Counts {
                rows: CARDS,
                open: 1,
                closed: CARDS - 1,
                content_bytes: current.kinds["work.column"].content_bytes,
            },
            "control: the fixture holds closed rows"
        );
        for (shape, report) in &reports[1..] {
            assert_eq!(report.kinds, current.kinds, "{shape}");
            assert_eq!(report.relations, current.relations, "{shape}");
            assert_eq!(report.embeddings, current.embeddings, "{shape}");
        }
    }

    #[tokio::test]
    async fn a_damaged_full_text_index_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path()).await;
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "DELETE FROM nodes_fts_docsize WHERE id = (SELECT max(id) FROM nodes_fts_docsize)",
            [],
        )
        .unwrap();
        drop(conn);
        let report = read(&refuse_live(&path).unwrap()).unwrap();
        // The file's own check does not look at this table; FTS5's does.
        assert_eq!(report.integrity, ["ok"]);
        let fts = report.fts_integrity.expect("the index is checked");
        assert!(fts.contains("malformed"), "the damage is seen: {fts}");
    }

    #[tokio::test]
    async fn the_report_reads_a_copy_and_never_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path()).await;
        let before = std::fs::read(&path).unwrap();
        read(&refuse_live(&path).unwrap()).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "the file is unchanged"
        );
        let mut wal = path.clone().into_os_string();
        wal.push("-wal");
        assert!(
            std::fs::metadata(&wal).map_or(true, |m| m.len() == 0),
            "no write-ahead log was written"
        );
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert!(
            names.iter().all(|n| !n.contains(".fts-check")),
            "the full-text check's clone is gone: {names:?}"
        );
    }

    #[tokio::test]
    async fn the_live_folders_and_a_pending_log_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path()).await;
        for folder in [
            hylla_config::HYLLA_APP_ID.to_owned(),
            format!("{}-dev", hylla_config::HYLLA_APP_ID),
            BACKUPS_FOLDER.to_owned(),
        ] {
            let inside = dir.path().join(&folder).join("nested");
            std::fs::create_dir_all(&inside).unwrap();
            let copy = inside.join("work.db");
            std::fs::copy(&path, &copy).unwrap();
            let refused = refuse_live(&copy).unwrap_err().to_string();
            assert!(
                refused.contains("data or backups folder"),
                "{folder}: {refused}"
            );
            // A link from elsewhere names the same file, so it is refused too.
            let link = dir.path().join(format!("link-{folder}.db"));
            std::os::unix::fs::symlink(&copy, &link).unwrap();
            assert!(refuse_live(&link).is_err(), "{folder} through a link");
        }
        // A folder that only shares the start of the backups name is a copy's home.
        let near = dir.path().join(format!("{BACKUPS_FOLDER}-old"));
        std::fs::create_dir_all(&near).unwrap();
        std::fs::copy(&path, near.join("work.db")).unwrap();
        refuse_live(&near.join("work.db")).unwrap();

        let mut wal = path.clone().into_os_string();
        wal.push("-wal");
        std::fs::write(&wal, b"pending").unwrap();
        let refused = refuse_live(&path).unwrap_err().to_string();
        assert!(refused.contains("write-ahead log"), "{refused}");

        assert!(refuse_live(&dir.path().join("missing.db")).is_err());
    }

    #[test]
    fn a_path_with_uri_characters_names_the_file() {
        assert_eq!(
            uri(Path::new("/a b/c?d#e%f.db")),
            "file:/a b/c%3fd%23e%25f.db?mode=ro&immutable=1"
        );
    }
}
