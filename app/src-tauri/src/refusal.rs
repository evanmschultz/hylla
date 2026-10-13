//! How a launch refusal reaches an operator who has no console.
//!
//! A Finder or Spotlight launch shows neither stderr nor the refusal file, so
//! the default is a native dialog. A headless run cannot answer one, so the
//! presentation is a declaration read from the environment, never a test build.
//! A process its test runner marked never gets the dialog, declared or not,
//! and neither does a build that runs unseen (`notices::runs_unseen`): a
//! native dialog is a window in front of the developer's work, and his window
//! manager follows it there.

use std::path::{Path, PathBuf};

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

/// Where a build that runs unseen records the dialog's text, in its data
/// directory, when nothing is declared.
pub const UNSEEN_RECORD_FILE: &str = "refusal-dialog.txt";

/// A build that runs unseen, and the file its absent declaration records to:
/// none when its data directory did not resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unseen {
    pub identifier: String,
    pub record: Option<PathBuf>,
}

/// [`Unseen`] for the build named `identifier` when it runs unseen, recording
/// beneath `data_root`.
#[must_use]
pub fn unseen(identifier: &str, data_root: Option<&Path>) -> Option<Unseen> {
    crate::notices::runs_unseen(identifier).then(|| Unseen {
        identifier: identifier.to_owned(),
        record: data_root.map(|root| root.join(UNSEEN_RECORD_FILE)),
    })
}

/// The text and mode of the dialog for a refusal `rendered` in the build named
/// `identifier`, whose data directory is `data_root` when it resolved. A
/// malformed declaration is said beside the refusal, never instead of it, and
/// falls back to a mode the build is allowed.
///
/// Environment only: the refusal may be about the desktop settings file, so
/// that file cannot be trusted to say how its own refusal is shown.
///
/// A test process never gets the native dialog: nobody is at a suite to
/// dismiss one, and a stray launch would put it on the screen of whoever runs
/// the suite. There the absent declaration means `none`, so stderr and the
/// exit status carry the refusal, and a declared `native` is refused. A build
/// that runs unseen never gets it either: its absent declaration records to
/// its data directory, and a declared `native` is refused.
pub fn presentation(
    rendered: &str,
    identifier: &str,
    data_root: Option<&Path>,
    env: &Cascade,
) -> (String, DialogMode) {
    presentation_in(
        rendered,
        identifier,
        data_root,
        env,
        hylla_config::data_dir::test_process_marker(),
    )
}

fn presentation_in(
    rendered: &str,
    identifier: &str,
    data_root: Option<&Path>,
    env: &Cascade,
    test_marker: Option<&str>,
) -> (String, DialogMode) {
    let unseen = unseen(identifier, data_root);
    match mode_in(env, test_marker, unseen.as_ref()) {
        Ok(mode) => (rendered.to_owned(), mode),
        Err(why) => {
            eprintln!("{why}");
            (
                format!("{rendered}\n\n{why}"),
                fallback_in(test_marker, unseen.as_ref()),
            )
        }
    }
}

/// The mode an absent declaration means where the native dialog is denied.
fn headless_default(test_marker: Option<&str>, unseen: Option<&Unseen>) -> Option<DialogMode> {
    match (test_marker, unseen) {
        (Some(_), _) => Some(DialogMode::None),
        (None, Some(Unseen { record, .. })) => {
            Some(record.clone().map_or(DialogMode::None, DialogMode::Record))
        }
        (None, None) => None,
    }
}

fn fallback_in(test_marker: Option<&str>, unseen: Option<&Unseen>) -> DialogMode {
    headless_default(test_marker, unseen).unwrap_or(DialogMode::Native)
}

fn mode_in(
    env: &Cascade,
    test_marker: Option<&str>,
    unseen: Option<&Unseen>,
) -> Result<DialogMode, String> {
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
    match (mode.as_deref(), record) {
        (None, None) => Ok(headless_default(test_marker, unseen).unwrap_or(DialogMode::Native)),
        (Some("record"), Some(path)) => Ok(DialogMode::Record(path)),
        (Some("record"), None) => Err(format!("{dialog}=record needs {record_var}")),
        (None | Some("native" | "none"), Some(_)) => Err(format!(
            "{record_var} is declared but {dialog} is not record"
        )),
        (Some("native"), None) => match (test_marker, unseen) {
            (Some(marker), _) => Err(format!(
                "{dialog}=native is refused in a test process ({marker} is set): \
                 nobody is there to dismiss it; declare none or record"
            )),
            (None, Some(Unseen { identifier, .. })) => Err(format!(
                "{dialog}=native is refused for {identifier}, a build that runs unseen: \
                 its dialog would come in front of the developer's work; declare none or record"
            )),
            (None, None) => Ok(DialogMode::Native),
        },
        (Some("none"), None) => Ok(DialogMode::None),
        (Some(other), _) => Err(format!(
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

    /// A build the developer sees: neither a lane's test build nor driven.
    fn mode_shown(env: &Cascade, test_marker: Option<&str>) -> Result<DialogMode, String> {
        mode_in(env, test_marker, None)
    }

    /// The lane builds, the shared one, and the ones the Tauri suites wrap.
    const UNSEEN: [&str; 3] = [
        "app.hylla.test.nofocus",
        "app.hylla.test.shared",
        "app.hylla.test.bg-49651",
    ];

    fn lane(identifier: &str) -> Unseen {
        unseen(identifier, Some(Path::new("/lane/data"))).expect("a test build runs unseen")
    }

    #[test]
    fn only_a_test_build_or_a_driven_one_runs_unseen() {
        for id in UNSEEN {
            assert_eq!(
                unseen(id, Some(Path::new("/d"))),
                Some(Unseen {
                    identifier: id.to_owned(),
                    record: Some(PathBuf::from("/d").join(UNSEEN_RECORD_FILE)),
                }),
                "{id}"
            );
        }
        let driven = cfg!(feature = "wdio");
        for shown in ["app.hylla", "app.hylla.dev"] {
            assert_eq!(
                unseen(shown, Some(Path::new("/d"))).is_some(),
                driven,
                "{shown}"
            );
        }
    }

    /// A native dialog from a test build is a window over the developer's
    /// work; its text goes to the lane's data dir instead.
    #[test]
    fn a_test_build_with_no_declaration_records_in_its_data_dir() {
        for id in UNSEEN {
            assert_eq!(
                mode_in(&env(&[]), None, Some(&lane(id))),
                Ok(DialogMode::Record(
                    PathBuf::from("/lane/data").join(UNSEEN_RECORD_FILE)
                )),
                "{id}"
            );
        }
    }

    /// What a refusal in a test build presents, from its identifier alone, as
    /// the launch path asks: recorded beside its data, never a native dialog,
    /// even when one is declared, and outside a test process too.
    #[test]
    fn a_refusal_in_a_test_build_is_recorded_never_shown() {
        let root = Path::new("/lane/data");
        let recorded = DialogMode::Record(root.join(UNSEEN_RECORD_FILE));
        for id in UNSEEN {
            assert_eq!(
                presentation_in("refused", id, Some(root), &env(&[]), None),
                ("refused".to_owned(), recorded.clone()),
                "{id}"
            );
            let native = env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "native")]);
            let (text, mode) = presentation_in("refused", id, Some(root), &native, None);
            assert_eq!(
                mode, recorded,
                "{id}: a declared native dialog was not refused"
            );
            assert!(
                text.starts_with("refused\n\n") && text.contains(id),
                "{id}: the refused declaration is said beside the refusal: {text:?}"
            );
        }
    }

    /// The control: the same call for a build the developer sees outside a
    /// test process shows the native dialog, so the test above reads the
    /// identifier and is not passing on an empty default.
    #[test]
    fn a_refusal_in_the_shown_app_gets_the_native_dialog_unless_driven() {
        let want = if cfg!(feature = "wdio") {
            DialogMode::Record(PathBuf::from("/d").join(UNSEEN_RECORD_FILE))
        } else {
            DialogMode::Native
        };
        for shown in ["app.hylla", "app.hylla.dev"] {
            assert_eq!(
                presentation_in("refused", shown, Some(Path::new("/d")), &env(&[]), None),
                ("refused".to_owned(), want.clone()),
                "{shown}"
            );
        }
    }

    #[test]
    fn a_test_build_with_no_data_dir_refuses_on_stderr_alone() {
        let homeless = unseen(UNSEEN[0], None).expect("unseen");
        assert_eq!(
            mode_in(&env(&[]), None, Some(&homeless)),
            Ok(DialogMode::None)
        );
    }

    #[test]
    fn a_test_build_declaring_native_is_refused_naming_itself() {
        for id in UNSEEN {
            let got = mode_in(
                &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "native")]),
                None,
                Some(&lane(id)),
            );
            assert!(
                matches!(&got, Err(e) if e.contains("HYLLA_DESKTOP__REFUSAL_DIALOG") && e.contains(id)),
                "{got:?}"
            );
        }
    }

    #[test]
    fn a_test_build_keeps_the_headless_declarations() {
        let id = lane(UNSEEN[0]);
        assert_eq!(
            [
                mode_in(
                    &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "none")]),
                    None,
                    Some(&id)
                ),
                mode_in(
                    &env(&[
                        ("HYLLA_DESKTOP__REFUSAL_DIALOG", "record"),
                        ("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", "/x"),
                    ]),
                    None,
                    Some(&id),
                ),
            ],
            [Ok(DialogMode::None), Ok(DialogMode::Record("/x".into()))]
        );
    }

    #[test]
    fn the_fallback_for_a_test_build_is_never_native() {
        let id = lane(UNSEEN[0]);
        assert_eq!(
            fallback_in(None, Some(&id)),
            DialogMode::Record(PathBuf::from("/lane/data").join(UNSEEN_RECORD_FILE))
        );
        assert_eq!(fallback_in(IN_A_TEST, Some(&id)), DialogMode::None);
    }

    #[test]
    fn an_absent_declaration_means_native_for_a_build_he_sees() {
        assert_eq!(mode_shown(&env(&[]), None), Ok(DialogMode::Native));
    }

    /// Nobody is at a suite to dismiss a dialog, and a suite's stray launch
    /// would put one on the screen of whoever runs it.
    #[test]
    fn a_test_process_with_no_declaration_refuses_on_stderr_alone() {
        assert_eq!(mode_shown(&env(&[]), IN_A_TEST), Ok(DialogMode::None));
        // A test process wins over the record default of an unseen build.
        let id = lane(UNSEEN[0]);
        assert_eq!(
            mode_in(&env(&[]), IN_A_TEST, Some(&id)),
            Ok(DialogMode::None)
        );
    }

    #[test]
    fn a_test_process_declaring_native_is_refused_naming_the_marker() {
        let got = mode_shown(
            &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "native")]),
            IN_A_TEST,
        );
        assert!(
            matches!(&got, Err(e) if e.contains("HYLLA_DESKTOP__REFUSAL_DIALOG") && e.contains("NEXTEST")),
            "{got:?}"
        );
        // Control: the same declaration outside a test is honoured.
        assert_eq!(
            mode_shown(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "native")]), None),
            Ok(DialogMode::Native)
        );
    }

    /// The headless modes stay available to a test: `record` is how a suite
    /// witnesses the dialog path without a screen.
    #[test]
    fn a_test_process_keeps_the_headless_declarations() {
        assert_eq!(
            [
                mode_shown(
                    &env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "none")]),
                    IN_A_TEST
                ),
                mode_shown(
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
            (fallback_in(IN_A_TEST, None), fallback_in(None, None)),
            (DialogMode::None, DialogMode::Native)
        );
    }

    #[test]
    fn a_malformed_declaration_is_refused_by_name() {
        let got = [None, IN_A_TEST].map(|marker| {
            [
                mode_shown(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "silent")]), marker),
                mode_shown(&env(&[("HYLLA_DESKTOP__REFUSAL_DIALOG", "record")]), marker),
                mode_shown(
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
