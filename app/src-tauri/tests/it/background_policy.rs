//! A test build ends a regular app with its Dock icon, is never made the front
//! app, and never takes the developer's screen to the parking workspace. An
//! accessory app (no Dock icon) is what the developer's window manager
//! ignores, so its windows stayed on his screen instead of being moved to the
//! parking workspace. The launch's own bundle id (`app.hylla.test.bg-<test>-<hash>-<n>`)
//! is a test build's, though the binary was compiled as the real app.

#![cfg(target_os = "macos")]

use crate::background;

use std::path::Path;
use std::time::{Duration, Instant};

use background::{
    app_type, asns, front_bundle, front_requests, front_requests_since, read_query, record_field,
    settle, settled_workspace, ScreenWatch, Workspace, HELD_REFUSAL, HOOK_NO_MANAGER,
};

/// The `type` LaunchServices records for a regular app, one with a Dock icon.
const REGULAR: &str = "Foreground";
/// The `type` it records while the app is held (`Prohibited`): no Dock icon,
/// never active.
const HELD: &str = "BackgroundOnly";

/// `lsappinfo info <ASN>` on macOS 27.0.1, byte for byte from this host.
const FULL_RECORD: &str = "\"Finder\" ASN:0x0-0x42042: \n    bundleID=\"com.apple.finder\"\n    bundle path=\"/System/Library/CoreServices/Finder.app\"\n    executable path=\"/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder\"\n    pid = 1746 token=[sess=100016 pid=1746 uid:501,501,501 g:20,20 pV:4522] type=\"Foreground\" flavor=3 Version=\"1865\" fileType=\"FNDR\" creator=\"MACS\" Arch=ARM64 \n    coalition: 1623\n";

/// `lsappinfo info -only ApplicationType` on macOS 27.0.1: the whole record,
/// every other field NULL.
const ONLY_RECORD: &str = "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n    bundle path=[ NULL ] \n    executable path=[ NULL ] \n !cgsConnection !signalled type=\"Foreground\" flavor=[ NULL ]  Version=[ NULL ]  Arch=!!none \n\n";

#[test]
fn the_record_reader_reads_a_field_and_refuses_a_layout_without_it() {
    assert_eq!(
        record_field(FULL_RECORD, "type"),
        Ok(Some(REGULAR.to_owned()))
    );
    assert_eq!(
        record_field(FULL_RECORD, "bundleID"),
        Ok(Some("com.apple.finder".to_owned()))
    );
    assert_eq!(
        record_field(ONLY_RECORD, "type"),
        Ok(Some(REGULAR.to_owned()))
    );
    assert_eq!(record_field(ONLY_RECORD, "bundleID"), Ok(None));
    // The record's `fileType=` is never read as `type=`.
    let file_type_only = "    pid = 7 fileType=\"FNDR\" \n";
    assert!(record_field(file_type_only, "type").is_err());
    // One quoted key per line, as `-only` prints before macOS 27: no `type=`,
    // so a layout without the field is an error, never "not recorded yet".
    let quoted = "\"ApplicationType\"=\"Foreground\"\n\"pid\"=46702\n";
    assert!(record_field(quoted, "type").is_err());
    assert!(record_field("\"CFBundleIdentifier\"=\"x\"\n", "bundleID").is_err());
    assert!(record_field("", "type").is_err());
}

#[test]
fn the_asn_reader_gives_the_bare_form_from_find_and_front() {
    assert_eq!(asns("ASN:0x0-0x42042-\"Finder\":"), ["ASN:0x0-0x42042:"]);
    assert_eq!(
        asns("ASN:0x0-0x27e3be14: (in front) \n"),
        ["ASN:0x0-0x27e3be14:"]
    );
    assert_eq!(
        asns("ASN:0x0-0x1-\"a\": ASN:0x0-0x2-\"b\":"),
        ["ASN:0x0-0x1:", "ASN:0x0-0x2:"]
    );
    assert!(asns("").is_empty());
}

/// A blind read is read again before it counts; a read naming a workspace,
/// the parking one above all, is taken at once.
#[test]
fn a_blind_workspace_read_is_read_again_and_a_seen_one_never_is() {
    let pause = Duration::ZERO;
    let mut reads = vec![
        Ok(seen("S", "D")),
        Ok(Workspace::Absent("not running".to_owned())),
    ];
    let got = settle(|| reads.pop().expect("a read"), 5, pause);
    assert_eq!(got, Ok(seen("S", "D")));
    assert!(reads.is_empty());
    let mut reads = vec![Ok(seen("S", "D")), Ok(seen("D", "D"))];
    let got = settle(|| reads.pop().expect("a read"), 5, pause);
    assert_eq!(
        got,
        Ok(seen("D", "D")),
        "the move to parking is taken at once"
    );
    assert_eq!(reads.len(), 1);
    let mut n = 0;
    let got = settle(
        || {
            n += 1;
            Err(format!("boom {n}"))
        },
        3,
        pause,
    );
    let err = got.expect_err("blind every time stays a failure");
    assert!(err.contains("boom 1") && err.contains("boom 3"), "{err}");
    let got = settle(|| Ok(Workspace::Absent("gone".to_owned())), 3, pause);
    assert!(
        matches!(got, Ok(Workspace::Absent(ref why)) if why.contains("3 reads")),
        "{got:?}"
    );
    // Through the watch: a persistent blind read is still unread.
    let mut watch = ScreenWatch::new("S", "D");
    watch.read(settle(|| Err("x".to_owned()), 2, pause), "mid-watch");
    assert_eq!(watch.unread.len(), 1, "{watch:?}");
}

fn seen(name: &str, parking: &str) -> Workspace {
    Workspace::Focused {
        name: name.to_owned(),
        parking: parking.to_owned(),
    }
}

/// The window hook must name both workspaces. Only its no-window-manager exit
/// means absent; any other failure must remain an error.
#[test]
fn the_query_reader_names_both_workspaces_and_never_reads_a_failure_as_absent() {
    assert_eq!(
        read_query(Some(0), "focused S\nparking D\n", ""),
        Ok(seen("S", "D"))
    );
    assert_eq!(
        read_query(Some(0), "parking D\nfocused 1 Main\n", ""),
        Ok(seen("1 Main", "D"))
    );
    assert!(
        matches!(
            read_query(Some(HOOK_NO_MANAGER), "no window manager here\n", ""),
            Ok(Workspace::Absent(ref why)) if why.contains("no window manager here")
        ),
        "the no-window-manager exit must read as absent, with the hook's words"
    );
    for (name, code, out) in [
        ("a hook that predates the query, no manager", Some(0), ""),
        ("a hook that predates the query", Some(75), ""),
        ("a failing exit", Some(1), "focused S\nparking D\n"),
        ("killed", None, "focused S\nparking D\n"),
        ("no parking line", Some(0), "focused S\n"),
        ("a key twice", Some(0), "focused S\nfocused T\n"),
        (
            "an extra line",
            Some(0),
            "focused S\nparking D\nparking E\n",
        ),
        ("lines without keys", Some(0), "S\nD\n"),
    ] {
        let got = read_query(code, out, "boom");
        assert!(
            got.as_ref().is_err_and(|e| e.contains("predates")),
            "{name}: must be an error that names an old hook, never absent: {got:?}"
        );
    }
}

/// The workspace watch the launch test runs, driven by fake reads: it fails
/// only a move onto the parking workspace. A watch that never reads, or
/// counts every move, fails here.
#[test]
fn the_screen_watch_fails_only_a_move_to_the_parking_workspace() {
    let focused = |name: &str| Ok(seen(name, "D"));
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
    let mut moved = ScreenWatch::new("S", "D");
    moved.read(Ok(seen("S", "E")), "mid-watch");
    assert_eq!(moved.unread.len(), 1, "{moved:?}");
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
    let start = settled_workspace().expect("the window hook's answer");
    let mut screen = match &start {
        Workspace::Absent(why) => {
            eprintln!("SKIP the workspace watch, the screen is NOT WATCHED: {why}");
            ScreenWatch::default()
        }
        Workspace::Focused { name, parking } => {
            eprintln!("watching the focused workspace {name}; test windows park on {parking}");
            ScreenWatch::new(name, parking)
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
    let mut type_unread = None;
    let mut took_front = Vec::new();
    let mut front_reads = 0_u32;
    let mut front_unread = Vec::new();
    let mut set_up = None;
    let started = Instant::now();
    // Watched from the launch until well after setup names its identity, to
    // cover the page loading and both of its show calls; setup comes late on
    // a loaded machine, so the watch follows it, up to a bound.
    while set_up.is_none_or(|at: Duration| started.elapsed() < at + Duration::from_secs(15))
        && started.elapsed() < Duration::from_secs(120)
    {
        assert!(app.alive(), "the app ended early: {}", app.exit_report());
        match app_type(&id) {
            Ok(Some(kind)) => {
                if seen.last() != Some(&kind) {
                    seen.push(kind);
                }
            }
            Ok(None) => {}
            Err(e) => type_unread = Some(e),
        }
        match front_bundle() {
            Ok(Some(front)) => {
                front_reads += 1;
                if front == id {
                    took_front.push(started.elapsed());
                }
            }
            Ok(None) => {}
            Err(e) => front_unread.push(e),
        }
        if set_up.is_none() && app.output().contains("focus: app.hylla") {
            set_up = Some(started.elapsed());
        }
        if screen.start.is_some() {
            screen.read(settled_workspace(), "mid-watch");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let pid = app.pid.expect("the launched app's pid");
    // Read once more after the app is gone: its exit may move the screen too.
    app.stop();
    if screen.start.is_some() {
        screen.read(settled_workspace(), "after the app ended");
    }
    assert!(
        front_unread.is_empty(),
        "the front app's record could not be read, so the front was not watched: {:?}",
        front_unread.first()
    );
    if front_reads == 0 {
        eprintln!("SKIP the front-app watch, NOT WATCHED: no app was in front while {id} ran");
    }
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
        "the focused workspace moved onto the parking workspace {:?} ({:?}) while {id} \
         ran: the developer's screen must never follow a test window",
        screen.parking,
        screen.to_parking()
    );
    assert!(
        screen.unread.is_empty(),
        "the focused workspace could not be read: {:?}",
        screen.unread
    );
    // Held through its launch, the app reads as background-only until its
    // release makes it regular, in setup or on a later run-loop turn; it must
    // end regular and never be an accessory.
    assert_eq!(
        seen.last().map(String::as_str),
        Some(REGULAR),
        "{id} must end a regular app with a Dock icon; LaunchServices recorded types {seen:?}; \
         last unreadable record: {type_unread:?}"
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
    // The app's own account, read from AppKit as the release made it regular,
    // in setup or on a later run-loop turn: a regular app (policy 0) with
    // items in its menu bar. Held, it would have neither.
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
