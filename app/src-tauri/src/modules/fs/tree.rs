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
    /// Never followed by a listing, so whether it leads to a folder is known
    /// only once the user opens it.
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
    /// A declared privacy-guarded location: named, never statted, so its
    /// size and mtime are 0.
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

/// Whether a child of `root` is itself a declared location. A `root` listed
/// through a link is spelled otherwise than the declaration, so the child is
/// judged under `root`'s real path too, which reads only `root` itself.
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
        &mut |p| std::fs::symlink_metadata(p),
    )
}

/// [`fs_read_dir`] over a resolved root. `stat` is called only for a child
/// that is neither a declared location nor a link, so a caller can observe
/// that nothing else was touched.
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
            // readdir's d_type, and a link's own lstat: statting a guarded
            // folder, or following a link anywhere, is what raises the OS
            // prompt.
            let file_type = entry.file_type().ok();
            let protected = child_named(&path);
            let (kind, meta) = if protected {
                let kind = match file_type {
                    Some(t) if t.is_symlink() => EntryKind::Symlink,
                    Some(t) if t.is_file() => EntryKind::File,
                    _ => EntryKind::Dir,
                };
                (kind, None)
            } else if file_type.is_some_and(|t| t.is_symlink()) {
                (EntryKind::Symlink, entry.metadata().ok())
            } else {
                let meta = stat(&path).ok()?;
                let kind = if meta.is_dir() {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                (kind, Some(meta))
            };

            let size = meta.as_ref().map_or(0, |m| m.len());
            let mtime = meta
                .and_then(|m| m.modified().ok())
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
                protected,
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
/// Named from readdir alone, so a protected folder is listed and never
/// touched. A link is left out: only following it would tell a link to a
/// folder from a link to a file. Hidden entries are filtered by dot-prefix
/// only.
#[tauri::command]
pub fn list_subdirs(
    path: String,
    show_hidden: bool,
    workspace: Option<WorkspaceEnv>,
) -> Result<Vec<String>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let root = resolve_path(&path, &workspace);
    list_subdirs_in(&root, show_hidden)
}

/// [`list_subdirs`] over a resolved root.
pub fn list_subdirs_in(root: &Path, show_hidden: bool) -> Result<Vec<String>, String> {
    let read = std::fs::read_dir(root).map_err(|e| {
        log::debug!("list_subdirs({}) read_dir failed: {e}", root.display());
        e.to_string()
    })?;

    let mut dirs: Vec<String> = read
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| show_hidden || !name.starts_with('.'))
        .collect();

    dirs.sort_by_key(|a| a.to_lowercase());
    Ok(dirs)
}
