//! G4 — anchor-contract parity lock (docs/archive/GDD_GAP_INVENTORY.md row G4).
//!
//! Cross-crate lock: every Hylla-produced locator hash (`hylla-ingest`
//! whole-file + block hashes, `hylla-gdd`'s bage-facing `Region`/`FileAnchor`
//! conversions) must byte-for-byte equal an independently-computed
//! `bage::hashing`/`bage::region` value over the HYLLA_NODE_CONTRACT.md §4
//! edge cases: CRLF, single/double leading BOM, trailing horizontal
//! whitespace, and a `\r`-split BOM run (the fuzz-discovered idempotency
//! case — BOM stripping must run AFTER `\r` removal or `EF BB \r BF`
//! re-forms a leading BOM post-strip).
//!
//! Contract verified live 2026-07-12 against
//! `raw.githubusercontent.com/hylla-io/bage/main/HYLLA_NODE_CONTRACT.md` §4:
//! xxHash64, `{:016x}` (16-char zero-padded lowercase hex); normalization
//! order = CR-strip → trailing-ws-strip → strip ALL consecutive leading BOMs
//! (last, on the CR-free output). Hylla never reimplements this — it always
//! calls `bage::hashing`/`bage::region` directly (`hylla-ingest/src/
//! parser.rs:19,145,147,155`, `hylla-gdd/src/{coordinator,reingest}.rs`) —
//! so today's parity holds by construction; this suite exists to CATCH a
//! future regression (e.g. a hand-rolled normalization creeping in, or a
//! bage bump that silently changes the digest format) rather than to prove
//! something currently false.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::normalize::normalize;
use bage::region::hash_region;
use camino::Utf8PathBuf;
use hylla_gdd::resolve::{locator_to_anchor, locator_to_region};
use hylla_ingest::FileParser;
use tempfile::TempDir;

/// Asserts `h` is exactly the contract's digest shape: 16 ASCII hex chars,
/// lowercase only (§4 "16-character zero-padded lowercase hex" — width and
/// case are both load-bearing, not incidental).
fn assert_hex16(h: &str) {
    assert_eq!(h.len(), 16, "digest {h:?} is not 16 chars wide");
    assert!(
        h.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "digest {h:?} is not lowercase hex"
    );
}

/// Writes `bytes` verbatim (no text-mode transcoding) to `name` under a
/// fresh temp dir and returns its path.
fn write_fixture(dir: &TempDir, name: &str, bytes: &[u8]) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(dir.path().join(name)).expect("utf8 temp path");
    std::fs::write(&path, bytes).expect("write fixture bytes verbatim");
    path
}

/// The §4 edge-case matrix: name, raw fixture bytes. `.txt` extension (see
/// call sites) routes every fixture through bage's line-block text
/// fallback, so block segmentation is deterministic and independent of any
/// particular tree-sitter grammar — the hash parity under test is
/// grammar-agnostic.
fn edge_case_fixtures() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("plain", b"line one\nline two\n"),
        ("crlf", b"line one\r\nline two\r\n"),
        ("single_bom", b"\xEF\xBB\xBFline one\nline two\n"),
        (
            "double_bom",
            b"\xEF\xBB\xBF\xEF\xBB\xBFline one\nline two\n",
        ),
        ("trailing_ws", b"line one   \nline two\t\n"),
        // `\r`-split BOM: CR-stripping first collapses `EF BB \r BF` into a
        // fresh leading BOM, which the (last) BOM-strip step must then
        // remove — the ordering invariant bage's normalize.rs fuzzes.
        ("bom_cr_interleave", b"\xEF\xBB\r\xBFline one\nline two\n"),
        // Combined: double BOM + CRLF + trailing ws all in one input.
        (
            "combined",
            b"\xEF\xBB\xBF\xEF\xBB\xBFline one  \r\nline two\t\r\n",
        ),
        // bage's own Go-parity vector (HYLLA_NODE_CONTRACT.md cross-system
        // pin) — kept here too so this suite alone (without cross-
        // referencing hylla-ingest's copy) still locks it.
        ("go_parity_v4", b"a \t\r\nb\r\n\xEF\xBB\xBFc  \n"),
    ]
}

/// `hylla-ingest::FileParser::parse_file`'s whole-file `file_raw_hash`/
/// `file_norm_hash` must equal `bage::hashing::{raw_hash,norm_hash}`
/// computed directly over the same bytes, for every §4 edge case.
#[test]
fn ingest_whole_file_hashes_match_bage_across_edge_cases() {
    let dir = TempDir::new().expect("temp dir");
    let parser = FileParser::new();
    let hasher = XxHasher;

    for (name, bytes) in edge_case_fixtures() {
        let path = write_fixture(&dir, &format!("{name}.txt"), bytes);
        let parsed = parser.parse_file(&path).unwrap_or_else(|e| {
            panic!("parse fixture {name}: {e}");
        });

        let want_raw = raw_hash(&hasher, bytes);
        let want_norm = norm_hash(&hasher, bytes);

        assert_hex16(parsed.file_raw_hash.as_str());
        assert_hex16(parsed.file_norm_hash.as_str());
        assert_eq!(
            parsed.file_raw_hash.as_str(),
            want_raw,
            "raw hash diverged from bage::hashing::raw_hash for case {name}"
        );
        assert_eq!(
            parsed.file_norm_hash.as_str(),
            want_norm,
            "norm hash diverged from bage::hashing::norm_hash for case {name}"
        );
    }
}

/// Every block-level `region_hash` `hylla-ingest` attaches to a `Locator`
/// must equal `bage::region::hash_region` recomputed independently over the
/// same file bytes + byte range, for every §4 edge case.
#[test]
fn ingest_block_region_hashes_match_bage_across_edge_cases() {
    let dir = TempDir::new().expect("temp dir");
    let parser = FileParser::new();

    for (name, bytes) in edge_case_fixtures() {
        let path = write_fixture(&dir, &format!("{name}.txt"), bytes);
        let parsed = parser.parse_file(&path).unwrap_or_else(|e| {
            panic!("parse fixture {name}: {e}");
        });
        assert!(
            !parsed.blocks.is_empty(),
            "text fallback must yield at least one line block for case {name}"
        );
        for block in &parsed.blocks {
            let want = hash_region(
                bytes,
                block.locator.start_byte as usize,
                block.locator.end_byte as usize,
            );
            assert_hex16(block.locator.region_hash.as_str());
            assert_eq!(
                block.locator.region_hash.as_str(),
                want,
                "region_hash diverged from bage::region::hash_region for case {name} block {:?}",
                block.name
            );
        }
    }
}

/// `hylla-gdd::resolve::{locator_to_region,locator_to_anchor}` — the seam
/// that hands a Hylla-computed `Locator` back to bage's `Session::prepare`
/// — must carry every hash field across losslessly (SPEC: "no
/// recomputation happens here"). Locks that claim against silent drift
/// (e.g. a future edit to those conversions that normalizes/re-derives
/// instead of copying) across the same edge-case matrix.
#[test]
fn gdd_locator_to_bage_conversions_preserve_ingest_hashes() {
    let dir = TempDir::new().expect("temp dir");
    let parser = FileParser::new();

    for (name, bytes) in edge_case_fixtures() {
        let path = write_fixture(&dir, &format!("{name}.txt"), bytes);
        let parsed = parser.parse_file(&path).unwrap_or_else(|e| {
            panic!("parse fixture {name}: {e}");
        });
        for block in &parsed.blocks {
            let region = locator_to_region(&block.locator);
            let anchor = locator_to_anchor(&block.locator);

            assert_eq!(
                region.region_hash,
                block.locator.region_hash.as_str(),
                "locator_to_region dropped/altered region_hash for case {name}"
            );
            assert_eq!(
                anchor.raw_hash,
                block.locator.file_raw_hash.as_str(),
                "locator_to_anchor dropped/altered raw_hash for case {name}"
            );
            assert_eq!(
                anchor.norm_hash,
                block.locator.file_norm_hash.as_str(),
                "locator_to_anchor dropped/altered norm_hash for case {name}"
            );
            assert_hex16(&region.region_hash);
            assert_hex16(&anchor.raw_hash);
            assert_hex16(&anchor.norm_hash);
        }
    }
}

/// Contract §4 idempotency: normalizing already-normalized bytes is a
/// fixpoint. Locks the specific ordering invariant bage's normalize.rs
/// documents as fuzz-discovered — BOM-strip must run last, after CR
/// removal, or a `\r`-split BOM re-forms post-strip and idempotency breaks.
/// Exercised directly against `bage::normalize::normalize` (not
/// reimplemented on the Hylla side) over the double-BOM and interleave
/// cases explicitly, plus the full edge-case matrix.
#[test]
fn normalize_is_idempotent_across_edge_cases_incl_double_bom() {
    for (name, bytes) in edge_case_fixtures() {
        let once = normalize(bytes);
        let twice = normalize(&once);
        assert_eq!(once, twice, "normalize not idempotent for case {name}");
        assert!(
            !once.starts_with(b"\xEF\xBB\xBF"),
            "normalized output for case {name} still starts with a BOM"
        );
    }
}
