//! A test build ends a regular app with its Dock icon, is never made the front
//! app, and never takes the developer's screen to the parking workspace. An
//! accessory app (no Dock icon) is what the developer's window manager
//! ignores, so its windows stayed on his screen instead of being moved to the
//! parking workspace. The launch's own bundle id (`app.hylla.test.bg-<port>`)
//! is a test build's, though the binary was compiled as the real app.

#![cfg(target_os = "macos")]

mod background;

use std::path::Path;
use std::time::{Duration, Instant};

use background::{
    app_type, focused_workspace, front_bundle, front_requests, front_requests_since, info_field,
    parking_workspace, read_parking, read_workspace, ScreenWatch, Workspace, HELD_REFUSAL,
    NO_AEROSPACE_EXIT,
};

/// The `type` LaunchServices records for a regular app, one with a Dock icon.
const REGULAR: &str = "Foreground";
/// The `type` it records while the app is held (`Prohibited`): no Dock icon,
/// never active.
const HELD: &str = "BackgroundOnly";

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
fn the_parking_reader_reads_the_tool_and_never_reads_a_failure_as_absent() {
    assert_eq!(read_parking(Some(0), "D\n", ""), Ok(Some("D".to_owned())));
    assert_eq!(
        read_parking(Some(NO_AEROSPACE_EXIT), "AeroSpace is not running\n", ""),
        Ok(None)
    );
    for (code, out) in [
        (Some(2), ""),
        (Some(0), ""),
        (Some(0), "D\nT\n"),
        (None, "D\n"),
    ] {
        assert!(
            read_parking(code, out, "boom").is_err(),
            "{code:?} {out:?} must be an error"
        );
    }
}

/// The workspace watch the launch test runs, driven by a fake reader: it
/// fails only a move onto the parking workspace. A watch that never reads, or
/// counts every move, fails here.
#[test]
fn the_screen_watch_fails_only_a_move_to_the_parking_workspace() {
    let focused = |name: &str| Ok(Workspace::Focused(name.to_owned()));
    let mut watch = ScreenWatch::new("S", "D");
    for (i, read) in [
        focused("S"),
        focused("T"),
        focused("D"),
        focused("D"),
        focused("S"),
    ]
    .into_iter()
    .enumerate()
    {
        watch.read(read, &format!("read {i}"));
    }
    assert_eq!(watch.to_parking(), [("T".to_owned(), "D".to_owned())]);
    assert_eq!(watch.moves.len(), 3, "{watch:?}");
    let mut own = ScreenWatch::new("S", "D");
    own.read(focused("T"), "a");
    own.read(focused("S"), "b");
    assert!(own.to_parking().is_empty(), "{own:?}");
    assert_eq!(own.moves.len(), 2, "{own:?}");
    let mut blind = ScreenWatch::new("S", "D");
    blind.read(Err("cannot read".to_owned()), "mid-watch");
    blind.read(Ok(Workspace::Absent("gone".to_owned())), "after");
    assert_eq!(blind.unread.len(), 2, "{blind:?}");
}

/// Lines from WindowServer's log on this host, byte for byte apart from the
/// pids: two refusals and a grant to another app.
#[test]
fn the_front_request_reader_tells_refused_from_granted() {
    let text = "\
2026-10-12 22:06:15.927 E  WindowServer[623:13c8] [com.apple.SkyLight:processes] 1009cf[SetFrontProcessWithInfo]: CPS: Rejecting the request for pid 44896 due to the activation count being 0; launch ts=687377779543958, current time=687381384123750, window count = 0.
2026-10-12 22:06:15.948 E  WindowServer[623:13c8] [com.apple.SkyLight:processes] 1009cf[SetFrontProcessWithInfo]: CPS: The requested process (pid = 44896) presents 0 windows, is not a UI element and is frontable. Denying the request.
2026-10-12 17:12:24.054 Df WindowServer[623:13c8] [com.apple.SkyLight.processes:Focus] c0b2b[SetFrontProcessWithInfo]: [DeferringManager] Deferring events from frontmost process PSN 0x0-0x26e8ae64 (Hylla Test notoml) -> <pid: 35244>
2026-10-12 22:06:15.949 E  WindowServer[623:13c8] [com.apple.SkyLight:processes] 1009cf[SetFrontProcessWithInfo]: CPS: The requested process (pid = 448960) presents 0 windows, is not a UI element and is frontable. Denying the request.
";
    let seen = front_requests(text, 44896);
    assert_eq!(seen.held.len(), 1, "{seen:#?}");
    assert!(seen.held[0].contains("Rejecting the request"), "{seen:#?}");
    assert_eq!(seen.other.len(), 1, "{seen:#?}");
    assert!(seen.other[0].contains("is frontable"), "{seen:#?}");
    assert!(seen.granted.is_empty(), "{seen:#?}");
    let seen = front_requests(text, 35244);
    assert!(seen.held.is_empty() && seen.other.is_empty(), "{seen:#?}");
    assert_eq!(seen.granted.len(), 1, "{seen:#?}");
    // Wording the reader does not know is never read as the held refusal.
    let odd = "x WindowServer [SetFrontProcessWithInfo]: CPS: something new for pid 7 here";
    assert_eq!(front_requests(odd, 7).other.len(), 1);
}

#[test]
fn a_test_build_keeps_its_dock_icon_and_never_takes_the_front() {
    // Before the launch: what the developer's screen showed when it began.
    let start = focused_workspace().expect("AeroSpace's focused workspace");
    let mut screen = match &start {
        Workspace::Absent(why) => {
            eprintln!("SKIP the workspace watch: {why}");
            ScreenWatch::default()
        }
        Workspace::Focused(name) => {
            let parking = parking_workspace()
                .expect("the parking workspace")
                .expect("AeroSpace runs, so it parks test windows somewhere");
            eprintln!(
                "watching AeroSpace's focused workspace {name}; test windows park on {parking}"
            );
            ScreenWatch::new(name, &parking)
        }
    };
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
        screen.read(focused_workspace(), "mid-watch");
        std::thread::sleep(Duration::from_millis(100));
    }
    let pid = app.pid.expect("the launched app's pid");
    // Read once more after the app is gone: its exit may move the screen too.
    app.stop();
    screen.read(focused_workspace(), "after the app ended");
    let requests = front_requests_since(pid, started.elapsed()).expect("WindowServer's log");
    // Measured: AppKit and tao still SEND their launch requests while the app
    // is held; WindowServer refuses each because the app cannot be activated
    // at all. Any other refusal is one it judged on the app's windows and
    // grants once a window exists, so it fails as a grant does.
    eprintln!(
        "{} front requests from pid {pid}, refused as held:\n{}",
        requests.held.len(),
        requests.held.join("\n")
    );
    assert!(
        requests.granted.is_empty(),
        "WindowServer made {id} (pid {pid}) the front process:\n{}",
        requests.granted.join("\n")
    );
    assert!(
        requests.other.is_empty(),
        "WindowServer weighed bringing {id} (pid {pid}) in front instead of refusing a held \
         app ({HELD_REFUSAL:?}):\n{}",
        requests.other.join("\n")
    );
    assert!(
        took_front.is_empty(),
        "{id} was the front app at {took_front:?} after launch"
    );
    if !screen.moves.is_empty() {
        eprintln!(
            "the developer's own workspace switches while {id} ran: {:?}",
            screen.moves
        );
    }
    assert!(
        screen.to_parking().is_empty(),
        "AeroSpace's focused workspace moved onto the parking workspace {:?} ({:?}) while {id} \
         ran: the developer's screen must never follow a test window",
        screen.parking,
        screen.to_parking()
    );
    assert!(
        screen.unread.is_empty(),
        "AeroSpace's focused workspace could not be read: {:?}",
        screen.unread
    );
    // Held through its launch, the app reads as background-only until setup
    // makes it regular; it must end regular and never be an accessory.
    assert_eq!(
        seen.last().map(String::as_str),
        Some(REGULAR),
        "{id} must end a regular app with a Dock icon; LaunchServices recorded types {seen:?}"
    );
    assert!(
        seen.iter().all(|t| t == REGULAR || t == HELD),
        "{id} took a type other than held or regular: {seen:?}"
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
    // The app's own account, read from AppKit as setup released it: a regular
    // app (policy 0) with items in its menu bar. Held, it would have neither.
    let read = format!("focus: {id} reads back activation policy 0 and a main menu of ");
    let items = output
        .lines()
        .find_map(|l| l.split_once(&read).map(|(_, rest)| rest))
        .and_then(|rest| rest.trim_end().strip_suffix(" items"))
        .and_then(|n| n.trim().parse::<u32>().ok());
    eprintln!("{id} read back a regular app with a main menu of {items:?} items");
    assert!(
        items.is_some_and(|n| n > 0),
        "{id} did not read back a regular app with a menu bar; want {read:?}N items in:\n{output}"
    );
}
