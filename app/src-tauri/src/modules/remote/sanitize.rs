//! Phone-path output filter: a remote viewer must never receive a clipboard
//! write, an undeclared OSC, or an APC/DCS/PM/SOS payload (graphics, device
//! control) from a shell it merely watches. The desktop path is upstream of
//! the fanout and never passes through here.
//!
//! Streaming, because flusher chunk boundaries are arbitrary; one instance per
//! replay-then-live stream, rebuilt on every resync. Every drop is logged with
//! its reason, never its payload: an OSC 52 body is clipboard content.

use std::sync::Arc;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// The declared phone OSC policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OscPolicy {
    /// Selectors a phone xterm may act on; everything else is dropped by not
    /// being here.
    pub selectors: Arc<[u32]>,
    /// Bound on the OSC bytes held while the selector's verdict waits for the
    /// terminator; past it the string is discarded through its terminator, as
    /// a terminal would swallow it, never forwarded raw.
    pub max_bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Osc,
    /// DCS, APC, PM, SOS: ended only by ST. Carries its introducer.
    Forbidden(u8),
    /// An OSC past the declared bound: ended by BEL or ST, never held.
    Discard,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Osc | Kind::Discard => "OSC",
            Kind::Forbidden(b'P') => "DCS",
            Kind::Forbidden(b'_') => "APC",
            Kind::Forbidden(b'^') => "PM",
            Kind::Forbidden(_) => "SOS",
        }
    }
}

#[derive(Clone, Copy)]
enum State {
    Idle,
    Esc,
    Str { kind: Kind, esc: bool },
}

pub(super) struct OutputSanitizer {
    policy: OscPolicy,
    state: State,
    /// Bytes of the OSC being held, introducer included; forbidden strings
    /// only count.
    held: Vec<u8>,
    len: usize,
    /// Selector of an OSC that went past the bound, for its drop line.
    discarded: String,
}

impl OutputSanitizer {
    pub(super) fn new(policy: OscPolicy) -> Self {
        Self {
            policy,
            state: State::Idle,
            held: Vec::new(),
            len: 0,
            discarded: String::new(),
        }
    }

    pub(super) fn process(&mut self, input: &[u8], out: &mut Vec<u8>) {
        for &b in input {
            self.step(b, out);
        }
    }

    fn step(&mut self, b: u8, out: &mut Vec<u8>) {
        match self.state {
            State::Idle => {
                if b == ESC {
                    self.state = State::Esc;
                } else {
                    out.push(b);
                }
            }
            State::Esc => {
                let kind = match b {
                    b']' => Some(Kind::Osc),
                    b'P' | b'_' | b'^' | b'X' => Some(Kind::Forbidden(b)),
                    _ => None,
                };
                match kind {
                    Some(kind) => {
                        self.held.clear();
                        if kind == Kind::Osc {
                            self.held.extend_from_slice(&[ESC, b]);
                        }
                        self.len = 2;
                        self.state = State::Str { kind, esc: false };
                    }
                    None if b == ESC => out.push(ESC),
                    None => {
                        out.extend_from_slice(&[ESC, b]);
                        self.state = State::Idle;
                    }
                }
            }
            State::Str { kind, esc } => {
                if esc {
                    if b == b'\\' {
                        self.hold(kind, &[ESC, b]);
                        self.finish(kind, out);
                        self.state = State::Idle;
                    } else {
                        // An ESC inside a string aborts it; the aborted string
                        // is lost and the ESC starts a fresh sequence.
                        self.log_lost(kind, "aborted by ESC");
                        self.held.clear();
                        self.state = State::Esc;
                        self.step(b, out);
                    }
                    return;
                }
                match b {
                    BEL if !matches!(kind, Kind::Forbidden(_)) => {
                        self.hold(kind, &[b]);
                        self.finish(kind, out);
                        self.state = State::Idle;
                    }
                    ESC => self.state = State::Str { kind, esc: true },
                    _ => {
                        self.hold(kind, &[b]);
                        if kind == Kind::Osc && self.len > self.policy.max_bytes {
                            self.discarded = selector_text(&self.held);
                            self.held.clear();
                            self.state = State::Str {
                                kind: Kind::Discard,
                                esc: false,
                            };
                        }
                    }
                }
            }
        }
    }

    fn hold(&mut self, kind: Kind, bytes: &[u8]) {
        self.len += bytes.len();
        if kind == Kind::Osc {
            self.held.extend_from_slice(bytes);
        }
    }

    fn finish(&mut self, kind: Kind, out: &mut Vec<u8>) {
        match kind {
            Kind::Osc
                if osc_selector(&self.held).is_some_and(|n| self.policy.selectors.contains(&n)) =>
            {
                out.extend_from_slice(&self.held);
            }
            Kind::Osc => log::debug!(
                "remote: OSC {} dropped: selector not in {} ({} bytes)",
                selector_text(&self.held),
                super::OSC_SELECTORS_KEY,
                self.len
            ),
            Kind::Discard => log::debug!(
                "remote: OSC {} dropped: longer than {} = {} ({} bytes)",
                self.discarded,
                super::OSC_MAX_BYTES_KEY,
                self.policy.max_bytes,
                self.len
            ),
            Kind::Forbidden(_) => log::debug!(
                "remote: {} string dropped: never forwarded to a phone ({} bytes)",
                kind.name(),
                self.len
            ),
        }
        self.held.clear();
    }

    fn log_lost(&self, kind: Kind, why: &str) {
        let selector = match kind {
            Kind::Osc => format!(" {}", selector_text(&self.held)),
            Kind::Discard => format!(" {}", self.discarded),
            Kind::Forbidden(_) => String::new(),
        };
        log::debug!(
            "remote: {}{selector} dropped: {why} ({} bytes)",
            kind.name(),
            self.len
        );
    }
}

impl Drop for OutputSanitizer {
    fn drop(&mut self) {
        if let State::Str { kind, .. } = self.state {
            self.log_lost(kind, "still open when the stream ended");
        }
    }
}

fn selector_bytes(held: &[u8]) -> &[u8] {
    let body = held.get(2..).unwrap_or_default();
    let end = body
        .iter()
        .position(|&b| b == b';' || b == BEL || b == ESC)
        .unwrap_or(body.len());
    &body[..end]
}

/// Digits only, capped, so a log line never carries string content.
fn selector_text(held: &[u8]) -> String {
    let selector = selector_bytes(held);
    if !selector.is_empty() && selector.len() <= 5 && selector.iter().all(u8::is_ascii_digit) {
        String::from_utf8_lossy(selector).into_owned()
    } else {
        "<non-numeric>".to_owned()
    }
}

fn osc_selector(held: &[u8]) -> Option<u32> {
    let selector = selector_bytes(held);
    if selector.is_empty() || selector.len() > 5 || !selector.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(
        selector
            .iter()
            .fold(0u32, |acc, d| acc * 10 + u32::from(d - b'0')),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIXED: &[u8] = b"A\x1b]52;c;aGVsbG8=\x07B\x1bPq#0;2;0;0;0#0~~\x1b\\C\x1b_Gf=24;\x1b\\D\x1b]8;;http://x\x1b\\E\x1b]8;;\x1b\\F\x1b]9999;zz\x07G\x1b^pm\x1b\\H\x1bXsos\x1b\\I\x1b[31mJ\x1b[0m";
    const CLEAN: &[u8] = b"ABCD\x1b]8;;http://x\x1b\\E\x1b]8;;\x1b\\FGHI\x1b[31mJ\x1b[0m";
    const SELECTORS: [u32; 16] = [
        0, 1, 2, 4, 7, 8, 10, 11, 12, 17, 19, 104, 110, 111, 112, 133,
    ];
    const STRING_MAX: usize = 64 * 1024;

    fn policy(selectors: &[u32], max_bytes: usize) -> OscPolicy {
        OscPolicy {
            selectors: selectors.into(),
            max_bytes,
        }
    }

    fn run_with(policy: OscPolicy, chunks: &[&[u8]]) -> Vec<u8> {
        let mut s = OutputSanitizer::new(policy);
        let mut out = Vec::new();
        for chunk in chunks {
            s.process(chunk, &mut out);
        }
        out
    }

    fn run(chunks: &[&[u8]]) -> Vec<u8> {
        run_with(policy(&SELECTORS, STRING_MAX), chunks)
    }

    #[test]
    fn sanitize_drops_forbidden_strings_and_keeps_the_rest() {
        assert_eq!(run(&[MIXED]), CLEAN);
    }

    #[test]
    fn sanitize_split_across_chunks() {
        let bytes: Vec<&[u8]> = MIXED.chunks(1).collect();
        assert_eq!(run(&bytes), CLEAN);
    }

    #[test]
    fn sanitize_known_osc_pass_through() {
        for n in SELECTORS {
            let osc = format!("\x1b]{n};x\x07");
            assert_eq!(run(&[osc.as_bytes()]), osc.as_bytes(), "OSC {n}");
        }
    }

    #[test]
    fn sanitize_declared_policy_decides_what_passes() {
        let only_52 = run_with(policy(&[52], 16), &[b"\x1b]52;c;aGk=\x07|\x1b]8;;u\x07|"]);
        let tight = run_with(policy(&[8], 8), &[b"\x1b]8;;short\x07|\x1b]8;;\x07|"]);
        assert_eq!(
            (only_52.as_slice(), tight.as_slice()),
            (&b"\x1b]52;c;aGk=\x07||"[..], &b"|\x1b]8;;\x07|"[..])
        );
    }

    #[test]
    fn sanitize_every_drop_is_logged_with_its_reason() {
        crate::modules::remote::log_capture::install();
        crate::modules::remote::log_capture::take();
        let mut long = b"\x1b]8;;".to_vec();
        long.extend(std::iter::repeat_n(b'A', STRING_MAX + 1));
        long.extend_from_slice(b"\x07");
        run(&[MIXED, &long, b"\x1b]2;aborted\x1b[0m", b"\x1b]0;left-open"]);
        let lines = crate::modules::remote::log_capture::take();
        let logged = |needle: &str| {
            lines
                .iter()
                .any(|l| l.starts_with("DEBUG") && l.contains(needle))
        };
        assert_eq!(
            [
                "OSC 52 dropped",
                "OSC 9999 dropped",
                "DCS string dropped",
                "APC string dropped",
                "PM string dropped",
                "SOS string dropped",
                "OSC 8 dropped: longer than",
                "OSC 2 dropped: aborted by ESC",
                "OSC 0 dropped: still open when the stream ended",
            ]
            .map(logged),
            [true; 9],
            "{lines:#?}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("aGVsbG8") || l.contains("AAAA")),
            "a drop line carried string content: {lines:#?}"
        );
    }

    #[test]
    fn sanitize_string_cap_drops() {
        let mut osc = b"\x1b]52;c;".to_vec();
        osc.extend(std::iter::repeat_n(b'A', STRING_MAX + 1));
        assert_eq!(run(&[&osc, b"AAA\x07after"]), b"after");
    }
}
