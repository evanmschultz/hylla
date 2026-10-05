//! The clipboard for the real-app tests: the app's private pasteboard
//! (`src/wdio_native.rs`), never the system clipboard. The system clipboard
//! belongs to whoever uses this Mac; a test only reads its change count, to
//! prove nothing it did was written there.

use std::path::Path;

use super::RealApp;

/// The private pasteboard as the app reports it after an input.
pub struct Pasteboard {
    pub text: Option<String>,
    pub types: Vec<String>,
    system_change_count: i64,
}

fn read(answer: &serde_json::Value) -> Pasteboard {
    assert_eq!(
        answer["private"],
        serde_json::Value::Bool(true),
        "the app's copy and paste do not lead to its private pasteboard: {answer}"
    );
    Pasteboard {
        text: answer["text"].as_str().map(str::to_owned),
        types: answer["types"]
            .as_array()
            .map(|t| {
                t.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        system_change_count: answer["system_change_count"]
            .as_i64()
            .unwrap_or_else(|| panic!("no system change count in {answer}")),
    }
}

impl RealApp {
    /// The private pasteboard now holds `text`.
    pub async fn put_text(&self, report: &Path, text: &str) -> Pasteboard {
        read(
            &self
                .native_input(
                    report,
                    serde_json::json!({ "kind": "put_text", "text": text }),
                )
                .await,
        )
    }

    /// The private pasteboard now holds what Finder's Copy of `file` holds.
    pub async fn put_file_copy(&self, report: &Path, file: &Path) -> Pasteboard {
        read(
            &self
                .native_input(
                    report,
                    serde_json::json!({ "kind": "put_file_copy", "path": file.display().to_string() }),
                )
                .await,
        )
    }

    /// The private pasteboard now holds the picture in `png`, with no file.
    pub async fn put_picture(&self, report: &Path, png: &Path) -> Pasteboard {
        read(
            &self
                .native_input(
                    report,
                    serde_json::json!({ "kind": "put_picture", "png": png.display().to_string() }),
                )
                .await,
        )
    }

    /// What the private pasteboard holds now.
    pub async fn pasteboard(&self, report: &Path) -> Pasteboard {
        read(
            &self
                .native_input(report, serde_json::json!({ "kind": "read_pasteboard" }))
                .await,
        )
    }
}

/// The system clipboard's change count when a test began.
pub struct SystemClipboard(i64);

impl SystemClipboard {
    pub async fn note(app: &RealApp, report: &Path) -> Self {
        let answer = app
            .native_input(report, serde_json::json!({ "kind": "read_pasteboard" }))
            .await;
        // NSPasteboardAccessBehavior: 0 default (ask on a programmatic read),
        // 1 ask, 2 always allow, 3 always deny; null before macOS 15.4.
        println!(
            "system clipboard access behavior: {}",
            answer["system_access_behavior"]
        );
        Self(read(&answer).system_change_count)
    }

    /// Fails when the system clipboard changed since `note`. A person copying
    /// something meanwhile also fails it: re-run, since a change cannot be told
    /// apart from one this test made.
    pub async fn assert_untouched(&self, app: &RealApp, report: &Path) {
        let now = app.pasteboard(report).await.system_change_count;
        assert_eq!(
            now, self.0,
            "the system clipboard changed during the test; nothing a test does may write there"
        );
    }
}
