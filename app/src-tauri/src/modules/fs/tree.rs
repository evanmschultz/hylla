use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use ignore::{WalkBuilder, WalkState};
use serde::Serialize;

use super::protected::ProtectedSet;
use crate::modules::workspace::{resolve_path, WorkspaceEnv};

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
}

#[derive(Serialize)]
pub struct DirEntry {
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    /// Milliseconds since UNIX epoch; 0 if unavailable.
    pub mtime: u64,
    pub gitignored: bool,
    /// A declared privacy-guarded location, or a link leading into one:
    /// named, never statted, so its size and mtime are 0.
    pub protected: bool,
}

// Whether `dir` is inside a git repo. Walks up only; never descends into
// siblings, so it does not touch protected macOS folders (Desktop, ...).
fn in_git_repo(dir: &Path) -> bool {
    let mut cur = dir;
    loop {
        if cur.join(".git").exists() {
            return true;
        }
        match cur.parent() {
            Some(p) => cur = p,
            None => return false,
        }
    }
}

// Immediate children of `dir` that git does not ignore. Outside a repo every
// name is returned, so nothing is dimmed.
//
// The parallel walker asks the filter at the parent's listing, after the
// ignore rules and before it opens a child or reads the child's ignore files.
// So each name is recorded there and every child refused: none is entered,
// a protected folder least of all.
fn git_non_ignored_names(dir: &Path, show_hidden: bool) -> HashSet<String> {
    let names: Arc<Mutex<HashSet<String>>> = Arc::default();
    let record = names.clone();
    WalkBuilder::new(dir)
        .hidden(!show_hidden)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(false)
        .parents(true)
        .follow_links(false)
        // Every child is refused, so a walker thread has nothing to share.
        .threads(1)
        .filter_entry(move |d| {
            if let Some(name) = d.file_name().to_str() {
                record
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(name.to_string());
            }
            false
        })
        .build_parallel()
        .run(|| Box::new(|_| WalkState::Continue));
    let names = names.lock().unwrap_or_else(|p| p.into_inner());
    names.clone()
}

/// Whether a child of `root` is itself a declared location. The declaration
/// names real paths, and a volume that ignores case opens `~/PICTURES` as
/// `~/Pictures`; so the child is judged under `root`'s recorded name too,
/// which reads only `root`'s own attributes.
fn protected_child<'a>(root: &Path, protected: &'a ProtectedSet) -> impl Fn(&Path) -> bool + 'a {
    let real_root = std::fs::canonicalize(root).ok();
    let root = root.to_path_buf();
    move |child: &Path| {
        protected.is_protected(child)
            || real_root.as_ref().is_some_and(|real| {
                child
                    .strip_prefix(&root)
                    .is_ok_and(|rel| protected.is_protected(&real.join(rel)))
            })
    }
}

/// A link that would lead into a protected location is named, never
/// followed: following it is what raises the OS prompt.
fn guarded_link(entry: &std::fs::DirEntry, root: &Path, protected: &ProtectedSet) -> bool {
    entry.file_type().is_ok_and(|t| t.is_symlink())
        && protected.link_reaches_protected(&entry.path(), root)
}

/// Lists immediate children of `path`. Dirs first, then files, each sorted
/// case-insensitively. Dot-prefixed entries (files and dirs) are hidden unless
/// `show_hidden` is set. `git_decorations` opts into the per-entry `gitignored`
/// flag; off by default so non-explorer callers pay nothing.
#[tauri::command]
pub fn fs_read_dir(
    path: String,
    show_hidden: bool,
    git_decorations: Option<bool>,
    workspace: Option<WorkspaceEnv>,
) -> Result<Vec<DirEntry>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let root = resolve_path(&path, &workspace);
    let protected = super::protected::current()?;
    read_dir_with(
        &root,
        show_hidden,
        git_decorations.unwrap_or(false),
        &protected,
        &mut |p| std::fs::metadata(p),
    )
}

/// [`fs_read_dir`] over a resolved root. `stat` is the only per-child
/// metadata call, so a caller can observe exactly which paths were touched.
pub fn read_dir_with(
    root: &Path,
    show_hidden: bool,
    git_decorations: bool,
    protected: &ProtectedSet,
    stat: &mut dyn FnMut(&Path) -> std::io::Result<std::fs::Metadata>,
) -> Result<Vec<DirEntry>, String> {
    let read = std::fs::read_dir(root).map_err(|e| {
        log::debug!("fs_read_dir({}) failed: {e}", root.display());
        e.to_string()
    })?;

    // Gate on a real repo: outside one the walk is pointless and would probe
    // each child for a nested `.git`, which trips macOS folder-access prompts.
    let git_decorations = git_decorations && in_git_repo(root);
    let git_visible = if git_decorations {
        git_non_ignored_names(root, show_hidden)
    } else {
        HashSet::new()
    };
    let child_named = protected_child(root, protected);

    let mut entries: Vec<DirEntry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') && !show_hidden {
                return None;
            }

            let path = entry.path();
            if child_named(&path) || guarded_link(&entry, root, protected) {
                // readdir's d_type, not a stat: statting a guarded bundle or
                // following a link into one is what raises the OS prompt.
                let kind = match entry.file_type() {
                    Ok(t) if t.is_symlink() => EntryKind::Symlink,
                    Ok(t) if t.is_file() => EntryKind::File,
                    _ => EntryKind::Dir,
                };
                let gitignored = git_decorations && !git_visible.contains(&name);
                return Some(DirEntry {
                    name,
                    kind,
                    size: 0,
                    mtime: 0,
                    gitignored,
                    protected: true,
                });
            }

            // `metadata()` follows symlinks → it returns the target's stat in
            // one syscall (file_type + size + mtime all derived from it). We
            // fall back to `symlink_metadata` for broken symlinks so we don't
            // silently drop them from the listing.
            let (meta, was_symlink) = match stat(&path) {
                Ok(m) => (Some(m), false),
                Err(_) => (entry.metadata().ok(), true),
            };
            let meta = meta?;

            let kind = if was_symlink {
                EntryKind::Symlink
            } else if meta.is_dir() {
                EntryKind::Dir
            } else {
                EntryKind::File
            };

            let size = meta.len();
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);

            let gitignored = git_decorations && !git_visible.contains(&name);
            Some(DirEntry {
                name,
                kind,
                size,
                mtime,
                gitignored,
                protected: false,
            })
        })
        .collect();

    entries.sort_by(|a, b| {
        let rank = |k: &EntryKind| match k {
            EntryKind::Dir => 0,
            EntryKind::Symlink => 1,
            EntryKind::File => 2,
        };
        rank(&a.kind)
            .cmp(&rank(&b.kind))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

/// Lists immediate subdirectories of `path`. Kept for the CwdBreadcrumb.
///
/// Symlinks to directories are included (matches shell `cd` semantics).
/// Hidden entries are filtered by dot-prefix only.
#[tauri::command]
pub fn list_subdirs(
    path: String,
    show_hidden: bool,
    workspace: Option<WorkspaceEnv>,
) -> Result<Vec<String>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let root = resolve_path(&path, &workspace);
    let protected = super::protected::current()?;
    list_subdirs_in(&root, show_hidden, &protected)
}

/// [`list_subdirs`] over a resolved root.
pub fn list_subdirs_in(
    root: &Path,
    show_hidden: bool,
    protected: &ProtectedSet,
) -> Result<Vec<String>, String> {
    let read = std::fs::read_dir(root).map_err(|e| {
        log::debug!("list_subdirs({}) read_dir failed: {e}", root.display());
        e.to_string()
    })?;

    // A protected folder is named from its directory entry, which touches
    // nothing. A link is a folder only if followed, so one that is protected
    // or leads into a protected location is left out instead.
    let child_named = protected_child(root, protected);
    let mut dirs: Vec<String> = read
        .filter_map(Result::ok)
        .filter(|entry| match entry.file_type() {
            Ok(t) if t.is_dir() => true,
            Ok(t) if t.is_symlink() => {
                !child_named(&entry.path())
                    && !guarded_link(entry, root, protected)
                    && std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir())
            }
            _ => false,
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| show_hidden || !name.starts_with('.'))
        .collect();

    dirs.sort_by_key(|a| a.to_lowercase());
    Ok(dirs)
}
