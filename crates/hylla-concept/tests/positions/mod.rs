use std::collections::BTreeMap;

use hylla_model::{IngestCount, IngestPosition, ReleaseAxisScheme, ReleasePosition};

pub fn initial() -> IngestPosition {
    IngestPosition {
        release: ReleasePosition {
            scheme: ReleaseAxisScheme::SemverBitpack,
            value: 1 << 42,
            draft: false,
        },
        git: Some(37),
        snapshot: IngestCount::try_from(1).expect("fixture ingest count"),
    }
}

/// Corpus fixtures have no artifact commit ordinal.
pub fn corpus() -> IngestPosition {
    IngestPosition {
        git: None,
        ..initial()
    }
}

pub fn later() -> IngestPosition {
    IngestPosition {
        release: initial().release,
        git: Some(41),
        snapshot: IngestCount::try_from(2).expect("fixture ingest count"),
    }
}

pub fn refine<'a>(
    artifacts: impl IntoIterator<Item = &'a hylla_model::ArtifactRef>,
) -> BTreeMap<(String, String), IngestPosition> {
    let mut positions = BTreeMap::from([((String::new(), String::new()), later())]);
    positions.extend(artifacts.into_iter().map(|artifact| {
        (
            (
                artifact.artifact_id.to_string(),
                artifact.branch.to_string(),
            ),
            later(),
        )
    }));
    positions
}
