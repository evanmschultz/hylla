//! The clipboard for the real-app tests: the app's private pasteboard
//! (`src/wdio_native.rs`), never the system clipboard. The system clipboard
//! belongs to whoever uses this Mac, so no test reads or counts it.

use std::path::Path;

use super::RealApp;

/// The private pasteboard as the app reports it after an input.
pub struct Pasteboard {
    pub text: Option<String>,
    pub types: Vec<String>,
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

/// Proof that the app cannot reach the system clipboard at all.
///
/// The app installs a private pasteboard over both names AppKit and WebKit use
/// for the system clipboard, so every copy and paste it makes lands there. That
/// is a property of the running process, not of any counter: a test asserts both
/// names still lead to the private pasteboard after the work under test.
///
/// A person copying something on this Mac cannot affect the result. The old
/// guard compared the system clipboard's change count, which moves for their
/// copy too, so a gate went red because somebody used their own Mac.
pub struct SystemClipboardUntouched;

impl SystemClipboardUntouched {
    /// Reads the wiring and reports the access behavior, once per test.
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
        Self::check(&answer);
        Self
    }

    /// Fails when either name no longer leads to the private pasteboard: a write
    /// through the other name would reach the person's own clipboard.
    pub async fn assert_untouched(&self, app: &RealApp, report: &Path) {
        let answer = app
            .native_input(report, serde_json::json!({ "kind": "read_pasteboard" }))
            .await;
        Self::check(&answer);
    }

    fn check(answer: &serde_json::Value) {
        assert_eq!(
            answer["private"],
            serde_json::Value::Bool(true),
            "the system clipboard is no longer redirected to the app's private pasteboard, \
             so an app write would reach the person's own clipboard: {answer}"
        );
    }
}
