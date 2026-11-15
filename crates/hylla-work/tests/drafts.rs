//! The person's comment and answer drafts on the board (DL-738), on a real
//! `work.db` opened through two handles, as the desktop opens it for each
//! device the person uses.
//!
//! A draft saved on one is read on the other; a save over a version another
//! device wrote since is refused with that version, so neither text is lost;
//! a draft needs no recipient; and no thread read meets a draft.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, DraftError, DraftLink, DraftLinkTarget, DraftTarget, DraftText,
    EntryMeta, NewCard, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode,
    WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct Devices {
    _dir: tempfile::TempDir,
    mac: WorkGraph,
    phone: WorkGraph,
    limits: WorkLimits,
}

/// One `work.db`, opened twice: what each device's saves reach.
async fn devices() -> Devices {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let mac = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db");
    let phone = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db again");
    Devices {
        _dir: dir,
        mac,
        phone,
        limits: WorkLimits::resolve(&cascade()).expect("limits"),
    }
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orchestrator").expect("author"),
            title: format!("Card {key}"),
            column: "ready".to_owned(),
            body: "its text".to_owned(),
            to: vec!["developer".to_owned()],
        },
        &DeclaredColumns::new(["ready"]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn question(work: &WorkGraph, key: &str, on: &WorkNode) -> WorkNode {
    work.create_entry(
        NewWorkNode {
            kind: WorkNodeKind::Question,
            key: key.to_owned(),
            author: Author::new("orchestrator").expect("author"),
            body: "Ship it?".to_owned(),
            to: vec!["developer".to_owned()],
        },
        &[(WorkEdgeKind::On, on.id.clone())],
        EntryMeta::default(),
    )
    .await
    .expect("question")
}

fn text(words: &str, to: &[&str]) -> DraftText {
    DraftText {
        text: words.to_owned(),
        to: to.iter().map(|n| (*n).to_owned()).collect(),
        links: Vec::new(),
    }
}

/// Started on one device with no one picked, a comment draft opens on the
/// other as it was left, links included, and is written further there.
#[tokio::test]
async fn a_draft_for_no_one_opens_on_the_other_device() {
    let d = devices().await;
    let on = card(&d.mac, "plan").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    assert_eq!(d.phone.draft(&target).await.expect("read"), None);
    let mut first = text("Half a thought, for no one yet", &[]);
    first.links = vec![DraftLink {
        key: "c".to_owned(),
        target: DraftLinkTarget::Card {
            id: on.id.to_string(),
        },
    }];
    let saved = d
        .mac
        .draft_save(&target, first.clone(), None, &d.limits)
        .await
        .expect("saved with no one picked");
    let opened = d
        .phone
        .draft(&target)
        .await
        .expect("read")
        .expect("the phone opens it");
    assert_eq!(opened.content, first);
    assert_eq!(opened.version, saved.version);
    let further = d
        .phone
        .draft_save(
            &target,
            text("Half a thought, finished on the phone", &["planner"]),
            Some(opened.version),
            &d.limits,
        )
        .await
        .expect("written further on the phone");
    let back = d
        .mac
        .draft(&target)
        .await
        .expect("read")
        .expect("the Mac opens it again");
    assert_eq!(back.content.text, "Half a thought, finished on the phone");
    assert_eq!(back.content.to, ["planner"]);
    assert_eq!(back.version, further.version);
}

/// Two devices that read one version and both save: the second save is
/// refused, carrying the first one's text, and the stored draft is the first
/// save's. Neither text is lost: the refused one is the caller's to keep.
#[tokio::test]
async fn the_older_of_two_saves_is_refused_with_the_newer_text() {
    let d = devices().await;
    let on = card(&d.mac, "clash").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    let read = d
        .mac
        .draft_save(&target, text("start", &[]), None, &d.limits)
        .await
        .expect("first save");
    d.mac
        .draft_save(
            &target,
            text("from the Mac", &[]),
            Some(read.version),
            &d.limits,
        )
        .await
        .expect("the Mac saves first");
    let before = d.phone.high_water().await.expect("mark");
    let refused = d
        .phone
        .draft_save(
            &target,
            text("from the phone", &[]),
            Some(read.version),
            &d.limits,
        )
        .await
        .expect_err("a save over a version the other device replaced");
    match refused {
        DraftError::Stale { current: Some(now) } => {
            assert_eq!(now.content.text, "from the Mac");
        }
        other => panic!("not a stale refusal carrying the newer draft: {other:?}"),
    }
    assert_eq!(
        d.phone.high_water().await.expect("mark"),
        before,
        "nothing written"
    );
    let kept = d.mac.draft(&target).await.expect("read").expect("kept");
    assert_eq!(kept.content.text, "from the Mac");
}

/// Two first saves, each made with none read: one lands, the other is refused
/// with it.
#[tokio::test]
async fn two_first_saves_land_once() {
    let d = devices().await;
    let on = card(&d.mac, "first").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    d.mac
        .draft_save(&target, text("Mac first", &[]), None, &d.limits)
        .await
        .expect("first");
    let refused = d
        .phone
        .draft_save(&target, text("phone first", &[]), None, &d.limits)
        .await
        .expect_err("a first save over one already there");
    assert!(
        matches!(&refused, DraftError::Stale { current: Some(now) } if now.content.text == "Mac first"),
        "{refused:?}"
    );
}

/// Saves racing over one version from two handles: exactly one lands.
#[tokio::test]
async fn racing_saves_over_one_version_land_exactly_once() {
    let d = devices().await;
    let on = card(&d.mac, "race").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    let read = d
        .mac
        .draft_save(&target, text("start", &[]), None, &d.limits)
        .await
        .expect("first save");
    let (a, b) = tokio::join!(
        d.mac
            .draft_save(&target, text("A", &[]), Some(read.version), &d.limits),
        d.phone
            .draft_save(&target, text("B", &[]), Some(read.version), &d.limits),
    );
    let landed: Vec<&str> = [&a, &b]
        .iter()
        .filter_map(|r| r.as_ref().ok().map(|d| d.content.text.as_str()))
        .collect();
    assert_eq!(landed.len(), 1, "{a:?} {b:?}");
    let stale = [&a, &b]
        .into_iter()
        .filter(|r| matches!(r, Err(DraftError::Stale { .. })))
        .count();
    assert_eq!(stale, 1, "{a:?} {b:?}");
    let kept = d.mac.draft(&target).await.expect("read").expect("kept");
    assert_eq!(kept.content.text, landed[0]);
}

/// An answer draft is its question's own, apart from the card's comment
/// draft; a question asked on another card is refused for it.
#[tokio::test]
async fn an_answer_draft_is_its_questions_own() {
    let d = devices().await;
    let on = card(&d.mac, "asks").await;
    let other = card(&d.mac, "other").await;
    let asked = question(&d.mac, "q", &on).await;
    let answer = DraftTarget::Answer {
        card: on.id.clone(),
        question: asked.id.clone(),
    };
    let comment = DraftTarget::Comment {
        card: on.id.clone(),
    };
    d.mac
        .draft_save(
            &answer,
            text("Yes, ship it", &["orchestrator"]),
            None,
            &d.limits,
        )
        .await
        .expect("answer draft");
    d.mac
        .draft_save(&comment, text("A side note", &[]), None, &d.limits)
        .await
        .expect("comment draft");
    assert_eq!(
        d.phone
            .draft(&answer)
            .await
            .expect("read")
            .expect("kept")
            .content
            .text,
        "Yes, ship it"
    );
    assert_eq!(
        d.phone
            .draft(&comment)
            .await
            .expect("read")
            .expect("kept")
            .content
            .text,
        "A side note"
    );
    let elsewhere = DraftTarget::Answer {
        card: other.id.clone(),
        question: asked.id.clone(),
    };
    let refused = d
        .mac
        .draft_save(&elsewhere, text("No", &[]), None, &d.limits)
        .await
        .expect_err("a question not on that card");
    assert!(
        matches!(refused, DraftError::Work(WorkError::BadDraft { .. })),
        "{refused:?}"
    );
    let not_a_card = DraftTarget::Comment {
        card: asked.id.clone(),
    };
    assert!(
        matches!(
            d.mac
                .draft_save(&not_a_card, text("x", &[]), None, &d.limits)
                .await,
            Err(DraftError::Work(WorkError::WrongKind { .. }))
        ),
        "a draft is written on a card"
    );
}

/// A save for a card deleted since is answered `Gone`, its answers' too, so
/// the device stops trying; an id that never named a card is refused as
/// one, never taken for a deleted card.
#[tokio::test]
async fn a_deleted_card_is_gone_and_one_never_made_is_refused() {
    let d = devices().await;
    let made = card(&d.mac, "short-lived").await;
    let asked = question(&d.mac, "short-lived-q", &made).await;
    let comment = DraftTarget::Comment {
        card: made.id.clone(),
    };
    let answer = DraftTarget::Answer {
        card: made.id.clone(),
        question: asked.id.clone(),
    };
    d.mac
        .draft_save(&comment, text("Before it went", &[]), None, &d.limits)
        .await
        .expect("saved");
    let made = d.mac.node(&made.id).await.expect("read card");
    d.phone.delete_card(&made).await.expect("deleted");
    for target in [&comment, &answer] {
        let saved = d
            .mac
            .draft_save(target, text("After it went", &[]), None, &d.limits)
            .await;
        assert!(
            matches!(saved, Err(DraftError::Gone)),
            "{target:?}: {saved:?}"
        );
    }

    let never: hylla_model::NodeId = serde_json::from_value(serde_json::Value::String(
        "hylla.work@main/card/never-made".to_owned(),
    ))
    .expect("id");
    let refused = d
        .mac
        .draft_save(
            &DraftTarget::Comment { card: never },
            text("For nothing", &[]),
            None,
            &d.limits,
        )
        .await;
    assert!(
        matches!(
            refused,
            Err(DraftError::Work(WorkError::Storage(
                hylla_storage::StorageError::NodeNotFound { .. }
            )))
        ),
        "{refused:?}"
    );
}

/// A save on an archived card is refused as archived, its answers' too, and
/// writes nothing: the person unarchives it to keep writing. The draft kept
/// before the archive stays as it was, and saves land again once unarchived.
#[tokio::test]
async fn a_save_on_an_archived_card_is_refused_as_archived() {
    let d = devices().await;
    let made = card(&d.mac, "put-away").await;
    let asked = question(&d.mac, "put-away-q", &made).await;
    let comment = DraftTarget::Comment {
        card: made.id.clone(),
    };
    let answer = DraftTarget::Answer {
        card: made.id.clone(),
        question: asked.id.clone(),
    };
    let before = d
        .mac
        .draft_save(
            &comment,
            text("Before it was archived", &[]),
            None,
            &d.limits,
        )
        .await
        .expect("saved");
    let made = d.mac.node(&made.id).await.expect("read card");
    let archived = d
        .phone
        .archive_card(&made, Author::new("developer").expect("author"))
        .await
        .expect("archived");
    for (target, base) in [(&comment, Some(before.version)), (&answer, None)] {
        let saved = d
            .mac
            .draft_save(target, text("Typed after", &[]), base, &d.limits)
            .await;
        assert!(
            matches!(saved, Err(DraftError::Archived)),
            "{target:?}: {saved:?}"
        );
    }
    assert_eq!(
        d.mac
            .draft(&comment)
            .await
            .expect("read")
            .map(|k| k.content),
        Some(text("Before it was archived", &[])),
        "the refusal wrote nothing"
    );
    assert_eq!(d.mac.draft(&answer).await.expect("read"), None);
    assert_eq!(
        DraftError::Archived.to_string(),
        "This card is archived. Unarchive it to keep writing."
    );
    d.phone
        .unarchive_card(&archived, Author::new("developer").expect("author"))
        .await
        .expect("unarchived");
    d.mac
        .draft_save(
            &comment,
            text("Typed after", &[]),
            Some(before.version),
            &d.limits,
        )
        .await
        .expect("saves land once unarchived");
}

/// Every draft write moves the board's high water, so a device polling the
/// board's mark learns that a draft was saved, sent or cleared elsewhere.
#[tokio::test]
async fn every_draft_write_moves_the_high_water() {
    let d = devices().await;
    let on = card(&d.mac, "watched").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    let start = d.phone.high_water().await.expect("mark");
    let saved = d
        .mac
        .draft_save(&target, text("first", &[]), None, &d.limits)
        .await
        .expect("saved");
    let after_save = d.phone.high_water().await.expect("mark");
    assert!(after_save > start, "{start:?} -> {after_save:?}");
    let again = d
        .mac
        .draft_save(&target, text("second", &[]), Some(saved.version), &d.limits)
        .await
        .expect("saved over");
    let after_again = d.phone.high_water().await.expect("mark");
    assert!(
        after_again > after_save,
        "{after_save:?} -> {after_again:?}"
    );
    d.mac
        .draft_clear(&target, again.version)
        .await
        .expect("cleared");
    let after_clear = d.phone.high_water().await.expect("mark");
    assert!(
        after_clear > after_again,
        "{after_again:?} -> {after_clear:?}"
    );
}

/// Sent or thrown away, a draft is removed only as the device last read it:
/// a removal over a newer save is refused, and that save stays.
#[tokio::test]
async fn a_draft_is_removed_only_as_read() {
    let d = devices().await;
    let on = card(&d.mac, "clear").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    let read = d
        .mac
        .draft_save(&target, text("to send", &["planner"]), None, &d.limits)
        .await
        .expect("saved");
    let newer = d
        .phone
        .draft_save(
            &target,
            text("more, on the phone", &["planner"]),
            Some(read.version),
            &d.limits,
        )
        .await
        .expect("saved on the phone");
    let refused = d
        .mac
        .draft_clear(&target, read.version)
        .await
        .expect_err("a removal over the phone's newer text");
    assert!(
        matches!(&refused, DraftError::Stale { current: Some(now) } if now.content.text == "more, on the phone"),
        "{refused:?}"
    );
    d.phone
        .draft_clear(&target, newer.version)
        .await
        .expect("removed as read");
    assert_eq!(d.mac.draft(&target).await.expect("read"), None);
    d.mac
        .draft_clear(&target, newer.version)
        .await
        .expect("one already gone is passed over");
    // The next comment on the same card starts a draft afresh.
    let next = d
        .mac
        .draft_save(&target, text("the next thought", &[]), None, &d.limits)
        .await
        .expect("a new draft after one was sent");
    assert_eq!(
        d.phone.draft(&target).await.expect("read"),
        Some(next),
        "the other device opens it"
    );
}

/// A draft is sized only by the limits its caller gives, and keeps a blank
/// text with its picks. Over the declared limits it is refused whole,
/// writing nothing; under unbounded text limits, as the person's own
/// surfaces give, the same text is kept and reads back whole. Catches the
/// work graph deciding on its own whose text is bounded.
#[tokio::test]
async fn a_draft_is_sized_only_by_the_limits_given_and_a_blank_one_is_kept() {
    let d = devices().await;
    let on = card(&d.mac, "sized").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    let blank = d
        .mac
        .draft_save(&target, text("   ", &["planner"]), None, &d.limits)
        .await
        .expect("a blank draft keeps its picks");
    assert_eq!(blank.content.to, ["planner"]);
    let long = "x".repeat(200_000);
    let before = d.mac.high_water().await.expect("mark");
    let refused = d
        .mac
        .draft_save(&target, text(&long, &[]), Some(blank.version), &d.limits)
        .await
        .expect_err("over the declared limit");
    assert!(
        matches!(refused, DraftError::Work(WorkError::TooLong { .. })),
        "{refused:?}"
    );
    assert_eq!(d.mac.high_water().await.expect("mark"), before);
    let unbounded = d.limits.without_text_limits();
    let kept = d
        .mac
        .draft_save(&target, text(&long, &[]), Some(blank.version), &unbounded)
        .await
        .expect("unbounded text is kept");
    assert_eq!(
        d.phone
            .draft(&target)
            .await
            .expect("read")
            .map(|r| r.content.text),
        Some(long),
        "read back whole"
    );
    assert_eq!(kept.content.text.chars().count(), 200_000);
}

/// A removal racing a save from the same version never fails: one of them
/// lands, and the other is answered stale or finds it gone.
#[tokio::test]
async fn a_removal_racing_a_save_is_answered_never_failed() {
    let d = devices().await;
    let on = card(&d.mac, "racing").await;
    let target = DraftTarget::Comment {
        card: on.id.clone(),
    };
    for round in 0..20 {
        let read = d
            .mac
            .draft_save(
                &target,
                text(&format!("round {round}"), &[]),
                None,
                &d.limits,
            )
            .await
            .expect("saved");
        let (saved, cleared) = tokio::join!(
            d.phone.draft_save(
                &target,
                text("from the phone", &[]),
                Some(read.version),
                &d.limits
            ),
            d.mac.draft_clear(&target, read.version),
        );
        for outcome in [saved.map(|_| ()), cleared] {
            assert!(
                matches!(outcome, Ok(()) | Err(DraftError::Stale { .. })),
                "round {round}: {outcome:?}"
            );
        }
        if let Some(left) = d.mac.draft(&target).await.expect("read") {
            d.mac
                .draft_clear(&target, left.version)
                .await
                .expect("cleared for the next round");
        }
    }
}

/// No thread read meets a draft: it hangs on no edge, so the card's thread,
/// its people and its attachments are as they were.
#[tokio::test]
async fn no_thread_read_meets_a_draft() {
    let d = devices().await;
    let on = card(&d.mac, "quiet").await;
    let head_before = d.mac.head().await.expect("head");
    let thread_before = head_before.sources_into(&on.id, WorkEdgeKind::On);
    d.mac
        .draft_save(
            &DraftTarget::Comment {
                card: on.id.clone(),
            },
            text("private words", &["orchestrator"]),
            None,
            &d.limits,
        )
        .await
        .expect("saved");
    let head = d.mac.head().await.expect("head");
    assert_eq!(head.sources_into(&on.id, WorkEdgeKind::On), thread_before);
    for kind in [
        WorkNodeKind::Comment,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
        WorkNodeKind::Outcome,
    ] {
        for id in head.ids_of(kind) {
            assert_ne!(head.node(&id).expect("node").body, "private words");
        }
    }
    assert_eq!(head.ids_of(WorkNodeKind::Draft).len(), 1);
}
