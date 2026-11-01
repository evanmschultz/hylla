//! Queue defects against the real work store, with explicit external observations.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{BoardAliases, BoardNames, shipped_board_queue};
use hylla_work::queue_holes::{HoleEvidence, HoleSource, HoleState, QueueHolesError};
use hylla_work::{Author, DeclaredColumns, NewCard, QueueRules, Reader, Sight, WorkGraph};

#[tokio::test]
async fn structural_unassigned_uses_current_privacy_and_refuses_absent_queue() {
    let dir = tempfile::tempdir().expect("owned data");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("real adapter");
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
        let work = WorkGraph::open_at(&path, &cascade).await.unwrap();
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
    let quiet = time::Duration::minutes(i64::from(f.queue.quiet_minutes));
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
    use hylla_work::queue_holes::{ActualSignal, Observed, UnreceivedItem};
    let f = Fixture::new().await;
    let (card, _) = f.assigned("source", false).await;
    let now = time::OffsetDateTime::now_utc();
    let old = now - time::Duration::minutes(i64::from(f.queue.quiet_minutes) + 1);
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
                    last_write_or_ack: Observed::Known(Some(ActualSignal {
                        at: old,
                        node: card.id.clone(),
                    })),
                    pending: Observed::Known(vec![UnreceivedItem {
                        item: card.id.clone(),
                        sent_at: old,
                    }]),
                    ..HoleEvidence::default()
                })
            },
        )
        .await
        .unwrap();
    for state in [HoleState::NoSignal, HoleState::Quiet] {
        let row = read.rows.iter().find(|r| r.state == state).unwrap();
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
    assert!(read.rows.iter().any(|r| r.source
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
                            let writer = WorkGraph::open_at(&path, &cascade).await.unwrap();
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
