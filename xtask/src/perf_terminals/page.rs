//! What the app's page counts, through scripts WebDriver runs in it.
//!
//! The page's Tauri bridge is sealed (`__TAURI_INTERNALS__.invoke` is neither writable nor
//! configurable), so the counters sit where the bridge's traffic passes something replaceable:
//! - requests out: every IPC request is a `fetch` to the `ipc:` custom protocol;
//! - messages in: every reply, channel chunk and event is looked up in the bridge's own
//!   `callbacks` Map, whose `get` the instance can shadow;
//! - frames: a `requestAnimationFrame` loop, run only where declared, since it wakes the page;
//! - DOM mutations: a `MutationObserver`, which costs no wakeups of its own.
//!
//! The run's own requests carry the `x-hylla-perf-own` header and are counted apart.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use serde_json::Value;

use super::result::{Measured, PageCounters, PageReading, per_second};

/// Installs every counter it can, once per page; returns why each other one is not counted.
/// Argument: `{longFrameMs, mutations}`.
pub const INSTALL: &str = r##"
const opts = arguments[0];
const I = window.__TAURI_INTERNALS__;
if (!I) return { error: "the page has no __TAURI_INTERNALS__: it is not the app's Tauri page" };
if (window.__hyllaPerf) return window.__hyllaPerf.facts;
const zero = () => ({ invokes: 0, own: 0, byCommand: {}, deliveries: 0, channel: 0, bytes: 0, unsized: 0,
  frames: 0, longFrames: 0, maxGap: 0, last: null, mutations: 0, react: 0, hidden: 0 });
const p = { n: zero(), zero, facts: {}, framesOn: false, raf: 0 };
const f0 = window.fetch;
if (typeof f0 !== "function") {
  p.facts.invokes = "window.fetch is not a function, so the page's IPC requests cannot be seen";
} else {
  try {
    window.fetch = function (input, init) {
      const url = typeof input === "string" ? input : (input && input.url) || "";
      if (/^(ipc:\/\/|http:\/\/ipc\.localhost\/)/.test(url)) {
        const h = init && init.headers;
        const own = h && (typeof h.get === "function" ? h.get("x-hylla-perf-own") : h["x-hylla-perf-own"]);
        if (own) {
          p.n.own++;
        } else {
          p.n.invokes++;
          let cmd;
          try { cmd = decodeURIComponent(new URL(url).pathname.slice(1)); } catch (e) { cmd = "(unparsed)"; }
          p.n.byCommand[cmd] = (p.n.byCommand[cmd] || 0) + 1;
        }
      }
      return f0.apply(this, arguments);
    };
    p.facts.invokes = window.fetch === f0 ? "window.fetch could not be replaced" : null;
  } catch (e) {
    p.facts.invokes = "replacing window.fetch threw: " + e;
  }
}
const C = I.callbacks;
if (!(C instanceof Map)) {
  p.facts.deliveries = "__TAURI_INTERNALS__.callbacks is not a Map, so deliveries cannot be seen";
} else {
  const g = Map.prototype.get;
  const size = (m) => {
    if (m instanceof ArrayBuffer || ArrayBuffer.isView(m)) return m.byteLength;
    if (Array.isArray(m) && (m.length === 0 || typeof m[0] === "number")) return m.length;
    return null;
  };
  try {
    C.get = function (k) {
      const cb = g.call(this, k);
      if (!cb) return cb;
      return function (d) {
        p.n.deliveries++;
        // A channel message is `{message, index}`. Its payload is counted here alone: a chunk
        // fetched by request also passes as that request's reply, and would count twice.
        if (d !== null && typeof d === "object" && "message" in d && "index" in d) {
          p.n.channel++;
          const s = size(d.message);
          if (s === null) p.n.unsized++; else p.n.bytes += s;
        }
        return cb.apply(this, arguments);
      };
    };
    p.facts.deliveries = C.get === g ? "callbacks.get could not be shadowed" : null;
  } catch (e) {
    p.facts.deliveries = "shadowing callbacks.get threw: " + e;
  }
}
p.tick = (t) => {
  if (!p.framesOn) { p.raf = 0; return; }
  const n = p.n;
  n.frames++;
  if (n.last !== null) {
    const gap = t - n.last;
    if (gap > n.maxGap) n.maxGap = gap;
    if (gap > opts.longFrameMs) n.longFrames++;
  }
  n.last = t;
  p.raf = requestAnimationFrame(p.tick);
};
p.facts.frames = typeof requestAnimationFrame === "function" ? null
  : "the page has no requestAnimationFrame";
if (!opts.mutations) {
  p.facts.mutations = "not observed: the spec declares observe_mutations false";
} else {
  try {
    new MutationObserver((recs) => { p.n.mutations += recs.length; })
      .observe(document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
    p.facts.mutations = null;
  } catch (e) {
    p.facts.mutations = "MutationObserver threw: " + e;
  }
}
// A production build has no Profiler, and a devtools hook must exist before React loads, which a
// driver attached to a loaded page cannot arrange. React does assign a root's `current` field
// once per commit, so an accessor there counts commits on any build. Roots are found by the key
// React puts on each root's container, so every root counts, not only the one under #root.
p.reactRoots = new WeakSet();
p.rootCount = 0;
p.scan = () => {
  const refused = [];
  for (const el of [document.documentElement, ...document.querySelectorAll("*")]) {
    const k = Object.keys(el).find((k) => k.startsWith("__reactContainer$"));
    if (!k) continue;
    const root = el[k] && el[k].stateNode;
    if (!root || typeof root !== "object" || !("current" in root) || p.reactRoots.has(root)) continue;
    const d = Object.getOwnPropertyDescriptor(root, "current");
    if (!d || !d.configurable || !("value" in d)) {
      refused.push((el.id ? "#" + el.id : el.tagName) + ": its root's current field cannot be replaced");
      continue;
    }
    let cur = root.current;
    Object.defineProperty(root, "current", { configurable: true, enumerable: d.enumerable,
      get() { return cur; }, set(v) { cur = v; p.n.react++; } });
    p.reactRoots.add(root);
    p.rootCount++;
  }
  return refused;
};
{
  const refused = p.scan();
  p.facts.react = p.rootCount > 0 ? null
    : refused.length > 0 ? "no React root could be counted: " + refused.join("; ")
    : "no React root found: no element in the page carries a __reactContainer$ key, the key "
      + "React's createRoot sets on a root's container";
}
document.addEventListener("visibilitychange", () => { p.n.hidden++; });
window.__hyllaPerf = p;
return p.facts;
"##;

/// Counts React roots made since the last window, zeroes every counter and starts or stops the
/// frame loop. Argument: whether to count frames.
pub const RESET: &str = r##"
const p = window.__hyllaPerf;
if (!p) return { error: "the page's counters are not installed" };
p.scan();
p.n = p.zero();
p.framesOn = !!arguments[0];
if (p.framesOn && !p.raf) p.raf = requestAnimationFrame(p.tick);
return { visibility: document.visibilityState, hasFocus: document.hasFocus(), reactRoots: p.rootCount };
"##;

/// Reads every counter and stops the frame loop.
pub const READ: &str = r##"
const p = window.__hyllaPerf;
if (!p) return { error: "the page's counters are not installed" };
const n = p.n;
const framesOn = p.framesOn;
p.framesOn = false;
return { visibility: document.visibilityState, hasFocus: document.hasFocus(), framesOn,
  invokes: n.invokes, own: n.own, byCommand: n.byCommand, deliveries: n.deliveries,
  channel: n.channel, bytes: n.bytes, unsized: n.unsized, frames: n.frames, longFrames: n.longFrames,
  maxGap: n.maxGap, mutations: n.mutations, react: n.react, reactRoots: p.rootCount, hidden: n.hidden };
"##;

/// Calls a desktop command as the run's own: `[cmd, args, rawText or null, headers]`.
pub const INVOKE: &str = r##"
const done = arguments[arguments.length - 1];
const [cmd, args, raw, headers] = arguments;
const h = Object.assign({ "x-hylla-perf-own": "1" }, headers || {});
const body = raw === null ? args : new TextEncoder().encode(raw);
window.__TAURI_INTERNALS__.invoke(cmd, body, { headers: h })
  .then((ok) => done({ ok: ok === undefined ? null : ok }))
  .catch((err) => done({ err: String(err) }));
"##;

/// Sends the declared key chord to whatever has the page's focus, as the keyboard would.
pub const KEY: &str = r##"
const k = arguments[0];
const t = document.activeElement || document.body;
const handled = !t.dispatchEvent(new KeyboardEvent("keydown", { key: k.key, code: k.code,
  keyCode: k.key_code, metaKey: k.meta, ctrlKey: k.ctrl, altKey: k.alt, shiftKey: k.shift,
  bubbles: true, cancelable: true }));
return { handled, tabs: document.querySelectorAll("[data-tab-activation]").length };
"##;

fn reason(facts: &Value, key: &str, how: &str) -> Measured<String> {
    match facts.get(key) {
        Some(Value::Null) => Measured::Value(how.to_owned()),
        Some(Value::String(why)) if !why.trim().is_empty() => Measured::unavailable(why.clone()),
        other => Measured::unavailable(format!(
            "the page's install script gave no answer for {key} ({other:?})"
        )),
    }
}

/// Which counters the install script set up, from its reply.
pub fn counters(facts: &Value) -> Result<PageCounters> {
    if let Some(err) = facts.get("error") {
        bail!("installing the page's counters: {err}");
    }
    Ok(PageCounters {
        invokes: reason(facts, "invokes", "fetch to the ipc: protocol"),
        deliveries: reason(facts, "deliveries", "__TAURI_INTERNALS__.callbacks lookups"),
        frames: reason(facts, "frames", "requestAnimationFrame callbacks"),
        dom_mutations: reason(facts, "mutations", "MutationObserver records"),
        react_commits: reason(
            facts,
            "react",
            "writes to each React root's current field, found by its container's \
             __reactContainer$ key",
        ),
    })
}

/// What the window measured in the page.
pub struct Inputs<'a> {
    pub counters: &'a PageCounters,
    /// The reset script's reply at the window's start.
    pub start: &'a Value,
    /// The read script's reply at its end.
    pub end: &'a Value,
    pub seconds: f64,
    /// IPC requests the run itself made through the page during the window.
    pub own_expected: u64,
    pub driver_prefixes: &'a [String],
}

fn count(v: &Value, key: &str) -> Result<u64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|n| *n >= 0.0)
        .map(|n| n as u64)
        .ok_or_else(|| format!("the page's read gave no count for {key}"))
}

fn gated<T>(on: &Measured<String>, then: impl FnOnce() -> Result<T, String>) -> Measured<T> {
    match on {
        Measured::Value(_) => then().into(),
        Measured::Unavailable(why) => Measured::Unavailable(why.clone()),
    }
}

fn text(v: &Value, key: &str) -> Measured<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| Measured::Value(s.to_owned()))
        .unwrap_or_else(|| Measured::unavailable(format!("the page gave no {key}")))
}

/// Turns the page's raw counts into readings; every count it cannot stand behind says why.
pub fn reading(i: &Inputs) -> PageReading {
    let failed = [i.start, i.end].iter().find_map(|v| {
        v.get("error")
            .map(|e| format!("the page's counters failed: {e}"))
    });
    let c = i.counters;
    let all = |m: &Measured<String>| match &failed {
        Some(why) => Measured::unavailable(why.clone()),
        None => m.clone(),
    };
    let frames_on = i.end.get("framesOn").and_then(Value::as_bool) == Some(true);
    let hidden = count(i.end, "hidden").unwrap_or(0) > 0
        || [i.start, i.end]
            .iter()
            .any(|v| v.get("visibility").and_then(Value::as_str) != Some("visible"));
    let frames_gate = match all(&c.frames) {
        Measured::Value(_) if !frames_on => Measured::unavailable(
            "not counted here: frames are counted in busy windows, and in idle ones only when \
             frames_in_idle_windows is true, since the counter's own requestAnimationFrame loop \
             wakes the page and the app every frame",
        ),
        Measured::Value(_) if hidden => Measured::unavailable(
            "the page was hidden during the window: WebKit draws no frames for a hidden page, \
             so a count would read as a false zero",
        ),
        other => other,
    };
    let frames = gated(&frames_gate, || count(i.end, "frames"));
    let own = gated(&all(&c.invokes), || count(i.end, "own"));
    let invoke_gate = match (all(&c.invokes), &own) {
        (Measured::Value(_), Measured::Value(n)) if *n < i.own_expected => {
            Measured::unavailable(format!(
                "the page counted {n} of the run's own {} IPC requests: its IPC left fetch, so \
                 the app's own requests were not all counted",
                i.own_expected
            ))
        }
        (gate, _) => gate,
    };
    let by_command: Measured<BTreeMap<String, u64>> = gated(&invoke_gate, || {
        let map = i
            .end
            .get("byCommand")
            .and_then(Value::as_object)
            .ok_or("the page's read gave no requests by command")?;
        map.iter()
            .map(|(k, v)| {
                v.as_u64()
                    .map(|n| (k.clone(), n))
                    .ok_or_else(|| format!("the request count for {k} is not a number"))
            })
            .collect()
    });
    let is_driver = |cmd: &str| {
        i.driver_prefixes
            .iter()
            .any(|p| cmd.starts_with(p.as_str()))
    };
    let invokes = by_command.clone().map(|m| {
        m.iter()
            .filter(|(k, _)| !is_driver(k))
            .map(|(_, n)| n)
            .sum()
    });
    let driver_invokes = by_command
        .clone()
        .map(|m| m.iter().filter(|(k, _)| is_driver(k)).map(|(_, n)| n).sum());
    let app_by_command = by_command.map(|m| m.into_iter().filter(|(k, _)| !is_driver(k)).collect());
    let deliveries = gated(&all(&c.deliveries), || count(i.end, "deliveries"));
    let mutations = gated(&all(&c.dom_mutations), || count(i.end, "mutations"));
    let react_roots = gated(&all(&c.react_commits), || count(i.start, "reactRoots"));
    let react_gate = match (all(&c.react_commits), &react_roots) {
        (Measured::Value(_), Measured::Value(0)) => Measured::unavailable(
            "no React root was counted at this window's start: no element carried a \
             __reactContainer$ key",
        ),
        (Measured::Value(_), Measured::Unavailable(why)) => Measured::Unavailable(why.clone()),
        (gate, _) => gate,
    };
    PageReading {
        visibility_start: text(i.start, "visibility"),
        visibility_end: text(i.end, "visibility"),
        has_focus_end: i
            .end
            .get("hasFocus")
            .and_then(Value::as_bool)
            .map(Measured::Value)
            .unwrap_or_else(|| Measured::unavailable("the page gave no hasFocus")),
        frames_per_s: per_second(&frames, i.seconds),
        frames,
        long_frames: gated(&frames_gate, || count(i.end, "longFrames")),
        max_frame_gap_ms: gated(&frames_gate, || {
            i.end
                .get("maxGap")
                .and_then(Value::as_f64)
                .ok_or_else(|| "the page's read gave no maxGap".to_owned())
        }),
        invokes_per_s: per_second(&invokes, i.seconds),
        invokes,
        invokes_by_command: app_by_command,
        driver_invokes,
        own_invokes: own,
        deliveries_per_s: per_second(&deliveries, i.seconds),
        deliveries,
        channel_messages: gated(&all(&c.deliveries), || count(i.end, "channel")),
        channel_binary_bytes: gated(&all(&c.deliveries), || count(i.end, "bytes")),
        channel_not_binary: gated(&all(&c.deliveries), || count(i.end, "unsized")),
        dom_mutations_per_s: per_second(&mutations, i.seconds),
        dom_mutations: mutations,
        react_commits: gated(&react_gate, || count(i.end, "react")),
        react_roots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn all_on() -> PageCounters {
        counters(&json!({"invokes": null, "deliveries": null, "frames": null,
                         "mutations": null, "react": "no hook"}))
        .unwrap()
    }

    fn end() -> Value {
        json!({"visibility": "visible", "hasFocus": false, "framesOn": true,
               "invokes": 5, "own": 2, "byCommand": {"pty_sessions": 3, "plugin:wdio|x": 2},
               "deliveries": 40, "channel": 20, "bytes": 1000, "unsized": 4, "frames": 120,
               "longFrames": 3, "maxGap": 80.5, "mutations": 9, "react": 0, "hidden": 0})
    }

    fn read(end: &Value, own_expected: u64) -> PageReading {
        let c = all_on();
        let start = json!({"visibility": "visible", "hasFocus": false});
        reading(&Inputs {
            counters: &c,
            start: &start,
            end,
            seconds: 2.0,
            own_expected,
            driver_prefixes: &["plugin:wdio".to_owned()],
        })
    }

    #[test]
    fn counts_turn_into_readings_and_rates() {
        let r = read(&end(), 2);
        assert_eq!(r.frames, Measured::Value(120));
        assert_eq!(r.frames_per_s, Measured::Value(60.0));
        assert_eq!(r.invokes, Measured::Value(3));
        assert_eq!(r.driver_invokes, Measured::Value(2));
        assert_eq!(
            r.invokes_by_command,
            Measured::Value(BTreeMap::from([("pty_sessions".to_owned(), 3)]))
        );
        assert_eq!(r.deliveries_per_s, Measured::Value(20.0));
        assert_eq!(r.channel_messages, Measured::Value(20));
        assert_eq!(r.channel_binary_bytes, Measured::Value(1000));
        assert_eq!(r.max_frame_gap_ms, Measured::Value(80.5));
    }

    #[test]
    fn a_counter_the_page_could_not_install_is_a_reason_never_zero() {
        let r = read(&end(), 2);
        assert_eq!(r.react_commits, Measured::unavailable("no hook"));
        let c = counters(&json!({"invokes": "window.fetch could not be replaced",
            "deliveries": null, "frames": null, "mutations": null, "react": null}))
        .unwrap();
        let start = json!({"visibility": "visible"});
        let e = end();
        let r = reading(&Inputs {
            counters: &c,
            start: &start,
            end: &e,
            seconds: 2.0,
            own_expected: 0,
            driver_prefixes: &[],
        });
        for m in [&r.invokes, &r.own_invokes, &r.driver_invokes] {
            assert_eq!(
                *m,
                Measured::unavailable("window.fetch could not be replaced")
            );
        }
        assert!(matches!(r.invokes_per_s, Measured::Unavailable(_)));
    }

    #[test]
    fn requests_that_bypassed_the_counter_void_the_count() {
        let r = read(&end(), 3);
        let Measured::Unavailable(why) = r.invokes else {
            panic!("a count missing the run's own requests was reported")
        };
        assert!(why.contains("2 of the run's own 3"), "{why}");
    }

    #[test]
    fn frames_in_a_hidden_page_or_an_idle_window_are_not_a_zero() {
        let mut e = end();
        e["hidden"] = json!(1);
        assert!(matches!(read(&e, 2).frames, Measured::Unavailable(w) if w.contains("hidden")));
        let mut e = end();
        e["framesOn"] = json!(false);
        assert!(
            matches!(read(&e, 2).frames, Measured::Unavailable(w) if w.contains("frames_in_idle_windows"))
        );
    }

    #[test]
    fn a_page_whose_counters_vanished_says_so_everywhere() {
        let e = json!({"error": "the page's counters are not installed"});
        let r = read(&e, 0);
        for m in [&r.invokes, &r.deliveries, &r.dom_mutations, &r.frames] {
            assert!(
                matches!(m, Measured::Unavailable(w) if w.contains("not installed")),
                "{m:?}"
            );
        }
    }

    fn react_on(start: &Value, end: &Value) -> PageReading {
        let c = counters(&json!({"invokes": null, "deliveries": null, "frames": null,
                                 "mutations": null, "react": null}))
        .unwrap();
        reading(&Inputs {
            counters: &c,
            start,
            end,
            seconds: 2.0,
            own_expected: 2,
            driver_prefixes: &[],
        })
    }

    #[test]
    fn react_commits_are_counted_on_every_root_the_window_found() {
        let c = counters(&json!({"react": null})).unwrap();
        let Measured::Value(how) = &c.react_commits else {
            panic!(
                "an installed root accessor read as unavailable: {:?}",
                c.react_commits
            )
        };
        assert!(
            how.contains("current") && how.contains("__reactContainer$"),
            "{how}"
        );
        let mut e = end();
        e["react"] = json!(7);
        let start = json!({"visibility": "visible", "reactRoots": 2});
        let r = react_on(&start, &e);
        assert_eq!(r.react_commits, Measured::Value(7));
        assert_eq!(r.react_roots, Measured::Value(2));
    }

    #[test]
    fn a_window_with_no_react_root_names_what_it_looked_for() {
        let mut e = end();
        e["react"] = json!(0);
        let r = react_on(&json!({"visibility": "visible", "reactRoots": 0}), &e);
        assert!(
            matches!(&r.react_commits, Measured::Unavailable(w) if w.contains("__reactContainer$")),
            "{:?}",
            r.react_commits
        );
        let r = react_on(&json!({"visibility": "visible"}), &e);
        assert!(
            matches!(&r.react_commits, Measured::Unavailable(w) if w.contains("reactRoots")),
            "{:?}",
            r.react_commits
        );
        assert!(matches!(r.react_roots, Measured::Unavailable(_)));
    }

    /// A page made of plain objects with the parts the scripts touch: the Tauri bridge's
    /// `callbacks` Map and `fetch`, two React root containers (one added later), a
    /// MutationObserver and a frame queue the driver runs by hand. It runs the scripts as
    /// WebDriver does, as function bodies given `arguments`, and prints what they returned.
    const PAGE: &str = r##"
const S = JSON.parse(require("fs").readFileSync(0, "utf8"));
const run = (src, ...args) => new Function(src).apply(null, args);
const frames = [];
let observer = null;
const callbacks = new Map();
const delivered = [];
callbacks.set(7, (d) => { delivered.push(d); return "cb"; });
const forwarded = [];
const root = { current: "first" };
const rootEl = { id: "root", tagName: "DIV" };
rootEl["__reactContainer$abc"] = { stateNode: root };
const els = [rootEl, { id: "", tagName: "SPAN" }];
globalThis.window = { __TAURI_INTERNALS__: { callbacks },
  fetch(url, init) { forwarded.push(url); return "sent"; } };
globalThis.document = { documentElement: { tagName: "HTML" },
  querySelectorAll: (sel) => (sel === "*" ? els : []), addEventListener() {},
  visibilityState: "visible", hasFocus: () => false };
globalThis.requestAnimationFrame = (cb) => { frames.push(cb); return frames.length; };
globalThis.MutationObserver = class { constructor(cb) { observer = cb; } observe() {} };
const out = {};
out.facts = run(S.install, { longFrameMs: 50, mutations: true });
root.current = "a"; root.current = "b"; root.current = "c";
out.currentRead = root.current;
out.sent = [
  window.fetch("ipc://localhost/pty_sessions", { headers: {} }),
  window.fetch("ipc://localhost/pty_write", { headers: { "x-hylla-perf-own": "1" } }),
  window.fetch("http://ipc.localhost/plugin%3Awdio%7Cx", { headers: new Map() }),
  window.fetch("https://example.com/", {}),
];
const cb = window.__TAURI_INTERNALS__.callbacks.get(7);
out.cbResult = cb({ message: new Uint8Array(5), index: 0 });
cb({ message: [1, 2, 3], index: 1 });
cb({ message: "text", index: 2 });
cb({ event: "x" });
out.unknownCallback = window.__TAURI_INTERNALS__.callbacks.get(99) === undefined;
observer([{}, {}]);
out.first = run(S.read);
const late = { current: 0 };
const lateEl = { id: "late", tagName: "DIV" };
lateEl["__reactContainer$def"] = { stateNode: late };
els.push(lateEl);
out.reset = run(S.reset, true);
late.current = 1; root.current = "d";
frames.shift()(1000); frames.shift()(1016); frames.shift()(1100);
out.second = run(S.read);
frames.shift()(1116);
out.framesLeft = frames.length;
out.again = run(S.install, { longFrameMs: 50, mutations: true });
run(S.reset, false);
root.current = "e";
out.third = run(S.read);
out.forwarded = forwarded;
out.delivered = delivered.length;
process.stdout.write(JSON.stringify(out));
"##;

    /// Node is the JavaScript engine the repo's toolchain already requires (`cargo xtask
    /// doctor` checks it), so the scripts run for real with no new dependency.
    fn run_page() -> Value {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new("node")
            .args(["-e", PAGE])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node runs the page scripts; the repo's toolchain requires it");
        let input = serde_json::json!({"install": INSTALL, "reset": RESET, "read": READ});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "node: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// The installed counters count what passes them and hand every call on unchanged; React
    /// roots are found by their container's key, a root added later is found at the next
    /// window, and a second install counts nothing twice.
    #[test]
    fn the_installed_scripts_count_a_page_they_run_in() {
        let out = run_page();
        assert_eq!(
            out["facts"],
            json!({"invokes": null, "deliveries": null, "frames": null, "mutations": null,
                   "react": null})
        );
        assert_eq!(out["currentRead"], json!("c"));
        assert_eq!(out["sent"], json!(["sent", "sent", "sent", "sent"]));
        assert_eq!(out["forwarded"].as_array().unwrap().len(), 4);
        assert_eq!(out["cbResult"], json!("cb"));
        assert_eq!(out["delivered"], json!(4));
        assert_eq!(out["unknownCallback"], json!(true));
        assert_eq!(
            out["first"],
            json!({"visibility": "visible", "hasFocus": false, "framesOn": false,
                   "invokes": 2, "own": 1,
                   "byCommand": {"pty_sessions": 1, "plugin:wdio|x": 1},
                   "deliveries": 4, "channel": 3, "bytes": 8, "unsized": 1,
                   "frames": 0, "longFrames": 0, "maxGap": 0, "mutations": 2,
                   "react": 3, "reactRoots": 1, "hidden": 0})
        );
        assert_eq!(
            out["reset"],
            json!({"visibility": "visible", "hasFocus": false, "reactRoots": 2})
        );
        let second = &out["second"];
        assert_eq!(second["react"], json!(2));
        assert_eq!(second["framesOn"], json!(true));
        assert_eq!(
            (&second["frames"], &second["longFrames"], &second["maxGap"]),
            (&json!(3), &json!(1), &json!(84))
        );
        assert_eq!(second["invokes"], json!(0));
        // Once read, the frame loop stops at its next frame.
        assert_eq!(out["framesLeft"], json!(0));
        assert_eq!(out["again"], out["facts"]);
        assert_eq!(out["third"]["react"], json!(1));
        assert_eq!(out["third"]["frames"], json!(0));
    }

    #[test]
    fn the_run_marks_its_requests_with_the_header_the_counter_skips() {
        for script in [INSTALL, INVOKE] {
            assert!(script.contains("\"x-hylla-perf-own\""));
        }
    }

    #[test]
    fn an_install_that_failed_outright_fails_loud() {
        assert!(counters(&json!({"error": "no bridge"})).is_err());
        let c = counters(&json!({})).unwrap();
        assert!(matches!(c.invokes, Measured::Unavailable(w) if w.contains("no answer")));
        // A blank reason from the page is no reason: it is named as a missing answer.
        let c = counters(&json!({"invokes": "  "})).unwrap();
        assert!(matches!(c.invokes, Measured::Unavailable(w) if w.contains("no answer")));
    }
}
