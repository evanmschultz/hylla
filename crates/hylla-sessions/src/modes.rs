//! The terminal modes in force at a point in a session's output. A replay that
//! starts partway through says them first: the bytes that set them may be long
//! gone, and without them a viewer sits on the normal screen with the mouse off
//! while the program draws a full-screen view that expects both.
//!
//! Only the modes that decide how a viewer scrolls and types are kept:
//! alternate screen, mouse tracking and its encoding, focus reports, bracketed
//! paste, cursor keys and cursor visibility. Each follows xterm.js, the
//! terminal at both ends of every replay.

use std::collections::VecDeque;

const ESC: u8 = 0x1b;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// More parameters than any mode switch carries; the rest are ignored.
const MAX_PARAMS: usize = 16;

/// Every mode at its longest form.
const MODES_MAX: usize = 51;

/// An unfinished sequence longer than this is not carried into a header. No
/// sequence a program writes to a terminal's screen comes near it.
const UNFINISHED_MAX: usize = 256;

/// The longest [`Modes::header`].
pub const HEADER_MAX: usize = MODES_MAX + UNFINISHED_MAX;

/// What a shell writes before each prompt, and what "Reset terminal" writes:
/// every mode a full-screen program switches on and must switch off as it
/// exits. A program killed outright never does, and the terminal then types
/// each mouse scroll into the shell as text. At a prompt nothing is in the
/// foreground, so nothing wants any of them.
///
/// The screen goes back with 1047, never 1049: leaving 1049 also restores the
/// cursor saved on entering it, and on the normal screen, where a prompt
/// almost always is, that jumps the cursor to wherever it was last saved.
/// Bracketed paste (2004) and cursor keys (1) are left alone: the shell's line
/// editor sets both for itself.
///
/// The shell integration scripts carry these same bytes; a test in the app
/// holds every script to this constant.
pub const PROMPT_RESET: &[u8] = b"\x1b[?1047l\
\x1b[?9l\x1b[?1000l\x1b[?1002l\x1b[?1003l\
\x1b[?1004l\
\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\
\x1b[?2026l\
\x1b[?25h";

#[derive(Debug, Clone, Default)]
pub struct Modes {
    /// 47, 1047 or 1049: whichever switched to the alternate screen.
    alternate: Option<u16>,
    /// 9, 1000, 1002 or 1003.
    mouse: Option<u16>,
    /// 1006 or 1016. xterm.js ignores 1005 and 1015, so they change nothing
    /// here either.
    encoding: Option<u16>,
    focus: bool,
    paste: bool,
    cursor_keys: bool,
    cursor_hidden: bool,
    parser: Parser,
    /// The escape sequence read so far and not yet ended. A cut can land
    /// inside one, and the bytes after the cut only finish it if a viewer
    /// reads its start first.
    unfinished: Vec<u8>,
    /// `unfinished` outgrew its bound and is not carried.
    overlong: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    /// An escape with an intermediate byte (`ESC ( B`): its final byte is not
    /// a command of its own.
    EscapeIntermediate,
    Csi,
}

#[derive(Debug, Clone, Default)]
struct Parser {
    state: State,
    /// `?` led the parameters.
    private: bool,
    /// The first intermediate byte, as DECSTR's `!`.
    intermediate: Option<u8>,
    /// Malformed: dispatched as nothing, as a terminal ignores it.
    ignore: bool,
    params: [u32; MAX_PARAMS],
    count: usize,
    /// Inside a `:` sub-parameter, which no mode switch reads.
    sub: bool,
    /// Any byte of the CSI so far, so a prefix after it is malformed.
    started: bool,
}

impl Parser {
    fn begin_csi(&mut self) {
        *self = Self {
            state: State::Csi,
            count: 1,
            ..Self::default()
        };
    }

    fn params(&self) -> &[u32] {
        &self.params[..self.count.min(MAX_PARAMS)]
    }
}

impl Modes {
    /// The modes after `bytes`, continuing from wherever this left off: a
    /// sequence split across two calls is read whole.
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.step(b);
        }
    }

    /// Drops the oldest `n` bytes of `kept` after reading them, so these modes
    /// stay the ones in force where `kept` now begins.
    pub fn evict(&mut self, kept: &mut VecDeque<u8>, n: usize) {
        let n = n.min(kept.len());
        let (front, back) = kept.as_slices();
        let from_front = n.min(front.len());
        self.feed(&front[..from_front]);
        self.feed(&back[..n - from_front]);
        kept.drain(..n);
    }

    pub fn alternate_screen(&self) -> bool {
        self.alternate.is_some()
    }

    /// What a reset terminal must read to be in these modes, then the start
    /// of any sequence still open: nothing for a terminal at its defaults
    /// between sequences.
    pub fn header(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut set = |mode: u16, on: bool| {
            out.extend_from_slice(format!("\x1b[?{mode}{}", if on { 'h' } else { 'l' }).as_bytes());
        };
        // The screen first: the rest are terminal-wide, so it changes nothing
        // they say.
        for mode in [self.alternate, self.mouse, self.encoding]
            .into_iter()
            .flatten()
        {
            set(mode, true);
        }
        for (mode, on) in [
            (1004, self.focus),
            (2004, self.paste),
            (1, self.cursor_keys),
        ] {
            if on {
                set(mode, true);
            }
        }
        if self.cursor_hidden {
            set(25, false);
        }
        if !self.overlong {
            out.extend_from_slice(&self.unfinished);
        }
        out
    }

    fn step(&mut self, b: u8) {
        match b {
            ESC => {
                self.parser.state = State::Escape;
                self.unfinished.clear();
                self.overlong = false;
            }
            CAN | SUB => self.parser.state = State::Ground,
            _ => match self.parser.state {
                State::Ground => {}
                State::Escape => self.escape(b),
                State::EscapeIntermediate => {
                    if (0x30..=0x7e).contains(&b) {
                        self.parser.state = State::Ground;
                    }
                }
                State::Csi => self.csi(b),
            },
        }
        if self.parser.state == State::Ground {
            self.unfinished.clear();
            self.overlong = false;
        } else if self.unfinished.len() < UNFINISHED_MAX {
            self.unfinished.push(b);
        } else {
            self.overlong = true;
        }
    }

    fn escape(&mut self, b: u8) {
        let p = &mut self.parser;
        match b {
            b'[' => p.begin_csi(),
            b'c' => *self = Self::default(),
            0x20..=0x2f => p.state = State::EscapeIntermediate,
            // A control inside an escape runs and leaves it open.
            0x00..=0x1f => {}
            _ => p.state = State::Ground,
        }
    }

    fn csi(&mut self, b: u8) {
        let p = &mut self.parser;
        match b {
            b'0'..=b'9' => {
                if p.intermediate.is_some() {
                    p.ignore = true;
                } else if !p.sub && p.count <= MAX_PARAMS {
                    let at = &mut p.params[p.count - 1];
                    *at = at.saturating_mul(10).saturating_add(u32::from(b - b'0'));
                }
                p.started = true;
            }
            b';' => {
                if p.intermediate.is_some() {
                    p.ignore = true;
                }
                p.count = p.count.saturating_add(1);
                p.sub = false;
                p.started = true;
            }
            b':' => {
                p.sub = true;
                p.started = true;
            }
            b'<'..=b'?' => {
                if p.started || p.intermediate.is_some() {
                    p.ignore = true;
                } else if b == b'?' {
                    p.private = true;
                } else {
                    // `<`, `=` and `>` lead sequences that set no mode here.
                    p.ignore = true;
                }
                p.started = true;
            }
            0x20..=0x2f => {
                if p.intermediate.is_none() {
                    p.intermediate = Some(b);
                } else {
                    p.ignore = true;
                }
            }
            0x40..=0x7e => {
                p.state = State::Ground;
                if !p.ignore {
                    self.dispatch(b);
                }
            }
            // A control inside a sequence runs and leaves it open.
            0x00..=0x1f | 0x7f => {}
            _ => p.ignore = true,
        }
    }

    fn dispatch(&mut self, last: u8) {
        let p = &self.parser;
        match (p.private, p.intermediate, last) {
            (true, None, b'h' | b'l') => {
                let (params, count) = (p.params, p.params().len());
                for mode in &params[..count] {
                    self.set(*mode, last == b'h');
                }
            }
            // DECSTR: xterm.js puts its private modes back to their defaults,
            // and leaves the screen and the mouse as they are.
            (false, Some(b'!'), b'p') => {
                self.focus = false;
                self.paste = false;
                self.cursor_keys = false;
                self.cursor_hidden = false;
            }
            _ => {}
        }
    }

    fn set(&mut self, mode: u32, on: bool) {
        let Ok(mode) = u16::try_from(mode) else {
            return;
        };
        let flag = on.then_some(mode);
        match mode {
            1 => self.cursor_keys = on,
            25 => self.cursor_hidden = !on,
            47 | 1047 | 1049 => self.alternate = flag,
            9 | 1000 | 1002 | 1003 => self.mouse = flag,
            1006 | 1016 => self.encoding = flag,
            1004 => self.focus = on,
            2004 => self.paste = on,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(chunks: &[&[u8]]) -> Modes {
        let mut modes = Modes::default();
        for chunk in chunks {
            modes.feed(chunk);
        }
        modes
    }

    fn header(chunks: &[&[u8]]) -> String {
        String::from_utf8(after(chunks).header()).expect("a header is ASCII")
    }

    /// What a full-screen program such as Claude Code switches on as it starts.
    const FULLSCREEN: &[u8] =
        b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1004h\x1b[?25l\x1b[?1h";

    #[test]
    fn a_full_screen_programs_start_is_said_back_whole() {
        assert_eq!(
            header(&[b"$ claude\r\n", FULLSCREEN, b"\x1b[2J\x1b[Hdrawn"]),
            "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[?1h\x1b[?25l"
        );
        assert!(after(&[FULLSCREEN]).alternate_screen());
    }

    #[test]
    fn a_terminal_at_its_defaults_needs_no_header() {
        assert_eq!(header(&[]), "");
        assert_eq!(header(&[b"plain \x1b[31mred\x1b[0m text\r\n"]), "");
        // Switched on and off again is where it started.
        assert_eq!(
            header(&[
                FULLSCREEN,
                b"\x1b[?1049l\x1b[?1002l\x1b[?1006l\x1b[?2004l\x1b[?1004l\x1b[?25h\x1b[?1l"
            ]),
            ""
        );
    }

    /// A flusher chunk ends anywhere, mid-sequence included.
    #[test]
    fn a_switch_split_at_every_byte_is_read_whole() {
        for cut in 0..=FULLSCREEN.len() {
            let (a, b) = FULLSCREEN.split_at(cut);
            assert_eq!(header(&[a, b]), header(&[FULLSCREEN]), "cut at {cut}");
        }
    }

    #[test]
    fn several_modes_in_one_sequence_each_take_effect() {
        assert_eq!(
            header(&[b"\x1b[?1049;1000;1006h"]),
            "\x1b[?1049h\x1b[?1000h\x1b[?1006h"
        );
    }

    /// xterm.js: any mouse mode's reset turns tracking off, and the last
    /// switch on is the one in force.
    #[test]
    fn mouse_tracking_is_one_setting_as_xterm_js_keeps_it() {
        assert_eq!(header(&[b"\x1b[?1000h\x1b[?1003h"]), "\x1b[?1003h");
        assert_eq!(header(&[b"\x1b[?1003h\x1b[?1000l"]), "");
        assert_eq!(header(&[b"\x1b[?1006h\x1b[?1016l"]), "");
        assert_eq!(
            header(&[b"\x1b[?1006h\x1b[?1015h\x1b[?1005l"]),
            "\x1b[?1006h"
        );
    }

    /// A full-screen program killed outright, then the next prompt: the mouse,
    /// focus reports, the alternate screen and the hidden cursor are gone, and
    /// only what the line editor owns is left.
    #[test]
    fn the_prompt_reset_ends_what_a_killed_full_screen_program_left_on() {
        assert_eq!(
            header(&[b"$ claude\r\n", FULLSCREEN, b"drawn", PROMPT_RESET]),
            "\x1b[?2004h\x1b[?1h"
        );
        // Every mouse mode and encoding, one at a time: none survives it.
        for mode in [9, 1000, 1002, 1003, 1006, 1016] {
            let on = format!("\x1b[?{mode}h");
            assert_eq!(header(&[on.as_bytes(), PROMPT_RESET]), "", "{mode}");
        }
        // Whichever switch took the screen, the reset gives it back.
        for screen in [47, 1047, 1049] {
            let on = format!("\x1b[?{screen}h");
            let modes = after(&[on.as_bytes(), PROMPT_RESET]);
            assert!(!modes.alternate_screen(), "{screen}");
        }
        // At a prompt already in these modes it changes nothing.
        assert_eq!(header(&[PROMPT_RESET]), "");
    }

    #[test]
    fn a_full_reset_puts_every_mode_back() {
        assert_eq!(header(&[FULLSCREEN, b"\x1bc"]), "");
    }

    #[test]
    fn a_soft_reset_keeps_the_screen_and_mouse_as_xterm_js_does() {
        assert_eq!(
            header(&[FULLSCREEN, b"\x1b[!p"]),
            "\x1b[?1049h\x1b[?1002h\x1b[?1006h"
        );
    }

    /// Lookalikes that set nothing: a mode query, a charset designation whose
    /// final byte is `c`, a sequence broken by CAN, a public mode, a mode
    /// switch under another prefix, and digits after an intermediate.
    #[test]
    fn sequences_that_only_look_like_a_switch_change_nothing() {
        let lookalikes: [&[u8]; 7] = [
            b"\x1b[?1049$p",
            b"\x1b[?1049\x18h",
            b"\x1b[1049h",
            b"\x1b[>1049h",
            b"\x1b[?1049 1h",
            b"\x1b[?10\xc3\xa949h",
            b"\x1b]0;\x1b[?1049h title\x07",
        ];
        for bytes in &lookalikes[..6] {
            assert_eq!(header(&[bytes]), "", "{bytes:?}");
        }
        // The OSC's ESC ends the string, as it does in a terminal, so what
        // follows it is a switch of its own.
        assert_eq!(header(&[lookalikes[6]]), "\x1b[?1049h");
        assert_eq!(header(&[FULLSCREEN, b"\x1b(c"]), header(&[FULLSCREEN]));
    }

    #[test]
    fn a_control_inside_a_switch_runs_and_the_switch_still_lands() {
        assert_eq!(header(&[b"\x1b[?10\r49h"]), "\x1b[?1049h");
    }

    #[test]
    fn an_overlong_number_or_parameter_list_is_bounded_and_ignored() {
        let mut long = b"\x1b[?".to_vec();
        long.extend(std::iter::repeat_n(b'9', 4096));
        long.push(b'h');
        assert_eq!(header(&[&long]), "");
        let many = format!("\x1b[?{}1049h", "0;".repeat(40));
        assert_eq!(header(&[many.as_bytes()]), "");
    }

    #[test]
    fn the_longest_header_is_the_declared_bound() {
        let all = b"\x1b[?1049h\x1b[?1003h\x1b[?1016h\x1b[?1004h\x1b[?2004h\x1b[?1h\x1b[?25l";
        assert_eq!(after(&[all]).header().len(), MODES_MAX);
        let mut open = all.to_vec();
        open.extend(b"\x1b[");
        open.extend(std::iter::repeat_n(b'1', UNFINISHED_MAX - 2));
        assert_eq!(after(&[&open]).header().len(), HEADER_MAX);
    }

    /// A cut inside a sequence: the header ends with the sequence's start,
    /// so the bytes after the cut finish it rather than print as text.
    #[test]
    fn a_sequence_open_at_the_cut_is_carried_into_the_header() {
        let stream: &[u8] = b"\x1b[?1049h\x1b[38;5;245mgrey\x1b[0m";
        for cut in 0..=stream.len() {
            let (before, after_cut) = stream.split_at(cut);
            let replayed = [after(&[before]).header(), after_cut.to_vec()].concat();
            assert_eq!(
                after(&[&replayed]).header(),
                after(&[stream]).header(),
                "cut at {cut}"
            );
        }
        assert_eq!(header(&[b"\x1b[?1049h\x1b[38;5"]), "\x1b[?1049h\x1b[38;5");
        assert_eq!(header(&[b"\x1b[38;5;245m"]), "");
    }

    /// Past its bound the open sequence is left out rather than cut short,
    /// which would end it early as some other command.
    #[test]
    fn an_overlong_open_sequence_is_not_carried() {
        let mut open = b"\x1b[".to_vec();
        open.extend(std::iter::repeat_n(b'1', UNFINISHED_MAX));
        assert_eq!(header(&[&open]), "");
        assert_eq!(header(&[&open, b"m\x1b[?1"]), "\x1b[?1");
    }

    #[test]
    fn evicting_reads_exactly_the_bytes_it_drops() {
        let mut kept: VecDeque<u8> = VecDeque::with_capacity(64);
        let mut modes = Modes::default();
        // One byte left near the end of the buffer, so what follows wraps.
        kept.extend([b'x'; 40]);
        kept.drain(..39);
        kept.extend(FULLSCREEN);
        let (front, back) = kept.as_slices();
        // The dropped bytes must span both halves for the split to be tested.
        assert!(!back.is_empty() && front.len() < 31, "not wrapped");
        modes.evict(&mut kept, 31);
        assert_eq!(modes.header(), after(&[&FULLSCREEN[..30]]).header());
        assert_eq!(kept.iter().copied().collect::<Vec<_>>(), FULLSCREEN[30..]);
        modes.evict(&mut kept, usize::MAX);
        assert!(kept.is_empty());
        assert_eq!(modes.header(), after(&[FULLSCREEN]).header());
    }
}
