//! Board attachments: files on this computer that a card points at.
//!
//! Every command takes an ATTACHMENT ID and nothing else. The path comes from
//! the work graph's record, so no caller, the phone included, can name a file
//! of its own choosing; no byte is read until the owner said they trust that
//! file; the size is checked against the declared limit before a byte is
//! read; and the bytes are served only while they still hash to what was
//! attached.
//!
//! A file a card links opens where every file opens, once its trust is read
//! here; a thumbnail shows the bytes read here, on the desktop and on the
//! phone. The one file handed to another app is a copy Hylla saved for the
//! person to mark up there (DL-585 item 3); the original never is.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hylla_fe_api::attachment_save::{
    attachment_place, attachment_place_choose, attachment_save_refusal, card_attach,
    copy_in_dropped, files_inside_open_folders, inside_open_folders, open_project_checked,
    open_project_set, AttachmentPlace, AttachmentSaveError, AttachmentSaveRefusal, OpenFolderUse,
    OpenProject, SavedAttachment, UploadPart, UploadStep,
};
use hylla_fe_api::card_write::{card_comment, card_create, card_write_refusal, CardWriteError};
use hylla_fe_api::work_board::{
    attachment_read, attachment_refusal, attachment_trust, attachment_trust_set, file_trust_rows,
    owner_decision, sentence, the_file, AttachmentRefusal, AttachmentTrust, FileTrustRow,
    KanbanBoardError,
};
use hylla_fe_api::{
    CardCommentRequest, CardCreateRequest, CardWriteOutcome, KanbanAttachment, WorkError,
};
use hylla_settings::{AttachmentLimits, SettingsDb};
use tauri::State;

use crate::hylla::HyllaState;
use crate::modules::workspace::WorkspaceRegistry;

/// How long verified bytes wait for their next part. A reader that stops
/// half way, such as a phone whose link dropped, never asks again, so what it
/// left is released on the next read after this.
const HELD_FOR: Duration = Duration::from_secs(120);

/// One whole verified read, held while its parts are asked for.
struct Held {
    at: Instant,
    file_name: String,
    bytes: Arc<Vec<u8>>,
}

/// Verified bytes of the files being read in parts, by attachment id.
///
/// A part is cut from one whole read that matched the hash recorded at
/// attach, so the parts of one read always join into exactly the bytes
/// attached, and the file is read and hashed once per open, not once per
/// part.
#[derive(Default)]
pub(crate) struct PartReads(Mutex<HashMap<String, Held>>);

impl PartReads {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Held>> {
        // A panic while held left at worst one stale entry; the map is still
        // whole, so the reads go on.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn take(&self, id: &str) -> Option<(String, Arc<Vec<u8>>)> {
        let mut held = self.lock();
        held.retain(|_, h| h.at.elapsed() < HELD_FOR);
        held.get(id).map(|h| (h.file_name.clone(), h.bytes.clone()))
    }

    fn keep(&self, id: &str, file_name: String, bytes: Arc<Vec<u8>>) {
        self.lock().insert(
            id.to_owned(),
            Held {
                at: Instant::now(),
                file_name,
                bytes,
            },
        );
    }

    fn release(&self, id: &str) {
        self.lock().remove(id);
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.lock().len()
    }
}

/// Why a part could not be served, before it is put in a reader's words.
pub(crate) enum PartError {
    /// The file could not be read as attached.
    Read(KanbanBoardError),
    /// The offset is past the end of the file named.
    PastEnd(String),
}

/// At most `max_part` bytes of attachment `attachment_id` from `offset`.
///
/// Offset 0 is a new open: the file is read afresh and checked against its
/// recorded size and hash, so a file changed or deleted since the last open
/// is refused. A later part comes from that same verified read while it is
/// held, and from a fresh verified read otherwise. The last part releases
/// the read.
pub(crate) async fn attachment_part(
    state: &HyllaState,
    attachment_id: &str,
    offset: u64,
    max_part: usize,
) -> Result<Vec<u8>, PartError> {
    let parts = state.part_reads();
    let held = if offset == 0 {
        None
    } else {
        parts.take(attachment_id)
    };
    let (file_name, bytes) = match held {
        Some(held) => held,
        None => {
            let (meta, bytes) = attachment_read(state.work(), state.settings(), attachment_id)
                .await
                .map_err(PartError::Read)?;
            (meta.file_name, Arc::new(bytes))
        }
    };
    let Some(start) = usize::try_from(offset)
        .ok()
        .filter(|start| *start <= bytes.len())
    else {
        parts.release(attachment_id);
        return Err(PartError::PastEnd(file_name));
    };
    let end = start.saturating_add(max_part).min(bytes.len());
    if end == bytes.len() {
        parts.release(attachment_id);
    } else {
        parts.keep(attachment_id, file_name, bytes.clone());
    }
    Ok(bytes[start..end].to_vec())
}

/// [`attachment_part`] in the desktop's words: a refusal names the file in
/// short words and keeps the full path for "More".
pub(crate) async fn attachment_part_desktop(
    state: &HyllaState,
    attachment_id: &str,
    offset: u64,
    max_part: usize,
) -> Result<Vec<u8>, AttachmentRefusal> {
    attachment_part(state, attachment_id, offset, max_part)
        .await
        .map_err(|e| match e {
            PartError::Read(e) => attachment_refusal(&e),
            PartError::PastEnd(name) => AttachmentRefusal::plain(past_end(&name)),
        })
}

/// [`attachment_part`] in words the phone reader can act on, never a path.
pub(crate) async fn phone_attachment_part(
    state: &HyllaState,
    attachment_id: &str,
    offset: u64,
    max_part: usize,
) -> Result<Vec<u8>, String> {
    attachment_part(state, attachment_id, offset, max_part)
        .await
        .map_err(|e| match e {
            PartError::Read(e) => phone_words(&e),
            PartError::PastEnd(name) => past_end(&name),
        })
}

fn past_end(file_name: &str) -> String {
    format!("Hylla asked for more of {file_name} than the file holds. Close the file and open it again.")
}

/// A refusal in words the phone reader can act on. The phone has no size
/// setting of its own, so a refusal that names a setting points at Settings
/// on the computer. It names the file, never its path: a computer's path
/// means nothing on the phone and tells whoever holds it how the computer's
/// folders are laid out. A refusal reason, or any other failure, can name a
/// folder too, so the phone is told only that the computer says why, and the
/// computer logs the full text. "Your computer", never "the desktop": on a
/// Mac that reads as the Desktop folder.
///
/// One refusal is the exception: a file the owner has not trusted yet. Its
/// short words still name no path, but the facts beside them do, because the
/// phone asks the owner the same "trust this file?" question and the path is
/// what they are asked to trust.
fn phone_words(e: &KanbanBoardError) -> String {
    match e {
        KanbanBoardError::Work(WorkError::AttachmentTooLarge { path, max_bytes, .. }) => sentence(&format!(
            "{} is over the {} limit for board files. To read it, raise \"{}\" in Hylla's Settings on your computer.",
            the_file(path),
            hylla_fe_api::plain_size(*max_bytes),
            hylla_settings::ATTACHMENT_LIMIT_NAME
        )),
        KanbanBoardError::AttachmentLimitsUndeclared => format!(
            "No size limit is set for board files, so Hylla cannot read this one. Set \"{}\" in Hylla's Settings on your computer.",
            hylla_settings::ATTACHMENT_LIMIT_NAME
        ),
        KanbanBoardError::Work(WorkError::AttachmentGone { path, .. }) => sentence(&format!(
            "{} was moved or deleted on your computer.",
            the_file(path)
        )),
        KanbanBoardError::Work(WorkError::AttachmentChanged { path }) => sentence(&format!(
            "{} changed after it was attached. Attach it again on your computer to share the new version.",
            the_file(path)
        )),
        KanbanBoardError::Work(WorkError::AttachmentRefused { path, .. }) => format!(
            "Hylla will not read {}. Open the card in Hylla on your computer to see why.",
            the_file(path)
        ),
        KanbanBoardError::Work(WorkError::UnknownAttachment { .. }) => {
            "This file is no longer on the board.".to_owned()
        }
        // A linked commit that is gone: never today's file in its place.
        KanbanBoardError::Work(WorkError::Link(
            hylla_fe_api::LinkError::RevisionUnavailable { path, .. },
        )) => format!("Can't show the linked version of {}.", the_file(path)),
        // The one refusal the phone gets whole, as its JSON text: the phone
        // shows the same "trust this file?" prompt the computer does, and the
        // owner cannot decide about a file without seeing which file it is.
        KanbanBoardError::AttachmentUntrusted(_) => {
            let refusal = attachment_refusal(e);
            serde_json::to_string(&refusal).unwrap_or(refusal.error)
        }
        other => {
            log::warn!("hylla: the phone could not read an attachment: {other}");
            "Hylla could not read this file. Open the card in Hylla on your computer to see why.".to_owned()
        }
    }
}

/// The bytes of one attachment from `offset`, raw, for the in-app viewer.
/// The webview's channel has no frame limit, so offset 0 answers the whole
/// file; the phone asks the same command over its link and gets parts.
#[tauri::command]
pub async fn hylla_attachment_read(
    state: State<'_, HyllaState>,
    attachment_id: String,
    offset: u64,
) -> Result<tauri::ipc::Response, AttachmentRefusal> {
    attachment_part_desktop(&state, &attachment_id, offset, usize::MAX)
        .await
        .map(tauri::ipc::Response::new)
}

/// What a linked file reads as by its pin, named by its attachment id and
/// nothing else, without its bytes: the trust question when the owner has not
/// said yes, else whether it changed since the link and how many lines it
/// holds. The bytes come in parts through [`hylla_attachment_read`], which
/// reads the same pin, so the phone never needs more than one frame here.
#[tauri::command]
pub async fn hylla_link_read(
    state: State<'_, HyllaState>,
    attachment_id: String,
) -> Result<hylla_fe_api::work_board::LinkRead, AttachmentRefusal> {
    hylla_fe_api::work_board::link_read(state.work(), state.settings(), &attachment_id)
        .await
        .map_err(|e| attachment_refusal(&e))
}

/// Tauri-free core of [`hylla_link_probe`].
pub(crate) async fn link_probe_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    request: hylla_fe_api::LinkProbeRequest,
) -> Result<hylla_fe_api::card_write::LinkProbe, Box<AttachmentSaveRefusal>> {
    files_authorized(registry, std::slice::from_ref(&request.path))?;
    hylla_fe_api::card_write::link_probe(state.work(), state.settings(), request)
        .await
        .map_err(|e| Box::new(hylla_fe_api::card_write::card_write_refusal(&e)))
}

/// What linking a file would pin, read by the line chooser before lines are
/// picked, with nothing written: its commit and branch, whether its
/// uncommitted edits are left out, whether a detached `HEAD` made the branch
/// the one the request named, and whether it would be copied in. The file
/// is a path the caller names, the phone's included, so it must be inside a
/// folder open in Hylla.
#[tauri::command]
pub async fn hylla_link_probe(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    request: hylla_fe_api::LinkProbeRequest,
) -> Result<hylla_fe_api::card_write::LinkProbe, Box<AttachmentSaveRefusal>> {
    link_probe_impl(&state, &registry, request).await
}

/// One page of what the `[[` picker may offer, saying how many match in all.
/// Files come from the open project only, by name; nothing is read.
#[tauri::command]
pub async fn hylla_link_candidates(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::links::LinkCandidatesRequest,
) -> Result<hylla_fe_api::links::LinkCandidates, String> {
    hylla_fe_api::links::link_candidates(state.work(), state.settings(), request)
        .await
        .map_err(|e| e.to_string())
}

/// Whether each file linked on a card changed since its link, computed now;
/// a file the owner has not trusted is read for nothing.
#[tauri::command]
pub async fn hylla_link_status(
    state: State<'_, HyllaState>,
    card_id: String,
) -> Result<hylla_fe_api::links::LinkStatus, String> {
    hylla_fe_api::links::link_status(state.work(), state.settings(), &card_id)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri-free core of [`hylla_attachment_trust`].
pub(crate) async fn attachment_trust_impl(
    state: &HyllaState,
    attachment_id: &str,
) -> Result<AttachmentTrust, AttachmentRefusal> {
    attachment_trust(state.work(), state.settings(), attachment_id)
        .await
        .map_err(|e| attachment_refusal(&e))
}

/// What Hylla knows about one linked file, its path included, and whether the
/// owner trusts it, named by its attachment id and nothing else. The file is
/// not touched. The app reads this before it opens the file where every file
/// opens, and asks "trust this file?" first when the answer is not yes.
#[tauri::command]
pub async fn hylla_attachment_trust(
    state: State<'_, HyllaState>,
    attachment_id: String,
) -> Result<AttachmentTrust, AttachmentRefusal> {
    attachment_trust_impl(&state, &attachment_id).await
}

/// Tauri-free core of [`hylla_attachment_trust_set`].
pub(crate) async fn attachment_trust_set_impl(
    state: &HyllaState,
    attachment_id: &str,
    decision: &str,
) -> Result<AttachmentTrust, AttachmentRefusal> {
    let decision = owner_decision(decision).map_err(AttachmentRefusal::plain)?;
    // A read in parts began under the earlier answer; the next part must
    // meet the new one.
    state.part_reads().release(attachment_id);
    attachment_trust_set(state.work(), state.settings(), attachment_id, decision)
        .await
        .map_err(|e| attachment_refusal(&e))
}

/// The owner's answer to "trust this file?" for one linked file, named by its
/// attachment id and nothing else: `decision` is `trusted` or `denied`.
/// Answers the file's facts with its new state.
///
/// Only the app calls this, on the computer or the paired phone, when a
/// person presses a button in the prompt. No agent tool reaches it.
#[tauri::command]
pub async fn hylla_attachment_trust_set(
    state: State<'_, HyllaState>,
    attachment_id: String,
    decision: String,
) -> Result<AttachmentTrust, AttachmentRefusal> {
    attachment_trust_set_impl(&state, &attachment_id, &decision).await
}

/// Every file decision the owner has made, for Settings.
#[tauri::command]
pub async fn hylla_file_trust_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<FileTrustRow>, String> {
    file_trust_rows(state.settings())
        .await
        .map_err(|e| e.to_string())
}

/// Removes the decision stored for exactly `path`; `true` when one existed.
/// It grants nothing: the file is back to not asked about.
#[tauri::command]
pub async fn hylla_file_trust_revoke(
    state: State<'_, HyllaState>,
    path: String,
) -> Result<bool, String> {
    state
        .settings()
        .file_trust_revoke(camino::Utf8PathBuf::from(path))
        .await
        .map_err(|e| e.to_string())
}

/// Removes the folder of PDF copies. Nothing writes one: a PDF is read from
/// the linked file and shown in Hylla. A release that opened PDFs in another
/// app left copies of the user's files there, so each launch removes them.
pub(crate) fn clear_copies(dir: &Path) {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // A copy left behind costs disk, never correctness: nothing reads it.
        Err(e) => log::warn!(
            "hylla: could not remove the PDF copies at {}: {e}",
            dir.display()
        ),
    }
}

/// The header naming which file a part of a new attachment belongs to and
/// where it starts: an [`UploadPart`] as JSON, kept to ASCII by the sender.
pub(crate) const PART_HEADER: &str = "x-hylla-part";

/// A new attachment's folder is inside a folder this desktop opened.
fn authorized(registry: &WorkspaceRegistry, dir: &str) -> Result<(), Box<AttachmentSaveRefusal>> {
    inside_open_folders(
        |real| registry.is_authorized(real),
        dir,
        OpenFolderUse::Folder,
    )
}

/// Every file a card or an answer is to link to is inside a folder this
/// desktop opened.
pub(crate) fn files_authorized(
    registry: &WorkspaceRegistry,
    paths: &[String],
) -> Result<(), Box<AttachmentSaveRefusal>> {
    files_inside_open_folders(|real| registry.is_authorized(real), paths)
}

fn refused(e: &AttachmentSaveError) -> Box<AttachmentSaveRefusal> {
    if matches!(
        e,
        AttachmentSaveError::Settings(_)
            | AttachmentSaveError::Board(_)
            | AttachmentSaveError::Io { .. }
    ) {
        log::warn!("hylla: a new attachment failed: {e}");
    }
    Box::new(attachment_save_refusal(e))
}

/// Tauri-free core of [`hylla_attachment_place`].
pub(crate) async fn attachment_place_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    dir: &str,
) -> Result<AttachmentPlace, Box<AttachmentSaveRefusal>> {
    authorized(registry, dir)?;
    attachment_place(state.work(), state.settings(), Path::new(dir))
        .await
        .map_err(|e| refused(&e))
}

/// Where a new attachment made while working in `dir` is saved, shown before
/// the person adds one; no folder when they must choose one first.
#[tauri::command]
pub async fn hylla_attachment_place(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    dir: String,
) -> Result<AttachmentPlace, Box<AttachmentSaveRefusal>> {
    attachment_place_impl(&state, &registry, &dir).await
}

/// The event every window, the paired phone's included, hears when the
/// project the desktop has open changes; its payload is [`OpenProject`].
pub const OPEN_PROJECT_EVENT: &str = "hylla://open-project";

/// Tauri-free core of [`hylla_open_project`]: the open project, and whether
/// this read closed one whose folder had gone, which the caller announces.
pub(crate) async fn open_project_impl(
    state: &HyllaState,
) -> Result<(OpenProject, bool), Box<AttachmentSaveRefusal>> {
    open_project_checked(state.work(), state.settings())
        .await
        .map_err(|e| refused(&e))
}

/// Tauri-free core of [`hylla_open_project_set`]: opens the project `dir` is
/// in, inside a folder open in Hylla, and answers it with whether it changed.
/// A terminal moving to a folder that is no project, or that is outside any
/// git repository, never takes the open project away; `chosen` is the person
/// picking `dir` in the project picker, which opens a loose folder too.
pub(crate) async fn open_project_set_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    dir: &str,
    chosen: bool,
) -> Result<(OpenProject, bool), Box<AttachmentSaveRefusal>> {
    authorized(registry, dir)?;
    open_project_set(state.work(), state.settings(), Path::new(dir), chosen)
        .await
        .map_err(|e| refused(&e))
}

/// Tells every window, and the paired phone, which project is open now.
pub(crate) fn announce_open_project<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    open: &OpenProject,
) {
    use tauri::Emitter;
    if let Err(e) = app.emit(OPEN_PROJECT_EVENT, open) {
        // The project is saved; a window that missed this reads it when it
        // next asks, so a lost event costs only how soon it shows.
        log::warn!("hylla: could not announce the open project: {e}");
    }
}

/// The project the desktop has open: where a new file is saved on every
/// surface. None until one is opened or chosen, or once its folder has gone.
#[tauri::command]
pub async fn hylla_open_project(
    app: tauri::AppHandle,
    state: State<'_, HyllaState>,
) -> Result<OpenProject, Box<AttachmentSaveRefusal>> {
    let (open, closed) = open_project_impl(&state).await?;
    if closed {
        announce_open_project(&app, &open);
    }
    Ok(open)
}

/// Opens the project `dir` is in, on the desktop and the paired phone at
/// once. The desktop calls it as the person moves between terminals; a
/// person choosing a project calls it from either, with `chosen` true.
#[tauri::command]
pub async fn hylla_open_project_set(
    app: tauri::AppHandle,
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    dir: String,
    chosen: Option<bool>,
) -> Result<OpenProject, Box<AttachmentSaveRefusal>> {
    let (open, changed) =
        open_project_set_impl(&state, &registry, &dir, chosen.unwrap_or(false)).await?;
    if changed {
        announce_open_project(&app, &open);
    }
    Ok(open)
}

/// Tauri-free core of [`hylla_attachment_place_choose`].
pub(crate) async fn attachment_place_choose_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    project: &str,
    folder: Option<&str>,
) -> Result<AttachmentPlace, Box<AttachmentSaveRefusal>> {
    authorized(registry, project)?;
    if let Some(folder) = folder {
        authorized(registry, folder)?;
    }
    attachment_place_choose(state.work(), state.settings(), project, folder)
        .await
        .map_err(|e| refused(&e))
}

/// Records the folder one project saves new attachments in, chosen in
/// Hylla's own file browser; `None` returns the project to its default.
#[tauri::command]
pub async fn hylla_attachment_place_choose(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    project: String,
    folder: Option<String>,
) -> Result<AttachmentPlace, Box<AttachmentSaveRefusal>> {
    attachment_place_choose_impl(&state, &registry, &project, folder.as_deref()).await
}

/// Tauri-free core of [`hylla_attachment_save`]: `part` is the
/// [`PART_HEADER`] value, `bytes` the part itself.
pub(crate) async fn attachment_save_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    part: &str,
    bytes: &[u8],
) -> Result<UploadStep, Box<AttachmentSaveRefusal>> {
    let part: UploadPart = serde_json::from_str(part).map_err(|e| {
        Box::new(AttachmentSaveRefusal {
            error: "Hylla could not read which file this is. Add it again.".to_owned(),
            detail: Some(format!("{PART_HEADER}: {e}")),
            choose_folder_for: None,
            open_folder: None,
            choose_project: false,
            ..Default::default()
        })
    })?;
    authorized(registry, &part.dir)?;
    state
        .uploads()
        .part(state.work(), state.settings(), part, bytes)
        .await
        .map_err(|e| refused(&e))
}

/// One part of a new attachment, raw, with [`PART_HEADER`] naming it; the
/// whole file when it fits one part. The part that completes the file saves
/// it in the project's attachments folder and answers where.
#[tauri::command]
pub async fn hylla_attachment_save(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    request: tauri::ipc::Request<'_>,
) -> Result<UploadStep, Box<AttachmentSaveRefusal>> {
    let missing = |what: &str| {
        Box::new(AttachmentSaveRefusal {
            error: "Hylla could not read this file. Add it again.".to_owned(),
            detail: Some(format!("hylla_attachment_save: {what}")),
            choose_folder_for: None,
            open_folder: None,
            choose_project: false,
            ..Default::default()
        })
    };
    let part = request
        .headers()
        .get(PART_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| missing("no part header"))?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(missing("the body is not raw bytes"));
    };
    attachment_save_impl(&state, &registry, part, bytes).await
}

/// Tauri-free core of [`hylla_attachment_copy_in`].
pub(crate) async fn attachment_copy_in_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    held_in: &Path,
    dir: &str,
    source: &str,
    send: Option<&str>,
) -> Result<SavedAttachment, Box<AttachmentSaveRefusal>> {
    authorized(registry, dir)?;
    copy_in_dropped(state.work(), state.settings(), dir, source, held_in, send)
        .await
        .map_err(|e| refused(&e))
}

/// A file dragged in from Finder, saved as a NEW attachment: a copy of it
/// goes into the project's attachments folder, as a pasted file does. Only
/// this window takes a drop, so only it has this command; the phone sends a
/// file's bytes instead. `send` names the comment or card the file is saved
/// for, so one taken out before sending is removed once it lands.
#[tauri::command]
pub async fn hylla_attachment_copy_in(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    holding: State<'_, crate::file_drop::Holding>,
    dir: String,
    source: String,
    send: Option<String>,
) -> Result<SavedAttachment, Box<AttachmentSaveRefusal>> {
    attachment_copy_in_impl(
        &state,
        &registry,
        &holding.0,
        &dir,
        &source,
        send.as_deref(),
    )
    .await
}

/// What `hylla_card_attach` asks: files on this computer, onto a card or a
/// node on it.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardAttachRequest {
    /// Work-graph node id of the card.
    pub card_id: String,
    /// A node on the card to attach to instead of the card itself.
    #[serde(default)]
    pub target_id: Option<String>,
    /// Absolute paths of the files.
    pub paths: Vec<String>,
}

/// Tauri-free core of [`hylla_card_attach`].
pub(crate) async fn card_attach_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    request: CardAttachRequest,
) -> Result<Vec<KanbanAttachment>, Box<AttachmentSaveRefusal>> {
    files_authorized(registry, &request.paths)?;
    card_attach(
        state.work(),
        state.settings(),
        state.card_answer().developer(),
        &request.card_id,
        request.target_id.as_deref(),
        request.paths,
    )
    .await
    .map_err(|e| refused(&e))
}

/// Attaches files on this computer to a card, or to a node on it, as the
/// developer. Every file is checked before anything is written, and each
/// must be inside a folder open in Hylla.
#[tauri::command]
pub async fn hylla_card_attach(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    request: CardAttachRequest,
) -> Result<Vec<KanbanAttachment>, Box<AttachmentSaveRefusal>> {
    card_attach_impl(&state, &registry, request).await
}

fn write_refused(e: &CardWriteError) -> Box<AttachmentSaveRefusal> {
    if matches!(
        e,
        CardWriteError::Board(_) | CardWriteError::Settings(_) | CardWriteError::Work(_)
    ) {
        log::warn!("hylla: a card or comment was not saved: {e}");
    }
    Box::new(card_write_refusal(e))
}

/// Tauri-free core of [`hylla_card_create`].
pub(crate) async fn card_create_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    request: CardCreateRequest,
) -> Result<CardWriteOutcome, Box<AttachmentSaveRefusal>> {
    let _request = state.board_request().map_err(|error| {
        Box::new(AttachmentSaveRefusal {
            error,
            ..Default::default()
        })
    })?;
    files_authorized(registry, &request.sent_paths())?;
    card_create(
        state.work(),
        state.settings(),
        state.card_answer().developer(),
        request,
    )
    .await
    .map_err(|e| write_refused(&e))
}

/// The person makes a board card, with the files they added in the
/// composer attached to it. Every file must be inside a folder open in
/// Hylla, and every check runs before anything is written.
#[tauri::command]
pub async fn hylla_card_create(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    request: CardCreateRequest,
) -> Result<CardWriteOutcome, Box<AttachmentSaveRefusal>> {
    card_create_impl(&state, &registry, request).await
}

/// Tauri-free core of [`hylla_card_comment`].
pub(crate) async fn card_comment_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    request: CardCommentRequest,
) -> Result<CardWriteOutcome, Box<AttachmentSaveRefusal>> {
    let _request = state.board_request().map_err(|error| {
        Box::new(AttachmentSaveRefusal {
            error,
            ..Default::default()
        })
    })?;
    files_authorized(registry, &request.sent_paths())?;
    card_comment(
        state.work(),
        state.settings(),
        state.card_answer().developer(),
        request,
    )
    .await
    .map_err(|e| write_refused(&e))
}

/// The person comments on a card, with the files they added in the composer
/// attached to the comment. Checked as [`hylla_card_create`] is.
#[tauri::command]
pub async fn hylla_card_comment(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    request: CardCommentRequest,
) -> Result<CardWriteOutcome, Box<AttachmentSaveRefusal>> {
    #[cfg(feature = "wdio")]
    if crate::wdio_fault::drop_comment_before_write(&request.card_id).await {
        return Err(Box::new(AttachmentSaveRefusal {
            error: "wdio transport response dropped before write".to_owned(),
            ..Default::default()
        }));
    }
    #[cfg(feature = "wdio")]
    let fault_card = request.card_id.clone();
    let saved = card_comment_impl(&state, &registry, request).await?;
    #[cfg(feature = "wdio")]
    crate::wdio_fault::hold_comment_response(&fault_card).await;
    Ok(saved)
}

/// Saves a copy of a card's file beside it, for the person to mark up in
/// another app (DL-585 item 3). The file is read as an open reads it: by id,
/// trusted, and only while it still hashes as attached. `send` is the key the
/// copy's comment is written under; a copy it never links is removed.
#[tauri::command]
pub async fn hylla_markup_copy(
    state: State<'_, HyllaState>,
    attachment_id: String,
    send: String,
) -> Result<SavedAttachment, Box<AttachmentSaveRefusal>> {
    hylla_fe_api::markup::markup_copy(state.work(), state.settings(), &attachment_id, &send)
        .await
        .map_err(|e| Box::new(hylla_fe_api::markup::markup_copy_refusal(&e)))
}

/// Tauri-free core of [`hylla_markup_copy_now`].
pub(crate) async fn markup_copy_now_impl(
    state: &HyllaState,
    registry: &WorkspaceRegistry,
    path: &str,
) -> Result<SavedAttachment, Box<AttachmentSaveRefusal>> {
    files_authorized(registry, &[path.to_owned()])?;
    hylla_fe_api::markup::markup_copy_now(state.work(), state.settings(), path)
        .await
        .map_err(|e| Box::new(hylla_fe_api::markup::markup_copy_refusal(&e)))
}

/// A marked copy as it is now, so Send waits until the person has saved it.
/// Only a file inside a folder open in Hylla is read.
#[tauri::command]
pub async fn hylla_markup_copy_now(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    path: String,
) -> Result<SavedAttachment, Box<AttachmentSaveRefusal>> {
    markup_copy_now_impl(&state, &registry, &path).await
}

/// The app a marked copy opens in: macOS's own, which has the markup tools
/// this app lacks (DL-585 item 3).
const MARKUP_APP: &str = "Preview";

/// Opens a marked copy in Preview. Only a file inside a folder open in Hylla
/// is handed over.
#[tauri::command]
pub async fn hylla_markup_open_elsewhere(
    app: tauri::AppHandle,
    registry: State<'_, WorkspaceRegistry>,
    path: String,
) -> Result<(), Box<AttachmentSaveRefusal>> {
    use tauri_plugin_opener::OpenerExt;
    files_authorized(&registry, std::slice::from_ref(&path))?;
    if !cfg!(target_os = "macos") {
        return Err(Box::new(AttachmentSaveRefusal {
            error: "Marking up a copy in another app works on a Mac.".to_owned(),
            detail: None,
            choose_folder_for: None,
            open_folder: None,
            choose_project: false,
            ..Default::default()
        }));
    }
    app.opener().open_path(path, Some(MARKUP_APP)).map_err(|e| {
        Box::new(AttachmentSaveRefusal {
            error: format!("{MARKUP_APP} did not open the copy."),
            detail: Some(e.to_string()),
            choose_folder_for: None,
            open_folder: None,
            choose_project: false,
            ..Default::default()
        })
    })
}

/// The attachment size limit on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentLimitsWire {
    /// The largest file, in bytes, a card may attach or read back; above zero.
    pub max_bytes: u64,
}

async fn limits_get_impl(settings: &SettingsDb) -> Result<Option<AttachmentLimitsWire>, String> {
    Ok(settings
        .attachment_limits()
        .await
        .map_err(|e| e.to_string())?
        .map(|l| AttachmentLimitsWire {
            max_bytes: l.max_bytes.get(),
        }))
}

/// A zero is refused before any write; the answer is the row read back.
async fn limits_set_impl(
    settings: &SettingsDb,
    limits: AttachmentLimitsWire,
) -> Result<AttachmentLimitsWire, String> {
    let max_bytes = std::num::NonZeroU64::new(limits.max_bytes)
        .ok_or_else(|| "The largest attachment must be more than 0 bytes.".to_owned())?;
    settings
        .attachment_limits_set(&AttachmentLimits { max_bytes })
        .await
        .map_err(|e| e.to_string())?;
    limits_get_impl(settings)
        .await?
        .ok_or_else(|| "The attachment limit is absent after it was saved.".to_owned())
}

/// The declared attachment size limit; `None` when none is declared.
#[tauri::command]
pub async fn hylla_attachment_limits_get(
    state: State<'_, HyllaState>,
) -> Result<Option<AttachmentLimitsWire>, String> {
    limits_get_impl(state.settings()).await
}

/// Declares the attachment size limit, replacing any earlier one.
#[tauri::command]
pub async fn hylla_attachment_limits_set(
    state: State<'_, HyllaState>,
    limits: AttachmentLimitsWire,
) -> Result<AttachmentLimitsWire, String> {
    limits_set_impl(state.settings(), limits).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_limit_commands_read_and_set_the_row_the_attach_path_checks() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        assert_eq!(limits_get_impl(&db).await.expect("get"), None);
        let set = limits_set_impl(&db, AttachmentLimitsWire { max_bytes: 4096 })
            .await
            .expect("set");
        assert_eq!(set, AttachmentLimitsWire { max_bytes: 4096 });
        let refused = limits_set_impl(&db, AttachmentLimitsWire { max_bytes: 0 })
            .await
            .expect_err("zero");
        assert!(refused.contains("more than 0 bytes"), "{refused}");
        assert_eq!(
            db.attachment_limits()
                .await
                .expect("read")
                .map(|l| l.max_bytes.get()),
            Some(4096)
        );
    }

    /// Copies an earlier release left behind go at launch, with their
    /// folder; a folder that was never there is not an error.
    #[test]
    fn copies_an_earlier_release_left_are_removed() {
        let root = tempfile::tempdir().expect("root");
        let copies = root.path().join("attachment-copies");
        std::fs::create_dir_all(copies.join("one")).expect("folder");
        std::fs::write(copies.join("one").join("paper.pdf"), b"%PDF-1.7").expect("copy");
        clear_copies(&copies);
        assert!(!copies.exists());
        clear_copies(&copies);
        assert!(!copies.exists());
    }

    /// Attaches `path` to a new card, and answers "trust this file?" with yes
    /// as the owner would, so the test reads what it attached.
    async fn attach(state: &HyllaState, path: &Path) -> hylla_fe_api::WorkNode {
        let node = attach_unasked(state, path).await;
        attachment_trust_set_impl(state, node.id.as_str(), "trusted")
            .await
            .expect("the owner trusts the file");
        node
    }

    /// The prompt's facts from a refusal, or a panic saying what came instead.
    fn asked(refusal: AttachmentRefusal) -> AttachmentTrust {
        *refusal
            .trust
            .unwrap_or_else(|| panic!("refused for another reason: {}", refusal.error))
    }

    /// The gate itself: on the desktop and over the phone's link, a linked
    /// file's bytes are refused until the owner says yes; "no" is kept; and
    /// both readers refuse in the same typed way, with the same facts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn no_reader_gets_a_file_the_owner_has_not_trusted() {
        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let files = tempfile::tempdir().expect("files");
        let pdf = files.path().join("paper.pdf");
        let bytes: Vec<u8> = b"%PDF-1.7\n"
            .iter()
            .copied()
            .chain((0..5000u32).map(|i| (i % 251) as u8))
            .collect();
        std::fs::write(&pdf, &bytes).expect("pdf");
        let node = attach_unasked(&state, &pdf).await;
        let id = node.id.as_str();

        async fn both_refuse(state: &HyllaState, id: &str) -> AttachmentTrust {
            let desktop = attachment_bytes(state, id)
                .await
                .expect_err("the desktop refuses");
            let phone = phone_attachment_part(state, id, 0, 2048)
                .await
                .expect_err("the phone refuses");
            // The phone's refusal is the desktop's, as JSON text.
            let phone: AttachmentRefusal =
                serde_json::from_str(&phone).expect("the phone's refusal is structured");
            assert_eq!(phone, desktop);
            asked(desktop)
        }
        let both = |state| both_refuse(state, id);

        let first = both(&state).await;
        assert_eq!(first.state, "unknown");
        assert_eq!(first.file_name, "paper.pdf");
        assert_eq!(first.attached_by, "orchestrator");
        assert_eq!(first.attached_to, "card");
        assert_eq!(first.card_title.as_deref(), Some("Files"));
        assert_eq!(
            std::path::Path::new(&first.path),
            pdf.canonicalize().expect("real path")
        );
        assert_eq!(state.part_reads().held(), 0, "nothing was read");
        // A later part with nothing held is a new read, so it is gated too.
        assert!(phone_attachment_part(&state, id, 2048, 2048).await.is_err());

        // An answer that is not one of the two is refused, and decides nothing.
        for bad in ["unknown", "yes", ""] {
            let refused = attachment_trust_set_impl(&state, id, bad)
                .await
                .expect_err("not an answer");
            assert!(refused.error.contains("expected"), "{}", refused.error);
        }
        assert_eq!(both(&state).await.state, "unknown");

        // "Don't open" is kept.
        let denied = attachment_trust_set_impl(&state, id, "denied")
            .await
            .expect("deny");
        assert_eq!(denied.state, "denied");
        assert_eq!(both(&state).await.state, "denied");
        assert_eq!(both(&state).await.state, "denied");

        // "Trust and open" opens it, on both.
        let trusted = attachment_trust_set_impl(&state, id, "trusted")
            .await
            .expect("trust");
        assert_eq!(trusted.state, "trusted");
        assert_eq!(attachment_bytes(&state, id).await.expect("whole"), bytes);
        assert_eq!(phone_parts(&state, id, 2048).await.concat(), bytes);

        // Changing the answer while the phone is part way through a file
        // stops the rest of it.
        let part = phone_attachment_part(&state, id, 0, 2048)
            .await
            .expect("the first part");
        assert_eq!(part.len(), 2048);
        assert_eq!(state.part_reads().held(), 1);
        attachment_trust_set_impl(&state, id, "denied")
            .await
            .expect("deny");
        assert_eq!(state.part_reads().held(), 0);
        let rest = phone_attachment_part(&state, id, 2048, 2048)
            .await
            .expect_err("the rest is refused");
        let rest: AttachmentRefusal = serde_json::from_str(&rest).expect("structured");
        assert_eq!(asked(rest).state, "denied");
    }

    /// Attaches `path` to a new card. Attaching answers nothing.
    async fn attach_unasked(state: &HyllaState, path: &Path) -> hylla_fe_api::WorkNode {
        let author = || hylla_fe_api::Author::new("orchestrator").expect("author");
        let card = state
            .work()
            .create_card(
                hylla_fe_api::NewCard {
                    key: uuid::Uuid::new_v4().to_string(),
                    author: author(),
                    title: "Files".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let policy = hylla_fe_api::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .expect("limits")
                .max_bytes,
        );
        state
            .work()
            .attach(
                &card.id,
                author(),
                hylla_fe_api::AttachmentFile::probe(path, None, &policy).expect("probe"),
            )
            .await
            .expect("attach")
    }

    /// A PDF reaches the viewer as the linked file's own bytes, on the desktop
    /// in one answer and on the phone in parts, and reading it writes nothing
    /// under Hylla's data folder.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pdf_is_read_from_the_linked_file_and_never_copied() {
        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let files = tempfile::tempdir().expect("files");
        let pdf = files.path().join("paper.pdf");
        let bytes: Vec<u8> = b"%PDF-1.7\n"
            .iter()
            .copied()
            .chain((0..5000u32).map(|i| (i % 251) as u8))
            .collect();
        std::fs::write(&pdf, &bytes).expect("pdf");
        let node = attach(&state, &pdf).await;
        let pdfs_under_root = || {
            walk(root.path())
                .into_iter()
                .filter(|p| std::fs::read(p).is_ok_and(|b| b.starts_with(b"%PDF-")))
                .collect::<Vec<_>>()
        };
        assert_eq!(pdfs_under_root(), Vec::<std::path::PathBuf>::new());

        assert_eq!(
            attachment_bytes(&state, node.id.as_str())
                .await
                .expect("whole"),
            bytes
        );
        assert_eq!(
            phone_parts(&state, node.id.as_str(), 2048).await.concat(),
            bytes
        );
        assert_eq!(pdfs_under_root(), Vec::<std::path::PathBuf>::new());
    }

    /// Every file under `dir`, at any depth.
    fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    /// The whole file as the desktop viewer asks for it.
    async fn attachment_bytes(state: &HyllaState, id: &str) -> Result<Vec<u8>, AttachmentRefusal> {
        attachment_part_desktop(state, id, 0, usize::MAX).await
    }

    /// Every part the phone asks for, from 0 until an empty one, joined.
    async fn phone_parts(state: &HyllaState, id: &str, max_part: usize) -> Vec<Vec<u8>> {
        let mut parts = Vec::new();
        let mut offset = 0u64;
        loop {
            let part = phone_attachment_part(state, id, offset, max_part)
                .await
                .expect("a part");
            if part.is_empty() {
                return parts;
            }
            assert!(
                part.len() <= max_part,
                "a part is never over the link's size"
            );
            offset += u64::try_from(part.len()).expect("fits");
            parts.push(part);
        }
    }

    /// A file larger than one link answer reaches the phone whole, in parts
    /// that join into exactly the bytes attached; one exactly a part long, or
    /// empty, too. An offset past the end is refused in plain words.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_larger_than_one_link_answer_reaches_the_phone_in_parts() {
        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let files = tempfile::tempdir().expect("files");
        let big = files.path().join("big.bin");
        let bytes: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&big, &bytes).expect("big");
        let node = attach(&state, &big).await;

        let parts = phone_parts(&state, node.id.as_str(), 2048).await;
        assert_eq!(
            parts.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![2048, 2048, 904]
        );
        assert_eq!(parts.concat(), bytes);

        let exact = files.path().join("exact.bin");
        std::fs::write(&exact, vec![b'x'; 2048]).expect("exact");
        let node_exact = attach(&state, &exact).await;
        assert_eq!(
            phone_parts(&state, node_exact.id.as_str(), 2048).await,
            vec![vec![b'x'; 2048]]
        );
        let empty = files.path().join("empty.txt");
        std::fs::write(&empty, b"").expect("empty");
        let node_empty = attach(&state, &empty).await;
        assert!(phone_parts(&state, node_empty.id.as_str(), 2048)
            .await
            .is_empty());

        let past = phone_attachment_part(&state, node.id.as_str(), 5001, 2048)
            .await
            .expect_err("past the end");
        assert_eq!(
            past,
            "Hylla asked for more of big.bin than the file holds. Close the file and open it again."
        );

        // One open reads the file once: the later parts come from that one
        // verified read, so they never mix two versions of the file, even
        // when it changes or goes between two parts.
        let first = phone_attachment_part(&state, node.id.as_str(), 0, 2048)
            .await
            .expect("the first part");
        // A new open never reuses what another open holds: it reads afresh.
        std::fs::write(&big, b"other bytes").expect("edit");
        let reopened = phone_attachment_part(&state, node.id.as_str(), 0, 2048)
            .await
            .expect_err("a changed file, opened again");
        assert!(
            reopened.contains("changed after it was attached"),
            "{reopened}"
        );
        std::fs::remove_file(&big).expect("remove");
        let second = phone_attachment_part(&state, node.id.as_str(), 2048, 2048)
            .await
            .expect("the second part, from the same read");
        assert_eq!(state.part_reads().held(), 1, "held until the last part");
        let last = phone_attachment_part(&state, node.id.as_str(), 4096, 2048)
            .await
            .expect("the last part");
        assert_eq!([first, second, last].concat(), bytes);
        assert_eq!(state.part_reads().held(), 0, "the last part releases it");

        // The next open reads afresh, and the file is gone.
        let gone = phone_attachment_part(&state, node.id.as_str(), 0, 2048)
            .await
            .expect_err("gone");
        assert!(gone.contains("moved or deleted"), "{gone}");
        std::fs::write(&big, b"other bytes").expect("put back, changed");
        let changed = phone_attachment_part(&state, node.id.as_str(), 0, 2048)
            .await
            .expect_err("changed");
        assert!(
            changed.contains("changed after it was attached"),
            "{changed}"
        );
    }

    /// The desktop's webview asks with no part limit: offset 0 answers the
    /// whole file and holds nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_desktop_viewer_reads_a_whole_file_in_one_answer() {
        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let files = tempfile::tempdir().expect("files");
        let big = files.path().join("big.bin");
        let bytes: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&big, &bytes).expect("big");
        let node = attach(&state, &big).await;
        let whole = attachment_part_desktop(&state, node.id.as_str(), 0, usize::MAX)
            .await
            .expect("whole");
        assert_eq!(whole, bytes);
        assert_eq!(state.part_reads().held(), 0);
    }

    /// A file that is gone, changed or refused is named to the phone by its
    /// file name alone: no desktop path, and no folder from a refusal reason.
    /// The desktop's short words name the file too; its path waits behind
    /// "More".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_is_never_shown_a_desktop_path() {
        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let files = tempfile::tempdir().expect("files");
        let file = files.path().join("notes.txt");
        std::fs::write(&file, b"first").expect("file");
        let node = attach(&state, &file).await;

        std::fs::write(&file, b"other").expect("edit");
        let changed = phone_attachment_part(&state, node.id.as_str(), 0, 4096)
            .await
            .expect_err("changed");
        assert_eq!(
            changed,
            "The file notes.txt changed after it was attached. Attach it again on your computer to share the new version."
        );
        let desktop_changed = attachment_bytes(&state, node.id.as_str())
            .await
            .expect_err("the desktop is told too");
        std::fs::remove_file(&file).expect("remove");
        let gone = phone_attachment_part(&state, node.id.as_str(), 0, 4096)
            .await
            .expect_err("gone");
        assert_eq!(
            gone,
            "The file notes.txt was moved or deleted on your computer."
        );
        let desktop_gone = attachment_bytes(&state, node.id.as_str())
            .await
            .expect_err("the desktop is told where");
        assert_eq!(
            desktop_changed.error,
            "The file notes.txt changed after it was attached. Attach it again to share the new version."
        );
        assert_eq!(
            desktop_gone.error,
            "The file notes.txt was moved or deleted after it was attached."
        );
        for desktop in [&desktop_changed, &desktop_gone] {
            let detail = desktop.detail.as_deref().expect("the path behind More");
            assert!(detail.contains("notes.txt"), "{detail}");
            assert!(
                detail.contains(&files.path().display().to_string()),
                "{detail}"
            );
        }

        // A refusal reason can itself name a folder; the phone sees neither.
        let refused = KanbanBoardError::Work(WorkError::AttachmentRefused {
            path: "/Users/someone/private/prod.env".into(),
            reason: "files under /Users/someone/private are never attached".into(),
        });
        assert_eq!(
            phone_words(&refused),
            "Hylla will not read the file prod.env. Open the card in Hylla on your computer to see why."
        );
        let other = KanbanBoardError::Corrupt {
            id: "/Users/someone/private/row".into(),
            reason: "under /Users/someone/private".into(),
        };
        assert_eq!(
            phone_words(&other),
            "Hylla could not read this file. Open the card in Hylla on your computer to see why."
        );
        for words in [
            &changed,
            &gone,
            &phone_words(&refused),
            &desktop_changed.error,
            &desktop_gone.error,
        ] {
            assert!(!words.contains('/'), "{words}");
            assert!(words.starts_with(char::is_uppercase), "{words}");
        }
        // "The desktop" reads as the Desktop folder on a Mac.
        for words in [
            &changed,
            &gone,
            &phone_words(&refused),
            &phone_words(&other),
        ] {
            assert!(!words.contains("desktop"), "{words}");
        }
    }

    /// A project folder open in Hylla, with a file in it and a file outside
    /// it, and a board card with a comment on it and another card beside it.
    struct AttachScene {
        _root: tempfile::TempDir,
        _outside_dir: tempfile::TempDir,
        state: HyllaState,
        registry: WorkspaceRegistry,
        project: std::path::PathBuf,
        inside: String,
        outside: String,
        card: hylla_fe_api::WorkNode,
        comment: hylla_fe_api::WorkNode,
        other: hylla_fe_api::WorkNode,
    }

    async fn attach_scene() -> AttachScene {
        use hylla_fe_api::{DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkNodeKind};

        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let project = root.path().join("project");
        std::fs::create_dir_all(&project).expect("project");
        let project = project.canonicalize().expect("real");
        let registry = WorkspaceRegistry::default();
        registry.authorize(&project).expect("open the project");
        let inside = project.join("shot.png");
        std::fs::write(&inside, b"\x89PNG\r\n\x1a\ninside").expect("inside");
        let outside_dir = tempfile::tempdir().expect("outside");
        let outside = outside_dir
            .path()
            .canonicalize()
            .expect("real")
            .join("secret.txt");
        std::fs::write(&outside, b"outside").expect("outside");
        state
            .settings()
            .vocab_column_declare("todo", 1000)
            .await
            .expect("column");
        let author = || hylla_fe_api::Author::new("orchestrator").expect("author");
        let columns = DeclaredColumns::new(["todo"]).expect("columns");
        let new_card = |key: &str| NewCard {
            key: key.to_owned(),
            author: author(),
            title: key.to_owned(),
            column: "todo".to_owned(),
            body: "b".to_owned(),
            to: Vec::new(),
        };
        let card = state
            .work()
            .create_card(new_card("files"), &columns)
            .await
            .expect("card");
        let other = state
            .work()
            .create_card(new_card("other"), &columns)
            .await
            .expect("other card");
        let comment = state
            .work()
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "said".to_owned(),
                    author: author(),
                    body: "see the shot".to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("comment");
        AttachScene {
            _root: root,
            _outside_dir: outside_dir,
            state,
            registry,
            project,
            inside: inside.display().to_string(),
            outside: outside.display().to_string(),
            card,
            comment,
            other,
        }
    }

    /// A screenshot's floating thumbnail dropped on a composer: macOS removes
    /// the original once the drag ends, so the drop catcher copied it into
    /// Hylla's holding folder, inside Hylla's own data folder (on a Mac, under
    /// `~/Library`), where every attach refuses to read. The person dropped
    /// it, so it is saved into the project's attachments folder as a new
    /// file, and the holding copy goes. A file the person names inside the
    /// data folder that Hylla did not hold, or a link planted in the holding
    /// folder, is still refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dropped_screenshot_thumbnail_is_saved_into_the_project() {
        let s = attach_scene().await;
        std::fs::create_dir_all(s.project.join(".git")).expect("a repository");
        let data =
            hylla_config::resolve_data_dirs(&crate::hylla::test_cascade(s._root.path()), None)
                .expect("dirs")
                .root
                .path
                .into_std_path_buf();
        let held_in = data.join("drops");
        let held = held_in
            .join("1-abcd1234")
            .join("Screenshot 2026-10-09 at 10.00.00.png");
        std::fs::create_dir_all(held.parent().expect("folder")).expect("holding folder");
        std::fs::write(&held, b"\x89PNG\r\n\x1a\nthumbnail").expect("held copy");
        let dir = s.project.display().to_string();

        let saved = attachment_copy_in_impl(
            &s.state,
            &s.registry,
            &held_in,
            &dir,
            &held.display().to_string(),
            None,
        )
        .await
        .expect("a dropped thumbnail is saved");
        let into = s.project.join(".hylla/attachments");
        assert_eq!(
            saved.path,
            into.join("Screenshot 2026-10-09 at 10.00.00.png")
                .display()
                .to_string()
        );
        assert_eq!(
            std::fs::read(&saved.path).expect("the saved copy"),
            b"\x89PNG\r\n\x1a\nthumbnail"
        );
        assert!(!held.exists(), "the holding copy goes once saved");

        let named = data.join("work.db");
        let refused = attachment_copy_in_impl(
            &s.state,
            &s.registry,
            &held_in,
            &dir,
            &named.display().to_string(),
            None,
        )
        .await
        .expect_err("Hylla's own data, named");
        assert!(
            refused.error.starts_with("Hylla will not attach this file"),
            "{refused:?}"
        );

        #[cfg(unix)]
        {
            let planted = held_in.join("1-planted").join("key.png");
            std::fs::create_dir_all(planted.parent().expect("folder")).expect("folder");
            std::os::unix::fs::symlink(&named, &planted).expect("link");
            attachment_copy_in_impl(
                &s.state,
                &s.registry,
                &held_in,
                &dir,
                &planted.display().to_string(),
                None,
            )
            .await
            .expect_err("a link in the holding folder is not a held copy");
        }
        let in_project: Vec<_> = std::fs::read_dir(&into)
            .expect("attachments")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(in_project.len(), 1, "{in_project:?}");
    }

    /// The desktop publishes the project it has open. A folder anywhere in a
    /// repository opens the repository; a folder Hylla would refuse to save
    /// in, such as its own data folder, is refused and leaves the open project
    /// as it was; a project whose folder has gone is no longer open. What is
    /// open survives a restart, because it is a settings row.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_desktop_publishes_the_project_it_has_open() {
        let s = attach_scene().await;
        std::fs::create_dir_all(s.project.join(".git")).expect("a repository");
        std::fs::create_dir_all(s.project.join("src/deep")).expect("src");
        assert_eq!(
            open_project_impl(&s.state).await.expect("read"),
            (OpenProject { project: None }, false)
        );
        let project = s.project.display().to_string();
        let (open, changed) = open_project_set_impl(
            &s.state,
            &s.registry,
            &s.project.join("src/deep").display().to_string(),
            false,
        )
        .await
        .expect("open");
        assert_eq!(
            (open.project.as_deref(), changed),
            (Some(project.as_str()), true)
        );
        let (_, again) = open_project_set_impl(&s.state, &s.registry, &project, false)
            .await
            .expect("the same project");
        assert!(!again, "opening the open project again changes nothing");

        let data =
            hylla_config::resolve_data_dirs(&crate::hylla::test_cascade(s._root.path()), None)
                .expect("dirs")
                .root
                .path
                .into_std_path_buf();
        s.registry.authorize(&data).expect("open the data folder");
        let refused =
            open_project_set_impl(&s.state, &s.registry, &data.display().to_string(), true)
                .await
                .expect_err("Hylla's data folder is no project");
        assert!(refused.choose_project, "{refused:?}");

        // A terminal moving into a folder outside any repository leaves the
        // project as it was; the same folder chosen in the picker opens.
        let loose = s._root.path().canonicalize().expect("real").join("notes");
        std::fs::create_dir_all(&loose).expect("notes");
        s.registry.authorize(&loose).expect("open the notes folder");
        let loose = loose.display().to_string();
        let refused = open_project_set_impl(&s.state, &s.registry, &loose, false)
            .await
            .expect_err("a terminal in a loose folder");
        assert!(refused.choose_project, "{refused:?}");
        assert!(
            refused.error.contains("project picker"),
            "said plainly: {refused:?}"
        );
        assert_eq!(
            open_project_impl(&s.state).await.expect("read").0.project,
            Some(project.clone())
        );
        let (open, changed) = open_project_set_impl(&s.state, &s.registry, &loose, true)
            .await
            .expect("chosen in the picker");
        assert_eq!(
            (open.project.as_deref(), changed),
            (Some(loose.as_str()), true)
        );
        // `/` is refused whoever names it: Hylla cannot write there.
        s.registry.authorize("/").expect("open /");
        for chosen in [false, true] {
            let refused = open_project_set_impl(&s.state, &s.registry, "/", chosen)
                .await
                .expect_err("/ is no project");
            assert!(
                refused
                    .error
                    .starts_with("Hylla cannot write in that folder"),
                "{refused:?}"
            );
        }
        open_project_set_impl(&s.state, &s.registry, &project, false)
            .await
            .expect("back to the repository");
        assert_eq!(
            open_project_impl(&s.state).await.expect("read"),
            (
                OpenProject {
                    project: Some(project.clone())
                },
                false
            ),
            "a refused folder leaves the open project as it was"
        );
        assert_eq!(
            s.state
                .settings()
                .open_project()
                .await
                .expect("row")
                .as_deref(),
            Some(project.as_str())
        );

        // The read that finds the folder gone closes the project and says so,
        // so the command tells every window and the phone: a window still
        // showing it would offer a place Hylla refuses.
        std::fs::remove_dir_all(&s.project).expect("the project folder goes");
        assert_eq!(
            open_project_impl(&s.state).await.expect("read"),
            (OpenProject { project: None }, true)
        );
        assert_eq!(
            open_project_impl(&s.state).await.expect("read"),
            (OpenProject { project: None }, false),
            "closed once, so announced once"
        );
    }

    /// The board card as a reader sees it.
    async fn card_read(state: &HyllaState, id: &str) -> hylla_fe_api::KanbanFreeCard {
        hylla_fe_api::work_board::kanban_card(state.work(), id)
            .await
            .expect("read")
            .free_card
            .expect("a board card")
    }

    /// What the desktop's "+" calls: a file inside an open folder attaches to
    /// the node it was added on, as the developer, with when it was added and
    /// the folder it is in, and opens with no "trust this file?" prompt. A
    /// file outside the open folders, one that cannot be read, or a node not
    /// on the card refuses the whole call before anything is attached.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn card_attach_ties_the_persons_file_to_where_it_was_added() {
        let s = attach_scene().await;
        let request =
            |target: Option<&hylla_fe_api::WorkNode>, paths: Vec<String>| CardAttachRequest {
                card_id: s.card.id.as_str().to_owned(),
                target_id: target.map(|t| t.id.as_str().to_owned()),
                paths,
            };
        let nothing_attached = || async {
            let card = card_read(&s.state, s.card.id.as_str()).await;
            card.attachments.is_empty() && card.comments.iter().all(|c| c.attachments.is_empty())
        };

        let outside = card_attach_impl(
            &s.state,
            &s.registry,
            request(None, vec![s.inside.clone(), s.outside.clone()]),
        )
        .await
        .expect_err("a file outside the open folders");
        assert_eq!(
            outside.error,
            "That file is outside the folders open in Hylla."
        );
        assert!(nothing_attached().await, "nothing was attached");

        let gone = s.project.join("gone.png").display().to_string();
        card_attach_impl(
            &s.state,
            &s.registry,
            request(Some(&s.comment), vec![s.inside.clone(), gone]),
        )
        .await
        .expect_err("a file that is not there");
        assert!(
            nothing_attached().await,
            "the file before it was not attached either"
        );

        let elsewhere = card_attach_impl(
            &s.state,
            &s.registry,
            request(Some(&s.other), vec![s.inside.clone()]),
        )
        .await
        .expect_err("a node on another card");
        assert_eq!(
            elsewhere.error,
            "This card changed, so the file was not attached."
        );
        assert!(nothing_attached().await);

        let attached = card_attach_impl(
            &s.state,
            &s.registry,
            request(Some(&s.comment), vec![s.inside.clone()]),
        )
        .await
        .expect("attached");
        assert_eq!(attached.len(), 1);
        let a = &attached[0];
        assert_eq!(
            (a.file_name.as_str(), a.author.as_str()),
            ("shot.png", crate::hylla::DEVELOPER)
        );
        assert_eq!(a.folder, s.project.display().to_string());
        assert!(a.added_at.is_some(), "the time it was added is kept");

        let card = card_read(&s.state, s.card.id.as_str()).await;
        assert!(
            card.attachments.is_empty(),
            "it hangs on the comment, not the card"
        );
        assert_eq!(card.comments.len(), 1);
        assert_eq!(card.comments[0].attachments, attached);
        assert_eq!(
            attachment_part_desktop(&s.state, &a.attachment_id, 0, usize::MAX)
                .await
                .expect("the person's own file opens unasked"),
            b"\x89PNG\r\n\x1a\ninside"
        );
    }

    /// A card or a comment the person writes carries the files added in its
    /// composer, and a file outside the open folders refuses it whole.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_card_and_a_comment_carry_their_files() {
        let s = attach_scene().await;
        let refused = card_create_impl(
            &s.state,
            &s.registry,
            CardCreateRequest {
                key: "k-out".to_owned(),
                title: "With a secret".to_owned(),
                body: String::new(),
                column: "todo".to_owned(),
                to: Some(shipped_default()),
                attachments: vec![s.outside.clone()],
                links: Vec::new(),
            },
        )
        .await
        .expect_err("outside");
        assert_eq!(
            refused.error,
            "That file is outside the folders open in Hylla."
        );
        assert!(
            hylla_fe_api::work_board::kanban_card(s.state.work(), "hylla.work@main/card/k-out")
                .await
                .expect("read")
                .free_card
                .is_none(),
            "no card was written"
        );

        // A file a link names is a path the caller names too, the phone's
        // included: one outside the open folders refuses the card whole.
        let linked = card_create_impl(
            &s.state,
            &s.registry,
            CardCreateRequest {
                key: "k-link-out".to_owned(),
                title: "Linking a secret".to_owned(),
                body: "see [this](./ref/r1)".to_owned(),
                column: "todo".to_owned(),
                to: Some(shipped_default()),
                attachments: Vec::new(),
                links: vec![hylla_fe_api::LinkRequest {
                    key: "r1".to_owned(),
                    target: hylla_fe_api::LinkRequestTarget::File {
                        path: s.outside.clone(),
                        lines: None,
                        branch: None,
                    },
                }],
            },
        )
        .await
        .expect_err("a linked file outside the open folders");
        assert_eq!(
            linked.error,
            "That file is outside the folders open in Hylla."
        );
        assert!(
            hylla_fe_api::work_board::kanban_card(
                s.state.work(),
                "hylla.work@main/card/k-link-out"
            )
            .await
            .expect("read")
            .free_card
            .is_none(),
            "no card was written"
        );

        let made = card_create_impl(
            &s.state,
            &s.registry,
            CardCreateRequest {
                key: "k-in".to_owned(),
                title: "With a shot".to_owned(),
                body: "Details".to_owned(),
                column: "todo".to_owned(),
                to: Some(shipped_default()),
                attachments: vec![s.inside.clone()],
                links: Vec::new(),
            },
        )
        .await
        .expect("created");
        let card = card_read(&s.state, &made.card_id).await;
        assert_eq!(card.author, crate::hylla::DEVELOPER);
        assert_eq!(card.attachments.len(), 1);

        let said = card_comment_impl(
            &s.state,
            &s.registry,
            CardCommentRequest {
                card_id: made.card_id.clone(),
                key: "c-in".to_owned(),
                text: "and this".to_owned(),
                to: Some(shipped_default()),
                attachments: vec![s.inside.clone()],
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("commented");
        let card = card_read(&s.state, &made.card_id).await;
        assert_eq!(card.comments.len(), 1);
        assert_eq!(card.comments[0].id, said.node_id);
        assert_eq!(card.comments[0].attachments.len(), 1);
        assert_eq!(card.attachments.len(), 1, "the card keeps only its own");

        // A file a link names is a path the caller names too: one outside
        // the open folders refuses the comment whole, as a file does.
        let linked = card_comment_impl(
            &s.state,
            &s.registry,
            CardCommentRequest {
                card_id: made.card_id.clone(),
                key: "c-link-out".to_owned(),
                text: "see [this](./ref/r1)".to_owned(),
                to: Some(shipped_default()),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links: vec![hylla_fe_api::LinkRequest {
                    key: "r1".to_owned(),
                    target: hylla_fe_api::LinkRequestTarget::File {
                        path: s.outside.clone(),
                        lines: None,
                        branch: None,
                    },
                }],
            },
        )
        .await
        .expect_err("a linked file outside the open folders");
        assert_eq!(
            linked.error,
            "That file is outside the folders open in Hylla."
        );
        assert_eq!(card_read(&s.state, &made.card_id).await.comments.len(), 1);

        // An edit's links are paths the caller names as well.
        let before = card_read(&s.state, &made.card_id).await;
        let edited = crate::settings_cmds::card_edit_impl(
            &s.state,
            &s.registry,
            hylla_fe_api::CardEditRequest {
                card_id: made.card_id.clone(),
                card_version: before.version.clone(),
                title: None,
                body: Some("see [this](./ref/r1)".to_owned()),
                links: Some(vec![hylla_fe_api::LinkRequest {
                    key: "r1".to_owned(),
                    target: hylla_fe_api::LinkRequestTarget::File {
                        path: s.outside.clone(),
                        lines: None,
                        branch: None,
                    },
                }]),
                to: None,
                editors: None,
            },
        )
        .await
        .expect_err("an edit linking a file outside the open folders");
        assert_eq!(edited, "That file is outside the folders open in Hylla.");
        assert_eq!(card_read(&s.state, &made.card_id).await.body, before.body);
    }

    /// A marked copy sent over IPC lands on its comment linked to the file on
    /// the card it was made from; a copy or an original outside the open
    /// folders refuses the comment whole, as any file there does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_marked_copy_rides_its_comment_over_ipc() {
        use hylla_fe_api::{MarkupCopy, MarkupOriginal};

        let s = attach_scene().await;
        let made = card_create_impl(
            &s.state,
            &s.registry,
            CardCreateRequest {
                key: "k-mark".to_owned(),
                title: "Mark it".to_owned(),
                body: String::new(),
                column: "todo".to_owned(),
                to: Some(shipped_default()),
                attachments: vec![s.inside.clone()],
                links: Vec::new(),
            },
        )
        .await
        .expect("card");
        let original = card_read(&s.state, &made.card_id).await.attachments[0].clone();
        let inked = s.project.join("shot-markup.png");
        std::fs::write(&inked, b"\x89PNG\r\n\x1a\ninked").expect("copy");
        let comment = |key: &str, markup: MarkupCopy| CardCommentRequest {
            card_id: made.card_id.clone(),
            key: key.to_owned(),
            text: "cut off here".to_owned(),
            to: Some(shipped_default()),
            attachments: Vec::new(),
            markups: vec![markup],
            label: None,
            links: Vec::new(),
        };

        for markup in [
            MarkupCopy {
                path: s.outside.clone(),
                original: MarkupOriginal::Attachment {
                    attachment_id: original.attachment_id.clone(),
                },
            },
            MarkupCopy {
                path: inked.display().to_string(),
                original: MarkupOriginal::File {
                    path: s.outside.clone(),
                },
            },
        ] {
            let refused = card_comment_impl(&s.state, &s.registry, comment("c-out", markup))
                .await
                .expect_err("outside the open folders");
            assert_eq!(
                refused.error,
                "That file is outside the folders open in Hylla."
            );
        }
        assert!(card_read(&s.state, &made.card_id).await.comments.is_empty());

        card_comment_impl(
            &s.state,
            &s.registry,
            comment(
                "c-mark",
                MarkupCopy {
                    path: inked.display().to_string(),
                    original: MarkupOriginal::Attachment {
                        attachment_id: original.attachment_id.clone(),
                    },
                },
            ),
        )
        .await
        .expect("sent");
        let card = card_read(&s.state, &made.card_id).await;
        let copy = &card.comments[0].attachments[0];
        assert_eq!(copy.file_name, "shot-markup.png");
        assert_eq!(copy.author, crate::hylla::DEVELOPER);
        assert_eq!(
            copy.copy_of
                .as_ref()
                .map(|o| (o.attachment_id.as_str(), o.file_name.as_str())),
            Some((original.attachment_id.as_str(), "shot.png"))
        );
    }

    /// A copy's hash is read only inside the open folders, and moves when the
    /// copy is saved again, which is what Send waits for on the Mac.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_marked_copy_is_read_only_inside_the_open_folders() {
        let s = attach_scene().await;
        let refused = markup_copy_now_impl(&s.state, &s.registry, &s.outside)
            .await
            .expect_err("outside");
        assert_eq!(
            refused.error,
            "That file is outside the folders open in Hylla."
        );
        let copy = s.project.join("shot-markup.png");
        std::fs::write(&copy, b"\x89PNG\r\n\x1a\nbefore").expect("copy");
        let path = copy.display().to_string();
        let before = markup_copy_now_impl(&s.state, &s.registry, &path)
            .await
            .expect("inside");
        std::fs::write(&copy, b"\x89PNG\r\n\x1a\nafter").expect("saved again");
        let after = markup_copy_now_impl(&s.state, &s.registry, &path)
            .await
            .expect("inside");
        assert_ne!(before.sha256, after.sha256);
    }

    /// The default recipient a fresh desktop `settings.db` is seeded with.
    fn shipped_default() -> Vec<String> {
        hylla_settings::shipped_board_recipients()
            .expect("shipped recipients")
            .default
    }

    /// What the desktop's comment box sends over IPC carries who it is for:
    /// an empty or unknown pick is refused in the person's words writing
    /// nothing, and a pick from the list is kept on the comment.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_desktop_comment_carries_who_it_is_for() {
        let s = attach_scene().await;
        let card_id = s.card.id.as_str().to_owned();
        let comment = |key: &str, to: serde_json::Value| -> CardCommentRequest {
            serde_json::from_value(serde_json::json!({
                "card_id": card_id, "key": key, "text": "who gets this?", "to": to,
            }))
            .expect("the request decodes")
        };
        for (to, words) in [
            (serde_json::json!([]), "Pick who gets this."),
            (
                serde_json::json!(["stranger"]),
                "No one here is called stranger. Pick from the list.",
            ),
        ] {
            let refused = card_comment_impl(&s.state, &s.registry, comment("c-bad", to))
                .await
                .expect_err("refused");
            assert_eq!(refused.error, words);
        }
        assert_eq!(
            card_read(&s.state, &card_id).await.comments.len(),
            1,
            "a refused comment was written"
        );

        let said = card_comment_impl(
            &s.state,
            &s.registry,
            comment("c-ok", serde_json::json!(shipped_default())),
        )
        .await
        .expect("commented");
        let card = card_read(&s.state, &card_id).await;
        let kept = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        // Kept by the one name each goes by now, through the shipped aliases.
        let names = hylla_settings::BoardNames::new(
            hylla_settings::shipped_board_aliases().expect("shipped aliases"),
            Vec::new(),
        );
        let current: Vec<String> = shipped_default()
            .iter()
            .map(|n| names.current(n).to_owned())
            .collect();
        assert_eq!(kept.to, current);
        assert!(kept.sent_at.is_some(), "the time it was sent is kept");
    }

    /// A phone installed before `to` existed sends a card and a comment
    /// naming no one. Both are written, addressed to the declared default
    /// recipients as the composer addresses them untouched.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_card_and_a_comment_naming_no_one_go_to_the_defaults() {
        let s = attach_scene().await;
        s.state
            .settings()
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec![
                    "orch".to_owned(),
                    crate::hylla::DEVELOPER.to_owned(),
                    "planner".to_owned(),
                ],
            })
            .await
            .expect("recipients");
        let made = card_create_impl(
            &s.state,
            &s.registry,
            serde_json::from_value(serde_json::json!({
                "key": "k-old", "title": "From an old phone", "column": "todo",
            }))
            .expect("a create naming no one decodes"),
        )
        .await
        .expect("an old phone's card is written");
        let said = card_comment_impl(
            &s.state,
            &s.registry,
            serde_json::from_value(serde_json::json!({
                "card_id": made.card_id, "key": "c-old", "text": "and this",
            }))
            .expect("a comment naming no one decodes"),
        )
        .await
        .expect("an old phone's comment is written");

        let card = card_read(&s.state, &made.card_id).await;
        assert_eq!(card.to, ["orch", "planner"]);
        let kept = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        assert_eq!(kept.to, ["orch", "planner"]);
    }

    /// A refusal that names a setting tells the phone reader to change it on
    /// the computer, names the file rather than its path, and names no tool.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_is_told_to_raise_the_limit_on_the_computer_in_plain_words() {
        let root = tempfile::tempdir().expect("root");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let files = tempfile::tempdir().expect("files");
        let file = files.path().join("notes.txt");
        std::fs::write(&file, vec![b'x'; 2048]).expect("file");
        let node = attach(&state, &file).await;
        state
            .settings()
            .attachment_limits_set(&AttachmentLimits {
                max_bytes: std::num::NonZeroU64::new(1024).expect("non-zero"),
            })
            .await
            .expect("lower the limit");

        let err = phone_attachment_part(&state, node.id.as_str(), 0, 4096)
            .await
            .expect_err("over the declared limit");
        assert_eq!(
            err,
            "The file notes.txt is over the 1.0 KB limit for board files. To read it, raise \"Largest attachment\" in Hylla's Settings on your computer."
        );
        let desktop = attachment_bytes(&state, node.id.as_str())
            .await
            .expect_err("the desktop refuses it too");
        assert_eq!(
            desktop.error,
            "The file notes.txt is 2.0 KB, over the 1.0 KB limit. To open it, raise \"Largest attachment\" in Settings."
        );

        state
            .settings()
            .setting_delete(hylla_settings::ATTACHMENT_LIMITS_KEY)
            .await
            .expect("remove the limit");
        let err = phone_attachment_part(&state, node.id.as_str(), 0, 4096)
            .await
            .expect_err("no limit is set");
        assert_eq!(
            err,
            "No size limit is set for board files, so Hylla cannot read this one. Set \"Largest attachment\" in Hylla's Settings on your computer."
        );
    }
}
