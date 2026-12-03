//! Fault controls must exist in the test build and not in the shipped build.

#[test]
fn comment_confirmation_fault_events_follow_the_wdio_feature() {
    let binary = std::fs::read(env!("CARGO_BIN_EXE_hylla-app")).expect("read app binary");
    for event in [
        "wdio-hold-comment-confirmation",
        "wdio-release-comment-confirmation",
        "wdio-comment-confirmation-armed",
        "wdio-fail-next-card-read",
        "wdio-card-read-failure-armed",
        "wdio-card-read-failed",
        "wdio-drop-comment-before-write",
        "wdio-comment-transport-armed",
        "wdio transport response dropped before write",
        "HYLLA_WDIO_BOARD_REFRESH_CARD",
        "wdio-board-refresh-arm",
        "wdio-board-refresh-armed",
        "wdio-board-refresh-clear",
        "wdio-board-refresh-cleared",
        "wdio: owned board refresh failed",
    ] {
        let present = binary
            .windows(event.len())
            .any(|bytes| bytes == event.as_bytes());
        assert_eq!(present, cfg!(feature = "wdio"), "fault event {event}");
    }
}
