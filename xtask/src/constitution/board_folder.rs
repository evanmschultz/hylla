//! Captured MCP bodies are trial inputs, never a live board or installation authority.

use super::board_pipeline::{BoardRead, Card, Entry, PipelineError};
use super::board_source;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const LIMITATION: &str = "Folder input checks captured bytes only. Live drift and revocation are not detected. Recollect and check through the authorized session MCP before any live action. A named orch approval is still required for installation.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    source_set: CapturedCard,
    selected_content: Vec<CapturedCard>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapturedCard {
    card_key: String,
    node_id: String,
    version: String,
    title: String,
    column: String,
    archived: bool,
    body_file: PathBuf,
    body_sha256: String,
}

pub struct FolderBoard {
    root: PathBuf,
    manifest_file: PathBuf,
    manifest_bytes: Vec<u8>,
    cards: BTreeMap<String, CapturedCard>,
}

fn read_file(root: &Path, relative: &Path) -> Result<Vec<u8>, PipelineError> {
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(PipelineError::Read("unsafe input path".into()));
    }
    let mut path = root.to_path_buf();
    for component in relative.components() {
        path.push(component);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|e| PipelineError::Read(format!("{}: {e}", path.display())))?;
        if metadata.file_type().is_symlink() {
            return Err(PipelineError::Read("symlink input refused".into()));
        }
    }
    if !path.is_file()
        || !fs::canonicalize(&path)
            .map_err(|e| PipelineError::Read(e.to_string()))?
            .starts_with(root)
    {
        return Err(PipelineError::Read("input is not a contained file".into()));
    }
    fs::read(path).map_err(|e| PipelineError::Read(e.to_string()))
}

impl FolderBoard {
    pub fn open(folder: &Path, source_key: &str) -> Result<Self, PipelineError> {
        Self::open_with_manifest(folder, source_key, "manifest.json")
    }

    pub fn open_with_manifest(
        folder: &Path,
        source_key: &str,
        manifest_filename: &str,
    ) -> Result<Self, PipelineError> {
        let manifest_file = Path::new(manifest_filename);
        if manifest_filename.is_empty()
            || manifest_file.file_name() != Some(manifest_file.as_os_str())
            || !matches!(
                manifest_file.components().next(),
                Some(Component::Normal(_))
            )
        {
            return Err(PipelineError::Read(
                "manifest must be a single filename".into(),
            ));
        }
        let root = fs::canonicalize(folder).map_err(|e| PipelineError::Read(e.to_string()))?;
        // Canonical absolute input avoids accepting symlinked ancestors as a different capture.
        if folder != root || !root.is_dir() {
            return Err(PipelineError::Read(
                "input folder must be canonical and absolute".into(),
            ));
        }
        let manifest_bytes = read_file(&root, manifest_file)?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|e| PipelineError::Read(e.to_string()))?;
        if manifest.schema_version != 1 || manifest.source_set.card_key != source_key {
            return Err(PipelineError::Identity("folder source set".into()));
        }
        let mut cards = BTreeMap::new();
        let mut paths = BTreeSet::from([manifest_file.to_path_buf()]);
        for card in std::iter::once(manifest.source_set).chain(manifest.selected_content) {
            if card.card_key.trim().is_empty()
                || card.node_id != format!("hylla.work@main/card/{}", card.card_key)
                || card.version.trim().is_empty()
                || card.column != "role_constitutions"
                || card.archived
                || !paths.insert(card.body_file.clone())
                || cards.contains_key(&card.card_key)
            {
                return Err(PipelineError::Identity(card.card_key));
            }
            cards.insert(card.card_key.clone(), card);
        }
        let mut board = Self {
            root,
            manifest_file: manifest_file.to_path_buf(),
            manifest_bytes,
            cards,
        };
        let source = board.card(source_key)?;
        let selection = board_source::parse_source_set(&source.body)
            .map_err(|e| PipelineError::Source(format!("{e:?}")))?;
        let expected: BTreeSet<_> = std::iter::once(source_key.to_owned())
            .chain(selection.selected_content_keys)
            .collect();
        if expected.len() != board.cards.len()
            || expected.iter().any(|k| !board.cards.contains_key(k))
        {
            return Err(PipelineError::Membership(
                "folder selected membership".into(),
            ));
        }
        for key in expected {
            board.card(&key)?;
        }
        Ok(board)
    }
}

impl BoardRead for FolderBoard {
    fn card(&mut self, key: &str) -> Result<Card, PipelineError> {
        if read_file(&self.root, &self.manifest_file)? != self.manifest_bytes {
            return Err(PipelineError::Drift("capture manifest".into()));
        }
        let captured = self
            .cards
            .get(key)
            .ok_or_else(|| PipelineError::Membership(key.into()))?;
        let bytes = read_file(&self.root, &captured.body_file)?;
        if board_source::body_sha256(&bytes) != captured.body_sha256 {
            return Err(PipelineError::Drift(format!("body hash: {key}")));
        }
        let body = String::from_utf8(bytes).map_err(|e| PipelineError::Read(e.to_string()))?;
        Ok(Card {
            card_id: captured.card_key.clone(),
            node_id: captured.node_id.clone(),
            version: captured.version.clone(),
            title: captured.title.clone(),
            column: captured.column.clone(),
            archived: captured.archived,
            body,
        })
    }

    fn entry(&mut self, _: &str) -> Result<Entry, PipelineError> {
        Err(PipelineError::Approval(
            "folder proposals cannot establish live approval".into(),
        ))
    }
}
