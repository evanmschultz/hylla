use super::*;
use hylla_storage::{WorkCurrentMetadata, WorkReceiptMetadata, WorkReceiptStage};
use hylla_storage_sqlite::read_diagnostics::{ReadDiagnostics, ReadEvent};

async fn empty_head() -> WorkHead {
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("real SQLite");
    WorkGraph::from_storage(Arc::new(storage))
        .await
        .expect("work graph")
        .head()
        .await
        .expect("head")
}

fn row(item: &NodeId, id: &NodeId, stage: WorkReceiptStage, at: &str) -> WorkReceiptMetadata {
    WorkReceiptMetadata {
        id: id.clone(),
        uuid: uuid::Uuid::new_v4().to_string(),
        item: item.clone(),
        recipient: "orch".into(),
        stage,
        author_id: None,
        at: at.into(),
    }
}

#[tokio::test]
async fn indexed_receipts_preserve_capture_order_and_only_convert_matches() {
    let mut head = empty_head().await;
    let item = serde_json::from_value::<NodeId>(serde_json::json!("work/card/item")).expect("item");
    let other =
        serde_json::from_value::<NodeId>(serde_json::json!("work/card/other")).expect("other");
    let missing =
        serde_json::from_value::<NodeId>(serde_json::json!("work/card/missing")).expect("missing");
    let rows = vec![
        row(
            &item,
            &item,
            WorkReceiptStage::Received,
            "2026-01-02T00:00:00Z",
        ),
        row(
            &other,
            &other,
            WorkReceiptStage::Pushed,
            "2026-01-01T00:00:00Z",
        ),
        row(
            &item,
            &other,
            WorkReceiptStage::Delivered,
            "2026-01-01T00:00:00Z",
        ),
    ];
    let expected: Vec<_> = rows.iter().map(receipt_metadata_value).collect();
    head.metadata = capture_receipts(Ok(Some(WorkCurrentMetadata {
        receipts: rows,
        ..WorkCurrentMetadata::default()
    })));
    let diagnostics = Arc::new(ReadDiagnostics::default());
    diagnostics.enable(true);
    head.diagnostics = Some(Arc::clone(&diagnostics));
    assert_eq!(
        head.receipts_of(&item).expect("item"),
        [expected[0].clone(), expected[2].clone()]
    );
    assert_eq!(
        head.receipts_of(&other).expect("other"),
        [expected[1].clone()]
    );
    assert!(head.receipts_of(&missing).expect("missing").is_empty());
    assert_eq!(diagnostics.total(ReadEvent::ReceiptConversion), 3);
    assert_eq!(diagnostics.total(ReadEvent::ReceiptsCall), 0);
    let mut all = head.receipts().expect("lazy full capture");
    assert_eq!(diagnostics.total(ReadEvent::ReceiptConversion), 3);
    assert_eq!(all.next(), Some(expected[0].clone()));
    drop(all);
    assert_eq!(diagnostics.total(ReadEvent::ReceiptConversion), 4);
    assert_eq!(head.receipts().expect("all").collect::<Vec<_>>(), expected);
    let held = head.clone();
    head.metadata = capture_receipts(Ok(Some(WorkCurrentMetadata::default())));
    assert!(head.receipts_of(&item).expect("empty capture").is_empty());
    assert_eq!(held.receipts_of(&item).expect("held capture").len(), 2);
}

#[tokio::test]
async fn indexed_receipts_keep_unavailable_and_failed_captures_typed() {
    let mut head = empty_head().await;
    let item = serde_json::from_value::<NodeId>(serde_json::json!("work/card/item")).expect("item");
    head.metadata = capture_receipts(Ok(None));
    assert!(!head.current_metadata_available());
    assert!(
        matches!(head.receipts_of(&item), Err(WorkError::CurrentMetadataUnavailable { at }) if at == head.at())
    );
    assert!(matches!(
        head.receipts(),
        Err(WorkError::CurrentMetadataUnavailable { .. })
    ));
    let source = Arc::new(WorkError::CurrentMetadataUnavailable { at: head.at() });
    head.metadata = capture_receipts(Err(Arc::clone(&source)));
    assert!(
        matches!(head.receipts_of(&item), Err(WorkError::MetadataRead { source: held }) if Arc::ptr_eq(&source, &held))
    );
    assert!(matches!(
        head.receipts(),
        Err(WorkError::MetadataRead { .. })
    ));
}
