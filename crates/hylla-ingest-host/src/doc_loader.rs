//! The PDF loader an ingest binds, from the `doc` and `doc.pdf_gate`
//! declarations, so every host binds pdfium the same way.

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::Cascade;
use hylla_doc::PdfiumDocLoader;

/// Why the declared PDF loader could not be bound.
#[derive(Debug, thiserror::Error)]
pub enum DocLoaderError {
    /// The `doc.pdfium_lib_path` declaration could not be read.
    #[error("the declared pdfium library path could not be read")]
    LibPath(#[source] hylla_config::ConfigError),
    /// The `doc.pdf_gate` declaration could not be read.
    #[error("the declared PDF gate caps could not be read")]
    GateCaps(#[source] hylla_config::ConfigError),
    /// A declared cap does not fit this machine's word size.
    #[error("the declared PDF gate caps could not be used")]
    Caps(#[source] hylla_doc::PdfGateCapsError),
    /// The declared library path holds no library pdfium can bind.
    #[error("the pdfium library declared at {lib_path} could not be bound")]
    Bind {
        /// The path as declared.
        lib_path: String,
        /// Why the bind failed.
        #[source]
        source: hylla_doc::DocLoadError,
    },
}

/// The PDF loader `cascade` declares, or `None` when no library path is
/// declared.
///
/// An unset path means no PDF support. A declared path that does not bind is
/// an error, never a fall-back to no loader: the user asked for PDF support.
///
/// # Errors
/// The path or the gate caps could not be read, or the library did not bind.
pub fn resolve_doc_loader(cascade: &Cascade) -> Result<Option<PdfiumDocLoader>, DocLoaderError> {
    let Some(lib_path) =
        hylla_config::resolve_pdfium_lib_path(cascade).map_err(DocLoaderError::LibPath)?
    else {
        return Ok(None);
    };
    bind_doc_loader(&lib_path.value, cascade).map(Some)
}

/// Binds pdfium at the declared `lib_path` under the `doc.pdf_gate` caps
/// `gate` declares.
///
/// # Errors
/// The gate caps could not be read, or the library did not bind.
pub fn bind_doc_loader(lib_path: &str, gate: &Cascade) -> Result<PdfiumDocLoader, DocLoaderError> {
    let declared = hylla_config::resolve_pdf_gate_caps(gate).map_err(DocLoaderError::GateCaps)?;
    let caps = hylla_doc::PdfGateCaps::from_declared(&declared).map_err(DocLoaderError::Caps)?;
    PdfiumDocLoader::bind_at(&pdfium_lib_dir(lib_path), caps).map_err(|source| {
        DocLoaderError::Bind {
            lib_path: lib_path.to_owned(),
            source,
        }
    })
}

/// The directory that holds the pdfium library `configured` names.
///
/// [`PdfiumDocLoader::bind_at`] wants the directory, but users often declare
/// the full path of the library file itself. An existing file resolves to its
/// parent; any other path is taken as the directory.
#[must_use]
pub fn pdfium_lib_dir(configured: &str) -> Utf8PathBuf {
    let path = Utf8Path::new(configured);
    if path.is_file() {
        path.parent()
            .map(Utf8Path::to_owned)
            .unwrap_or_else(|| path.to_owned())
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// The shipped gate defaults under the given environment pairs.
    fn cascade(pairs: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::PDF_GATE_DEFAULTS_TOML)
                .expect("shipped gate defaults"),
        );
        cascade.push(hylla_config::Layer::from_pairs(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        cascade
    }

    /// A library file resolves to its folder; a folder or a missing path is
    /// taken as the folder.
    #[test]
    fn the_library_folder_is_found_from_a_file_or_a_folder() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let manifest = format!("{manifest_dir}/Cargo.toml");
        let missing = "/nonexistent/hylla-ingest-host/pdfium";
        let cases = [
            ("an existing file", manifest.as_str(), manifest_dir),
            ("an existing folder", manifest_dir, manifest_dir),
            ("a missing path", missing, missing),
        ];
        for (case, configured, expected) in cases {
            assert_eq!(
                pdfium_lib_dir(configured),
                Utf8PathBuf::from(expected),
                "{case}"
            );
        }
    }

    /// No declared library path means no loader, and no gate cap is read.
    #[test]
    fn no_library_path_binds_no_loader() {
        let declared = cascade(&[("HYLLA_DOC__PDF_GATE__MAX_FILE_BYTES", "not-a-number")]);
        assert!(
            resolve_doc_loader(&declared)
                .expect("no path, no read")
                .is_none()
        );
    }

    /// A declared path that holds no library is refused by bind, naming the
    /// declared path, never skipped.
    #[test]
    fn a_path_that_does_not_bind_is_refused_with_the_declared_path() {
        let missing = "/nonexistent/hylla-ingest-host/pdfium";
        let declared = cascade(&[("HYLLA_DOC__PDFIUM_LIB_PATH", missing)]);
        let Err(err) = resolve_doc_loader(&declared) else {
            panic!("a declared path that does not bind is refused");
        };
        match err {
            DocLoaderError::Bind { lib_path, .. } => assert_eq!(lib_path, missing),
            other => panic!("expected a bind refusal, got {other:?}"),
        }
    }

    /// A blank library path is refused by its key, as a path read error.
    #[test]
    fn a_blank_library_path_is_a_path_read_error() {
        let declared = cascade(&[("HYLLA_DOC__PDFIUM_LIB_PATH", " ")]);
        let Err(err) = resolve_doc_loader(&declared) else {
            panic!("a blank path is refused");
        };
        assert!(
            matches!(&err, DocLoaderError::LibPath(hylla_config::ConfigError::EmptyPathValue { key })
                if key == hylla_config::PDFIUM_LIB_PATH_KEY),
            "{err:?}"
        );
    }
}
