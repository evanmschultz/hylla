//! Terminal auto-replies inside phone input, removed before the PTY writer so
//! two xterms never answer one query twice.
//!
//! Per frame and stateless by construction: xterm.js fires each reply whole in
//! one onData, so a sequence left open at the end of its frame is typing, not a
//! reply, and is forwarded verbatim.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// Appends `frame` minus every complete reply to `out`. `hold_max` bounds the
/// CSI parameter bytes scanned for a reply; a runaway CSI past it is
/// forwarded rather than swallowed, as the output-direction DaFilter does.
pub(super) fn absorb_terminal_replies(frame: &[u8], out: &mut Vec<u8>, hold_max: usize) {
    let mut i = 0;
    while i < frame.len() {
        if frame[i] != ESC || i + 1 >= frame.len() {
            out.push(frame[i]);
            i += 1;
            continue;
        }
        match frame[i + 1] {
            b'[' => i = csi(frame, i, out, hold_max),
            b']' | b'P' | b'_' | b'^' | b'X' => i = string(frame, i, out),
            _ => {
                out.push(ESC);
                i += 1;
            }
        }
    }
}

fn csi(frame: &[u8], start: usize, out: &mut Vec<u8>, hold_max: usize) -> usize {
    let body = start + 2;
    let mut j = body;
    while j < frame.len() && (0x20..=0x3f).contains(&frame[j]) {
        if j - body >= hold_max {
            log::debug!(
                "remote: forwarded unabsorbed: CSI longer than {} = {hold_max}",
                super::REPLY_HOLD_MAX_KEY
            );
            out.extend_from_slice(&frame[start..j]);
            return j;
        }
        j += 1;
    }
    let Some(&fin) = frame.get(j) else {
        out.extend_from_slice(&frame[start..]);
        return frame.len();
    };
    if !(0x40..=0x7e).contains(&fin) {
        out.extend_from_slice(&frame[start..j]);
        return j;
    }
    let middle = &frame[body..j];
    let reply = matches!(fin, b'c' | b'n' | b'R') || (fin == b'y' && middle.contains(&b'$'));
    if reply {
        log::debug!(
            "remote: absorbed CSI {} reply ({} bytes)",
            char::from(fin),
            j + 1 - start
        );
    } else {
        out.extend_from_slice(&frame[start..=j]);
    }
    j + 1
}

fn string(frame: &[u8], start: usize, out: &mut Vec<u8>) -> usize {
    let kind = match frame[start + 1] {
        b']' => "OSC",
        b'P' => "DCS",
        b'_' => "APC",
        b'^' => "PM",
        _ => "SOS",
    };
    let mut j = start + 2;
    while j < frame.len() {
        let end = if frame[j] == BEL {
            Some(j + 1)
        } else if frame[j] == ESC && frame.get(j + 1) == Some(&b'\\') {
            Some(j + 2)
        } else {
            None
        };
        if let Some(end) = end {
            log::debug!("remote: absorbed {kind} reply ({} bytes)", end - start);
            return end;
        }
        j += 1;
    }
    out.extend_from_slice(&frame[start..]);
    frame.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOLD_MAX: usize = 256;

    fn absorb(frame: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        absorb_terminal_replies(frame, &mut out, HOLD_MAX);
        out
    }

    #[test]
    fn absorb_declared_hold_max_decides_the_flush() {
        let frame = b"\x1b[24;80R";
        let mut tight = Vec::new();
        absorb_terminal_replies(frame, &mut tight, 3);
        assert_eq!((absorb(frame), tight.as_slice()), (Vec::new(), &frame[..]));
    }

    #[test]
    fn absorb_drops_named_replies_and_keeps_keys_between_them() {
        let frame = b"a\x1b[24;80Rb\x1b[?62;1;4cc\x1b[?2026;2$yd\x1b]11;rgb:0000/0000/0000\x1b\\e\x1bP>|xterm\x1b\\f\x1b[Ag\x1b[0nh";
        assert_eq!(absorb(frame), b"abcdef\x1b[Agh");
    }

    #[test]
    fn absorb_passes_keys_through() {
        let keys: [&[u8]; 14] = [
            b"\x1b[A",
            b"\x1b[B",
            b"\x1b[C",
            b"\x1b[D",
            b"\x1bOA",
            b"\x1bOD",
            b"\x1b[1;5A",
            b"\x1b[3~",
            b"\x1b[200~paste\x1b[201~",
            b"\x1b[Z",
            b"\t",
            b"\x03",
            "héllo ✓".as_bytes(),
            b"hi\n",
        ];
        for key in keys {
            assert_eq!(absorb(key), key, "{key:?}");
        }
    }

    #[test]
    fn absorb_forwards_unterminated_openers_verbatim() {
        let frames: [&[u8]; 9] = [
            b"\x1b",
            b"\x1bP",
            b"\x1b]",
            b"\x1b_",
            b"\x1b^",
            b"\x1bX",
            b"\x1b[",
            b"\x1b]11;rgb:0",
            b"\x1b[24;8",
        ];
        for frame in frames {
            assert_eq!(absorb(frame), frame, "{frame:?}");
        }
    }

    #[test]
    fn absorb_drops_every_string_class() {
        let frame = b"1\x1b]10;x\x072\x1bPq\x1b\\3\x1b_a\x1b\\4\x1b^p\x1b\\5\x1bXs\x1b\\6";
        assert_eq!(absorb(frame), b"123456");
    }

    #[test]
    fn absorb_every_absorbed_reply_and_forced_flush_is_logged() {
        crate::modules::remote::log_capture::install();
        crate::modules::remote::log_capture::take();
        absorb(b"a\x1b[24;80Rb\x1b[?62;1;4cc\x1b]11;rgb:0/0/0\x07d\x1bP>|x\x1b\\e");
        let mut runaway = b"\x1b[".to_vec();
        runaway.extend(std::iter::repeat_n(b'1', HOLD_MAX + 1));
        absorb(&runaway);
        let lines = crate::modules::remote::log_capture::take();
        let logged = |needle: &str| {
            lines
                .iter()
                .any(|l| l.starts_with("DEBUG") && l.contains(needle))
        };
        assert_eq!(
            [
                "absorbed CSI R reply",
                "absorbed CSI c reply",
                "absorbed OSC reply",
                "absorbed DCS reply",
                "forwarded unabsorbed: CSI longer than",
            ]
            .map(logged),
            [true; 5],
            "{lines:#?}"
        );
    }

    #[test]
    fn absorb_hold_cap_flushes() {
        let mut frame = b"\x1b[".to_vec();
        frame.extend(std::iter::repeat_n(b'1', HOLD_MAX + 1));
        frame.push(b'R');
        assert_eq!(absorb(&frame), frame);
    }
}
