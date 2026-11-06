//! Disposable generated measurements, never graph-valid product acceptance.
//! Each ignored test needs its own external 90-second bound. Deltas are conditional
//! on this synthetic batch, nonadditive, and not causal claims without execution.

use super::{PreparationDeadline, Scale, seed, validate_population};
use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{WorkGraph, WorkLimits};

#[derive(Clone, Copy, Debug)]
pub enum Arm {
    Baseline,
    NonFtsTriggers,
    FtsTriggers,
    SecondaryIndexes,
}

const FTS: [&str; 3] = ["nodes_fts_ad", "nodes_fts_ai", "nodes_fts_au"];
const NON_FTS: [&str; 13] = [
    "edges_snapshot_ai",
    "edges_snapshot_au",
    "nodes_snapshot_ai",
    "nodes_snapshot_au",
    "work_addressed_nodes_DELETE",
    "work_addressed_nodes_INSERT",
    "work_addressed_nodes_UPDATE",
    "work_receipt_edges_DELETE",
    "work_receipt_edges_INSERT",
    "work_receipt_edges_UPDATE",
    "work_receipt_nodes_DELETE",
    "work_receipt_nodes_INSERT",
    "work_receipt_nodes_UPDATE",
];
const INDEXES: [&str; 19] = [
    "idx_edges_closed",
    "idx_edges_high_water",
    "idx_edges_into",
    "idx_edges_open_by_to",
    "idx_edges_opened",
    "idx_nodes_closed",
    "idx_nodes_enrichment_status",
    "idx_nodes_high_water",
    "idx_nodes_open",
    "idx_nodes_open_by_file",
    "idx_nodes_opened",
    "idx_nodes_review_due",
    "idx_work_addressed_recipient",
    "idx_work_answers_into",
    "idx_work_card_live",
    "idx_work_card_open_place",
    "idx_work_on_into",
    "idx_work_receipt_recipient",
    "idx_work_requests",
];

/// No path-taking constructor exists: ownership is minted before adapter creation.
/// The private path cannot name a user DB, a backup, or a prepared seed.
pub(super) struct GeneratedOnly {
    dir: tempfile::TempDir,
    path: Utf8PathBuf,
    arm: Arm,
}

impl GeneratedOnly {
    fn new(arm: Arm) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("hylla-generated-ablation-")
            .tempdir()
            .expect("fresh generated-only directory");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("generated-only.db"))
            .expect("utf8 generated path");
        assert!(!path.exists(), "owned database must be new");
        Self { dir, path, arm }
    }

    fn connection(&self) -> rusqlite::Connection {
        assert_eq!(self.path.as_std_path().parent(), Some(self.dir.path()));
        let metadata = std::fs::symlink_metadata(&self.path).expect("generated file");
        assert!(metadata.is_file() && !metadata.file_type().is_symlink());
        assert_eq!(
            std::fs::canonicalize(&self.path).expect("canonical generated file"),
            self.dir
                .path()
                .canonicalize()
                .expect("canonical owned directory")
                .join("generated-only.db")
        );
        rusqlite::Connection::open_with_flags(
            &self.path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .expect("existing owned file only")
    }

    pub(super) fn remove_group(&self) {
        let mut connection = self.connection();
        let tx = connection.transaction().expect("owned schema transaction");
        let triggers: Vec<(String, String)> = tx.prepare(
            "SELECT name,tbl_name FROM sqlite_schema WHERE type='trigger' AND tbl_name IN ('nodes','edges') ORDER BY name"
        ).expect("trigger inventory").query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("trigger rows").collect::<rusqlite::Result<_>>().expect("all triggers");
        let mut expected: Vec<_> = NON_FTS
            .iter()
            .chain(FTS.iter())
            .map(|name| (*name).to_owned())
            .collect();
        expected.sort();
        assert_eq!(
            triggers
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>(),
            expected,
            "schema drift refuses ablation before any drop"
        );
        let node_total = triggers
            .iter()
            .filter(|(_, table)| table == "nodes")
            .count();
        let node_fts = triggers
            .iter()
            .filter(|(name, table)| table == "nodes" && FTS.contains(&name.as_str()))
            .count();
        assert_eq!((node_total, node_fts), (11, 3));
        let indexes: Vec<String> = tx.prepare(
            "SELECT s.name FROM sqlite_schema s JOIN pragma_index_list(s.tbl_name) p ON p.name=s.name WHERE s.type='index' AND s.tbl_name IN ('nodes','edges','work_receipt_routes','work_addressed_routes') AND p.origin='c' AND p.\"unique\"=0 ORDER BY s.name"
        ).expect("secondary inventory").query_map([], |row| row.get(0))
            .expect("secondary rows").collect::<rusqlite::Result<_>>().expect("all indexes");
        assert_eq!(
            indexes,
            INDEXES.map(str::to_owned),
            "index drift refuses ablation"
        );
        let selected: &[&str] = match self.arm {
            Arm::Baseline => &[],
            Arm::NonFtsTriggers => &NON_FTS,
            Arm::FtsTriggers => &FTS,
            Arm::SecondaryIndexes => &INDEXES,
        };
        let kind = if matches!(self.arm, Arm::SecondaryIndexes) {
            "INDEX"
        } else {
            "TRIGGER"
        };
        for name in selected {
            // Only exact literal inventory members reach SQL; no user identifier.
            tx.execute_batch(&format!("DROP {kind} \"{name}\";"))
                .expect("drop exact owned measurement object");
        }
        tx.commit().expect("commit owned measurement schema");
        connection
            .close()
            .expect("close schema connection before output");
        eprintln!(
            "BOARD_ABLATION arm={:?} nodes_non_fts_triggers={} nodes_fts_triggers={} edges_non_fts_triggers={} secondary_indexes={} removed={} pk_unique_retained=true product_acceptance=false",
            self.arm,
            node_total - node_fts,
            node_fts,
            triggers.len() - node_total,
            indexes.len(),
            selected.len()
        );
    }
}

pub async fn measure(arm: Arm) {
    let deadline = PreparationDeadline::new(90);
    let owned = GeneratedOnly::new(arm);
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let work = WorkGraph::open_at(&owned.path, &cascade)
        .await
        .expect("fresh real adapter");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    deadline.phase("opened generated ablation");
    let population = Scale::Base.population();
    seed(&work, &limits, population, &deadline, Some(&owned)).await;
    deadline.phase("generated base applied");
    // Raw logical counts remain meaningful; removed triggers make projection/FTS
    // invariants unsuitable as product acceptance, even if a read happens to pass.
    validate_population(&owned.path, population);
    let connection = owned.connection();
    let (nodes, edges): (i64, i64) = connection
        .query_row(
            "SELECT (SELECT count(*) FROM nodes),(SELECT count(*) FROM edges)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("physical row counts");
    let nodes = u64::try_from(nodes).expect("physical node count must be nonnegative");
    let edges = u64::try_from(edges).expect("physical edge count must be nonnegative");
    connection
        .close()
        .expect("close count connection before output");
    eprintln!(
        "BOARD_ABLATION arm={arm:?} nodes={nodes} edges={edges} cards={} questions={} answers={} comments={} receipts={} product_acceptance=false conditional_nonadditive=true",
        population.cards,
        population.questions,
        population.answers,
        population.comments,
        population.receipts
    );
    deadline.phase("verified raw generated population");
    drop(work);
    drop(owned);
}
