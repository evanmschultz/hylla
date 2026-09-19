//! How a launch refusal reaches an operator who has no console.
//!
//! A Finder or Spotlight launch shows neither stderr nor the refusal file, so
//! the default is a native dialog. A headless run cannot answer one, so the
//! presentation is a declaration read from the environment, never a test build.

use std::path::PathBuf;

use hylla_config::Cascade;
use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

/// `HYLLA_DESKTOP__REFUSAL_DIALOG`: `native` (the absent default), `none`, or
/// `record`.
pub const DIALOG_KEY: &str = "desktop.refusal_dialog";
/// `HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD`: where `record` writes the text the
/// dialog would have shown. Required by `record`, refused otherwise.
pub const RECORD_KEY: &str = "desktop.refusal_dialog_record";

const TITLE: &str = "Hylla could not start";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogMode {
    Native,
    None,
    /// Writes the dialog text instead of showing it: a headless witness that
    /// the dialog path ran with the operator's text.
    Record(PathBuf),
}

/// Environment only: the refusal may be about the desktop settings file, so
/// that file cannot be trusted to say how its own refusal is shown.
pub fn dialog_mode(env: &Cascade) -> Result<DialogMode, String> {
    let mode = env
        .resolve_optional::<String>(DIALOG_KEY)
        .map_err(|e| crate::desktop_settings::chain(&e))?
        .map(|r| r.value);
    let record = env
        .resolve_optional::<PathBuf>(RECORD_KEY)
        .map_err(|e| crate::desktop_settings::chain(&e))?
        .map(|r| r.value);
    let dialog = crate::desktop_settings::env_var(DIALOG_KEY);
    let record_var = crate::desktop_settings::env_var(RECORD_KEY);
    match (mode.as_deref().unwrap_or("native"), record) {
        ("record", Some(path)) => Ok(DialogMode::Record(path)),
        ("record", None) => Err(format!("{dialog}=record needs {record_var}")),
        ("native" | "none", Some(_)) => Err(format!(
            "{record_var} is declared but {dialog} is not record"
        )),
        ("native", None) => Ok(DialogMode::Native),
        ("none", None) => Ok(DialogMode::None),
        (other, _) => Err(format!(
            "{dialog}={other} is not one of native, none, record"
        )),
    }
}

/// Shows `text` per `mode`, then calls `then` once the operator has seen it.
///
/// Non-blocking: `blocking_show` must not run on the main thread, and setup
/// runs there.
pub fn present<R: Runtime>(
    handle: &AppHandle<R>,
    mode: &DialogMode,
    text: &str,
    then: impl FnOnce() + Send + 'static,
) {
    match mode {
        DialogMode::Native => handle
            .dialog()
            .message(text)
            .title(TITLE)
            .kind(MessageDialogKind::Error)
            .show(move |_| then()),
        other => {
            present_headless(other, text);
            then();
        }
    }
}

/// The modes that need no event loop. `Native` here is a caller bug.
pub fn present_headless(mode: &DialogMode, text: &str) {
    match mode {
        DialogMode::Native => {
            debug_assert!(false, "a native dialog needs an AppHandle");
        }
        DialogMode::None => {}
        DialogMode::Record(path) => {
            if let Err(e) = std::fs::write(path, text) {
                eprintln!("refusal dialog record {} not written: {e}", path.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_config::Layer;

    fn env(pairs: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        cascade
    }

    #[test]
    fn the_absent_declaration_shows_the_native_dialog() {
        assert_eq!(dialog_mode(&env(&[])), Ok(DialogMode::Native));
    }

    #[test]
    fn a_malformed_declaration_is_refused_by_name() {
        let got = [
            dialog_mode(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "silent")])),
            dialog_mode(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "record")])),
            dialog_mode(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", "/x")])),
        ];
        assert!(
            got.iter()
                .all(|r| matches!(r, Err(e) if e.contains("HYLLA_DESKTOP__REFUSAL_DIALOG"))),
            "{got:?}"
        );
    }
}
