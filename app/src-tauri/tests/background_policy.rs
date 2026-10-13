//! A test build runs as an accessory app: no Dock icon, not in Cmd-Tab, and it
//! never becomes the active app, so it can never take the developer's front.
//! The launch's own bundle id (`app.hylla.test.bg-<port>`) is a test build's,
//! though the binary was compiled as the real app.

#![cfg(target_os = "macos")]

mod background;

use std::path::Path;
use std::time::{Duration, Instant};

use background::{app_type, front_bundle, info_field};

#[test]
fn the_field_reader_reads_lsappinfo_and_refuses_null() {
    let accessory = " !cgsConnection !signalled type=\"UIElement\" flavor=[ NULL ] ";
    assert_eq!(info_field(accessory, "type="), Some("UIElement".to_owned()));
    let front = "    bundleID=\"app.hylla\"\n    bundle path=[ NULL ] ";
    assert_eq!(info_field(front, "bundleID="), Some("app.hylla".to_owned()));
    assert_eq!(info_field("    bundleID=[ NULL ] ", "bundleID="), None);
    assert_eq!(info_field("", "type="), None);
}

#[test]
fn a_test_build_runs_as_an_accessory_and_never_takes_the_front() {
    let data = tempfile::tempdir().expect("a temp data root");
    let dir = data.path().to_str().expect("a utf-8 temp dir").to_owned();
    let mut app = background::launch(
        Path::new(env!("CARGO_BIN_EXE_hylla-app")),
        &[("HYLLA_DATA_DIR", dir)],
        None,
    );
    let id = app
        .bundle_id()
        .expect("a background launch's id")
        .to_owned();
    let mut seen = Vec::new();
    let mut took_front = Vec::new();
    let started = Instant::now();
    // Long enough to cover the launch finishing, the page loading and both of
    // its show calls; the type is read throughout, the front at every step.
    while started.elapsed() < Duration::from_secs(20) {
        assert!(app.alive(), "the app ended early: {}", app.exit_report());
        if let Some(kind) = app_type(&id) {
            if seen.last() != Some(&kind) {
                seen.push(kind);
            }
        }
        if front_bundle().as_deref() == Some(id.as_str()) {
            took_front.push(started.elapsed());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        took_front.is_empty(),
        "{id} was the front app at {took_front:?} after launch"
    );
    assert_eq!(
        seen.last().map(String::as_str),
        Some("UIElement"),
        "{id} is not an accessory app; LaunchServices recorded types {seen:?}"
    );
    assert!(
        !seen
            .iter()
            .skip_while(|t| *t != "UIElement")
            .any(|t| t != "UIElement"),
        "{id} left the accessory policy: {seen:?}"
    );
}
