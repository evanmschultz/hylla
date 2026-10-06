use ignore::{WalkBuilder, WalkState};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::Serialize;

use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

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
    /// The matcher's score for this hit, higher better, so a reader of the
    /// list can tell a tie from a ranking.
    pub score: u32,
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

// Shared by every walk here: heavy-dir pruning plus the protected guard. The
// walks use the parallel walker because it asks this at the parent's listing;
// the sequential one opens a folder, and reads its ignore files, before
// asking, so a "skipped" protected folder would still be entered. They run it
// on ONE thread, so a walk that stops at its limit has met the same entries
// on every call.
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
pub const MAX_SCANNED: usize = 50_000;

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
        MAX_SCANNED,
        protected,
    ))
}

/// [`fs_search`] over a resolved, existing root, visiting at most
/// `scan_limit` entries.
#[allow(clippy::too_many_arguments)]
pub fn search_in(
    root_path: &Path,
    root_display: &str,
    workspace: &WorkspaceEnv,
    q: &str,
    offset: usize,
    limit: Option<usize>,
    show_hidden: bool,
    scan_limit: usize,
    protected: Arc<ProtectedSet>,
) -> SearchResult {
    let cands: Mutex<Vec<SearchHit>> = Mutex::new(Vec::new());
    let scanned = AtomicUsize::new(0);
    let truncated = AtomicBool::new(false);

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
        .threads(1)
        .filter_entry(move |dent| admit(dent, &filter))
        .build_parallel();

    let (found, seen, stopped) = (&cands, &scanned, &truncated);
    walker.run(|| {
        Box::new(move |dent| {
            let Ok(dent) = dent else {
                return WalkState::Continue;
            };
            if seen.fetch_add(1, AtomicOrdering::Relaxed) >= scan_limit {
                stopped.store(true, AtomicOrdering::Relaxed);
                return WalkState::Quit;
            }
            let path = dent.path();
            if path == root_path {
                return WalkState::Continue;
            }
            let Ok(rel) = path.strip_prefix(root_path).map(to_canon) else {
                return WalkState::Continue;
            };
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_dir = dent.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let hit = SearchHit {
                path: display_path(path, root_path, root_display, workspace),
                rel,
                name,
                is_dir,
                score: 0,
            };
            found.lock().unwrap_or_else(|p| p.into_inner()).push(hit);
            WalkState::Continue
        })
    });

    let cands = cands.into_inner().unwrap_or_else(|p| p.into_inner());
    let truncated = truncated.into_inner();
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
        scan_limit,
        skipped_protected: guard.skipped(),
    }
}

/// Every candidate that matches the query (path-aware, smart-case), best
/// first, each carrying its score. Ties break toward the shorter relative
/// path, then by name in natural order, then by path, so the order never
/// depends on the order the walk met the files in.
fn rank_fuzzy(cands: Vec<SearchHit>, query: &str) -> Vec<SearchHit> {
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();

    let mut scored: Vec<SearchHit> = cands
        .into_iter()
        .filter_map(|mut c| {
            let s = pattern.score(Utf32Str::new(&c.rel, &mut buf), &mut matcher)?;
            c.score = s;
            Some(c)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.rel.len().cmp(&b.rel.len()))
            .then_with(|| natural_cmp(&a.name, &b.name))
            .then_with(|| a.rel.cmp(&b.rel))
    });
    scored
}

/// Names as a reader orders them: case aside, and runs of digits by their
/// value, so `file2` comes before `file10`. Names alike in that order fall
/// back to their bytes, so the order is total.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let m = digit_run(&mut x);
                let n = digit_run(&mut y);
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let by_value = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if by_value != Ordering::Equal {
                    return by_value;
                }
            }
            (Some(p), Some(q)) => {
                let by_letter = p.to_lowercase().cmp(q.to_lowercase());
                if by_letter != Ordering::Equal {
                    return by_letter;
                }
                x.next();
                y.next();
            }
        }
    }
}

fn digit_run(it: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut run = String::new();
    while let Some(c) = it.next_if(char::is_ascii_digit) {
        run.push(c);
    }
    run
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
        .threads(1)
        .filter_entry(move |dent| admit(dent, &filter))
        .build_parallel();

    let files: Mutex<Vec<String>> = Mutex::new(Vec::with_capacity(cap.min(256)));
    let scanned = AtomicUsize::new(0);
    let truncated = AtomicBool::new(false);

    let (found, seen, stopped) = (&files, &scanned, &truncated);
    walker.run(|| {
        Box::new(move |dent| {
            let Ok(dent) = dent else {
                return WalkState::Continue;
            };
            if seen.fetch_add(1, AtomicOrdering::Relaxed) >= MAX_SCANNED {
                stopped.store(true, AtomicOrdering::Relaxed);
                return WalkState::Quit;
            }
            if !dent.file_type().is_some_and(|t| t.is_file()) {
                return WalkState::Continue;
            }
            let rel = match dent.path().strip_prefix(root_path) {
                Ok(r) => to_canon(r),
                Err(_) => return WalkState::Continue,
            };
            if rel.is_empty() {
                return WalkState::Continue;
            }
            let mut files = found.lock().unwrap_or_else(|p| p.into_inner());
            if files.len() < cap {
                files.push(rel);
            }
            if files.len() >= cap {
                stopped.store(true, AtomicOrdering::Relaxed);
                return WalkState::Quit;
            }
            WalkState::Continue
        })
    });

    let mut files = files.into_inner().unwrap_or_else(|p| p.into_inner());
    files.sort_by_key(|a| a.to_lowercase());
    ListFilesResult {
        files,
        truncated: truncated.into_inner(),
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
            score: 0,
        }
    }

    fn rels(out: &[SearchHit]) -> Vec<&str> {
        out.iter().map(|h| h.rel.as_str()).collect()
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
    fn rank_fuzzy_sends_each_hit_its_score_best_first() {
        let out = rank_fuzzy(
            vec![hit("src/deeply/nested/config.rs"), hit("config.rs")],
            "config",
        );
        assert!(out.iter().all(|h| h.score > 0), "every hit carries a score");
        assert!(
            out.windows(2).all(|w| w[0].score >= w[1].score),
            "scores never rise down the list: {:?}",
            out.iter().map(|h| h.score).collect::<Vec<_>>()
        );
    }

    #[test]
    fn rank_fuzzy_lists_tied_hits_in_natural_name_order() {
        // Fed in walk-like disorder; every one scores alike against "f".
        let cands = vec![
            hit("file130.txt"),
            hit("file10.txt"),
            hit("file124.txt"),
            hit("file9x.txt"),
            hit("File119.txt"),
            hit("file2.txt"),
            hit("file118.txt"),
        ];
        let out = rank_fuzzy(cands, "f");
        let first = out[0].score;
        assert!(
            out.iter().all(|h| h.score == first),
            "the fixture must tie on score: {:?}",
            out.iter().map(|h| (&h.rel, h.score)).collect::<Vec<_>>()
        );
        assert_eq!(
            rels(&out),
            [
                "file2.txt",
                "file9x.txt",
                "file10.txt",
                "file118.txt",
                "File119.txt",
                "file124.txt",
                "file130.txt",
            ]
        );
    }

    #[test]
    fn natural_cmp_reads_digits_by_value_and_ignores_case() {
        assert_eq!(natural_cmp("file2", "file10"), Ordering::Less);
        assert_eq!(natural_cmp("file9x.txt", "file10.txt"), Ordering::Less);
        assert_eq!(natural_cmp("File119", "file124"), Ordering::Less);
        assert_eq!(natural_cmp("file118", "File119"), Ordering::Less);
        assert_eq!(natural_cmp("a", "a"), Ordering::Equal);
        assert_ne!(natural_cmp("A", "a"), Ordering::Equal);
    }

    #[test]
    fn rank_fuzzy_matches_subsequence() {
        let cands = vec![hit("CommandPalette.tsx"), hit("readme.md")];
        let out = rank_fuzzy(cands, "cmdp");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].rel, "CommandPalette.tsx");
    }
}
