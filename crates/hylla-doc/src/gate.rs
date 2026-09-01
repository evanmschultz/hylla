//! Pure-Rust STRUCTURAL pre-parse gate: the hostile-PDF cheap-reject layer that
//! runs on raw bytes before those bytes reach pdfium's parser
//! (SPEC §12.24; HYLLA.md trust-boundary "pdfium hostile-PDF class").
//!
//! pdfium is a large C++ codebase parsing an adversarial format in-process; a
//! malicious PDF that reaches it can trigger memory-unsafe bugs the pure-Rust
//! layer above cannot contain. This gate is the first, cheapest line of
//! defence: it parses only with pure-Rust [`lopdf`] and rejects the obvious
//! hostile shapes (oversized files, object-count / page-count / nesting
//! blow-ups, decompression bombs) with a TYPED, fail-loud error that always
//! names both the cap and the observed value — NO silent caps
//! (SPEC §1.1.22). Only a PDF that survives the gate is handed to pdfium: the
//! guarantee is that rejected bytes are never parsed, which is the property
//! that matters because the parser is the attack surface. The native library
//! is bound and its process-global initialised when
//! [`crate::loader::PdfiumDocLoader`] is constructed, before any PDF byte is
//! read, so library residency is outside this gate's reach and is not the
//! hazard.
//!
//! It ALSO surfaces non-fatal *phishing/exfil* signals ([`PdfGateWarning`]) in
//! the same single parse (zero extra work): JavaScript, auto-run actions,
//! `/Launch`, embedded files, rich media, XFA, AcroForm, encryption. These
//! NEVER block on their own — `pdfium-render` executes no JavaScript and takes
//! no document actions, so their only value is as reportable signal for the
//! caller/agent, carried out on [`GateReport`].
//!
//! Caps are checked cheap→expensive so a hostile file dies at the smallest
//! possible cost: raw file size (no parse at all) → parse → object count →
//! page count → structural nesting → decompression bombs (actual inflate).
//!
//! Default caps follow the norms used by hardened PDF tooling — Didier
//! Stevens' `pdfid.py` / `pdf-parser.py` treat these same object names as the
//! triage surface, and `pdfcpu`'s validator bounds object/page counts and
//! stream expansion similarly; the concrete numbers here are conservative
//! ceilings well above any legitimate document.

use lopdf::{DecompressError, Document, LoadOptions, Object};

/// Maximum raw file size accepted, in bytes (256 MiB). Above this a file is
/// rejected without any parse — the cheapest possible reject. 256 MiB is far
/// above a legitimate paper/report yet bounds the worst-case input handed to
/// the (bounded) decompression walk below.
pub const MAX_FILE_BYTES: usize = 268_435_456;

/// Maximum number of indirect objects. A legitimate document has thousands;
/// millions signal an object-count blow-up crafted to exhaust the parser.
pub const MAX_OBJECT_COUNT: usize = 1_000_000;

/// Maximum structural nesting depth (arrays/dictionaries within one object).
/// Deeply nested containers are a classic parser stack-exhaustion vector; 32
/// is already well beyond any real PDF's structural nesting.
pub const MAX_NESTING_DEPTH: usize = 32;

/// Maximum per-stream decompression expansion ratio (decompressed ÷ raw). A
/// FlateDecode "zip bomb" inflates a few KiB into gigabytes; 100× is generous
/// for real content while flagging pathological expansion.
pub const MAX_DECOMPRESSION_RATIO: u64 = 100;

/// Absolute per-stream decompressed-byte ceiling (1 GiB), enforced as a running
/// budget across all streams. Bounds total inflate work regardless of ratio and
/// backstops the per-stream limit passed into `lopdf`'s bomb-safe decoder.
pub const MAX_TOTAL_DECOMPRESSED: usize = 1_073_741_824;

/// Maximum page count. 10 000 pages exceeds any realistic ingested document and
/// caps page-tree traversal cost downstream in pdfium.
pub const MAX_PAGES: usize = 10_000;

/// The tunable caps the gate enforces. [`PdfGateCaps::default`] uses the
/// module's `MAX_*` constants; tests construct tighter caps to drive a specific
/// violation from a small fixture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfGateCaps {
    /// See [`MAX_FILE_BYTES`].
    pub max_file_bytes: usize,
    /// See [`MAX_OBJECT_COUNT`].
    pub max_object_count: usize,
    /// See [`MAX_NESTING_DEPTH`].
    pub max_nesting_depth: usize,
    /// See [`MAX_DECOMPRESSION_RATIO`].
    pub max_decompression_ratio: u64,
    /// See [`MAX_TOTAL_DECOMPRESSED`].
    pub max_total_decompressed: usize,
    /// See [`MAX_PAGES`].
    pub max_pages: usize,
}

impl Default for PdfGateCaps {
    fn default() -> Self {
        Self {
            max_file_bytes: MAX_FILE_BYTES,
            max_object_count: MAX_OBJECT_COUNT,
            max_nesting_depth: MAX_NESTING_DEPTH,
            max_decompression_ratio: MAX_DECOMPRESSION_RATIO,
            max_total_decompressed: MAX_TOTAL_DECOMPRESSED,
            max_pages: MAX_PAGES,
        }
    }
}

/// A fatal gate rejection. Every variant names the cap AND the observed value
/// (NO silent caps): the caller can always report exactly why a PDF was
/// refused. Ordered/checked cheap→expensive by [`gate`].
#[derive(Debug, thiserror::Error)]
pub enum PdfGateError {
    /// Raw file size exceeds [`PdfGateCaps::max_file_bytes`] — rejected before
    /// any parse.
    #[error("pdf too large: {bytes} bytes exceeds cap of {cap}")]
    TooLarge {
        /// Observed raw byte length.
        bytes: usize,
        /// The configured cap.
        cap: usize,
    },

    /// Indirect-object count exceeds [`PdfGateCaps::max_object_count`].
    #[error("pdf object count {count} exceeds cap of {cap}")]
    ObjectCountExceeded {
        /// Observed object count.
        count: usize,
        /// The configured cap.
        cap: usize,
    },

    /// Structural nesting depth exceeds [`PdfGateCaps::max_nesting_depth`].
    #[error("pdf nesting depth {depth} exceeds cap of {cap}")]
    NestingTooDeep {
        /// Observed depth at the point of rejection.
        depth: usize,
        /// The configured cap.
        cap: usize,
    },

    /// A stream's decompression expansion exceeds
    /// [`PdfGateCaps::max_decompression_ratio`], or total inflate would exceed
    /// [`PdfGateCaps::max_total_decompressed`]. `ratio` is the observed
    /// expansion (a true lower bound for the absolute-ceiling case); `cap` is
    /// [`PdfGateCaps::max_decompression_ratio`].
    #[error("pdf decompression bomb: expansion ratio {ratio} exceeds cap of {cap}")]
    DecompressionBomb {
        /// Observed (or lower-bound) decompressed ÷ raw expansion ratio.
        ratio: u64,
        /// The configured per-stream ratio cap.
        cap: u64,
    },

    /// Page count exceeds [`PdfGateCaps::max_pages`].
    #[error("pdf page count {pages} exceeds cap of {cap}")]
    PageCountExceeded {
        /// Observed page count.
        pages: usize,
        /// The configured cap.
        cap: usize,
    },

    /// The bytes did not parse as a structurally valid PDF. Wraps the pure-Rust
    /// [`lopdf`] parse error — a malformed document is rejected here, never
    /// forwarded to pdfium.
    #[error("pdf structure invalid: {0}")]
    StructureInvalid(#[from] lopdf::Error),
}

/// A non-fatal phishing/exfil signal found during the gate's single parse.
///
/// Present on [`GateReport::warnings`]; NEVER blocks a load on its own —
/// `pdfium-render` runs no JavaScript and takes no document actions, so these
/// are reportable indicators, not exploitable-in-Hylla capabilities. Ordered by
/// discriminant for deterministic reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PdfGateWarning {
    /// Embedded JavaScript (`/JS` / `/JavaScript`).
    JavaScript,
    /// Auto-run action (`/AA` additional-actions or `/OpenAction`).
    AutoAction,
    /// `/Launch` action (spawns an external program in a viewer that honours it).
    Launch,
    /// Embedded file (`/EmbeddedFile` / `/EF`) — an exfil/drop vector.
    EmbeddedFile,
    /// Rich media / multimedia annotation (`/RichMedia`).
    RichMedia,
    /// XFA form (`/XFA`).
    Xfa,
    /// Interactive AcroForm (`/AcroForm`).
    AcroForm,
    /// The document is encrypted (`/Encrypt` in the trailer).
    Encrypted,
}

/// The gate's success output: the phishing/exfil [`PdfGateWarning`]s observed.
/// An empty `warnings` means a clean document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateReport {
    /// Non-fatal signals, deduplicated and sorted for deterministic reporting.
    pub warnings: Vec<PdfGateWarning>,
}

/// Runs the structural gate over `bytes` under `caps`, cheap→expensive.
///
/// Returns [`GateReport`] (with any non-fatal [`PdfGateWarning`]s) if the PDF is
/// safe to hand to pdfium, or a typed [`PdfGateError`] naming the cap + observed
/// value on the first violation. Pure Rust: no pdfium, no native code — so a
/// rejected PDF never reaches the native parser.
///
/// # Errors
/// Any [`PdfGateError`] variant; caps are evaluated in declared order so the
/// cheapest applicable rejection wins.
pub fn gate(bytes: &[u8], caps: &PdfGateCaps) -> Result<GateReport, PdfGateError> {
    // 1. File size — cheapest possible reject: no parse at all.
    if bytes.len() > caps.max_file_bytes {
        return Err(PdfGateError::TooLarge {
            bytes: bytes.len(),
            cap: caps.max_file_bytes,
        });
    }

    // 2. Parse with pure-Rust lopdf, bounding load-time stream decode (object/
    //    xref streams decode eagerly) to the absolute ceiling so a bomb hidden
    //    in a load-time stream cannot exhaust memory before our checks run.
    let options = LoadOptions {
        max_decompressed_size: Some(caps.max_total_decompressed),
        ..Default::default()
    };
    let document = match Document::load_mem_with_options(bytes, options) {
        Ok(document) => document,
        // A load-time memory-limit hit IS a decompression bomb, not mere
        // structural invalidity — report it as such with a true lower-bound
        // ratio (>= ceiling / input size).
        Err(lopdf::Error::Decompress(DecompressError::MemoryLimitExceeded { .. })) => {
            let denom = (bytes.len() as u64).max(1);
            return Err(PdfGateError::DecompressionBomb {
                ratio: caps.max_total_decompressed as u64 / denom,
                cap: caps.max_decompression_ratio,
            });
        }
        Err(err) => return Err(PdfGateError::StructureInvalid(err)),
    };

    // 3. Object count — O(1) map length.
    let count = document.objects.len();
    if count > caps.max_object_count {
        return Err(PdfGateError::ObjectCountExceeded {
            count,
            cap: caps.max_object_count,
        });
    }

    // 4. Page count — page-tree traversal (lopdf guards reference cycles).
    let pages = document.get_pages().len();
    if pages > caps.max_pages {
        return Err(PdfGateError::PageCountExceeded {
            pages,
            cap: caps.max_pages,
        });
    }

    // 5. Structural nesting depth + warning collection in one iterative walk
    //    (iterative, not recursive: a deeply nested hostile object must not
    //    stack-overflow the very code meant to reject it).
    let mut warnings = walk_structure(&document, caps)?;

    // Encryption signal is sourced from the RAW bytes, not the parsed trailer:
    // lopdf STRIPS `/Encrypt` after a successful empty-password decrypt
    // (reader.rs), so a post-parse trailer check would miss the common case.
    // The raw `/Encrypt` token survives regardless.
    if raw_declares_encryption(bytes) {
        push_unique(&mut warnings, PdfGateWarning::Encrypted);
    }

    // 6. Decompression bombs — the most expensive check (actual inflate), last.
    check_decompression(&document, caps)?;

    warnings.sort_unstable();
    warnings.dedup();
    Ok(GateReport { warnings })
}

/// Iteratively walks every object's structure, enforcing
/// [`PdfGateCaps::max_nesting_depth`] and collecting [`PdfGateWarning`]s from
/// dictionary keys and name values. References are leaves (each referent is a
/// separate root object), so the walk cannot cycle.
fn walk_structure(
    document: &Document,
    caps: &PdfGateCaps,
) -> Result<Vec<PdfGateWarning>, PdfGateError> {
    let mut warnings: Vec<PdfGateWarning> = Vec::new();
    // Explicit stack of (object, depth): bounded, cannot overflow the thread
    // stack the way recursion on hostile nesting would.
    let mut stack: Vec<(&Object, usize)> =
        document.objects.values().map(|obj| (obj, 1usize)).collect();

    while let Some((obj, depth)) = stack.pop() {
        if depth > caps.max_nesting_depth {
            return Err(PdfGateError::NestingTooDeep {
                depth,
                cap: caps.max_nesting_depth,
            });
        }
        match obj {
            Object::Array(items) => {
                for item in items {
                    stack.push((item, depth + 1));
                }
            }
            Object::Dictionary(dict) => {
                scan_dict(dict, &mut warnings);
                for (_key, value) in dict.iter() {
                    stack.push((value, depth + 1));
                }
            }
            Object::Stream(stream) => {
                scan_dict(&stream.dict, &mut warnings);
                for (_key, value) in stream.dict.iter() {
                    stack.push((value, depth + 1));
                }
            }
            Object::Name(name) => scan_name(name, &mut warnings),
            _ => {}
        }
    }

    // Trailer isn't an indirect object but can carry `/OpenAction`-style keys —
    // scan it too. (Encryption is detected from raw bytes; see `gate`.)
    scan_dict(&document.trailer, &mut warnings);

    Ok(warnings)
}

/// Conservatively detects whether the raw bytes DECLARE encryption, by scanning
/// for the `/Encrypt` trailer token. Sourced from raw bytes (not the parsed
/// trailer) because lopdf removes `/Encrypt` after a successful empty-password
/// decrypt; the token in the original bytes always survives. A non-fatal signal
/// only, so the rare false positive (the literal bytes appearing inside an
/// uncompressed content stream) is acceptable — it never blocks a load.
fn raw_declares_encryption(bytes: &[u8]) -> bool {
    const TOKEN: &[u8] = b"/Encrypt";
    bytes.windows(TOKEN.len()).any(|w| w == TOKEN)
}

/// Flags [`PdfGateWarning`]s implied by a dictionary's KEYS (zero extra parse —
/// the dict is already in memory).
fn scan_dict(dict: &lopdf::Dictionary, warnings: &mut Vec<PdfGateWarning>) {
    if dict.has(b"JS") || dict.has(b"JavaScript") {
        push_unique(warnings, PdfGateWarning::JavaScript);
    }
    if dict.has(b"AA") || dict.has(b"OpenAction") {
        push_unique(warnings, PdfGateWarning::AutoAction);
    }
    if dict.has(b"Launch") {
        push_unique(warnings, PdfGateWarning::Launch);
    }
    if dict.has(b"EF") || dict.has(b"EmbeddedFile") || dict.has(b"EmbeddedFiles") {
        push_unique(warnings, PdfGateWarning::EmbeddedFile);
    }
    if dict.has(b"RichMedia") {
        push_unique(warnings, PdfGateWarning::RichMedia);
    }
    if dict.has(b"XFA") {
        push_unique(warnings, PdfGateWarning::Xfa);
    }
    if dict.has(b"AcroForm") {
        push_unique(warnings, PdfGateWarning::AcroForm);
    }
}

/// Flags [`PdfGateWarning`]s implied by a name VALUE, e.g. the `/S /Launch`
/// action subtype where the signal is the name, not a dictionary key.
fn scan_name(name: &[u8], warnings: &mut Vec<PdfGateWarning>) {
    match name {
        b"JavaScript" => push_unique(warnings, PdfGateWarning::JavaScript),
        b"Launch" => push_unique(warnings, PdfGateWarning::Launch),
        b"EmbeddedFile" => push_unique(warnings, PdfGateWarning::EmbeddedFile),
        b"RichMedia" => push_unique(warnings, PdfGateWarning::RichMedia),
        _ => {}
    }
}

/// Appends `warning` only if absent (keeps the pre-sort set small; final sort +
/// dedup in [`gate`] guarantees deterministic output).
fn push_unique(warnings: &mut Vec<PdfGateWarning>, warning: PdfGateWarning) {
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

/// Walks every stream, enforcing the per-stream expansion ratio and the running
/// total-decompressed budget. Each stream is decoded with lopdf's bomb-safe
/// limit set to the REMAINING budget, so a single oversized stream (or the sum)
/// fails loud rather than allocating unbounded.
fn check_decompression(document: &Document, caps: &PdfGateCaps) -> Result<(), PdfGateError> {
    let mut total: usize = 0;
    for obj in document.objects.values() {
        let Object::Stream(stream) = obj else {
            continue;
        };
        let raw = stream.content.len();
        if raw == 0 {
            continue;
        }
        let remaining = caps.max_total_decompressed - total;
        match stream.decompressed_content_with_limit(remaining) {
            Ok(data) => {
                let out = data.len();
                let ratio = out as u64 / raw as u64;
                if ratio > caps.max_decompression_ratio {
                    return Err(PdfGateError::DecompressionBomb {
                        ratio,
                        cap: caps.max_decompression_ratio,
                    });
                }
                // Bounded by `remaining`, so this can never exceed the ceiling.
                total += out;
            }
            Err(lopdf::Error::Decompress(DecompressError::MemoryLimitExceeded { .. })) => {
                // Absolute budget exhausted: a true lower-bound expansion ratio
                // (>= remaining / raw) is reported — never a silent cap.
                return Err(PdfGateError::DecompressionBomb {
                    ratio: (remaining as u64 / raw as u64).max(caps.max_decompression_ratio + 1),
                    cap: caps.max_decompression_ratio,
                });
            }
            // Not a bomb: an image/other filter lopdf can't decode (e.g.
            // DCTDecode) — we cannot measure its ratio, so we do not reject on
            // it. Swallowed deliberately: undecodable ≠ hostile.
            Err(_) => continue,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use lopdf::{Document, Object, Stream, StringFormat, dictionary};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Builds a minimal, structurally valid single-page PDF via lopdf and
    /// returns its serialized bytes. Optional `body` closure mutates the
    /// catalog/objects to inject a hostile shape or a warning signal before
    /// serialization, so each test crafts exactly the bytes it exercises.
    fn build_pdf(mutate: impl FnOnce(&mut Document, lopdf::ObjectId)) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = Stream::new(dictionary! {}, b"BT ET".to_vec());
        let content_id = doc.add_object(content);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        mutate(&mut doc, catalog_id);

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialize fixture pdf");
        bytes
    }

    #[test]
    fn valid_pdf_passes_with_no_warnings() {
        let bytes = build_pdf(|_, _| {});
        let report = gate(&bytes, &PdfGateCaps::default()).expect("valid pdf passes gate");
        assert_eq!(report.warnings, vec![]);
    }

    #[test]
    fn oversized_file_rejected_before_parse() {
        // Not even a PDF — proves the size check fires before any parse.
        let bytes = vec![0u8; 1024];
        let caps = PdfGateCaps {
            max_file_bytes: 512,
            ..Default::default()
        };
        match gate(&bytes, &caps) {
            Err(PdfGateError::TooLarge { bytes: b, cap }) => {
                assert_eq!(b, 1024);
                assert_eq!(cap, 512);
            }
            other => panic!("expected TooLarge, got {other:?}"),
        }
    }

    #[test]
    fn object_count_cap_names_cap_and_observed() {
        let bytes = build_pdf(|_, _| {});
        let caps = PdfGateCaps {
            max_object_count: 1,
            ..Default::default()
        };
        match gate(&bytes, &caps) {
            Err(PdfGateError::ObjectCountExceeded { count, cap }) => {
                assert!(count > 1, "fixture has multiple objects, got {count}");
                assert_eq!(cap, 1);
            }
            other => panic!("expected ObjectCountExceeded, got {other:?}"),
        }
    }

    #[test]
    fn page_count_cap_names_cap_and_observed() {
        let bytes = build_pdf(|_, _| {});
        let caps = PdfGateCaps {
            max_pages: 0,
            ..Default::default()
        };
        match gate(&bytes, &caps) {
            Err(PdfGateError::PageCountExceeded { pages, cap }) => {
                assert_eq!(pages, 1);
                assert_eq!(cap, 0);
            }
            other => panic!("expected PageCountExceeded, got {other:?}"),
        }
    }

    #[test]
    fn deep_nesting_rejected_without_stack_overflow() {
        // Inject a deeply nested array into the catalog so the structural walk
        // must descend it; a tight cap proves the iterative walk rejects rather
        // than recursing to overflow.
        let bytes = build_pdf(|doc, catalog_id| {
            let mut nested = Object::Array(vec![Object::Integer(0)]);
            for _ in 0..64 {
                nested = Object::Array(vec![nested]);
            }
            let catalog = doc
                .get_dictionary_mut(catalog_id)
                .expect("catalog dictionary");
            catalog.set("Deep", nested);
        });
        let caps = PdfGateCaps {
            max_nesting_depth: 8,
            ..Default::default()
        };
        match gate(&bytes, &caps) {
            Err(PdfGateError::NestingTooDeep { depth, cap }) => {
                assert!(depth > 8, "observed depth exceeds cap, got {depth}");
                assert_eq!(cap, 8);
            }
            other => panic!("expected NestingTooDeep, got {other:?}"),
        }
    }

    #[test]
    fn decompression_bomb_rejected_by_ratio() {
        // 2 MiB of zeros FlateDecode-compresses to a few KiB → ratio well over
        // 100×. Attach it as a real stream object so the gate's stream walk
        // measures its expansion.
        let bytes = build_pdf(|doc, _| {
            let mut bomb = Stream::new(dictionary! {}, vec![b'0'; 2 * 1024 * 1024]);
            bomb.compress().expect("compress bomb stream");
            assert!(
                bomb.dict.has(b"Filter"),
                "bomb stream must actually be compressed"
            );
            doc.add_object(bomb);
        });
        match gate(&bytes, &PdfGateCaps::default()) {
            Err(PdfGateError::DecompressionBomb { ratio, cap }) => {
                assert!(ratio > cap, "observed ratio {ratio} exceeds cap {cap}");
                assert_eq!(cap, MAX_DECOMPRESSION_RATIO);
            }
            other => panic!("expected DecompressionBomb, got {other:?}"),
        }
    }

    #[test]
    fn malformed_bytes_are_structure_invalid_not_panic() {
        let bytes = b"%PDF-1.4\nthis is not a real pdf body and has no xref".to_vec();
        match gate(&bytes, &PdfGateCaps::default()) {
            Err(PdfGateError::StructureInvalid(_)) => {}
            other => panic!("expected StructureInvalid, got {other:?}"),
        }
    }

    #[test]
    fn openaction_javascript_yields_exactly_those_warnings_and_still_passes() {
        let bytes = build_pdf(|doc, catalog_id| {
            let action = dictionary! {
                "S" => "JavaScript",
                "JS" => Object::String(b"app.alert('x')".to_vec(), StringFormat::Literal),
            };
            let action_id = doc.add_object(action);
            let catalog = doc
                .get_dictionary_mut(catalog_id)
                .expect("catalog dictionary");
            catalog.set("OpenAction", action_id);
        });
        let report = gate(&bytes, &PdfGateCaps::default())
            .expect("phishing signals are non-fatal — still passes");
        assert_eq!(
            report.warnings,
            vec![PdfGateWarning::JavaScript, PdfGateWarning::AutoAction],
        );
    }

    #[test]
    fn raw_encryption_token_detected_and_absent_from_clean_pdf() {
        // Detector is sourced from raw bytes precisely because lopdf strips
        // `/Encrypt` on a successful empty-password decrypt; assert both sides.
        assert!(raw_declares_encryption(
            b"trailer\n<< /Size 6 /Root 1 0 R /Encrypt 9 0 R >>\n"
        ));
        let clean = build_pdf(|_, _| {});
        assert!(!raw_declares_encryption(&clean));
    }

    #[test]
    fn clean_pdf_report_has_no_encrypted_warning() {
        let bytes = build_pdf(|_, _| {});
        let report = gate(&bytes, &PdfGateCaps::default()).expect("clean pdf passes");
        assert!(!report.warnings.contains(&PdfGateWarning::Encrypted));
    }

    /// The three doc sites describing this gate, read as production bytes.
    const GATE_DOC_SITES: [(&str, &str); 3] = [
        ("crates/hylla-doc/src/gate.rs", include_str!("gate.rs")),
        ("crates/hylla-doc/src/loader.rs", include_str!("loader.rs")),
        (
            "crates/hylla-config/src/pdf_gate.rs",
            include_str!("../../hylla-config/src/pdf_gate.rs"),
        ),
    ];

    /// Claims that overstate the gate. The library is bound and the
    /// process-global initialised at loader construction, before any PDF byte
    /// is read, so ordering the gate ahead of binding is false.
    const FALSE_ORDERING_CLAIMS: [&str; 5] = [
        "before pdfium binds",
        "before pdfium ever binds",
        "ever binds its native library",
        "never initialises on",
        "the native library is never handed",
    ];

    /// The property the gate actually supplies. Required as well as the denial
    /// above, because deleting the false claim without stating this would leave
    /// the guarantee unwritten and a denial-only lock would still pass.
    const PARSER_GUARANTEE: &str = "rejected bytes are never parsed";

    /// Comment lines as one whitespace-normalised run. Markers and line breaks
    /// are dropped so that a phrase wrapped across two lines is still one
    /// phrase.
    fn normalise<'a>(lines: impl Iterator<Item = &'a str>) -> String {
        lines
            .flat_map(|line| {
                line.trim_start_matches('/')
                    .trim_start_matches('!')
                    .split_whitespace()
            })
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    /// Comment prose over the comment lines `keep` admits. The lock reads its
    /// own file, so scanning whole sources would match the literals above and
    /// be unsatisfiable.
    fn prose(source: &str, keep: impl Fn(&str) -> bool) -> String {
        normalise(
            source
                .lines()
                .map(str::trim_start)
                .filter(|line| line.starts_with("//") && keep(line)),
        )
    }

    /// Every comment, ordinary `//` included.
    fn all_comment_prose(source: &str) -> String {
        prose(source, |_| true)
    }

    /// Lines a module doc may legally sit BEHIND: a shebang, an inner
    /// attribute, an ordinary comment, a blank.
    ///
    /// None of these is an item, so none of them ends the run this lock reads.
    /// Stopping at the first one would make an ordinary edit — adding a
    /// crate-level `allow` — read as missing documentation on a file whose
    /// documentation is intact and renders.
    fn is_preamble_line(line: &str) -> bool {
        line.is_empty()
            || line.starts_with("#!")
            || (line.starts_with("//") && !line.starts_with("//!"))
    }

    /// The file's LEADING MODULE-DOC RUN: the contiguous `//!` lines after any
    /// preamble, still before the first item.
    ///
    /// ONE RUN, never a whole-file concatenation. Joining every comment in a
    /// file lets a phrase be ASSEMBLED from fragments that are nowhere
    /// adjacent, and lets it survive on a private helper after being deleted
    /// from the documentation a reader meets — either way the lock stays green
    /// through exactly the deletion it exists to catch. Reading one contiguous
    /// run removes both: fragments in unrelated items are not in it, and a
    /// module doc is not an item's doc.
    ///
    /// BLOCK-FORM MODULE DOCUMENTATION (`/*! … */`) IS REFUSED, deliberately.
    /// It is legal Rust and this line-based predicate cannot see it, so a file
    /// written that way yields an empty run and REDS here. That is the safe
    /// direction and the reason the refusal is acceptable: the failure is loud
    /// and fixed in one line, never a silent pass. Admitting it would need
    /// comment-nesting parsing, which buys nothing while every site uses the
    /// line form.
    fn module_doc_run(source: &str) -> Vec<&str> {
        source
            .lines()
            .map(str::trim_start)
            .skip_while(|line| is_preamble_line(line))
            .take_while(|line| line.starts_with("//!"))
            .collect()
    }

    /// The leading module-doc run as one normalised string.
    fn module_doc_block(source: &str) -> String {
        normalise(module_doc_run(source).into_iter())
    }

    /// The leading module-doc run split into PARAGRAPHS, each normalised.
    ///
    /// A blank doc line ends a paragraph and a heading line is one of its own,
    /// which is what a reader sees rendered. Flattening the whole run instead
    /// lets the sentence be assembled across a boundary a reader never crosses
    /// — a heading holding all but the last word, and an unrelated paragraph
    /// holding that word, read as two separate statements and match as one.
    ///
    /// STILL A POSITION, not a judgement about prose, which is what makes it
    /// decidable without resolving items. Whether a passage AFFIRMS something
    /// is a natural-language question and no substring rule settles it: a
    /// word-list form of this check both accepted a sentence that denied the
    /// guarantee, because a comma emptied the clause it scanned, and refused a
    /// sentence that stated it, because the sentence used a withdrawing word
    /// innocently. Widening the vocabulary moves that hole rather than closing
    /// it. Deletion is the failure that actually happens here: these are our
    /// own docs in our own repo, so the hazard is a careless edit, not an
    /// author sabotaging their own documentation.
    fn module_doc_paragraphs(source: &str) -> Vec<String> {
        let mut chunks: Vec<Vec<&str>> = Vec::new();
        let mut current: Vec<&str> = Vec::new();
        for line in module_doc_run(source) {
            let body = line.trim_start_matches("//!").trim();
            if !current.is_empty() && (body.is_empty() || body.starts_with('#')) {
                chunks.push(std::mem::take(&mut current));
            }
            if body.is_empty() {
                continue;
            }
            current.push(line);
            if body.starts_with('#') {
                chunks.push(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            chunks.push(current);
        }
        chunks
            .into_iter()
            .map(|chunk| normalise(chunk.into_iter()))
            .collect()
    }

    /// The affirmative half's verdict for one site: `None` when a paragraph of
    /// the leading module doc carries the guarantee, else the message naming
    /// WHICH cause was found.
    ///
    /// The two causes are reported apart because a red that names the wrong one
    /// sends a reader to rewrite documentation that is already correct, and
    /// costs more than no red at all.
    fn affirmative_defect(path: &str, source: &str) -> Option<String> {
        let paragraphs = module_doc_paragraphs(source);
        if paragraphs.is_empty() {
            return Some(format!(
                "{path}: no module-doc run after the leading preamble — a file-level \
                 guarantee belongs in file-level documentation, and block form \
                 (`/*! */`) is not read"
            ));
        }
        if !paragraphs
            .iter()
            .any(|para| para.contains(PARSER_GUARANTEE))
        {
            return Some(format!(
                "{path}: the module doc is present, but no single paragraph of it \
                 carries the guarantee: {PARSER_GUARANTEE:?}"
            ));
        }
        None
    }

    /// WHAT THIS LOCK DECIDES: no denied ordering phrase appears in any comment
    /// in the three sites, and one paragraph of each site's LEADING MODULE-DOC
    /// RUN still contains the guarantee sentence. WHAT IT DOES NOT DECIDE:
    /// whether the prose is honest. A denial written beside the guarantee
    /// passes both halves, so a green here is a deletion tripwire and not a
    /// proof of meaning.
    #[test]
    fn gate_docs_deny_false_bind_ordering_and_state_the_parser_guarantee() {
        for (path, source) in GATE_DOC_SITES {
            let every_comment = all_comment_prose(source);
            for claim in FALSE_ORDERING_CLAIMS {
                assert!(
                    !every_comment.contains(claim),
                    "{path} claims {claim:?}; pdfium is bound and its process-global \
                     initialised at loader construction, before any PDF byte is read"
                );
            }
            if let Some(defect) = affirmative_defect(path, source) {
                panic!("{defect}");
            }
        }
    }

    /// A synthetic file in the shape of the real sites, so accept and control
    /// are decided in one run: a rule that bought the control case by refusing
    /// everything would fail the accept case here. `items` sits between the
    /// module doc and the test module, which is where a control puts prose the
    /// rule must NOT read.
    fn synthetic_site(module_doc: &str, items: &str, test_comment: &str) -> String {
        format!(
            "{module_doc}\n\n{items}pub fn f() {{}}\n\n#[cfg(test)]\nmod tests {{\n    {test_comment}\n    fn h() {{}}\n}}\n"
        )
    }

    /// Identifiers of the withdrawn negation machinery, spelled in halves so
    /// this file can search itself for them without matching its own needle.
    /// Dead machinery is worse than none: left in place it would tell the next
    /// reader the lock still weighs meaning, which is the belief that let the
    /// original false claim through review.
    ///
    /// A GUARD OVER FOUR EXACT SPELLINGS, NOT A PROOF THAT NO NEGATION
    /// ANALYSIS REMAINS: the same machinery reintroduced under new names walks
    /// straight past it. Detecting an arbitrary rename would mean deciding what
    /// code MEANS, which is the undecidable trap this whole lock exists to stay
    /// out of, so the narrow guard is kept and the claim is narrowed to match.
    const WITHDRAWN_MACHINERY: [&str; 4] = [
        concat!("GUARANTEE_", "NEGATORS"),
        concat!("GUARANTEE_", "RETRACTORS"),
        concat!("states_", "guarantee"),
        // The clause-versus-sentence split had no name of its own; this is the
        // only call shape it was ever built from.
        concat!("split_", "once"),
    ];

    #[test]
    fn affirmative_half_requires_the_guarantee_inside_the_leading_module_doc_block() {
        let stated = format!("//! The guarantee is that {PARSER_GUARANTEE}.");
        assert_eq!(
            affirmative_defect("synthetic", &synthetic_site(&stated, "", "// note")),
            None,
            "the sentence in the leading module-doc run must pass"
        );
        assert!(
            affirmative_defect(
                "synthetic",
                &synthetic_site("//! Caps only.", "", "// note")
            )
            .is_some(),
            "the same source with the sentence removed must fail"
        );

        // Survival on a later item is the silent pass being closed: the reader
        // meeting the file's documentation no longer finds the guarantee.
        let on_a_later_item =
            format!("/// The guarantee is that {PARSER_GUARANTEE}.\nfn helper() {{}}\n\n");
        assert!(
            affirmative_defect(
                "synthetic",
                &synthetic_site("//! Caps only.", &on_a_later_item, "// note")
            )
            .is_some(),
            "the sentence on a later item must not satisfy a module-doc rule"
        );

        // Cross-item assembly: neither fragment is the sentence and they are
        // nowhere adjacent, so any rule that joins the file into one string
        // passes this and is wrong.
        let (head, tail) = PARSER_GUARANTEE.split_at(PARSER_GUARANTEE.len() / 2);
        let halves = format!("/// {head}\nfn a() {{}}\n\n/// {tail}\nfn b() {{}}\n\n");
        assert!(
            affirmative_defect(
                "synthetic",
                &synthetic_site("//! Caps only.", &halves, "// note")
            )
            .is_some(),
            "halves in two non-adjacent doc comments must not assemble into a pass"
        );
    }

    /// A site whose module doc sits behind `preamble`, carrying the guarantee
    /// or not — accept and control from one shape, so a rule that bought the
    /// control by refusing everything cannot pass.
    fn site_behind(preamble: &str, carries: bool) -> String {
        let doc = if carries {
            format!("//! The guarantee is that {PARSER_GUARANTEE}.")
        } else {
            "//! Caps only.".to_string()
        };
        synthetic_site(&format!("{preamble}\n{doc}"), "", "// note")
    }

    /// The guarantee sentence with its LAST WORD detached — the split a heading
    /// or a paragraph break can hide.
    fn guarantee_halves() -> (&'static str, &'static str) {
        let last = PARSER_GUARANTEE
            .rfind(' ')
            .expect("guarantee is several words");
        PARSER_GUARANTEE.split_at(last)
    }

    #[test]
    fn an_inner_attribute_before_the_module_doc_does_not_hide_it() {
        let preamble = "#![allow(dead_code)]";
        assert_eq!(
            affirmative_defect("synthetic", &site_behind(preamble, true)),
            None,
            "a crate-level allow is an ordinary edit and must not read as missing docs"
        );
        let control = affirmative_defect("synthetic", &site_behind(preamble, false))
            .expect("guarantee removed must fail");
        assert!(
            control.contains("no single paragraph"),
            "the doc run was found, so the red must name the sentence: {control}"
        );
    }

    #[test]
    fn a_shebang_before_the_module_doc_does_not_hide_it() {
        let preamble = "#!/usr/bin/env cargo";
        assert_eq!(
            affirmative_defect("synthetic", &site_behind(preamble, true)),
            None,
            "a shebang is not an item and must not end the scan"
        );
        let control = affirmative_defect("synthetic", &site_behind(preamble, false))
            .expect("guarantee removed must fail");
        assert!(
            control.contains("no single paragraph"),
            "the doc run was found, so the red must name the sentence: {control}"
        );
    }

    #[test]
    fn an_ordinary_comment_before_the_module_doc_does_not_hide_it() {
        let preamble = "// Copyright the Hylla authors.";
        assert_eq!(
            affirmative_defect("synthetic", &site_behind(preamble, true)),
            None,
            "a licence header is not an item and must not end the scan"
        );
        let control = affirmative_defect("synthetic", &site_behind(preamble, false))
            .expect("guarantee removed must fail");
        assert!(
            control.contains("no single paragraph"),
            "the doc run was found, so the red must name the sentence: {control}"
        );
    }

    #[test]
    fn the_guarantee_must_sit_in_one_paragraph() {
        let (head, tail) = guarantee_halves();

        // What the reader meets is a heading and an unrelated line; only a
        // flattened run sees one sentence.
        let under_a_heading = format!("//! # {head}\n//!{tail} here.");
        assert!(
            affirmative_defect(
                "synthetic",
                &synthetic_site(&under_a_heading, "", "// note")
            )
            .is_some(),
            "a heading carrying all but the last word must not assemble a pass"
        );

        let across_a_break = format!("//! {head}\n//!\n//!{tail}.");
        assert!(
            affirmative_defect("synthetic", &synthetic_site(&across_a_break, "", "// note"))
                .is_some(),
            "two paragraphs split by a blank doc line must not assemble a pass"
        );

        // The real sites state it in running prose, so the narrowing must not
        // cost them.
        for (path, source) in GATE_DOC_SITES {
            assert_eq!(
                affirmative_defect(path, source),
                None,
                "{path} states the guarantee in running prose"
            );
        }
    }

    #[test]
    fn the_two_affirmative_failure_causes_are_named_apart() {
        let no_run = affirmative_defect(
            "synthetic",
            &synthetic_site("// only an ordinary comment", "", "// note"),
        )
        .expect("a file with no module doc must fail");
        assert!(
            no_run.contains("no module-doc run after the leading preamble"),
            "missing documentation must be named as such: {no_run}"
        );

        let no_sentence = affirmative_defect(
            "synthetic",
            &synthetic_site("//! Caps only.", "", "// note"),
        )
        .expect("a module doc without the sentence must fail");
        assert!(
            no_sentence.contains("no single paragraph"),
            "documentation that exists but omits the sentence is a different \
             cause and must read as one: {no_sentence}"
        );
        assert_ne!(no_run, no_sentence);
    }

    #[test]
    fn withdrawn_negation_spellings_are_absent() {
        let (path, source) = GATE_DOC_SITES[0];
        for name in WITHDRAWN_MACHINERY {
            assert!(
                !source.contains(name),
                "{path} still carries {name:?}; this lock reports PRESENCE of the \
                 guarantee and must not appear to judge whether prose affirms it"
            );
        }
    }

    #[test]
    fn denial_half_reaches_an_ordinary_comment_inside_the_test_module() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let source = synthetic_site(
            &format!("//! The guarantee is that {PARSER_GUARANTEE}."),
            "",
            &format!("// {claim}"),
        );
        assert!(
            all_comment_prose(&source).contains(claim),
            "a false claim is wrong wherever it sits, so the denial half stays wide"
        );
        assert!(
            !module_doc_block(&source).contains(claim),
            "the narrow scope the affirmative half needs must not narrow the denial"
        );
    }
}
