//! Drift taxonomy: Hylla-typed wrappers over bage's two drift judgments —
//! `region::resolve`'s per-region OCC classification (`Exact` / `Shifted` /
//! `Conflict` / `Ambiguous`) and `edit::check_drift`'s whole-file
//! classification (`Valid` / `WhitespaceOnly` / `Real`).
//!
//! Both judgments already exist in bage; this module exists so
//! `hylla-gdd` callers branch on a local [`RegionReject`] enum instead of
//! pattern-matching bage's string `reason` field (SPEC error-handling
//! discipline: typed variants, never string-match). `bage::edit::DriftStatus`
//! is re-exported as-is — a second Hylla-only enum with the same three
//! variants would be pure duplication, not abstraction.

pub use bage::edit::DriftStatus;
use bage::edit::check_drift;
use bage::hashing::Hasher;
use bage::parser::{Lang, ParseError, ParserPort};
use bage::region::{self, Region, ResolveError, ResolveStatus};
use hylla_model::Locator;
use thiserror::Error;

/// A hard reject from resolving a region-anchored edit against live bytes.
///
/// Both variants mean bage could not place the edit unambiguously and
/// refused to guess (SPEC §8.3/§8.4): `Conflict` when the region's content
/// itself changed (zero CST nodes still hash to `region_hash`), `Ambiguous`
/// when more than one live node now shares that hash. `Parse` is included
/// because a live file that no longer parses at all cannot be resolved
/// either — it is conflict-class, not a distinct taxonomy bucket.
#[derive(Debug, Error)]
pub enum RegionReject {
    /// No live node's bytes hash to the region's `region_hash` — the
    /// region's own content drifted.
    #[error("region_hash no longer matches any node in {path:?}: {hash}")]
    Conflict { path: String, hash: String },
    /// More than one live node hashes to `region_hash` — identical twins
    /// bage refuses to guess between.
    #[error("region_hash matches {count} nodes in {path:?}: {hash}")]
    Ambiguous {
        path: String,
        hash: String,
        count: usize,
    },
    /// The live file failed to parse at all under `lang`.
    #[error("parse {path:?} ({lang}) while resolving region: {source}")]
    Parse {
        path: String,
        lang: Lang,
        #[source]
        source: ParseError,
    },
    /// The region's own byte range was invalid (inverted or negative) —
    /// a caller bug, not a drift condition, but surfaced the same way since
    /// it also blocks resolution.
    #[error("region {path:?} byte range [{start}:{end}] is invalid")]
    InvalidRange { path: String, start: i64, end: i64 },
}

impl From<ResolveError> for RegionReject {
    fn from(err: ResolveError) -> Self {
        match err {
            ResolveError::Conflict { path, hash } => RegionReject::Conflict { path, hash },
            ResolveError::Ambiguous { path, hash, count } => {
                RegionReject::Ambiguous { path, hash, count }
            }
            ResolveError::Parse { path, source } => RegionReject::Parse {
                lang: Lang::for_path(&path),
                path,
                source,
            },
            ResolveError::InvalidRange { path, start, end } => {
                RegionReject::InvalidRange { path, start, end }
            }
        }
    }
}

/// Resolves `region` against `live` bytes, returning the byte range to
/// apply the edit at plus the [`ResolveStatus`] that got it there.
///
/// A `Shifted` result carries the NEW offset the caller must edit at
/// (bage never returns the stale one) — an `Exact` result carries the
/// region's original offset unchanged. `Conflict`/`Ambiguous`/parse
/// failures come back as a typed [`RegionReject`], never a silent guess.
pub fn classify_region(
    parser: &dyn ParserPort,
    lang: Lang,
    live: &[u8],
    region: &Region,
) -> Result<(usize, usize, ResolveStatus), RegionReject> {
    region::resolve(parser, lang, live, region).map_err(RegionReject::from)
}

/// Classifies a [`Locator`]'s whole-file drift against `live` bytes: raw
/// bytes match ⇒ [`DriftStatus::Valid`], only the normalized bytes match ⇒
/// [`DriftStatus::WhitespaceOnly`], neither match ⇒ [`DriftStatus::Real`].
///
/// This is the whole-FILE classification (distinct from
/// [`classify_region`]'s per-region OCC judgment): a caller uses it to tell
/// "this file has any drift at all" apart from "this file changed only its
/// whitespace" before deciding whether a region-level resolve is even worth
/// attempting.
pub fn classify_file_drift(hasher: &dyn Hasher, live: &[u8], locator: &Locator) -> DriftStatus {
    check_drift(
        hasher,
        live,
        locator.file_raw_hash.as_str(),
        locator.file_norm_hash.as_str(),
    )
}

#[cfg(test)]
mod tests {
    use bage::hashing::XxHasher;
    use bage::parser::Adapter;
    use bage::region::hash_region;
    use pretty_assertions::assert_eq;

    use super::*;

    fn byte_region(path: &str, src: &[u8], start: usize, end: usize) -> Region {
        Region {
            path: path.to_string(),
            start_byte: start as i64,
            end_byte: end as i64,
            region_hash: hash_region(src, start, end),
            ..Default::default()
        }
    }

    /// Pins the bage/Hylla xxHash64 cross-system parity vectors directly
    /// against the hasher this module's `classify_file_drift` uses, so a
    /// future bage bump that silently changes the digest format is caught
    /// here rather than downstream in a live GDD edit.
    #[test]
    fn xxhash_parity_vectors_match_bage() {
        let h = XxHasher;
        assert_eq!(bage::hashing::raw_hash(&h, b""), "ef46db3751d8e999");
        assert_eq!(
            bage::hashing::raw_hash(&h, b"hello world\n"),
            "5215e13b207d6d8c"
        );
    }

    #[test]
    fn exact_region_resolves_at_its_own_offset() {
        let a = Adapter::new();
        let src = b"package main\n\nfunc f() {}\n";
        let r = byte_region("m.go", src, 14, 25);

        let (s, e, status) = classify_region(&a, Lang::Go, src, &r).unwrap();

        assert_eq!((s, e, status), (14, 25, ResolveStatus::Exact));
    }

    #[test]
    fn shifted_region_resolves_at_the_new_offset_not_the_stale_one() {
        let a = Adapter::new();
        let old = b"package main\n\nfunc f() {}\n";
        let r = byte_region("m.go", old, 14, 25); // "func f() {}" in `old`

        // A concurrent edit prepended an import, shifting the function to a
        // different byte offset without changing its content.
        let live = b"package main\n\nimport \"os\"\n\nfunc f() {}\n";
        let (s, e, status) = classify_region(&a, Lang::Go, live, &r).unwrap();

        assert_eq!(status, ResolveStatus::Shifted);
        assert_ne!((s, e), (14, 25), "must proceed at the NEW offset");
        assert_eq!(&live[s..e], b"func f() {}");
    }

    #[test]
    fn conflict_when_region_content_changed_is_a_typed_hard_reject() {
        let a = Adapter::new();
        let old = b"package main\n\nfunc f() {}\n";
        let r = byte_region("m.go", old, 14, 25);
        let live = b"package main\n\nfunc g() { panic(1) }\n";

        let err = classify_region(&a, Lang::Go, live, &r).unwrap_err();

        assert!(matches!(err, RegionReject::Conflict { .. }));
    }

    #[test]
    fn ambiguous_twins_are_a_typed_hard_reject() {
        let a = Adapter::new();
        // Two byte-identical lines in text mode: two "line" nodes share one
        // content hash at different offsets.
        let old = b"dup\nother\n";
        let r = byte_region("t.txt", old, 0, 4); // "dup\n"
        let live = b"x\ndup\nmid\ndup\n";

        let err = classify_region(&a, Lang::Text, live, &r).unwrap_err();

        assert!(matches!(err, RegionReject::Ambiguous { count: 2, .. }));
    }

    #[test]
    fn classify_file_drift_reports_valid_whitespace_only_and_real() {
        let h = XxHasher;
        let original = b"fn main() {}\n";
        let raw = bage::hashing::raw_hash(&h, original);
        let norm = bage::hashing::norm_hash(&h, original);
        let locator = test_locator(&raw, &norm);

        assert_eq!(
            classify_file_drift(&h, original, &locator),
            DriftStatus::Valid
        );

        let whitespace_only = b"fn main() {}   \n"; // trailing spaces strip on normalize
        assert_ne!(
            bage::hashing::raw_hash(&h, whitespace_only),
            raw,
            "fixture must actually change raw bytes"
        );
        assert_eq!(
            classify_file_drift(&h, whitespace_only, &locator),
            DriftStatus::WhitespaceOnly
        );

        let real_change = b"fn main() { panic!() }\n";
        assert_eq!(
            classify_file_drift(&h, real_change, &locator),
            DriftStatus::Real
        );
    }

    /// Builds a minimal [`Locator`] carrying only the two file-level hashes
    /// `classify_file_drift` reads — the byte-range fields are irrelevant to
    /// this whole-file check, so they are filled with harmless zeros.
    fn test_locator(raw: &str, norm: &str) -> Locator {
        use camino::Utf8PathBuf;
        use hylla_model::HashHex;

        Locator {
            file_path: Utf8PathBuf::from("src/main.rs"),
            start_byte: 0,
            end_byte: 0,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse(raw).unwrap(),
            file_norm_hash: HashHex::parse(norm).unwrap(),
        }
    }
}
