//! Files the walk leaves out before routing, counted and named so none is
//! dropped silently (DL-383 item 3). Grouped by reason, then by top-level
//! entry, so a vendored tree of thousands of files reads as one line.

use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

/// Why the walk left a file out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotReadReason {
    /// `.env`: may hold secrets, so it is never ingested (DL-386 item 4).
    NeverIngested,
    /// Read by its build-surface reader (Dockerfile, CI workflow), not the
    /// main walk, so the two never mint one node twice.
    BuildSurface,
    /// On Hylla's compiled skip list: lockfiles, build output, vendored
    /// dependencies, binaries.
    SkipList,
    /// A dot-named file or directory.
    Hidden,
}

impl NotReadReason {
    /// The file name DL-386 item 4 bars from every ingest.
    pub const NEVER_INGESTED_NAME: &'static str = ".env";

    /// Why `path` is left out, or `None` when the walk reads it. Most specific
    /// reason first: `.env` and `.github/workflows` are dot paths too.
    #[must_use]
    pub fn of(path: &Utf8Path) -> Option<Self> {
        if path.file_name() == Some(Self::NEVER_INGESTED_NAME) {
            Some(Self::NeverIngested)
        } else if crate::surfaces::classify::is_surface_owned(path) {
            Some(Self::BuildSurface)
        } else if crate::skiplist::is_skipped(path) {
            Some(Self::SkipList)
        } else if crate::walker::is_hidden(path) {
            Some(Self::Hidden)
        } else {
            None
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::NeverIngested => "Never ingested (may hold secrets)",
            Self::BuildSurface => "Read as a build surface",
            Self::SkipList => "On the skip list",
            Self::Hidden => "Dot paths",
        }
    }
}

/// Files under one top-level entry left out for one reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotReadGroup {
    /// Why they were left out.
    pub reason: NotReadReason,
    /// The top-level entry: `vendor/` for a directory, the name for a file.
    pub group: String,
    /// Every such file, root-relative, in path order.
    pub files: Vec<Utf8PathBuf>,
}

/// Every file one walk left out before routing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotRead {
    /// By reason, then group.
    pub groups: Vec<NotReadGroup>,
}

/// Groups per reason named in the one-line summary before the rest fold.
const GROUPS_NAMED: usize = 4;

impl NotRead {
    /// Records `path` as left out for `reason`.
    pub fn push(&mut self, reason: NotReadReason, path: Utf8PathBuf) {
        let group = group_of(&path);
        match self
            .groups
            .binary_search_by(|g| (g.reason, g.group.as_str()).cmp(&(reason, group.as_str())))
        {
            Ok(at) => {
                let files = &mut self.groups[at].files;
                let slot = files.binary_search(&path).unwrap_or_else(|at| at);
                files.insert(slot, path);
            }
            Err(at) => self.groups.insert(
                at,
                NotReadGroup {
                    reason,
                    group,
                    files: vec![path],
                },
            ),
        }
    }

    /// Files left out, all reasons.
    #[must_use]
    pub fn total(&self) -> usize {
        self.groups.iter().map(|g| g.files.len()).sum()
    }

    /// `true` when the walk left nothing out.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

/// `vendor/` for `vendor/a/b.jl`; `logo.png` for `logo.png`.
fn group_of(path: &Utf8Path) -> String {
    let mut parts = path.components();
    let first = parts.next().map_or("", |c| c.as_str());
    if parts.next().is_some() {
        format!("{first}/")
    } else {
        first.to_owned()
    }
}

/// `1 file` / `3 files`.
fn files(n: usize) -> String {
    if n == 1 {
        "1 file".to_owned()
    } else {
        format!("{n} files")
    }
}

/// One line per reason: the count, then each group, folded after
/// [`GROUPS_NAMED`]. Empty when nothing was left out.
impl fmt::Display for NotRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return Ok(());
        }
        write!(f, "Not read: {}.", files(self.total()))?;
        let mut rest = self.groups.as_slice();
        while let Some(first) = rest.first() {
            let end = rest
                .iter()
                .position(|g| g.reason != first.reason)
                .unwrap_or(rest.len());
            let (same, tail) = rest.split_at(end);
            rest = tail;
            let count: usize = same.iter().map(|g| g.files.len()).sum();
            let named: Vec<String> = same
                .iter()
                .take(GROUPS_NAMED)
                .map(|g| {
                    if g.files.len() == 1 {
                        format!("`{}`", g.files[0])
                    } else {
                        format!("`{}` ({})", g.group, g.files.len())
                    }
                })
                .collect();
            write!(
                f,
                "\n- {}: {}: {}",
                first.reason.label(),
                files(count),
                named.join(", ")
            )?;
            if same.len() > GROUPS_NAMED {
                write!(f, ", and {} more", same.len() - GROUPS_NAMED)?;
            }
            f.write_str(".")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_most_specific_first() {
        let of = |p: &str| NotReadReason::of(Utf8Path::new(p));
        assert_eq!(of(".env"), Some(NotReadReason::NeverIngested));
        assert_eq!(of("app/.env"), Some(NotReadReason::NeverIngested));
        assert_eq!(of(".env.example"), Some(NotReadReason::Hidden));
        assert_eq!(of("Dockerfile"), Some(NotReadReason::BuildSurface));
        assert_eq!(
            of(".github/workflows/ci.yml"),
            Some(NotReadReason::BuildSurface)
        );
        assert_eq!(of("vendor/solver.jl"), Some(NotReadReason::SkipList));
        assert_eq!(of("logo.png"), Some(NotReadReason::SkipList));
        assert_eq!(of(".config/tool.jl"), Some(NotReadReason::Hidden));
        assert_eq!(of("src/lib.rs"), None);
    }

    #[test]
    fn groups_fold_by_reason_and_top_level_entry() {
        let mut not_read = NotRead::default();
        for p in [
            "vendor/b.jl",
            "vendor/a.jl",
            "logo.png",
            ".env",
            "dist/app.js",
            "build/x",
            "archive.zip",
            "target/debug/y",
        ] {
            let path = Utf8PathBuf::from(p);
            not_read.push(NotReadReason::of(&path).expect("left out"), path);
        }
        assert_eq!(not_read.total(), 8);
        let vendor = not_read
            .groups
            .iter()
            .find(|g| g.group == "vendor/")
            .expect("vendor group");
        assert_eq!(vendor.files, ["vendor/a.jl", "vendor/b.jl"]);
        assert_eq!(
            not_read.to_string(),
            "Not read: 8 files.\n\
             - Never ingested (may hold secrets): 1 file: `.env`.\n\
             - On the skip list: 7 files: `archive.zip`, `build/x`, `dist/app.js`, \
             `logo.png`, and 2 more."
        );
    }

    #[test]
    fn nothing_left_out_prints_nothing() {
        assert_eq!(NotRead::default().to_string(), "");
    }
}
