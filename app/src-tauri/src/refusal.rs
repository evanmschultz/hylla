//! How a launch refusal reaches an operator who has no console.
//!
//! A Finder or Spotlight launch shows neither stderr nor the refusal file, so
//! the default is a native dialog. A headless run cannot answer one, so the
//! presentation is a declaration read from the environment, never a test build.
//! A process its test runner marked never gets the dialog, declared or not.

use std::path::PathBuf;

use hylla_config::Cascade;
use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

/// `HYLLA_DESKTOP__REFUSAL_DIALOG`: `native` (the absent default outside a
/// test process), `none` (the absent default inside one), or `record`.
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
///
/// A test process never gets the native dialog: nobody is at a suite to
/// dismiss one, and a stray launch would put it on the screen of whoever runs
/// the suite. There the absent declaration means `none`, so stderr and the
/// exit status carry the refusal, and a declared `native` is refused.
pub fn dialog_mode(env: &Cascade) -> Result<DialogMode, String> {
    mode_in(env, hylla_config::data_dir::test_process_marker())
}

/// What a refused dialog declaration falls back to: never a dialog a test
/// process is denied.
pub fn fallback_mode() -> DialogMode {
    fallback_in(hylla_config::data_dir::test_process_marker())
}

fn fallback_in(test_marker: Option<&str>) -> DialogMode {
    match test_marker {
        Some(_) => DialogMode::None,
        None => DialogMode::Native,
    }
}

fn mode_in(env: &Cascade, test_marker: Option<&str>) -> Result<DialogMode, String> {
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
    let absent = if test_marker.is_some() {
        "none"
    } else {
        "native"
    };
    match (mode.as_deref().unwrap_or(absent), record) {
        ("record", Some(path)) => Ok(DialogMode::Record(path)),
        ("record", None) => Err(format!("{dialog}=record needs {record_var}")),
        ("native" | "none", Some(_)) => Err(format!(
            "{record_var} is declared but {dialog} is not record"
        )),
        ("native", None) => match test_marker {
            Some(marker) => Err(format!(
                "{dialog}=native is refused in a test process ({marker} is set): \
                 nobody is there to dismiss it; declare none or record"
            )),
            None => Ok(DialogMode::Native),
        },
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

    /// Stands for either runner signal; the seam never reads its value.
    const IN_A_TEST: Option<&str> = Some("NEXTEST");

    #[test]
    fn the_absent_declaration_shows_the_native_dialog() {
        assert_eq!(mode_in(&env(&[]), None), Ok(DialogMode::Native));
    }

    /// Nobody is at a suite to dismiss a dialog, and a suite's stray launch
    /// would put one on the screen of whoever runs it.
    #[test]
    fn a_test_process_with_no_declaration_refuses_on_stderr_alone() {
        assert_eq!(mode_in(&env(&[]), IN_A_TEST), Ok(DialogMode::None));
    }

    #[test]
    fn a_test_process_declaring_native_is_refused_naming_the_marker() {
        let got = mode_in(
            &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "native")]),
            IN_A_TEST,
        );
        assert!(
            matches!(&got, Err(e) if e.contains("HYLLA_DESKTOP__REFUSAL_DIALOG") && e.contains("NEXTEST")),
            "{got:?}"
        );
        // Control: the same declaration outside a test is honoured.
        assert_eq!(
            mode_in(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "native")]), None),
            Ok(DialogMode::Native)
        );
    }

    /// The headless modes stay available to a test: `record` is how a suite
    /// witnesses the dialog path without a screen.
    #[test]
    fn a_test_process_keeps_the_headless_declarations() {
        assert_eq!(
            [
                mode_in(
                    &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "none")]),
                    IN_A_TEST
                ),
                mode_in(
                    &env(&[
                        ("HYLLA_DESKTOP__REFUSAL_DIALOG", "record"),
                        ("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", "/x"),
                    ]),
                    IN_A_TEST,
                ),
            ],
            [Ok(DialogMode::None), Ok(DialogMode::Record("/x".into()))]
        );
    }

    /// A malformed declaration must not reopen the dialog a test process is
    /// denied; outside one the native dialog is still the only way a Finder
    /// launch sees the refusal.
    #[test]
    fn the_fallback_for_a_refused_declaration_is_headless_only_in_a_test() {
        assert_eq!(
            (fallback_in(IN_A_TEST), fallback_in(None)),
            (DialogMode::None, DialogMode::Native)
        );
    }

    #[test]
    fn a_malformed_declaration_is_refused_by_name() {
        let got = [None, IN_A_TEST].map(|marker| {
            [
                mode_in(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "silent")]), marker),
                mode_in(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "record")]), marker),
                mode_in(
                    &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", "/x")]),
                    marker,
                ),
            ]
        });
        assert!(
            got.iter()
                .flatten()
                .all(|r| matches!(r, Err(e) if e.contains("HYLLA_DESKTOP__REFUSAL_DIALOG"))),
            "{got:?}"
        );
    }
}
