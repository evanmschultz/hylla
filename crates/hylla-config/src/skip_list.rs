//! The ingest skip list: what the structural walk never reads, as a
//! declaration resolved through the config cascade.
//!
//! Three literal lists, never globs: an exact file name, a directory name
//! matched at any depth, an extension matched case-insensitively. Each list
//! resolves on its own, so a `hylla.toml` that redeclares one keeps the shipped
//! value of the other two, and each carries the layer that set it.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// The shipped seed: tool state, vendored and generated trees, and binary
/// formats nothing in Hylla parses. Lockfiles are absent because they are
/// dependency data, read by the lockfile surface.
///
/// An operator overrides any list under `[ingest.skip]` in TOML; an empty list
/// is a valid declaration that skips nothing of that shape.
pub const SKIP_LIST_DEFAULTS_TOML: &str = "\
[ingest.skip]
filenames = [\".DS_Store\", \"Thumbs.db\"]
dirs = [\"node_modules\", \"vendor\", \"target\", \"dist\", \"build\", \".git\", \".cache\", \"__pycache__\", \"graphify-out\", \".hylla\"]
extensions = [\"exe\", \"dll\", \"so\", \"dylib\", \"a\", \"o\", \"class\", \"pyc\", \"zip\", \"tar\", \"gz\", \"7z\", \"rar\", \"png\", \"jpg\", \"jpeg\", \"gif\", \"ico\", \"bmp\"]
";

/// Cascade key for exact file names.
pub const SKIP_FILENAMES_KEY: &str = "ingest.skip.filenames";
/// Cascade key for directory names.
pub const SKIP_DIRS_KEY: &str = "ingest.skip.dirs";
/// Cascade key for extensions.
pub const SKIP_EXTENSIONS_KEY: &str = "ingest.skip.extensions";

/// The resolved skip list, each list with its provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct SkipListDeclaration {
    /// Exact file names.
    pub filenames: Resolved<Vec<String>>,
    /// Directory names, matched as any path component.
    pub dirs: Resolved<Vec<String>>,
    /// Extensions without the dot, matched case-insensitively.
    pub extensions: Resolved<Vec<String>>,
}

/// Resolve the skip list.
///
/// A missing list is [`ConfigError::MissingKey`]: a host that never layered
/// the shipped seed must not read as "skip nothing". A non-string or blank
/// entry is a typed error.
pub fn resolve_skip_list(cascade: &Cascade) -> Result<SkipListDeclaration, ConfigError> {
    Ok(SkipListDeclaration {
        filenames: resolve_list(cascade, SKIP_FILENAMES_KEY)?,
        dirs: resolve_list(cascade, SKIP_DIRS_KEY)?,
        extensions: resolve_list(cascade, SKIP_EXTENSIONS_KEY)?,
    })
}

fn resolve_list(cascade: &Cascade, key: &str) -> Result<Resolved<Vec<String>>, ConfigError> {
    let resolved: Resolved<Vec<String>> = cascade.resolve(key)?;
    if resolved
        .value
        .iter()
        .any(|literal| literal.trim().is_empty())
    {
        return Err(ConfigError::BlankListEntry {
            key: key.to_owned(),
        });
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn defaults() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(SKIP_LIST_DEFAULTS_TOML).expect("valid defaults toml"));
        c
    }

    #[test]
    fn shipped_seed_resolves_with_default_provenance_and_holds_no_lockfile() {
        let list = resolve_skip_list(&defaults()).expect("seed resolves");
        assert_eq!(list.filenames.provenance, Provenance::Default);
        for lockfile in [
            "Cargo.lock",
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "go.sum",
            "poetry.lock",
        ] {
            assert!(
                !list.filenames.value.iter().any(|f| f == lockfile),
                "{lockfile} is dependency data, not a skip"
            );
        }
        assert!(list.dirs.value.iter().any(|d| d == "node_modules"));
    }

    #[test]
    fn toml_overrides_one_list_and_keeps_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[ingest.skip]\ndirs = [\"out\"]\n").unwrap();
        let mut c = defaults();
        c.push(Layer::from_file(&path).unwrap());

        let list = resolve_skip_list(&c).unwrap();
        assert_eq!(list.dirs.value, vec!["out"]);
        assert!(matches!(list.dirs.provenance, Provenance::File(_)));
        assert_eq!(list.filenames.provenance, Provenance::Default);
    }

    #[test]
    fn an_empty_list_is_a_declaration_that_skips_nothing() {
        let mut c = defaults();
        c.push(Layer::defaults("[ingest.skip]\nextensions = []\n").unwrap());
        assert!(resolve_skip_list(&c).unwrap().extensions.value.is_empty());
    }

    #[test]
    fn absent_list_is_a_loud_missing_key() {
        let mut c = Cascade::new();
        c.push(Layer::defaults("[ingest.skip]\nfilenames = []\ndirs = []\n").unwrap());
        let err = resolve_skip_list(&c).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(key) if key == SKIP_EXTENSIONS_KEY),
            "{err:?}"
        );
    }

    #[test]
    fn a_blank_literal_is_refused() {
        let mut c = defaults();
        c.push(Layer::defaults("[ingest.skip]\ndirs = [\"\"]\n").unwrap());
        let err = resolve_skip_list(&c).unwrap_err();
        assert!(
            matches!(&err, ConfigError::BlankListEntry { key } if key == SKIP_DIRS_KEY),
            "{err:?}"
        );
    }
}
