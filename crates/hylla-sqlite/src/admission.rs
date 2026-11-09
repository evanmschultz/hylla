//! Cooperative root admission. Only callers that carry a permit are covered.
//!
//! Lock files are permanent protocol objects: owners must never unlink or replace
//! them. The root must not be moved or replaced while handles exist. A copy must
//! run in the guard-owning process, not an unbound child. These locks do not cover
//! stores that have not adopted admission.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Admission failures do not authorize an unguarded operation.
#[derive(Debug, thiserror::Error)]
pub enum AdmissionError {
    #[error("root admission I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("root is busy; the declared admission wait expired")]
    Busy,
    #[error("nested operation belongs to another root")]
    WrongRoot,
    #[error("blocking operation did not complete: {0}")]
    Join(#[from] tokio::task::JoinError),
}

/// One existing data root; construction must precede opening participating stores.
#[derive(Clone, Debug)]
pub struct RootAdmission {
    root: PathBuf,
}

/// A logical operation may span several stores and ancillary files.
#[derive(Clone, Debug)]
pub struct OperationPermit {
    root: PathBuf,
    _active: Arc<File>,
}

/// The owner must retain this guard through the entire in-process copy.
#[derive(Debug)]
pub struct CopyPermit {
    _turn: File,
    _active: File,
}

impl RootAdmission {
    /// Resolves directory aliases before constructing the permanent protocol files.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, AdmissionError> {
        let root = root.as_ref().canonicalize()?;
        if !root.is_dir() {
            return Err(
                std::io::Error::new(std::io::ErrorKind::NotADirectory, "admission root").into(),
            );
        }
        let gate = Self { root };
        gate.file("turn")?;
        gate.file("active")?;
        Ok(gate)
    }

    fn file(&self, name: &str) -> Result<File, AdmissionError> {
        Ok(OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(format!(".hylla-admission-{name}.lock")))?)
    }

    /// A zero wait is one immediate attempt. Dropping this future cancels waiting.
    pub async fn operation(
        &self,
        wait: Duration,
        retry: Duration,
    ) -> Result<OperationPermit, AdmissionError> {
        let started = Instant::now();
        let turn = self.file("turn")?;
        acquire(&turn, false, started, wait, retry).await?;
        let active = self.file("active")?;
        acquire(&active, true, started, wait, retry).await?;
        Ok(OperationPermit {
            root: self.root.clone(),
            _active: Arc::new(active),
        })
    }

    /// Closes admission before draining accepted logical operations.
    pub async fn exclusive_copy(
        &self,
        wait: Duration,
        retry: Duration,
    ) -> Result<CopyPermit, AdmissionError> {
        let started = Instant::now();
        let turn = self.file("turn")?;
        acquire(&turn, false, started, wait, retry).await?;
        let active = self.file("active")?;
        acquire(&active, false, started, wait, retry).await?;
        Ok(CopyPermit {
            _turn: turn,
            _active: active,
        })
    }

    /// Nested work reuses the accepted token; it must not enter the turnstile again.
    pub fn nested(&self, permit: &OperationPermit) -> Result<OperationPermit, AdmissionError> {
        if self.root != permit.root {
            return Err(AdmissionError::WrongRoot);
        }
        Ok(permit.clone())
    }
}

// Each independent descriptor contributes one active lock until its last token
// drops. No process-local counter can represent operations in other processes.
async fn acquire(
    file: &File,
    shared: bool,
    started: Instant,
    wait: Duration,
    retry: Duration,
) -> Result<(), AdmissionError> {
    let mut first = true;
    loop {
        if !first && started.elapsed() >= wait {
            return Err(AdmissionError::Busy);
        }
        first = false;
        let result = if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        };
        match result {
            Ok(()) => return Ok(()),
            Err(TryLockError::Error(error)) => return Err(error.into()),
            Err(TryLockError::WouldBlock) => {}
        }
        let remaining = wait.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(AdmissionError::Busy);
        }
        if retry.is_zero() {
            tokio::task::yield_now().await;
        } else {
            tokio::time::sleep(retry.min(remaining)).await;
        }
    }
}

impl OperationPermit {
    /// The blocking closure, rather than its cancellable waiter, owns admission.
    pub async fn run_blocking<T: Send + 'static>(
        self,
        operation: impl FnOnce(OperationPermit) -> T + Send + 'static,
    ) -> Result<T, AdmissionError> {
        Ok(tokio::task::spawn_blocking(move || {
            let held = self;
            let result = operation(held.clone());
            drop(held);
            result
        })
        .await?)
    }
}

impl CopyPermit {
    /// Copy work is in-process, so no copier child can outlive the lock owner.
    pub async fn run_blocking<T: Send + 'static>(
        self,
        copy: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, AdmissionError> {
        Ok(tokio::task::spawn_blocking(move || {
            let held = self;
            let result = copy();
            drop(held);
            result
        })
        .await?)
    }
}
