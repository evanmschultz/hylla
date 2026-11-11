//! Marking up a file from a card (DL-577, DL-585): the phone keeps the file
//! the person opened and every marked copy Apple's viewer saves of it, in the
//! app's own data folder, until the copies are sent or the person discards
//! them. A copy survives the app being killed: the next launch finds it here
//! and offers to send it.
//!
//! One folder per markup, named by an id the webview mints:
//! `original/<file name>` (the file as the desktop sent it, with the extension
//! its media type needs added when the name lacks it), `copies/` (what
//! the viewer saved) and `meta.json` (where the file came from). The meta is
//! written last, so a folder without one is a stage that never finished.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Manager, Runtime, State};

/// The header `markup_stage` reads where the file came from: JSON in ASCII.
pub const META_HEADER: &str = "hylla-markup";
const META: &str = "meta.json";
const ORIGINAL: &str = "original";
const COPIES: &str = "copies";

/// Where a file being marked up came from: what Send needs to attach the
/// copies to that card, beside that file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkupMeta {
    /// The card the file was opened from.
    pub card_id: String,
    /// The file's attachment on that card.
    pub attachment_id: String,
    /// The file's name.
    pub file_name: String,
    /// The file's media type, as the desktop recorded it.
    pub media_type: String,
    /// The desktop folder the file is in, where its copies are saved.
    pub folder: String,
}

/// One marked copy, held on the phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarkupCopy {
    /// Its file name, as `markup_read` takes it.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
}

/// A file being marked up, with every copy saved of it so far.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Markup {
    /// The id the webview minted for it.
    pub id: String,
    /// Where the file came from.
    #[serde(flatten)]
    pub meta: MarkupMeta,
    /// The copies, oldest first.
    pub copies: Vec<MarkupCopy>,
}

/// Every markup folder, under the app's own data folder.
pub struct MarkupStore {
    root: PathBuf,
}

/// An id is a UUID in lowercase hex, so it can never name a path outside the
/// store.
fn check_id(id: &str) -> Result<(), String> {
    let shape = id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
        });
    if shape {
        Ok(())
    } else {
        Err(format!("{id:?} is not a markup id"))
    }
}

/// A name that is one plain file name in one folder.
fn check_name(name: &str) -> Result<(), String> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || name.contains(['/', '\\', '\0']);
    if bad {
        Err(format!("{name:?} is not a plain file name"))
    } else {
        Ok(())
    }
}

/// The name the file is kept under on the phone. The viewer picks how to draw
/// a file from its extension, so a name whose extension does not match the
/// media type gets the right one added; the person still sees `file_name`.
/// A media type with no known extension keeps the name as it is.
fn staged_name(meta: &MarkupMeta) -> String {
    let known: &[&str] = match meta.media_type.to_ascii_lowercase().as_str() {
        "image/png" => &["png"],
        "image/jpeg" => &["jpg", "jpeg"],
        "image/heic" => &["heic"],
        "image/heif" => &["heif", "heic"],
        "image/gif" => &["gif"],
        "image/webp" => &["webp"],
        "application/pdf" => &["pdf"],
        _ => return meta.file_name.clone(),
    };
    let ext = Path::new(&meta.file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if known.iter().any(|k| ext.eq_ignore_ascii_case(k)) {
        meta.file_name.clone()
    } else {
        format!("{}.{}", meta.file_name, known[0])
    }
}

/// Every extension [`staged_name`] knows, as a copy's name must not keep any
/// of them.
const VIEWABLE: &[&str] = &["png", "jpg", "jpeg", "heic", "heif", "gif", "webp", "pdf"];

/// The start of a copy's name: the file's name with every picture or PDF
/// extension taken off. The copy gets the extension of the type it is written
/// as, so a HEIC sent as `IMG_1.jpg` must not become `IMG_1.jpg-markup.heic`.
fn copy_stem(file_name: &str) -> String {
    let mut stem = file_name;
    while let Some((rest, ext)) = stem.rsplit_once('.') {
        // `check_name` refuses a leading dot, so `rest` is never empty.
        if !VIEWABLE.iter().any(|k| ext.eq_ignore_ascii_case(k)) {
            break;
        }
        stem = rest;
    }
    stem.to_owned()
}

fn io(what: &str, path: &Path, e: &std::io::Error) -> String {
    format!("could not {what} {}: {e}", path.display())
}

impl MarkupStore {
    /// The store under `root`, created on first use.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn dir(&self, id: &str) -> Result<PathBuf, String> {
        check_id(id)?;
        Ok(self.root.join(id))
    }

    /// Keeps `bytes`, the file as the desktop sent it, under a new `id`, and
    /// answers where the viewer reads it and where it writes its copies.
    ///
    /// # Errors
    /// A malformed id or name, an id already used, or a write failure; a
    /// failed stage leaves no folder that reads as a markup.
    pub fn stage(&self, id: &str, meta: &MarkupMeta, bytes: &[u8]) -> Result<Staged, String> {
        check_name(&meta.file_name)?;
        for (field, value) in [
            ("card_id", &meta.card_id),
            ("attachment_id", &meta.attachment_id),
            ("media_type", &meta.media_type),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{field} must not be blank"));
            }
        }
        let dir = self.dir(id)?;
        if dir.exists() {
            return Err(format!("markup {id} is already kept"));
        }
        let original_dir = dir.join(ORIGINAL);
        let copies = dir.join(COPIES);
        for folder in [&original_dir, &copies] {
            std::fs::create_dir_all(folder).map_err(|e| io("make", folder, &e))?;
        }
        // Written whole and flushed under a hidden name, then moved into
        // place: the viewer never opens a file still being written.
        let original = original_dir.join(staged_name(meta));
        let part = original_dir.join(format!(".{}.part", meta.file_name));
        let write = || -> std::io::Result<()> {
            let mut f = std::fs::File::create(&part)?;
            std::io::Write::write_all(&mut f, bytes)?;
            f.sync_all()
        };
        write().map_err(|e| io("write", &part, &e))?;
        std::fs::rename(&part, &original).map_err(|e| io("finish", &original, &e))?;
        let json = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
        let partial = dir.join(format!("{META}.part"));
        std::fs::write(&partial, json).map_err(|e| io("write", &partial, &e))?;
        let done = dir.join(META);
        std::fs::rename(&partial, &done).map_err(|e| io("finish", &done, &e))?;
        Ok(Staged {
            original,
            copies,
            stem: copy_stem(&meta.file_name),
        })
    }

    /// Where the viewer reads markup `id`'s file and writes its copies.
    ///
    /// A markup staged before staged files carried their media type's
    /// extension no longer opens: before MVP there is no migration, and its
    /// copies are still offered and sent as they are.
    ///
    /// # Errors
    /// A malformed id, or a markup that is not kept.
    pub fn staged(&self, id: &str) -> Result<Staged, String> {
        let meta = self.meta(id)?;
        let dir = self.dir(id)?;
        Ok(Staged {
            original: dir.join(ORIGINAL).join(staged_name(&meta)),
            copies: dir.join(COPIES),
            stem: copy_stem(&meta.file_name),
        })
    }

    fn meta(&self, id: &str) -> Result<MarkupMeta, String> {
        let path = self.dir(id)?.join(META);
        let bytes = std::fs::read(&path).map_err(|e| io("read", &path, &e))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Markup `id` with every copy kept of it, oldest first.
    ///
    /// # Errors
    /// A malformed id, a markup that is not kept, or a read failure.
    pub fn markup(&self, id: &str) -> Result<Markup, String> {
        let meta = self.meta(id)?;
        let dir = self.dir(id)?.join(COPIES);
        let mut copies: Vec<(std::time::SystemTime, String, u64)> = Vec::new();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Markup {
                    id: id.to_owned(),
                    meta,
                    copies: Vec::new(),
                });
            }
            Err(e) => return Err(io("list", &dir, &e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| io("list", &dir, &e))?;
            let file = entry
                .metadata()
                .map_err(|e| io("read", &entry.path(), &e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // The viewer writes each copy whole under a hidden name first.
            if !file.is_file() || check_name(&name).is_err() {
                continue;
            }
            let at = file.modified().map_err(|e| io("read", &entry.path(), &e))?;
            copies.push((at, name, file.len()));
        }
        copies.sort();
        Ok(Markup {
            id: id.to_owned(),
            meta,
            copies: copies
                .into_iter()
                .map(|(_, name, size)| MarkupCopy { name, size })
                .collect(),
        })
    }

    /// Every markup holding at least one copy, oldest first. A markup with
    /// none, other than `open`, is a file the person looked at and did not
    /// mark, or a stage that never finished: it is removed.
    ///
    /// # Errors
    /// A read or remove failure.
    pub fn pending(&self, open: Option<&str>) -> Result<Vec<Markup>, String> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io("list", &self.root, &e)),
        };
        let mut kept = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| io("list", &self.root, &e))?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if check_id(&id).is_err() || Some(id.as_str()) == open {
                continue;
            }
            let markup = if entry.path().join(META).is_file() {
                Some(self.markup(&id)?)
            } else {
                None
            };
            match markup {
                Some(m) if !m.copies.is_empty() => {
                    let at = entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .map_err(|e| io("read", &entry.path(), &e))?;
                    kept.push((at, m));
                }
                _ => self.discard(&id)?,
            }
        }
        kept.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        Ok(kept.into_iter().map(|(_, m)| m).collect())
    }

    /// The bytes of copy `name` of markup `id`.
    ///
    /// # Errors
    /// A malformed id or name, or a read failure.
    pub fn read(&self, id: &str, name: &str) -> Result<Vec<u8>, String> {
        check_name(name)?;
        let path = self.dir(id)?.join(COPIES).join(name);
        std::fs::read(&path).map_err(|e| io("read", &path, &e))
    }

    /// Forgets markup `id`: its file and every copy. Forgetting one that is
    /// not kept does nothing.
    ///
    /// # Errors
    /// A malformed id, or a remove failure.
    pub fn discard(&self, id: &str) -> Result<(), String> {
        let dir = self.dir(id)?;
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io("remove", &dir, &e)),
        }
    }
}

/// Where the viewer reads one markup's file and writes its copies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Staged {
    /// The file as the desktop sent it.
    pub original: PathBuf,
    /// The folder the viewer writes copies into.
    pub copies: PathBuf,
    /// What each copy's name starts with, before `-markup`.
    pub stem: String,
}

/// The markup whose viewer is open now, which `markup_pending` leaves alone.
#[derive(Default)]
pub struct OpenMarkup(Mutex<Option<String>>);

/// Said where Apple's viewer is not part of the app.
pub const NOT_HERE: &str = "Marking up opens on iPhone and iPad.";

fn store<R: Runtime>(app: &AppHandle<R>) -> Result<MarkupStore, String> {
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(MarkupStore::new(data.join("markup")))
}

fn open_id(open: &OpenMarkup) -> Option<String> {
    open.0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Keeps a file from a card on the phone so Apple's viewer can open it. The
/// body is the file's bytes; [`META_HEADER`] says where it came from. Async,
/// as every command here is, so file writes never hold the main thread.
#[tauri::command]
pub async fn markup_stage<R: Runtime>(
    app: AppHandle<R>,
    request: Request<'_>,
) -> Result<Markup, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("markup_stage takes the file's bytes as its body".to_owned());
    };
    let header = request
        .headers()
        .get(META_HEADER)
        .ok_or_else(|| format!("markup_stage is missing its {META_HEADER} header"))?
        .to_str()
        .map_err(|e| format!("the {META_HEADER} header is not text: {e}"))?;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Head {
        id: String,
        #[serde(flatten)]
        meta: MarkupMeta,
    }
    let head: Head = serde_json::from_str(header).map_err(|e| e.to_string())?;
    let store = store(&app)?;
    store.stage(&head.id, &head.meta, bytes)?;
    store.markup(&head.id)
}

/// Opens markup `id`'s file full screen in Apple's viewer, and answers once
/// it closes with every copy kept so far.
#[tauri::command]
pub async fn markup_open<R: Runtime>(
    app: AppHandle<R>,
    open: State<'_, OpenMarkup>,
    id: String,
) -> Result<Markup, String> {
    let store = store(&app)?;
    let staged = store.staged(&id)?;
    {
        let mut held = open
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.is_some() {
            return Err("A file is already open for markup.".to_owned());
        }
        *held = Some(id.clone());
    }
    let shown = show(&app, &staged).await;
    *open
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    shown?;
    store.markup(&id)
}

#[cfg(target_os = "ios")]
async fn show<R: Runtime>(app: &AppHandle<R>, staged: &Staged) -> Result<(), String> {
    let viewer = app
        .try_state::<tauri_plugin_hylla_markup::Viewer<R>>()
        .ok_or_else(|| NOT_HERE.to_owned())?;
    viewer
        .open(&staged.original, &staged.copies, &staged.stem)
        .await
}

/// A viewer showing a file until the person closes it.
#[cfg(not(target_os = "ios"))]
pub type Showing = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>;

/// What a host off iOS shows a staged file with, given the file and the
/// folder its copies go in, answering once it closes. Apple's viewer is not
/// part of the app there, so this is the only viewer such a host can have.
#[cfg(not(target_os = "ios"))]
pub struct HostViewer(pub Box<dyn Fn(PathBuf, PathBuf) -> Showing + Send + Sync>);

#[cfg(not(target_os = "ios"))]
async fn show<R: Runtime>(app: &AppHandle<R>, staged: &Staged) -> Result<(), String> {
    let shown = {
        let viewer = app
            .try_state::<HostViewer>()
            .ok_or_else(|| NOT_HERE.to_owned())?;
        (viewer.0)(staged.original.clone(), staged.copies.clone())
    };
    shown.await
}

/// Every markup holding a copy not yet sent: what the app offers to send or
/// discard after a relaunch.
#[tauri::command]
pub async fn markup_pending<R: Runtime>(
    app: AppHandle<R>,
    open: State<'_, OpenMarkup>,
) -> Result<Vec<Markup>, String> {
    store(&app)?.pending(open_id(&open).as_deref())
}

/// The bytes of one kept copy.
#[tauri::command]
pub async fn markup_read<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    name: String,
) -> Result<Response, String> {
    Ok(Response::new(store(&app)?.read(&id, &name)?))
}

/// Forgets a markup: sent, or discarded by the person.
#[tauri::command]
pub async fn markup_discard<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    store(&app)?.discard(&id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store of this test's own, removed when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("hylla-mobile-markup-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }

        fn store(&self) -> MarkupStore {
            MarkupStore::new(self.0.clone())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A failing test's folder is worth no more than its path.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const ID: &str = "0f1e2d3c-4b5a-4968-8776-655443322110";
    const OTHER: &str = "11111111-2222-4333-8444-555555555555";

    fn meta(name: &str) -> MarkupMeta {
        MarkupMeta {
            card_id: "hylla.work@main/card/c".into(),
            attachment_id: "hylla.work@main/attachment/a".into(),
            file_name: name.into(),
            media_type: "image/png".into(),
            folder: "/Users/me/project/.hylla/attachments".into(),
        }
    }

    /// What the viewer does when the person saves.
    fn viewer_saves(staged: &Staged, name: &str, bytes: &[u8]) {
        std::fs::write(staged.copies.join(name), bytes).expect("copy");
    }

    #[test]
    fn a_staged_file_is_kept_with_where_it_came_from_and_nothing_written_over() {
        let scratch = Scratch::new("stage");
        let store = scratch.store();
        let staged = store.stage(ID, &meta("shot.png"), b"png").expect("staged");
        assert_eq!(std::fs::read(&staged.original).expect("kept"), b"png");
        assert_eq!(store.staged(ID).expect("again"), staged);
        let kept = store.markup(ID).expect("markup");
        assert_eq!(kept.meta, meta("shot.png"));
        assert!(kept.copies.is_empty());
        assert!(
            store.stage(ID, &meta("other.png"), b"x").is_err(),
            "an id is used once"
        );
        assert_eq!(std::fs::read(&staged.original).expect("kept"), b"png");
    }

    /// The viewer decides how to draw a file from its extension, so the staged
    /// file always carries one that matches its media type, and nothing half
    /// written sits beside it. A copy is named from the file's name with every
    /// picture or PDF extension taken off, so a HEIC sent as `IMG_1.jpg` is
    /// copied as `IMG_1-markup.heic`, never `IMG_1.jpg-markup.heic`.
    #[test]
    fn a_staged_file_carries_the_extension_of_its_media_type() {
        let scratch = Scratch::new("ext");
        let store = scratch.store();
        let typed = |name: &str, media_type: &str| MarkupMeta {
            media_type: media_type.into(),
            ..meta(name)
        };
        let rows = [
            ("photo.jpg", "image/jpeg", "photo.jpg", "photo"),
            ("PHOTO.JPEG", "image/jpeg", "PHOTO.JPEG", "PHOTO"),
            ("photo", "image/jpeg", "photo.jpg", "photo"),
            ("IMG_1.jpg", "image/heic", "IMG_1.jpg.heic", "IMG_1"),
            ("IMG_2.JPG.heic", "image/heic", "IMG_2.JPG.heic", "IMG_2"),
            ("scan", "application/pdf", "scan.pdf", "scan"),
            ("a.b.pdf", "application/pdf", "a.b.pdf", "a.b"),
            ("notes.bin", "text/plain", "notes.bin", "notes.bin"),
            ("shot", "image/png", "shot.png", "shot"),
            ("shot.PNG", "IMAGE/PNG", "shot.PNG", "shot"),
            ("still", "image/heif", "still.heif", "still"),
            ("still.heic", "image/heif", "still.heic", "still"),
            ("loop", "image/gif", "loop.gif", "loop"),
            ("web", "image/webp", "web.webp", "web"),
            ("web.webp.png", "image/webp", "web.webp.png.webp", "web"),
        ];
        for (n, (name, media_type, staged_as, stem)) in rows.into_iter().enumerate() {
            let id = format!("00000000-0000-4000-8000-{n:012}");
            let id = id.as_str();
            let staged = store
                .stage(id, &typed(name, media_type), b"bytes")
                .expect("staged");
            assert_eq!(
                staged.original.file_name().and_then(|n| n.to_str()),
                Some(staged_as),
                "{name} as {media_type}"
            );
            assert_eq!(staged.stem, stem, "{name} as {media_type}");
            assert_eq!(store.staged(id).expect("again"), staged);
            assert_eq!(std::fs::read(&staged.original).expect("kept"), b"bytes");
            assert_eq!(store.markup(id).expect("markup").meta.file_name, name);
            let beside: Vec<_> = std::fs::read_dir(staged.original.parent().expect("dir"))
                .expect("list")
                .map(|e| e.expect("entry").file_name())
                .collect();
            assert_eq!(beside.len(), 1, "{beside:?}");
        }
    }

    /// A copy the viewer saved survives a relaunch, read whole, until it is
    /// discarded; a file looked at and never marked is not offered and its
    /// folder goes, unless its viewer is open now.
    #[test]
    fn only_markups_with_a_copy_are_offered_after_a_relaunch() {
        let scratch = Scratch::new("pending");
        let store = scratch.store();
        let marked = store.stage(ID, &meta("shot.png"), b"png").expect("one");
        viewer_saves(&marked, "shot-markup.png", b"inked");
        store.stage(OTHER, &meta("plain.png"), b"png").expect("two");

        let open = store.pending(Some(OTHER)).expect("pending");
        assert_eq!(open.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [ID]);
        assert!(store.staged(OTHER).is_ok(), "the open viewer's file stays");

        let after = MarkupStore::new(scratch.0.clone())
            .pending(None)
            .expect("pending");
        assert_eq!(after.len(), 1);
        assert_eq!(
            after[0].copies,
            vec![MarkupCopy {
                name: "shot-markup.png".into(),
                size: 5
            }]
        );
        assert!(store.staged(OTHER).is_err(), "never marked: forgotten");
        assert_eq!(store.read(ID, "shot-markup.png").expect("read"), b"inked");

        store.discard(ID).expect("discard");
        assert!(store.pending(None).expect("pending").is_empty());
        store.discard(ID).expect("discarding twice is no error");
    }

    /// A stage killed before its meta landed is not a markup and is cleared.
    #[test]
    fn a_stage_that_never_finished_is_cleared() {
        let scratch = Scratch::new("partial");
        let store = scratch.store();
        let dir = scratch.0.join(ID).join(COPIES);
        std::fs::create_dir_all(&dir).expect("dirs");
        std::fs::write(dir.join("x-markup.png"), b"x").expect("copy");
        assert!(store.pending(None).expect("pending").is_empty());
        assert!(!scratch.0.join(ID).exists());
    }

    /// Ids and names that could reach outside the store are refused, and a
    /// folder in the store that is not a markup id is left alone.
    #[test]
    fn nothing_outside_the_store_is_named() {
        let scratch = Scratch::new("names");
        let store = scratch.store();
        for id in ["../x", "", "0F1E2D3C-4B5A-4968-8776-655443322110", "abc"] {
            assert!(store.stage(id, &meta("a.png"), b"a").is_err(), "{id:?}");
            assert!(store.discard(id).is_err(), "{id:?}");
        }
        for name in ["../a.png", "a/b.png", ".hidden", "", ".."] {
            assert!(store.stage(ID, &meta(name), b"a").is_err(), "{name:?}");
        }
        store.stage(ID, &meta("a.png"), b"a").expect("staged");
        for name in ["../meta.json", "..", "a/b"] {
            assert!(store.read(ID, name).is_err(), "{name:?}");
        }
        let stray = scratch.0.join("not-a-markup");
        std::fs::create_dir_all(&stray).expect("stray");
        store.pending(None).expect("pending");
        assert!(stray.exists(), "only markup folders are cleared");
    }

    /// Copies are listed oldest first whatever their names, and a hidden
    /// file the viewer is still writing is not one.
    #[test]
    fn copies_are_listed_in_the_order_they_were_saved() {
        let scratch = Scratch::new("order");
        let store = scratch.store();
        let staged = store.stage(ID, &meta("shot.png"), b"png").expect("staged");
        viewer_saves(&staged, "shot-markup.png", b"1");
        std::thread::sleep(std::time::Duration::from_millis(20));
        viewer_saves(&staged, "shot-markup-2.png", b"22");
        viewer_saves(&staged, ".shot-markup-3.png", b"333");
        let names: Vec<String> = store
            .markup(ID)
            .expect("markup")
            .copies
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["shot-markup.png", "shot-markup-2.png"]);
    }
}
