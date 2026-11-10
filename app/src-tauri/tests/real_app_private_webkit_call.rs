//! The `wdio` test build keeps a parked window's page visible through one private WebKit setter
//! (`src/wdio_native.rs`). A shipped build must not carry it, and only the built binary can show
//! what it carries: a selector the code sends is a name in the binary.
//!
//! WHY ignored in the `wdio` build alone: the gate's real-app tier builds with `wdio` and runs
//! only ignored tests, and its Tauri tier builds without `wdio` and runs only the rest. Each tier
//! then runs this test once, on the binary it built.

mod real_app;

const SETTER: &[u8] = b"_setWindowOcclusionDetectionEnabled:";

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens parked windows: requires HYLLA_REALAPP_BIN"]
async fn ten_parked_launches_remain_visible_and_paint() {
    let bin = real_app::wdio_bin("ten_parked_launches_remain_visible_and_paint");
    for launch in 1..=10 {
        let data = tempfile::tempdir().expect("fresh launch data");
        let app = real_app::RealApp::launch(&bin, data.path()).await;
        let seen = app
            .run_async(
                "const done = arguments[arguments.length - 1];
                 requestAnimationFrame(() => done({ visibility: document.visibilityState, painted: true }));
                 setTimeout(() => done({ visibility: document.visibilityState, painted: false }), 2000);",
            )
            .await;
        println!("parked launch {launch}/10: {seen}");
        let owned = app.end().await;
        drop(owned);
        assert_eq!(seen["visibility"], "visible", "launch {launch}: {seen}");
        assert_eq!(seen["painted"], true, "launch {launch}: {seen}");
    }
}

/// The setter's name is in the app binary exactly when the build is the macOS `wdio` one, so the
/// same test proves the shipped build lacks it and that the search finds it where it is.
#[test]
#[cfg_attr(
    feature = "wdio",
    ignore = "the real-app tier runs it on the wdio binary"
)]
fn only_the_wdio_build_carries_the_private_occlusion_setter() {
    let bin = std::fs::read(env!("CARGO_BIN_EXE_hylla-app")).expect("read the app binary");
    let carried = bin.windows(SETTER.len()).any(|w| w == SETTER);
    let driven = cfg!(all(feature = "wdio", target_os = "macos"));
    assert_eq!(
        carried,
        driven,
        "the app binary {} the private WebKit setter {}; it belongs in the macOS wdio build alone",
        if carried { "carries" } else { "lacks" },
        String::from_utf8_lossy(SETTER),
    );
}
