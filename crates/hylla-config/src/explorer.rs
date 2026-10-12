//! Which folders the desktop file explorer treats as opaque: locations the OS
//! guards behind a privacy prompt, so a listing inside one raises a prompt the
//! user never asked for.
//!
//! The set is a shipped definition per operating system, changed through the
//! `explorer` row. Only the shapes of the entries are checked here; expanding
//! `~` against the account's home is the host's, since only it knows the home.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Cascade key for the guarded folders: absolute, or `~`/`~/`-relative.
pub const PROTECTED_PATHS_KEY: &str = "explorer.protected_paths";
/// Cascade key for the guarded bundle name suffixes, each dot-prefixed.
pub const PROTECTED_BUNDLES_KEY: &str = "explorer.protected_bundle_suffixes";

/// The macOS folders and bundles behind a privacy (TCC) prompt.
#[cfg(target_os = "macos")]
pub const EXPLORER_DEFAULTS_TOML: &str = r#"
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

/// Declared empty, not absent: other systems raise no folder-access prompt.
#[cfg(not(target_os = "macos"))]
pub const EXPLORER_DEFAULTS_TOML: &str = r#"
[explorer]
protected_paths = []
protected_bundle_suffixes = []
"#;

/// The resolved guard lists, each with the layer that declared it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerProtection {
    /// Guarded folders, as declared.
    pub paths: Resolved<Vec<String>>,
    /// Guarded bundle suffixes, as declared.
    pub bundle_suffixes: Resolved<Vec<String>>,
}

/// Resolves both guard lists, refusing an entry no path or name can match.
///
/// Both keys are required: an absent declaration is refused, never read as
/// "nothing protected".
///
/// # Errors
/// [`ConfigError::MissingKey`] for an undeclared list;
/// [`ConfigError::UnmatchableListEntry`] naming a relative path or a suffix
/// that is not dot-prefixed.
pub fn resolve_explorer_protection(cascade: &Cascade) -> Result<ExplorerProtection, ConfigError> {
    let paths: Resolved<Vec<String>> = cascade.resolve(PROTECTED_PATHS_KEY)?;
    for raw in &paths.value {
        let anchored =
            raw == "~" || raw.starts_with("~/") || std::path::Path::new(raw).is_absolute();
        if !anchored {
            return Err(ConfigError::UnmatchableListEntry {
                key: PROTECTED_PATHS_KEY.to_owned(),
                entry: raw.clone(),
                reason: "neither absolute nor ~/-relative",
            });
        }
    }
    let bundle_suffixes: Resolved<Vec<String>> = cascade.resolve(PROTECTED_BUNDLES_KEY)?;
    for raw in &bundle_suffixes.value {
        if !raw.starts_with('.') || raw.len() < 2 {
            return Err(ConfigError::UnmatchableListEntry {
                key: PROTECTED_BUNDLES_KEY.to_owned(),
                entry: raw.clone(),
                reason: "not a dot-prefixed name suffix",
            });
        }
    }
    Ok(ExplorerProtection {
        paths,
        bundle_suffixes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;

    fn over(defs: &[&str]) -> Cascade {
        let mut c = Cascade::new();
        for d in defs {
            c.push(Layer::defaults(d).expect("valid toml"));
        }
        c
    }

    #[test]
    fn the_definition_resolves() {
        let got = resolve_explorer_protection(&over(&[EXPLORER_DEFAULTS_TOML])).expect("ships");
        #[cfg(target_os = "macos")]
        assert!(got.paths.value.iter().any(|p| p == "~/Documents"));
        #[cfg(not(target_os = "macos"))]
        assert!(got.paths.value.is_empty());
    }

    #[test]
    fn an_absent_list_is_refused_never_read_as_nothing_protected() {
        assert!(matches!(
            resolve_explorer_protection(&Cascade::new()),
            Err(ConfigError::MissingKey(k)) if k == PROTECTED_PATHS_KEY
        ));
    }

    #[test]
    fn an_entry_nothing_can_match_is_refused_by_name() {
        let relative = over(&[
            EXPLORER_DEFAULTS_TOML,
            "[explorer]\nprotected_paths = [\"Pictures\"]\n",
        ]);
        assert!(matches!(
            resolve_explorer_protection(&relative),
            Err(ConfigError::UnmatchableListEntry { key, .. }) if key == PROTECTED_PATHS_KEY
        ));
        let bare = over(&[
            EXPLORER_DEFAULTS_TOML,
            "[explorer]\nprotected_bundle_suffixes = [\"photoslibrary\"]\n",
        ]);
        assert!(matches!(
            resolve_explorer_protection(&bare),
            Err(ConfigError::UnmatchableListEntry { key, .. }) if key == PROTECTED_BUNDLES_KEY
        ));
        // Control: the same lists, well formed, resolve.
        resolve_explorer_protection(&over(&[
            EXPLORER_DEFAULTS_TOML,
            "[explorer]\nprotected_paths = [\"~/Only\", \"/abs\"]\nprotected_bundle_suffixes = [\".x\"]\n",
        ]))
        .expect("well formed");
    }
}
