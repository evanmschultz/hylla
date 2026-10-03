//! The system clipboard for the real-app tests. It is shared with whoever uses
//! this Mac, so a test saves its text first and puts it back however the test
//! ends; a clipboard holding more than text fails the test as NOT RUN, never
//! overwritten.

use std::io::Write as _;
use std::process::{Command, Stdio};

pub fn set_clipboard(text: &[u8]) {
    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .spawn()
        .expect("run pbcopy");
    child
        .stdin
        .take()
        .expect("pbcopy stdin")
        .write_all(text)
        .expect("write pbcopy");
    assert!(child.wait().expect("pbcopy").success(), "pbcopy failed");
}

pub fn read_clipboard() -> String {
    let out = Command::new("pbpaste").output().expect("run pbpaste");
    assert!(out.status.success(), "pbpaste failed");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The pasteboard types `pbcopy` puts back exactly. Anything else on the
/// clipboard (an image, a file, rich text) would be lost by a text restore.
const TEXT_ONLY_TYPES: [&str; 4] = ["«class utf8»", "«class ut16»", "string", "Unicode text"];

/// The types AppleScript's `clipboard info` lists that a text restore would
/// lose. Its output alternates type and byte size: `string, 54, ...`.
pub fn types_a_text_restore_loses(clipboard_info: &str) -> Vec<String> {
    clipboard_info
        .trim()
        .split(", ")
        .step_by(2)
        .filter(|t| !t.is_empty() && !TEXT_ONLY_TYPES.contains(t))
        .map(str::to_owned)
        .collect()
}

/// Puts the clipboard's text back when the test ends, pass or panic.
pub struct SavedClipboard(Vec<u8>);

impl SavedClipboard {
    /// Panics, naming `test` as NOT RUN, when the clipboard holds more than
    /// text: the test must not destroy someone's image, and a test that did
    /// not run must never read as a pass.
    pub fn take(test: &str) -> Self {
        let info = Command::new("osascript")
            .args(["-e", "clipboard info"])
            .output()
            .expect("run osascript");
        assert!(
            info.status.success(),
            "clipboard info failed: {}",
            String::from_utf8_lossy(&info.stderr)
        );
        let lost = types_a_text_restore_loses(&String::from_utf8_lossy(&info.stdout));
        assert!(
            lost.is_empty(),
            "NOT RUN {test}: the clipboard holds {} and only its text could be put back; \
             copy some plain text and re-run",
            lost.join(", ")
        );
        let out = Command::new("pbpaste").output().expect("run pbpaste");
        assert!(out.status.success(), "pbpaste failed");
        Self(out.stdout)
    }
}

impl Drop for SavedClipboard {
    fn drop(&mut self) {
        set_clipboard(&self.0);
    }
}
