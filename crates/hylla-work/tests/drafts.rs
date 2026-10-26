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

/// A draft keeps text of any length the board takes, blank included, and
/// one longer than the declared limit is refused whole, writing nothing.
#[tokio::test]
async fn a_draft_over_the_limit_is_refused_and_a_blank_one_is_kept() {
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
