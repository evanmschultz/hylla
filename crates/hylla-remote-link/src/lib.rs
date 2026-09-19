//! Encrypted, mutually authenticated phone-desktop link. Sans-IO so the desktop tests
//! drive the same client code the phone ships.

#[cfg(feature = "client")]
pub mod client;
pub mod handshake;
pub mod link;
pub mod record;
