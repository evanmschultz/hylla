//! Unstarted graph registrations need a declared lifetime when an acknowledgement is lost.

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};
use serde::{Deserialize, Serialize};

/// The editable graph registration policy.
pub const GRAPH_READS_KEY: &str = "graph_reads";

/// A lease applies only before admission starts, never to a running read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphReads {
    /// Milliseconds before an unstarted registration is released.
    pub registration_lease_ms: u64,
    /// Maximum unresolved IPC registration attempts for one logical request.
    pub registration_max_inflight: u32,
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
        seed_set(self.conn(), "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO NOTHING",
            vec![SeedRow { key: GRAPH_READS_KEY.into(), params: vec![
                crate::db::Value::Text(GRAPH_READS_KEY.into()),
                crate::db::Value::Text(serde_json::to_string(&declared)?),
                crate::db::Value::Text(now.clone()),
            ] }], &now).await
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
        };
        db.graph_reads_set(&edited).await.expect("edit");
        db.seed_default_graph_reads().await.expect("reseed");
        assert_eq!(db.graph_reads().await.expect("read"), edited);
        assert!(
            db.graph_reads_set(&GraphReads {
                registration_lease_ms: 0,
                registration_max_inflight: 2
            })
            .await
            .is_err()
        );
        assert!(
            db.graph_reads_set(&GraphReads {
                registration_lease_ms: 17,
                registration_max_inflight: 0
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
