//! The integration tests of `hylla-board-embed`, in one test program so the crate links once.

mod support;

mod before_send;
mod binding;
mod failures;
mod lease;
mod permission;
mod stale;
mod waits;
