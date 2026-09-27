/*!
 * Pure-Rust STRUCTURAL pre-parse gate: the hostile-PDF cheap-reject layer that
 * runs on raw bytes before those bytes reach pdfium's parser
 * (DES-171; HYLLA.md trust-boundary "pdfium hostile-PDF class").
 *
 * pdfium is a large C++ codebase parsing an adversarial format in-process; a
 * malicious PDF that reaches it can trigger memory-unsafe bugs the pure-Rust
 * layer above cannot contain. This gate is the first, cheapest line of
 * defence: it parses only with pure-Rust [`lopdf`] and rejects the obvious
 * hostile shapes (oversized files, object-count / page-count / nesting
 * blow-ups, decompression bombs) with a TYPED, fail-loud error that always
 * names both the cap and the observed value — NO silent caps
 * (SPEC §1.1.22). Only a PDF that survives the gate is handed to pdfium: the
 * guarantee is that rejected bytes are never parsed, which is the property
 * that matters because the parser is the attack surface. The native library
 * is bound and its process-global initialised when
 * [`crate::loader::PdfiumDocLoader`] is constructed, before any PDF byte is
 * read, so library residency is outside this gate's reach and is not the
 * hazard.
 *
 * It ALSO surfaces non-fatal *phishing/exfil* signals ([`PdfGateWarning`]) in
 * the same single parse (zero extra work): JavaScript, auto-run actions,
 * `/Launch`, embedded files, rich media, XFA, AcroForm, encryption. These
 * NEVER block on their own — `pdfium-render` executes no JavaScript and takes
 * no document actions, so their only value is as reportable signal for the
 * caller/agent, carried out on [`GateReport`].
 *
 * Caps are checked cheap→expensive so a hostile file dies at the smallest
 * possible cost: raw file size (no parse at all) → parse → object count →
 * page count → structural nesting → decompression bombs (actual inflate).
 *
 * The caps are DECLARED (`doc.pdf_gate.*`, `hylla-config`), never compiled
 * here. The shipped definition follows hardened PDF tooling — Didier Stevens'
 * `pdfid.py` / `pdf-parser.py` treat these same object names as the triage
 * surface, and `pdfcpu`'s validator bounds object/page counts and stream
 * expansion similarly.
 */

use lopdf::{DecompressError, Document, LoadOptions, Object};

/// The caps the gate enforces, as the gate's own widths.
///
/// No `Default`: every value comes from the operator's declaration
/// ([`PdfGateCaps::from_declared`]), so a call site cannot quietly run the gate
/// under numbers nobody declared. Tests build tighter caps to drive one
/// violation from a small fixture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfGateCaps {
    /// Raw file size, in bytes, above which a file is rejected before any parse.
    pub max_file_bytes: usize,
    /// Indirect-object count; millions signal a blow-up aimed at the parser.
    pub max_object_count: usize,
    /// Array/dictionary nesting depth: deep nesting exhausts parser stacks.
    pub max_nesting_depth: usize,
    /// Per-stream expansion ratio (decompressed ÷ raw): the zip-bomb signal.
    pub max_decompression_ratio: u64,
    /// Running decompressed-byte budget across every stream.
    pub max_total_decompressed: usize,
    /// Page count; bounds page-tree work in pdfium.
    pub max_pages: usize,
}

/// A declared cap this platform cannot hold as a `usize`.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{key} = {value} does not fit this platform's address width")]
pub struct PdfGateCapsError {
    /// The dotted key that declared it.
    pub key: &'static str,
    /// The declared value.
    pub value: u64,
}

impl PdfGateCaps {
    /// The operator's declared caps (`doc.pdf_gate.*`), resolved through the
    /// config cascade — shipped definition, settings.db row, env.
    ///
    /// # Errors
    /// [`PdfGateCapsError`] when a declared value exceeds `usize` here: refused
    /// rather than clamped, so the gate never runs under a smaller number than
    /// the one declared.
    pub fn from_declared(declared: &hylla_config::PdfGateCaps) -> Result<Self, PdfGateCapsError> {
        let width = |key: &'static str, value: u64| {
            usize::try_from(value).map_err(|_| PdfGateCapsError { key, value })
        };
        Ok(Self {
            max_file_bytes: width("doc.pdf_gate.max_file_bytes", declared.max_file_bytes.value)?,
            max_object_count: width(
                "doc.pdf_gate.max_object_count",
                declared.max_object_count.value,
            )?,
            max_nesting_depth: width(
                "doc.pdf_gate.max_nesting_depth",
                declared.max_nesting_depth.value,
            )?,
            max_decompression_ratio: declared.max_decompression_ratio.value,
            max_total_decompressed: width(
                "doc.pdf_gate.max_total_decompressed",
                declared.max_total_decompressed.value,
            )?,
            max_pages: width("doc.pdf_gate.max_pages", declared.max_pages.value)?,
        })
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

/// The shipped `doc.pdf_gate` definition, read through the resolver operators
/// read it through — not a literal restating it.
#[cfg(test)]
pub(crate) fn shipped_caps() -> PdfGateCaps {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::PDF_GATE_DEFAULTS_TOML)
            .expect("shipped pdf gate definition is valid toml"),
    );
    let declared =
        hylla_config::resolve_pdf_gate_caps(&cascade).expect("shipped pdf gate caps resolve");
    PdfGateCaps::from_declared(&declared).expect("shipped caps fit usize")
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
        let report = gate(&bytes, &shipped_caps()).expect("valid pdf passes gate");
        assert_eq!(report.warnings, vec![]);
    }

    #[test]
    fn oversized_file_rejected_before_parse() {
        // Not even a PDF — proves the size check fires before any parse.
        let bytes = vec![0u8; 1024];
        let caps = PdfGateCaps {
            max_file_bytes: 512,
            ..shipped_caps()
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
            ..shipped_caps()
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
            ..shipped_caps()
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
            ..shipped_caps()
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
        match gate(&bytes, &shipped_caps()) {
            Err(PdfGateError::DecompressionBomb { ratio, cap }) => {
                assert!(ratio > cap, "observed ratio {ratio} exceeds cap {cap}");
                assert_eq!(cap, shipped_caps().max_decompression_ratio);
            }
            other => panic!("expected DecompressionBomb, got {other:?}"),
        }
    }

    #[test]
    fn malformed_bytes_are_structure_invalid_not_panic() {
        let bytes = b"%PDF-1.4\nthis is not a real pdf body and has no xref".to_vec();
        match gate(&bytes, &shipped_caps()) {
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
        let report =
            gate(&bytes, &shipped_caps()).expect("phishing signals are non-fatal — still passes");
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
        let report = gate(&bytes, &shipped_caps()).expect("clean pdf passes");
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

    /// A block comment's continuation-line gutter asterisk removed, else the
    /// line unchanged.
    ///
    /// An asterisk is also prose — Markdown emphasis and bullets both open with
    /// one — so the gutter is recognised only in its own shape: leading space,
    /// the asterisk, then space or end of line. `*emphasis*` keeps its
    /// asterisk, because eating prose is the worse failure of the two.
    fn strip_gutter(line: &str) -> &str {
        let line = line.trim_start();
        match line.strip_prefix('*') {
            Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => rest,
            _ => line,
        }
    }

    /// Doc-bearing lines as one whitespace-normalised run. Markers and line
    /// breaks are dropped so a phrase wrapped across two lines is still one
    /// phrase, and a trailing Markdown hard-break backslash goes with them
    /// because rustdoc renders it as a break rather than as a character of the
    /// sentence.
    ///
    /// A conventional block comment gutters its continuation lines with an
    /// asterisk, which would otherwise interpose a token mid-phrase and hide a
    /// wrapped claim from the denial half. The gutter is stripped only where no
    /// line-comment introducer was found, so a bullet or emphasis written in a
    /// `//!` line keeps its asterisk — there the marker already proves the
    /// asterisk is content, not structure.
    fn normalise<'a>(lines: impl Iterator<Item = &'a str>) -> String {
        join_words(lines.map(|line| {
            let line = line.trim_end().trim_end_matches('\\');
            if line.starts_with('/') {
                line.trim_start_matches('/').trim_start_matches('!')
            } else {
                strip_gutter(line)
            }
        }))
    }

    /// `lines` as one lowercased whitespace-normalised run, every character
    /// kept.
    ///
    /// A `doc` attribute body carries no comment marker and no gutter, so it
    /// stops here rather than at [`normalise`]: the gutter rule would eat a
    /// body opening on a bullet asterisk, and prose eaten is a claim that
    /// stops being checked in BOTH halves, silently.
    fn join_words<'a>(lines: impl Iterator<Item = &'a str>) -> String {
        lines
            .flat_map(|line| line.trim_end().trim_end_matches('\\').split_whitespace())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    /// Every comment span in `source`, line and block form, in source order.
    ///
    /// Block comments NEST in Rust, so `/* /* */ */` is one comment. A scan
    /// ending at the first terminator would hand back a span that stops mid
    /// comment and would then read the remainder as code, which is exactly the
    /// hole a false claim can be written into. A depth counter closes it.
    ///
    /// BOUND, TAKEN DELIBERATELY AND LOCKED BY
    /// [`no_gated_file_leaves_a_block_comment_opener_unbalanced`]: string
    /// literals are not tracked, so a `//` or `/*` inside a literal opens a span
    /// here. The lock reads three files this repo owns, and the error direction
    /// is toward reading MORE prose. Both halves now read one source, so
    /// widening reaches both — with OPPOSITE consequences, which is the part to
    /// hold onto. The denial half only gains haystack, so it can only red,
    /// loudly. The affirmative half is a bare presence check and this file is
    /// one of its own sites, spelling the guarantee needle as a CODE string
    /// literal: an UNBALANCED `/*` literal swallows the remainder of the file
    /// into one span, the needle is then found in "prose", and the affirmative
    /// half passes on this file with every doc comment deleted — SILENTLY
    /// GREEN. That, not the denial half's loud red, is the hazard of the
    /// untracked literal, and it is what the named test holds: a gated file
    /// carrying an unbalanced opener FAILS instead of going quietly green.
    /// Tracking literals means raw-string hash counting and escape rules — a
    /// second lexer, bought for nothing at this scope.
    fn comment_spans(source: &str) -> Vec<&str> {
        comment_scan(source).0
    }

    /// [`comment_spans`], plus whether the scan ended with every block comment
    /// closed.
    ///
    /// The flag is the observable the bound above rests on. Rust rejects a
    /// genuinely unterminated block comment, so a file that compiles yet ends
    /// with a span still open opened it from a string literal.
    fn comment_scan(source: &str) -> (Vec<&str>, bool) {
        let bytes = source.as_bytes();
        let mut spans = Vec::new();
        let mut balanced = true;
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'/' && bytes[i + 1] == b'/' {
                let end = source[i..].find('\n').map_or(bytes.len(), |off| i + off);
                spans.push(&source[i..end]);
                i = end;
            } else if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                let start = i;
                let mut depth = 1usize;
                i += 2;
                while depth > 0 && i + 1 < bytes.len() {
                    if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                if depth > 0 {
                    balanced = false;
                    i = bytes.len();
                }
                spans.push(&source[start..i]);
            } else {
                i += 1;
            }
        }
        (spans, balanced)
    }

    /// Lexer states the attribute scan walks. Telling a `doc` attribute from a
    /// string literal that spells one means knowing which of the two the
    /// scanner is standing in; nothing about a line's own text can.
    enum Lex {
        Code,
        Block(usize),
        Str,
        Raw(usize),
        Char,
    }

    /// Whether `line` opens a `doc` attribute whose value is a string.
    ///
    /// `#![doc = "…"]` IS module documentation to rustdoc, so a rule reading
    /// only `//` markers would red on a file whose documentation is intact.
    fn doc_attribute_head(line: &str) -> bool {
        line.strip_prefix("#![doc")
            .or_else(|| line.strip_prefix("#[doc"))
            .is_some_and(|rest| rest.trim_start().starts_with('='))
    }

    /// Whether `line`'s `doc` attribute takes its value from something other
    /// than a string literal — `include_str!`, `concat!`, a constant.
    ///
    /// rustdoc RENDERS such a body; a byte scan cannot read it, because the
    /// text lives in another file or is assembled by expansion. Reading the
    /// first literal of a `concat!` would be worse than reading none: the
    /// fragment differs from what ships, so both halves would decide over prose
    /// no reader sees. An empty tail is not macro form — the value may open on
    /// the next source line.
    fn doc_attribute_macro_value(line: &str) -> bool {
        let Some(rest) = line
            .strip_prefix("#![doc")
            .or_else(|| line.strip_prefix("#[doc"))
        else {
            return false;
        };
        let value = rest
            .trim_start()
            .strip_prefix('=')
            .unwrap_or_default()
            .trim_start();
        !value.is_empty() && !value.starts_with('"') && raw_string_open(value).is_none()
    }

    /// Opening length and hash count of a raw string literal at the head of
    /// `rest`, else `None`. `b` prefixes count: a byte string ends the same way
    /// and a scanner that missed one would read its body as code.
    fn raw_string_open(rest: &str) -> Option<(usize, usize)> {
        let (prefix, body) = rest
            .strip_prefix("br")
            .map(|body| (2, body))
            .or_else(|| rest.strip_prefix('r').map(|body| (1, body)))?;
        let hashes = body.len() - body.trim_start_matches('#').len();
        body[hashes..]
            .starts_with('"')
            .then_some((prefix + hashes + 1, hashes))
    }

    /// Every `doc` attribute body in `source`, in source order.
    ///
    /// Attributes are recognised at CODE positions ONLY. A raw line-prefix
    /// scan also reads a string literal whose body spells an attribute, so a
    /// fixture could make the lock accuse its own file of a claim the file
    /// does not make — locked by
    /// [`a_doc_attribute_spelled_inside_a_string_literal_does_not_poison_the_lock`].
    ///
    /// The body comes from the scanner rather than from the line, so an
    /// attribute whose string spans two source lines is one body instead of a
    /// dropped one.
    ///
    /// A macro-valued attribute yields NO body — see
    /// [`doc_attribute_scan`] for what is reported instead.
    fn doc_attribute_bodies(source: &str) -> Vec<&str> {
        doc_attribute_scan(source).0
    }

    /// [`doc_attribute_bodies`], plus every `doc` attribute head whose value is
    /// macro form and therefore contributes no readable prose.
    ///
    /// The second list is the observable
    /// [`no_gated_file_supplies_documentation_through_a_macro`] holds. Silence
    /// is the danger here: a claim written through `concat!` renders to a
    /// reader while both halves decide over a file that appears to say nothing,
    /// so the form is refused at gated sites rather than half-resolved.
    fn doc_attribute_scan(source: &str) -> (Vec<&str>, Vec<&str>) {
        let bytes = source.as_bytes();
        let mut bodies = Vec::new();
        let mut macro_heads = Vec::new();
        let mut state = Lex::Code;
        let mut pending = false;
        let mut body_start = 0usize;
        let mut at_line_head = true;
        let mut i = 0usize;
        while i < bytes.len() {
            let next = bytes.get(i + 1).copied();
            match state {
                Lex::Code => {
                    if at_line_head {
                        at_line_head = false;
                        let line = source[i..].lines().next().unwrap_or_default().trim_start();
                        pending = doc_attribute_head(line);
                        if pending && doc_attribute_macro_value(line) {
                            macro_heads.push(line);
                            pending = false;
                        }
                    }
                    if bytes[i] == b'\n' {
                        at_line_head = true;
                        i += 1;
                    } else if bytes[i] == b'/' && next == Some(b'/') {
                        i += source[i..].find('\n').unwrap_or(bytes.len() - i);
                    } else if bytes[i] == b'/' && next == Some(b'*') {
                        state = Lex::Block(1);
                        i += 2;
                    } else if bytes[i] == b'"' {
                        state = Lex::Str;
                        i += 1;
                        body_start = i;
                    } else if bytes[i] == b'r' || bytes[i] == b'b' {
                        // Both are ASCII, so the slice below cannot split a
                        // character; every other byte is stepped over blind.
                        match raw_string_open(&source[i..]) {
                            Some((open, hashes)) => {
                                state = Lex::Raw(hashes);
                                i += open;
                                body_start = i;
                            }
                            None => i += 1,
                        }
                    } else if bytes[i] == b'\'' {
                        // `'a` is a lifetime and closes nothing; only `'x'` and
                        // `'\x'` are literals.
                        if next == Some(b'\\') || bytes.get(i + 2) == Some(&b'\'') {
                            state = Lex::Char;
                        }
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                Lex::Block(depth) => {
                    if bytes[i] == b'/' && next == Some(b'*') {
                        state = Lex::Block(depth + 1);
                        i += 2;
                    } else if bytes[i] == b'*' && next == Some(b'/') {
                        state = if depth == 1 {
                            Lex::Code
                        } else {
                            Lex::Block(depth - 1)
                        };
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                Lex::Str => {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        if pending {
                            bodies.push(&source[body_start..i]);
                            pending = false;
                        }
                        state = Lex::Code;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                Lex::Raw(hashes) => {
                    let rest = &bytes[i + 1..];
                    if bytes[i] == b'"'
                        && rest.len() >= hashes
                        && rest[..hashes].iter().all(|byte| *byte == b'#')
                    {
                        if pending {
                            bodies.push(&source[body_start..i]);
                            pending = false;
                        }
                        state = Lex::Code;
                        i += 1 + hashes;
                    } else {
                        i += 1;
                    }
                }
                Lex::Char => {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else {
                        if bytes[i] == b'\'' {
                            state = Lex::Code;
                        }
                        i += 1;
                    }
                }
            }
        }
        (bodies, macro_heads)
    }

    /// THE ONE PROSE SOURCE BOTH HALVES READ: every comment, line and block
    /// form alike, plus every `doc` attribute body, normalised into one run.
    ///
    /// Sole entry point BY CONVENTION — and convention is all it is. The two
    /// halves disagreeing about what counts as prose is how a false claim
    /// escapes: a form only the affirmative half reads is a form the denial
    /// half cannot deny. One source makes a form feed BOTH halves or neither,
    /// and [`both_halves_read_every_form_the_other_reads`] holds that parity
    /// form by form. Nothing STRUCTURAL enforces it — [`comment_spans`] and
    /// [`doc_attribute_bodies`] stay callable, so a future half can narrow
    /// itself with this function untouched.
    ///
    /// Comments plus `doc` attribute bodies at CODE positions, nothing else:
    /// the lock reads its own file, so admitting code would match the literals
    /// above and be unsatisfiable. Asserts NO position — see the lock's own
    /// statement of its bound.
    ///
    /// An attribute whose value is macro form supplies nothing here and is
    /// refused at gated sites by
    /// [`no_gated_file_supplies_documentation_through_a_macro`], because its
    /// rendered text is not in these bytes at all.
    fn documentation_prose(source: &str) -> String {
        let comments = normalise(
            comment_spans(source)
                .into_iter()
                .flat_map(str::lines)
                .map(str::trim_start),
        );
        let attributes = join_words(
            doc_attribute_bodies(source)
                .into_iter()
                .flat_map(str::lines),
        );
        format!("{comments} {attributes}")
    }

    /// Whether `span` is a comment rustdoc RENDERS: `///`, `//!`, `/** */`,
    /// `/*! */`.
    ///
    /// An ordinary comment addresses whoever EDITS the file; only these reach
    /// whoever READS the documentation, and stating the guarantee to that
    /// reader is the affirmative half's whole subject.
    ///
    /// `////`, `/*** */` and `/**/` are ORDINARY to rustdoc despite opening on
    /// the marker's bytes, so the extra star is decided rather than assumed —
    /// a prefix test alone would count a divider line as documentation.
    fn is_rendered_doc(span: &str) -> bool {
        if let Some(rest) = span.strip_prefix("//") {
            return rest.starts_with('!') || (rest.starts_with('/') && !rest.starts_with("//"));
        }
        if let Some(rest) = span.strip_prefix("/*") {
            return rest.starts_with('!')
                || (rest.starts_with('*') && !rest.starts_with("**") && rest != "*/");
        }
        false
    }

    /// The AFFIRMATIVE half's prose source: [`documentation_prose`] narrowed to
    /// the spans rustdoc renders, plus every `doc` attribute body.
    ///
    /// THE TWO HALVES READ DIFFERENT SURFACES ON PURPOSE. A false claim is
    /// wrong wherever it is written, so the denial half stays wide over every
    /// comment. A TRUE claim written where rustdoc renders nothing was never
    /// stated to a reader at all, so accepting it lets the guarantee be deleted
    /// from the documentation and stand on a leftover implementation comment —
    /// which is the deletion this lock exists to catch.
    ///
    /// BOUND, AND IT IS A GUARD OVER FORM RATHER THAN A RANGE OVER WHAT A
    /// READER SEES: this decides the comment's MARKER, not the visibility of
    /// the item it hangs on, so a `///` on a private helper is accepted though
    /// no published page carries it. Deciding that needs item resolution, the
    /// undecidable-by-substring trap this whole lock stays out of. Markdown is
    /// likewise not applied, so formatting interposed inside the sentence reads
    /// as absence — a LOUD false red, never a silent pass.
    fn doc_prose(source: &str) -> String {
        let comments = normalise(
            comment_spans(source)
                .into_iter()
                .filter(|span| is_rendered_doc(span))
                .flat_map(str::lines)
                .map(str::trim_start),
        );
        let attributes = join_words(
            doc_attribute_bodies(source)
                .into_iter()
                .flat_map(str::lines),
        );
        format!("{comments} {attributes}")
    }

    /// The denial half's verdict for one site: the first denied ordering
    /// phrase found anywhere in the file's documentation prose, else `None`.
    fn false_claim_present(source: &str) -> Option<&'static str> {
        let prose = documentation_prose(source);
        FALSE_ORDERING_CLAIMS
            .into_iter()
            .find(|claim| prose.contains(claim))
    }

    /// The affirmative half's verdict for one site: `None` when the guarantee
    /// sentence appears in prose rustdoc renders, else a message naming exactly
    /// what was sought and over what surface.
    fn guarantee_absent(path: &str, source: &str) -> Option<String> {
        if doc_prose(source).contains(PARSER_GUARANTEE) {
            return None;
        }
        Some(format!(
            "{path}: no rustdoc comment or doc attribute carries the guarantee: \
             {PARSER_GUARANTEE:?}. An ordinary comment does not count — it \
             renders to no reader"
        ))
    }

    /// WHAT THIS LOCK DECIDES, over TWO surfaces per site: no denied ordering
    /// phrase appears in ANY comment or `doc` attribute body, and the
    /// guarantee sentence appears in one rustdoc RENDERS. It therefore detects
    /// the sentence being deleted or reworded away out of the documentation,
    /// including the case where an ordinary implementation comment still
    /// carries it, and nothing beyond that.
    ///
    /// WHY THE AFFIRMATIVE SURFACE IS THE NARROWER ONE: a false claim is wrong
    /// wherever it is written, while a true claim written where no reader meets
    /// it was never stated. Reading one surface for both would make the two
    /// errors trade against each other.
    ///
    /// WHAT IT DOES NOT DECIDE: that a READER of the published documentation
    /// meets the sentence. It decides the comment's MARKER, so a `///` on a
    /// private item counts here and appears on no page; and Markdown is not
    /// applied, so formatting interposed inside the sentence reads as absence.
    /// Rustdoc's own JSON output computes the rendered documentation and would
    /// decide both, but is nightly-only while Hylla is stable, so the deciding
    /// implementation is out of reach rather than merely unbuilt.
    ///
    /// A macro-valued `doc` attribute — `include_str!`, `concat!` — is not read
    /// at all: its rendered text lives in another file or in an expansion.
    /// Both halves would be blind to a claim written that way, so
    /// [`no_gated_file_supplies_documentation_through_a_macro`] refuses the
    /// form at these sites instead — the blindness is turned into a loud
    /// precondition rather than left silent.
    ///
    /// Nor does it decide whether the prose is honest: a denial written beside
    /// the guarantee passes both halves.
    #[test]
    fn gate_docs_deny_false_bind_ordering_and_state_the_parser_guarantee() {
        for (path, source) in GATE_DOC_SITES {
            if let Some(claim) = false_claim_present(source) {
                panic!(
                    "{path} claims {claim:?}; pdfium is bound and its process-global \
                     initialised at loader construction, before any PDF byte is read"
                );
            }
            if let Some(defect) = guarantee_absent(path, source) {
                panic!("{defect}");
            }
        }
    }

    /// Keeps the lexer's block branch load-bearing for the affirmative half at
    /// a REAL site rather than only at a synthetic fixture. Reflowing this
    /// file's module documentation to `//!` would leave the lock above green
    /// while the block branch stopped deciding anything real — a silent loss of
    /// coverage, which is the failure this asserts against.
    #[test]
    fn the_real_site_states_the_guarantee_in_a_block_comment() {
        let (path, source) = GATE_DOC_SITES[0];
        let block_prose = normalise(
            comment_spans(source)
                .into_iter()
                // Spelled in halves: written whole it is a block-comment opener
                // with no terminator, and this file is one of the lock's own
                // sites, so it would swallow everything below into one span.
                .filter(|span| span.starts_with(concat!("/", "*")) && is_rendered_doc(span))
                .flat_map(str::lines)
                .map(str::trim_start),
        );
        assert!(
            block_prose.contains(PARSER_GUARANTEE),
            "{path}: no block comment carries {PARSER_GUARANTEE:?}, so the block \
             branch of the lexer decides nothing at any real site"
        );
    }

    /// Holds [`comment_spans`]'s stated bound instead of asserting it. The
    /// lexer is safe without literal tracking only while no gated file carries
    /// an unbalanced block-comment-opener literal, and that condition was
    /// written down, believed, and silently false. Rust rejects a genuinely
    /// unterminated comment, so a compiling file whose scan ends still open
    /// opened it from a literal — and that literal is exactly the swallow that
    /// lets the affirmative half pass with every doc comment deleted.
    #[test]
    fn no_gated_file_leaves_a_block_comment_opener_unbalanced() {
        for (path, source) in GATE_DOC_SITES {
            assert!(
                comment_scan(source).1,
                "{path}: a block comment opener is never terminated. This file \
                 compiles, so that opener is a string literal, and it swallows \
                 the remainder of the file into one comment span — spell it in \
                 halves"
            );
        }
    }

    /// RANGES over every `doc` attribute in every gated file rather than over a
    /// list of macro names: the test asks whether the value is a string
    /// literal, so `include_str!`, `concat!` and any future spelling are
    /// refused alike.
    ///
    /// The refusal is the honest half of a hole that cannot be closed here.
    /// Resolving such a value means reading another file or expanding a macro,
    /// and a `concat!` of anything but literals is not resolvable from bytes at
    /// all. Left unrefused the form is a SILENT miss in the denial half — the
    /// claim renders to a reader and matches nothing — which is the one failure
    /// direction this lock has no other defence against.
    #[test]
    fn no_gated_file_supplies_documentation_through_a_macro() {
        for (path, source) in GATE_DOC_SITES {
            let heads = doc_attribute_scan(source).1;
            assert!(
                heads.is_empty(),
                "{path}: {heads:?} renders as documentation that these bytes do not \
                 carry, so both halves decide over a file that appears to say nothing"
            );
        }
        let claim = FALSE_ORDERING_CLAIMS[0];
        let split = format!("#![doc = concat!(\"The gate runs \", \"{claim}\", \".\")]");
        let source = synthetic_site(&split, "// note");
        assert_eq!(
            false_claim_present(&source),
            None,
            "the claim really is unreachable across expansion — refusing the form \
             is the whole defence"
        );
        assert_eq!(
            doc_attribute_scan(&source).1.len(),
            1,
            "and the refusal fires on the shape it exists for"
        );
    }

    /// A synthetic file in the shape of the real sites: `module_doc` verbatim,
    /// then an item, then a test module. Accept and control are decided from
    /// ONE shape, so a rule that bought a control case by refusing everything
    /// fails the accept case beside it.
    fn synthetic_site(module_doc: &str, test_comment: &str) -> String {
        format!(
            "{module_doc}\n\npub fn f() {{}}\n\n#[cfg(test)]\nmod tests {{\n    {test_comment}\n    fn h() {{}}\n}}\n"
        )
    }

    /// The guarantee written as a full doc sentence, for accept fixtures.
    fn stated_sentence() -> String {
        format!("The guarantee is that {PARSER_GUARANTEE}.")
    }

    /// Identifiers of withdrawn machinery, spelled in halves so this file can
    /// search itself for them without matching its own needle. Dead machinery
    /// is worse than none: left in place it would tell the next reader the lock
    /// still weighs meaning or still decides POSITION, and either belief is the
    /// one that lets a false claim through review.
    ///
    /// A GUARD OVER NINE EXACT SPELLINGS, NOT A PROOF THAT NO SUCH ANALYSIS
    /// REMAINS: the same machinery reintroduced under new names walks straight
    /// past it. Detecting an arbitrary rename would mean deciding what code
    /// MEANS, which is the undecidable trap this whole lock exists to stay out
    /// of, so the narrow guard is kept and the claim is narrowed to match.
    const WITHDRAWN_MACHINERY: [&str; 9] = [
        concat!("GUARANTEE_", "NEGATORS"),
        concat!("GUARANTEE_", "RETRACTORS"),
        concat!("states_", "guarantee"),
        // The clause-versus-sentence split had no name of its own; this is the
        // only call shape it was ever built from.
        concat!("split_", "once"),
        concat!("is_preamble_", "line"),
        concat!("module_doc_", "run"),
        concat!("module_doc_", "block"),
        concat!("module_doc_", "paragraphs"),
        concat!("affirmative_", "defect"),
    ];

    #[test]
    fn a_crate_level_attribute_ahead_of_the_docs_passes() {
        let carries = format!("#![allow(dead_code)]\n//! {}", stated_sentence());
        assert_eq!(
            guarantee_absent("synthetic", &synthetic_site(&carries, "// note")),
            None,
            "a crate-level allow is an ordinary edit and must not read as missing docs"
        );
        assert!(
            guarantee_absent(
                "synthetic",
                &synthetic_site("#![allow(dead_code)]\n//! Caps only.", "// note")
            )
            .is_some(),
            "the same source with the sentence removed must fail"
        );
    }

    #[test]
    fn a_block_comment_ahead_of_the_docs_passes() {
        let header = "/* Copyright the Hylla authors. */";
        let carries = format!("{header}\n//! {}", stated_sentence());
        assert_eq!(
            guarantee_absent("synthetic", &synthetic_site(&carries, "// note")),
            None,
            "a licence header is legal Rust and must not read as missing docs"
        );
        assert!(
            guarantee_absent(
                "synthetic",
                &synthetic_site(&format!("{header}\n//! Caps only."), "// note")
            )
            .is_some(),
            "the same source with the sentence removed must fail"
        );
    }

    #[test]
    fn an_attribute_form_module_doc_passes() {
        let carries = format!("#![doc = \"{}\"]", stated_sentence());
        assert_eq!(
            guarantee_absent("synthetic", &synthetic_site(&carries, "// note")),
            None,
            "`#![doc = \"…\"]` IS module documentation to rustdoc"
        );
        assert!(
            guarantee_absent(
                "synthetic",
                &synthetic_site("#![doc = \"Caps only.\"]", "// note")
            )
            .is_some(),
            "the same source with the sentence removed must fail"
        );
    }

    #[test]
    fn a_markdown_hard_line_break_inside_the_sentence_passes() {
        // A trailing backslash is a hard break: rustdoc renders the two lines
        // as one sentence, so a rule that kept the backslash would red on prose
        // a reader sees intact.
        let last = PARSER_GUARANTEE
            .rfind(' ')
            .expect("guarantee is several words");
        let (head, tail) = PARSER_GUARANTEE.split_at(last);
        let carries = format!("//! The guarantee is that {head}\\\n//!{tail}.");
        assert_eq!(
            guarantee_absent("synthetic", &synthetic_site(&carries, "// note")),
            None,
            "a hard break inside the sentence must not read as missing docs"
        );
        assert!(
            guarantee_absent(
                "synthetic",
                &synthetic_site("//! Caps\\\n//! only.", "// note")
            )
            .is_some(),
            "the same shape with the sentence removed must fail"
        );
    }

    #[test]
    fn withdrawn_negation_spellings_are_absent() {
        let (path, source) = GATE_DOC_SITES[0];
        for name in WITHDRAWN_MACHINERY {
            assert!(
                !source.contains(name),
                "{path} still carries {name:?}; this lock reports PRESENCE of the \
                 guarantee and must not appear to judge whether prose affirms it, \
                 nor where in the file it sits"
            );
        }
    }

    #[test]
    fn denial_half_reaches_an_ordinary_comment_inside_the_test_module() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let source = synthetic_site(
            &format!("//! {}", stated_sentence()),
            &format!("// {claim}"),
        );
        assert_eq!(
            false_claim_present(&source),
            Some(claim),
            "a false claim is wrong wherever it sits, so the denial half stays wide"
        );
    }

    #[test]
    fn denial_half_reaches_a_flat_block_comment() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let source = synthetic_site(
            &format!("//! {}", stated_sentence()),
            &format!("/* {claim} */"),
        );
        assert_eq!(
            false_claim_present(&source),
            Some(claim),
            "a false claim is wrong in every comment form, block included"
        );
    }

    #[test]
    fn denial_half_reaches_a_claim_past_a_nested_terminator() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        // The claim sits after the INNER terminator, so a first-terminator scan
        // ends the span short and reads the claim as code. That is what this
        // shape decides and the flat one cannot.
        let source = synthetic_site(
            &format!("//! {}", stated_sentence()),
            &format!("/* outer /* inner */ {claim} */"),
        );
        assert_eq!(
            false_claim_present(&source),
            Some(claim),
            "block comments nest: the span runs to the OUTER terminator"
        );
    }

    #[test]
    fn denial_half_reaches_a_claim_wrapped_across_a_block_comment_gutter() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let (head, tail) = claim.split_at(claim.find(' ').expect("claim is several words"));
        // The idiomatic multi-line block: every continuation line opens with an
        // asterisk gutter. Leaving it in place puts a token INSIDE the claim, so
        // the phrase never matches and the false claim ships.
        let source = synthetic_site(
            &format!("//! {}", stated_sentence()),
            &format!("/* The gate runs {head}\n     *{tail}. */"),
        );
        assert_eq!(
            false_claim_present(&source),
            Some(claim),
            "a gutter is comment structure, not a word of the sentence it wraps"
        );
    }

    #[test]
    fn denial_half_reaches_a_claim_written_as_a_doc_attribute() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        // `#![doc = "…"]` IS module documentation to rustdoc, and the
        // affirmative half has always read it. A denial half that did not
        // would leave this form as a hole a false claim could be written into.
        let source = synthetic_site(
            &format!("#![doc = \"{} The gate runs {claim}.\"]", stated_sentence()),
            "// note",
        );
        assert_eq!(
            false_claim_present(&source),
            Some(claim),
            "both halves read one prose source: a form either feeds both or neither"
        );
    }

    #[test]
    fn affirmative_half_accepts_the_guarantee_in_every_rustdoc_form() {
        // Narrowing onto rendered prose must not narrow onto ONE spelling of
        // it: rustdoc renders all four, so all four state the guarantee.
        let sentence = stated_sentence();
        let gutter = format!("/** The guarantee is that\n     * {PARSER_GUARANTEE}. */");
        for module_doc in [
            format!("//! {sentence}"),
            format!("/*! {sentence} */"),
            gutter,
            format!("#![doc = \"{sentence}\"]"),
        ] {
            assert_eq!(
                guarantee_absent("synthetic", &synthetic_site(&module_doc, "// note")),
                None,
                "the affirmative half must still accept {module_doc:?}"
            );
        }
    }

    /// THE AFFIRMATIVE HALF'S ORACLE: the guarantee counts only where rustdoc
    /// renders it. Both directions run here, so a rule that bought the control
    /// arm by refusing every form fails the accept arm beside it.
    ///
    /// The control arm is what stops the sentence being deleted from the
    /// documentation and standing on an implementation comment left behind —
    /// the reader then meets no guarantee while the lock reports one.
    #[test]
    fn only_a_rustdoc_form_states_the_guarantee_to_a_reader() {
        let sentence = stated_sentence();
        let rendered: [(&str, DocFormRenderer); 3] = [
            ("inner line doc", |body| format!("//! {body}")),
            ("inner block doc", |body| format!("/*! {body} */")),
            ("outer line doc on an item", |body| {
                format!("/// {body}\npub fn documented() {{}}")
            }),
        ];
        for (name, form) in rendered {
            assert_eq!(
                guarantee_absent("synthetic", &synthetic_site(&form(&sentence), "// note")),
                None,
                "the {name} form is documentation a reader meets"
            );
        }
        let unrendered: [(&str, DocFormRenderer); 4] = [
            ("ordinary line comment", |body| format!("// {body}")),
            ("four-slash line comment", |body| format!("//// {body}")),
            ("ordinary block comment", |body| format!("/* {body} */")),
            ("three-star block comment", |body| format!("/*** {body} */")),
        ];
        for (name, form) in unrendered {
            assert!(
                guarantee_absent("synthetic", &synthetic_site(&form(&sentence), "// note"))
                    .is_some(),
                "the {name} form renders to no reader, so the guarantee is unstated"
            );
        }
        assert!(
            guarantee_absent(
                "synthetic",
                &synthetic_site("//! Caps only.", &format!("// {sentence}"))
            )
            .is_some(),
            "documentation deleted from the rendered docs must not stand on a \
             leftover implementation comment"
        );
    }

    #[test]
    fn an_asterisk_that_begins_content_survives_normalisation() {
        // Emphasis binds to its word, so no whitespace follows the asterisk and
        // the gutter shape never matches it.
        assert_eq!(normalise(["*never* parsed"].into_iter()), "*never* parsed");
        // A bullet DOES take the gutter shape. The line-comment introducer is
        // what separates them: a `//!` line has no gutter, so its asterisk is
        // content.
        assert_eq!(normalise(["//! * a bullet"].into_iter()), "* a bullet");
    }

    #[test]
    fn block_form_module_documentation_passes() {
        let carries = format!("/*! {} */", stated_sentence());
        assert_eq!(
            guarantee_absent("synthetic", &synthetic_site(&carries, "// note")),
            None,
            "`/*! … */` IS module documentation to rustdoc"
        );
        assert!(
            guarantee_absent("synthetic", &synthetic_site("/*! Caps only. */", "// note"))
                .is_some(),
            "the same source with the sentence removed must fail"
        );
    }

    /// A `doc` attribute spelled inside a string literal, at a line head,
    /// exactly as a fixture would spell one. Code, not documentation.
    const ATTRIBUTE_SHAPED_LITERAL: &str = r#"
#![doc = "The gate runs before pdfium binds."]
"#;

    #[test]
    fn a_doc_attribute_spelled_inside_a_string_literal_does_not_poison_the_lock() {
        let (path, source) = GATE_DOC_SITES[0];
        assert!(
            source.contains(ATTRIBUTE_SHAPED_LITERAL),
            "{path}: the fixture this test decides over is gone"
        );
        assert_eq!(
            false_claim_present(source),
            None,
            "{path}: a denied phrase inside a string literal is not a claim the \
             file makes; a scan that reads it makes the lock accuse itself"
        );
    }

    #[test]
    fn a_doc_attribute_body_that_begins_with_an_asterisk_keeps_it() {
        let source = synthetic_site("#![doc = \"* a bullet\"]", "// note");
        assert!(
            documentation_prose(&source).contains("* a bullet"),
            "an attribute body carries no comment marker, so the gutter rule \
             must not reach it: prose eaten stops being checked in both halves"
        );
    }

    #[test]
    fn denial_half_reaches_a_claim_in_a_doc_attribute_across_two_source_lines() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let (head, tail) = claim.split_at(claim.find(' ').expect("claim is several words"));
        let module_doc = format!("#![doc = \"The gate runs {head}\n{tail}.\"]");
        assert_eq!(
            false_claim_present(&synthetic_site(&module_doc, "// note")),
            Some(claim),
            "a string literal may span source lines, so a line-oriented read \
             drops the whole attribute and the claim ships green"
        );
    }

    /// Renders a doc body into one of the source spellings a documentation
    /// site may legitimately use. Named so the form table reads as intent
    /// rather than as a signature.
    type DocFormRenderer = fn(&str) -> String;

    /// The convention both prose sources rest on, held per form instead of
    /// asserted in prose. RUSTDOC FORMS FEED BOTH HALVES — the denial half
    /// reads more than these, never less, and a half that narrowed itself onto
    /// a smaller helper would pass every other test here.
    #[test]
    fn every_rustdoc_form_feeds_both_halves() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let forms: [(&str, DocFormRenderer); 5] = [
            ("line comment", |body| format!("//! {body}")),
            ("block comment", |body| format!("/*! {body} */")),
            ("guttered block comment", |body| {
                let (head, tail) = body.split_at(body.find(' ').expect("body is several words"));
                format!("/** {head}\n     *{tail} */")
            }),
            ("doc attribute", |body| format!("#![doc = \"{body}\"]")),
            ("doc attribute across two lines", |body| {
                let (head, tail) = body.split_at(body.find(' ').expect("body is several words"));
                format!("#![doc = \"{head}\n{tail}\"]")
            }),
        ];
        for (name, form) in forms {
            let denial = synthetic_site(&form(&format!("The gate runs {claim}.")), "// note");
            assert_eq!(
                false_claim_present(&denial),
                Some(claim),
                "the denial half does not reach the {name} form"
            );
            let affirmative = synthetic_site(&form(&stated_sentence()), "// note");
            assert_eq!(
                guarantee_absent("synthetic", &affirmative),
                None,
                "the affirmative half does not reach the {name} form"
            );
        }
    }

    #[test]
    fn a_gutter_asterisk_with_no_following_space_keeps_it_and_the_phrase_misses() {
        let claim = FALSE_ORDERING_CLAIMS[0];
        let (head, tail) = claim.split_at(claim.find(' ').expect("claim is several words"));
        let source = synthetic_site(
            &format!("//! {}", stated_sentence()),
            &format!("/* The gate runs {head}\n     *{} */", tail.trim_start()),
        );
        assert_eq!(
            false_claim_present(&source),
            None,
            "the gutter is recognised only in its own shape, so this wrapped \
             claim is missed — the accepted cost of never eating an emphasis \
             asterisk that is prose"
        );
    }
}
