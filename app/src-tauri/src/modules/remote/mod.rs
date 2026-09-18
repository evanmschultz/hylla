//! LAN access to this desktop's terminals: OFF unless a bind is declared, and
//! every connection proves the injected secret before any session surface
//! answers it.

mod auth;
mod pairing;
mod rpc;
mod server;
mod terminal;

pub use auth::RemoteAuth;
pub use server::{start_if_declared, RemoteError, RemoteServer, BIND_KEY, ORIGINS_KEY};
