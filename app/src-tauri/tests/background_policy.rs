//! A test build stays a regular app with its Dock icon, and never becomes the
//! front app. An accessory app (no Dock icon) is what the developer's window
//! manager ignores, so its windows stayed on his screen instead of being moved
//! to the parking workspace. The launch's own bundle id
//! (`app.hylla.test.bg-<port>`) is a test build's, though the binary was
//! compiled as the real app.

#![cfg(target_os = "macos")]

mod background;

use std::path::Path;
use std::time::{Duration, Instant};

use background::{
    app_type, focused_workspace, front_bundle, info_field, read_workspace, Workspace,
};

/// The `type` LaunchServices records for a regular app, one with a Dock icon.
const REGULAR: &str = "Foreground";

#[test]
fn the_field_reader_reads_lsappinfo_and_refuses_null() {
    let regular = " !cgsConnection !signalled type=\"Foreground\" flavor=[ NULL ] ";
    assert_eq!(info_field(regular, "type="), Some(REGULAR.to_owned()));
    let accessory = " type=\"UIElement\" ";
    assert_eq!(info_field(accessory, "type="), Some("UIElement".to_owned()));
    let front = "    bundleID=\"app.hylla\"\n    bundle path=[ NULL ] ";
    assert_eq!(info_field(front, "bundleID="), Some("app.hylla".to_owned()));
    assert_eq!(info_field("    bundleID=[ NULL ] ", "bundleID="), None);
    assert_eq!(info_field("", "type="), None);
}

/// `aerospace list-workspaces --focused` as this host prints it: the name and
/// a newline.
fn cli(ok: bool, out: &str, err: &str) -> Result<(bool, String, String), String> {
    Ok((ok, out.to_owned(), err.to_owned()))
}

#[test]
fn the_workspace_reader_names_the_workspace_and_never_reads_a_failure_as_absent() {
    let never = || -> Result<bool, String> { panic!("asked whether AeroSpace runs") };
    assert_eq!(
        read_workspace(cli(true, "S\n", ""), never),
        Ok(Workspace::Focused("S".to_owned()))
    );
    let down = "Can't connect to AeroSpace server. Is AeroSpace.app running?";
    for (name, read) in [
        (
            "no CLI",
            Err("aerospace could not run: No such file".to_owned()),
        ),
        ("no server", cli(false, "", down)),
    ] {
        assert!(
            matches!(read_workspace(read, || Ok(false)), Ok(Workspace::Absent(ref w)) if w.contains("not running")),
            "{name}: no AeroSpace running must read as absent, loudly"
        );
    }
    for (name, read, running) in [
        ("runs, CLI fails", cli(false, "", down), Ok(true)),
        (
            "runs, CLI missing",
            Err("no such file".to_owned()),
            Ok(true),
        ),
        ("two names", cli(true, "S\nD\n", ""), Ok(true)),
        ("no name", cli(true, "\n", ""), Ok(true)),
        (
            "unknown whether it runs",
            cli(false, "", down),
            Err("lsappinfo: err".to_owned()),
        ),
    ] {
        assert!(
            read_workspace(read, || running.clone()).is_err(),
            "{name}: must be an error, never absent"
        );
    }
}

#[test]
fn a_test_build_keeps_its_dock_icon_and_never_takes_the_front() {
    // Before the launch: what the developer's screen showed when it began.
    let start = focused_workspace().expect("AeroSpace's focused workspace");
    match &start {
        Workspace::Absent(why) => eprintln!("SKIP the workspace watch: {why}"),
        Workspace::Focused(name) => eprintln!("watching AeroSpace's focused workspace {name}"),
    }
    let mut spaces = Vec::new();
    let mut unread = Vec::new();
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
    let mut set_up = None;
    let started = Instant::now();
    // Watched from the launch until well after setup names its identity, to
    // cover the page loading and both of its show calls; setup comes late on
    // a loaded machine, so the watch follows it, up to a bound.
    while set_up.is_none_or(|at: Duration| started.elapsed() < at + Duration::from_secs(15))
        && started.elapsed() < Duration::from_secs(120)
    {
        assert!(app.alive(), "the app ended early: {}", app.exit_report());
        if let Some(kind) = app_type(&id) {
            if seen.last() != Some(&kind) {
                seen.push(kind);
            }
        }
        if front_bundle().as_deref() == Some(id.as_str()) {
            took_front.push(started.elapsed());
        }
        if set_up.is_none() && app.output().contains("focus: app.hylla") {
            set_up = Some(started.elapsed());
        }
        if let Workspace::Focused(first) = &start {
            match focused_workspace() {
                Ok(Workspace::Focused(now)) => {
                    if spaces.last().unwrap_or(first) != &now {
                        spaces.push(now);
                    }
                }
                Ok(Workspace::Absent(why)) => unread.push(format!("mid-watch: {why}")),
                Err(why) => unread.push(why),
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Read once more after the app is gone: its exit may move the screen too.
    app.stop();
    if let Workspace::Focused(first) = &start {
        match focused_workspace() {
            Ok(Workspace::Focused(now)) if spaces.last().unwrap_or(first) != &now => {
                spaces.push(now);
            }
            Ok(Workspace::Focused(_)) => {}
            Ok(Workspace::Absent(why)) => unread.push(format!("after the app ended: {why}")),
            Err(why) => unread.push(why),
        }
    }
    assert!(
        took_front.is_empty(),
        "{id} was the front app at {took_front:?} after launch"
    );
    assert!(
        spaces.is_empty(),
        "AeroSpace's focused workspace moved from {start:?} through {spaces:?} while {id} ran: \
         the developer's screen must stay where he left it"
    );
    assert!(
        unread.is_empty(),
        "AeroSpace's focused workspace could not be read: {unread:?}"
    );
    assert_eq!(
        seen,
        [REGULAR],
        "{id} must stay a regular app with a Dock icon; LaunchServices recorded types {seen:?}"
    );
    // macOS keeps a background launch out of the front even when it asks to
    // come forward, so the front alone cannot show which identity it took:
    // read by its compiled id, it would float, bounce and show native dialogs.
    let said = format!("focus: {id} runs unseen");
    let output = app.output();
    assert!(
        output.contains(&said),
        "{id} did not run unseen under its launch's own id; want {said:?} in:\n{output}"
    );
}
