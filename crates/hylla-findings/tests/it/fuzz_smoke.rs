//! Stable-lane replay of the AF1 fuzz corpus (no nightly, no libfuzzer).
//!
//! The deep fuzzer lives in the self-excluded `fuzz/` crate and only runs on
//! nightly under `cargo +nightly fuzz run`. To keep its findings enforced in
//! ordinary CI, this test replays every committed corpus/regression seed
//! through the *exact same* pipeline the fuzz target drives —
//! `serde_json::from_slice::<Sarif>` then [`from_sarif`] — and asserts the
//! boundary terminates (typed `Ok`/`SarifError`) without panicking. A crash
//! the fuzzer minimizes gets dropped into `fuzz/corpus/sarif_parse/` and this
//! test locks the fix on the stable toolchain forever after, at zero new
//! toolchain cost.

use std::fs;
use std::path::PathBuf;

use hylla_findings::from_sarif;
use serde_sarif::sarif::Sarif;

/// The committed corpus directory shared with the `fuzz/` crate's target.
fn corpus_dir() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package"))
        .join("fuzz/corpus/sarif_parse")
}

/// Mirrors `fuzz/fuzz_targets/sarif_parse.rs` byte-for-byte: only a successful
/// deserialize reaches `from_sarif`, and every outcome must be a non-panicking
/// typed result. Returns whether the seed produced a parseable SARIF, so the
/// caller can prove the corpus actually exercises the deep (`from_sarif`) arm
/// and not just serde rejections.
fn replay(bytes: &[u8]) -> bool {
    match serde_json::from_slice::<Sarif>(bytes) {
        Ok(sarif) => {
            // Both arms satisfy the "no panic/OOM" property under test; the
            // result is intentionally dropped, exactly like the fuzz target.
            let _ = from_sarif(&sarif);
            true
        }
        Err(_) => false,
    }
}

/// Every committed seed replays through the parse boundary without panicking,
/// and at least the two real scanner fixtures reach `from_sarif` — so this is
/// genuine deep-path coverage, not an all-rejections false PASS.
#[test]
fn every_corpus_seed_replays_without_panic() {
    let dir = corpus_dir();
    let entries: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|err| panic!("corpus dir {} must exist: {err}", dir.display()))
        .map(|entry| entry.expect("readable corpus entry").path())
        .filter(|path| path.is_file())
        .collect();

    assert!(
        !entries.is_empty(),
        "corpus {} must carry committed seeds",
        dir.display()
    );

    let mut parsed = 0usize;
    for path in &entries {
        let bytes = fs::read(path)
            .unwrap_or_else(|err| panic!("seed {} must be readable: {err}", path.display()));
        if replay(&bytes) {
            parsed += 1;
        }
    }

    assert!(
        parsed >= 2,
        "expected >=2 seeds to parse into SARIF and exercise from_sarif, got {parsed} of {}",
        entries.len()
    );
}

/// The two real scanner captures are present as seeds and both ingest into
/// falsifiable findings — locking the "seed corpus from real fixtures"
/// acceptance and guaranteeing the fuzzer starts from real-world SARIF shapes.
#[test]
fn real_fixture_seeds_are_present_and_ingest() {
    let dir = corpus_dir();
    for name in ["osv_scanner_real.json", "zizmor_real.json"] {
        let bytes = fs::read(dir.join(name))
            .unwrap_or_else(|err| panic!("real seed {name} must be committed: {err}"));
        let sarif: Sarif = serde_json::from_slice(&bytes)
            .unwrap_or_else(|err| panic!("{name} is valid SARIF: {err}"));
        let findings = from_sarif(&sarif)
            .unwrap_or_else(|err| panic!("{name} ingests to falsifiable findings: {err}"));
        assert!(!findings.is_empty(), "{name} must yield >=1 finding");
        for finding in &findings {
            finding
                .validate()
                .expect("every ingested finding stays falsifiable");
        }
    }
}
