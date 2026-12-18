//! Pin a launch to the published corpus of its working checkout, never the board's checkout.

use std::path::Path;

use camino::Utf8Path;
use hylla_ingest::checkout_artifact::{CheckoutArtifactError, GitCheckout, checkout_artifact};
use hylla_ingest::repository_id::{GitFolder, repository_id};
use hylla_model::ArtifactRef;
use hylla_storage::{Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;

#[derive(Debug)]
pub(crate) struct GraphTarget {
    pub artifact: String,
    pub branch: String,
    pub snapshot: i64,
    pub message: String,
}

struct Checkout {
    repository: String,
    branch: Option<String>,
    default: Result<String, String>,
}

fn identify(path: &Path, artifact_id: Option<&str>) -> Result<Checkout, ResolveError> {
    let real = path
        .canonicalize()
        .map_err(|e| format!("cannot locate checkout {}: {e}", path.display()))?;
    let path = Utf8Path::from_path(&real).ok_or_else(|| "checkout path is not UTF-8".to_owned())?;
    let mut root = path;
    for dir in path.ancestors() {
        match std::fs::symlink_metadata(dir.join(".git")) {
            Ok(_) => {
                root = dir;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("cannot identify repository at {dir}: {e}").into()),
        }
    }
    let path = root;
    let (repository, branch) = match checkout_artifact(&GitCheckout, path, artifact_id) {
        Ok(key) => (key.artifact_id.to_string(), Some(key.branch.to_string())),
        Err(
            CheckoutArtifactError::DetachedHead { .. } | CheckoutArtifactError::NotOnABranch { .. },
        ) => {
            let repository = match artifact_id {
                Some(name) => name.to_owned(),
                None => {
                    let folder = GitFolder::find(path).map_err(|e| e.to_string())?;
                    repository_id(&folder)
                        .map_err(|e| e.to_string())?
                        .as_str()
                        .to_owned()
                }
            };
            (repository, None)
        }
        Err(e) => return Err(e.into()),
    };
    Ok(Checkout {
        repository,
        branch,
        default: default_branch(path),
    })
}

fn default_branch(path: &Utf8Path) -> Result<String, String> {
    let folder = GitFolder::find(path).map_err(|e| e.to_string())?;
    let head = folder.common().join("refs/remotes/origin/HEAD");
    match std::fs::read_to_string(&head) {
        Ok(text) => text
            .trim_end()
            .strip_prefix("ref: refs/remotes/origin/")
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("cannot determine the default branch from {head}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err("the repository has no recorded default branch".into())
        }
        Err(e) => Err(format!("cannot read {head}: {e}")),
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ResolveError {
    #[error(transparent)]
    Checkout(#[from] CheckoutArtifactError),
    #[error("{0}")]
    Message(String),
}

impl ResolveError {
    pub(crate) fn launch_message(self) -> String {
        match self {
            Self::Checkout(CheckoutArtifactError::NoName { root, .. }) => format!(
                "{root} has no git origin. Find its graph by the name used to ingest this folder."
            ),
            other => other.to_string(),
        }
    }
}

impl From<String> for ResolveError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

pub(crate) async fn resolve(
    corpus: &Path,
    checkout: &Path,
    artifact_id: Option<&str>,
    cascade: &hylla_config::Cascade,
) -> Result<GraphTarget, ResolveError> {
    let policy = hylla_settings::declared_lock_policy(cascade).map_err(|e| e.to_string())?;
    let path = checkout.to_owned();
    let artifact_id = artifact_id.map(str::to_owned);
    let checkout = tokio::task::spawn_blocking(move || identify(&path, artifact_id.as_deref()))
        .await
        .map_err(|e| e.to_string())??;
    let db = SqliteStorage::open_read_only(corpus)
        .await
        .map_err(|e| format!("cannot open the corpus for {}: {e}", checkout.repository))?;
    db.configure_write_contention(policy.into())
        .await
        .map_err(|e| e.to_string())?;
    db.check_graph_reader_schema()
        .await
        .map_err(|e| e.to_string())?;
    select(&db, checkout).await.map_err(Into::into)
}

async fn select(db: &dyn Storage, checkout: Checkout) -> Result<GraphTarget, String> {
    let repository = checkout.repository;
    let reason = if let Some(branch) = checkout.branch.as_deref() {
        if let Some(target) = published(db, &repository, branch).await? {
            return Ok(target);
        }
        format!("branch {branch} has no published graph")
    } else {
        "the checkout is not on a branch".to_owned()
    };
    let default = checkout
        .default
        .map_err(|e| format!("{repository}: {reason}; {e}"))?;
    if checkout.branch.as_deref() == Some(&default) {
        return Err(format!("{repository}: {reason}"));
    }
    let mut target = published(db, &repository, &default).await?.ok_or_else(|| {
        format!("{repository}: {reason}; default branch {default} has no published graph")
    })?;
    target.message = format!(
        "{} Using the default branch because {reason}.",
        target.message
    );
    Ok(target)
}

async fn published(
    db: &dyn Storage,
    repository: &str,
    branch: &str,
) -> Result<Option<GraphTarget>, String> {
    let key = ArtifactRef::new(repository, branch).map_err(|e| e.to_string())?;
    // An applied candidate may already have graph rows. Only finalization advances this head.
    let head = match db.get_artifact(&key).await {
        Ok(meta) => meta.latest_version,
        Err(StorageError::ArtifactNotFound(_)) => return Ok(None),
        Err(e) => return Err(format!("{repository} branch {branch}: {e}")),
    };
    if head.value() <= 0 || !head.is_committed() {
        return Ok(None);
    }
    let versions = db
        .snapshot_versions(&key)
        .await
        .map_err(|e| format!("{repository} branch {branch}: {e}"))?;
    let commit = versions
        .iter()
        .find(|row| row.snapshot == head)
        .and_then(|row| row.git_hash.as_deref())
        .unwrap_or("not recorded");
    let snapshot = head.value();
    Ok(Some(GraphTarget {
        artifact: repository.to_owned(),
        branch: branch.to_owned(),
        snapshot,
        message: format!(
            "Graph: repository {repository}, branch {branch}, commit {commit}, snapshot {snapshot}."
        ),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_ingest::testing::git_repo::GitRepo;
    use hylla_model::Snapshot;
    use hylla_storage::{ArtifactMeta, SnapshotVersion};

    async fn publish(db: &SqliteStorage, key: &ArtifactRef, hash: &str) {
        let snapshot = Snapshot::committed(3).unwrap();
        db.upsert_artifact(
            key,
            &ArtifactMeta {
                display_name: "fixture".into(),
                latest_version: snapshot,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .unwrap();
        db.record_snapshot_version(
            key,
            &SnapshotVersion {
                snapshot,
                version: None,
                label: None,
                git_hash: Some(hash.to_owned()),
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn launch_selects_the_named_graph_of_a_plain_folder() {
        let temp = tempfile::tempdir().unwrap();
        let corpus = temp.path().join("graph.db");
        let db = SqliteStorage::open_local(&corpus).await.unwrap();
        db.ensure_schema().await.unwrap();
        publish(&db, &ArtifactRef::new("notes", "main").unwrap(), "abc").await;
        let mut cascade = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).unwrap();
        let target = resolve(&corpus, temp.path(), Some("notes"), &cascade)
            .await
            .unwrap();
        assert_eq!(target.artifact, "notes");
        assert_eq!(target.branch, "main");
    }

    #[tokio::test]
    async fn detached_launch_uses_the_named_graph_even_on_the_default_branch() {
        let temp = tempfile::tempdir().unwrap();
        let repo = GitRepo::init(temp.path());
        repo.set_origin("https://example.org/team/project.git");
        let hash = repo.commit("trunk", None, &[]);
        std::fs::write(temp.path().join(".git/HEAD"), format!("{hash}\n")).unwrap();
        let remote = temp.path().join(".git/refs/remotes/origin");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(remote.join("HEAD"), "ref: refs/remotes/origin/trunk\n").unwrap();
        let corpus = temp.path().join("graph.db");
        let db = SqliteStorage::open_local(&corpus).await.unwrap();
        db.ensure_schema().await.unwrap();
        publish(&db, &ArtifactRef::new("notes", "trunk").unwrap(), &hash).await;
        let mut cascade = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).unwrap();
        let target = resolve(&corpus, temp.path(), Some("notes"), &cascade)
            .await
            .unwrap();
        assert_eq!(target.artifact, "notes");
        assert_eq!(target.branch, "trunk");
    }

    #[tokio::test]
    async fn unnamed_launch_refuses_before_opening_a_missing_corpus() {
        let temp = tempfile::tempdir().unwrap();
        let corpus = temp.path().join("missing.db");
        let mut cascade = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).unwrap();
        let refusal = resolve(&corpus, temp.path(), None, &cascade)
            .await
            .unwrap_err();
        assert!(
            matches!(
                refusal,
                ResolveError::Checkout(CheckoutArtifactError::NoName { .. })
            ),
            "{refusal:?}"
        );
        assert!(!corpus.exists());
        let words = refusal.launch_message();
        assert!(
            words.contains("no git origin") && words.contains("the name used to ingest"),
            "{words}"
        );
    }

    #[tokio::test]
    async fn launch_refuses_an_unstamped_corpus_without_initializing_it() {
        let temp = tempfile::tempdir().unwrap();
        let corpus = temp.path().join("graph.db");
        std::fs::write(&corpus, []).unwrap();
        let mut cascade = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).unwrap();
        let refusal = resolve(&corpus, temp.path(), Some("notes"), &cascade)
            .await
            .unwrap_err();
        assert!(
            refusal.to_string().contains("schema version 0"),
            "{refusal}"
        );
        assert_eq!(std::fs::metadata(corpus).unwrap().len(), 0);
    }

    #[tokio::test]
    async fn linked_checkout_uses_only_its_own_repository_and_prefers_its_branch() {
        let temp = tempfile::tempdir().unwrap();
        let corpus = temp.path().join("hylla.db");
        let root = corpus.as_path();
        let repo = GitRepo::init(temp.path());
        repo.set_origin("https://example.org/team/project.git");
        let default_hash = repo.commit("trunk", None, &[]);
        let branch_hash = repo.commit("topic", Some("trunk"), &[]);
        let lane = repo.add_worktree(&temp.path().join("lane"), "topic", &[]);
        let remote = temp.path().join(".git/refs/remotes/origin");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(remote.join("HEAD"), "ref: refs/remotes/origin/trunk\n").unwrap();
        let key = checkout_artifact(
            &GitCheckout,
            Utf8Path::from_path(lane.root()).unwrap(),
            None,
        )
        .unwrap();
        let db = SqliteStorage::open_local(root).await.unwrap();
        db.ensure_schema().await.unwrap();
        let other = ArtifactRef::new("other", "topic").unwrap();
        publish(&db, &other, &branch_hash).await;
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).unwrap(),
        );
        let missing = resolve(root, lane.root(), None, &cascade)
            .await
            .unwrap_err()
            .to_string();
        assert!(missing.contains("topic") && missing.contains("trunk"));

        let default = ArtifactRef::new(key.artifact_id.clone(), "trunk").unwrap();
        publish(&db, &default, &default_hash).await;
        let fallback = resolve(root, lane.root(), None, &cascade).await.unwrap();
        assert_eq!(fallback.branch, "trunk");
        assert!(fallback.message.contains("topic") && fallback.message.contains(&default_hash));

        publish(&db, &key, &branch_hash).await;
        let subdir = lane.root().join("src");
        std::fs::create_dir_all(&subdir).unwrap();
        let own = resolve(root, &subdir, None, &cascade).await.unwrap();
        assert_eq!(own.artifact, key.artifact_id.as_str());
        assert_eq!(own.branch, "topic");
        assert_eq!(own.snapshot, Snapshot::committed(3).unwrap().value());
        assert!(own.message.contains(&branch_hash));
        #[cfg(unix)]
        {
            let alias = temp.path().join("alias");
            std::os::unix::fs::symlink(&subdir, &alias).unwrap();
            assert_eq!(
                resolve(root, &alias, None, &cascade).await.unwrap().message,
                own.message
            );
        }
    }
}
