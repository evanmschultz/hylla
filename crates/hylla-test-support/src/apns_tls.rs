//! The throwaway TLS identity the Apple push stand-in serves, and the signing
//! key tests hand the sender. Plain bytes, so a crate that cannot build the
//! stand-in's TLS stack can still build a sender that trusts it.

/// The CA the stand-in's certificate chains to. A client trusts only this.
pub const CA_PEM: &[u8] = include_bytes!("../fixtures/apns_tls/ca.pem");
/// The stand-in's certificate: `127.0.0.1` and `localhost`.
pub const SERVER_PEM: &[u8] = include_bytes!("../fixtures/apns_tls/server.pem");
/// The stand-in's private key.
pub const SERVER_KEY: &[u8] = include_bytes!("../fixtures/apns_tls/server.key");

/// A P-256 PKCS#8 key in the PEM form of Apple's `.p8` download, for a test
/// that needs a provider token signed but does not check it.
pub const SIGNING_KEY_P8: &[u8] = SERVER_KEY;
