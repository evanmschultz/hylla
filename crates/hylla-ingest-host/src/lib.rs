//! The steps every ingest host runs around an ingest, written once.
//!
//! It turns stored settings into what an ingest needs: the language servers,
//! the embedding units, the attaching kinds and the skip list settings.db
//! declares, the type and prompt set the ingest declared, and the PDF loader.
//! After a published ingest it records the checkout root and the prompt set,
//! and binds a DOI to the one paper root. It sits above hylla-ingest,
//! hylla-settings, hylla-prompt, hylla-doc, hylla-config, hylla-model and
//! hylla-storage and below hylla-core and the client crates, and never depends
//! on a client crate, hylla-core or hylla-runtime.

mod declaration;
mod doc_loader;
mod doi;
mod record;

pub use declaration::{DeclarationError, resolve_ingest_declaration};
pub use doc_loader::{DocLoaderError, pdfium_lib_dir, resolve_doc_loader};
pub use doi::{BindDoiError, DoiBindError, bind_doi_to_single_root};
pub use record::{RecordError, record_ingested_artifact};

use hylla_ingest::parser::Attaching;
use hylla_ingest::settings_translation::{server_candidate, session_bounds};
use hylla_ingest::skiplist::SkipList;
use hylla_ingest::{EmbeddingUnits, EmbeddingUnitsError, LanguageServers};

/// Why the per-language unit declaration could not be handed to ingest.
#[derive(Debug, thiserror::Error)]
pub enum UnitDeclarationError {
    /// The settings read failed.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
    /// The rows name one language twice.
    #[error(transparent)]
    Units(#[from] EmbeddingUnitsError),
}

/// Every language's unit declaration in settings.db, as the ingest crate's own
/// type, so each host that runs an ingest embeds by the rows the user holds.
///
/// # Errors
/// The settings read failed, or its rows name one language twice.
pub async fn declared_embedding_units(
    settings: &hylla_settings::SettingsDb,
) -> Result<EmbeddingUnits, UnitDeclarationError> {
    Ok(EmbeddingUnits::new(settings.unit_rules_all().await?)?)
}

/// The attaching kinds settings.db declares: the ones an ingest cuts items by
/// through [`declared_embedding_units`], so a GDD re-parse of the same store
/// cuts the same spans.
///
/// # Errors
/// The settings read failed.
pub async fn declared_attaching(
    settings: &hylla_settings::SettingsDb,
) -> Result<Attaching, hylla_settings::SettingsError> {
    Ok(Attaching::of_rules(&settings.unit_rules_all().await?))
}

/// The attaching kinds the shipped unit rules declare: what an ingest and a
/// GDD re-parse cut items by on a host that holds no settings.db, the kinds a
/// freshly seeded one declares.
///
/// # Errors
/// A malformed shipped seed.
pub fn shipped_attaching() -> Result<Attaching, hylla_settings::SettingsError> {
    Ok(Attaching::of_rules(&hylla_settings::shipped_unit_rules()?))
}

/// The skip list settings.db declares, as the ingest crate's own type, so every
/// host skips by the one row the user holds.
///
/// # Errors
/// The row read failed, or the row is malformed.
pub async fn declared_skip_list(
    settings: &hylla_settings::SettingsDb,
) -> Result<SkipList, hylla_settings::SkipListReadError> {
    Ok(SkipList::from_declaration(
        settings.ingest_skip_list().await?,
    ))
}

/// Every server declaration in settings.db, in declared candidate order, plus
/// the languages declared as requiring a server, as the ingest crate's own
/// type: ingest reads no settings itself, so each host that runs an ingest
/// resolves its declarations through this one mapping.
///
/// `workspace_root` is where an ingest materialises the copy its servers are
/// rooted at, so nothing a server writes reaches the repository being read.
/// The HOST resolves it, because the host is what resolved its data root;
/// `None` leaves it undeclared and an ingest needing a session then refuses by
/// name rather than picking a directory.
///
/// # Errors
/// The settings read failed.
pub async fn declared_language_servers(
    settings: &hylla_settings::SettingsDb,
    workspace_root: Option<&camino::Utf8Path>,
) -> Result<LanguageServers, hylla_settings::SettingsError> {
    let declarations = settings.lsp_declarations(None).await?;
    let requirements = settings.unit_language_requirements().await?;
    let root_markers: Vec<(String, Vec<String>)> = declarations
        .items
        .iter()
        .filter_map(|decl| Some((decl.language().to_owned(), decl.root_markers()?.to_vec())))
        .collect();
    let servers = LanguageServers::new(declarations.items.into_iter().map(|decl| {
        let candidates = decl.candidates().iter().map(server_candidate).collect();
        (decl.language().to_owned(), candidates)
    }))
    .with_language_requirements(requirements)
    .with_root_markers(root_markers);
    let servers = match workspace_root {
        Some(root) => servers.in_workspace_root(root.to_owned()),
        None => servers,
    };
    // Undeclared bounds and policy are left absent: ingest refuses only when it
    // must open a session, so an ingest with no server-backed language still runs.
    let servers = match settings.lsp_session_bounds().await? {
        Some(bounds) => servers.with_session_bounds(session_bounds(&bounds)),
        None => servers,
    };
    Ok(match settings.lsp_session_pool().await? {
        Some(policy) => servers.with_session_pool_policy(session_pool_policy(&policy)),
        None => servers,
    })
}

/// The declared pool policy as the one ingest observes.
pub fn session_pool_policy(
    declared: &hylla_settings::LspSessionPoolPolicy,
) -> hylla_ingest::SessionPoolPolicy {
    let hylla_settings::LspSessionPoolPolicy {
        idle_timeout_ms,
        max_idle_sessions,
        query_parallelism,
        query_in_flight,
    } = *declared;
    hylla_ingest::SessionPoolPolicy {
        idle_timeout: std::time::Duration::from_millis(idle_timeout_ms),
        max_idle: max_idle_sessions as usize,
        query_parallelism,
        query_in_flight,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// The pool policy an ingest observes is the one settings.db declares,
    /// and absent when the row is removed.
    #[tokio::test]
    async fn declared_pool_policy_reaches_the_ingest_declaration() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_ingest_declarations()
            .await
            .expect("seed");
        settings
            .lsp_session_pool_set(&hylla_settings::LspSessionPoolPolicy {
                idle_timeout_ms: 1234,
                max_idle_sessions: 3,
                query_parallelism: std::num::NonZeroUsize::new(5).expect("nonzero"),
                query_in_flight: std::num::NonZeroUsize::new(7).expect("nonzero"),
            })
            .await
            .expect("declare");
        let declared = declared_language_servers(&settings, None)
            .await
            .expect("read");
        assert_eq!(
            declared.session_pool_policy(),
            Some(hylla_ingest::SessionPoolPolicy {
                idle_timeout: std::time::Duration::from_millis(1234),
                max_idle: 3,
                query_parallelism: std::num::NonZeroUsize::new(5).expect("nonzero"),
                query_in_flight: std::num::NonZeroUsize::new(7).expect("nonzero"),
            })
        );
        settings
            .setting_delete(hylla_settings::LSP_SESSION_POOL_KEY)
            .await
            .expect("remove");
        let declared = declared_language_servers(&settings, None)
            .await
            .expect("read");
        assert_eq!(declared.session_pool_policy(), None);
    }

    /// Ingest and the GDD re-parse cut one store by the same attaching kinds:
    /// with a settings.db, the unit declaration ingest reads and the kinds the
    /// GDD reads are one; without one, both take the shipped kinds, which a
    /// freshly seeded settings.db declares.
    #[tokio::test]
    async fn ingest_and_gdd_cut_items_by_the_same_attaching_kinds() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_ingest_declarations()
            .await
            .expect("seed");
        let ingest = declared_embedding_units(&settings)
            .await
            .expect("units")
            .attaching();
        let gdd = declared_attaching(&settings).await.expect("kinds");
        let shipped = shipped_attaching().expect("shipped");
        assert_eq!(ingest, gdd, "with a settings.db");
        assert_eq!(
            gdd, shipped,
            "a fresh settings.db declares the shipped kinds"
        );
        assert!(
            shipped.kinds("rust").contains("attribute_item"),
            "the shipped kinds are declared: {shipped:?}"
        );
    }

    /// A language's declared root markers reach the ingest declaration, so
    /// the layout refusal checks what the user holds.
    #[tokio::test]
    async fn declared_root_markers_reach_the_ingest_declaration() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_ingest_declarations()
            .await
            .expect("seed");
        let declared = declared_language_servers(&settings, None)
            .await
            .expect("read");
        assert_eq!(
            declared.root_markers("rust"),
            ["Cargo.toml".to_owned(), "rust-project.json".to_owned()]
        );
        assert_eq!(
            declared.root_markers("go"),
            ["go.mod".to_owned(), "go.work".to_owned()]
        );
        // A language whose server resolves from the workspace root alone
        // declares nothing, so the gate cannot refuse a layout pyright serves.
        assert!(declared.root_markers("python").is_empty());
    }
}
