//! One test program for hylla-stand-ins: each integration test file is a module of it.
//!
//! The package keeps this test on purpose: cargo builds a package's binaries for the hosted test
//! archive only when the package has a test that needs them.

mod recording_lsp_server;
