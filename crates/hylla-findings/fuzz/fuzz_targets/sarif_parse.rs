#![no_main]
//! Fuzz target for the SARIF parse boundary (AF1).
//!
//! Contract under test: arbitrary bytes -> `serde_json` -> [`Sarif`] ->
//! [`from_sarif`] (which internally runs `Finding::validate`) must terminate
//! in a typed `Ok`/`SarifError` and NEVER panic, abort, or OOM. This is
//! Hylla's one untrusted-input boundary in `hylla-findings`: external scanners
//! (and, on the ingest surface, untrusted repos) hand us SARIF we did not
//! author, so a malformed log must be a rejection, not a crash.
//!
//! Raw `&[u8]` (not an `arbitrary`-derived type) is deliberate: the serde
//! deserializer IS the surface we are hardening, so libfuzzer's mutator drives
//! it directly on bytes rather than on a pre-parsed structure.

use libfuzzer_sys::fuzz_target;
use serde_sarif::sarif::Sarif;

use hylla_findings::from_sarif;

fuzz_target!(|data: &[u8]| {
    // Non-JSON / non-SARIF bytes are an expected rejection, not a bug — only
    // a successful deserialize reaches `from_sarif`, the code we harden.
    if let Ok(sarif) = serde_json::from_slice::<Sarif>(data) {
        // Result intentionally dropped: the property is "does not panic/OOM",
        // and both the `Ok(Vec<Finding>)` and typed `SarifError` arms satisfy
        // it. Any panic here is the fuzzer-caught defect.
        let _ = from_sarif(&sarif);
    }
});
