//! [`folder_groups`]: where each of a set of code nodes sits on disk, and which
//! folders hold so many of those files that a view shows them as one chip.
//!
//! The graph has no folder node: a language that declares no container above
//! the file (Rust among them) hangs every file straight from the artifact. A
//! view that shows a crate or an artifact therefore meets every file at once,
//! and a folder of many files is drawn as one chip the user opens. The rule for
//! "many" is [`FOLDER_CHIP_THRESHOLD`], one constant every reader shares, so
//! the front end never parses an id to find a folder.
//!
//! The read is bounded by the ids the caller passes: it reads those rows at the
//! pin and nothing else, never a scope drain.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use futures::StreamExt;
use hylla_model::{NodeId, Scope, Snapshot};
use hylla_storage::Storage;

use crate::SearchError;

/// A folder holding more files than this, among the nodes asked about, is
/// shown as one chip.
pub const FOLDER_CHIP_THRESHOLD: usize = 24;

/// Where one node sits on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePlace {
    /// The node.
    pub id: NodeId,
    /// The repo-relative path of the file the node lives in.
    pub file_path: String,
    /// The folder of that file, repo-relative; empty for the repository root.
    pub folder: String,
}

/// One folder shown as a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderChip {
    /// The folder, repo-relative; empty for the repository root.
    pub folder: String,
    /// Distinct files in the folder among the nodes asked about. More than
    /// [`FOLDER_CHIP_THRESHOLD`], except in [`folder_level`], which makes a
    /// chip of every folder.
    pub files: usize,
    /// Every node asked about that sits in the folder, in the order asked.
    pub members: Vec<NodeId>,
}

/// The answer for one set of nodes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderGroups {
    /// Each node present at the pin that sits in a file, in the order asked.
    pub places: Vec<FilePlace>,
    /// The folders shown as chips, by folder.
    pub chips: Vec<FolderChip>,
    /// Nodes present at the pin that sit in no file (a container, an artifact,
    /// a page with no byte locator), in the order asked.
    pub unplaced: Vec<NodeId>,
    /// Nodes absent at the pin, in the order asked. Reported rather than
    /// refused, so a caller holding a stale id still gets the rest.
    pub missing: Vec<NodeId>,
}

/// Places each of `ids` in its file and folder within `scope` at `at`, and
/// groups the folders that hold more than [`FOLDER_CHIP_THRESHOLD`] files.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the node read.
pub async fn folder_groups(
    storage: &dyn Storage,
    scope: &Scope,
    at: Snapshot,
    ids: &[NodeId],
) -> Result<FolderGroups, SearchError> {
    let mut paths: HashMap<NodeId, Option<String>> = HashMap::new();
    let mut rows = storage.nodes_by_ids_at(scope, ids, at);
    while let Some(node) = rows.next().await {
        let node = node?;
        let path = node.core.locator.map(|l| l.file_path.into_string());
        paths.insert(node.core.id, path);
    }

    let mut groups = FolderGroups::default();
    let mut seen = BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            continue;
        }
        match paths.get(id) {
            None => groups.missing.push(id.clone()),
            Some(None) => groups.unplaced.push(id.clone()),
            Some(Some(path)) => groups.places.push(FilePlace {
                id: id.clone(),
                folder: folder_of(path).to_owned(),
                file_path: path.clone(),
            }),
        }
    }
    groups.chips = chips(&groups.places);
    Ok(groups)
}

/// The folders among `places` that hold more than [`FOLDER_CHIP_THRESHOLD`]
/// distinct files, by folder, each with its members in the order given.
#[must_use]
pub fn chips(places: &[FilePlace]) -> Vec<FolderChip> {
    grouped(places, FOLDER_CHIP_THRESHOLD)
}

/// The folders among `places` that hold more than `over` distinct files.
fn grouped(places: &[FilePlace], over: usize) -> Vec<FolderChip> {
    let mut by_folder: BTreeMap<&str, (BTreeSet<&str>, Vec<NodeId>)> = BTreeMap::new();
    for place in places {
        let (files, members) = by_folder.entry(place.folder.as_str()).or_default();
        files.insert(place.file_path.as_str());
        members.push(place.id.clone());
    }
    by_folder
        .into_iter()
        .filter(|(_, (files, _))| files.len() > over)
        .map(|(folder, (files, members))| FolderChip {
            folder: folder.to_owned(),
            files: files.len(),
            members,
        })
        .collect()
}

/// Every folder among `places` as one chip, whatever its file count, by
/// folder, each with its members in the order given: the view a board offers
/// when it could not read every child, so no folder's share is shown as all.
#[must_use]
pub fn folder_level(places: &[FilePlace]) -> Vec<FolderChip> {
    grouped(places, 0)
}

/// The folder part of a repo-relative path; empty for a file at the root.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/folder-fixture", "main").unwrap()
    }

    fn locator(file_path: &str) -> Locator {
        Locator {
            file_path: file_path.into(),
            start_byte: 0,
            end_byte: 1,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 1,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    fn node(segment: &str, kind: &str, locator: Option<Locator>) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact()).segment(segment).build(),
                scope: Scope::Artifact(artifact()),
                kind: kind.into(),
                name: segment.into(),
                locator,
                ..Default::default()
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        }
    }

    fn file(file_path: &str) -> Node {
        node(file_path, "file.Source", Some(locator(file_path)))
    }

    /// 30 files in 3 folders: 25 in `crates/a/src`, 3 in `crates/b/src` and 2
    /// at the root; a function in one of the 25 files; the artifact's own node,
    /// which sits in no file; and an id absent at the pin.
    #[tokio::test]
    async fn the_folder_above_24_files_is_one_chip_and_every_node_is_accounted_for() {
        let mut nodes: Vec<Node> = (0..25)
            .map(|n| file(&format!("crates/a/src/f{n:02}.rs")))
            .collect();
        nodes.extend((0..3).map(|n| file(&format!("crates/b/src/g{n}.rs"))));
        nodes.extend(["build.rs", "README.md"].map(file));
        let function = node(
            "crates/a/src/f00.rs/run",
            "code.Function",
            Some(locator("crates/a/src/f00.rs")),
        );
        let root = node("root", "container.artifact", None);
        nodes.push(function.clone());
        nodes.push(root.clone());

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let absent = NodeIdBuilder::new(&artifact()).segment("gone.rs").build();
        let mut ids: Vec<NodeId> = nodes.iter().map(|n| n.core.id.clone()).collect();
        ids.push(absent.clone());

        let groups = folder_groups(
            &storage,
            &Scope::Artifact(artifact()),
            Snapshot::committed(1).unwrap(),
            &ids,
        )
        .await
        .expect("folder groups");

        assert_eq!(groups.places.len(), 31, "30 files and the function");
        assert_eq!(groups.unplaced, vec![root.core.id.clone()]);
        assert_eq!(groups.missing, vec![absent]);
        let place = |id: &NodeId| groups.places.iter().find(|p| &p.id == id).unwrap();
        assert_eq!(place(&function.core.id).folder, "crates/a/src");
        assert_eq!(place(&function.core.id).file_path, "crates/a/src/f00.rs");
        assert_eq!(
            place(&nodes[28].core.id).folder,
            "",
            "build.rs sits at the root"
        );

        assert_eq!(groups.chips.len(), 1, "only the folder of 25 files");
        let chip = &groups.chips[0];
        assert_eq!(chip.folder, "crates/a/src");
        assert_eq!(chip.files, 25, "the function adds a member, not a file");
        assert_eq!(chip.members.len(), 26);
        assert_eq!(chip.members[0], nodes[0].core.id);
        assert_eq!(chip.members[25], function.core.id);
    }

    fn places(folder: &str, files: usize) -> Vec<FilePlace> {
        (0..files)
            .map(|n| FilePlace {
                id: NodeIdBuilder::new(&artifact())
                    .segment(format!("{folder}/f{n}.rs"))
                    .build(),
                file_path: format!("{folder}/f{n}.rs"),
                folder: folder.to_owned(),
            })
            .collect()
    }

    #[test]
    fn the_folder_level_makes_a_chip_of_every_folder() {
        let mut few = places("src", 2);
        few.extend(places("lib", 1));
        let level = folder_level(&few);
        let folders: Vec<(&str, usize)> =
            level.iter().map(|c| (c.folder.as_str(), c.files)).collect();
        assert_eq!(folders, vec![("lib", 1), ("src", 2)]);
        assert!(chips(&few).is_empty());
    }

    #[test]
    fn exactly_the_threshold_is_no_chip_and_one_more_is() {
        assert!(chips(&places("src", FOLDER_CHIP_THRESHOLD)).is_empty());
        let over = chips(&places("src", FOLDER_CHIP_THRESHOLD + 1));
        assert_eq!(over.len(), 1);
        assert_eq!(over[0].files, FOLDER_CHIP_THRESHOLD + 1);
    }
}
