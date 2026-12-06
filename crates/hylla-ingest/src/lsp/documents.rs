//! The text of every file a language server pass reads, read once per ingest.
//!
//! A server is sent each document's text and answers in lines and UTF-16
//! characters, so every pass converts positions both ways, many per file. Each
//! file is read once and indexed once ([`bage::lsp::TextIndex`]), and every
//! pass of the ingest shares that copy: a conversion is a binary search, never
//! a walk of the text from its start.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use bage::lsp::{LspError, TextIndex};
use camino::{Utf8Path, Utf8PathBuf};

use crate::lsp::symbols::{SymbolError, read_text};
use crate::source::SourceTree;

/// One file's text and its position index.
#[derive(Debug)]
pub(crate) struct Document {
    text: String,
    index: TextIndex,
}

impl Document {
    pub(crate) fn new(text: String) -> Self {
        Self {
            index: TextIndex::new(text.as_bytes()),
            text,
        }
    }

    /// The authoritative text a server is sent for the document.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Zero-based line and UTF-16 character of `byte`. A byte past the end
    /// is placed at the end.
    ///
    /// # Errors
    /// [`LspError::MalformedUtf8`] when the line holding `byte` is not UTF-8
    /// text.
    pub(crate) fn position_at(&self, byte: usize) -> Result<(u32, u32), LspError> {
        self.index.position_at(byte)
    }

    /// The byte a server's zero-based line and UTF-16 character name. A line
    /// past the last is the end of the text, and a character past its line is
    /// the end of that line.
    ///
    /// # Errors
    /// [`LspError::MalformedUtf8`] when the named line is not UTF-8 text.
    pub(crate) fn byte_offset(&self, line: u32, character: u32) -> Result<usize, LspError> {
        self.index.byte_offset(line, character)
    }
}

/// Every document the server passes of one ingest have read, keyed by
/// root-relative path, read from the same tree the build read.
pub struct Documents {
    source: Arc<SourceTree>,
    held: Mutex<HashMap<Utf8PathBuf, Arc<Document>>>,
}

impl Documents {
    /// No document read yet; each is read from `source` when first asked for.
    #[must_use]
    pub fn new(source: Arc<SourceTree>) -> Self {
        Self {
            source,
            held: Mutex::new(HashMap::new()),
        }
    }

    /// The document at root-relative `path`.
    ///
    /// # Errors
    /// [`SymbolError::Read`] when the file cannot be read as UTF-8 text.
    pub(crate) fn get(&self, path: &Utf8Path) -> Result<Arc<Document>, SymbolError> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(document) = held.get(path) {
            return Ok(Arc::clone(document));
        }
        let document = Arc::new(Document::new(read_text(&self.source, path)?));
        held.insert(path.to_owned(), Arc::clone(&document));
        Ok(document)
    }
}

#[cfg(test)]
mod tests {
    use bage::lsp::LspError;
    use camino::Utf8PathBuf;

    use super::Document;
    use crate::lsp::bodies::DeclaredBodyError;
    use crate::lsp::calls::CallEdgeError;
    use crate::lsp::implements::ImplementsEdgeError;
    use crate::lsp::imports::ImportEdgeError;
    use crate::lsp::re_exports::ReExportError;

    /// A position past the end of the text is no error: the line past the
    /// last, and a character past its line, clamp to the end of the text and
    /// of the line.
    #[test]
    fn a_position_past_the_end_clamps_to_it() {
        let document = Document::new("ab\ncd".to_owned());
        let cases = [
            ("a line past the last", 9, 0, 5),
            ("a character past its line", 0, 9, 2),
            ("a character past the last line", 1, 9, 5),
        ];
        for (case, line, character, want) in cases {
            assert_eq!(
                document.byte_offset(line, character).ok(),
                Some(want),
                "{case}"
            );
        }
        let cases = [
            ("the end itself", 5, (1, 2)),
            ("a byte past the end", 99, (1, 2)),
        ];
        for (case, byte, want) in cases {
            assert_eq!(document.position_at(byte).ok(), Some(want), "{case}");
        }
    }

    /// Every pass's `Position` error names the one cause bage refuses a
    /// position for, a line that is not UTF-8 text, and never a place outside
    /// the file, which bage clamps.
    #[test]
    fn a_position_error_names_text_that_is_not_utf8() {
        let language = || "rust".to_owned();
        let path = || Utf8PathBuf::from("src/lib.rs");
        let cause = || LspError::MalformedUtf8(7).to_string();
        let cases = [
            (
                "bodies",
                DeclaredBodyError::Position {
                    language: language(),
                    path: path(),
                    line: 3,
                    character: 1,
                    cause: cause(),
                }
                .to_string(),
            ),
            (
                "calls",
                CallEdgeError::Position {
                    language: language(),
                    path: path(),
                    line: 3,
                    character: 1,
                    cause: cause(),
                }
                .to_string(),
            ),
            (
                "implements",
                ImplementsEdgeError::Position {
                    language: language(),
                    path: path(),
                    line: 3,
                    character: 1,
                    cause: cause(),
                }
                .to_string(),
            ),
            (
                "imports",
                ImportEdgeError::Position {
                    language: language(),
                    path: path(),
                    line: 3,
                    character: 1,
                    cause: cause(),
                }
                .to_string(),
            ),
            (
                "re-exports",
                ReExportError::Position {
                    language: language(),
                    path: path(),
                    line: 3,
                    character: 1,
                    cause: cause(),
                }
                .to_string(),
            ),
        ];
        for (pass, message) in cases {
            assert!(
                message.contains("on a line that is not UTF-8 text"),
                "{pass}: {message}"
            );
            assert!(!message.contains("outside"), "{pass}: {message}");
        }
    }
}
