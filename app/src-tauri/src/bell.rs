//! The bell's notices, kept in `work.db` beside the board so they are still
//! there after a relaunch, and the same list on the desktop and the phone.
//! Each stays until the person clears it or opens what it points to.
//!
//! Every write tells every window, and every listening phone, with
//! [`BELL_CHANGED_EVENT`], so each re-reads the one list.

use hylla_fe_api::{BellKind, BellSource, NewNotice, Notice, WorkGraph};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};
use uuid::Uuid;

use crate::hylla::HyllaState;

/// The event every window and listening phone hears after the list changed.
pub const BELL_CHANGED_EVENT: &str = "hylla:bell-changed";

/// A notice to keep, as the webview sends it. `id` is the webview's, so it
/// shows the notice at once under the id it will read back.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BellAdd {
    pub id: Uuid,
    pub source: BellSource,
    pub agent: String,
    pub kind: BellKind,
    pub tab_id: u32,
    pub leaf_id: u32,
    pub session: Option<u32>,
    pub title: Option<String>,
    pub question_id: Option<String>,
    pub origin: Option<String>,
    pub read: bool,
}

/// One kept notice, as the webview reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BellNotice {
    pub id: String,
    pub source: BellSource,
    pub agent: String,
    pub kind: BellKind,
    pub tab_id: u32,
    pub leaf_id: u32,
    pub session: Option<u32>,
    pub shell_pid: Option<u32>,
    pub title: Option<String>,
    pub question_id: Option<String>,
    pub origin: Option<String>,
    /// When it was written, RFC 3339 in UTC.
    pub at: String,
    pub read: bool,
}

impl From<Notice> for BellNotice {
    fn from(n: Notice) -> Self {
        let r = n.record;
        Self {
            id: n.key.to_string(),
            source: r.source,
            agent: r.agent,
            kind: r.kind,
            tab_id: r.tab_id,
            leaf_id: r.leaf_id,
            session: r.session,
            shell_pid: r.shell_pid,
            title: r.title,
            question_id: r.question_id,
            origin: r.origin,
            at: r.at,
            read: r.read,
        }
    }
}

fn keys(ids: &[String]) -> Result<Vec<Uuid>, String> {
    ids.iter()
        .map(|id| Uuid::parse_str(id).map_err(|_| format!("{id:?} is not a notice's id")))
        .collect()
}

/// Every kept notice, newest first.
///
/// # Errors
/// `work.db` could not be read.
pub(crate) async fn list(work: &WorkGraph) -> Result<Vec<BellNotice>, String> {
    Ok(work
        .notices()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(BellNotice::from)
        .collect())
}

/// Keeps `add`. `shell_pid` finds the shell the notice's terminal runs now,
/// so a phone can refuse that terminal's number once another shell has it.
///
/// # Errors
/// A notice that cannot say what it opens, or a failed write.
pub(crate) async fn add(
    work: &WorkGraph,
    add: BellAdd,
    shell_pid: impl FnOnce(u32) -> Option<u32>,
) -> Result<BellNotice, String> {
    let notice = work
        .notice_add(NewNotice {
            key: add.id,
            source: add.source,
            agent: add.agent,
            kind: add.kind,
            tab_id: add.tab_id,
            leaf_id: add.leaf_id,
            session: add.session,
            shell_pid: add.session.and_then(shell_pid),
            title: add.title,
            question_id: add.question_id,
            origin: add.origin,
            read: add.read,
        })
        .await
        .map_err(|e| e.to_string())?;
    let notice = notice.into();
    #[cfg(all(feature = "wdio", target_os = "macos"))]
    crate::wdio_native::notice_persisted(&notice);
    Ok(notice)
}

/// Marks these notices seen; returns how many it marked.
///
/// # Errors
/// An id that names no notice, or a failed write.
pub(crate) async fn read(work: &WorkGraph, ids: &[String]) -> Result<usize, String> {
    work.notices_read(&keys(ids)?)
        .await
        .map_err(|e| e.to_string())
}

/// Takes these notices out of the bell for good; returns how many it took.
///
/// # Errors
/// An id that names no notice, or a failed write.
pub(crate) async fn clear(work: &WorkGraph, ids: &[String]) -> Result<usize, String> {
    work.notices_clear(&keys(ids)?)
        .await
        .map_err(|e| e.to_string())
}

/// Tells every window and listening phone the list changed. The write has
/// landed either way, so a failure to tell is logged, never returned.
fn tell<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = app.emit(BELL_CHANGED_EVENT, ()) {
        log::error!("bell: saved, but the windows were not told: {e}");
    }
}

/// [`add`] with the desktop's own shells, then tells everyone. The webview's
/// command and the phone's call both come here.
///
/// # Errors
/// As [`add`].
pub(crate) async fn add_told<R: Runtime>(
    app: &AppHandle<R>,
    work: &WorkGraph,
    notice: BellAdd,
) -> Result<BellNotice, String> {
    let kept = add(work, notice, crate::notices::shell_pid_of).await?;
    tell(app);
    Ok(kept)
}

/// [`read`], then tells everyone when it marked any.
///
/// # Errors
/// As [`read`].
pub(crate) async fn read_told<R: Runtime>(
    app: &AppHandle<R>,
    work: &WorkGraph,
    ids: &[String],
) -> Result<usize, String> {
    let marked = read(work, ids).await?;
    if marked > 0 {
        tell(app);
    }
    Ok(marked)
}

/// [`clear`], then tells everyone when it took any.
///
/// # Errors
/// As [`clear`].
pub(crate) async fn clear_told<R: Runtime>(
    app: &AppHandle<R>,
    work: &WorkGraph,
    ids: &[String],
) -> Result<usize, String> {
    let cleared = clear(work, ids).await?;
    if cleared > 0 {
        tell(app);
    }
    Ok(cleared)
}

#[tauri::command]
pub async fn hylla_bell_list(state: State<'_, HyllaState>) -> Result<Vec<BellNotice>, String> {
    list(state.work()).await
}

#[tauri::command]
pub async fn hylla_bell_add(
    app: AppHandle,
    state: State<'_, HyllaState>,
    notice: BellAdd,
) -> Result<BellNotice, String> {
    add_told(&app, state.work(), notice).await
}

#[tauri::command]
pub async fn hylla_bell_read(
    app: AppHandle,
    state: State<'_, HyllaState>,
    ids: Vec<String>,
) -> Result<usize, String> {
    read_told(&app, state.work(), &ids).await
}

#[tauri::command]
pub async fn hylla_bell_clear(
    app: AppHandle,
    state: State<'_, HyllaState>,
    ids: Vec<String>,
) -> Result<usize, String> {
    clear_told(&app, state.work(), &ids).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hylla;

    fn waiting(session: Option<u32>) -> BellAdd {
        BellAdd {
            id: Uuid::new_v4(),
            source: BellSource::Terminal,
            agent: "claude".to_owned(),
            kind: BellKind::Attention,
            tab_id: 2,
            leaf_id: 5,
            session,
            title: None,
            question_id: None,
            origin: Some("page-1".to_owned()),
            read: false,
        }
    }

    /// The webview's own words for a notice parse, unknown keys are refused,
    /// and what it reads back uses the same names.
    #[test]
    fn the_webview_shape_round_trips() {
        let id = Uuid::new_v4();
        let sent = serde_json::json!({
            "id": id, "source": "terminal", "agent": "orchestrator", "kind": "question",
            "tabId": 0, "leafId": 0, "session": null, "title": "Which lane?",
            "questionId": "hylla.work@main/question/q1", "origin": "page-1", "read": false,
        });
        let add: BellAdd = serde_json::from_value(sent.clone()).expect("parses");
        assert_eq!(add.kind, BellKind::Question);
        let mut extra = sent;
        extra["max"] = serde_json::json!(50);
        assert!(serde_json::from_value::<BellAdd>(extra).is_err());
    }

    /// Kept through a relaunch: a second app on the same data folder reads the
    /// notice the first one kept, with the shell its terminal ran.
    #[tokio::test]
    async fn a_kept_notice_is_read_back_after_a_relaunch_with_its_shell() {
        let root = tempfile::tempdir().expect("tempdir");
        let n = waiting(Some(41));
        {
            let (state, _storage) = hylla::test_state(root.path()).await;
            let kept = add(state.work(), n.clone(), |s| (s == 41).then_some(9001))
                .await
                .expect("kept");
            assert_eq!(kept.shell_pid, Some(9001));
        }
        let (state, _storage) = hylla::test_state(root.path()).await;
        let listed = list(state.work()).await.expect("listed");
        assert_eq!(listed.len(), 1);
        let got = &listed[0];
        assert_eq!(got.id, n.id.to_string());
        assert_eq!((got.tab_id, got.leaf_id, got.session), (2, 5, Some(41)));
        assert_eq!(got.shell_pid, Some(9001));
        assert_eq!(got.origin.as_deref(), Some("page-1"));
        assert!(!got.read);
    }

    /// No terminal named, no shell looked up.
    #[tokio::test]
    async fn a_notice_naming_no_terminal_keeps_no_shell() {
        let root = tempfile::tempdir().expect("tempdir");
        let (state, _storage) = hylla::test_state(root.path()).await;
        let kept = add(state.work(), waiting(None), |_| panic!("no lookup"))
            .await
            .expect("kept");
        assert_eq!(kept.shell_pid, None);
    }

    #[tokio::test]
    async fn read_and_clear_say_how_many_and_refuse_an_id_that_is_no_notices() {
        let root = tempfile::tempdir().expect("tempdir");
        let (state, _storage) = hylla::test_state(root.path()).await;
        let work = state.work();
        let a = add(work, waiting(None), |_| None).await.expect("a");
        let b = add(work, waiting(None), |_| None).await.expect("b");
        let both = [a.id.clone(), b.id.clone()];

        assert_eq!(read(work, &both).await, Ok(2));
        assert!(list(work).await.expect("list").iter().all(|n| n.read));
        assert_eq!(clear(work, std::slice::from_ref(&a.id)).await, Ok(1));
        assert_eq!(clear(work, &both).await, Ok(1));
        assert!(list(work).await.expect("list").is_empty());

        let bad = clear(work, &["n12".to_owned()]).await;
        assert_eq!(bad, Err("\"n12\" is not a notice's id".to_owned()));
    }

    #[tokio::test]
    async fn reading_a_board_bell_notice_never_receives_its_target() {
        let root = tempfile::tempdir().expect("owned fixture");
        let (state, _storage) = hylla::test_state(root.path()).await;
        let work = state.work();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "bell-is-not-viewed".to_owned(),
                    author: hylla_work::Author::new("orch").unwrap(),
                    title: "An unseen card".to_owned(),
                    column: "todo".to_owned(),
                    body: "Unseen words".to_owned(),
                    to: vec!["developer".to_owned()],
                },
                &hylla_work::DeclaredColumns::new(["todo"]).unwrap(),
            )
            .await
            .expect("card");
        let kept = add(
            work,
            BellAdd {
                source: BellSource::Local,
                kind: BellKind::Question,
                question_id: Some(card.id.as_str().to_owned()),
                ..waiting(None)
            },
            |_| None,
        )
        .await
        .expect("board notice");
        let mark = work.high_water().await.expect("graph mark");
        assert_eq!(read(work, &[kept.id]).await.expect("bell read"), 1);
        assert!(list(work).await.expect("bell rows")[0].read);
        let receipts = work
            .receipts_of(std::slice::from_ref(&card.id))
            .await
            .expect("actual receipt rows");
        assert!(
            receipts.values().all(Vec::is_empty),
            "bell read is not item view: {receipts:?}"
        );
        assert_eq!(work.high_water().await.expect("unchanged mark"), mark);
    }

    /// A notice that could not open anything is refused in words, and nothing
    /// is kept.
    #[tokio::test]
    async fn a_notice_that_opens_nothing_is_refused() {
        let root = tempfile::tempdir().expect("tempdir");
        let (state, _storage) = hylla::test_state(root.path()).await;
        let question = BellAdd {
            kind: BellKind::Question,
            ..waiting(None)
        };
        let err = add(state.work(), question, |_| None)
            .await
            .expect_err("refused");
        assert!(err.contains("names no board question"), "{err}");
        assert!(list(state.work()).await.expect("list").is_empty());
    }

    /// Each write that changed the list tells the windows; one that changed
    /// nothing tells nobody.
    #[tokio::test]
    async fn a_write_that_changed_the_list_tells_every_window() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tauri::Listener;

        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        app.listen_any(BELL_CHANGED_EVENT, move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let app = app.handle().clone();
        let work = state.work();
        let told = || heard.load(Ordering::SeqCst);

        let kept = add_told(&app, work, waiting(None)).await.expect("kept");
        assert_eq!(told(), 1, "a notice kept");
        let ids = [kept.id];
        assert_eq!(read_told(&app, work, &ids).await, Ok(1));
        assert_eq!(told(), 2, "a notice read");
        assert_eq!(read_told(&app, work, &ids).await, Ok(0));
        assert_eq!(told(), 2, "nothing left to read");
        assert_eq!(clear_told(&app, work, &ids).await, Ok(1));
        assert_eq!(told(), 3, "a notice cleared");
        assert_eq!(clear_told(&app, work, &ids).await, Ok(0));
        assert_eq!(told(), 3, "nothing left to clear");
    }
}
