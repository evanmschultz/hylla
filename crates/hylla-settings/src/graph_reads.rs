//! Unstarted graph registrations need a declared lifetime when an acknowledgement is lost.

use crate::db::{Query, TransactionBehavior};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::seed::{SeedRow, seed_set};
use crate::{SealDriverError, SettingsDb, SettingsError, util};
use serde::{Deserialize, Serialize};

/// The editable graph registration policy.
pub const GRAPH_READS_KEY: &str = "graph_reads";

/// A whole-corpus declaration is explicit because it is not memory bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphWindowSize {
    WholeCorpus,
    Nodes(std::num::NonZeroU32),
}

/// A lease applies only before admission starts, never to a running read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphReads {
    /// Milliseconds before an unstarted registration is released.
    pub registration_lease_ms: u64,
    /// Maximum unresolved IPC registration attempts for one logical request.
    pub registration_max_inflight: u32,
    /// Node selection size; never inferred from a rendering or transport limit.
    pub window_size: GraphWindowSize,
    /// Edges travel in separate pages without reducing node selection.
    pub edge_page_size: std::num::NonZeroU32,
}

impl GraphReads {
    /// Refuses a zero or unrepresentable deadline before anything is stored.
    pub fn lease(&self) -> Result<std::time::Duration, SettingsError> {
        if self.registration_max_inflight == 0 {
            return Err(SettingsError::InvalidGraphReads {
                reason: "graph_reads.registration_max_inflight must be positive",
            });
        }
        let lease = std::time::Duration::from_millis(self.registration_lease_ms);
        if self.registration_lease_ms == 0 || std::time::Instant::now().checked_add(lease).is_none()
        {
            return Err(SettingsError::InvalidGraphReads {
                reason: "graph_reads.registration_lease_ms must be positive and fit a monotonic deadline",
            });
        }
        Ok(lease)
    }
}

impl SettingsDb {
    /// Seeds once, preserving a user's edit or removal.
    pub async fn seed_default_graph_reads(&self) -> Result<usize, SettingsError> {
        let declared: GraphReads = serde_json::from_str(include_str!("../seed/graph_reads.json"))?;
        declared.lease()?;
        let now = util::now_rfc3339()?;
        let seeded = seed_set(self.conn(), "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO NOTHING",
            vec![SeedRow { key: GRAPH_READS_KEY.into(), params: vec![
                crate::db::Value::Text(GRAPH_READS_KEY.into()),
                crate::db::Value::Text(serde_json::to_string(&declared)?),
                crate::db::Value::Text(now.clone()),
            ] }], &now).await?;
        self.migrate_graph_reads().await?;
        Ok(seeded)
    }

    async fn migrate_graph_reads(&self) -> Result<(), SettingsError> {
        let shipped: GraphReads = serde_json::from_str(include_str!("../seed/graph_reads.json"))?;
        shipped.lease()?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let mut rows = tx
                    .query("SELECT value FROM settings WHERE key=?1", [GRAPH_READS_KEY])
                    .seal()?;
                if let Some(row) = rows.next() {
                    let raw: String = row.get(0).seal()?;
                    let mut value: serde_json::Value = serde_json::from_str(&raw)?;
                    let object = value.as_object_mut().ok_or_else(|| {
                        SettingsError::CorruptRow("graph_reads must be an object".into())
                    })?;
                    let legacy = match object.len() {
                        2 => {
                            object.contains_key("registration_lease_ms")
                                && object.contains_key("registration_max_inflight")
                        }
                        3 => {
                            object.contains_key("registration_lease_ms")
                                && object.contains_key("registration_max_inflight")
                                && object.contains_key("window_size")
                        }
                        _ => false,
                    };
                    if legacy {
                        if !object.contains_key("window_size") {
                            object.insert(
                                "window_size".into(),
                                serde_json::to_value(shipped.window_size)?,
                            );
                        }
                        object.insert(
                            "edge_page_size".into(),
                            serde_json::to_value(shipped.edge_page_size)?,
                        );
                    }
                    let parsed: GraphReads =
                        serde_json::from_value(value.clone()).map_err(|error| {
                            SettingsError::CorruptRow(format!("graph_reads: {error}"))
                        })?;
                    parsed.lease()?;
                    if legacy {
                        tx.execute(
                            "UPDATE settings SET value=?1, updated_at=?2 WHERE key=?3",
                            [
                                serde_json::to_string(&value)?,
                                now,
                                GRAPH_READS_KEY.to_owned(),
                            ],
                        )
                        .seal()?;
                    }
                }
                commit_with_lock_retry(tx)
            })
            .await
    }

    /// A missing or corrupt declaration cannot supply a guessed lease.
    pub async fn graph_reads(&self) -> Result<GraphReads, SettingsError> {
        let entry = self
            .setting_get(GRAPH_READS_KEY)
            .await?
            .ok_or(SettingsError::Undeclared {
                key: GRAPH_READS_KEY,
                what: "graph registrations cannot resolve their lease",
            })?;
        let corrupt = |error: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{GRAPH_READS_KEY}`: {error}"))
        };
        let declared: GraphReads = serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        declared.lease().map_err(|e| corrupt(&e))?;
        Ok(declared)
    }

    /// Invalid declarations leave the previous row intact.
    pub async fn graph_reads_set(&self, declared: &GraphReads) -> Result<(), SettingsError> {
        declared.lease()?;
        self.setting_set(GRAPH_READS_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn graph_reads_migrates_only_exact_legacy_shapes_and_preserves_edits() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for old in [
            serde_json::json!({"registration_lease_ms":17,"registration_max_inflight":3}),
            serde_json::json!({"registration_lease_ms":17,"registration_max_inflight":3,"window_size":{"nodes":7}}),
        ] {
            db.setting_set(GRAPH_READS_KEY, &old)
                .await
                .expect("old declaration");
            db.seed_default_graph_reads().await.expect("migrate");
            let migrated = db.graph_reads().await.expect("read migrated");
            assert_eq!(migrated.registration_lease_ms, 17);
            assert_eq!(migrated.registration_max_inflight, 3);
            assert_eq!(migrated.edge_page_size.get(), 2000);
            if old.get("window_size").is_some() {
                assert_eq!(
                    migrated.window_size,
                    GraphWindowSize::Nodes(std::num::NonZeroU32::new(7).expect("size"))
                );
            } else {
                assert_eq!(migrated.window_size, GraphWindowSize::WholeCorpus);
            }
        }
        for invalid in [
            serde_json::json!({"registration_lease_ms":0,"registration_max_inflight":3}),
            serde_json::json!({"registration_lease_ms":17,"registration_max_inflight":3,"typo":1}),
            serde_json::json!({"registration_lease_ms":17,"registration_max_inflight":3,"window_size":"whole_corpus","edge_page_size":0}),
        ] {
            db.setting_set(GRAPH_READS_KEY, &invalid)
                .await
                .expect("invalid stored declaration");
            assert!(db.seed_default_graph_reads().await.is_err());
            assert_eq!(
                db.setting_get(GRAPH_READS_KEY)
                    .await
                    .expect("read")
                    .expect("exists")
                    .value,
                invalid
            );
        }
    }

    #[tokio::test]
    async fn graph_reads_seed_edit_missing_and_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.graph_reads().await,
            Err(SettingsError::Undeclared { .. })
        ));
        assert_eq!(db.seed_default_graph_reads().await.expect("seed"), 1);
        assert_eq!(
            db.graph_reads().await.expect("read").registration_lease_ms,
            30000
        );
        assert_eq!(
            db.graph_reads()
                .await
                .expect("read")
                .registration_max_inflight,
            2
        );
        let edited = GraphReads {
            registration_lease_ms: 17,
            registration_max_inflight: 3,
            window_size: GraphWindowSize::WholeCorpus,
            edge_page_size: std::num::NonZeroU32::new(2000).expect("edge page"),
        };
        db.graph_reads_set(&edited).await.expect("edit");
        db.seed_default_graph_reads().await.expect("reseed");
        assert_eq!(db.graph_reads().await.expect("read"), edited);
        assert!(
            db.graph_reads_set(&GraphReads {
                registration_lease_ms: 0,
                registration_max_inflight: 2,
                window_size: GraphWindowSize::WholeCorpus,
                edge_page_size: std::num::NonZeroU32::new(2000).expect("edge page"),
            })
            .await
            .is_err()
        );
        assert!(
            db.graph_reads_set(&GraphReads {
                registration_lease_ms: 17,
                registration_max_inflight: 0,
                window_size: GraphWindowSize::WholeCorpus,
                edge_page_size: std::num::NonZeroU32::new(2000).expect("edge page"),
            })
            .await
            .is_err()
        );
        for invalid in [
            serde_json::json!({"registration_lease_ms": 17}),
            serde_json::json!({"registration_lease_ms": 17, "registration_max_inflight": -1}),
            serde_json::json!({"registration_lease_ms": 17, "registration_max_inflight": 1.5}),
        ] {
            assert!(serde_json::from_value::<GraphReads>(invalid).is_err());
        }
        assert_eq!(db.graph_reads().await.expect("unchanged"), edited);
        db.setting_set(
            GRAPH_READS_KEY,
            &serde_json::json!({"registration_lease_ms": "bad"}),
        )
        .await
        .expect("corrupt");
        assert!(matches!(
            db.graph_reads().await,
            Err(SettingsError::CorruptRow(_))
        ));
        db.setting_delete(GRAPH_READS_KEY).await.expect("delete");
        db.seed_default_graph_reads().await.expect("reseed removal");
        assert!(matches!(
            db.graph_reads().await,
            Err(SettingsError::Undeclared { .. })
        ));
    }
}
