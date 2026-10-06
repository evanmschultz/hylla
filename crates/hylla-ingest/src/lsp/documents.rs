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

    /// Zero-based line and UTF-16 character of `byte`.
    pub(crate) fn position_at(&self, byte: usize) -> Result<(u32, u32), LspError> {
        self.index.position_at(byte)
    }

    /// The byte a server's zero-based line and UTF-16 character name.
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
