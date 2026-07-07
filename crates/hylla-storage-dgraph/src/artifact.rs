//! Artifact bookkeeping CRUD over DGraph — the `HyllaArtifact` type.
//!
//! Mirrors `hylla-storage-turso::artifact` one-for-one (see that module's
//! doc comment): `get_artifact` returns the typed
//! [`DgraphError::ArtifactNotFound`] rather than a zero-value `ArtifactMeta`.
//! `upsert_artifact` is the one operation here that performs a real
//! query-then-mutate CAS (find the existing uid by identity, or insert a new
//! blank node) and so is wrapped in [`crate::apply::retry_aborted`] the same
//! way `apply` is — a concurrent upsert of the same artifact can hit the
//! same `@upsert`-index abort `apply` does.

use hylla_model::{ArtifactRef, Version};
use hylla_storage::ArtifactMeta;
use serde::Deserialize;

use crate::DgraphStorage;
use crate::apply::{DgraphError, retry_aborted};
use crate::pb::Mutation;
use crate::schema::{artifact_identity, dql_string_literal};

#[derive(Debug, Deserialize)]
struct ArtifactRow {
    uid: String,
    #[serde(rename = "hylla.display_name")]
    display_name: String,
    #[serde(rename = "hylla.latest_version")]
    latest_version: i64,
}

#[derive(Debug, Deserialize, Default)]
struct ArtifactRowsResponse {
    #[serde(default)]
    q: Vec<ArtifactRow>,
}

/// Parses `json` the same permissive way `apply`'s query responses are
/// parsed — an empty body means "matched nothing", never a parse failure.
fn parse_artifact_json(json: &[u8]) -> Result<ArtifactRowsResponse, DgraphError> {
    if json.is_empty() {
        return Ok(ArtifactRowsResponse::default());
    }
    serde_json::from_slice(json).map_err(DgraphError::from)
}

fn find_by_identity_query(identity: &str) -> String {
    format!(
        "{{ q(func: eq(hylla.identity, {id})) {{ uid hylla.display_name hylla.latest_version }} }}",
        id = dql_string_literal(identity),
    )
}

impl DgraphStorage {
    /// Inserts or updates the bookkeeping row for `r` — a real query-then-
    /// mutate CAS (find the existing uid by identity, update it in place; or
    /// insert a brand-new blank node), retried against a fresh transaction
    /// on abort like [`crate::apply`]'s upserts.
    ///
    /// # Errors
    /// Propagates [`DgraphError::Client`]/[`DgraphError::Json`] on a
    /// transport or (de)serialization failure.
    pub async fn upsert_artifact(
        &self,
        r: &ArtifactRef,
        m: &ArtifactMeta,
    ) -> Result<(), DgraphError> {
        let identity = artifact_identity(r);
        retry_aborted(5, || self.upsert_artifact_once(&identity, r, m)).await
    }

    async fn upsert_artifact_once(
        &self,
        identity: &str,
        r: &ArtifactRef,
        m: &ArtifactMeta,
    ) -> Result<(), DgraphError> {
        let mut client = self.client.clone();

        let resp = client
            .query_in_txn(find_by_identity_query(identity), 0)
            .await
            .map_err(crate::apply::map_client_err)?;
        let start_ts = resp.txn.as_ref().map(|t| t.start_ts).unwrap_or_default();
        let parsed = parse_artifact_json(&resp.json)?;

        let mut nquads = String::new();
        let subject = match parsed.q.first() {
            Some(row) => format!("<{}>", row.uid),
            None => {
                nquads.push_str(&format!(
                    "_:newartifact <hylla.identity> {} .\n",
                    dql_string_literal(identity)
                ));
                nquads.push_str(&format!(
                    "_:newartifact <hylla.artifact_id> {} .\n",
                    dql_string_literal(r.artifact_id.as_str())
                ));
                nquads.push_str(&format!(
                    "_:newartifact <hylla.branch> {} .\n",
                    dql_string_literal(r.branch.as_str())
                ));
                nquads.push_str("_:newartifact <dgraph.type> \"HyllaArtifact\" .\n");
                "_:newartifact".to_string()
            }
        };
        nquads.push_str(&format!(
            "{subject} <hylla.display_name> {} .\n",
            dql_string_literal(m.display_name.as_str())
        ));
        nquads.push_str(&format!(
            "{subject} <hylla.latest_version> \"{}\"^^<xs:int> .\n",
            m.latest_version.value()
        ));

        let committed = client
            .mutate(
                Mutation {
                    set_nquads: nquads.into_bytes(),
                    commit_now: true,
                    ..Default::default()
                },
                start_ts,
                true,
            )
            .await
            .map_err(crate::apply::map_client_err)?;

        if committed.txn.is_some_and(|t| t.aborted) {
            return Err(DgraphError::Aborted);
        }
        Ok(())
    }

    /// Reads the bookkeeping row for `r`.
    ///
    /// # Errors
    /// Returns [`DgraphError::ArtifactNotFound`] if no row exists for `r`.
    pub async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, DgraphError> {
        let identity = artifact_identity(r);
        let mut client = self.client.clone();
        let resp = client
            .query(find_by_identity_query(&identity))
            .await
            .map_err(crate::apply::map_client_err)?;
        let parsed = parse_artifact_json(&resp.json)?;

        match parsed.q.into_iter().next() {
            Some(row) => Ok(ArtifactMeta {
                display_name: row.display_name,
                latest_version: Version::new(row.latest_version),
            }),
            None => Err(DgraphError::ArtifactNotFound(r.clone())),
        }
    }

    /// Deletes the bookkeeping row for `r`, if any — idempotent, matching
    /// `hylla-storage-turso::artifact::delete_artifact`'s semantics.
    ///
    /// # Errors
    /// Propagates [`DgraphError::Client`] on a transport failure.
    pub async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), DgraphError> {
        let identity = artifact_identity(r);
        let mut client = self.client.clone();
        let resp = client
            .query(find_by_identity_query(&identity))
            .await
            .map_err(crate::apply::map_client_err)?;
        let parsed = parse_artifact_json(&resp.json)?;

        let Some(row) = parsed.q.into_iter().next() else {
            return Ok(());
        };

        // `<uid> * * .` deletes every predicate/type for that subject —
        // DGraph's whole-node delete form.
        let del_nquads = format!("<{}> * * .\n", row.uid);
        client
            .mutate(
                Mutation {
                    del_nquads: del_nquads.into_bytes(),
                    ..Default::default()
                },
                0,
                true,
            )
            .await
            .map_err(crate::apply::map_client_err)?;
        Ok(())
    }

    /// Lists every tracked artifact with its metadata in one call.
    ///
    /// # Errors
    /// Propagates [`DgraphError::Client`]/[`DgraphError::Json`] on a
    /// transport or parse failure, or [`DgraphError::CorruptRow`] if a
    /// stored row's `(artifact_id, branch)` can no longer construct a valid
    /// [`ArtifactRef`].
    pub async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, DgraphError> {
        let mut client = self.client.clone();
        let resp = client
            .query(
                "{ q(func: type(HyllaArtifact)) { hylla.artifact_id hylla.branch hylla.display_name hylla.latest_version } }",
            )
            .await
            .map_err(crate::apply::map_client_err)?;

        #[derive(Debug, Deserialize)]
        struct FullArtifactRow {
            #[serde(rename = "hylla.artifact_id")]
            artifact_id: String,
            #[serde(rename = "hylla.branch")]
            branch: String,
            #[serde(rename = "hylla.display_name")]
            display_name: String,
            #[serde(rename = "hylla.latest_version")]
            latest_version: i64,
        }
        #[derive(Debug, Deserialize, Default)]
        struct FullArtifactRowsResponse {
            #[serde(default)]
            q: Vec<FullArtifactRow>,
        }

        let parsed: FullArtifactRowsResponse = if resp.json.is_empty() {
            FullArtifactRowsResponse::default()
        } else {
            serde_json::from_slice(&resp.json)?
        };

        let mut out = Vec::with_capacity(parsed.q.len());
        for row in parsed.q {
            let r = ArtifactRef::new(row.artifact_id, row.branch)
                .map_err(|e| DgraphError::CorruptRow(e.to_string()))?;
            out.push((
                r,
                ArtifactMeta {
                    display_name: row.display_name,
                    latest_version: Version::new(row.latest_version),
                },
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_by_identity_query_embeds_the_escaped_identity() {
        let q = find_by_identity_query("github.com/me/foo|main");
        assert!(q.contains("eq(hylla.identity, \"github.com/me/foo|main\")"));
    }

    #[test]
    fn parse_artifact_json_treats_empty_body_as_no_match() {
        let parsed = parse_artifact_json(b"").unwrap();
        assert!(parsed.q.is_empty());
    }

    #[test]
    fn parse_artifact_json_parses_a_well_formed_row() {
        let json = br#"{"q":[{"uid":"0x1","hylla.display_name":"foo","hylla.latest_version":3}]}"#;
        let parsed = parse_artifact_json(json).unwrap();
        assert_eq!(parsed.q.len(), 1);
        assert_eq!(parsed.q[0].display_name, "foo");
        assert_eq!(parsed.q[0].latest_version, 3);
    }
}
