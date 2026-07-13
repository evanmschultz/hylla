//! Shared whole-file [`Locator`] derivation for the three flat
//! build-surface walkers ([`super::gh_actions`], [`super::dockerfile`],
//! [`super::lockfile`]): each mints one node per matched file with no
//! sub-file structure to anchor a narrower span to, so all three need the
//! same start-at-origin/end-derived-from-`src` locator plus the
//! NEVER-DRIFT xxHash64 raw/norm/region hash triple. Single-sourced here
//! (was 3 byte-identical copies) so the hashing derivation can't drift
//! between surfaces.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::region::hash_region;
use camino::Utf8Path;
use hylla_model::{HashHex, Locator, LocatorError};

/// Builds a [`Locator`] spanning the entire file — `start_byte`/`start_line`
/// fixed at the origin, `end_*` derived from `src` itself.
pub(super) fn whole_file_locator(path: &Utf8Path, src: &[u8]) -> Result<Locator, LocatorError> {
    let hasher = XxHasher;
    // bage's XxHasher always emits a 16-char lowercase-hex xxh64 digest
    // (format!("{:016x}", ...)) — HashHex::parse cannot reject it, matching
    // the same internal invariant `crate::parser::FileParser` relies on.
    let raw = HashHex::parse(raw_hash(&hasher, src))
        .expect("bage XxHasher always emits a well-formed 16-char hex digest");
    let norm = HashHex::parse(norm_hash(&hasher, src))
        .expect("bage XxHasher always emits a well-formed 16-char hex digest");
    let region = HashHex::parse(hash_region(src, 0, src.len()))
        .expect("bage region_hash is always a well-formed 16-char hex digest");
    let end_line = src.iter().filter(|&&b| b == b'\n').count() as u32 + 1;
    let end_col = match src.iter().rposition(|&b| b == b'\n') {
        Some(i) => (src.len() - (i + 1)) as u32,
        None => src.len() as u32,
    };
    let locator = Locator {
        file_path: path.to_owned(),
        start_byte: 0,
        end_byte: src.len() as u64,
        start_line: 1,
        start_col: 0,
        end_line,
        end_col,
        region_hash: region,
        file_raw_hash: raw,
        file_norm_hash: norm,
    };
    locator.validate()?;
    Ok(locator)
}
