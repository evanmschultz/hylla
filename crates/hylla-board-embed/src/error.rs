//! The two ways a port call can end without its result.

/// A port could not answer: storage, policy or setup failed. The worker
/// does nothing more that turn, so a failure never lets text through.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct PortError {
    pub message: String,
}

impl PortError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Why the store wrote nothing for a fenced call. None of these is a
/// storage failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Another owner holds the lease, a newer claim replaced this one, or
    /// the lease ended.
    FenceLost,
    /// The store's model is not the one the call names.
    WrongGeneration,
    /// The store is in a phase this call may not run in.
    WrongPhase,
}

/// A fenced call's answer: done, or refused with nothing written.
pub type Fenced<T> = Result<T, Refused>;
