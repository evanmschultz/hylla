//! Face ID on a real iOS simulator against a real desktop responder. Host tests fake the Keychain;
//! only a simulator shows whether the system prompt gates the device key, what it says, and which
//! thread waits on it. Ignored by default because it drives a booted simulator; run it with
//! `--run-ignored only` and every `HYLLA_SIM_*` declaration below, or it fails naming the missing one.
//!
//! The installed app must be a signed build (`ios:build:sim:signed`): an unsigned one cannot reach
//! the Keychain at all, which would read as a lock that never opens.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use hylla_remote_link::handshake::{Mode, PSK_LEN};
use hylla_remote_link::pacing::KeystrokePolicy;
use hylla_remote_link::record::{LinkBounds, RecordBuckets};
use hylla_remote_link::test_responder::InProcessDesktop;
use tauri::async_runtime::block_on;

/// The endpoint the phone app names (`app/src/mobile/desktopLink.ts` `RPC_PATH`).
const PATH: &str = "/rpc";
/// The probe desktop's declaration; the phone learns every value from the link and ADMIT.
fn bounds() -> LinkBounds {
    let buckets = RecordBuckets::new(vec![256, 4096, 16_384]).expect("buckets");
    LinkBounds {
        max_frame: 2 * 1024 * 1024,
        handshake_timeout: Duration::from_secs(10),
        keystrokes: KeystrokePolicy::from_millis(20, 200, 1000, 256, &buckets).expect("pacing"),
        buckets,
    }
}
/// Loopback-only probe desktop; the offer is consumed by the one pairing below.
const PSK: [u8; PSK_LEN] = [0x5a; PSK_LEN];

const ENROLLED: &str = "com.apple.BiometricKit.enrollmentChanged";
const MATCH: &str = "com.apple.BiometricKit_Sim.pearl.match";
const NOMATCH: &str = "com.apple.BiometricKit_Sim.pearl.nomatch";

/// Everything the probe needs from the operator; nothing here has a default.
struct Declared {
    udid: String,
    bundle: String,
    out: PathBuf,
    /// How long a refused face must leave the desktop without a RESUME.
    quiet: Duration,
    /// How long any expected screen or admission may take to appear.
    settle: Duration,
    /// Pause after asking for the prompt before it is photographed and sampled.
    prompt: Duration,
}

fn declared(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not declared"))
}

fn declared_secs(name: &str) -> Duration {
    let raw = declared(name);
    Duration::from_secs(
        raw.parse()
            .unwrap_or_else(|_| panic!("{name} must be whole seconds, got {raw:?}")),
    )
}

impl Declared {
    fn from_env() -> Self {
        let out = PathBuf::from(declared("HYLLA_SIM_OUT"));
        std::fs::create_dir_all(&out).expect("create HYLLA_SIM_OUT");
        Self {
            udid: declared("HYLLA_SIM_UDID"),
            bundle: declared("HYLLA_SIM_BUNDLE_ID"),
            out,
            quiet: declared_secs("HYLLA_SIM_QUIET_SECS"),
            settle: declared_secs("HYLLA_SIM_SETTLE_SECS"),
            prompt: declared_secs("HYLLA_SIM_PROMPT_SECS"),
        }
    }
}

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{program} {args:?}: {e}"));
    assert!(
        out.status.success(),
        "{program} {args:?} exited {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct Sim<'a> {
    d: &'a Declared,
}

impl Sim<'_> {
    fn simctl(&self, args: &[&str]) -> String {
        let mut all = vec!["simctl"];
        all.extend_from_slice(args);
        run("xcrun", &all)
    }

    fn notify(&self, args: &[&str]) {
        let mut all = vec!["spawn", self.d.udid.as_str(), "notifyutil"];
        all.extend_from_slice(args);
        println!("notifyutil {args:?}");
        self.simctl(&all);
    }

    fn enrolled(&self) -> String {
        self.simctl(&["spawn", &self.d.udid, "notifyutil", "-g", ENROLLED])
            .trim()
            .to_owned()
    }

    fn screenshot(&self, name: &str) -> PathBuf {
        let path = self.d.out.join(format!("{name}.png"));
        self.simctl(&[
            "io",
            &self.d.udid,
            "screenshot",
            path.to_str().expect("utf-8 path"),
        ]);
        println!("screenshot {}", path.display());
        path
    }

    fn launch(&self) -> u32 {
        let line = self.simctl(&[
            "launch",
            "--terminate-running-process",
            &self.d.udid,
            &self.d.bundle,
        ]);
        let pid = line
            .trim()
            .rsplit(": ")
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| panic!("simctl launch printed no pid: {line:?}"));
        println!("launched {} pid {pid}", self.d.bundle);
        pid
    }

    fn idb(&self, args: &[&str]) -> String {
        let mut all = args.to_vec();
        all.extend_from_slice(&["--udid", &self.d.udid]);
        run("idb", &all)
    }

    /// Screen size in points, from the frontmost application element.
    fn screen(&self) -> (f64, f64) {
        let all: serde_json::Value =
            serde_json::from_str(&self.idb(&["ui", "describe-all"])).expect("describe-all is JSON");
        let frame = &all[0]["frame"];
        (
            frame["width"].as_f64().expect("width"),
            frame["height"].as_f64().expect("height"),
        )
    }

    /// WKWebView content is absent from `describe-all`, but `describe-point` reaches it, so the
    /// centre column is walked until an element with this exact label answers.
    fn find(&self, label: &str) -> Option<(f64, f64, bool)> {
        let (w, h) = self.screen();
        let mut y = 0.0;
        while y < h {
            // A point over no element exits non-zero; that only means keep walking.
            let at = Command::new("idb")
                .args([
                    "ui",
                    "describe-point",
                    &format!("{}", (w / 2.0) as i64),
                    &format!("{}", y as i64),
                    "--udid",
                    &self.d.udid,
                ])
                .output()
                .expect("idb runs");
            if let Ok(el) = serde_json::from_slice::<serde_json::Value>(&at.stdout) {
                if el["AXLabel"].as_str() == Some(label) {
                    let f = &el["frame"];
                    let (x0, y0) = (f["x"].as_f64().unwrap(), f["y"].as_f64().unwrap());
                    let (fw, fh) = (f["width"].as_f64().unwrap(), f["height"].as_f64().unwrap());
                    let enabled = el["enabled"].as_bool().unwrap_or(false);
                    return Some((x0 + fw / 2.0, y0 + fh / 2.0, enabled));
                }
            }
            y += 12.0;
        }
        None
    }

    fn wait_for(&self, label: &str, enabled: bool) -> (f64, f64) {
        let deadline = Instant::now() + self.d.settle;
        loop {
            if let Some((x, y, on)) = self.find(label) {
                if on || !enabled {
                    return (x, y);
                }
            }
            assert!(
                Instant::now() < deadline,
                "`{label}` never appeared{} within {:?}",
                if enabled { " enabled" } else { "" },
                self.d.settle
            );
            sleep(Duration::from_millis(500));
        }
    }

    fn tap(&self, (x, y): (f64, f64)) {
        self.idb(&[
            "ui",
            "tap",
            &format!("{}", x as i64),
            &format!("{}", y as i64),
        ]);
    }

    /// One-second host `sample` of the app while the prompt is up; the report names the thread
    /// waiting inside `SecItemCopyMatching`.
    fn sample(&self, pid: u32, name: &str) -> String {
        let path = self.d.out.join(format!("{name}.txt"));
        run(
            "sample",
            &[
                &pid.to_string(),
                "1",
                "-file",
                path.to_str().expect("utf-8 path"),
            ],
        );
        std::fs::read_to_string(&path).expect("sample report")
    }
}

/// Each thread's call graph from a `sample` report, keyed by its header line.
fn threads(report: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in report.lines() {
        let trimmed = line.trim_start();
        if trimmed.contains("Thread_") && line.starts_with("    ") && !line.starts_with("     ") {
            out.push((trimmed.to_owned(), String::new()));
        } else if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

fn write(out: &Path, name: &str, body: &str) {
    std::fs::write(out.join(name), body).expect("write probe record");
}

#[test]
#[ignore = "drives a booted iOS simulator; run with --run-ignored only and the HYLLA_SIM_* declarations"]
fn faceid_nomatch_keeps_the_link_closed_and_match_opens_it() {
    let d = Declared::from_env();
    let sim = Sim { d: &d };
    let mut desktop = block_on(InProcessDesktop::start(PATH, bounds(), Some(PSK)));
    let link = desktop.link(*desktop.public(), PSK).to_link_string();
    println!("probe desktop {}", desktop.addr());

    // Not enrolled yet, so nothing before the unlock tap can be answered by a face.
    sim.notify(&["-s", ENROLLED, "0"]);
    sim.notify(&["-p", ENROLLED]);
    let pid = sim.launch();

    let field = sim.wait_for("Pairing link", false);
    sim.tap(field);
    sim.idb(&["ui", "text", &link]);
    // The keyboard covers the Pair button; Return submits the same form (HID usage 0x28).
    sim.idb(&["ui", "key", "40"]);
    let paired = block_on(desktop.admitted_within(d.settle)).expect("the phone paired");
    assert_eq!(paired.mode, Mode::Pair);
    let confirm = sim.wait_for("It matches", true);
    sim.screenshot("00_fingerprint");
    sim.tap(confirm);

    let unlock = sim.wait_for("Unlock", true);
    sim.screenshot("01_locked_after_pair");
    assert!(
        block_on(desktop.admitted_within(d.quiet)).is_none(),
        "a locked phone reached the desktop before any unlock"
    );

    sim.notify(&["-s", ENROLLED, "1"]);
    sim.notify(&["-p", ENROLLED]);
    let enrolled = sim.enrolled();
    println!("enrolment state: {enrolled}");
    write(&d.out, "enrolment.txt", &enrolled);

    sim.tap(unlock);
    sleep(d.prompt);
    sim.screenshot("02_prompt");
    // No face has been presented yet: the Keychain must still be holding the device key.
    let unasked = block_on(desktop.admitted_within(d.quiet));
    assert!(
        unasked.is_none(),
        "the desktop saw a {:?} before any face was presented",
        unasked.map(|a| a.mode)
    );
    let report = sim.sample(pid, "02_sample");
    let waiting: Vec<String> = threads(&report)
        .into_iter()
        .filter(|(_, body)| body.contains("SecItemCopyMatching"))
        .map(|(head, _)| head)
        .collect();
    println!("threads inside SecItemCopyMatching: {waiting:?}");
    write(&d.out, "02_waiting_threads.txt", &waiting.join("\n"));
    assert!(
        !waiting.is_empty(),
        "no thread was waiting in SecItemCopyMatching while the prompt was up"
    );
    assert!(
        waiting.iter().all(|t| !t.contains("main-thread")),
        "the main thread waited on the Keychain prompt: {waiting:?}"
    );

    sim.notify(&["-p", NOMATCH]);
    assert!(
        block_on(desktop.admitted_within(d.quiet)).is_none(),
        "a non-matching face opened the link"
    );
    sim.screenshot("03_after_nomatch");

    sim.notify(&["-p", MATCH]);
    let resumed =
        block_on(desktop.admitted_within(d.settle)).expect("a matching face opened the link");
    sim.screenshot("04_after_match");
    assert_eq!(resumed.mode, Mode::Resume);
    assert_eq!(
        resumed.phone, paired.phone,
        "RESUME came from a different device key"
    );
}
