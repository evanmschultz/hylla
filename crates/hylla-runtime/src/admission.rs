//! Root admission: mint the capability a run carries, and record its lineage.
//!
//! [`capability_hash`] is the ONE digest mint and admit share. [`mint_root_admission`] builds a
//! [`MintedCapability`] with no store and no clock; [`mint_and_record_root`] persists the lineage
//! row first, so a live capability is always attributable. [`mint_resume_child`] mints the CHILD a
//! developer's resume is attributed to, descending from the run's own admission.
//!
//! NOT BUILT HERE, and nothing on this path substitutes for it: the pre-run authority gate —
//! declared-policy load, trust check, refusal when a declared guarantee is unenforceable on the
//! target adapter. Minting a capability decides nothing about whether a run may proceed.

use hylla_audit::{AdmissionLineage, AdmissionRecord, AuditDb, AuditError};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The ONE capability-hash definition: SHA-256, lowercase hex, 64 chars.
///
/// Mint and admit both read THIS. A second definition desynchronises producer from verifier —
/// a token that mints fine and never admits.
///
/// Unforgeability rests on the TOOL ALLOWLIST (DL-186), not on this digest. The hash names a
/// capability; it does not gate one. A reader who assumes the boundary lives here will build
/// an authority check that a caller supplying its own preimage walks straight through.
pub fn capability_hash(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A root admission plus the ONE copy of its capability token.
///
/// The token is returned and never stored: [`AdmissionRecord::capability_hash`] holds only the
/// digest, so a lineage dump is not a credential dump. A caller that drops this token cannot
/// recover it — re-mint instead.
pub struct MintedCapability {
    /// Bearer token handed to the child. Distinct from `record.workflow_run_id`: the run id is
    /// a public join key and would be a guessable credential.
    pub token: String,
    /// The lineage row, ready for `AuditDb::record_admission`.
    pub record: AdmissionRecord,
}

/// Mint a ROOT admission — no parent, depth 0, lineage root = its own run id.
///
/// PURE: no clock, no store, no ambient randomness beyond the token draw, so the record's shape
/// is checkable without a database. Persisting is the caller's.
///
/// **Capabilities are REUSABLE as shipped: nothing here marks one consumed.** A caller needing
/// single-use must add that itself.
///
/// The graph scope is REQUIRED, never inferred: a capability minted without one is a capability
/// an admit-time comparison can never narrow.
pub fn mint_root_admission(
    workflow_run_id: &str,
    definition_id: &str,
    artifact_id: &str,
    branch: &str,
    snapshot: i64,
    created_ms: i64,
) -> MintedCapability {
    let token = Uuid::new_v4().to_string();
    let ancestry = serde_json::to_string(&[definition_id])
        .expect("a Vec<&str> is always representable as JSON");
    MintedCapability {
        record: AdmissionRecord {
            workflow_run_id: workflow_run_id.to_string(),
            root_workflow_run_id: workflow_run_id.to_string(),
            parent_workflow_run_id: None,
            parent_agent_run_id: None,
            depth: 0,
            definition_ancestry: ancestry,
            capability_hash: capability_hash(token.as_bytes()),
            created_ms,
            artifact_id: artifact_id.to_string(),
            branch: branch.to_string(),
            snapshot,
        },
        token,
    }
}

/// Mint a root capability and durably record its LINEAGE — the token stays in the return value.
///
/// The store never sees the secret: only [`AdmissionRecord::capability_hash`] crosses the
/// boundary, so audit.db is not a credential store and a lineage dump costs nothing.
///
/// Persist-then-hand-out is the ORDER that matters: a child holding a capability whose admission
/// never committed would run unattributable.
///
/// # Errors
/// [`AuditError::RunAlreadyExists`] when `workflow_run_id` is already admitted — the durable row
/// is left untouched and NO capability is issued; [`AuditError::EmptyAdmissionScope`] on a blank
/// `artifact_id` or `branch`, refused before any write; backend failures otherwise.
pub async fn mint_and_record_root(
    audit: &AuditDb,
    workflow_run_id: &str,
    definition_id: &str,
    artifact_id: &str,
    branch: &str,
    snapshot: i64,
    created_ms: i64,
) -> Result<MintedCapability, AuditError> {
    let minted = mint_root_admission(
        workflow_run_id,
        definition_id,
        artifact_id,
        branch,
        snapshot,
        created_ms,
    );
    audit.record_admission(&minted.record).await?;
    Ok(minted)
}

/// Typed refusal of a presented capability.
///
/// Refusal is an ERROR, never a falsy value: a bearer token nobody minted must not be
/// distinguishable from a minted one by anything as easy to drop as an `Option`.
///
/// NO variant carries the presented token. The token is a live credential, and an error type
/// travels into logs, spans and `Debug` dumps that a lineage row deliberately never reaches.
#[derive(Debug, thiserror::Error)]
pub enum AdmissionError {
    /// Nothing binds the presented capability. The refusal names no identity because there is
    /// none to name — and the presented token is a secret, not a diagnostic.
    #[error("the presented capability has no admission")]
    NotAdmitted,
    /// Two or more admissions bind one digest. Arbitrarily picking one would grant whichever
    /// scope sorted first, so collision is a refusal and the caller gets the identities to
    /// disambiguate with.
    #[error("the presented capability binds {workflow_run_ids:?}: lineage is ambiguous")]
    AmbiguousLineage {
        /// Every colliding `workflow_run_id`, as `audit.db` ordered them.
        workflow_run_ids: Vec<String>,
    },
    /// The lineage is real but was minted for a different scope. Names the COLUMN that
    /// disagreed and NEITHER value: an artifact id, a branch name or the snapshot a grant is
    /// pinned to is user content, and an error travels into logs and `Debug` dumps where that
    /// content does not belong.
    #[error("the presented capability was minted for a different {column}")]
    ScopeMismatch {
        /// The disagreeing scope column. Every construction site passes a literal and no path
        /// assigns a runtime value — an OBSERVED property, not a type guarantee: `String::leak`
        /// hands back `&'static str`, so the bound forbids nothing. The bound is kept anyway: it
        /// states the intent and makes an accidental echo awkward to write.
        column: &'static str,
    },
    /// The lineage is real and its scope agrees, but the capability was minted to run a
    /// DIFFERENT definition. Without this a token minted for a read-only report runs a
    /// GDD-writing definition at the very same scope.
    ///
    /// Carries the REQUESTED id and nothing else: that id came from the caller, so echoing it
    /// tells the caller only what it already said. The stored ancestry is row content, and this
    /// refusal reads none of it — though the echoed request may itself be a byte-fragment of that
    /// column, since a request that is a PREFIX of a granted id comes back verbatim.
    #[error("the presented capability was not minted for {requested_definition_id}")]
    DefinitionNotInAncestry {
        /// The definition the CALLER asked to run, and the single value this refusal renders —
        /// the variant declares no other field and attaches no source — so it names nothing the
        /// caller did not itself supply. A request that is a PREFIX of a granted id is echoed
        /// too: a byte-fragment of the stored column, and still the caller's own words.
        requested_definition_id: String,
    },
    /// The stored ancestry is well-formed JSON — the column's `json_valid` CHECK admits that
    /// much — but not an array of definition ids, so membership cannot be decided over it and
    /// the capability grants nothing.
    ///
    /// Names the COLUMN and DROPS the decode error. `serde_json` interpolates the offending value
    /// for a scalar type mismatch, so forwarding it as a `#[source]` would carry stored row
    /// content into every log, span and `Debug` dump this refusal reaches. A shape mismatch such
    /// as a map names the type instead, which is why the leak guard's fixture carries a scalar.
    #[error("the admitted {column} is not a JSON array of definition ids")]
    AncestryNotDecodable {
        /// The column that failed to decode. Naming the primary key instead would report a
        /// cause that is not the real one.
        ///
        /// Every construction site passes a literal — an OBSERVED property, not a type
        /// guarantee: `String::leak` hands back `&'static str`, so the bound forbids nothing.
        column: &'static str,
    },
    /// A child admission would sit one past the largest depth `i64` represents. Stored depth has
    /// no declared ceiling, so this is the representation's limit, not a policy.
    #[error("the parent admission is at the largest representable depth")]
    DepthExhausted,
    /// Reading `audit.db` failed — a lookup that never ran is not evidence of non-admission.
    #[error(transparent)]
    Audit(#[from] AuditError),
}

/// Resolve a presented capability token to the lineage that was minted for it.
///
/// READ-ONLY: takes `audit` by shared reference and opens no run, so a rejected token leaves no
/// trace an attacker can provoke and a refusal costs no durable state.
///
/// Hashes through [`capability_hash`] — the same digest [`mint_root_admission`] stored — so the
/// raw token never crosses the storage boundary on the verify path either.
///
/// CANONICAL: this docstring is the one statement of what admission compares and on which arm.
/// Every other site points here instead of restating it, so there is a single place to be wrong.
///
/// Three arms, exhaustive:
/// - [`AdmissionLineage::Unique`] compares `record.artifact_id != requested_artifact_id`,
///   `record.branch != requested_branch` and `record.snapshot != requested_snapshot` by EQUALITY,
///   each refusing [`AdmissionError::ScopeMismatch`] naming the disagreeing `column`; then decodes
///   with `serde_json::from_str::<Vec<String>>(&record.definition_ancestry)`, refusing
///   [`AdmissionError::AncestryNotDecodable`] on `Err`, and tests MEMBERSHIP with
///   `ancestry.iter().any(|granted| granted == requested_definition_id)`, refusing
///   [`AdmissionError::DefinitionNotInAncestry`] when no element matches. `depth` and the chain
///   ids are returned uncompared.
/// - [`AdmissionLineage::Absent`] — the lookup returned no row — refuses
///   [`AdmissionError::NotAdmitted`].
/// - [`AdmissionLineage::Ambiguous`] takes `workflow_run_ids` from the colliding rows and refuses
///   [`AdmissionError::AmbiguousLineage`] carrying them.
///
/// `requested_artifact_id`, `requested_branch` and `requested_snapshot` are the corpus scope the
/// caller intends to work on, and a lineage minted for another one is REFUSED: a capability that
/// admits on any artifact reaches every corpus in the store, one that admits on any branch reaches
/// every line of development the artifact has, and one that admits on any snapshot reaches every
/// state that line was ever in.
///
/// The snapshot grant is PINNED — EQUALITY, never an ordering. An ordering comparison would widen
/// the grant into a range nobody declared, and a range grant is a ruling to be declared, not a
/// relation to compile in (HYLLA §1).
///
/// The requested scope is passed dimension by dimension rather than as a struct, so no field
/// exists here that nothing reads.
///
/// `requested_definition_id` is the definition the caller intends to RUN, and it is checked
/// against the stored ancestry: scope says WHERE a capability reaches, ancestry says WHAT it may
/// run there. Without the second axis a token minted for a read-only report runs a GDD-writing
/// definition at the identical artifact, branch and snapshot.
///
/// Membership is decided over DECODED elements. A substring test on the raw column would admit
/// any id that another granted id merely contains.
///
/// # Errors
/// [`AdmissionError::NotAdmitted`] when no admission binds the token;
/// [`AdmissionError::AmbiguousLineage`] when several do; [`AdmissionError::ScopeMismatch`] when
/// the admitted artifact, branch or snapshot is not the requested one;
/// [`AdmissionError::DefinitionNotInAncestry`] when the stored ancestry does not grant the
/// requested definition; [`AdmissionError::AncestryNotDecodable`] when that column is not a JSON
/// array of ids at all; [`AdmissionError::Audit`] when the lookup itself failed.
pub async fn admit(
    audit: &AuditDb,
    token: &str,
    requested_definition_id: &str,
    requested_artifact_id: &str,
    requested_branch: &str,
    requested_snapshot: i64,
) -> Result<AdmissionRecord, AdmissionError> {
    // Exhaustive, NO wildcard: a lineage arm added later must be a compile error here, because
    // the default a wildcard would pick is "admit".
    match audit
        .admission_by_capability_hash(&capability_hash(token.as_bytes()))
        .await?
    {
        AdmissionLineage::Unique(record) => {
            // Widest scope first: an artifact disagreement is reported as such rather than as
            // whichever narrower column happens to differ alongside it.
            if record.artifact_id != requested_artifact_id {
                Err(AdmissionError::ScopeMismatch {
                    column: "artifact_id",
                })
            } else if record.branch != requested_branch {
                Err(AdmissionError::ScopeMismatch { column: "branch" })
            } else if record.snapshot != requested_snapshot {
                // EQUALITY, both directions. `<=` or `>=` here silently grants a range.
                Err(AdmissionError::ScopeMismatch { column: "snapshot" })
            } else {
                check_ancestry(&record, requested_definition_id)?;
                Ok(record)
            }
        }
        AdmissionLineage::Absent => Err(AdmissionError::NotAdmitted),
        AdmissionLineage::Ambiguous { workflow_run_ids } => {
            Err(AdmissionError::AmbiguousLineage { workflow_run_ids })
        }
    }
}

/// The admission's ancestry, decoded; the decode error is DROPPED, not forwarded, because its
/// `Display` carries the offending value out of the column.
fn decoded_ancestry(record: &AdmissionRecord) -> Result<Vec<String>, AdmissionError> {
    serde_json::from_str::<Vec<String>>(&record.definition_ancestry).map_err(|_| {
        AdmissionError::AncestryNotDecodable {
            column: "definition_ancestry",
        }
    })
}

/// Whether `record`'s ancestry grants `requested_definition_id` — the WHAT axis of [`admit`],
/// decided over DECODED elements so a granted id that merely contains the request grants nothing.
///
/// # Errors
/// [`AdmissionError::AncestryNotDecodable`] or [`AdmissionError::DefinitionNotInAncestry`].
pub fn check_ancestry(
    record: &AdmissionRecord,
    requested_definition_id: &str,
) -> Result<(), AdmissionError> {
    if decoded_ancestry(record)?
        .iter()
        .any(|granted| granted == requested_definition_id)
    {
        Ok(())
    } else {
        Err(AdmissionError::DefinitionNotInAncestry {
            requested_definition_id: requested_definition_id.to_string(),
        })
    }
}

/// Mint a CHILD admission descending from `parent`: the developer's resume of a suspended run,
/// which holds no capability of its own and so must not borrow the root's.
///
/// PURE, like [`mint_root_admission`]. The child inherits the parent's scope verbatim — a resume
/// continues a run and never moves it — and its ancestry is the parent's plus `definition_id`, one
/// append per admission. `parent_agent_run_id` stays `None`: the trigger was the developer, not an
/// audited agent run, and naming one would fabricate a join.
///
/// Refuses a `definition_id` the parent never granted, so a child cannot widen what its lineage
/// may run.
///
/// # Errors
/// [`AdmissionError::AncestryNotDecodable`] or [`AdmissionError::DefinitionNotInAncestry`] over
/// the parent's ancestry; [`AdmissionError::DepthExhausted`] when the parent sits at the largest
/// representable depth.
pub fn mint_resume_child(
    parent: &AdmissionRecord,
    definition_id: &str,
    created_ms: i64,
) -> Result<MintedCapability, AdmissionError> {
    check_ancestry(parent, definition_id)?;
    let mut ancestry = decoded_ancestry(parent)?;
    ancestry.push(definition_id.to_owned());
    let depth = parent
        .depth
        .checked_add(1)
        .ok_or(AdmissionError::DepthExhausted)?;
    let token = Uuid::new_v4().to_string();
    Ok(MintedCapability {
        record: AdmissionRecord {
            workflow_run_id: format!("{}:resume:{}", parent.workflow_run_id, Uuid::new_v4()),
            root_workflow_run_id: parent.root_workflow_run_id.clone(),
            parent_workflow_run_id: Some(parent.workflow_run_id.clone()),
            parent_agent_run_id: None,
            depth,
            definition_ancestry: serde_json::to_string(&ancestry)
                .expect("a Vec<String> is always representable as JSON"),
            capability_hash: capability_hash(token.as_bytes()),
            created_ms,
            artifact_id: parent.artifact_id.clone(),
            branch: parent.branch.clone(),
            snapshot: parent.snapshot,
        },
        token,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        AdmissionError, MintedCapability, admit, capability_hash, mint_and_record_root,
        mint_resume_child, mint_root_admission,
    };
    use hylla_audit::{AdmissionLineage, AdmissionRecord, AuditDb};
    use tempfile::TempDir;
    use uuid::Uuid;

    async fn on_disk() -> (TempDir, AuditDb) {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("audit.db");
        let db = AuditDb::open(
            path.to_str().expect("utf8 tempdir path"),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open on-disk audit db");
        (dir, db)
    }

    async fn reopen(dir: &TempDir) -> AuditDb {
        AuditDb::open(
            dir.path()
                .join("audit.db")
                .to_str()
                .expect("utf8 tempdir path"),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("reopen the audit db")
    }

    /// Digest of EVERY file of the audit store, name by name — the whole store, never a row the
    /// caller already knows about. A refusal that INSERTS carries an identity no per-row read can
    /// be pointed at, so only a total observable can refuse it.
    ///
    /// Callers close every connection first: a write parked in a WAL frame would otherwise pass
    /// for a quiet store. Digested rather than compared byte-for-byte so a failure prints a
    /// diff a human can read instead of a database.
    fn store_digest(dir: &TempDir) -> Vec<(String, String)> {
        let mut files: Vec<(String, String)> = std::fs::read_dir(dir.path())
            .expect("read the audit store dir")
            .map(|entry| {
                let entry = entry.expect("audit store dir entry");
                let bytes = std::fs::read(entry.path()).expect("read an audit store file");
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    capability_hash(&bytes),
                )
            })
            .collect();
        files.sort();
        files
    }

    /// Every link of an error chain rendered `Display` and `Debug`, to exhaustion.
    ///
    /// A check that reads only the top-level error is blind to a value carried in a `source()`,
    /// and `source()` is exactly where a wrapped store error would put one.
    fn rendered_chain(err: &dyn std::error::Error) -> String {
        let mut rendered = String::new();
        let mut link = Some(err);
        let mut depth = 0usize;
        while let Some(current) = link {
            // A cyclic chain must fail loud, never spin.
            assert!(depth < 64, "error chain exceeded 64 links: {rendered}");
            rendered.push_str(&format!("{current} {current:?} "));
            link = current.source();
            depth += 1;
        }
        rendered
    }

    async fn read_back(db: &AuditDb, minted: &MintedCapability) -> AdmissionRecord {
        match db
            .admission_by_capability_hash(&minted.record.capability_hash)
            .await
            .expect("lineage lookup")
        {
            AdmissionLineage::Unique(record) => record,
            other => panic!("expected a unique lineage, got {other:?}"),
        }
    }

    /// THE ORACLE. The positive control shares the database, so the refusal cannot be an
    /// artefact of an empty or unreadable store.
    #[tokio::test]
    async fn admit_refuses_a_capability_nobody_minted() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(&db, "wf-admit-1", "def-a", "art-1", "main", 9, 7)
            .await
            .expect("mint and record");
        let never_minted = Uuid::new_v4().to_string();
        assert_ne!(never_minted, minted.token);

        let err = match admit(&db, &never_minted, "def-a", "art-1", "main", 9).await {
            Err(err) => err,
            Ok(record) => panic!("admitted a capability nobody minted: {record:?}"),
        };
        assert!(matches!(err, AdmissionError::NotAdmitted), "got {err:?}");

        let admitted = admit(&db, &minted.token, "def-a", "art-1", "main", 9)
            .await
            .expect("the minted capability admits");
        assert_eq!(admitted, minted.record);
    }

    /// The refusal travels into logs and `Debug` dumps; the token must not ride along.
    #[tokio::test]
    async fn admit_refusal_never_carries_the_presented_token() {
        let (_dir, db) = on_disk().await;
        let token = Uuid::new_v4().to_string();
        let err = admit(&db, &token, "def-a", "art-1", "main", 1)
            .await
            .expect_err("nothing is minted");
        let rendered = format!("{err:?} / {err}");
        assert!(!rendered.contains(&token), "{rendered}");
        // Non-vacuity: an empty render would pass the check above without saying anything.
        assert!(rendered.contains("NotAdmitted"), "{rendered}");
    }

    /// A rejected token must leave no durable trace an attacker can provoke.
    ///
    /// The observable is the WHOLE STORE: a refusal that INSERTS a row perturbs nothing the
    /// minted row can show, so sampling that row would grade an inserting refusal as quiet.
    #[tokio::test]
    async fn admit_writes_nothing_when_it_refuses() {
        let (dir, db) = on_disk().await;
        mint_and_record_root(&db, "wf-admit-nowrite", "def-a", "art-1", "main", 2, 3)
            .await
            .expect("mint and record");
        drop(db);
        let before = store_digest(&dir);

        let db = reopen(&dir).await;
        let unminted = Uuid::new_v4().to_string();
        let err = admit(&db, &unminted, "def-a", "art-1", "main", 2)
            .await
            .expect_err("nobody minted it");
        assert!(matches!(err, AdmissionError::NotAdmitted), "got {err:?}");
        assert_eq!(
            db.admission_by_capability_hash(&capability_hash(unminted.as_bytes()))
                .await
                .expect("lookup"),
            AdmissionLineage::Absent
        );
        drop(db);
        assert_eq!(store_digest(&dir), before, "the refusal wrote to the store");

        // Non-vacuity: a REAL admission does move the digest, so the equality above cannot pass
        // because the observable never changes.
        let db = reopen(&dir).await;
        mint_and_record_root(
            &db,
            "wf-admit-nowrite-control",
            "def-a",
            "art-1",
            "main",
            2,
            4,
        )
        .await
        .expect("control admission");
        drop(db);
        assert_ne!(store_digest(&dir), before, "the digest never moves");
    }

    /// Two lineages behind one digest: picking either would grant a scope nobody proved.
    #[tokio::test]
    async fn admit_refuses_an_ambiguous_lineage_rather_than_picking_one() {
        let (_dir, db) = on_disk().await;
        let minted = mint_root_admission("wf-admit-collide-a", "def-a", "art", "main", 1, 0);
        let mut twin = minted.record.clone();
        twin.workflow_run_id = "wf-admit-collide-b".to_owned();
        twin.root_workflow_run_id = twin.workflow_run_id.clone();
        db.record_admission(&minted.record)
            .await
            .expect("first admission");
        db.record_admission(&twin)
            .await
            .expect("colliding admission");

        let err = admit(&db, &minted.token, "def-a", "art", "main", 1)
            .await
            .expect_err("a collision is a refusal, never a result");
        match err {
            AdmissionError::AmbiguousLineage { workflow_run_ids } => assert_eq!(
                workflow_run_ids,
                vec![
                    "wf-admit-collide-a".to_owned(),
                    "wf-admit-collide-b".to_owned()
                ]
            ),
            other => panic!("got {other:?}"),
        }
    }

    /// A refusal that drops colliding identities under-reports the collision it exists to
    /// surface, and at two rows a dropped id is indistinguishable from a kept one — so the
    /// completeness property is only observable across a RANGE of collision counts.
    ///
    /// Rows are recorded in DESCENDING id order, so insertion order can never pass for the
    /// ascending order the payload promises.
    #[tokio::test]
    async fn admit_names_every_colliding_lineage_at_each_collision_count() {
        for collisions in 3..=7usize {
            let (_dir, db) = on_disk().await;
            let minted = mint_root_admission("wf-collide-00", "def-a", "art", "main", 1, 0);
            let expected: Vec<String> = (0..collisions)
                .map(|index| format!("wf-collide-{index:02}"))
                .collect();
            for id in expected.iter().rev() {
                let mut row = minted.record.clone();
                row.workflow_run_id = id.clone();
                row.root_workflow_run_id = id.clone();
                db.record_admission(&row)
                    .await
                    .expect("colliding admission");
            }

            match admit(&db, &minted.token, "def-a", "art", "main", 1).await {
                Err(AdmissionError::AmbiguousLineage { workflow_run_ids }) => {
                    assert_eq!(workflow_run_ids, expected, "{collisions} colliding rows");
                }
                other => panic!("{collisions} colliding rows: {other:?}"),
            }
        }
    }

    /// THE SCOPE ORACLE. A branch is a line of development, so a capability minted on one and
    /// spent on another reaches work nobody granted. The matching presentation runs against the
    /// SAME row, so the refusal cannot be an artefact of a token that never admitted at all.
    #[tokio::test]
    async fn admit_refuses_a_capability_presented_outside_its_branch() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(&db, "wf-admit-scope", "def-a", "art-1", "main", 5, 1)
            .await
            .expect("mint and record");

        let err = match admit(&db, &minted.token, "def-a", "art-1", "dev", 5).await {
            Err(err) => err,
            Ok(record) => panic!("admitted a capability outside its branch: {record:?}"),
        };
        match err {
            AdmissionError::ScopeMismatch { column } => assert_eq!(column, "branch"),
            other => panic!("got {other:?}"),
        }

        let admitted = admit(&db, &minted.token, "def-a", "art-1", "main", 5)
            .await
            .expect("the minted branch admits");
        assert_eq!(admitted, minted.record);
    }

    /// THE ARTIFACT ORACLE. A capability is granted OVER a corpus artifact, so one spent on a
    /// different artifact reads a body of work nobody granted. The branch and snapshot are held
    /// IDENTICAL across both presentations, so only the artifact can decide the refusal — and the
    /// matching presentation runs against the SAME row, so the refusal is not vacuous.
    #[tokio::test]
    async fn admit_refuses_a_capability_presented_for_another_artifact() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(&db, "wf-admit-artifact", "def-a", "art-1", "main", 5, 1)
            .await
            .expect("mint and record");

        let err = match admit(&db, &minted.token, "def-a", "art-2", "main", 5).await {
            Err(err) => err,
            Ok(record) => panic!("admitted a capability for a foreign artifact: {record:?}"),
        };
        match err {
            AdmissionError::ScopeMismatch { column } => assert_eq!(column, "artifact_id"),
            other => panic!("got {other:?}"),
        }

        let admitted = admit(&db, &minted.token, "def-a", "art-1", "main", 5)
            .await
            .expect("the minted artifact admits");
        assert_eq!(admitted, minted.record);
    }

    /// An artifact id is user content, and the refusal travels into logs and `Debug` dumps. The
    /// column may be named; NEITHER the minted nor the presented artifact id may.
    ///
    /// EVERY link of the chain is read, for the same reason the branch guard reads it: a value
    /// placed in a `source()` reaches the same logs.
    #[tokio::test]
    async fn admit_artifact_refusal_names_the_column_and_never_either_artifact_id() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-artifact-echo",
            "def-a",
            "art-s3cr3t-minted",
            "main",
            5,
            1,
        )
        .await
        .expect("mint and record");

        let err = admit(
            &db,
            &minted.token,
            "def-a",
            "art-s3cr3t-presented",
            "main",
            5,
        )
        .await
        .expect_err("a foreign artifact is a refusal");
        let rendered = rendered_chain(&err);
        // Positive control: the rendering IS non-vacuous, so the negative below cannot pass
        // merely because nothing was rendered.
        assert!(
            rendered.contains("artifact_id"),
            "vacuous rendering: {rendered}"
        );
        assert!(
            !rendered.contains("s3cr3t"),
            "the refusal echoed an artifact id: {rendered}"
        );
        // Sharper than the needle above, which a re-spelled fragment clears: the column word
        // carries no digit, so a digit in the rendering means something else supplied it.
        assert!(
            !rendered.contains(|ch: char| ch.is_ascii_digit()),
            "the refusal rendered a digit, so a scope value reached it: {rendered}"
        );
    }

    /// THE SNAPSHOT ORACLE. A grant is PINNED to one snapshot, and pinned means EQUALITY. Spent
    /// BELOW its snapshot a capability reads a state of the work nobody granted; spent ABOVE it,
    /// work that did not exist when the grant was made. Both directions refuse — an ordering
    /// comparison admits one of them and silently widens the grant into a range, and a range grant
    /// is a ruling to be declared, never a relation to compile in.
    ///
    /// Artifact and branch MATCH on every row, so only the snapshot can decide the outcome, and
    /// the matching row runs against the SAME lineage so the refusals are not vacuous.
    #[tokio::test]
    async fn admit_refuses_every_snapshot_but_the_one_it_was_pinned_to() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(&db, "wf-admit-snapshot", "def-a", "art-1", "main", 5, 1)
            .await
            .expect("mint and record");

        for (presented, refused) in [(4i64, true), (5, false), (6, true)] {
            let outcome = admit(&db, &minted.token, "def-a", "art-1", "main", presented).await;
            match (outcome, refused) {
                (Err(AdmissionError::ScopeMismatch { column }), true) => {
                    assert_eq!(column, "snapshot", "presented snapshot {presented}");
                }
                (Ok(record), false) => assert_eq!(record, minted.record),
                (other, _) => panic!("presented snapshot {presented}: {other:?}"),
            }
        }
    }

    /// The snapshot a grant is pinned to is user content, and the refusal travels into logs and
    /// `Debug` dumps. The column may be named; NEITHER the granted nor the presented snapshot may.
    ///
    /// Graded as ASCII-DIGIT ABSENCE, not as two verbatim-decimal needles: a value re-rendered in
    /// hex, with separators, or arithmetically derived clears both needles while reaching the logs
    /// intact. The column word carries no digit, so the positive control survives the sharper
    /// grading. The verbatim needles are kept beside it for a leak spelled without digits.
    ///
    /// Wide distinctive values buy avoidance of a SPURIOUS RED — an unrelated digit in the
    /// rendering could only fail an absence check, never satisfy one.
    #[tokio::test]
    async fn admit_snapshot_refusal_names_the_column_and_never_either_snapshot() {
        let (_dir, db) = on_disk().await;
        let granted = 123_456_789i64;
        let presented = 987_654_321i64;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-snapshot-echo",
            "def-a",
            "art-1",
            "main",
            granted,
            1,
        )
        .await
        .expect("mint and record");

        let err = admit(&db, &minted.token, "def-a", "art-1", "main", presented)
            .await
            .expect_err("a foreign snapshot is a refusal");
        let rendered = rendered_chain(&err);
        // Positive control: the rendering IS non-vacuous, so the negatives below cannot pass
        // merely because nothing was rendered.
        assert!(
            rendered.contains("snapshot"),
            "vacuous rendering: {rendered}"
        );
        assert!(
            !rendered.contains(&granted.to_string()),
            "the refusal echoed the granted snapshot: {rendered}"
        );
        assert!(
            !rendered.contains(&presented.to_string()),
            "the refusal echoed the presented snapshot: {rendered}"
        );
        assert!(
            !rendered.contains(|ch: char| ch.is_ascii_digit()),
            "the refusal rendered a digit, so a snapshot reached it in some spelling: {rendered}"
        );
    }

    /// A branch name and an artifact id are user content, and the refusal travels into logs and
    /// `Debug` dumps. The column may be named; neither value may.
    ///
    /// EVERY link of the chain is read, not the top of it: a value placed in a `source()` reaches
    /// the same logs, and a guard that stops at the outermost error would never see it.
    #[tokio::test]
    async fn admit_scope_refusal_names_the_column_and_never_either_value() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-scope-echo",
            "def-a",
            "art-s3cr3t-id",
            "release/s3cr3t-branch",
            5,
            1,
        )
        .await
        .expect("mint and record");

        let err = admit(
            &db,
            &minted.token,
            "def-a",
            "art-s3cr3t-id",
            "dev-s3cr3t-request",
            5,
        )
        .await
        .expect_err("a foreign branch is a refusal");
        let rendered = rendered_chain(&err);
        // Positive control: the rendering IS non-vacuous, so the negative below cannot pass
        // merely because nothing was rendered.
        assert!(rendered.contains("branch"), "vacuous rendering: {rendered}");
        assert!(
            !rendered.contains("s3cr3t"),
            "the refusal echoed a scope value: {rendered}"
        );
        // Sharper than the needle above, which a re-spelled fragment clears: the column word
        // carries no digit, so a digit in the rendering means something else supplied it.
        assert!(
            !rendered.contains(|ch: char| ch.is_ascii_digit()),
            "the refusal rendered a digit, so a scope value reached it: {rendered}"
        );
    }

    /// A scope refusal must be as free of durable trace as any other — an attacker holding a
    /// real token for the wrong branch can provoke this arm at will.
    ///
    /// Same total observable as its sibling, and for the same reason: an inserted refusal row
    /// carries an identity the test cannot know to look up.
    #[tokio::test]
    async fn admit_writes_nothing_when_it_refuses_a_foreign_branch() {
        let (dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-scope-nowrite",
            "def-a",
            "art-1",
            "main",
            5,
            1,
        )
        .await
        .expect("mint and record");
        drop(db);
        let before = store_digest(&dir);

        let db = reopen(&dir).await;
        let err = admit(&db, &minted.token, "def-a", "art-1", "dev", 5)
            .await
            .expect_err("a foreign branch is a refusal");
        assert!(
            matches!(err, AdmissionError::ScopeMismatch { column } if column == "branch"),
            "got {err:?}"
        );
        drop(db);
        assert_eq!(store_digest(&dir), before, "the refusal wrote to the store");

        // Non-vacuity: a REAL admission does move the digest, so the equality above cannot pass
        // because the observable never changes.
        let db = reopen(&dir).await;
        mint_and_record_root(
            &db,
            "wf-admit-scope-nowrite-control",
            "def-a",
            "art-1",
            "main",
            5,
            2,
        )
        .await
        .expect("control admission");
        drop(db);
        assert_ne!(store_digest(&dir), before, "the digest never moves");
    }

    /// The granted scope of the product oracle's ONE capability. No value here CONTAINS another,
    /// nor any column name the refusals render, so value-ABSENCE and column-PRESENCE are
    /// independent assertions rather than one that contradicts itself.
    const GRANTED_ARTIFACT: &str = "zqx-alpha-9f3";
    const GRANTED_BRANCH: &str = "zqx-bravo-9f3";
    const GRANTED_SNAPSHOT: i64 = 8_675_309;
    const GRANTED_WORKFLOW: &str = "zqx-delta-9f3";

    /// What the product presents on a MISMATCHING dimension. Distinct from the granted sentinels,
    /// because a refusal echoing the caller's own scope value reaches the same logs as one echoing
    /// the stored row, and a guard reading only the stored side is blind to half of that.
    ///
    /// The snapshot sits ABOVE the granted one: an ordering comparison widening the pin upward
    /// admits it, so the above-direction is where such a comparison surfaces.
    const FOREIGN_ARTIFACT: &str = "zqx-foxtrot-9f3";
    const FOREIGN_BRANCH: &str = "zqx-golf-9f3";
    const FOREIGN_SNAPSHOT: i64 = 9_876_543;
    const FOREIGN_WORKFLOW: &str = "zqx-hotel-9f3";

    /// THE PRODUCT ORACLE. Its siblings each grade ONE scope dimension with the other three held
    /// matching, and a comparator that gives up when TWO disagree stays green under every such
    /// table, because no such table drives a cell with two disagreements. This drives the whole
    /// match-versus-mismatch product of the four dimensions against ONE grant, so those cells run.
    ///
    /// Written as a product over four booleans rather than as a list of cases: a cell cannot be
    /// dropped by transcription.
    ///
    /// The all-matching cell is the CONTROL. Fifteen refusals with no admission is satisfied by a
    /// comparator that compares nothing and refuses everything.
    ///
    /// The expected column follows the widest-first order the comparison declares, so a cell where
    /// two dimensions disagree pins which one gets reported and reordering the arms reddens.
    ///
    /// NO-WRITE rides as a DIMENSION of each cell rather than as one more per-arm test: the digest
    /// of the whole store is taken with every connection dropped and compared after each call, so
    /// an arm that INSERTS is caught wherever in this order it sits, including an arm added later
    /// on one of these four dimensions. Its reach is what this product PRESENTS — a refusal keyed
    /// on something outside these four, the undecodable-ancestry arm among them, is not driven here
    /// and is not covered.
    #[tokio::test]
    async fn admit_scope_product_admits_exactly_the_all_matching_cell() {
        #[derive(Clone, Copy, Debug)]
        enum Expect {
            Admits,
            Scope(&'static str),
            Ancestry,
        }

        let (dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-product",
            GRANTED_WORKFLOW,
            GRANTED_ARTIFACT,
            GRANTED_BRANCH,
            GRANTED_SNAPSHOT,
            1,
        )
        .await
        .expect("mint and record");
        drop(db);
        let quiet = store_digest(&dir);

        let mut admitted = 0usize;
        for bits in 0..16u8 {
            let artifact_matches = (bits & 0b1000) != 0;
            let branch_matches = (bits & 0b0100) != 0;
            let snapshot_matches = (bits & 0b0010) != 0;
            let workflow_matches = (bits & 0b0001) != 0;

            let artifact = if artifact_matches {
                GRANTED_ARTIFACT
            } else {
                FOREIGN_ARTIFACT
            };
            let branch = if branch_matches {
                GRANTED_BRANCH
            } else {
                FOREIGN_BRANCH
            };
            let snapshot = if snapshot_matches {
                GRANTED_SNAPSHOT
            } else {
                FOREIGN_SNAPSHOT
            };
            let workflow = if workflow_matches {
                GRANTED_WORKFLOW
            } else {
                FOREIGN_WORKFLOW
            };

            let expected = if !artifact_matches {
                Expect::Scope("artifact_id")
            } else if !branch_matches {
                Expect::Scope("branch")
            } else if !snapshot_matches {
                Expect::Scope("snapshot")
            } else if !workflow_matches {
                Expect::Ancestry
            } else {
                Expect::Admits
            };

            let db = reopen(&dir).await;
            let outcome = admit(&db, &minted.token, workflow, artifact, branch, snapshot).await;
            drop(db);
            assert_eq!(
                store_digest(&dir),
                quiet,
                "cell {bits:04b} wrote to the store"
            );

            let err = match (outcome, expected) {
                (Ok(record), Expect::Admits) => {
                    assert_eq!(record, minted.record, "cell {bits:04b}");
                    admitted += 1;
                    continue;
                }
                (Ok(record), _) => {
                    panic!("cell {bits:04b} expected {expected:?}, admitted {record:?}")
                }
                (Err(err), Expect::Admits) => {
                    panic!("cell {bits:04b} refused the granted scope: {err:?}")
                }
                (Err(err), _) => err,
            };

            match (expected, &err) {
                (Expect::Scope(column), AdmissionError::ScopeMismatch { column: named }) => {
                    assert_eq!(*named, column, "cell {bits:04b}");
                }
                (
                    Expect::Ancestry,
                    AdmissionError::DefinitionNotInAncestry {
                        requested_definition_id,
                    },
                ) => assert_eq!(requested_definition_id, FOREIGN_WORKFLOW, "cell {bits:04b}"),
                _ => panic!("cell {bits:04b} expected {expected:?}, got {err:?}"),
            }

            let rendered = rendered_chain(&err);
            // Positive control: the rendering IS non-vacuous, so the absences below cannot pass
            // merely because nothing was rendered.
            let named = match expected {
                Expect::Scope(column) => column,
                Expect::Ancestry => FOREIGN_WORKFLOW,
                Expect::Admits => unreachable!("the admitting cell returned early"),
            };
            assert!(
                rendered.contains(named),
                "cell {bits:04b} vacuous rendering: {rendered}"
            );

            let mut forbidden = vec![
                GRANTED_ARTIFACT.to_string(),
                GRANTED_BRANCH.to_string(),
                GRANTED_SNAPSHOT.to_string(),
                GRANTED_WORKFLOW.to_string(),
                FOREIGN_ARTIFACT.to_string(),
                FOREIGN_BRANCH.to_string(),
                FOREIGN_SNAPSHOT.to_string(),
                minted.token.clone(),
            ];
            // The ancestry refusal renders the caller's OWN request by design, and the positive
            // control above asserts it; a scope refusal renders nothing the caller supplied.
            if matches!(expected, Expect::Scope(_)) {
                forbidden.push(FOREIGN_WORKFLOW.to_string());
            }
            for value in &forbidden {
                assert!(
                    !rendered.contains(value.as_str()),
                    "cell {bits:04b} rendered {value}: {rendered}"
                );
            }
        }
        assert_eq!(admitted, 1, "exactly the all-matching cell admits");

        // Non-vacuity: a REAL admission does move the digest, so the equalities above cannot pass
        // because the observable never changes.
        let db = reopen(&dir).await;
        mint_and_record_root(
            &db,
            "wf-admit-product-control",
            GRANTED_WORKFLOW,
            GRANTED_ARTIFACT,
            GRANTED_BRANCH,
            GRANTED_SNAPSHOT,
            2,
        )
        .await
        .expect("control admission");
        drop(db);
        assert_ne!(store_digest(&dir), quiet, "the digest never moves");
    }

    /// THE ANCESTRY ORACLE. Scope says WHERE a capability reaches; ancestry says WHAT it may run
    /// there. Artifact, branch and snapshot are IDENTICAL on both presentations, so only the
    /// requested definition can decide the outcome — and the granted definition runs against the
    /// SAME lineage, so the refusal is not vacuous.
    #[tokio::test]
    async fn admit_refuses_a_capability_presented_for_a_definition_outside_its_ancestry() {
        let (_dir, db) = on_disk().await;
        let minted =
            mint_and_record_root(&db, "wf-admit-ancestry", "wf-report", "art-1", "main", 5, 1)
                .await
                .expect("mint and record");

        let err = match admit(&db, &minted.token, "wf-gdd-write", "art-1", "main", 5).await {
            Err(err) => err,
            Ok(record) => panic!("admitted a definition outside its ancestry: {record:?}"),
        };
        match err {
            AdmissionError::DefinitionNotInAncestry {
                requested_definition_id,
            } => assert_eq!(requested_definition_id, "wf-gdd-write"),
            other => panic!("got {other:?}"),
        }

        let admitted = admit(&db, &minted.token, "wf-report", "art-1", "main", 5)
            .await
            .expect("the minted definition admits");
        assert_eq!(admitted, minted.record);
    }

    /// The stored ancestry is row content and the refusal travels into logs and `Debug` dumps. The
    /// property is NOTHING BUT THE CALLER'S OWN PRESENTED REQUEST — not never-a-fragment, which
    /// this arm cannot hold: a request that is a PREFIX of a granted id comes back verbatim and is
    /// itself a long fragment of the stored element. Both directions run, so the oracle is shown to
    /// DISCRIMINATE rather than merely to refuse.
    ///
    /// Graded down to a THREE-BYTE window, because a rendering of a SLICE of the stored element
    /// leaks it while a whole-element absence check stays green on that slice. The whole-element
    /// check is kept regardless: an element in which no scalar-boundary-aligned run sums to
    /// exactly three bytes grades zero windows, and it is that case's only cover.
    ///
    /// EVERY link of the chain is read, for the same reason the scope guards read it: a value
    /// placed in a `source()` reaches the same logs.
    #[tokio::test]
    async fn admit_ancestry_refusal_names_the_request_and_never_the_stored_ancestry() {
        let (_dir, db) = on_disk().await;
        // One binding for the mint argument and the scan, so the graded element cannot drift from
        // the stored one.
        let stored_element = "wf-report-s3cr3t";
        // Both premises the gram scan rests on, at the fixture, so a rename fails LOUD naming its
        // cause instead of surfacing as a leak accusation against a refusal that leaked nothing.
        assert!(
            shared_gram(UNRELATED_REQUEST, stored_element).is_none(),
            "the fixture element shares a three-gram with the presented request, so subtracting \
             the permitted echo would erase a real leak"
        );
        let vocabulary_collision = shared_gram(
            &refusal_vocabulary(
                &AdmissionError::DefinitionNotInAncestry {
                    requested_definition_id: UNRELATED_REQUEST.to_string(),
                },
                UNRELATED_REQUEST,
            ),
            stored_element,
        );
        assert!(
            vocabulary_collision.is_none(),
            "the fixture element shares {vocabulary_collision:?} with the refusal's own fixed \
             vocabulary"
        );
        let minted = mint_and_record_root(
            &db,
            "wf-admit-ancestry-echo",
            stored_element,
            "art-1",
            "main",
            5,
            1,
        )
        .await
        .expect("mint and record");

        let err = admit(&db, &minted.token, UNRELATED_REQUEST, "art-1", "main", 5)
            .await
            .expect_err("a foreign definition is a refusal");
        let rendered = rendered_chain(&err);
        // Positive control: the rendering IS non-vacuous, so the negatives below cannot pass
        // merely because nothing was rendered.
        assert!(
            rendered.contains(UNRELATED_REQUEST),
            "vacuous rendering: {rendered}"
        );
        assert!(
            !rendered.contains(stored_element),
            "the refusal echoed the stored ancestry: {rendered}"
        );
        let fragment = leaked_fragment(&rendered, stored_element, UNRELATED_REQUEST);
        assert!(
            fragment.is_none(),
            "the refusal rendered {fragment:?}, a fragment of the stored ancestry: {rendered}"
        );

        // The permitted echo at its widest: a PREFIX of the granted id is returned verbatim, so the
        // refusal legitimately carries a long fragment of the stored element and the oracle must
        // still read GREEN. Forbidding fragments outright refuses this correct refusal.
        let prefix = "wf-report";
        assert!(
            stored_element.starts_with(prefix),
            "the permitted echo is only at its widest while the request is a prefix of the \
             stored element"
        );
        let err = admit(&db, &minted.token, prefix, "art-1", "main", 5)
            .await
            .expect_err("a prefix of the granted definition is a refusal");
        let rendered = rendered_chain(&err);
        assert!(rendered.contains(prefix), "vacuous rendering: {rendered}");
        assert!(
            !rendered.contains(stored_element),
            "the refusal echoed the stored ancestry: {rendered}"
        );
        let fragment = leaked_fragment(&rendered, stored_element, prefix);
        assert!(
            fragment.is_none(),
            "the oracle read {fragment:?} as a leak of the stored ancestry when the refusal \
             rendered nothing but the caller's own request: {rendered}"
        );
    }

    /// An ancestry refusal must be as free of durable trace as any other — a holder of a real
    /// token can provoke this arm at will by naming another definition.
    ///
    /// Same total observable as its siblings, and for the same reason: an inserted refusal row
    /// carries an identity the test cannot know to look up.
    #[tokio::test]
    async fn admit_writes_nothing_when_it_refuses_a_foreign_definition() {
        let (dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-ancestry-nowrite",
            "wf-report",
            "art-1",
            "main",
            5,
            1,
        )
        .await
        .expect("mint and record");
        drop(db);
        let before = store_digest(&dir);

        let db = reopen(&dir).await;
        let err = admit(&db, &minted.token, "wf-gdd-write", "art-1", "main", 5)
            .await
            .expect_err("a foreign definition is a refusal");
        assert!(
            matches!(
                err,
                AdmissionError::DefinitionNotInAncestry {
                    ref requested_definition_id
                } if requested_definition_id == "wf-gdd-write"
            ),
            "got {err:?}"
        );
        drop(db);
        assert_eq!(store_digest(&dir), before, "the refusal wrote to the store");

        // Non-vacuity: a REAL admission does move the digest, so the equality above cannot pass
        // because the observable never changes.
        let db = reopen(&dir).await;
        mint_and_record_root(
            &db,
            "wf-admit-ancestry-nowrite-control",
            "wf-report",
            "art-1",
            "main",
            5,
            2,
        )
        .await
        .expect("control admission");
        drop(db);
        assert_ne!(store_digest(&dir), before, "the digest never moves");
    }

    /// Well-formed JSON that is NOT an array of ids, so the column's `json_valid` CHECK accepts
    /// it and only the decode can refuse it. The scalar element is what makes the refusal
    /// observable: `serde_json` interpolates the offending value for a scalar type mismatch and
    /// names none for a shape mismatch such as a map.
    const MALFORMED_ANCESTRY: &str = r#"["wf-report", 8675309]"#;

    /// The SCALAR element — the one `serde_json` would interpolate into a forwarded source. Shares
    /// no substring with the column NAME, so an absence assertion over the stored CONTENT and a
    /// presence assertion over the column name cannot satisfy or contradict each other.
    const ANCESTRY_SENTINEL: &str = "8675309";

    /// The STRING element. A leak of it renders the same bytes as a request that repeats it, so
    /// the leak arm presents an unrelated request and the absence below then discriminates.
    const ANCESTRY_STRING_ELEMENT: &str = "wf-report";

    /// Presented on the leak arms. Its ALPHABET is disjoint from the columns those arms store, so
    /// an echo of THIS constant cannot spell bytes of a stored element and read as a leak. The
    /// undecodable arm asserts that alphabet disjointness against its own fixture; the ancestry
    /// arm asserts only the weaker gram disjointness, which is all its gram scan needs. A call
    /// site presenting some other request is outside what either assertion reaches.
    const UNRELATED_REQUEST: &str = "quizlambda";

    /// Every byte a refusal renders of its OWN accord, taken from the REAL rendering with the only
    /// caller-supplied value removed.
    ///
    /// The gram scan reads the WHOLE rendering, so an element sharing a three-gram with any fixed
    /// byte of it is reported as a leak on a refusal that leaked nothing. Whole-element containment
    /// could not collide this way; the sharper oracle can, and this is the premise that buys it.
    ///
    /// DERIVED, never hand-listed. `rendered_chain` joins `Display` and `Debug` with a separator
    /// and appends another, so grams spanning those junctions are in the real rendering and belong
    /// to no single fragment — a listed set omits them, and an element carrying one clears the
    /// premise and is then accused of a leak.
    ///
    /// `err` is constructed rather than provoked so the vocabulary cannot pick up the very element
    /// the caller is about to grade, which would report a real leak as a premise collision.
    fn refusal_vocabulary(err: &AdmissionError, presented_request: &str) -> String {
        rendered_chain(err).replace(presented_request, "\u{0}")
    }

    /// The definition the undecodable leak arm's capability is minted for. It reaches NO observable
    /// that arm reads: minting routes it into `definition_ancestry`, which the fixture then
    /// overwrites, so swapping this constant moves nothing the test can see. Kept for the reader —
    /// sharing no byte with either stored element means a mint argument visible in the fixture
    /// setup cannot be mistaken for the content under test.
    const MINTED_DEFINITION: &str = "quizgamma";

    /// The FIRST three-byte window of `element` present in `haystack`, if any.
    ///
    /// A window is graded only when it is valid UTF-8, which drops it IFF it BEGINS or ENDS inside
    /// a multibyte scalar — a window spanning a whole interior scalar is valid and IS graded. A
    /// three-byte scalar is itself one such window, so an element of them grades fine. ZERO graded
    /// windows arises for an element in which no scalar-boundary-aligned run sums to exactly three
    /// bytes; a rendering carrying such an element entire passes this scan untouched. The
    /// whole-element containment assertions are the only cover for that case: the fragment scan
    /// subsumes them on every fixture present here, and they are still not redundant.
    ///
    /// Three bytes is the granularity, not a floor: shorter fragments stay outside this, as does
    /// any comparison that normalises before matching — case, whitespace, quotes.
    fn shared_gram(haystack: &str, element: &str) -> Option<String> {
        element
            .as_bytes()
            .windows(3)
            .filter_map(|window| std::str::from_utf8(window).ok())
            .find(|gram| haystack.contains(gram))
            .map(str::to_string)
    }

    /// The first three-byte window of `element` the rendering carries BEYOND the caller's own
    /// presented request, if any.
    ///
    /// Grades the property these refusals actually hold — NOTHING BUT THE CALLER'S OWN REQUEST —
    /// rather than never-a-fragment, which they cannot hold: a request that is a PREFIX of a
    /// granted id is echoed verbatim and is itself a long fragment of the stored element. So the
    /// permitted echo is SUBTRACTED before scanning; forbidding a class that contains it would
    /// report a leak on a refusal that leaked nothing. Callers assert NONE, so one window settles
    /// it — the return is a WITNESS for the failure message, never an inventory.
    ///
    /// Subtraction is byte-exact, and it erases a real leak wherever element and request share
    /// bytes. The unrelated-request sites assert that disjointness at their fixture; the prefix
    /// site deliberately violates it, and buys only that the permitted echo reads GREEN. A request
    /// needing `Debug` escaping renders bytes this does not remove and stays outside it.
    ///
    /// DEFENCE IN DEPTH, and the claim is no wider than that. `DefinitionNotInAncestry` declares
    /// ONE field — the caller's own request — and attaches no source, so no production path emits
    /// a SLICE of a stored element for this to find. A regression that leaked stored content adds
    /// a field or a source, and a derived `Debug` renders such a field ENTIRE; the cheaper
    /// containment assertions beside every call site catch that realistic shape already.
    fn leaked_fragment(rendered: &str, element: &str, presented_request: &str) -> Option<String> {
        // The disjointness premise asks whether the REQUEST carries a three-gram of the element,
        // so a request too short to hold one answers NO whatever it is, while the subtraction
        // still removes every occurrence — a silent green over an erased leak. Covers the empty
        // request, which subtracts everywhere.
        assert!(
            presented_request.len() >= 3,
            "presented request {presented_request:?} is too short to carry a three-gram, so the \
             disjointness premise cannot fire"
        );
        shared_gram(&rendered.replace(presented_request, "\u{0}"), element)
    }

    /// THE GUARD'S OWN PROVOCATION. Every other call site presents a request long enough to clear
    /// the length guard, so without this the threshold could be relaxed to admit anything and the
    /// suite would stay green.
    ///
    /// The fixture is the case the guard refuses: the rendering carries the element ENTIRE, and
    /// subtracting a request too short to carry a three-gram erases it — the scan would answer
    /// `None` over a rendering that leaked the whole thing.
    #[test]
    #[should_panic(expected = "too short to carry a three-gram")]
    fn leaked_fragment_refuses_a_request_too_short_to_carry_a_three_gram() {
        let element = "s3c";
        let too_short = "s3";
        // The guard fires ahead of any return, so there is no value here to assert on.
        let _ = leaked_fragment(&format!("leaked {element}"), element, too_short);
    }

    /// THE SCAN'S OWN POSITIVE CONTROL. Every other call site asserts `None`, so a scan that found
    /// nothing would satisfy all of them and every claim about what this catches would be unheld.
    ///
    /// The rendering carries a SUFFIX of the stored element that the caller never presented —
    /// the shape a real leak takes — appended to the REAL rendering of the arm's refusal, so the
    /// fixture cannot drift from what that refusal actually emits. The whole-element check stays
    /// green on it, so this also shows the gram scan is strictly sharper than the containment
    /// assertions beside it.
    #[test]
    fn leaked_fragment_witnesses_an_element_window_the_request_never_carried() {
        let element = "wf-report-s3cr3t";
        let never_presented = &element[10..];
        let rendered = format!(
            "{}{never_presented}",
            rendered_chain(&AdmissionError::DefinitionNotInAncestry {
                requested_definition_id: UNRELATED_REQUEST.to_string(),
            })
        );
        assert!(
            !rendered.contains(element),
            "the fixture renders the element entire, so the containment check would catch it and \
             this says nothing about the gram scan: {rendered}"
        );
        assert_eq!(
            leaked_fragment(&rendered, element, UNRELATED_REQUEST),
            Some("s3c".to_string()),
            "the scan missed a stored fragment the rendering carries: {rendered}"
        );
    }

    /// THE ORACLE. The column's `json_valid` CHECK constrains the text to JSON, which is weaker
    /// than an array of strings, so a row reaching `admit` can fail the decode. That refusal is
    /// typed and names the column rather than falling through to the definition mismatch, which
    /// would report a cause that is not the real one.
    ///
    /// The well-formed row shares the database and admits, so the refusal is not a total one.
    #[tokio::test]
    async fn admit_refuses_an_ancestry_that_is_not_an_array_of_definition_ids() {
        let (_dir, db) = on_disk().await;
        let mut minted = mint_root_admission(
            "wf-admit-ancestry-undecodable",
            "wf-report",
            "art-1",
            "main",
            5,
            1,
        );
        minted.record.definition_ancestry = MALFORMED_ANCESTRY.to_string();
        db.record_admission(&minted.record)
            .await
            .expect("the fixture is valid JSON, so the column CHECK admits it");

        let err = match admit(&db, &minted.token, "wf-report", "art-1", "main", 5).await {
            Err(err) => err,
            Ok(record) => panic!("admitted an undecodable ancestry: {record:?}"),
        };
        match err {
            AdmissionError::AncestryNotDecodable { column } => {
                assert_eq!(column, "definition_ancestry");
            }
            other => panic!("got {other:?}"),
        }

        let control = mint_and_record_root(
            &db,
            "wf-admit-ancestry-undecodable-control",
            "wf-report",
            "art-1",
            "main",
            5,
            2,
        )
        .await
        .expect("mint and record");
        let admitted = admit(&db, &control.token, "wf-report", "art-1", "main", 5)
            .await
            .expect("a well-formed array still admits");
        assert_eq!(admitted, control.record);
    }

    /// THE ORACLE'S LEAK ARM, over the SAME refusal the oracle grades. `serde_json` interpolates
    /// the offending value for a scalar type mismatch, so attaching the decode error as a source
    /// would carry the stored column into every rendering this error reaches.
    ///
    /// The request is alphabet-disjoint from the stored column, which is what lets the absences
    /// tell a LEAK of stored content from the permitted echo of the caller's own words: a request
    /// repeating a stored element renders identical bytes either way and grades nothing.
    ///
    /// BOTH elements are asserted absent, because the property is over the column while any one
    /// element only samples it — and each is additionally scanned down to a THREE-BYTE fragment,
    /// because a rendering of a SLICE of the column leaks stored content while a whole-element
    /// absence check stays green. The whole-element checks are kept regardless: the fragment scan
    /// subsumes them on these fixtures, but an element in which no scalar-boundary-aligned run sums
    /// to exactly three bytes grades zero windows and they are its only cover.
    ///
    /// This arm's refusal names the column and no request, so the scan's subtraction of the
    /// permitted echo removes nothing here.
    ///
    /// The whole chain is walked to `source()` exhaustion: `thiserror` does not fold a source
    /// into its parent's `Display`, so reading the top level alone is blind to exactly the
    /// placement that would leak.
    #[tokio::test]
    async fn admit_undecodable_ancestry_refusal_names_the_column_and_not_its_content() {
        let (_dir, db) = on_disk().await;
        let mut minted = mint_root_admission(
            "wf-admit-ancestry-undecodable-echo",
            MINTED_DEFINITION,
            "art-1",
            "main",
            5,
            1,
        );
        minted.record.definition_ancestry = MALFORMED_ANCESTRY.to_string();
        assert!(
            minted
                .record
                .definition_ancestry
                .contains(ANCESTRY_SENTINEL)
                && minted
                    .record
                    .definition_ancestry
                    .contains(ANCESTRY_STRING_ELEMENT),
            "the fixture must carry both elements or the absences below are unfalsifiable"
        );
        assert!(
            !UNRELATED_REQUEST
                .chars()
                .any(|ch| minted.record.definition_ancestry.contains(ch)),
            "the request shares an alphabet with the stored column, so an echo of the request \
             could satisfy the absences below"
        );
        // The gram scan reads the whole rendering, so the elements must clear the refusal's own
        // fixed vocabulary too, or a rename reddens a refusal that leaked nothing.
        let vocabulary = refusal_vocabulary(
            &AdmissionError::AncestryNotDecodable {
                column: "definition_ancestry",
            },
            UNRELATED_REQUEST,
        );
        let scalar_collision = shared_gram(&vocabulary, ANCESTRY_SENTINEL);
        let string_collision = shared_gram(&vocabulary, ANCESTRY_STRING_ELEMENT);
        assert!(
            scalar_collision.is_none() && string_collision.is_none(),
            "a stored element shares {scalar_collision:?}/{string_collision:?} with the refusal's \
             own fixed vocabulary"
        );
        db.record_admission(&minted.record)
            .await
            .expect("the fixture is valid JSON, so the column CHECK admits it");

        let err = admit(&db, &minted.token, UNRELATED_REQUEST, "art-1", "main", 5)
            .await
            .expect_err("an undecodable ancestry is a refusal");
        let rendered = rendered_chain(&err);
        // Positive control: the rendering IS non-vacuous, so the absences below cannot pass
        // merely because nothing was rendered.
        assert!(
            rendered.contains("definition_ancestry"),
            "vacuous rendering: {rendered}"
        );
        assert!(
            !rendered.contains(ANCESTRY_SENTINEL),
            "the refusal echoed the scalar element of the stored column: {rendered}"
        );
        assert!(
            !rendered.contains(ANCESTRY_STRING_ELEMENT),
            "the refusal echoed the string element of the stored column: {rendered}"
        );
        let scalar_fragment = leaked_fragment(&rendered, ANCESTRY_SENTINEL, UNRELATED_REQUEST);
        assert!(
            scalar_fragment.is_none(),
            "the refusal rendered {scalar_fragment:?}, a fragment of the scalar element of the \
             stored column: {rendered}"
        );
        let string_fragment =
            leaked_fragment(&rendered, ANCESTRY_STRING_ELEMENT, UNRELATED_REQUEST);
        assert!(
            string_fragment.is_none(),
            "the refusal rendered {string_fragment:?}, a fragment of the string element of the \
             stored column: {rendered}"
        );
    }

    /// THE PREFIX LOCK. `wf-report` is a proper prefix of the granted `wf-report-extended`, so
    /// element equality and a containment test over the stored column disagree here — this pair is
    /// what separates the two implementations.
    ///
    /// Membership decodes the column into elements and compares them, so a substring match is not
    /// constructible on this path; the pair exists to DETECT a later swap of that comparison for a
    /// containment call, and it does not prevent one.
    ///
    /// Both directions run against the SAME lineage, because the refusal on its own is satisfied by
    /// an implementation that refuses every presentation.
    #[tokio::test]
    async fn admit_refuses_a_definition_that_is_a_prefix_of_the_granted_one() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-admit-prefix",
            "wf-report-extended",
            "art-1",
            "main",
            5,
            1,
        )
        .await
        .expect("mint and record");

        let err = match admit(&db, &minted.token, "wf-report", "art-1", "main", 5).await {
            Err(err) => err,
            Ok(record) => panic!("admitted a prefix of the granted definition: {record:?}"),
        };
        match err {
            AdmissionError::DefinitionNotInAncestry {
                requested_definition_id,
            } => assert_eq!(requested_definition_id, "wf-report"),
            other => panic!("got {other:?}"),
        }

        let admitted = admit(&db, &minted.token, "wf-report-extended", "art-1", "main", 5)
            .await
            .expect("the granted definition admits");
        assert_eq!(admitted, minted.record);
    }

    /// A definition id carrying a DOUBLE QUOTE is JSON-escaped in the stored column, so the
    /// decode-then-compare path sees a different byte sequence than the one the caller presents.
    /// The mint-side round-trip covers the encoding; this covers the ADMIT side.
    ///
    /// TWO near misses, because each pins a different half of the compared span. One diverges at
    /// index 0, ahead of the quoted region, and is refused whether the comparison reads the whole
    /// id or stops at the first escape — its job is the refusal itself, at equal length and equal
    /// scope. The other shares the escaped region byte for byte and diverges PAST the closing
    /// quote: a comparison truncated at the first escape agrees on the span it compared and admits
    /// it, which is what makes the bytes beyond the escape load-bearing.
    #[tokio::test]
    async fn admit_matches_a_quoted_definition_id_exactly() {
        let (_dir, db) = on_disk().await;
        let quoted = r#"wf-"report"-quoted"#;
        let near_miss = r#"xf-"report"-quoted"#;
        let after_quote_near_miss = r#"wf-"report"-quoted-extended"#;
        assert_eq!(
            quoted.len(),
            near_miss.len(),
            "equal length is what makes the first near miss a divergence in CONTENT rather than \
             in span"
        );
        assert!(
            after_quote_near_miss.starts_with(quoted),
            "the second near miss must agree through the closing quote, or it says nothing about \
             a comparison truncated at the first escape"
        );
        let minted = mint_and_record_root(&db, "wf-admit-quoted", quoted, "art-1", "main", 5, 1)
            .await
            .expect("mint and record");

        let admitted = admit(&db, &minted.token, quoted, "art-1", "main", 5)
            .await
            .expect("the granted quoted definition admits");
        assert_eq!(admitted, minted.record);
        // The admitted row still carries the id verbatim: a truncation at the escape would
        // shorten it here while the equality above stayed green.
        let ancestry: Vec<String> = serde_json::from_str(&admitted.definition_ancestry)
            .expect("ancestry must be valid JSON");
        assert_eq!(ancestry, vec![quoted.to_string()]);

        let err = match admit(&db, &minted.token, near_miss, "art-1", "main", 5).await {
            Err(err) => err,
            Ok(record) => panic!("admitted a near miss of the quoted definition: {record:?}"),
        };
        match err {
            AdmissionError::DefinitionNotInAncestry {
                requested_definition_id,
            } => assert_eq!(requested_definition_id, near_miss),
            other => panic!("got {other:?}"),
        }

        let err = match admit(
            &db,
            &minted.token,
            after_quote_near_miss,
            "art-1",
            "main",
            5,
        )
        .await
        {
            Err(err) => err,
            Ok(record) => panic!("admitted an id extending the quoted definition: {record:?}"),
        };
        match err {
            AdmissionError::DefinitionNotInAncestry {
                requested_definition_id,
            } => assert_eq!(requested_definition_id, after_quote_near_miss),
            other => panic!("got {other:?}"),
        }
    }

    #[tokio::test]
    async fn mint_and_record_round_trips_by_capability_hash() {
        let (dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-run-disk-1",
            "def-a",
            "art-1",
            "feature/x",
            17,
            1_700_000_000_000,
        )
        .await
        .expect("mint and record");
        drop(db);

        let reopened = AuditDb::open(
            dir.path().join("audit.db").to_str().expect("utf8"),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("reopen");
        let stored = read_back(&reopened, &minted).await;
        assert_eq!(stored.workflow_run_id, "wf-run-disk-1");
        assert_eq!(stored.artifact_id, "art-1");
        assert_eq!(stored.branch, "feature/x");
        assert_eq!(stored.snapshot, 17);
        assert_eq!(stored, minted.record);
    }

    /// A blank scope is refused by the writer and NOTHING is issued — a token whose
    /// admission never committed would be a credential with no grant behind it.
    #[tokio::test]
    async fn mint_and_record_refuses_a_blank_scope_and_issues_nothing() {
        let (_dir, db) = on_disk().await;
        // `MintedCapability` holds the secret and deliberately has no `Debug`, so the
        // Ok arm is destructured rather than unwrapped.
        let err = match mint_and_record_root(&db, "wf-blank", "def-a", "art-1", "  ", 1, 0).await {
            Err(err) => err,
            Ok(_) => panic!("a blank branch is not a scope"),
        };
        assert!(
            matches!(err, hylla_audit::AuditError::EmptyAdmissionScope { ref column } if column == "branch"),
            "got {err:?}"
        );
        assert_eq!(
            db.admission_by_capability_hash(&capability_hash(b"unused"))
                .await
                .expect("lookup"),
            AdmissionLineage::Absent
        );
    }

    /// Scans the columns the admission table ACTUALLY has, read back off the stored row —
    /// never a list maintained here. A hand-written list is blind to a column added later,
    /// and the forgotten column is exactly where a token would sit unseen.
    #[tokio::test]
    async fn mint_and_record_persists_no_column_containing_the_token() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(&db, "wf-run-disk-2", "def-a", "art-1", "main", 3, 42)
            .await
            .expect("mint and record");
        let cells = db
            .admission_cells("wf-run-disk-2")
            .await
            .expect("read the persisted admission row back");
        // Non-vacuity: an empty or short scan would pass the loop below without
        // reading a single stored byte.
        assert!(
            cells.len() >= 11,
            "the persisted row must be enumerated, got {cells:?}"
        );
        for (column, value) in &cells {
            assert!(
                !value.contains(&minted.token),
                "{column} leaked the capability token"
            );
        }
        // The digest IS persisted, so the scan is demonstrably reading real cells.
        let stored = read_back(&db, &minted).await;
        let digest = capability_hash(minted.token.as_bytes());
        assert_eq!(stored.capability_hash, digest);
        assert!(
            cells.iter().any(|(_, value)| value.contains(&digest)),
            "the scan never saw the stored digest: {cells:?}"
        );
    }

    #[tokio::test]
    async fn mint_and_record_twice_for_one_definition_yields_distinct_run_ids() {
        let (_dir, db) = on_disk().await;
        let first = mint_and_record_root(&db, "wf-run-disk-3a", "def-shared", "art", "main", 1, 1)
            .await
            .expect("first admission");
        let second = mint_and_record_root(&db, "wf-run-disk-3b", "def-shared", "art", "main", 1, 2)
            .await
            .expect("second admission");

        assert_ne!(first.record.workflow_run_id, second.record.workflow_run_id);
        assert_ne!(first.token, second.token);
        assert_eq!(
            read_back(&db, &first).await.workflow_run_id,
            "wf-run-disk-3a"
        );
        assert_eq!(
            read_back(&db, &second).await.workflow_run_id,
            "wf-run-disk-3b"
        );
    }

    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    /// FIPS 180-2 appendix B.2, the 448-bit two-block message. Transcribed, never computed here:
    /// an expectation derived from the function under test is not evidence about it.
    const FIPS_448_BIT_MESSAGE: &[u8] = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    const FIPS_448_BIT_SHA256: &str =
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";

    #[test]
    fn capability_hash_matches_published_vectors() {
        assert_eq!(capability_hash(b""), EMPTY_SHA256);
        assert_eq!(capability_hash(b"abc"), ABC_SHA256);
        assert_eq!(capability_hash(FIPS_448_BIT_MESSAGE), FIPS_448_BIT_SHA256);
    }

    /// A prefix-only hash passes every other clause here. Only a suffix-sensitive one passes this.
    #[test]
    fn capability_hash_consumes_the_final_byte() {
        let mut left = vec![b'p'; 200];
        let mut right = left.clone();
        left.push(0x00);
        right.push(0x01);
        assert_eq!(left[..200], right[..200]);
        assert_ne!(capability_hash(&left), capability_hash(&right));
    }

    #[test]
    fn capability_hash_is_lowercase_hex_64() {
        let digest = capability_hash(b"hylla-capability");
        assert_eq!(digest.len(), 64);
        let lowercase_hex = digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        assert!(lowercase_hex, "{digest}");
    }

    #[test]
    fn capability_hash_separates_distinct_inputs() {
        assert_ne!(capability_hash(b"agent-a"), capability_hash(b"agent-b"));
    }

    #[test]
    fn capability_hash_does_not_leak_preimage() {
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let input: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        let leading: String = input[..8].iter().map(|b| format!("{b:02x}")).collect();
        assert!(!capability_hash(&input).contains(&leading));
    }

    #[test]
    fn mint_root_admission_is_a_root() {
        let minted = mint_root_admission("wf-run-1", "def-a", "art", "main", 5, 1_700_000_000_000);
        assert_eq!(minted.record.root_workflow_run_id, "wf-run-1");
        assert_eq!(minted.record.workflow_run_id, "wf-run-1");
        assert_eq!(minted.record.parent_workflow_run_id, None);
        assert_eq!(minted.record.parent_agent_run_id, None);
        assert_eq!(minted.record.depth, 0);
        assert_eq!(minted.record.created_ms, 1_700_000_000_000);
        assert_eq!(minted.record.artifact_id, "art");
        assert_eq!(minted.record.branch, "main");
        assert_eq!(minted.record.snapshot, 5);
    }

    #[test]
    fn mint_root_admission_ancestry_round_trips_through_hostile_ids() {
        let hostile = r#"def-"a\b"#;
        let minted = mint_root_admission("wf-run-2", hostile, "art", "main", 1, 0);
        let ancestry: Vec<String> = serde_json::from_str(&minted.record.definition_ancestry)
            .expect("ancestry must be valid JSON");
        assert_eq!(ancestry, vec![hostile.to_string()]);
    }

    #[test]
    fn mint_root_admission_stores_the_hash_of_the_returned_token() {
        let minted = mint_root_admission("wf-run-3", "def-a", "art", "main", 1, 0);
        assert_eq!(
            minted.record.capability_hash,
            capability_hash(minted.token.as_bytes())
        );
    }

    #[test]
    fn mint_root_admission_token_is_not_the_run_id_and_never_repeats() {
        let first = mint_root_admission("wf-run-4", "def-a", "art", "main", 1, 0);
        let second = mint_root_admission("wf-run-4", "def-a", "art", "main", 1, 0);
        assert_ne!(first.token, "wf-run-4");
        assert_ne!(first.token, second.token);
        assert_ne!(first.record.capability_hash, second.record.capability_hash);
    }

    /// A child descends one level from its parent over the parent's exact scope, appends the
    /// resumed definition to the ancestry, and binds a token of its own.
    #[test]
    fn mint_resume_child_descends_one_level_over_the_parents_scope() {
        let root = mint_root_admission("wf-run-5", "def-a", "art", "main", 9, 0).record;
        let child = mint_resume_child(&root, "def-a", 5).expect("granted definition");
        assert_eq!(child.record.root_workflow_run_id, "wf-run-5");
        assert_eq!(
            child.record.parent_workflow_run_id.as_deref(),
            Some("wf-run-5")
        );
        assert_eq!(child.record.parent_agent_run_id, None);
        assert_eq!(child.record.depth, 1);
        assert_eq!(child.record.definition_ancestry, r#"["def-a","def-a"]"#);
        assert_eq!(
            (
                child.record.artifact_id.as_str(),
                child.record.branch.as_str(),
                child.record.snapshot
            ),
            ("art", "main", 9)
        );
        assert_eq!(child.record.created_ms, 5);
        assert_ne!(child.record.workflow_run_id, "wf-run-5");
        assert_eq!(
            child.record.capability_hash,
            capability_hash(child.token.as_bytes())
        );
        assert_ne!(child.record.capability_hash, root.capability_hash);
    }

    /// A child cannot widen what its lineage may run.
    #[test]
    fn mint_resume_child_refuses_a_definition_the_parent_never_granted() {
        let root = mint_root_admission("wf-run-6", "def-a", "art", "main", 9, 0).record;
        match mint_resume_child(&root, "def-b", 5) {
            Err(AdmissionError::DefinitionNotInAncestry {
                requested_definition_id,
            }) => assert_eq!(requested_definition_id, "def-b"),
            other => panic!("got {:?}", other.map(|m| m.record)),
        }
    }

    /// Stored depth declares no ceiling; the representation's own limit is a typed refusal,
    /// never a wrap to a negative depth.
    #[test]
    fn mint_resume_child_refuses_past_the_largest_depth() {
        let mut root = mint_root_admission("wf-run-7", "def-a", "art", "main", 9, 0).record;
        root.depth = i64::MAX;
        assert!(matches!(
            mint_resume_child(&root, "def-a", 5),
            Err(AdmissionError::DepthExhausted)
        ));
    }
}
