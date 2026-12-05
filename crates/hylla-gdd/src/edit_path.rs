//! Where a GDD edit's file is on disk, every link followed.
//!
//! bage locks, logs and writes the path it is handed. Handed a link, it writes a
//! temp file and renames it over the link: the link becomes a plain file and the
//! file it named keeps its old text. So an edit hands bage the resolved path, and
//! a link that leads out of the artifact's checkout is refused before anything is
//! written.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

/// Why an edit's path could not be resolved to a file it may write.
#[derive(Debug, Error)]
pub enum EditPathError {
    /// The path or the checkout could not be resolved: a missing file, an
    /// unreadable folder, or a resolved path that is not UTF-8. Never passed
    /// over on the raw path.
    #[error("cannot resolve {path:?}: {source}")]
    Io {
        /// The path that could not be resolved.
        path: Utf8PathBuf,
        /// The underlying IO failure.
        #[source]
        source: io::Error,
    },
    /// The path resolves, through a link, to a file outside the checkout.
    #[error("{path:?} resolves to {resolved}, outside the checkout {checkout}")]
    OutsideCheckout {
        /// The path as given.
        path: Utf8PathBuf,
        /// Where it resolves.
        resolved: Utf8PathBuf,
        /// The checkout, resolved.
        checkout: Utf8PathBuf,
    },
}

/// Resolves `path`, an absolute path to an existing file, through every link in
/// it, and answers the real file's path.
///
/// With a `checkout`, the resolved file must sit under the resolved checkout:
/// a link that leaves it is [`EditPathError::OutsideCheckout`]. Two spellings
/// of one file resolve to one string, so bage's per-file lock and its log name
/// one file.
pub fn resolve_edit_path(
    path: &Utf8Path,
    checkout: Option<&Utf8Path>,
) -> Result<Utf8PathBuf, EditPathError> {
    let resolved = canonical(path)?;
    if let Some(checkout) = checkout {
        let checkout = canonical(checkout)?;
        if !resolved.starts_with(&checkout) {
            return Err(EditPathError::OutsideCheckout {
                path: path.to_owned(),
                resolved,
                checkout,
            });
        }
    }
    Ok(resolved)
}

/// `path` with every link and `..` resolved on disk; a missing file is an error.
fn canonical(path: &Utf8Path) -> Result<Utf8PathBuf, EditPathError> {
    path.canonicalize_utf8()
        .map_err(|source| EditPathError::Io {
            path: path.to_owned(),
            source,
        })
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    enum Expect {
        /// Resolves to this file, under the second folder's real path when
        /// `outside` is true.
        Resolves(&'static str, bool),
        Outside,
        Missing,
    }

    fn real(dir: &tempfile::TempDir) -> Utf8PathBuf {
        Utf8Path::from_path(dir.path())
            .expect("utf8 temp dir")
            .canonicalize_utf8()
            .expect("canonical temp dir")
    }

    /// Each case names a path under a checkout, or none, and what it resolves to.
    /// The temp folders sit under macOS's linked `/var`, so every case also
    /// passes through a link above the checkout.
    #[test]
    fn resolve_edit_path_follows_links_and_refuses_one_that_leaves_the_checkout() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let (r, o) = (real(&root), real(&other));
        std::fs::write(r.join("real.go"), "a").unwrap();
        std::fs::write(r.join("x.go"), "decoy").unwrap();
        std::fs::create_dir(o.join("inner")).unwrap();
        std::fs::write(o.join("victim.go"), "v").unwrap();
        std::fs::write(o.join("x.go"), "v").unwrap();
        symlink(r.join("real.go"), r.join("link.go")).unwrap();
        symlink(o.join("victim.go"), r.join("out.go")).unwrap();
        symlink(&o, r.join("out")).unwrap();
        symlink(o.join("inner"), r.join("in")).unwrap();
        symlink(r.join("link.go"), r.join("chain.go")).unwrap();
        symlink(r.join("out.go"), r.join("chain_out.go")).unwrap();
        // A checkout reached through a link of its own still holds its files.
        let via = tempfile::tempdir().unwrap();
        symlink(root.path(), via.path().join("checkout")).unwrap();
        let via_root = Utf8Path::from_path(via.path()).unwrap().join("checkout");

        let root_path = Utf8Path::from_path(root.path()).unwrap();
        let cases: [(&str, Utf8PathBuf, Option<&Utf8Path>, Expect); 11] = [
            (
                "a plain file",
                root_path.join("real.go"),
                Some(root_path),
                Expect::Resolves("real.go", false),
            ),
            (
                "a link to a file inside",
                root_path.join("link.go"),
                Some(root_path),
                Expect::Resolves("real.go", false),
            ),
            (
                "a chain of links inside",
                root_path.join("chain.go"),
                Some(root_path),
                Expect::Resolves("real.go", false),
            ),
            (
                "a link to a file outside",
                root_path.join("out.go"),
                Some(root_path),
                Expect::Outside,
            ),
            (
                "a chain that ends outside",
                root_path.join("chain_out.go"),
                Some(root_path),
                Expect::Outside,
            ),
            (
                "a link to a folder outside",
                root_path.join("out/victim.go"),
                Some(root_path),
                Expect::Outside,
            ),
            // Read as text, `in/../x.go` is the checkout's own `x.go`; on disk it is outside.
            (
                "'..' after a link",
                root_path.join("in/../x.go"),
                Some(root_path),
                Expect::Outside,
            ),
            (
                "a checkout reached through a link",
                via_root.join("link.go"),
                Some(&via_root),
                Expect::Resolves("real.go", false),
            ),
            (
                "no checkout: a link to a file outside",
                root_path.join("out.go"),
                None,
                Expect::Resolves("victim.go", true),
            ),
            (
                "a missing file",
                root_path.join("gone.go"),
                Some(root_path),
                Expect::Missing,
            ),
            (
                "a missing file, no checkout",
                root_path.join("gone.go"),
                None,
                Expect::Missing,
            ),
        ];
        for (case, path, checkout, expect) in cases {
            let got = resolve_edit_path(&path, checkout);
            match (expect, got) {
                (Expect::Resolves(file, outside), Ok(resolved)) => {
                    let want = if outside { o.join(file) } else { r.join(file) };
                    assert_eq!(resolved, want, "{case}");
                }
                (
                    Expect::Outside,
                    Err(EditPathError::OutsideCheckout {
                        path: named,
                        resolved,
                        checkout,
                    }),
                ) => {
                    assert_eq!(named, path, "{case}: names the path as given");
                    assert!(
                        resolved.starts_with(&o),
                        "{case}: names the target {resolved}"
                    );
                    assert_eq!(checkout, r, "{case}: names the resolved checkout");
                }
                (Expect::Missing, Err(EditPathError::Io { source, .. })) => {
                    assert_eq!(source.kind(), io::ErrorKind::NotFound, "{case}");
                }
                (_, got) => panic!("{case}: unexpected {got:?}"),
            }
        }
    }

    /// Two spellings of one file resolve to one string: bage keys its per-file
    /// lock and its log on that string.
    #[test]
    fn resolve_edit_path_gives_one_string_for_two_spellings_of_one_file() {
        let root = tempfile::tempdir().unwrap();
        let r = real(&root);
        std::fs::write(r.join("real.go"), "a").unwrap();
        symlink(r.join("real.go"), r.join("link.go")).unwrap();
        let root_path = Utf8Path::from_path(root.path()).unwrap();
        let by_link = resolve_edit_path(&root_path.join("link.go"), Some(root_path)).unwrap();
        let by_name = resolve_edit_path(&root_path.join("real.go"), Some(root_path)).unwrap();
        assert_eq!(by_link.as_str(), by_name.as_str());
    }
}
