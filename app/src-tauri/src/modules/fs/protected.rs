//! Locations the OS guards behind a privacy prompt (macOS TCC: Photos, Apple
//! Music, Desktop, Documents, ...). Touching inside one from the app raises a
//! prompt the user never asked for, so listings, walks and searches treat each
//! as opaque unless the user opened it directly.
//!
//! The set is a DECLARATION: seeded per OS beneath the desktop settings file
//! and the environment, both of which override it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use hylla_config::{Cascade, Layer};

use crate::desktop_settings::{chain, DesktopSettings};

pub const PATHS_KEY: &str = "explorer.protected_paths";
pub const BUNDLES_KEY: &str = "explorer.protected_bundle_suffixes";

#[cfg(target_os = "macos")]
const SEED: &str = r#"
[explorer]
protected_paths = [
    "~/Pictures",
    "~/Music",
    "~/Movies",
    "~/Library",
    "~/Desktop",
    "~/Documents",
    "~/Downloads",
    "~/Library/Mobile Documents",
    "~/Library/CloudStorage",
]
protected_bundle_suffixes = [".photoslibrary", ".musiclibrary"]
"#;

// Declared empty, not absent: other OSes raise no folder-access prompts.
#[cfg(not(target_os = "macos"))]
const SEED: &str = r#"
[explorer]
protected_paths = []
protected_bundle_suffixes = []
"#;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtectedSet {
    roots: Vec<PathBuf>,
    /// Lowercased; matched against the final path component.
    bundle_suffixes: Vec<String>,
}

impl ProtectedSet {
    /// `paths` accept `~/…` (expanded against `home`) or absolute paths; a
    /// relative entry has no anchor and is refused.
    pub fn declared(
        paths: &[String],
        bundle_suffixes: &[String],
        home: Option<&Path>,
    ) -> Result<Self, String> {
        let mut roots = Vec::with_capacity(paths.len());
        for raw in paths {
            let root = if raw == "~" || raw.starts_with("~/") {
                let home = home.ok_or_else(|| {
                    format!("{PATHS_KEY} entry {raw:?} needs a home directory and none resolved")
                })?;
                match raw.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => home.to_path_buf(),
                }
            } else if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                return Err(format!(
                    "{PATHS_KEY} entry {raw:?} is neither absolute nor ~/-relative"
                ));
            };
            roots.push(root);
        }
        let mut suffixes = Vec::with_capacity(bundle_suffixes.len());
        for raw in bundle_suffixes {
            if !raw.starts_with('.') || raw.len() < 2 {
                return Err(format!(
                    "{BUNDLES_KEY} entry {raw:?} must be a dot-prefixed name suffix"
                ));
            }
            suffixes.push(raw.to_ascii_lowercase());
        }
        Ok(Self {
            roots,
            bundle_suffixes: suffixes,
        })
    }

    /// Seed beneath `desktop`'s file, then `env` above both.
    pub fn from_desktop(
        desktop: &DesktopSettings,
        env: Layer,
        home: Option<&Path>,
    ) -> Result<Self, String> {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(SEED).map_err(|e| chain(&e))?);
        desktop.push_with_env(&mut cascade, env);
        Self::from_cascade(&cascade, home)
    }

    /// Both keys are required: an absent declaration is refused, never read
    /// as "nothing protected".
    pub fn from_cascade(cascade: &Cascade, home: Option<&Path>) -> Result<Self, String> {
        let paths: Vec<String> = cascade
            .resolve(PATHS_KEY)
            .map_err(|e| format!("protected folders undeclared: {}", chain(&e)))?
            .value;
        let bundles: Vec<String> = cascade
            .resolve(BUNDLES_KEY)
            .map_err(|e| format!("protected bundles undeclared: {}", chain(&e)))?
            .value;
        Self::declared(&paths, &bundles, home)
    }

    /// `path` itself is guarded. Its descendants are "inside" it, which is a
    /// different question: [`Self::walk_skips`] answers that for walks.
    pub fn is_protected(&self, path: &Path) -> bool {
        if self.roots.iter().any(|r| r == path) {
            return true;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        self.bundle_suffixes.iter().any(|s| lower.ends_with(s))
    }

    /// A walk rooted at `walk_root` must not enter `entry`. The root itself
    /// is never skipped: opening a protected folder directly is consent.
    pub fn walk_skips(&self, walk_root: &Path, entry: &Path) -> bool {
        entry != walk_root && self.is_protected(entry)
    }
}

static INSTALLED: RwLock<Option<Arc<ProtectedSet>>> = RwLock::new(None);

/// Replaces the process-wide declaration the commands consult.
pub fn install(set: ProtectedSet) {
    let mut slot = INSTALLED.write().unwrap_or_else(|p| p.into_inner());
    *slot = Some(Arc::new(set));
}

/// Commands refuse rather than walk unguarded when nothing was installed.
pub fn current() -> Result<Arc<ProtectedSet>, String> {
    INSTALLED
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .ok_or_else(|| "protected-folder declaration not loaded; refusing to walk".to_string())
}

/// Per-walk filter: decides entry admission and records every refusal so the
/// caller reports "skipped N protected folders" instead of silently omitting.
#[derive(Clone)]
pub struct WalkGuard(Arc<GuardInner>);

struct GuardInner {
    set: Arc<ProtectedSet>,
    root: PathBuf,
    // The declared list names real paths; a root reached through a symlink
    // must still match it.
    canon_root: Option<PathBuf>,
    skipped: Mutex<Vec<String>>,
}

impl WalkGuard {
    pub fn new(set: Arc<ProtectedSet>, root: &Path) -> Self {
        Self(Arc::new(GuardInner {
            set,
            root: root.to_path_buf(),
            canon_root: std::fs::canonicalize(root).ok(),
            skipped: Mutex::new(Vec::new()),
        }))
    }

    pub fn admits(&self, entry: &Path) -> bool {
        let g = &self.0;
        let mut skip = g.set.walk_skips(&g.root, entry);
        if !skip {
            if let (Some(canon), Ok(rel)) = (&g.canon_root, entry.strip_prefix(&g.root)) {
                if !rel.as_os_str().is_empty() {
                    skip = g.set.walk_skips(canon, &canon.join(rel));
                }
            }
        }
        if skip {
            g.skipped
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(super::to_canon(entry));
        }
        !skip
    }

    pub fn skipped(&self) -> Vec<String> {
        let mut v = self
            .0
            .skipped
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        v.sort();
        v.dedup();
        if !v.is_empty() {
            log::info!(
                "walk from {} skipped {} protected folder(s)",
                self.0.root.display(),
                v.len()
            );
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/Users/someone")
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tilde_entries_expand_against_home() {
        let set =
            ProtectedSet::declared(&strings(&["~/Pictures", "/Volumes/x"]), &[], Some(&home()))
                .unwrap();
        assert!(set.is_protected(&home().join("Pictures")));
        assert!(set.is_protected(Path::new("/Volumes/x")));
        assert!(!set.is_protected(&home().join("code")));
    }

    #[test]
    fn relative_entry_is_refused() {
        let err = ProtectedSet::declared(&strings(&["Pictures"]), &[], Some(&home())).unwrap_err();
        assert!(err.contains("Pictures"), "{err}");
    }

    #[test]
    fn tilde_without_home_is_refused() {
        assert!(ProtectedSet::declared(&strings(&["~/Music"]), &[], None).is_err());
    }

    #[test]
    fn undotted_bundle_suffix_is_refused() {
        assert!(ProtectedSet::declared(&[], &strings(&["photoslibrary"]), None).is_err());
    }

    #[test]
    fn bundle_suffix_matches_anywhere_case_insensitively() {
        let set = ProtectedSet::declared(&[], &strings(&[".photoslibrary"]), None).unwrap();
        assert!(set.is_protected(Path::new("/a/b/Photos Library.PhotosLibrary")));
        assert!(!set.is_protected(Path::new("/a/b/photoslibrary.txt.bak")));
    }

    #[test]
    fn walk_root_itself_is_never_skipped() {
        let set = ProtectedSet::declared(&strings(&["~/Pictures"]), &[], Some(&home())).unwrap();
        let pics = home().join("Pictures");
        assert!(!set.walk_skips(&pics, &pics));
        assert!(set.walk_skips(&home(), &pics));
    }

    #[test]
    fn missing_declaration_fails_loud() {
        let cascade = Cascade::new();
        let err = ProtectedSet::from_cascade(&cascade, Some(&home())).unwrap_err();
        assert!(err.contains(PATHS_KEY), "{err}");
    }

    #[test]
    fn seed_resolves_and_file_or_env_overrides_it() {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(SEED).unwrap());
        let seeded = ProtectedSet::from_cascade(&cascade, Some(&home())).unwrap();
        #[cfg(target_os = "macos")]
        {
            for d in [
                "Pictures",
                "Music",
                "Movies",
                "Library",
                "Desktop",
                "Documents",
                "Downloads",
            ] {
                assert!(seeded.is_protected(&home().join(d)), "{d} seeded");
            }
            assert!(seeded.is_protected(Path::new("/x/Photos Library.photoslibrary")));
            assert!(seeded.is_protected(Path::new("/x/Music Library.musiclibrary")));
        }
        #[cfg(not(target_os = "macos"))]
        assert_eq!(seeded, ProtectedSet::default());

        cascade.push(
            Layer::defaults(
                "[explorer]\nprotected_paths = [\"~/Only\"]\nprotected_bundle_suffixes = []\n",
            )
            .unwrap(),
        );
        let overridden = ProtectedSet::from_cascade(&cascade, Some(&home())).unwrap();
        assert!(overridden.is_protected(&home().join("Only")));
        assert!(!overridden.is_protected(&home().join("Pictures")));
    }
}
