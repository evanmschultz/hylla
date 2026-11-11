//! The graph's durable role and the Work graph's shared identity.

/// Artifact identity reserved for the Work graph, on every branch.
pub const WORK_ARTIFACT_ID: &str = "hylla.work";
/// The Work graph's sole graph branch.
pub const WORK_BRANCH: &str = "main";

/// A declaration required before a graph store can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphRole {
    /// The board and workflow graph.
    Work,
    /// Ingested artifacts and corpus concepts.
    Corpus,
}

impl GraphRole {
    /// Stable persisted role token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Corpus => "corpus",
        }
    }

    /// The temporal domain every graph row of this role carries.
    #[must_use]
    pub const fn temporal_domain(self) -> &'static str {
        match self {
            Self::Work => crate::temporal::WORK_TEMPORAL_DOMAIN,
            Self::Corpus => crate::temporal::CORPUS_TEMPORAL_DOMAIN,
        }
    }
}

impl std::fmt::Display for GraphRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A role refusal never authorizes reclassification or inferred axes.
#[derive(Debug, thiserror::Error)]
pub enum GraphRoleError {
    /// The declared role differs from the durable role.
    #[error("graph role mismatch: declared {declared}, stored {stored}; nothing was changed")]
    Mismatch {
        /// Caller declaration.
        declared: GraphRole,
        /// Durable role.
        stored: GraphRole,
    },
    /// Read-only opens cannot classify an unstamped database.
    #[error("graph role stamp missing; a compatible writer must classify this database first")]
    MissingStamp,
    /// Metadata is present but not a valid singleton role.
    #[error("invalid graph role metadata: {0}")]
    InvalidStamp(String),
    /// A historical graph identity is incompatible with the declared role.
    #[error("{role} graph refuses {table} identity {identity}: {detail}; nothing was changed")]
    Identity {
        /// Declared role.
        role: GraphRole,
        /// Graph table.
        table: String,
        /// Exact stored scope and row identity.
        identity: String,
        /// Failed invariant.
        detail: String,
    },
}
