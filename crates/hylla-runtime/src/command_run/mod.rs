//! Command runs: one run of a declared command (a build or a test) that Hylla's core owns,
//! whatever agent asked for it. Its record is kept, and anyone may read it.
//!
//! This module starts no process. It holds the record ([`record`]), the store that keeps it
//! ([`store`]) and the owner's state machine ([`owner`]). A spawner plugs in behind the owner's
//! `started`, `start_failed` and `ended` steps and writes the output to the place the record
//! names.
//!
//! The file store is the simplest home until the developer answers two open questions: where a
//! result is kept and how long. Nothing is ever cleaned here. Callers use the
//! [`CommandRunStore`] trait only, so the home can move with no change to a caller.
//!
//! The store is sync: the owner calls it under one lock and each record is one small file, so an
//! async host calls the owner on a blocking thread, as the start-up registration does.

pub mod owner;
pub mod record;
pub mod store;

pub use owner::{
    COMMAND_RUN_PIECE, COMMAND_RUN_RETRY_INTERVAL, COMMAND_RUN_TIMEOUT_CEILING, CommandRunAsk,
    CommandRunError, CommandRunOutcome, CommandRunOutput, CommandRunOwner, CommandRunStep,
    LostMarkRetry, NotMarkedRun, StartUpPass, StartUpPassError, register_command_runs,
};
pub use record::{
    COMMAND_RUN_SCHEMA_VERSION, CommandRunRecord, CommandRunState, FOLDER_FREED_NOTE, FolderHold,
    FreedWhy, HeldWhy, RecordEncodeError, RecordReadError,
};
pub use store::{
    CommandRunListing, CommandRunStore, CommandRunStoreError, FileCommandRunStore,
    MemoryCommandRunStore, SetAside, UnreadableRun,
};
