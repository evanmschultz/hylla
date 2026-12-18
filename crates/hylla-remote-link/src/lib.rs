//! Encrypted, mutually authenticated phone-desktop link. Sans-IO so the desktop tests
//! drive the same client code the phone ships.

pub mod camera;
#[cfg(feature = "client")]
pub mod client;
pub mod gate;
pub mod handshake;
pub mod link;
pub mod pacing;
pub mod record;
#[cfg(feature = "test-responder")]
pub mod test_responder;
