//! Independent loaders must keep their declared caps when sharing native pdfium.

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_config::{Cascade, Layer, PDF_GATE_DEFAULTS_TOML, PinnedLeaf, resolve_pdf_gate_caps};
use hylla_doc::{DocLoadError, DocLoader, PdfGateCaps, PdfGateError, PdfiumDocLoader};
use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::Pdfium;

fn declared_caps(max_pages: usize) -> PdfGateCaps {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(PDF_GATE_DEFAULTS_TOML).expect("shipped definition parses"));
    cascade.push(Layer::from_settings_rows(std::iter::once((
        "doc.pdf_gate".to_owned(),
        vec![(
            "HYLLA_DOC__PDF_GATE__MAX_PAGES".to_owned(),
            PinnedLeaf::Inferred(max_pages.to_string()),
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
async fn repeated_pdfium_loaders_keep_independent_caps_and_rebind_after_drop() {
    let Some(dir) = hylla_test_support::pdfium::pdfium_lib_dir_or_skip(
        "repeated_pdfium_loaders_keep_independent_caps_and_rebind_after_drop",
    ) else {
        return;
    };
    let dir = Utf8PathBuf::from_path_buf(dir).expect("utf8 pdfium dir");
    let bytes = two_page_pdf();
    let accepted_dir = tempfile::tempdir().expect("accepted blob root");
    let accepted_blobs = FsBlobStore::new(
        Utf8PathBuf::from_path_buf(accepted_dir.path().to_path_buf()).expect("utf8 blob root"),
    );
    let first =
        PdfiumDocLoader::bind_at(&dir, declared_caps(2)).expect("first loader binds native pdfium");
    let loaded = first
        .load(bytes.clone(), &accepted_blobs)
        .await
        .expect("first loader accepts the real two-page PDF");
    assert_eq!(loaded.pages.len(), 2);

    let second = PdfiumDocLoader::bind_at(&dir, declared_caps(1))
        .expect("second loader binds the same native library");
    assert_eq!(first.caps().max_pages, 2);
    assert_eq!(second.caps().max_pages, 1);
    // A separate empty root makes a forbidden write visible despite content deduplication.
    let refused_dir = tempfile::tempdir().expect("refused blob root");
    let refused_blobs = FsBlobStore::new(
        Utf8PathBuf::from_path_buf(refused_dir.path().to_path_buf()).expect("utf8 blob root"),
    );
    match second.load(bytes.clone(), &refused_blobs).await {
        Err(DocLoadError::Gate(PdfGateError::PageCountExceeded { pages, cap })) => {
            assert_eq!((pages, cap), (2, 1));
        }
        other => panic!("expected the second loader's page cap to refuse, got {other:?}"),
    }
    assert_eq!(
        std::fs::read_dir(refused_dir.path())
            .expect("read refused blob root")
            .count(),
        0,
        "a refused document stored its bytes"
    );
    let loaded_again = first
        .load(bytes.clone(), &accepted_blobs)
        .await
        .expect("the second loader's cap must not change the first loader");
    assert_eq!(loaded_again, loaded);

    drop(second);
    drop(first);
    let rebound = PdfiumDocLoader::bind_at(&dir, declared_caps(2))
        .expect("same-library construction succeeds after both loaders are dropped");
    assert_eq!(
        rebound
            .load(bytes, &accepted_blobs)
            .await
            .expect("rebound loader still loads the real PDF"),
        loaded
    );

    let missing_dir = tempfile::tempdir().expect("empty library directory");
    let missing_path = Utf8PathBuf::from_path_buf(missing_dir.path().to_path_buf())
        .expect("utf8 missing library path");
    match PdfiumDocLoader::bind_at(&missing_path, declared_caps(2)) {
        Err(DocLoadError::LibraryPath { path, source }) => {
            assert_eq!(
                path,
                Pdfium::pdfium_platform_library_name_at_path(missing_path.as_std_path())
            );
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        Err(other) => {
            panic!("expected a missing-library error after successful binding, got {other:?}")
        }
        Ok(_) => panic!("a missing library path must not reuse a successful binding"),
    }

    let bound_path = Pdfium::pdfium_platform_library_name_at_path(dir.as_std_path())
        .canonicalize()
        .expect("canonical provisioned native library");
    let different_dir = tempfile::tempdir().expect("different library directory");
    let different_path = Pdfium::pdfium_platform_library_name_at_path(different_dir.path());
    std::fs::copy(&bound_path, &different_path)
        .expect("copy real native library into owned fixture");
    let requested_path = different_path
        .canonicalize()
        .expect("canonical copied native library");
    assert_ne!(bound_path, requested_path);
    let different_dir_path = Utf8PathBuf::from_path_buf(different_dir.path().to_path_buf())
        .expect("utf8 different library directory");
    match PdfiumDocLoader::bind_at(&different_dir_path, declared_caps(2)) {
        Err(DocLoadError::LibraryAlreadyBound { bound, requested }) => {
            assert_eq!(bound, bound_path);
            assert_eq!(requested, requested_path);
        }
        Err(other) => panic!("expected a different-library refusal, got {other:?}"),
        Ok(_) => panic!("a different existing library must not reuse a successful binding"),
    }
}
