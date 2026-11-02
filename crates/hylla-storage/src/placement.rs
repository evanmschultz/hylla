//! Candidate geometry effects keep content identity separate from coordinates.

use hylla_model::{GenerationId, NodeId, Placement, PlacementGeometry, PlacementWindow};

use crate::CandidateGenerationGuard;

/// Coordinates do not predict the UUID SQLite will assign to a new content row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementCoordinates {
    pub file_path: String,
    pub start_byte: u64,
    pub end_byte: u64,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

impl PlacementCoordinates {
    /// Validation remains on the model's single geometry path.
    pub fn for_generation(&self, content_generation: GenerationId) -> PlacementGeometry {
        PlacementGeometry {
            content_generation,
            file_path: self.file_path.clone().into(),
            start_byte: self.start_byte,
            end_byte: self.end_byte,
            start_line: self.start_line,
            start_col: self.start_col,
            end_line: self.end_line,
            end_col: self.end_col,
        }
    }
}

/// New rows resolve their UUID only after graph insertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidatePlacementTarget {
    CandidateNew(NodeId),
    Existing(CandidateGenerationGuard),
}

impl CandidatePlacementTarget {
    pub fn node_id(&self) -> &NodeId {
        match self {
            Self::CandidateNew(id) => id,
            Self::Existing(guard) => &guard.node_id,
        }
    }
}

/// Exact observed history, including coordinates, guards against geometry drift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlacement {
    pub uuid: GenerationId,
    pub node_id: NodeId,
    pub placement: Placement,
}

/// An open candidate window replaces an observed open geometry, or its absence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidatePlacementEffect {
    pub target: CandidatePlacementTarget,
    pub expected: Option<StoredPlacement>,
    pub coordinates: PlacementCoordinates,
    pub valid_during: PlacementWindow,
}
