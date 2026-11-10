//! Queue defects against the real work store, with explicit external observations.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{BoardAliases, BoardNames, shipped_board_queue};
use hylla_work::queue_holes::{HoleEvidence, HoleSource, HoleState, QueueHolesError};
use hylla_work::{Author, DeclaredColumns, NewCard, QueueRules, Reader, Sight, WorkGraph};

/// A handle on `work.db` fenced by its own `settings.db` connection beside it,
/// opened as every process opens it, so a second handle's board write waits
/// its turn on the settings fence instead of failing on it.
async fn open_work(path: &camino::Utf8Path, cascade: &Cascade) -> WorkGraph {
    let declared = hylla_config::resolve_storage_write_contention(cascade).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(path, cascade)
        .await
        .expect("real adapter")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

#[tokio::test]
async fn structural_unassigned_uses_current_privacy_and_refuses_absent_queue() {
    let dir = tempfile::tempdir().expect("owned data");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let work = open_work(&path, &cascade).await;
    let developer = Author::new("human").expect("developer");
    let queue = shipped_board_queue().expect("queue");
    let eligible = queue.eligible_columns[0].clone();
    let columns = DeclaredColumns::new([eligible.as_str(), "outside"]).expect("columns");
    for (key, column, author) in [
        ("eligible", eligible.as_str(), Author::new("orch").unwrap()),
        ("developer", "outside", developer.clone()),
    ] {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author,
                title: key.to_owned(),
                column: column.to_owned(),
                body: "actual stored card".to_owned(),
                to: vec![],
            },
            &columns,
        )
        .await
        .expect("card");
    }
    let names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::new(),
        },
        vec![],
    );
    let now = time::OffsetDateTime::now_utc();
    let visible = Sight::new(Reader::Agent, BTreeSet::new());
    let rules = QueueRules {
        queue: &queue,
        sight: &visible,
        names: &names,
    };
    let read = work
        .queue_holes(
            Some(rules),
            &developer,
            now,
            |_, _| panic!("no deleted cards"),
            |_, _| panic!("no assignments"),
        )
        .await
        .unwrap();
    assert_eq!(read.rows.len(), 2);
    assert!(read.rows.iter().any(|r| r.card_key == "eligible"
        && r.state == HoleState::Unassigned
        && r.source == HoleSource::Column));
    assert!(
        read.rows
            .iter()
            .any(|r| r.card_key == "developer" && r.source == HoleSource::FirstAuthor)
    );
    let private_now = Sight::new(Reader::Agent, BTreeSet::from([eligible]));
    let hidden = work
        .queue_holes(
            Some(QueueRules {
                sight: &private_now,
                ..rules
            }),
            &developer,
            now,
            |_, _| panic!("no deleted cards"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .unwrap();
    assert_eq!(hidden.rows.len(), 1);
    assert_eq!(hidden.rows[0].card_key, "developer");
    assert!(matches!(
        work.queue_holes(
            None,
            &developer,
            now,
            |_, _| Ok(None),
            |_, _| Ok(HoleEvidence::default())
        )
        .await,
        Err(QueueHolesError::QueueAbsent)
    ));
}

struct Fixture {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    queue: hylla_settings::BoardQueue,
    sight: Sight,
    names: BoardNames,
    limits: hylla_work::WorkLimits,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).unwrap());
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
        let work = open_work(&path, &cascade).await;
        let mut queue = shipped_board_queue().unwrap();
        queue.triggers.clear();
        Self {
            _dir: dir,
            work,
            queue,
            sight: Sight::new(Reader::Agent, BTreeSet::new()),
            names: BoardNames::new(
                BoardAliases {
                    aliases: BTreeMap::new(),
                },
                vec![],
            ),
            limits: hylla_work::WorkLimits::resolve(&cascade).unwrap(),
        }
    }
    fn rules(&self) -> QueueRules<'_> {
        QueueRules {
            queue: &self.queue,
            sight: &self.sight,
            names: &self.names,
        }
    }
    async fn assigned(
        &self,
        key: &str,
        finished: bool,
    ) -> (hylla_work::WorkNode, hylla_work::Assignment) {
        self.assigned_in(key, &self.queue.eligible_columns[0], "worker", finished)
            .await
    }
    async fn assigned_in(
        &self,
        key: &str,
        column: &str,
        assignee: &str,
        finished: bool,
    ) -> (hylla_work::WorkNode, hylla_work::Assignment) {
        let columns = DeclaredColumns::new([column]).unwrap();
        let card = self
            .work
            .create_card(
                NewCard {
                    key: key.into(),
                    author: Author::new("orch").unwrap(),
                    title: key.into(),
                    column: column.into(),
                    body: "stored".into(),
                    to: vec![],
                },
                &columns,
            )
            .await
            .unwrap();
        let means = if finished {
            hylla_settings::QueueStateMeans::Finished
        } else {
            hylla_settings::QueueStateMeans::Waiting
        };
        let assignment = self
            .work
            .assignment_set(
                hylla_work::AssignmentSet {
                    card: card.id.clone(),
                    duty: None,
                    owner: Some("orch".into()),
                    assignee: Some(assignee.into()),
                    rank: Some(1),
                    state: self
                        .queue
                        .states
                        .iter()
                        .find(|s| s.means == means)
                        .unwrap()
                        .name
                        .clone(),
                    blocked_by: vec![],
                    scope: "scope".into(),
                    author: Author::new("orch").unwrap(),
                },
                None,
                self.rules(),
                &[assignee.into()],
                &self.limits,
            )
            .await
            .unwrap();
        (card, assignment)
    }
}

/// A row its assignee has come to mean the queue's own name can never get a line, so
/// the queue's holes say so, wherever it stands, naming who to tell: its owner, else
/// the holder. Finished, out of sight or held by someone else, it is no hole of this
/// kind.
#[tokio::test]
async fn a_row_the_queues_name_holds_is_a_hole() {
    let mut f = Fixture::new().await;
    let (eligible, _) = f.assigned("named-eligible", false).await;
    let (outside, _) = f
        .assigned_in("named-outside", "outside", "worker", false)
        .await;
    f.assigned("named-finished", true).await;
    f.assigned_in(
        "someone-else",
        &f.queue.eligible_columns[0].clone(),
        "other",
        false,
    )
    .await;
    let (unowned, _) = f.assigned("named-unowned", false).await;
    let row = f
        .work
        .assignment(&unowned.id, None)
        .await
        .unwrap()
        .expect("its row");
    f.work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: unowned.id.clone(),
                duty: None,
                owner: None,
                assignee: Some("worker".into()),
                rank: Some(9),
                state: row.record.state.clone(),
                blocked_by: vec![],
                scope: "scope".into(),
                author: Author::new("orch").unwrap(),
            },
            Some(row.version),
            f.rules(),
            &["worker".into()],
            &f.limits,
        )
        .await
        .unwrap();
    f.queue.writes_as = "worker".to_owned();
    f.queue.holds_by = "lead".to_owned();

    let developer = Author::new("human").unwrap();
    let now = time::OffsetDateTime::now_utc();
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &developer,
            now,
            |_, _| panic!("no deleted cards"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .unwrap();
    let found: BTreeMap<&str, &hylla_work::queue_holes::QueueHole> = read
        .rows
        .iter()
        .filter(|r| r.state == HoleState::QueueName)
        .map(|r| (r.card_key.as_str(), r))
        .collect();
    assert_eq!(
        found.keys().copied().collect::<Vec<_>>(),
        ["named-eligible", "named-outside", "named-unowned"],
        "{read:?}"
    );
    let named = found["named-eligible"];
    assert_eq!(named.source, HoleSource::Assignment);
    assert_eq!(named.assignee.as_deref(), Some("worker"));
    assert_eq!(named.escalate_to, "orch", "its owner");
    assert_eq!(
        found["named-unowned"].escalate_to, "lead",
        "no owner: the holder"
    );

    let hiding = Sight::new(
        Reader::Agent,
        BTreeSet::from([eligible.column.unwrap(), outside.column.unwrap()]),
    );
    let hidden = f
        .work
        .queue_holes(
            Some(QueueRules {
                sight: &hiding,
                ..f.rules()
            }),
            &developer,
            now,
            |_, _| panic!("no deleted cards"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .unwrap();
    assert!(
        !hidden.rows.iter().any(|r| r.state == HoleState::QueueName),
        "{hidden:?}"
    );
}

#[tokio::test]
async fn finished_deleted_needs_no_placement_and_current_private_needs_no_evidence() {
    let f = Fixture::new().await;
    let (done, _) = f.assigned("finished-gone", true).await;
    f.work.delete_card(&done).await.unwrap();
    let (private, _) = f.assigned("private-now", false).await;
    let sight = Sight::new(Reader::Agent, BTreeSet::from([private.column.unwrap()]));
    let read = f
        .work
        .queue_holes(
            Some(QueueRules {
                sight: &sight,
                ..f.rules()
            }),
            &Author::new("human").unwrap(),
            time::OffsetDateTime::now_utc(),
            |_, _| panic!("finished deletion excluded"),
            |_, _| panic!("private evidence forbidden"),
        )
        .await
        .unwrap();
    assert!(read.rows.is_empty());
    assert!(read.unknown_evidence.is_empty());
}

#[tokio::test]
async fn recent_owner_rank_edit_does_not_invent_assignee_activity() {
    use hylla_work::queue_holes::{MissingObservation, Observed};
    let f = Fixture::new().await;
    let (card, was) = f.assigned("owner-edit", false).await;
    f.work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: card.id,
                duty: None,
                owner: Some("another-owner".into()),
                assignee: was.record.assignee,
                rank: Some(7),
                state: was.record.state,
                blocked_by: vec![],
                scope: "owner changed rank".into(),
                author: Author::new("orch").unwrap(),
            },
            Some(was.version),
            f.rules(),
            &["worker".into()],
            &f.limits,
        )
        .await
        .unwrap();
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            time::OffsetDateTime::now_utc(),
            |_, _| panic!("live"),
            |_, head| {
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    last_write_or_ack: Observed::Known(None),
                    ..HoleEvidence::default()
                })
            },
        )
        .await
        .unwrap();
    assert!(
        read.unknown_evidence
            .iter()
            .any(|u| u.observation == MissingObservation::ActualWriteOrAck)
    );
    assert!(!read.rows.iter().any(|r| r.state == HoleState::NoSignal));
}

#[tokio::test]
async fn old_offer_survives_recent_owner_rank_edit_without_actual_signal() {
    use hylla_work::queue_holes::{HolderStatus, MissingObservation, Observed};
    let mut f = Fixture::new().await;
    f.queue.triggers = vec![hylla_settings::QueueTrigger::Assigned];
    let (card, was) = f.assigned("old-offer", false).await;
    let offer = was
        .record
        .offer
        .clone()
        .expect("real handover must create an offer");
    let offered_at =
        time::OffsetDateTime::parse(&offer.at, &time::format_description::well_known::Rfc3339)
            .unwrap();
    let edited = f
        .work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: card.id.clone(),
                duty: None,
                owner: Some("another-owner".into()),
                assignee: was.record.assignee.clone(),
                rank: Some(7),
                state: was.record.state.clone(),
                blocked_by: vec![],
                scope: "owner changed rank".into(),
                author: Author::new("orch").unwrap(),
            },
            Some(was.version),
            f.rules(),
            &["worker".into()],
            &f.limits,
        )
        .await
        .unwrap();
    assert_eq!(edited.record.offer.as_ref(), Some(&offer));
    let edited_at = time::OffsetDateTime::parse(
        &edited.record.at,
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let quiet = time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    let now = offered_at + quiet;
    assert!(
        edited_at > offered_at,
        "setup needs distinct production clock timestamps"
    );
    assert!(
        edited_at <= now && now - edited_at < quiet,
        "owner/rank edit must be recent"
    );
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            now,
            |_, _| panic!("live"),
            |assignment, head| {
                assert_eq!(assignment.version, edited.version);
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    holder: Observed::Known(HolderStatus::Present),
                    last_write_or_ack: Observed::Known(None),
                    pending: Observed::Known(vec![]),
                })
            },
        )
        .await
        .unwrap();
    assert!(read.unknown_evidence.is_empty());
    assert!(
        !read
            .unknown_evidence
            .iter()
            .any(|u| u.observation == MissingObservation::ActualWriteOrAck)
    );
    assert_eq!(read.rows.len(), 2);
    for (state, source) in [
        (
            HoleState::NoSignal,
            HoleSource::NoActualSignal {
                offer: offer.line.clone(),
            },
        ),
        (
            HoleState::NotStarted,
            HoleSource::Offer {
                line: offer.line.clone(),
            },
        ),
    ] {
        let rows: Vec<_> = read.rows.iter().filter(|r| r.state == state).collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, source);
        assert_eq!(rows[0].source_at.as_deref(), Some(offer.at.as_str()));
        assert_eq!(rows[0].assignment_id.as_ref(), Some(&edited.id));
        assert_eq!(rows[0].owner.as_deref(), Some("another-owner"));
    }
    let fresh = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            now,
            |_, _| panic!("live"),
            |_, head| {
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    holder: Observed::Known(HolderStatus::Present),
                    last_write_or_ack: Observed::Known(Some(
                        hylla_work::queue_holes::ActualSignal {
                            at: edited_at,
                            node: card.id.clone(),
                        },
                    )),
                    pending: Observed::Known(vec![]),
                })
            },
        )
        .await
        .unwrap();
    assert!(!fresh.rows.iter().any(|r| r.state == HoleState::NoSignal));
    assert!(fresh.rows.iter().any(|r| r.state == HoleState::NotStarted));
}

#[tokio::test]
async fn current_alias_rank_ties_disappear_when_one_card_becomes_private() {
    let mut f = Fixture::new().await;
    let first_column = f.queue.eligible_columns[0].clone();
    let second_column = "second-eligible".to_owned();
    f.queue.eligible_columns.push(second_column.clone());
    let (_, first) = f
        .assigned_in("visible-tie", &first_column, "worker-old", false)
        .await;
    let (_, second) = f
        .assigned_in("hidden-tie", &second_column, "worker", false)
        .await;
    assert_eq!(first.record.assignee.as_deref(), Some("worker-old"));
    assert_eq!(second.record.assignee.as_deref(), Some("worker"));
    assert_eq!(first.record.rank, second.record.rank);
    f.names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::from([("worker-old".into(), "worker".into())]),
        },
        vec![],
    );
    let human = Author::new("human").unwrap();
    let now = time::OffsetDateTime::now_utc();
    let visible = f
        .work
        .queue_holes(
            Some(f.rules()),
            &human,
            now,
            |_, _| panic!("live"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .unwrap();
    let ties: Vec<_> = visible
        .rows
        .iter()
        .filter(|r| r.state == HoleState::RankTied)
        .collect();
    assert_eq!(ties.len(), 2);
    for (key, assignment) in [("visible-tie", &first), ("hidden-tie", &second)] {
        let tie = ties.iter().find(|r| r.card_key == key).unwrap();
        assert_eq!(tie.assignment_id.as_ref(), Some(&assignment.id));
        assert_eq!(tie.assignee.as_deref(), Some("worker"));
        assert_eq!(tie.source, HoleSource::Assignment);
    }
    let private = Sight::new(Reader::Agent, BTreeSet::from([second_column]));
    let mut probed = Vec::new();
    let hidden = f
        .work
        .queue_holes(
            Some(QueueRules {
                sight: &private,
                ..f.rules()
            }),
            &human,
            now,
            |_, _| panic!("live"),
            |assignment, _| {
                assert_eq!(
                    assignment.id, first.id,
                    "hidden assignment must not reach evidence producer"
                );
                probed.push(assignment.id.clone());
                Ok(HoleEvidence::default())
            },
        )
        .await
        .unwrap();
    assert_eq!(probed, vec![first.id.clone()]);
    assert!(
        hidden.rows.is_empty(),
        "one visible ranked assignment has no tie or hidden-work row"
    );
    assert_eq!(hidden.unknown_evidence.len(), 3);
    assert!(
        hidden
            .unknown_evidence
            .iter()
            .all(|u| u.card_key == "visible-tie" && u.assignment_id == first.id)
    );
}

#[tokio::test]
async fn source_time_and_identity_survive_observation_and_snapshot_mismatch_refuses() {
    use hylla_work::queue_holes::{ActualSignal, HolderStatus, Observed, UnreceivedItem};
    let f = Fixture::new().await;
    let (card, _) = f.assigned("source", false).await;
    let now = time::OffsetDateTime::now_utc();
    let old = now - time::Duration::seconds(i64::from(f.queue.quiet_seconds) + 60);
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            now,
            |_, _| panic!("live"),
            |_, head| {
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    holder: Observed::Known(HolderStatus::Present),
                    last_write_or_ack: Observed::Known(Some(ActualSignal {
                        at: old,
                        node: card.id.clone(),
                    })),
                    pending: Observed::Known(vec![UnreceivedItem {
                        item: card.id.clone(),
                        sent_at: old,
                    }]),
                })
            },
        )
        .await
        .unwrap();
    // Something is pending, so this session is `quiet` and never `no_signal`.
    assert!(!read.rows.iter().any(|r| r.state == HoleState::NoSignal));
    let silent = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            now,
            |_, _| panic!("live"),
            |_, head| {
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    holder: Observed::Known(HolderStatus::Present),
                    last_write_or_ack: Observed::Known(Some(ActualSignal {
                        at: old,
                        node: card.id.clone(),
                    })),
                    pending: Observed::Known(vec![]),
                })
            },
        )
        .await
        .unwrap();
    for row in [
        read.rows
            .iter()
            .find(|r| r.state == HoleState::Quiet)
            .unwrap(),
        silent
            .rows
            .iter()
            .find(|r| r.state == HoleState::NoSignal)
            .unwrap(),
    ] {
        assert_eq!(
            row.source_at.as_deref(),
            Some(
                old.format(&time::format_description::well_known::Rfc3339)
                    .unwrap()
                    .as_str()
            )
        );
        assert_ne!(row.source_at.as_deref(), Some(row.observed_at.as_str()));
    }
    assert!(silent.rows.iter().any(|r| r.source
        == HoleSource::Signal {
            node: card.id.clone()
        }));
    let pending: Vec<_> = read
        .rows
        .iter()
        .filter(|r| r.state == HoleState::Quiet)
        .collect();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].source,
        HoleSource::Pending {
            item: card.id.clone()
        }
    );
    assert_eq!(pending[0].card_key, "source");
    let stale = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            now,
            |_, _| panic!("live"),
            |_, _| {
                Ok(HoleEvidence {
                    last_write_or_ack: Observed::Known(None),
                    ..HoleEvidence::default()
                })
            },
        )
        .await;
    assert!(matches!(
        stale,
        Err(QueueHolesError::EvidenceSnapshotMismatch)
    ));
}

#[tokio::test]
async fn deleted_placement_requires_stored_identity_revision_and_pin() {
    use hylla_work::queue_holes::LastCardPlacement;
    let f = Fixture::new().await;
    let (original, _) = f.assigned("deleted", false).await;
    let revised = f
        .work
        .revise(&original, Author::new("orch").unwrap(), "revised body")
        .await
        .unwrap();
    let earlier_closed_at = f.work.high_water().await.unwrap();
    let columns =
        DeclaredColumns::new([original.column.as_deref().unwrap(), "moved-public"]).unwrap();
    let card = f
        .work
        .move_card(
            &revised,
            Author::new("orch").unwrap(),
            "moved-public",
            &columns,
        )
        .await
        .unwrap();
    let revised_closed_at = f.work.high_water().await.unwrap();
    assert_ne!(original.uuid, revised.uuid);
    assert_ne!(revised.uuid, card.uuid);
    let pin_before = revised_closed_at;
    f.work.delete_card(&card).await.unwrap();
    let closed_at = f.work.high_water().await.unwrap();
    let valid = LastCardPlacement {
        card: card.id.clone(),
        card_key: "deleted".into(),
        column: card.column.clone(),
        version: card.uuid,
        closed_at,
        read_at: closed_at,
    };
    let human = Author::new("human").unwrap();
    let now = time::OffsetDateTime::now_utc();
    let accepted = f
        .work
        .queue_holes(
            Some(f.rules()),
            &human,
            now,
            |_, _| Ok(Some(valid.clone())),
            |_, _| panic!("deleted"),
        )
        .await
        .unwrap();
    assert_eq!(accepted.rows.len(), 1);
    assert_eq!(accepted.rows[0].state, HoleState::CardGone);
    assert_eq!(
        accepted.rows[0].source,
        HoleSource::LastPlacement {
            card: card.id.clone(),
            version: card.uuid,
            closed_at,
        }
    );
    for bad in [
        LastCardPlacement {
            version: original.uuid,
            column: original.column.clone(),
            closed_at: earlier_closed_at,
            ..valid.clone()
        },
        LastCardPlacement {
            version: revised.uuid,
            column: revised.column.clone(),
            closed_at: revised_closed_at,
            ..valid.clone()
        },
        LastCardPlacement {
            version: revised.uuid,
            ..valid.clone()
        },
        LastCardPlacement {
            card_key: "public-alias".into(),
            ..valid.clone()
        },
        LastCardPlacement {
            column: Some("public".into()),
            ..valid.clone()
        },
        LastCardPlacement {
            version: uuid::Uuid::new_v4(),
            ..valid.clone()
        },
        LastCardPlacement {
            card: f
                .work
                .id_for(hylla_work::WorkNodeKind::Card, "another")
                .unwrap(),
            ..valid.clone()
        },
        LastCardPlacement {
            read_at: pin_before,
            ..valid.clone()
        },
        LastCardPlacement {
            closed_at: pin_before,
            ..valid.clone()
        },
    ] {
        assert!(matches!(
            f.work
                .queue_holes(
                    Some(f.rules()),
                    &human,
                    now,
                    |_, _| Ok(Some(bad.clone())),
                    |_, _| panic!("must refuse first")
                )
                .await,
            Err(QueueHolesError::LastPlacementMismatch)
        ));
    }
    let hidden = Sight::new(Reader::Agent, BTreeSet::from([card.column.unwrap()]));
    let read = f
        .work
        .queue_holes(
            Some(QueueRules {
                sight: &hidden,
                ..f.rules()
            }),
            &human,
            now,
            |_, _| Ok(Some(valid.clone())),
            |_, _| panic!("private"),
        )
        .await
        .unwrap();
    assert!(read.rows.is_empty());
}

#[tokio::test]
async fn evidence_receives_captured_head_even_when_another_handle_writes() {
    let f = Fixture::new().await;
    let (card, _) = f.assigned("captured", false).await;
    let before = f.work.high_water().await.unwrap();
    let path = Utf8PathBuf::from_path_buf(f._dir.path().join("work.db")).unwrap();
    let column = card.column.clone().unwrap();
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            time::OffsetDateTime::now_utc(),
            |_, _| panic!("live"),
            |_, head| {
                assert_eq!(head.at(), before);
                let path = path.clone();
                let column = column.clone();
                let thread_card = card.clone();
                std::thread::spawn(move || {
                    tokio::runtime::Runtime::new()
                        .unwrap()
                        .block_on(async move {
                            let mut cascade = Cascade::new();
                            cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).unwrap());
                            cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).unwrap());
                            let writer = open_work(&path, &cascade).await;
                            writer
                                .revise(&thread_card, Author::new("another").unwrap(), "later body")
                                .await
                                .unwrap();
                            writer
                                .create_card(
                                    NewCard {
                                        key: "later-card".into(),
                                        author: Author::new("human").unwrap(),
                                        title: "later".into(),
                                        column: column.clone(),
                                        body: "later".into(),
                                        to: vec![],
                                    },
                                    &DeclaredColumns::new([column.as_str()]).unwrap(),
                                )
                                .await
                                .unwrap();
                        });
                })
                .join()
                .unwrap();
                assert_eq!(head.node(&card.id).unwrap().body, "stored");
                assert_eq!(head.key(&card.id).unwrap(), "captured");
                assert!(
                    !head.ids_contains(
                        &f.work
                            .id_for(hylla_work::WorkNodeKind::Card, "later-card")
                            .unwrap()
                    )
                );
                Ok(HoleEvidence::default())
            },
        )
        .await
        .unwrap();
    assert!(f.work.high_water().await.unwrap() > before);
    assert!(!read.rows.iter().any(|r| r.card_key == "later-card"));
}

fn comment_as(who: &str, body: &str, to: &[&str]) -> hylla_work::NewWorkNode {
    hylla_work::NewWorkNode {
        kind: hylla_work::WorkNodeKind::Comment,
        key: uuid::Uuid::new_v4().to_string(),
        author: Author::new(who).unwrap(),
        body: body.to_owned(),
        to: to.iter().map(|name| (*name).to_owned()).collect(),
    }
}

/// A clock read before the head would see this write as coming from the future
/// and refuse the whole read, on any board busy enough to be worth reading.
#[tokio::test]
async fn a_write_landing_as_the_clock_runs_is_after_the_head_and_refuses_nothing() {
    use hylla_work::queue_holes::fresh_signal;
    let f = Fixture::new().await;
    let (card, _) = f.assigned("busy", false).await;
    let before = f.work.high_water().await.unwrap();
    let path = Utf8PathBuf::from_path_buf(f._dir.path().join("work.db")).unwrap();
    let names = vec!["worker".to_owned()];
    let quiet = time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    let on = card.id.clone();
    let read = f
        .work
        .board_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            || {
                let now = time::OffsetDateTime::now_utc();
                std::thread::spawn(move || {
                    tokio::runtime::Runtime::new()
                        .unwrap()
                        .block_on(async move {
                            let mut cascade = Cascade::new();
                            cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).unwrap());
                            cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).unwrap());
                            let writer = open_work(&path, &cascade).await;
                            writer
                                .create(
                                    comment_as("worker", "landed as the clock ran", &[]),
                                    &[(hylla_work::WorkEdgeKind::On, on)],
                                )
                                .await
                                .unwrap();
                        });
                })
                .join()
                .unwrap();
                now
            },
            |_, head, now| {
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    last_write_or_ack: fresh_signal(head, &names, &f.sight, now, quiet)?,
                    ..HoleEvidence::default()
                })
            },
        )
        .await
        .expect("a later write is not evidence from the future");
    assert_eq!(read.snapshot, before);
    assert!(f.work.high_water().await.unwrap() > before);
}

/// A deleted card's row comes from the card's own stored history, and is
/// authorized against the column it last stood in as that column is declared now.
#[tokio::test]
async fn the_wired_read_places_a_deleted_card_from_its_history() {
    let f = Fixture::new().await;
    let (original, assignment) = f.assigned("deleted", false).await;
    let revised = f
        .work
        .revise(&original, Author::new("orch").unwrap(), "revised body")
        .await
        .unwrap();
    f.work.delete_card(&revised).await.unwrap();
    let closed_at = f.work.high_water().await.unwrap();
    let human = Author::new("human").unwrap();
    let read = f
        .work
        .board_holes(
            Some(f.rules()),
            &human,
            time::OffsetDateTime::now_utc,
            |_, _, _| panic!("a deleted card has no evidence"),
        )
        .await
        .unwrap();
    assert_eq!(read.rows.len(), 1, "{:?}", read.rows);
    assert_eq!(read.rows[0].state, HoleState::CardGone);
    assert_eq!(read.rows[0].card_key, "deleted");
    assert_eq!(read.rows[0].assignment_id.as_ref(), Some(&assignment.id));
    assert_eq!(
        read.rows[0].source,
        HoleSource::LastPlacement {
            card: revised.id.clone(),
            version: revised.uuid,
            closed_at,
        }
    );

    let private = Sight::new(Reader::Agent, BTreeSet::from([revised.column.unwrap()]));
    let hidden = f
        .work
        .board_holes(
            Some(QueueRules {
                sight: &private,
                ..f.rules()
            }),
            &human,
            time::OffsetDateTime::now_utc,
            |_, _, _| panic!("a deleted card has no evidence"),
        )
        .await
        .unwrap();
    assert!(hidden.rows.is_empty(), "{:?}", hidden.rows);
    assert!(matches!(
        f.work
            .board_holes(None, &human, time::OffsetDateTime::now_utc, |_, _, _| {
                panic!("no queue to read")
            })
            .await,
        Err(QueueHolesError::QueueAbsent)
    ));
}

/// What counts as a session's own recent act: a comment it wrote or a Received
/// receipt it gave, each only where the reader may see it. Nothing fresh is
/// Unknown, never "no signal".
#[tokio::test]
async fn a_fresh_signal_is_real_visible_and_never_inferred() {
    use hylla_work::ReceiptStage;
    use hylla_work::queue_holes::{Observed, fresh_signal};
    let f = Fixture::new().await;
    let eligible = f.queue.eligible_columns[0].clone();
    let (public, _) = f.assigned_in("public", &eligible, "worker", false).await;
    let (vault, _) = f
        .assigned_in("vault", "vault-column", "worker", false)
        .await;
    let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    let worker = Author::new("worker").unwrap();
    let names = vec!["worker".to_owned()];
    let quiet = time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    let on = |card: &hylla_work::WorkNode| [(hylla_work::WorkEdgeKind::On, card.id.clone())];

    let head = f.work.head().await.unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert!(
        matches!(
            fresh_signal(&head, &names, &sight, now, quiet).unwrap(),
            Observed::Unknown
        ),
        "the assignment row and the card row are not its acts"
    );

    let mine = f
        .work
        .create(comment_as("worker", "in the vault", &[]), &on(&vault))
        .await
        .unwrap();
    let hidden = f
        .work
        .create(comment_as("orch", "in the vault", &["worker"]), &on(&vault))
        .await
        .unwrap();
    f.work
        .record_receipt(&hidden.id, &worker, ReceiptStage::Received)
        .await
        .unwrap();
    let head = f.work.head().await.unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert!(
        matches!(
            fresh_signal(&head, &names, &sight, now, quiet).unwrap(),
            Observed::Unknown
        ),
        "a private comment and a private ack say nothing"
    );
    let everyone = Sight::new(Reader::Agent, BTreeSet::new());
    assert!(
        matches!(
            fresh_signal(&head, &names, &everyone, now, quiet).unwrap(),
            Observed::Known(Some(_))
        ),
        "the control: the same facts seen {}",
        mine.id
    );

    let item = f
        .work
        .create(comment_as("orch", "for you", &["worker"]), &on(&public))
        .await
        .unwrap();
    f.work
        .record_receipt(&item.id, &worker, ReceiptStage::Delivered)
        .await
        .unwrap();
    let head = f.work.head().await.unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert!(
        matches!(
            fresh_signal(&head, &names, &sight, now, quiet).unwrap(),
            Observed::Unknown
        ),
        "delivered is not received"
    );

    let received = f
        .work
        .record_receipt(&item.id, &worker, ReceiptStage::Received)
        .await
        .unwrap();
    let head = f.work.head().await.unwrap();
    let now = time::OffsetDateTime::now_utc();
    match fresh_signal(&head, &names, &sight, now, quiet).unwrap() {
        Observed::Known(Some(signal)) => assert_eq!(signal.node, received.node.id),
        other => panic!("a fresh ack: {other:?}"),
    }
    assert!(
        matches!(
            fresh_signal(&head, &names, &sight, now + quiet, quiet).unwrap(),
            Observed::Unknown
        ),
        "an old signal does not say the session is silent"
    );

    let said = f
        .work
        .create(
            comment_as("worker-old", "under my older name", &[]),
            &on(&public),
        )
        .await
        .unwrap();
    let head = f.work.head().await.unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert!(
        matches!(
            fresh_signal(&head, &["nobody".to_owned()], &sight, now, quiet).unwrap(),
            Observed::Unknown
        ),
        "another session's act is not this one's"
    );
    match fresh_signal(
        &head,
        &["worker".to_owned(), "worker-old".to_owned()],
        &sight,
        now,
        quiet,
    )
    .unwrap()
    {
        Observed::Known(Some(signal)) => assert_eq!(signal.node, said.id),
        other => panic!("an alias is the same session: {other:?}"),
    }
}

#[tokio::test]
async fn receipt_signals_keep_alias_identity_time_and_direct_card_visibility() {
    use hylla_work::ReceiptStage;
    use hylla_work::queue_holes::{Observed, fresh_signal};

    let f = Fixture::new().await;
    let (card, _) = f
        .assigned_in("receipt-card", "vault-column", "worker", false)
        .await;
    let worker = Author::new("worker-old").unwrap();
    let names = ["worker".to_owned(), "worker-old".to_owned()];
    let quiet = time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    let hidden = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    for stage in [ReceiptStage::Pushed, ReceiptStage::Delivered] {
        f.work
            .record_receipt(&card.id, &worker, stage)
            .await
            .unwrap();
    }
    f.work
        .record_receipt(
            &card.id,
            &Author::new("foreign").unwrap(),
            ReceiptStage::Received,
        )
        .await
        .unwrap();
    let head = f.work.head().await.unwrap();
    assert!(matches!(
        fresh_signal(
            &head,
            &names,
            &f.sight,
            time::OffsetDateTime::now_utc(),
            quiet
        )
        .unwrap(),
        Observed::Unknown
    ));

    let pin = head.at();
    let received = f
        .work
        .record_receipt(&card.id, &worker, ReceiptStage::Received)
        .await
        .unwrap();
    assert_eq!(
        f.work.high_water().await.unwrap(),
        pin,
        "reading never changes the graph mark"
    );
    let head = f.work.head().await.unwrap();
    assert!(head.ids_of(hylla_work::WorkNodeKind::Receipt).is_empty());
    let receipt = head
        .receipts()
        .unwrap()
        .find(|row| row.id == received.node.id)
        .unwrap();
    let at =
        time::OffsetDateTime::parse(&receipt.at, &time::format_description::well_known::Rfc3339)
            .unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert!(matches!(
        fresh_signal(&head, &names, &hidden, now, quiet).unwrap(),
        Observed::Unknown
    ));
    assert!(matches!(
        fresh_signal(&head, &["worker".to_owned()], &f.sight, now, quiet).unwrap(),
        Observed::Unknown
    ));
    match fresh_signal(&head, &names, &f.sight, now, quiet).unwrap() {
        Observed::Known(Some(signal)) => {
            assert_eq!(signal.node, receipt.id);
            assert_eq!(signal.at, at);
        }
        other => panic!("the visible receipt under the old name: {other:?}"),
    }
    assert!(matches!(
        fresh_signal(&head, &names, &f.sight, at + quiet, quiet).unwrap(),
        Observed::Unknown
    ));
}

#[tokio::test]
async fn receipt_signals_use_captured_metadata_and_refuse_uncaptured_history() {
    use hylla_work::queue_holes::{Observed, fresh_signal};
    use hylla_work::{ReceiptStage, WorkError};

    let f = Fixture::new().await;
    let (card, _) = f.assigned("captured-receipt", false).await;
    let item = f
        .work
        .create(
            comment_as("orch", "read this", &["worker"]),
            &[(hylla_work::WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .unwrap();
    let before = f.work.head().await.unwrap();
    let names = ["worker".to_owned()];
    let quiet = time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    let received = f
        .work
        .record_receipt(
            &item.id,
            &Author::new("worker").unwrap(),
            ReceiptStage::Received,
        )
        .await
        .unwrap();
    let after = f.work.head().await.unwrap();
    assert_eq!(before.at(), after.at(), "metadata has its own revision");
    assert_eq!(before.receipts().unwrap().count(), 0);
    let now = time::OffsetDateTime::now_utc();
    assert!(matches!(
        fresh_signal(&before, &names, &f.sight, now, quiet).unwrap(),
        Observed::Unknown
    ));
    match fresh_signal(&after, &names, &f.sight, now, quiet).unwrap() {
        Observed::Known(Some(signal)) => assert_eq!(signal.node, received.node.id),
        other => panic!("newly captured metadata: {other:?}"),
    }

    f.work
        .revise(&card, Author::new("orch").unwrap(), "later graph write")
        .await
        .unwrap();
    let historical = f.work.head_at(before.at()).await.unwrap();
    assert!(matches!(
        historical.receipts(),
        Err(WorkError::CurrentMetadataUnavailable { .. })
    ));
    assert!(matches!(
        fresh_signal(&historical, &names, &f.sight, now, quiet),
        Err(WorkError::CurrentMetadataUnavailable { .. })
    ));
    match fresh_signal(&after, &names, &f.sight, now, quiet).unwrap() {
        Observed::Known(Some(signal)) => assert_eq!(signal.node, received.node.id),
        other => panic!("a retained capture stays usable: {other:?}"),
    }
}

/// A session must hold its name for `quiet` or `no_signal` to mean anything, and
/// `no_signal` needs nothing pending. A free name says `gone` and nothing else.
#[tokio::test]
async fn quiet_and_no_signal_speak_only_of_a_held_name() {
    use hylla_work::queue_holes::{
        ActualSignal, HolderStatus, MissingObservation, Observed, UnreceivedItem,
    };
    let f = Fixture::new().await;
    let (card, _) = f.assigned("held-name", false).await;
    let now = time::OffsetDateTime::now_utc();
    let old = now - time::Duration::seconds(i64::from(f.queue.quiet_seconds) + 60);
    let read = async |holder: Observed<HolderStatus>, pending: Vec<UnreceivedItem>| {
        f.work
            .queue_holes(
                Some(f.rules()),
                &Author::new("human").unwrap(),
                now,
                |_, _| panic!("live"),
                |_, head| {
                    Ok(HoleEvidence {
                        read_at: Some(head.at()),
                        holder: holder.clone(),
                        last_write_or_ack: Observed::Known(Some(ActualSignal {
                            at: old,
                            node: card.id.clone(),
                        })),
                        pending: Observed::Known(pending.clone()),
                    })
                },
            )
            .await
            .unwrap()
    };
    let unread = || {
        vec![UnreceivedItem {
            item: card.id.clone(),
            sent_at: old,
        }]
    };
    let states =
        |holes: &hylla_work::QueueHoles| holes.rows.iter().map(|row| row.state).collect::<Vec<_>>();

    let free = read(Observed::Known(HolderStatus::Absent), unread()).await;
    assert_eq!(states(&free), [HoleState::Gone]);
    let silent_free = read(Observed::Known(HolderStatus::Absent), vec![]).await;
    assert_eq!(states(&silent_free), [HoleState::Gone]);

    let unobserved = read(Observed::Unknown, unread()).await;
    assert!(states(&unobserved).is_empty(), "{unobserved:?}");
    assert!(
        unobserved
            .unknown_evidence
            .iter()
            .any(|u| u.observation == MissingObservation::Holder)
    );

    let quiet = read(Observed::Known(HolderStatus::Present), unread()).await;
    assert_eq!(states(&quiet), [HoleState::Quiet]);
    let silent = read(Observed::Known(HolderStatus::Present), vec![]).await;
    assert_eq!(states(&silent), [HoleState::NoSignal]);
}

/// `not_started` also means the line was never read, for work handed over
/// already running. Work its assignee began by its own report needs no line, and
/// a stop is not a failure to start.
#[tokio::test]
async fn a_running_handover_with_its_line_unread_has_not_started() {
    use hylla_settings::QueueStateMeans;
    use hylla_work::ReceiptStage;
    let mut f = Fixture::new().await;
    f.queue.triggers = vec![hylla_settings::QueueTrigger::Assigned];
    let means = |wanted: QueueStateMeans| {
        shipped_board_queue()
            .unwrap()
            .states
            .into_iter()
            .find(|state| state.means == wanted)
            .unwrap()
            .name
    };
    let column = f.queue.eligible_columns[0].clone();
    let columns = DeclaredColumns::new([column.as_str()]).unwrap();
    let card = f
        .work
        .create_card(
            NewCard {
                key: "running".into(),
                author: Author::new("orch").unwrap(),
                title: "running".into(),
                column: column.clone(),
                body: "stored".into(),
                to: vec![],
            },
            &columns,
        )
        .await
        .unwrap();
    let handed = f
        .work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: card.id.clone(),
                duty: None,
                owner: Some("orch".into()),
                assignee: Some("worker".into()),
                rank: Some(1),
                state: means(QueueStateMeans::Active),
                blocked_by: vec![],
                scope: "scope".into(),
                author: Author::new("orch").unwrap(),
            },
            None,
            f.rules(),
            &["worker".into()],
            &f.limits,
        )
        .await
        .unwrap();
    let offer = handed.record.offer.clone().expect("handed over");
    let offered_at =
        time::OffsetDateTime::parse(&offer.at, &time::format_description::well_known::Rfc3339)
            .unwrap();
    let late = offered_at + time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    let not_started = async |at: time::OffsetDateTime| {
        f.work
            .queue_holes(
                Some(f.rules()),
                &Author::new("human").unwrap(),
                at,
                |_, _| panic!("live"),
                |_, _| Ok(HoleEvidence::default()),
            )
            .await
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.state == HoleState::NotStarted)
            .map(|row| row.source.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        not_started(late).await,
        [HoleSource::Offer {
            line: offer.line.clone()
        }]
    );
    assert!(
        not_started(offered_at).await.is_empty(),
        "not yet past quiet"
    );

    // Delivered is not read.
    let worker = Author::new("worker").unwrap();
    f.work
        .record_receipt(&offer.line, &worker, ReceiptStage::Delivered)
        .await
        .unwrap();
    assert_eq!(not_started(late).await.len(), 1);
    f.work
        .record_receipt(&offer.line, &worker, ReceiptStage::Received)
        .await
        .unwrap();
    assert!(not_started(late).await.is_empty());

    let (own, given) = f.assigned_in("own-start", &column, "other", false).await;
    let offer = given.record.offer.clone().expect("handed over");
    let late =
        time::OffsetDateTime::parse(&offer.at, &time::format_description::well_known::Rfc3339)
            .unwrap()
            + time::Duration::seconds(i64::from(f.queue.quiet_seconds));
    assert_eq!(not_started(late).await.len(), 1, "still waiting");
    let started = f
        .work
        .assignment_report(
            "other",
            &given.id,
            given.version,
            &means(QueueStateMeans::Active),
            None,
            f.rules(),
            &f.limits,
        )
        .await
        .unwrap();
    assert!(
        not_started(late).await.is_empty(),
        "it began this itself, line read or not"
    );
    let stopped = f
        .work
        .assignment_report(
            "other",
            &started.id,
            started.version,
            &means(QueueStateMeans::Held),
            Some("needs a look".into()),
            f.rules(),
            &f.limits,
        )
        .await
        .unwrap();
    assert_eq!(stopped.record.card, own.id);
    assert!(not_started(late).await.is_empty(), "a stop");
}

/// The queue read joins each duty to the exact card version, keeps a gone card's
/// row marked as gone, and gives no sign of a row out of sight.
#[tokio::test]
async fn queue_rows_pin_the_card_and_stop_at_sight() {
    let f = Fixture::new().await;
    let eligible = f.queue.eligible_columns[0].clone();
    let (open, open_row) = f.assigned_in("open", &eligible, "worker", false).await;
    let (hidden, _) = f
        .assigned_in("hidden", "vault-column", "worker", false)
        .await;
    let (gone, gone_row) = f.assigned_in("gone", &eligible, "worker", false).await;
    f.work.delete_card(&gone).await.unwrap();
    let (ghost, _) = f
        .assigned_in("ghost", "vault-column", "worker", false)
        .await;
    f.work.delete_card(&ghost).await.unwrap();

    let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    let rules = QueueRules {
        sight: &sight,
        ..f.rules()
    };
    let read = f.work.queue_rows(Some(rules), None, None).await.unwrap();
    assert!(!read.truncated);
    let keys: Vec<&str> = read.rows.iter().map(|row| row.card_key.as_str()).collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(
        !keys.contains(&hidden.id.as_str().rsplit('/').next().unwrap()),
        "{keys:?}"
    );
    let live = read.rows.iter().find(|row| row.card_key == "open").unwrap();
    assert_eq!(live.card_version, open.uuid);
    assert!(live.card_on_board);
    assert_eq!(live.assignment, open_row);
    let closed = read.rows.iter().find(|row| row.card_key == "gone").unwrap();
    assert_eq!(closed.card_version, gone.uuid);
    assert!(!closed.card_on_board);
    assert_eq!(closed.assignment.id, gone_row.id);

    let everything = f
        .work
        .queue_rows(Some(f.rules()), None, None)
        .await
        .unwrap();
    assert_eq!(
        everything.rows.len(),
        4,
        "the control sees what sight bounds"
    );
    assert!(matches!(
        f.work.queue_rows(None, None, None).await,
        Err(QueueHolesError::QueueAbsent)
    ));
}

/// A deleted card's row pins and is authorized by its LAST version: its first
/// version would give a stale pin, and a column it has since left.
#[tokio::test]
async fn queue_rows_place_a_deleted_card_by_its_last_version() {
    let f = Fixture::new().await;
    let eligible = f.queue.eligible_columns[0].clone();
    let (card, _) = f.assigned_in("moved", &eligible, "worker", false).await;
    let orch = || Author::new("orch").unwrap();
    let revised = f.work.revise(&card, orch(), "revised").await.unwrap();
    let columns = DeclaredColumns::new([eligible.as_str(), "vault-column"]).unwrap();
    let moved = f
        .work
        .move_card(&revised, orch(), "vault-column", &columns)
        .await
        .unwrap();
    f.work.delete_card(&moved).await.unwrap();

    let seen = f
        .work
        .queue_rows(Some(f.rules()), None, None)
        .await
        .unwrap();
    assert_eq!(seen.rows.len(), 1, "{:?}", seen.rows);
    assert_eq!(seen.rows[0].card_version, moved.uuid);
    assert!(!seen.rows[0].card_on_board);

    let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    let hidden = f
        .work
        .queue_rows(
            Some(QueueRules {
                sight: &sight,
                ..f.rules()
            }),
            None,
            None,
        )
        .await
        .unwrap();
    assert!(hidden.rows.is_empty(), "{:?}", hidden.rows);
}

/// One row of an answer: its card's key and version, and whether that card is on the board.
type RowJoin = (String, uuid::Uuid, bool);

/// What a page gives, by reading every version of every card, to hold the read that
/// gathers only the gone cards it reaches to the same answer. It walks as the read must:
/// id order, from past `after`, stopping one row past `limit`, and a row or card that
/// cannot be read refuses only when the walk reaches it. It keeps no sight, so its caller
/// puts no row out of sight.
async fn page_by_whole_history(
    f: &Fixture,
    at: hylla_model::Snapshot,
    after: Option<&hylla_model::NodeId>,
    limit: Option<usize>,
) -> Result<Vec<RowJoin>, QueueHolesError> {
    use futures::TryStreamExt;
    use hylla_model::{Node, NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate};
    use hylla_work::WorkNodeKind;

    let scope = Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").unwrap());
    let read = |kind: WorkNodeKind, snapshot| {
        f.work.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            kinds: vec![kind.as_str().into()],
            snapshot: Some(snapshot),
            ..NodeQuery::default()
        })
    };
    let mut rows: Vec<Node> = read(WorkNodeKind::Assignment, SnapshotPredicate::At(at))
        .try_collect()
        .await
        .unwrap();
    rows.sort_by(|a, b| a.core.id.as_str().cmp(b.core.id.as_str()));
    let history: Vec<Node> = read(
        WorkNodeKind::Card,
        SnapshotPredicate::AtOrAfter(Snapshot::committed(0).unwrap()),
    )
    .try_collect()
    .await
    .unwrap();
    let mut latest = BTreeMap::<NodeId, Node>::new();
    for version in history {
        if version.version.version_start <= at
            && latest
                .get(&version.core.id)
                .is_none_or(|old| old.version.version_start < version.version.version_start)
        {
            latest.insert(version.core.id.clone(), version);
        }
    }

    let mut page = Vec::new();
    for row in &rows {
        if after.is_some_and(|after| row.core.id.as_str() <= after.as_str()) {
            continue;
        }
        let payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().unwrap()).unwrap();
        let card = payload["assignment"]["card"]
            .as_str()
            .ok_or(QueueHolesError::MalformedRow)?;
        let stored = latest
            .values()
            .find(|stored| stored.core.id.as_str() == card)
            .ok_or(QueueHolesError::LastPlacementUnknown)?;
        let content: serde_json::Value =
            serde_json::from_str(stored.core.content.as_deref().unwrap())
                .map_err(|_| QueueHolesError::MalformedRow)?;
        let version = content["uuid"]
            .as_str()
            .unwrap()
            .parse::<uuid::Uuid>()
            .unwrap();
        let closed = stored.version.version_end.is_some_and(|end| end <= at);
        if closed && content["column"].as_str().is_none() {
            return Err(QueueHolesError::LastPlacementMismatch);
        }
        page.push((stored.core.name.as_str().to_owned(), version, !closed));
        if limit.is_some_and(|limit| page.len() > limit) {
            break;
        }
    }
    if let Some(limit) = limit {
        page.truncate(limit);
    }
    Ok(page)
}

/// The rows on a gone card are gathered once, at the first the walk reaches, past a bad row
/// and a cursor, and neither changes what the walk answers: a row sorting after the walk's
/// end refuses nothing, and a row it reaches refuses as it always did. Each answer is held
/// to the one reading the whole history gives, and the controls say what that answer is.
/// A gone card's own last row, broken, refuses only the walk that reaches it.
#[allow(clippy::too_many_lines, clippy::used_underscore_binding)]
#[tokio::test]
async fn a_gone_cards_row_before_a_bad_row_answers_as_the_whole_history_does() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    use hylla_work::QueueCursor;

    let f = Fixture::new().await;
    let (first_gone, first) = f.assigned("a-gone", false).await;
    let (_, live_row) = f.assigned("c-live", false).await;
    let (_, bad) = f.assigned("m-bad", false).await;
    let (last_gone, last) = f.assigned("z-gone", false).await;
    assert!(
        first.id.as_str() < live_row.id.as_str()
            && live_row.id.as_str() < bad.id.as_str()
            && bad.id.as_str() < last.id.as_str(),
        "control: the rows sort as this test needs"
    );
    f.work.delete_card(&first_gone).await.unwrap();
    f.work.delete_card(&last_gone).await.unwrap();

    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut row = f.work.storage().get_node(&scope, &bad.id).await.unwrap();
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().unwrap()).unwrap();
    payload
        .as_object_mut()
        .unwrap()
        .remove("assignment")
        .unwrap();
    row.core.content = Some(payload.to_string());
    row.version = SnapshotWindow::open(
        Snapshot::committed(f.work.high_water().await.unwrap().value() / Snapshot::SCALE + 1)
            .unwrap(),
    );
    f.work
        .storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
    let at = f.work.high_water().await.unwrap();

    let answers = async |after: Option<&hylla_model::NodeId>, limit: Option<usize>| {
        let cursor = after.map(|after| {
            QueueCursor::parse(&format!("{}:{after}", at.value())).expect("a cursor's form")
        });
        let narrow = f
            .work
            .queue_rows(Some(f.rules()), cursor.as_ref(), limit)
            .await
            .map(|page| {
                page.rows
                    .into_iter()
                    .map(|row| (row.card_key, row.card_version, row.card_on_board))
                    .collect::<Vec<RowJoin>>()
            });
        let whole = page_by_whole_history(&f, at, after, limit).await;
        assert_eq!(
            format!("{narrow:?}"),
            format!("{whole:?}"),
            "past {after:?}, limit {limit:?}"
        );
        narrow
    };
    let refused = |answer: Result<Vec<RowJoin>, QueueHolesError>, case: &str| {
        assert!(
            matches!(answer, Err(QueueHolesError::MalformedRow)),
            "{case}: {answer:?}"
        );
    };
    let first_join = ("a-gone".to_owned(), first_gone.uuid, false);
    let last_join = ("z-gone".to_owned(), last_gone.uuid, false);

    refused(answers(None, None).await, "the walk reaches the bad row");
    assert_eq!(
        answers(None, Some(1)).await.unwrap(),
        [first_join],
        "the gathering passed the bad row, and the walk stopped before it"
    );
    refused(answers(None, Some(2)).await, "one more row is the bad row");
    refused(
        answers(Some(&first.id), None).await,
        "a cursor between the gone row and the bad row",
    );
    refused(
        answers(Some(&first.id), Some(1)).await,
        "a page looks one row past its end, and that row is the bad one",
    );
    assert_eq!(
        answers(Some(&bad.id), None).await.unwrap(),
        [last_join],
        "past the bad row, a gone row gathers without it"
    );

    let plain = rusqlite::Connection::open(f._dir.path().join("work.db")).unwrap();
    let broken = plain
        .execute(
            "UPDATE nodes SET content = 'not a card' WHERE node_id = ?1",
            [last_gone.id.as_str()],
        )
        .unwrap();
    assert!(broken >= 1, "a version to break");
    refused(
        answers(Some(&bad.id), None).await,
        "the walk reaches the gone row whose card cannot be read",
    );
    assert_eq!(
        answers(None, Some(1)).await.unwrap().len(),
        1,
        "a page that ends before it gathers that card's row and does not read it"
    );
}

/// The state a close names, from the queue under `f`.
fn finishing_state(f: &Fixture) -> String {
    f.queue
        .states
        .iter()
        .find(|s| s.means == hylla_settings::QueueStateMeans::Finished)
        .unwrap()
        .name
        .clone()
}

/// A row on a card deleted from a private column, once that column is removed: nothing
/// is left to prove the column was public, so neither read shows the row. The holes read
/// lists it by handle alone, and the queue's holder closes it by that. A row deleted from
/// a column declared now and public is the control.
#[tokio::test]
async fn a_row_deleted_from_a_removed_private_column_stays_hidden_and_closable() {
    use hylla_settings::{QueueStateMeans, SettingsDb};
    use hylla_work::queue_holes::HiddenRowKind;
    let f = Fixture::new().await;
    let settings = SettingsDb::open_in_memory().await.unwrap();
    hylla_work::board_columns(&settings).await.unwrap();
    settings
        .board_column_add("vault-column", Some("Vault"))
        .await
        .unwrap();
    settings
        .board_column_set_private("vault-column", true)
        .await
        .unwrap();
    let (vaulted, row) = f
        .assigned_in("vault-key", "vault-column", "vault-worker", false)
        .await;
    let (public, _) = f.assigned("public-key", false).await;
    f.work.delete_card(&vaulted).await.unwrap();
    f.work.delete_card(&public).await.unwrap();
    hylla_work::Board::new(&f.work, &settings)
        .remove_column("vault-column", &Author::new("orch").unwrap())
        .await
        .unwrap();

    let columns = hylla_work::board_columns(&settings).await.unwrap();
    assert!(
        columns.list().iter().all(|c| c.name != "vault-column"),
        "control: the column is gone"
    );
    let sight = Sight::of(Reader::Agent, &columns);
    let rules = QueueRules {
        sight: &sight,
        ..f.rules()
    };
    let human = Author::new("human").unwrap();
    let holes = f
        .work
        .board_holes(
            Some(rules),
            &human,
            time::OffsetDateTime::now_utc,
            |_, _, _| panic!("a deleted card has no evidence"),
        )
        .await
        .unwrap();
    let keys: Vec<&str> = holes.rows.iter().map(|r| r.card_key.as_str()).collect();
    assert_eq!(keys, ["public-key"], "{holes:?}");
    let page = f.work.queue_rows(Some(rules), None, None).await.unwrap();
    let keys: Vec<&str> = page.rows.iter().map(|r| r.card_key.as_str()).collect();
    assert_eq!(keys, ["public-key"], "{page:?}");
    for shown in [format!("{holes:?}"), format!("{page:?}")] {
        for hidden in ["vault-key", "vault-worker"] {
            assert!(!shown.contains(hidden), "{hidden}: {shown}");
        }
    }
    assert_eq!(holes.hidden.len(), 1, "{holes:?}");
    assert_eq!(holes.hidden[0].kind, HiddenRowKind::CardGoneOutOfSight);
    assert_eq!(holes.hidden[0].close_handle, row.version);

    let closed = f
        .work
        .close_hidden_row(
            holes.hidden[0].close_handle,
            &finishing_state(&f),
            Author::new("orch").unwrap(),
            rules,
            &f.limits,
        )
        .await
        .unwrap()
        .expect("the row it lists");
    assert_eq!(closed.id, row.id, "only this row");
    assert_eq!(closed.record.assignee.as_deref(), Some("vault-worker"));
    assert_eq!(closed.scope, row.scope, "it keeps what it holds");
    assert_eq!(
        f.queue.state(&closed.record.state).unwrap().means,
        QueueStateMeans::Finished
    );
    let after = f
        .work
        .board_holes(
            Some(rules),
            &human,
            time::OffsetDateTime::now_utc,
            |_, _, _| panic!("a deleted card has no evidence"),
        )
        .await
        .unwrap();
    assert!(after.hidden.is_empty(), "{after:?}");
}

/// A handle gets one answer whatever else it names: nothing, a row in sight, a row on a
/// card still on the board, one finished, and one rewritten since. Only the row a holes
/// read lists closes. What does not depend on the row refuses before any row is read,
/// so neither of those can tell a caller a row is there.
#[tokio::test]
async fn a_handle_gets_one_answer_whatever_it_names() {
    let f = Fixture::new().await;
    let eligible = f.queue.eligible_columns[0].clone();
    let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    let rules = QueueRules {
        sight: &sight,
        ..f.rules()
    };
    let orch = || Author::new("orch").unwrap();
    let done = finishing_state(&f);
    let close = async |handle: uuid::Uuid| {
        f.work
            .close_hidden_row(handle, &done, orch(), rules, &f.limits)
            .await
            .unwrap()
    };

    let (hidden_card, hidden) = f
        .assigned_in("hidden-key", "vault-column", "hidden-worker", false)
        .await;
    f.work.delete_card(&hidden_card).await.unwrap();
    let (seen_card, seen) = f.assigned_in("seen-key", &eligible, "worker", false).await;
    f.work.delete_card(&seen_card).await.unwrap();
    let (_, on_board) = f.assigned_in("on-board", &eligible, "worker", false).await;
    let (_, private_on_board) = f
        .assigned_in("private-on-board", "vault-column", "worker", false)
        .await;
    let (finished_card, finished) = f
        .assigned_in("finished-key", "vault-column", "worker", true)
        .await;
    f.work.delete_card(&finished_card).await.unwrap();

    for (what, handle) in [
        ("nothing", uuid::Uuid::new_v4()),
        ("the nil id", uuid::Uuid::nil()),
        ("a row in sight", seen.version),
        ("a row on the board", on_board.version),
        ("a private row on the board", private_on_board.version),
        ("a finished row", finished.version),
    ] {
        assert_eq!(close(handle).await, None, "{what}");
    }

    let refused = f
        .work
        .close_hidden_row(
            hidden.version,
            &done,
            Author::new("worker").unwrap(),
            rules,
            &f.limits,
        )
        .await;
    assert!(
        matches!(&refused, Err(hylla_work::WorkError::BadAssignment { .. })),
        "only the queue's holder: {refused:?}"
    );
    let not_finishing = f.queue.states[0].name.clone();
    for handle in [hidden.version, uuid::Uuid::new_v4()] {
        let refused = f
            .work
            .close_hidden_row(handle, &not_finishing, orch(), rules, &f.limits)
            .await;
        assert!(
            matches!(&refused, Err(hylla_work::WorkError::BadAssignment { .. })),
            "the same for a row there or not: {refused:?}"
        );
    }
    let person = Sight::person();
    let refused = f
        .work
        .close_hidden_row(
            hidden.version,
            &done,
            orch(),
            QueueRules {
                sight: &person,
                ..f.rules()
            },
            &f.limits,
        )
        .await;
    assert!(
        matches!(&refused, Err(hylla_work::WorkError::BadAssignment { .. })),
        "{refused:?}"
    );

    let closed = close(hidden.version).await.expect("the control");
    assert_eq!(closed.id, hidden.id);
    assert_eq!(close(hidden.version).await, None, "its handle moved");
    assert_eq!(close(closed.version).await, None, "it is finished now");
}

/// A close releases what waits on the row as any finish does: the row stops waiting,
/// and its assignee hears by the declared trigger, in a line naming nothing hidden.
#[tokio::test]
async fn closing_a_hidden_row_releases_what_waits_on_it() {
    use hylla_work::{NextWork, QueueWait, WorkEdgeKind};
    let f = Fixture::new().await;
    let eligible = f.queue.eligible_columns[0].clone();
    let (vaulted, row) = f
        .assigned_in("vault-key", "vault-column", "vault-worker", false)
        .await;
    let (waiting, unblocked) = f.assigned_in("waits", &eligible, "waiter", false).await;
    f.work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: waiting.id.clone(),
                duty: None,
                owner: Some("orch".into()),
                assignee: Some("waiter".into()),
                rank: Some(1),
                state: unblocked.record.state.clone(),
                blocked_by: vec![row.id.clone()],
                scope: "scope".into(),
                author: Author::new("orch").unwrap(),
            },
            Some(unblocked.version),
            f.rules(),
            &[],
            &f.limits,
        )
        .await
        .unwrap();
    f.work.delete_card(&vaulted).await.unwrap();

    let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    let declared = shipped_board_queue().unwrap();
    let rules = QueueRules {
        queue: &declared,
        sight: &sight,
        names: &f.names,
    };
    let next = f.work.queue_next("waiter", rules).await.unwrap();
    let NextWork::Waiting(waits) = &next else {
        panic!("{next:?}");
    };
    assert!(
        matches!(
            waits[0].1,
            QueueWait::Blocked {
                out_of_sight: 1,
                ..
            }
        ),
        "control: {next:?}"
    );

    f.work
        .close_hidden_row(
            row.version,
            &finishing_state(&f),
            Author::new("orch").unwrap(),
            rules,
            &f.limits,
        )
        .await
        .unwrap()
        .expect("closed");

    let next = f.work.queue_next("waiter", rules).await.unwrap();
    let NextWork::Next(freed) = &next else {
        panic!("{next:?}");
    };
    assert_eq!(freed.record.card, waiting.id);
    assert!(freed.record.offer.is_some(), "it was handed over: {next:?}");
    let head = f.work.head().await.unwrap();
    let lines: Vec<_> = head
        .sources_into(&waiting.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).unwrap())
        .filter(|line| line.author.as_str() == declared.writes_as)
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].to, vec!["waiter".to_owned()]);
    assert!(!lines[0].body.contains("vault-key"), "{}", lines[0].body);
}

/// A session's reading or starting under an older name is that session's own act.
#[tokio::test]
async fn a_line_read_or_work_started_under_an_old_name_is_the_sessions() {
    use hylla_settings::QueueStateMeans;
    use hylla_work::ReceiptStage;
    let mut f = Fixture::new().await;
    f.queue.triggers = vec![hylla_settings::QueueTrigger::Assigned];
    let means = |wanted: QueueStateMeans| {
        shipped_board_queue()
            .unwrap()
            .states
            .into_iter()
            .find(|state| state.means == wanted)
            .unwrap()
            .name
    };
    let column = f.queue.eligible_columns[0].clone();

    let columns = DeclaredColumns::new([column.as_str()]).unwrap();
    let card = f
        .work
        .create_card(
            NewCard {
                key: "read-it".into(),
                author: Author::new("orch").unwrap(),
                title: "read-it".into(),
                column: column.clone(),
                body: "stored".into(),
                to: vec![],
            },
            &columns,
        )
        .await
        .unwrap();
    let handed = f
        .work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: card.id.clone(),
                duty: None,
                owner: Some("orch".into()),
                assignee: Some("reader-old".into()),
                rank: Some(1),
                state: means(QueueStateMeans::Active),
                blocked_by: vec![],
                scope: "scope".into(),
                author: Author::new("orch").unwrap(),
            },
            None,
            f.rules(),
            &["reader-old".into()],
            &f.limits,
        )
        .await
        .unwrap();
    let offer = handed.record.offer.clone().expect("handed over");
    f.work
        .record_receipt(
            &offer.line,
            &Author::new("reader-old").unwrap(),
            ReceiptStage::Received,
        )
        .await
        .unwrap();

    let (_, given) = f
        .assigned_in("start-it", &column, "starter-old", false)
        .await;
    f.work
        .assignment_report(
            "starter-old",
            &given.id,
            given.version,
            &means(QueueStateMeans::Active),
            None,
            f.rules(),
            &f.limits,
        )
        .await
        .unwrap();

    f.names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::from([
                ("reader-old".to_owned(), "reader-new".to_owned()),
                ("starter-old".to_owned(), "starter-new".to_owned()),
            ]),
        },
        vec![],
    );
    let late = time::OffsetDateTime::now_utc()
        + time::Duration::seconds(i64::from(f.queue.quiet_seconds) + 60);
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            late,
            |_, _| panic!("live"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .unwrap();
    assert!(
        !read.rows.iter().any(|r| r.state == HoleState::NotStarted),
        "{:?}",
        read.rows
    );
}

/// `no_signal` needs nothing pending, and an unread count that could not be read
/// is not nothing.
#[tokio::test]
async fn no_signal_is_never_inferred_when_pending_is_unknown() {
    use hylla_work::queue_holes::{ActualSignal, HolderStatus, MissingObservation, Observed};
    let f = Fixture::new().await;
    let (card, _) = f.assigned("unread-unknown", false).await;
    let now = time::OffsetDateTime::now_utc();
    let old = now - time::Duration::seconds(i64::from(f.queue.quiet_seconds) + 60);
    let read = f
        .work
        .queue_holes(
            Some(f.rules()),
            &Author::new("human").unwrap(),
            now,
            |_, _| panic!("live"),
            |_, head| {
                Ok(HoleEvidence {
                    read_at: Some(head.at()),
                    holder: Observed::Known(HolderStatus::Present),
                    last_write_or_ack: Observed::Known(Some(ActualSignal {
                        at: old,
                        node: card.id.clone(),
                    })),
                    pending: Observed::Unknown,
                })
            },
        )
        .await
        .unwrap();
    assert!(
        !read.rows.iter().any(|r| r.state == HoleState::NoSignal),
        "{:?}",
        read.rows
    );
    assert!(
        read.unknown_evidence
            .iter()
            .any(|u| u.observation == MissingObservation::PendingReceived)
    );
}

/// A time after the observation would read as a negative age, so as fresh, and
/// hide a late session. Each source refuses on its own, and the same facts at the
/// observation time are the control.
#[tokio::test]
async fn evidence_from_after_the_observation_refuses() {
    use hylla_work::queue_holes::{ActualSignal, Observed, UnreceivedItem};
    let mut f = Fixture::new().await;
    f.queue.triggers = vec![hylla_settings::QueueTrigger::Assigned];
    let (card, given) = f.assigned("future", false).await;
    let offered_at = time::OffsetDateTime::parse(
        &given.record.offer.expect("handed over").at,
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let now = time::OffsetDateTime::now_utc();
    let later = now + time::Duration::hours(1);
    let read = async |at: time::OffsetDateTime,
                      pending: Observed<Vec<UnreceivedItem>>,
                      signal: Observed<Option<ActualSignal>>| {
        f.work
            .queue_holes(
                Some(f.rules()),
                &Author::new("human").unwrap(),
                at,
                |_, _| panic!("live"),
                |_, head| {
                    Ok(HoleEvidence {
                        read_at: Some(head.at()),
                        holder: Observed::Unknown,
                        last_write_or_ack: signal.clone(),
                        pending: pending.clone(),
                    })
                },
            )
            .await
    };
    let item = |sent_at| {
        Observed::Known(vec![UnreceivedItem {
            item: card.id.clone(),
            sent_at,
        }])
    };
    let signal = |at| {
        Observed::Known(Some(ActualSignal {
            at,
            node: card.id.clone(),
        }))
    };

    assert!(matches!(
        read(now, item(later), Observed::Unknown).await,
        Err(QueueHolesError::FutureEvidence)
    ));
    assert!(matches!(
        read(now, Observed::Unknown, signal(later)).await,
        Err(QueueHolesError::FutureEvidence)
    ));
    assert!(matches!(
        read(
            offered_at - time::Duration::hours(1),
            Observed::Unknown,
            Observed::Unknown
        )
        .await,
        Err(QueueHolesError::FutureEvidence)
    ));
    read(now, item(now), signal(now))
        .await
        .expect("the control");
}

/// A row that cannot decode cannot say it is visible, and an assignment's id
/// carries its card's key. Both reads fail loud with no id in the answer.
#[tokio::test]
async fn a_malformed_row_on_a_private_card_refuses_and_names_nothing() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    let f = Fixture::new().await;
    let (_, given) = f
        .assigned_in("secret-plan", "vault-column", "worker", false)
        .await;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut row = f.work.storage().get_node(&scope, &given.id).await.unwrap();
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().unwrap()).unwrap();
    assert!(
        payload
            .as_object_mut()
            .unwrap()
            .remove("assignment")
            .is_some()
    );
    row.core.content = Some(payload.to_string());
    row.version = SnapshotWindow::open(
        Snapshot::committed(f.work.high_water().await.unwrap().value() / Snapshot::SCALE + 1)
            .unwrap(),
    );
    f.work
        .storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();

    let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault-column".to_owned()]));
    let rules = QueueRules {
        sight: &sight,
        ..f.rules()
    };
    let holes = f
        .work
        .board_holes(
            Some(rules),
            &Author::new("human").unwrap(),
            time::OffsetDateTime::now_utc,
            |_, _, _| panic!("nothing is visible"),
        )
        .await
        .expect_err("a malformed row fails loud");
    let rows = f
        .work
        .queue_rows(Some(rules), None, None)
        .await
        .expect_err("a malformed row fails loud");
    for refused in [holes, rows] {
        assert!(
            matches!(refused, QueueHolesError::MalformedRow),
            "{refused:?}"
        );
        assert!(!refused.to_string().contains("secret-plan"), "{refused}");
    }
}
