//! PDF hostile-input pre-parse gate caps, resolved through the ONE config
//! cascade (SPEC §12.24; HYLLA.md trust-boundary "pdfium hostile-PDF class").
//!
//! The pure-Rust structural gate in `hylla-doc` (unit P1a) rejects oversized
//! files, object/page-count blow-ups, deep nesting, and decompression bombs so
//! that rejected bytes are never parsed — pdfium's parser is the attack surface
//! these caps keep hostile input away from, while the native library itself is
//! bound and its process-global initialised earlier, when the loader is
//! constructed. P1a shipped the caps as in-code `MAX_*`
//! constants; P2 lifts them into the cascade so an operator can tune them
//! per corpus (defaults < TOML < env), each value carrying [`Provenance`]
//! for `hylla config show`-style diagnostics.
//!
//! Caps are ALWAYS ON. There is deliberately NO `0 = unlimited` escape:
//! a zero, negative, or non-integer value is a loud, typed
//! [`ConfigError::InvalidCap`] / [`ConfigError::Deserialize`], never a
//! silently-disabled ceiling — disabling the gate must be an explicit code
//! change, not a stray config typo (SPEC §1.1.22 NO SILENT CAPS).
//!
//! `hylla-config` owns the *config-side* struct; it does NOT depend on
//! `hylla-doc` (that would be a crate cycle — `hylla-doc` reads config, not
//! the reverse). The field names here mirror `hylla_doc::gate::PdfGateCaps`
//! one-for-one so a follow-up can map each `.value` into that plain struct
//! (`usize::try_from` for the byte/count caps, `u64` for the ratio) and pass
//! it to the gate ctor. Widths are `u64` here so the config layer never
//! carries a platform-dependent `usize`.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Built-in default layer for the six PDF-gate caps, mirroring the P1a
/// `hylla_doc::gate` `MAX_*` constants (256 MiB / 1e6 objects / depth 32 /
/// 100× ratio / 1 GiB total inflate / 10 000 pages).
///
/// Binaries fold this into their defaults layer so a fresh checkout has the
/// caps present (a missing cap is a fail-loud [`ConfigError::MissingKey`] —
/// the gate cannot run without a ceiling). Until `hylla-doc` consumes this
/// cascade, these numbers are the config-side source of truth and MUST stay
/// in lockstep with `hylla_doc::gate::MAX_*` (divergence = QA finding).
pub const PDF_GATE_DEFAULTS_TOML: &str = "\
[doc.pdf_gate]
max_file_bytes = 268435456
max_object_count = 1000000
max_nesting_depth = 32
max_decompression_ratio = 100
max_total_decompressed = 1073741824
max_pages = 10000
";

/// The six resolved PDF-gate caps, each paired with the cascade layer that
/// supplied it.
///
/// Field names mirror `hylla_doc::gate::PdfGateCaps` so mapping to the
/// consumer struct is mechanical; every field is a positive-validated
/// [`Resolved<u64>`] (see [`resolve_pdf_gate_caps`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfGateCaps {
    /// Max raw file size (bytes) accepted before any parse.
    pub max_file_bytes: Resolved<u64>,
    /// Max indirect-object count.
    pub max_object_count: Resolved<u64>,
    /// Max structural nesting depth (arrays/dicts within one object).
    pub max_nesting_depth: Resolved<u64>,
    /// Max per-stream decompression expansion ratio (decompressed ÷ raw).
    pub max_decompression_ratio: Resolved<u64>,
    /// Absolute running decompressed-byte budget across all streams.
    pub max_total_decompressed: Resolved<u64>,
    /// Max page count.
    pub max_pages: Resolved<u64>,
}

/// Dotted cascade keys for the six caps, resolved in declaration order.
const KEYS: [&str; 6] = [
    "doc.pdf_gate.max_file_bytes",
    "doc.pdf_gate.max_object_count",
    "doc.pdf_gate.max_nesting_depth",
    "doc.pdf_gate.max_decompression_ratio",
    "doc.pdf_gate.max_total_decompressed",
    "doc.pdf_gate.max_pages",
];

/// Resolve one cap key to a positive `u64`, keeping provenance.
///
/// Resolves as `i64` first so the "always on, no `0 = unlimited`" rule is a
/// loud [`ConfigError::InvalidCap`] on a zero/negative value (a raw
/// `resolve::<u64>` would reject a negative as a generic `Deserialize` that
/// hides *which* rule was broken). A non-integer TOML/env value still surfaces
/// as the typed [`ConfigError::Deserialize`] the cascade already produces, and
/// an absent key as [`ConfigError::MissingKey`] — every failure mode typed.
fn resolve_cap(cascade: &Cascade, key: &str) -> Result<Resolved<u64>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    if raw.value <= 0 {
        return Err(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        });
    }
    Ok(Resolved {
        // Non-negative i64 -> u64 is total and lossless.
        value: raw.value as u64,
        provenance: raw.provenance,
    })
}

/// Resolve all six PDF-gate caps from `cascade`, fail-loud + provenance-tracked.
///
/// Every cap MUST be present (`MissingKey`) and a positive integer
/// (`InvalidCap` on zero/negative, `Deserialize` on non-integer) — caps are
/// always on. Returns the caps only if all six resolve cleanly.
pub fn resolve_pdf_gate_caps(cascade: &Cascade) -> Result<PdfGateCaps, ConfigError> {
    Ok(PdfGateCaps {
        max_file_bytes: resolve_cap(cascade, KEYS[0])?,
        max_object_count: resolve_cap(cascade, KEYS[1])?,
        max_nesting_depth: resolve_cap(cascade, KEYS[2])?,
        max_decompression_ratio: resolve_cap(cascade, KEYS[3])?,
        max_total_decompressed: resolve_cap(cascade, KEYS[4])?,
        max_pages: resolve_cap(cascade, KEYS[5])?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn defaults_cascade() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(PDF_GATE_DEFAULTS_TOML).expect("valid defaults toml"));
        c
    }

    #[test]
    fn defaults_layer_resolves_all_six_caps_with_default_provenance() {
        let caps = resolve_pdf_gate_caps(&defaults_cascade()).expect("all caps resolve");

        assert_eq!(caps.max_file_bytes.value, 268_435_456);
        assert_eq!(caps.max_object_count.value, 1_000_000);
        assert_eq!(caps.max_nesting_depth.value, 32);
        assert_eq!(caps.max_decompression_ratio.value, 100);
        assert_eq!(caps.max_total_decompressed.value, 1_073_741_824);
        assert_eq!(caps.max_pages.value, 10_000);

        // Every cap carries its originating layer.
        assert_eq!(caps.max_file_bytes.provenance, Provenance::Default);
        assert_eq!(caps.max_pages.provenance, Provenance::Default);
    }

    #[test]
    fn config_defaults_mirror_hylla_doc_gate_constants() {
        // Lockstep guard (P1a `hylla_doc::gate::MAX_*`): divergence here means
        // the config-side source of truth drifted from the gate's in-code
        // fallback — a QA finding until hylla-doc consumes this cascade.
        let caps = resolve_pdf_gate_caps(&defaults_cascade()).unwrap();
        assert_eq!(caps.max_file_bytes.value, 268_435_456, "MAX_FILE_BYTES");
        assert_eq!(caps.max_object_count.value, 1_000_000, "MAX_OBJECT_COUNT");
        assert_eq!(caps.max_nesting_depth.value, 32, "MAX_NESTING_DEPTH");
        assert_eq!(
            caps.max_decompression_ratio.value, 100,
            "MAX_DECOMPRESSION_RATIO"
        );
        assert_eq!(
            caps.max_total_decompressed.value, 1_073_741_824,
            "MAX_TOTAL_DECOMPRESSED"
        );
        assert_eq!(caps.max_pages.value, 10_000, "MAX_PAGES");
    }

    #[test]
    fn toml_file_layer_overrides_a_cap_and_reports_file_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[doc.pdf_gate]\nmax_pages = 500\n").unwrap();

        let mut c = defaults_cascade();
        c.push(Layer::from_file(&path).unwrap());
        let caps = resolve_pdf_gate_caps(&c).unwrap();

        assert_eq!(caps.max_pages.value, 500);
        assert!(matches!(caps.max_pages.provenance, Provenance::File(_)));
        // untouched caps still fall through to the default layer
        assert_eq!(caps.max_file_bytes.value, 268_435_456);
        assert_eq!(caps.max_file_bytes.provenance, Provenance::Default);
    }

    #[test]
    fn env_layer_overrides_a_cap_and_reports_env_provenance() {
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_DOC__PDF_GATE__MAX_OBJECT_COUNT".to_owned(),
                "42".to_owned(),
            )]
            .into_iter(),
        ));
        let caps = resolve_pdf_gate_caps(&c).unwrap();

        assert_eq!(caps.max_object_count.value, 42);
        assert_eq!(
            caps.max_object_count.provenance,
            Provenance::Env("HYLLA_DOC__PDF_GATE__MAX_OBJECT_COUNT".to_owned())
        );
    }

    #[test]
    fn zero_cap_is_a_loud_invalid_cap_never_unlimited() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(&PDF_GATE_DEFAULTS_TOML.replace("max_pages = 10000", "max_pages = 0"))
                .unwrap(),
        );

        let err = resolve_pdf_gate_caps(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == "doc.pdf_gate.max_pages" && value == 0)
        );
    }

    #[test]
    fn negative_cap_is_a_loud_invalid_cap() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &PDF_GATE_DEFAULTS_TOML
                    .replace("max_file_bytes = 268435456", "max_file_bytes = -1"),
            )
            .unwrap(),
        );

        let err = resolve_pdf_gate_caps(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == "doc.pdf_gate.max_file_bytes" && value == -1)
        );
    }

    #[test]
    fn non_integer_cap_is_a_loud_deserialize_error() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &PDF_GATE_DEFAULTS_TOML
                    .replace("max_nesting_depth = 32", "max_nesting_depth = 3.5"),
            )
            .unwrap(),
        );

        let err = resolve_pdf_gate_caps(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::Deserialize { key, .. } if key == "doc.pdf_gate.max_nesting_depth")
        );
    }

    #[test]
    fn absent_cap_is_a_loud_missing_key() {
        // A defaults layer with one cap dropped entirely.
        let toml = "[doc.pdf_gate]\nmax_file_bytes = 268435456\n";
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).unwrap());

        let err = resolve_pdf_gate_caps(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::MissingKey(key) if key == "doc.pdf_gate.max_object_count")
        );
    }
}
