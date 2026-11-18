//! The developer starts a DECLARED workflow from the desktop's own surface: the run drives, its
//! agent reaching the real `hylla serve`, lands a card on the board, and reports where it stopped.
//!
//! The capability still comes from `hylla capability mint` (minting stays on the CLI by ruling), so
//! this surface widens no authority — it presents a token exactly as `hylla_workflow_run` does.

#[path = "support/card_run.rs"]
mod card_run;

use card_run::{
    AFTER, ARTIFACT, BRANCH, DEVELOPER, Fixture, GATED, HOOK_SEED, HOUR_MS, SNAPSHOT, WF_ID,
    cascade,
};
use hylla_config::resolve_data_dirs;
use hylla_fe_api::WorkflowStartRequest;
use hylla_fe_api::workflow_start::{WorkflowStartError, WorkflowStarter};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::work_projection::card_key;
use hylla_work::{Author, WorkNodeKind};

/// The run the grant is minted for. Deliberately not the workflow id, so an outcome reporting the
/// run could not be echoing the id the caller typed.
const RUN_ID: &str = "run-start-from-the-app-4f19";

/// A uuid nobody minted.
const NEVER_MINTED: &str = "00000000-0000-4000-8000-000000000000";

/// Builds the desktop's starter over the fixture's own stores.
async fn starter(fixture: &Fixture) -> WorkflowStarter {
    // A fresh emitter must not mint into the millisecond the previous one last used.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let cascade = cascade(fixture.tmp.path());
    WorkflowStarter::new(
        fixture.settings().await,
        fixture.audit().await,
        resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
        cascade,
        Author::new(DEVELOPER).expect("author"),
        fixture.program.clone(),
    )
}

fn request(capability: &str) -> WorkflowStartRequest {
    WorkflowStartRequest {
        workflow_id: WF_ID.to_owned(),
        artifact_id: ARTIFACT.to_owned(),
        branch: BRANCH.to_owned(),
        snapshot: SNAPSHOT,
        capability: capability.to_owned(),
        hook_seed: HOOK_SEED,
    }
}

/// THE ORACLE. A minted capability starts the DECLARED workflow from this surface: the run drives
/// to its declared gate, reports the step it waits at, and the board holds that step's card.
///
/// The POSITIVE CONTROL and the refusal share one fixture, one audit db and one declaration, so a
/// starter that refused everything would fail here and one that admitted everything would fail the
/// refusal test below.
#[tokio::test(flavor = "multi_thread")]
async fn a_minted_capability_starts_the_declared_workflow_and_the_board_shows_its_card() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let audit = fixture.audit().await;
    let minted = mint_and_record_root(&audit, RUN_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);

    let outcome = starter(&fixture)
        .await
        .start(request(&minted.token))
        .await
        .expect("the minted capability starts the declared workflow");

    assert_eq!(
        outcome.run_id, RUN_ID,
        "the run id is the grant's, not the workflow id"
    );
    assert_eq!(outcome.status, "suspended", "{:?}", outcome.error);
    assert_eq!(
        outcome.waiting_step.as_deref(),
        Some(GATED),
        "the outcome names the declared gate the run waits at"
    );
    assert_ne!(
        outcome.waiting_step.as_deref(),
        Some(AFTER),
        "the run cannot be waiting at the step after its gate"
    );

    let work = fixture.work().await;
    let card = work
        .id_for(WorkNodeKind::Card, &card_key(RUN_ID, GATED))
        .expect("card id");
    assert_eq!(
        work.node(&card)
            .await
            .expect("the drive projected the gated step's card")
            .kind,
        WorkNodeKind::Card,
        "a started run is visible on the board"
    );
}

/// THE ORACLE. A capability nobody minted is REFUSED, the refusal names why, nothing is projected,
/// and neither the presented nor the minted token appears anywhere in the rendered refusal.
#[tokio::test(flavor = "multi_thread")]
async fn an_unminted_capability_is_refused_and_projects_nothing() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let audit = fixture.audit().await;
    let minted = mint_and_record_root(&audit, RUN_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant the refusal must not leak");
    drop(audit);
    assert_ne!(NEVER_MINTED, minted.token);

    let err = starter(&fixture)
        .await
        .start(request(NEVER_MINTED))
        .await
        .expect_err("a capability nobody minted must be refused");

    assert!(
        matches!(&err, WorkflowStartError::Run(inner)
        if matches!(**inner, hylla_runtime::run::DeclaredRunError::Admission(
            hylla_runtime::admission::AdmissionError::NotAdmitted
        ))),
        "the refusal names why: {err:?}"
    );

    let rendered = format!("{err} {err:?}");
    // Non-vacuity: the refusal really rendered, so the absence assertions below scan real text.
    assert!(!rendered.is_empty(), "the refusal rendered nothing");
    assert!(
        !rendered.contains(NEVER_MINTED),
        "the presented capability leaked: {rendered}"
    );
    assert!(
        !rendered.contains(&minted.token),
        "a minted capability leaked: {rendered}"
    );

    let cards = fixture
        .work()
        .await
        .nodes_of(WorkNodeKind::Card)
        .await
        .expect("read the board's cards");
    assert!(cards.is_empty(), "a refused start projected {cards:?}");
}

/// A blank field is refused BY NAME before anything is admitted: a start with no workflow id and a
/// start with no capability are different refusals, and neither drives a run.
#[tokio::test(flavor = "multi_thread")]
async fn a_blank_field_is_refused_by_name() {
    let fixture = Fixture::declare(HOUR_MS).await;

    let mut blank_id = request("some-token");
    blank_id.workflow_id = "  ".to_owned();
    let err = starter(&fixture)
        .await
        .start(blank_id)
        .await
        .expect_err("a blank workflow id is refused");
    assert!(
        matches!(
            err,
            WorkflowStartError::BlankField {
                field: "workflow_id"
            }
        ),
        "{err:?}"
    );

    let mut blank_cap = request("");
    blank_cap.workflow_id = WF_ID.to_owned();
    let err = starter(&fixture)
        .await
        .start(blank_cap)
        .await
        .expect_err("a blank capability is refused");
    assert!(
        matches!(
            err,
            WorkflowStartError::BlankField {
                field: "capability"
            }
        ),
        "{err:?}"
    );
}
