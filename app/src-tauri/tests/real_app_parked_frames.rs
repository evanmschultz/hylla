//! A parked test window's screenshot shows the page as it is now.
//!
//! The wdio build turns WebKit's occlusion detection off, so a parked page
//! never reads `hidden`. That is honest only if WebKit still paints such a
//! window: else every screenshot check passes on a frame from before the DOM
//! the test just asserted on. Each round paints the whole page one new colour,
//! waits the frame [`RealApp::screenshot`] waits, takes the window's pixels,
//! and has the page decode them: the colour seen must be the one just set.
//! Each round also reads whether AppKit counts the window occluded, so a run
//! says how many of its rounds proved this for a window nobody could see.

mod real_app;

use real_app::RealApp;

/// Rounds, each a colour the round before did not have.
const ROUNDS: u32 = 24;

/// Covers the page in `arguments[0]` and answers after the frame that paints it.
const PAINT: &str = r"
const [colour, done] = [arguments[0], arguments[arguments.length - 1]];
let cover = document.getElementById('parked-frames-cover');
if (!cover) {
  cover = document.createElement('div');
  cover.id = 'parked-frames-cover';
  cover.style.cssText = 'position:fixed;inset:0;z-index:2147483647;pointer-events:none';
  document.body.appendChild(cover);
}
cover.style.background = colour;
requestAnimationFrame(() => done({ visibility: document.visibilityState }));
setTimeout(() => done({ visibility: document.visibilityState, painted: false }), 2000);
";

/// Decodes the PNG in `arguments[0]` and answers the colour at its middle.
const DECODE: &str = r"
const [b64, done] = [arguments[0], arguments[arguments.length - 1]];
const img = new Image();
img.onload = () => {
  const c = document.createElement('canvas');
  c.width = img.width;
  c.height = img.height;
  const g = c.getContext('2d');
  g.drawImage(img, 0, 0);
  const [r, gr, b] = g.getImageData(img.width >> 1, img.height >> 1, 1, 1).data;
  done({ rgb: [r, gr, b], size: [img.width, img.height] });
};
img.onerror = () => done({ error: 'the screenshot is not a PNG the page can read' });
img.src = 'data:image/png;base64,' + b64;
";

/// Round `n`'s colour: no two rounds alike, and none near another.
fn colour(n: u32) -> [u8; 3] {
    let n = n as u8;
    [
        n.wrapping_mul(97),
        255 - n.wrapping_mul(53),
        n.wrapping_mul(29),
    ]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "native: needs a wdio binary"]
async fn a_parked_window_screenshot_shows_the_page_just_painted() {
    let _workspace =
        real_app::WorkspaceGuard::begin("a_parked_window_screenshot_shows_the_page_just_painted");
    let test = "a_parked_window_screenshot_shows_the_page_just_painted";
    let bin = real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    let app = RealApp::launch(&bin, data.path()).await;
    let report = data.path().join("window-state.json");
    let mut seen = Vec::new();
    rounds(&app, &report, "main", &mut seen).await;
    // The Settings window is a window of its own, parked as the main one is.
    let opened = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('open_settings_window', { tab: null })
               .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
        )
        .await;
    assert_eq!(opened["ok"], true, "Settings did not open: {opened}");
    app.switch_to("settings").await;
    // Drawn, not only loaded: a script sent to the first blank page is lost
    // when the window moves on to the Settings page.
    app.until_ok(
        "the Settings page drawn",
        std::time::Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         done({ ok: location.pathname.endsWith('settings.html')
             && document.readyState === 'complete'
             && (document.getElementById('settings-root')?.childElementCount ?? 0) > 0 });",
    )
    .await;
    rounds(&app, &report, "settings", &mut seen).await;
    drop(app.end().await);
    // A screen's colour profile can move each value a little, so a round
    // reads as the round whose colour is nearest to what was seen.
    let nearest = |got: &serde_json::Value| -> Option<u32> {
        let px: Vec<i64> = got["rgb"]
            .as_array()?
            .iter()
            .map(|v| v.as_i64())
            .collect::<Option<_>>()?;
        (0..ROUNDS).min_by_key(|&m| {
            colour(m)
                .iter()
                .zip(&px)
                .map(|(&c, &p)| (i64::from(c) - p).pow(2))
                .sum::<i64>()
        })
    };
    // A frame the page never got (its rAF frozen) is as wrong as a stale one.
    let stale: Vec<_> = seen
        .iter()
        .filter(|r| nearest(&r.got) != Some(r.n) || r.painted.get("painted").is_some())
        .map(|r| (r.window, r.n, &r.painted, &r.got, nearest(&r.got)))
        .collect();
    assert!(
        stale.is_empty(),
        "{} of {} rounds did not paint, or showed another colour: {stale:?}",
        stale.len(),
        seen.len()
    );
}

/// One round's record.
struct Round {
    window: &'static str,
    n: u32,
    painted: serde_json::Value,
    got: serde_json::Value,
}

/// [`ROUNDS`] rounds in the window the session drives, labelled `window`.
async fn rounds(
    app: &RealApp,
    report: &std::path::Path,
    window: &'static str,
    seen: &mut Vec<Round>,
) {
    let mut occluded_rounds = 0;
    for n in 0..ROUNDS {
        let [r, g, b] = colour(n);
        let painted = app
            .run_async_with(PAINT, serde_json::json!([format!("rgb({r},{g},{b})")]))
            .await;
        let shot = app.window_png_b64().await;
        // AppKit's word, which the page in this build no longer hears.
        let state = app
            .native_input(report, serde_json::json!({ "kind": "window_state" }))
            .await;
        let occluded = state["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["label"] == window))
            .and_then(|w| w["occluded"].as_bool())
            .unwrap_or_else(|| panic!("no occlusion for the {window} window in {state}"));
        occluded_rounds += u32::from(occluded);
        let got = app.run_async_with(DECODE, serde_json::json!([shot])).await;
        println!(
            "{window} round {n}: set {:?}, painted {painted}, occluded {occluded}, seen {got}",
            [r, g, b]
        );
        seen.push(Round {
            window,
            n,
            painted,
            got,
        });
    }
    println!("{window}: {occluded_rounds} of {ROUNDS} rounds ran with the window occluded");
}
