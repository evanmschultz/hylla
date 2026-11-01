//! The ink pad's declared start state, read one way for the route and the
//! desktop command, so a computer, a phone and the devserver cannot disagree.

use hylla_settings::{HANDWRITING_KEY, Handwriting, SettingsDb, SettingsError};

/// Why the ink pad has no declared start for its keep switch. Either way the
/// switch never falls back to a default: the person chose what it starts as.
#[derive(Debug, thiserror::Error)]
pub enum HandwritingError {
    /// No row says. A removed row stays removed, as a seed runs once.
    #[error(
        "No handwriting setting (`{}`) is declared, so Hylla will not guess where the keep switch starts. Declare it with hylla_settings_handwriting_set.",
        HANDWRITING_KEY
    )]
    Undeclared,
    /// The row does not read, or `settings.db` could not be read.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// Where the pad's per-use keep switch starts, as `input.handwriting` declares.
///
/// # Errors
/// [`HandwritingError::Undeclared`] when no row says, or
/// [`HandwritingError::Settings`] for a row that does not read.
pub async fn handwriting_decl(settings: &SettingsDb) -> Result<Handwriting, HandwritingError> {
    settings
        .handwriting()
        .await?
        .ok_or(HandwritingError::Undeclared)
}
