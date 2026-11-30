//! The shared rules' place in AGENTS.md: the text between two marker lines. The install writes
//! it; the check and the hook read it back. Everything outside the markers belongs to people and
//! is kept byte for byte.

use std::fmt;
use std::ops::Range;

/// The line that opens the section. It says who writes what follows.
pub const BEGIN: &str = "<!-- constitution:shared:begin. Written by cargo xtask constitution install from .hylla/constitutions.json. Edit the JSON, never these lines. -->";
/// The line that closes the section.
pub const END: &str = "<!-- constitution:shared:end -->";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Begin,
    End,
}

impl Marker {
    fn text(self) -> &'static str {
        match self {
            Marker::Begin => BEGIN,
            Marker::End => END,
        }
    }
}

impl fmt::Display for Marker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Marker::Begin => "begin",
            Marker::End => "end",
        })
    }
}

/// Why a text cannot hold, or a rendering cannot fill, the section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    BeginMissing,
    EndMissing,
    Repeated(Marker),
    EndBeforeBegin,
    NotAlone(Marker),
    /// The rendered rules hold a marker, so the written section could not be found again.
    RenderedHoldsMarker(Marker),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::BeginMissing => write!(f, "the begin marker line is missing"),
            Refusal::EndMissing => write!(f, "the end marker line is missing"),
            Refusal::Repeated(m) => write!(f, "the {m} marker line appears more than once"),
            Refusal::EndBeforeBegin => write!(f, "the end marker line comes before the begin one"),
            Refusal::NotAlone(m) => write!(f, "the {m} marker is not alone on its line"),
            Refusal::RenderedHoldsMarker(m) => {
                write!(f, "the rendered shared rules hold the {m} marker")
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// What goes between the two marker strings for `rendered`: the end of the begin line, one blank
/// line, the rendering without trailing whitespace, one blank line, and the start of the end line.
/// The install, the check and the hook all build the section here.
pub fn section(rendered: &str) -> Result<String, Refusal> {
    for marker in [Marker::Begin, Marker::End] {
        if rendered.contains(marker.text()) {
            return Err(Refusal::RenderedHoldsMarker(marker));
        }
    }
    Ok(format!("\n\n{}\n\n", rendered.trim_end()))
}

/// The text strictly between the begin marker and the end marker.
pub fn between(text: &str) -> Result<&str, Refusal> {
    Ok(&text[locate(text)?])
}

/// `text` with what lies between its markers replaced by `section(rendered)`.
pub fn splice(text: &str, rendered: &str) -> Result<String, Refusal> {
    let range = locate(text)?;
    let section = section(rendered)?;
    let mut out = String::with_capacity(text.len() - range.len() + section.len());
    out.push_str(&text[..range.start]);
    out.push_str(&section);
    out.push_str(&text[range.end..]);
    Ok(out)
}

/// The byte range strictly between the two markers: from just after the begin marker to just
/// before the end marker.
fn locate(text: &str) -> Result<Range<usize>, Refusal> {
    let begin = find(text, Marker::Begin)?;
    let end = find(text, Marker::End)?;
    let (Some(begin), Some(end)) = (begin, end) else {
        return Err(if begin.is_none() {
            Refusal::BeginMissing
        } else {
            Refusal::EndMissing
        });
    };
    if end < begin {
        return Err(Refusal::EndBeforeBegin);
    }
    Ok(begin + BEGIN.len()..end)
}

/// Where the one whole-line `marker` starts, or None when the text has none.
fn find(text: &str, marker: Marker) -> Result<Option<usize>, Refusal> {
    let needle = marker.text();
    let mut found = None;
    for (at, _) in text.match_indices(needle) {
        let starts_line = at == 0 || text.as_bytes()[at - 1] == b'\n';
        let rest = &text[at + needle.len()..];
        let ends_line = rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n");
        if !starts_line || !ends_line {
            return Err(Refusal::NotAlone(marker));
        }
        if found.replace(at).is_some() {
            return Err(Refusal::Repeated(marker));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(before: &str, inner: &str, after: &str) -> String {
        format!("{before}{BEGIN}{inner}{END}{after}")
    }

    #[test]
    fn a_splice_fills_the_section_and_reads_back_equal() {
        let text = file("# Rules\n\n", "\n\n", "\n\nAfter.\n");
        let spliced = splice(&text, "# Shared\n\nKeep it.\n\n").unwrap();
        assert_eq!(
            spliced,
            file(
                "# Rules\n\n",
                "\n\n# Shared\n\nKeep it.\n\n",
                "\n\nAfter.\n"
            )
        );
        assert_eq!(
            between(&spliced).unwrap(),
            section("# Shared\n\nKeep it.").unwrap()
        );
        assert_eq!(splice(&spliced, "# Shared\n\nKeep it.\n").unwrap(), spliced);
    }

    #[test]
    fn a_splice_keeps_crlf_text_outside_the_markers() {
        let text = file("# Rules\r\n\r\n", "\r\nold\r\n", "\r\nAfter.\r\n");
        let spliced = splice(&text, "new").unwrap();
        assert_eq!(
            spliced,
            file("# Rules\r\n\r\n", "\n\nnew\n\n", "\r\nAfter.\r\n")
        );
        assert_eq!(between(&spliced).unwrap(), "\n\nnew\n\n");
    }

    #[test]
    fn a_splice_keeps_a_missing_final_newline() {
        let text = file("", "\n\n", "");
        let spliced = splice(&text, "new").unwrap();
        assert_eq!(spliced, format!("{BEGIN}\n\nnew\n\n{END}"));
        let text = file("Before.\n", "\n", "\nAfter, no newline");
        assert!(
            splice(&text, "new")
                .unwrap()
                .ends_with(&format!("{END}\nAfter, no newline"))
        );
    }

    #[test]
    fn each_marker_fault_is_its_own_refusal() {
        let cases = [
            (format!("text\n{END}\n"), Refusal::BeginMissing),
            (format!("{BEGIN}\ntext\n"), Refusal::EndMissing),
            (String::from("no markers\n"), Refusal::BeginMissing),
            (
                format!("{BEGIN}\n{BEGIN}\n{END}\n"),
                Refusal::Repeated(Marker::Begin),
            ),
            (
                format!("{BEGIN}\n{END}\n{END}\n"),
                Refusal::Repeated(Marker::End),
            ),
            (format!("{END}\n{BEGIN}\n"), Refusal::EndBeforeBegin),
            (
                format!("x {BEGIN}\n{END}\n"),
                Refusal::NotAlone(Marker::Begin),
            ),
            (
                format!("{BEGIN}\n{END} x\n"),
                Refusal::NotAlone(Marker::End),
            ),
            (format!("{BEGIN}{END}\n"), Refusal::NotAlone(Marker::Begin)),
        ];
        for (text, want) in cases {
            assert_eq!(between(&text), Err(want), "{text:?}");
            assert_eq!(splice(&text, "new"), Err(want), "{text:?}");
        }
    }

    #[test]
    fn a_rendering_that_holds_a_marker_is_refused() {
        let text = file("", "\n\n", "\n");
        for (marker, rendered) in [
            (Marker::Begin, format!("rules\n{BEGIN}\n")),
            (Marker::End, format!("rules {END} inline")),
        ] {
            assert_eq!(
                section(&rendered),
                Err(Refusal::RenderedHoldsMarker(marker))
            );
            assert_eq!(
                splice(&text, &rendered),
                Err(Refusal::RenderedHoldsMarker(marker))
            );
        }
    }

    #[test]
    fn a_refusal_names_its_marker() {
        assert_eq!(
            Refusal::Repeated(Marker::Begin).to_string(),
            "the begin marker line appears more than once"
        );
        assert_eq!(
            Refusal::NotAlone(Marker::End).to_string(),
            "the end marker is not alone on its line"
        );
    }
}
