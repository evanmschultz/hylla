# Test-only TLS identity for the Apple push stand-in

`src/apns_tls.rs` holds these bytes. The loopback server in `src/apns_server.rs` serves `server.pem` with `server.key`; the client
trusts only `ca.pem`. Nothing outside tests reads these files, and the key protects nothing.

- `ca.pem`: a throwaway CA. Its key was discarded after signing.
- `server.pem`: CN `localhost`, SAN `IP:127.0.0.1` and `DNS:localhost`, `serverAuth`, valid to 2126.
- `server.key`: the server's P-256 key, PKCS#8. It is also the `.p8` signing key tests hand the
  sender, since Apple's `.p8` is the same form.

To remake them, generate a P-256 CA (`CA:TRUE`) and a leaf signed by it with the SAN and usage
above, then replace all three files.
