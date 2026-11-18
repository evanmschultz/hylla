//! What the board declares now: the `board.search` row and the model it
//! names, read through the cascade the host holds.

use std::num::NonZeroU32;
use std::sync::Arc;

use async_trait::async_trait;
use hylla_board_embed::PortError;
use hylla_config::Cascade;
use hylla_settings::SettingsDb;

/// The cascade the model declarations are read from, read again on each
/// call so a changed declaration is seen without a restart.
#[async_trait]
pub trait CascadeSource: Send + Sync {
    /// The cascade as it stands now.
    ///
    /// # Errors
    /// The declarations could not be read.
    async fn cascade(&self) -> Result<Cascade, PortError>;
}

/// The host's cascade with the settings rows laid over it, as every host
/// reads it for board search.
pub struct CurrentCascade {
    settings: SettingsDb,
    host: Cascade,
}

impl CurrentCascade {
    #[must_use]
    pub fn new(settings: SettingsDb, host: Cascade) -> Self {
        Self { settings, host }
    }
}

#[async_trait]
impl CascadeSource for CurrentCascade {
    async fn cascade(&self) -> Result<Cascade, PortError> {
        self.settings
            .current_cascade(&self.host)
            .await
            .map_err(|e| PortError::new(format!("the model declarations: {e}")))
    }
}

/// The declared model, resolved once for one read.
pub(crate) struct Current {
    pub(crate) algo: String,
    pub(crate) cascade: Cascade,
    /// The declaration digest: provider, model, address and width, so two
    /// models of one width never share a generation.
    pub(crate) generation: String,
    pub(crate) width: NonZeroU32,
}

/// Reads the declaration. Shared by the pieces and the model adapter, so
/// both name one generation the same way.
#[derive(Clone)]
pub(crate) struct Declaration {
    pub(crate) settings: SettingsDb,
    pub(crate) cascades: Arc<dyn CascadeSource>,
}

impl Declaration {
    /// `None` while board embedding is off or undeclared.
    pub(crate) async fn current(&self) -> Result<Option<Current>, PortError> {
        let Some(setting) = self
            .settings
            .board_search()
            .await
            .map_err(|e| PortError::new(format!("the board.search setting: {e}")))?
        else {
            return Ok(None);
        };
        setting
            .validate()
            .map_err(|e| PortError::new(format!("the board.search setting: {e}")))?;
        let Some(algo) = setting.embedding_algo() else {
            return Ok(None);
        };
        let cascade = self.cascades.cascade().await?;
        let model = |e: hylla_config::ConfigError| {
            PortError::new(format!("the board model `models.{algo}`: {e}"))
        };
        let identity =
            hylla_config::resolve_board_embedding_identity(&cascade, algo).map_err(model)?;
        let width = hylla_config::models::resolve_optional_embedding_dim(&cascade, algo)
            .map_err(model)?
            .ok_or_else(|| PortError::new(format!("`models.{algo}` declares no embedding_dim")))?
            .value;
        Ok(Some(Current {
            algo: algo.to_owned(),
            cascade,
            generation: identity.declaration_digest(),
            width,
        }))
    }

    /// Whether comments are embedded, as `board.search` declares.
    pub(crate) async fn embed_comments(&self) -> Result<bool, PortError> {
        Ok(self
            .settings
            .board_search()
            .await
            .map_err(|e| PortError::new(format!("the board.search setting: {e}")))?
            .is_some_and(|s| s.embed_comments))
    }
}
