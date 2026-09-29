//! A declared PDF gate cap reaches the real pdfium loader and refuses there.
//!
//! Its own test binary: pdfium binds once per process, and this test binds it
//! under DECLARED caps rather than the shipped ones the unit tests share.

use camino::{Utf8Path, Utf8PathBuf};
use hylla_blob_fs::FsBlobStore;
use hylla_config::{Cascade, Layer, PDF_GATE_DEFAULTS_TOML, PinnedLeaf, resolve_pdf_gate_caps};
use hylla_doc::{DocLoadError, DocLoader, PdfGateCaps, PdfGateError, PdfiumDocLoader, gate};
use lopdf::{Document, Object, Stream, dictionary};

/// Names the directory holding the native pdfium library.
const LIB_DIR_ENV: &str = "HYLLA_PDFIUM_LIB_DIR";

/// Set by any tier that provisions pdfium, so an absent library FAILS there.
const REQUIRE_ENV: &str = "HYLLA_REQUIRE_PDFIUM";

fn lib_dir() -> Option<Utf8PathBuf> {
    let holds = |dir: &Utf8Path| {
        pdfium_render::prelude::Pdfium::pdfium_platform_library_name_at_path(dir.as_std_path())
            .is_file()
    };
    if let Ok(declared) = std::env::var(LIB_DIR_ENV) {
        let dir = Utf8PathBuf::from(declared);
        assert!(holds(&dir), "{LIB_DIR_ENV}={dir} holds no pdfium library");
        return Some(dir);
    }
    let vendored = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium/lib");
    if holds(&vendored) {
        return Some(vendored);
    }
    assert!(
        std::env::var_os(REQUIRE_ENV).is_none(),
        "{REQUIRE_ENV} is set but no pdfium library was found"
    );
    None
}

/// Shipped definition, then a settings.db row declaring `max_pages = 1`,
/// projected the way a row is.
fn declared_caps() -> PdfGateCaps {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(PDF_GATE_DEFAULTS_TOML).expect("shipped definition parses"));
    cascade.push(Layer::from_settings_rows(std::iter::once((
        "doc.pdf_gate".to_owned(),
        vec![(
            "HYLLA_DOC__PDF_GATE__MAX_PAGES".to_owned(),
            PinnedLeaf::Inferred("1".to_owned()),
        )],
    ))));
    let declared = resolve_pdf_gate_caps(&cascade).expect("declared caps resolve");
    PdfGateCaps::from_declared(&declared).expect("caps fit usize")
}

fn two_page_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for _ in 0..2 {
        let content_id = doc.add_object(Stream::new(dictionary! {}, b"BT ET".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        });
        kids.push(page_id.into());
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 2 }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("serialize fixture pdf");
    bytes
}

#[tokio::test]
async fn a_declared_page_cap_refuses_at_the_real_loader() {
    let Some(dir) = lib_dir() else {
        eprintln!("SKIP a_declared_page_cap_refuses_at_the_real_loader: no pdfium library");
        return;
    };
    let caps = declared_caps();
    assert_eq!(caps.max_pages, 1, "the row's value, not the shipped one");

    let bytes = two_page_pdf();
    // Control: the shipped caps accept this document, so only the declared
    // row can refuse it below.
    let mut shipped = Cascade::new();
    shipped.push(Layer::defaults(PDF_GATE_DEFAULTS_TOML).expect("shipped definition parses"));
    let shipped =
        PdfGateCaps::from_declared(&resolve_pdf_gate_caps(&shipped).expect("shipped resolve"))
            .expect("caps fit usize");
    gate(&bytes, &shipped).expect("shipped caps accept a two-page pdf");

    let loader = PdfiumDocLoader::bind_at(&dir, caps).expect("bind native pdfium library");
    let blob_dir = tempfile::tempdir().expect("tempdir");
    let blobs = FsBlobStore::new(
        Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 tempdir"),
    );
    match loader.load(bytes, &blobs).await {
        Err(DocLoadError::Gate(PdfGateError::PageCountExceeded { pages, cap })) => {
            assert_eq!((pages, cap), (2, 1));
        }
        other => panic!("expected the declared page cap to refuse, got {other:?}"),
    }
    assert_eq!(
        std::fs::read_dir(blob_dir.path())
            .expect("read blob root")
            .count(),
        0,
        "a refused document stored its bytes"
    );
}
