//! Caller-resolved publication clocks, independent of the GDD edit band.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseScheme {
    SemverBitpack,
    ReleaseDraft,
}

/// The caller supplies all clocks. A gitless scope explicitly supplies null.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PublicationPosition {
    /// Resolved packed release value, not the GDD edit band.
    pub release_value: i64,
    /// The release value's encoding.
    pub release_scheme: ReleaseScheme,
    /// Whether this release position is a draft.
    pub draft: bool,
    /// Resolved first-parent ordinal, or explicit null for a gitless scope.
    #[serde(deserialize_with = "required_git_ordinal")]
    #[schemars(required)]
    pub git_ordinal: Option<i64>,
    /// Resolved full-ingest count, not a scaled edit snapshot.
    pub ingest_count: i64,
}

fn required_git_ordinal<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i64>, D::Error> {
    Option::<i64>::deserialize(deserializer)
}

impl PublicationPosition {
    pub(crate) fn resolve(
        &self,
    ) -> Result<hylla_model::IngestPosition, hylla_model::TemporalError> {
        let position = hylla_model::IngestPosition {
            release: hylla_model::ReleasePosition {
                scheme: match self.release_scheme {
                    ReleaseScheme::SemverBitpack => hylla_model::ReleaseAxisScheme::SemverBitpack,
                    ReleaseScheme::ReleaseDraft => hylla_model::ReleaseAxisScheme::ReleaseDraft,
                },
                value: self.release_value,
                draft: self.draft,
            },
            git: self.git_ordinal,
            snapshot: hylla_model::IngestCount::try_from(self.ingest_count)?,
        };
        position.validate()?;
        Ok(position)
    }
}
