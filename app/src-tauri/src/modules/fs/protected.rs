//! Locations the OS guards behind a privacy prompt (macOS TCC: Photos, Apple
//! Music, Desktop, Documents, ...). Touching inside one from the app raises a
//! prompt the user never asked for, so listings, walks and searches treat each
//! as opaque unless the user opened it directly.
//!
//! The set is a DECLARATION: seeded per OS beneath the desktop settings file
//! and the environment, both of which override it.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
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
    /// As declared; compared by [`same_path`] and [`under`].
    roots: Vec<PathBuf>,
    /// Lowercased; matched against the final path component.
    bundle_suffixes: Vec<String>,
}

/// Symlink hops followed before a chain is refused, as the kernel's ELOOP.
const MAX_LINK_HOPS: usize = 40;

/// The default macOS volume opens `Pictures` and `PICTURES` as one folder,
/// and asking the volume which name it records would read the protected
/// folder. So names are matched ignoring case, from their text alone; on a
/// volume that tells case apart this only refuses more.
const IGNORES_CASE: bool = cfg!(target_os = "macos");

/// A character's simple case fold, from the standard library's one-to-one
/// case mappings: up, then down, each only where it is one character. Where
/// this parts from Unicode's simple folding it joins more (dotless `ı` with
/// `i`), which only refuses more.
fn fold(c: char) -> char {
    fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    }
    let upper = single(c.to_uppercase()).unwrap_or(c);
    single(upper.to_lowercase()).unwrap_or(upper)
}

fn same_name(a: &OsStr, b: &OsStr) -> bool {
    if a == b {
        return true;
    }
    // A name that is not UTF-8 cannot be on an APFS volume, so it is matched
    // only as given.
    match (IGNORES_CASE, a.to_str(), b.to_str()) {
        (true, Some(a), Some(b)) => a.chars().map(fold).eq(b.chars().map(fold)),
        _ => false,
    }
}

fn same_component(a: Component, b: Component) -> bool {
    match (a, b) {
        (Component::Normal(a), Component::Normal(b)) => same_name(a, b),
        (a, b) => a == b,
    }
}

/// `path` is `root` or lies inside it.
fn under(path: &Path, root: &Path) -> bool {
    let mut path = path.components();
    root.components()
        .all(|r| path.next().is_some_and(|p| same_component(p, r)))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.components().count() == b.components().count() && under(a, b)
}

/// Every folder a `~/` entry names: `$HOME`, and the account database's home
/// when that differs. A process given another HOME (a lane's test app) can
/// still reach the account's own folders by a typed path, so both are guarded.
pub fn homes() -> Vec<PathBuf> {
    let account = account_home();
    if cfg!(unix) && account.is_none() {
        log::warn!("protected folders: the account database gave no home; only $HOME is guarded");
    }
    home_list(dirs::home_dir(), account)
}

/// `env` and `account`, each also by its real path. A home named through a
/// link is reached by its real path too, and that spelling must still match.
/// Resolving a home reads only the home and its parents, never a folder the
/// declaration names inside it; a home that does not resolve keeps its given
/// spelling only.
pub fn home_list(env: Option<PathBuf>, account: Option<PathBuf>) -> Vec<PathBuf> {
    let given: Vec<PathBuf> = env.into_iter().chain(account).collect();
    let real = given.iter().filter_map(|h| std::fs::canonicalize(h).ok());
    let mut homes: Vec<PathBuf> = Vec::new();
    for home in given.iter().cloned().chain(real) {
        if !homes.contains(&home) {
            homes.push(home);
        }
    }
    homes
}

/// The home the account database records for this user, which no
/// environment variable changes.
#[cfg(unix)]
pub fn account_home() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let mut buf: Vec<libc::c_char> = vec![0; 4096];
    loop {
        // SAFETY: an all-zero passwd is a valid out-parameter (null pointers,
        // zero ids); getpwuid_r fills it with pointers into `buf`.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is to a live local of the stated length, and
        // the reentrant form shares no static buffer with other threads.
        let rc = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &mut pwd,
                buf.as_mut_ptr(),
                buf.len(),
                &mut found,
            )
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || found.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        // SAFETY: on success pw_dir is a NUL-terminated string inside `buf`,
        // which outlives this borrow.
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
        let home = PathBuf::from(OsStr::from_bytes(dir.to_bytes()));
        return home.is_absolute().then_some(home);
    }
}

#[cfg(not(unix))]
pub fn account_home() -> Option<PathBuf> {
    None
}

impl ProtectedSet {
    /// `paths` accept `~/…` (expanded against each of `homes`) or absolute
    /// paths; a relative entry has no anchor and is refused.
    ///
    /// Built from the strings alone. Nothing at a named path is read: the
    /// set is built at every app start, and a read there is what raises the
    /// prompt.
    pub fn declared(
        paths: &[String],
        bundle_suffixes: &[String],
        homes: &[PathBuf],
    ) -> Result<Self, String> {
        let mut roots = Vec::with_capacity(paths.len());
        for raw in paths {
            if raw == "~" || raw.starts_with("~/") {
                if homes.is_empty() {
                    return Err(format!(
                        "{PATHS_KEY} entry {raw:?} needs a home directory and none resolved"
                    ));
                }
                for home in homes {
                    roots.push(match raw.strip_prefix("~/") {
                        Some(rest) => home.join(rest),
                        None => home.clone(),
                    });
                }
            } else if Path::new(raw).is_absolute() {
                roots.push(PathBuf::from(raw));
            } else {
                return Err(format!(
                    "{PATHS_KEY} entry {raw:?} is neither absolute nor ~/-relative"
                ));
            }
        }
        roots.sort();
        roots.dedup();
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
        homes: &[PathBuf],
    ) -> Result<Self, String> {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(SEED).map_err(|e| chain(&e))?);
        desktop.push_with_env(&mut cascade, env);
        Self::from_cascade(&cascade, homes)
    }

    /// Both keys are required: an absent declaration is refused, never read
    /// as "nothing protected".
    pub fn from_cascade(cascade: &Cascade, homes: &[PathBuf]) -> Result<Self, String> {
        let paths: Vec<String> = cascade
            .resolve(PATHS_KEY)
            .map_err(|e| format!("protected folders undeclared: {}", chain(&e)))?
            .value;
        let bundles: Vec<String> = cascade
            .resolve(BUNDLES_KEY)
            .map_err(|e| format!("protected bundles undeclared: {}", chain(&e)))?
            .value;
        Self::declared(&paths, &bundles, homes)
    }

    /// `path` itself is guarded. Its descendants are "inside" it, which is a
    /// different question: [`Self::walk_skips`] answers that for walks.
    pub fn is_protected(&self, path: &Path) -> bool {
        self.roots.iter().any(|r| same_path(r, path)) || self.is_bundle(path)
    }

    fn is_bundle(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        self.bundle_suffixes.iter().any(|s| lower.ends_with(s))
    }

    /// The declared location `path` is, or lies inside.
    fn covering(&self, path: &Path) -> Option<PathBuf> {
        if let Some(root) = self.roots.iter().find(|r| under(path, r)) {
            return Some(root.clone());
        }
        let mut prefix = PathBuf::new();
        for part in path.components() {
            prefix.push(part);
            if self.is_bundle(&prefix) {
                return Some(prefix);
            }
        }
        None
    }

    /// Whether following the symlink at `link` would reach a declared
    /// location that `opened`, the folder being listed, is not itself inside
    /// (opening one is consent for what it holds). Each hop is read with
    /// readlink and judged on its path BEFORE anything there is looked up,
    /// so the answer never comes from touching what it guards; a step is
    /// judged by [`under`], so `~/PICTURES` counts as `~/Pictures` without
    /// asking the volume. A chain too long, or a link that cannot be read,
    /// counts as reaching one.
    pub fn link_reaches_protected(&self, link: &Path, opened: &Path) -> bool {
        // The listed folder was already read, so resolving it touches nothing
        // new; a `..` hop must leave from where the kernel would, not from
        // the spelling it was reached by.
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let opened = real(opened);
        let guarded = |p: &Path| self.covering(p).is_some_and(|c| !under(&opened, &c));
        let (Some(parent), Some(name)) = (link.parent(), link.file_name()) else {
            return false;
        };
        let mut resolved = real(parent);
        // One component each, last to resolve first.
        let mut pending: Vec<PathBuf> = vec![PathBuf::from(name)];
        let mut hops = 0;
        while let Some(part) = pending.pop() {
            match part.components().next() {
                Some(Component::Prefix(_)) => resolved = part,
                Some(Component::RootDir) => {
                    let prefix: PathBuf = resolved
                        .components()
                        .take_while(|c| matches!(c, Component::Prefix(_)))
                        .collect();
                    resolved = prefix.join(part);
                }
                Some(Component::ParentDir) => {
                    resolved.pop();
                }
                Some(Component::Normal(step)) => {
                    let next = resolved.join(step);
                    if guarded(&next) {
                        return true;
                    }
                    match std::fs::symlink_metadata(&next) {
                        Ok(meta) if meta.file_type().is_symlink() => {
                            hops += 1;
                            if hops > MAX_LINK_HOPS {
                                return true;
                            }
                            let Ok(target) = std::fs::read_link(&next) else {
                                return true;
                            };
                            let parts: Vec<PathBuf> = target
                                .components()
                                .map(|c| PathBuf::from(c.as_os_str()))
                                .collect();
                            pending.extend(parts.into_iter().rev());
                        }
                        _ => resolved = next,
                    }
                }
                Some(Component::CurDir) | None => {}
            }
        }
        false
    }

    /// A walk rooted at `walk_root` must not enter `entry`. The root itself
    /// is never skipped: opening a protected folder directly is consent.
    pub fn walk_skips(&self, walk_root: &Path, entry: &Path) -> bool {
        !same_path(entry, walk_root) && self.is_protected(entry)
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
        let set = ProtectedSet::declared(&strings(&["~/Pictures", "/Volumes/x"]), &[], &[home()])
            .unwrap();
        assert!(set.is_protected(&home().join("Pictures")));
        assert!(set.is_protected(Path::new("/Volumes/x")));
        assert!(!set.is_protected(&home().join("code")));
    }

    /// Judged on the path's text alone: none of these paths exists.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_name_in_any_case_is_the_declared_folder() {
        let set = ProtectedSet::declared(
            &strings(&["~/Pictures", "~/Library/Mobile Documents"]),
            &[],
            &[home()],
        )
        .unwrap();
        assert!(set.is_protected(Path::new("/users/SOMEONE/pictures")));
        assert!(set.is_protected(Path::new("/Users/someone/LIBRARY/mobile DOCUMENTS")));
        assert!(set.walk_skips(&home(), Path::new("/Users/someone/PICTURES")));
        assert!(set
            .covering(Path::new("/Users/someone/pictures/inner"))
            .is_some());
        // Opening it by another spelling is still opening it.
        assert!(!set.walk_skips(
            Path::new("/Users/someone/PICTURES"),
            &home().join("Pictures")
        ));
        for other in ["Pictures2", "Picture", "Pictures/inner", "Library"] {
            let path = home().join(other);
            assert!(!set.is_protected(&path), "{}", path.display());
        }
        assert!(set.covering(&home().join("Library/Mobile")).is_none());
    }

    /// Pairs Unicode's simple case folding joins, including the ones a plain
    /// lowercase misses (final sigma, long s, the Kelvin and Ohm signs).
    #[test]
    fn folding_joins_what_simple_case_folding_joins() {
        let joined = [
            ('P', 'p'),
            ('\u{212A}', 'k'),
            ('\u{3A3}', '\u{3C3}'),
            ('\u{3C2}', '\u{3C3}'),
            ('\u{17F}', 's'),
            ('\u{1E9E}', '\u{DF}'),
            ('\u{2126}', '\u{3C9}'),
            ('\u{212B}', '\u{E5}'),
            ('\u{3F4}', '\u{3B8}'),
            ('\u{13A0}', '\u{AB70}'),
            ('\u{1F88}', '\u{1F80}'),
            ('\u{1C4}', '\u{1C5}'),
        ];
        for (a, b) in joined {
            assert_eq!(fold(a), fold(b), "{a} and {b} are not joined");
        }
        for (a, b) in [('a', 'b'), ('\u{DF}', 's'), ('\u{E9}', 'e')] {
            assert_ne!(fold(a), fold(b), "{a} and {b} are joined");
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_name_in_another_case_is_another_folder() {
        let set = ProtectedSet::declared(&strings(&["~/Pictures"]), &[], &[home()]).unwrap();
        assert!(!set.is_protected(&home().join("pictures")));
        assert!(set.covering(&home().join("PICTURES/inner")).is_none());
    }

    #[test]
    fn relative_entry_is_refused() {
        let err = ProtectedSet::declared(&strings(&["Pictures"]), &[], &[home()]).unwrap_err();
        assert!(err.contains("Pictures"), "{err}");
    }

    #[test]
    fn tilde_without_home_is_refused() {
        assert!(ProtectedSet::declared(&strings(&["~/Music"]), &[], &[]).is_err());
    }

    #[test]
    fn tilde_entries_guard_every_home() {
        let lane = PathBuf::from("/Volumes/scratch/lane-home");
        let set =
            ProtectedSet::declared(&strings(&["~/Desktop"]), &[], &[lane.clone(), home()]).unwrap();
        assert!(set.is_protected(&lane.join("Desktop")));
        assert!(set.is_protected(&home().join("Desktop")));
    }

    #[test]
    fn the_account_home_is_guarded_beside_a_different_home() {
        let lane = PathBuf::from("/Volumes/scratch/lane-home");
        assert_eq!(
            home_list(Some(lane.clone()), Some(home())),
            [lane.clone(), home()]
        );
        assert_eq!(home_list(Some(home()), Some(home())), [home()]);
        assert_eq!(home_list(None, Some(home())), [home()]);
    }

    /// Read from the account database, never from `$HOME`: so a process
    /// started with a lane's HOME still names the account's own.
    #[cfg(unix)]
    #[test]
    fn the_account_home_comes_from_the_account_database() {
        let account = account_home().expect("the account database names a home");
        assert!(account.is_absolute(), "{}", account.display());
        let homes = homes();
        assert!(homes.contains(&account), "{homes:?}");
        if let Some(env) = dirs::home_dir() {
            assert!(homes.contains(&env), "{homes:?}");
        }
    }

    #[test]
    fn undotted_bundle_suffix_is_refused() {
        assert!(ProtectedSet::declared(&[], &strings(&["photoslibrary"]), &[]).is_err());
    }

    #[test]
    fn bundle_suffix_matches_anywhere_case_insensitively() {
        let set = ProtectedSet::declared(&[], &strings(&[".photoslibrary"]), &[]).unwrap();
        assert!(set.is_protected(Path::new("/a/b/Photos Library.PhotosLibrary")));
        assert!(!set.is_protected(Path::new("/a/b/photoslibrary.txt.bak")));
    }

    #[test]
    fn walk_root_itself_is_never_skipped() {
        let set = ProtectedSet::declared(&strings(&["~/Pictures"]), &[], &[home()]).unwrap();
        let pics = home().join("Pictures");
        assert!(!set.walk_skips(&pics, &pics));
        assert!(set.walk_skips(&home(), &pics));
    }

    #[test]
    fn missing_declaration_fails_loud() {
        let cascade = Cascade::new();
        let err = ProtectedSet::from_cascade(&cascade, &[home()]).unwrap_err();
        assert!(err.contains(PATHS_KEY), "{err}");
    }

    #[test]
    fn seed_resolves_and_file_or_env_overrides_it() {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(SEED).unwrap());
        let seeded = ProtectedSet::from_cascade(&cascade, &[home()]).unwrap();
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
        let overridden = ProtectedSet::from_cascade(&cascade, &[home()]).unwrap();
        assert!(overridden.is_protected(&home().join("Only")));
        assert!(!overridden.is_protected(&home().join("Pictures")));
    }
}
