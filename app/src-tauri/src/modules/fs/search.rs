use ignore::WalkBuilder;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::Serialize;

use std::path::Path;
use std::sync::Arc;

use super::protected::{ProtectedSet, WalkGuard};
use super::to_canon;
use crate::modules::workspace::{resolve_path, WorkspaceEnv};

#[derive(Serialize, Clone)]
pub struct SearchHit {
    /// Absolute path of the matched file.
    pub path: String,
    /// Path relative to the search root, for display.
    pub rel: String,
    /// File name only.
    pub name: String,
    pub is_dir: bool,
}

#[derive(Serialize)]
pub struct SearchResult {
    /// The page asked for, of every match ranked best first.
    pub hits: Vec<SearchHit>,
    /// How many matches there are in all, across every page.
    pub total: usize,
    /// True if the walk stopped at `scan_limit` entries, so matches past it
    /// were never seen.
    pub truncated: bool,
    /// The most entries one walk visits.
    pub scan_limit: usize,
    /// Declared privacy-guarded folders the walk did not enter.
    pub skipped_protected: Vec<String>,
}

// Shared by every walk here: heavy-dir pruning plus the protected guard.
fn admit(dent: &ignore::DirEntry, guard: &WalkGuard) -> bool {
    if dent.depth() == 0 {
        return true;
    }
    if let Some(name) = dent.file_name().to_str() {
        if PRUNE_DIRS.contains(&name) {
            return false;
        }
    }
    guard.admits(dent.path())
}

/// Hard cap on entries the walker is allowed to visit before bailing. Protects
/// against pathological roots like $HOME where there's no .gitignore and the
/// tree is effectively unbounded.
const MAX_SCANNED: usize = 50_000;

/// Directory names pruned unconditionally — they're rarely useful in a
/// file-explorer search and they dominate scan time when present.
const PRUNE_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".cache",
    ".venv",
    "__pycache__",
];

/// One page of the ranked matches: `limit` of them from `offset`, or every
/// one from `offset` when no `limit` is given. A page size, never a cap: the
/// next page is the next `offset`.
#[tauri::command]
pub fn fs_search(
    root: String,
    query: String,
    limit: Option<usize>,
    offset: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
) -> Result<SearchResult, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(SearchResult {
            hits: Vec::new(),
            total: 0,
            truncated: false,
            scan_limit: MAX_SCANNED,
            skipped_protected: Vec::new(),
        });
    }
    let show_hidden = show_hidden.unwrap_or(false);
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = resolve_path(&root, &workspace);
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }
    let protected = super::protected::current()?;
    Ok(search_in(
        &root_path,
        &root,
        &workspace,
        q,
        offset.unwrap_or(0),
        limit,
        show_hidden,
        protected,
    ))
}

/// [`fs_search`] over a resolved, existing root.
#[allow(clippy::too_many_arguments)]
pub fn search_in(
    root_path: &Path,
    root_display: &str,
    workspace: &WorkspaceEnv,
    q: &str,
    offset: usize,
    limit: Option<usize>,
    show_hidden: bool,
    protected: Arc<ProtectedSet>,
) -> SearchResult {
    let mut cands: Vec<SearchHit> = Vec::new();
    let mut scanned: usize = 0;
    let mut truncated = false;

    let guard = WalkGuard::new(protected, root_path);
    let filter = guard.clone();
    let walker = WalkBuilder::new(root_path)
        .hidden(!show_hidden)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .follow_links(false)
        .filter_entry(move |dent| admit(dent, &filter))
        .build();

    for dent in walker.flatten() {
        scanned += 1;
        if scanned > MAX_SCANNED {
            truncated = true;
            break;
        }
        let path = dent.path();
        if path == root_path {
            continue;
        }
        let rel = match path.strip_prefix(root_path) {
            Ok(r) => to_canon(r),
            Err(_) => continue,
        };
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let is_dir = dent.file_type().map(|t| t.is_dir()).unwrap_or(false);
        cands.push(SearchHit {
            path: display_path(path, root_path, root_display, workspace),
            rel,
            name,
            is_dir,
        });
    }

    let ranked = rank_fuzzy(cands, q);
    let total = ranked.len();
    let hits = ranked
        .into_iter()
        .skip(offset)
        .take(limit.unwrap_or(usize::MAX))
        .collect();
    SearchResult {
        hits,
        total,
        truncated,
        scan_limit: MAX_SCANNED,
        skipped_protected: guard.skipped(),
    }
}

/// Every candidate that matches the query (path-aware, smart-case), best
/// first. Ties break toward shorter relative paths.
fn rank_fuzzy(cands: Vec<SearchHit>, query: &str) -> Vec<SearchHit> {
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();

    let mut scored = Vec::with_capacity(cands.len());
    for (i, c) in cands.iter().enumerate() {
        if let Some(s) = pattern.score(Utf32Str::new(&c.rel, &mut buf), &mut matcher) {
            scored.push((s, i));
        }
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| cands[a.1].rel.len().cmp(&cands[b.1].rel.len()))
    });
    scored.into_iter().map(|(_, i)| cands[i].clone()).collect()
}

#[derive(Serialize)]
pub struct ListFilesResult {
    pub files: Vec<String>,
    pub truncated: bool,
    pub skipped_protected: Vec<String>,
}

#[tauri::command]
pub fn fs_list_files(
    root: String,
    limit: Option<usize>,
    max_depth: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
) -> Result<ListFilesResult, String> {
    const DEFAULT_LIMIT: usize = 2_000;
    const HARD_LIMIT: usize = 10_000;
    const DEFAULT_DEPTH: usize = 8;
    const HARD_DEPTH: usize = 16;

    let cap = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, HARD_LIMIT);
    let depth = max_depth.unwrap_or(DEFAULT_DEPTH).clamp(1, HARD_DEPTH);
    let show_hidden = show_hidden.unwrap_or(false);
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = resolve_path(&root, &workspace);
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }
    let protected = super::protected::current()?;
    Ok(list_files_in(
        &root_path,
        cap,
        depth,
        show_hidden,
        protected,
    ))
}

/// [`fs_list_files`] over a resolved, existing root with clamped bounds.
pub fn list_files_in(
    root_path: &Path,
    cap: usize,
    depth: usize,
    show_hidden: bool,
    protected: Arc<ProtectedSet>,
) -> ListFilesResult {
    let guard = WalkGuard::new(protected, root_path);
    let filter = guard.clone();
    let walker = WalkBuilder::new(root_path)
        .hidden(!show_hidden)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .follow_links(false)
        .max_depth(Some(depth))
        .filter_entry(move |dent| admit(dent, &filter))
        .build();

    let mut files: Vec<String> = Vec::with_capacity(cap.min(256));
    let mut scanned: usize = 0;
    let mut truncated = false;

    for dent in walker.flatten() {
        scanned += 1;
        if scanned > MAX_SCANNED {
            truncated = true;
            break;
        }
        let is_file = dent.file_type().map(|t| t.is_file()).unwrap_or(false);
        if !is_file {
            continue;
        }
        let path = dent.path();
        let rel = match path.strip_prefix(root_path) {
            Ok(r) => to_canon(r),
            Err(_) => continue,
        };
        if rel.is_empty() {
            continue;
        }
        files.push(rel);
        if files.len() >= cap {
            truncated = true;
            break;
        }
    }

    files.sort_by_key(|a| a.to_lowercase());
    ListFilesResult {
        files,
        truncated,
        skipped_protected: guard.skipped(),
    }
}

fn display_path(
    path: &std::path::Path,
    root_path: &std::path::Path,
    root_display: &str,
    workspace: &WorkspaceEnv,
) -> String {
    if workspace.is_wsl() {
        if let Ok(rel) = path.strip_prefix(root_path) {
            let rel = to_canon(rel);
            return if rel.is_empty() {
                root_display.to_string()
            } else if root_display.ends_with('/') {
                format!("{root_display}{rel}")
            } else {
                format!("{root_display}/{rel}")
            };
        }
    }
    to_canon(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(rel: &str) -> SearchHit {
        SearchHit {
            path: rel.to_string(),
            rel: rel.to_string(),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            is_dir: false,
        }
    }

    #[test]
    fn rank_fuzzy_prefers_name_and_shorter_path() {
        let cands = vec![
            hit("src/deeply/nested/config.rs"),
            hit("config.rs"),
            hit("src/main.rs"),
        ];
        let out = rank_fuzzy(cands, "config");
        assert_eq!(out[0].rel, "config.rs");
        assert!(!out.iter().any(|h| h.rel == "src/main.rs"));
    }

    #[test]
    fn rank_fuzzy_matches_subsequence() {
        let cands = vec![hit("CommandPalette.tsx"), hit("readme.md")];
        let out = rank_fuzzy(cands, "cmdp");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].rel, "CommandPalette.tsx");
    }
}
