//! Making this app the active one. Every call that can do it is here, and a
//! build that runs unseen (`notices::runs_unseen`) makes none of them: an
//! active test app puts its window over the developer's work, and his window
//! manager follows it to the workspace it is parked on, moving his screen.
//! Such a build still shows its windows; it only never asks to be in front.

/// Whether the build named `identifier` may make itself the active app.
#[must_use]
pub fn may_activate(identifier: &str) -> bool {
    !crate::notices::runs_unseen(identifier)
}

/// Runs `raise` when the build named `identifier` [`may_activate`]. Apart from
/// [`bring_forward`] so a test can watch whether `raise` runs: a test process
/// has no window to watch come forward. Returns whether it ran.
///
/// # Errors
/// What `raise` returns.
pub fn raise_unless_unseen<E>(
    identifier: &str,
    raise: impl FnOnce() -> Result<(), E>,
) -> Result<bool, E> {
    if !may_activate(identifier) {
        log::info!("focus: a build that runs unseen never brings itself forward");
        return Ok(false);
    }
    raise().map(|()| true)
}

/// Shows `window` and, unless the build runs unseen, makes it the key window
/// of the active app.
///
/// # Errors
/// The window could not be shown or focused.
pub fn bring_forward<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<()> {
    use tauri::Manager as _;
    window.show()?;
    let identifier = window.app_handle().config().identifier.clone();
    raise_unless_unseen(&identifier, || window.set_focus()).map(|_| ())
}

/// The page's way to bring its own window forward, under the same rule.
#[tauri::command]
pub fn focus_this_window(window: tauri::WebviewWindow) -> Result<(), String> {
    bring_forward(&window).map_err(|e| e.to_string())
}

/// `builder` set to activate at launch only when the build named `identifier`
/// [`may_activate`]. Left alone, AppKit's launch makes the app active over
/// whatever the developer has in front, `open -g` or not.
#[must_use]
pub fn at_launch<R: tauri::Runtime>(
    builder: tauri::Builder<R>,
    identifier: &str,
) -> tauri::Builder<R> {
    #[cfg(target_os = "macos")]
    {
        builder.activate_ignoring_other_apps(may_activate(identifier))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = identifier; // WHY: only macOS activates an app at launch.
        builder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_lane_test_build_never_brings_itself_forward() {
        let mut raised = false;
        let ran = raise_unless_unseen("app.hylla.test.carddrop", || {
            raised = true;
            Ok::<(), ()>(())
        });
        assert_eq!(ran, Ok(false));
        assert!(!raised, "a test build asked to be the active app");
        assert!(!may_activate("app.hylla.test.carddrop"));
    }

    #[test]
    fn the_real_app_brings_itself_forward_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in ["app.hylla", "app.hylla.dev"] {
            let mut raised = false;
            let ran = raise_unless_unseen(shown, || {
                raised = true;
                Ok::<(), ()>(())
            });
            assert_eq!(ran, Ok(!driven), "{shown}");
            assert_eq!(raised, !driven, "{shown}");
            assert_eq!(may_activate(shown), !driven, "{shown}");
        }
    }

    #[test]
    fn a_failed_raise_is_passed_up() {
        let ran = raise_unless_unseen("app.hylla", || Err("no window"));
        if cfg!(feature = "wdio") {
            assert_eq!(ran, Ok(false));
        } else {
            assert_eq!(ran, Err("no window"));
        }
    }

    fn files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                files(&path, exts, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
            {
                out.push(path);
            }
        }
    }

    /// Lines of the files under `dir` holding any of `calls`, apart from the
    /// files `allowed` names.
    fn callers(dir: &Path, exts: &[&str], calls: &[&str], allowed: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        files(dir, exts, &mut found);
        assert!(!found.is_empty(), "no source read under {}", dir.display());
        let mut hits = Vec::new();
        for path in found {
            let name = path.to_string_lossy();
            if allowed.iter().any(|a| name.ends_with(a)) {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source");
            for (n, line) in text.lines().enumerate() {
                if calls.iter().any(|c| line.contains(c)) {
                    hits.push(format!("{name}:{}: {}", n + 1, line.trim()));
                }
            }
        }
        hits
    }

    /// Every way this crate can make the app active goes through this module,
    /// so the rule above covers each one.
    #[test]
    fn nothing_in_the_backend_activates_the_app_but_this_module() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let calls = [
            ".set_focus(",
            "activate_ignoring_other_apps(",
            "activateIgnoringOtherApps",
            "activateWithOptions",
            "activate]",
            "activate:",
        ];
        let hits = callers(&src, &["rs"], &calls, &["src/focus.rs"]);
        assert!(
            hits.is_empty(),
            "activates the app outside focus.rs:\n{}",
            hits.join("\n")
        );
    }

    /// AppKit makes an app active as it finishes launching unless told not
    /// to, so every app this crate builds is told through [`at_launch`].
    #[test]
    fn every_app_built_here_asks_before_activating_at_launch() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let own = ["src/focus.rs"];
        let builders = callers(&src, &["rs"], &["tauri::Builder::default()"], &own);
        let asked = callers(&src, &["rs"], &["focus::at_launch("], &own);
        assert!(!builders.is_empty(), "no app builder found to check");
        assert_eq!(
            builders.len(),
            asked.len(),
            "built:\n{}\nasked at launch:\n{}",
            builders.join("\n"),
            asked.join("\n")
        );
    }

    /// The page cannot focus its window itself: its one way is
    /// `focus_this_window`, under the same rule, and the permission for the
    /// direct call is never granted.
    #[test]
    fn nothing_in_the_page_focuses_a_window_directly() {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut hits: Vec<String> = callers(
            &app.join("src"),
            &["ts", "tsx"],
            &[".setFocus(", "plugin:window|set_focus"],
            &[],
        )
        .into_iter()
        .filter(|h| !h.contains(".test."))
        .collect();
        let caps = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        hits.extend(callers(&caps, &["json"], &["allow-set-focus"], &[]));
        assert!(
            hits.is_empty(),
            "the page can focus a window directly:\n{}",
            hits.join("\n")
        );
    }
}
