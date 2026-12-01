//! YAML text to a small value, read from bage's syntax tree, for the lock
//! readers whose format is YAML (`pnpm-lock.yaml`, yarn berry's `yarn.lock`).
//!
//! The value reader covers what those locks write: block and flow mappings and
//! sequences, plain and quoted scalars, comments, several documents. It refuses
//! the rest of YAML (anchors, aliases, tags, block scalars, explicit keys,
//! directives) with a typed error that names the line, so a construct it
//! cannot read never passes as an empty value.
//!
//! bage's tree carries no field names, so a mapping pair's key and value are
//! told apart by their place around its `:` token.

use bage::parser::{Adapter, Lang, Node, ParserPort};

use crate::manifest::ManifestError;

/// Deeper nesting than this many mappings and sequences is refused: pnpm
/// nests five levels, and a limit keeps a hostile file from exhausting the
/// stack.
const MAX_DEPTH: usize = 64;

/// One YAML value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Yaml {
    Null,
    Text(String),
    List(Vec<Yaml>),
    Map(Vec<Entry>),
}

/// One mapping pair, with the 1-based line of its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) key: String,
    pub(crate) line: usize,
    pub(crate) value: Yaml,
}

/// One YAML document, with the 1-based line it starts on.
#[derive(Debug)]
pub(crate) struct Document {
    pub(crate) line: usize,
    pub(crate) body: Yaml,
}

impl Yaml {
    /// The pair under `key` when this is a mapping.
    pub(crate) fn get(&self, key: &str) -> Option<&Entry> {
        match self {
            Yaml::Map(entries) => entries.iter().find(|e| e.key == key),
            _ => None,
        }
    }

    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Yaml::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// Every document of `src`, in order. Each error names `format`, the
/// lockfile being read.
pub(crate) fn documents(src: &str, format: &'static str) -> Result<Vec<Document>, ManifestError> {
    let tree = Adapter::new().parse(Lang::Yaml, src.as_bytes())?;
    if let Some(bad) = first_error(&tree.root) {
        return Err(if bad.missing {
            invalid(format, bad, format!("missing {}", bad.kind))
        } else if let Some(open) = unclosed(bad) {
            invalid(format, open, format!("`{}` is never closed", open.kind))
        } else {
            invalid(format, bad, "text the YAML grammar cannot read")
        });
    }
    let reader = Reader { src, format };
    tree.root
        .children
        .iter()
        .filter(|n| n.kind == "document")
        .map(|doc| reader.document(doc))
        .collect()
}

fn line(n: &Node) -> usize {
    n.start_point.row + 1
}

fn invalid(format: &'static str, n: &Node, detail: impl Into<String>) -> ManifestError {
    ManifestError::InvalidYaml {
        format,
        line: line(n),
        detail: detail.into(),
    }
}

fn unsupported(format: &'static str, n: &Node, construct: &'static str) -> ManifestError {
    ManifestError::UnsupportedYaml {
        format,
        line: line(n),
        construct,
    }
}

/// The first ERROR or MISSING node in source order.
fn first_error(root: &Node) -> Option<&Node> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind == "ERROR" || n.missing {
            return Some(n);
        }
        stack.extend(n.children.iter().rev());
    }
    None
}

/// An opening bracket or quote that sits directly in an ERROR node: one the
/// parser could not close. The error is on its line, while the ERROR node
/// itself can start lines earlier, as far back as the file's first line.
fn unclosed(error: &Node) -> Option<&Node> {
    let mut stack = vec![error];
    while let Some(n) = stack.pop() {
        if let Some(open) = n
            .children
            .iter()
            .find(|c| !c.named && matches!(c.kind.as_str(), "[" | "{" | "'" | "\""))
        {
            return Some(open);
        }
        stack.extend(n.children.iter().rev().filter(|c| c.kind == "ERROR"));
    }
    None
}

/// The named children that carry content: comments carry none.
fn content(n: &Node) -> impl Iterator<Item = &Node> {
    n.children.iter().filter(|c| c.named && c.kind != "comment")
}

struct Reader<'s> {
    src: &'s str,
    format: &'static str,
}

impl Reader<'_> {
    fn document(&self, doc: &Node) -> Result<Document, ManifestError> {
        let mut body = None;
        for n in content(doc) {
            match n.kind.as_str() {
                "block_node" | "flow_node" => {
                    if body.replace(n).is_some() {
                        return Err(invalid(self.format, n, "a second value in one document"));
                    }
                }
                "yaml_directive" | "tag_directive" | "reserved_directive" => {
                    return Err(unsupported(self.format, n, "directive"));
                }
                other => return Err(invalid(self.format, n, format!("unexpected {other}"))),
            }
        }
        Ok(Document {
            line: line(doc),
            body: match body {
                Some(n) => self.value(n, 0)?,
                None => Yaml::Null,
            },
        })
    }

    fn value(&self, n: &Node, depth: usize) -> Result<Yaml, ManifestError> {
        if depth > MAX_DEPTH {
            return Err(unsupported(self.format, n, "nesting deeper than 64 levels"));
        }
        match n.kind.as_str() {
            "block_node" | "flow_node" => {
                let mut inner = None;
                for child in content(n) {
                    match child.kind.as_str() {
                        "anchor" => return Err(unsupported(self.format, child, "anchor")),
                        "alias" => return Err(unsupported(self.format, child, "alias")),
                        "tag" => return Err(unsupported(self.format, child, "tag")),
                        _ => {
                            if inner.replace(child).is_some() {
                                return Err(invalid(
                                    self.format,
                                    child,
                                    "a second value in one node",
                                ));
                            }
                        }
                    }
                }
                // A node wraps one value at its own level.
                match inner {
                    Some(child) => self.value(child, depth),
                    None => Ok(Yaml::Null),
                }
            }
            "block_mapping" | "flow_mapping" => {
                let mut entries = Vec::new();
                for pair in content(n) {
                    entries.push(match pair.kind.as_str() {
                        "block_mapping_pair" | "flow_pair" => self.pair(pair, depth + 1)?,
                        // A flow-mapping key with no `:` (`{a}`) has a null value.
                        "flow_node" => Entry {
                            key: self.key(pair, depth + 1)?,
                            line: line(pair),
                            value: Yaml::Null,
                        },
                        other => {
                            return Err(invalid(self.format, pair, format!("unexpected {other}")));
                        }
                    });
                }
                Ok(Yaml::Map(entries))
            }
            "block_sequence" | "flow_sequence" => {
                let mut items = Vec::new();
                for item in content(n) {
                    items.push(match item.kind.as_str() {
                        "block_sequence_item" => match content(item).next() {
                            Some(inner) => self.value(inner, depth + 1)?,
                            None => Yaml::Null,
                        },
                        "flow_node" => self.value(item, depth + 1)?,
                        other => {
                            return Err(invalid(self.format, item, format!("unexpected {other}")));
                        }
                    });
                }
                Ok(Yaml::List(items))
            }
            "block_scalar" => Err(unsupported(self.format, n, "block scalar")),
            "plain_scalar" | "single_quote_scalar" | "double_quote_scalar" => {
                Ok(Yaml::Text(self.scalar(n)?))
            }
            "alias" => Err(unsupported(self.format, n, "alias")),
            other => Err(invalid(self.format, n, format!("unexpected {other}"))),
        }
    }

    /// One mapping pair: the content before the `:` token is the key, the
    /// content after it the value.
    fn pair(&self, pair: &Node, depth: usize) -> Result<Entry, ManifestError> {
        let mut key = None;
        let mut value = None;
        let mut after_colon = false;
        for child in &pair.children {
            match (child.named, child.kind.as_str()) {
                (false, "?") => return Err(unsupported(self.format, child, "explicit key")),
                (false, ":") => after_colon = true,
                (false, _) | (true, "comment") => {}
                (true, _) => {
                    let slot = if after_colon { &mut value } else { &mut key };
                    if slot.replace(child).is_some() {
                        return Err(invalid(
                            self.format,
                            child,
                            "a second key or value in one pair",
                        ));
                    }
                }
            }
        }
        Ok(Entry {
            key: match key {
                Some(k) => self.key(k, depth)?,
                None => String::new(),
            },
            line: line(key.unwrap_or(pair)),
            value: match value {
                Some(v) => self.value(v, depth)?,
                None => Yaml::Null,
            },
        })
    }

    fn key(&self, n: &Node, depth: usize) -> Result<String, ManifestError> {
        match self.value(n, depth)? {
            Yaml::Text(text) => Ok(text),
            Yaml::Null => Ok(String::new()),
            _ => Err(unsupported(self.format, n, "key that is not text")),
        }
    }

    /// The text of a scalar, unquoted and line-folded. A CRLF break is one
    /// line break, as YAML defines it, so it folds as LF does.
    fn scalar(&self, n: &Node) -> Result<String, ManifestError> {
        let raw = self
            .src
            .get(n.start_byte..n.end_byte)
            .ok_or_else(|| invalid(self.format, n, "a scalar outside the text"))?;
        let normalized;
        let raw = if raw.contains("\r\n") {
            normalized = raw.replace("\r\n", "\n");
            normalized.as_str()
        } else {
            raw
        };
        let quoted = |quote: char| {
            raw.strip_prefix(quote)
                .and_then(|r| r.strip_suffix(quote))
                .ok_or_else(|| invalid(self.format, n, "an unclosed quoted scalar"))
        };
        match n.kind.as_str() {
            "single_quote_scalar" => Ok(fold(quoted('\'')?).replace("''", "'")),
            "double_quote_scalar" => {
                unescape(&fold_double(quoted('"')?)).map_err(|e| invalid(self.format, n, e))
            }
            _ => Ok(fold(raw)),
        }
    }
}

/// YAML line folding of a flow scalar: a line break with the spaces and tabs
/// around it becomes one space, and an empty line between becomes a line
/// break. The spaces that open the first line and close the last are text.
fn fold(s: &str) -> String {
    if !s.contains('\n') {
        return s.to_owned();
    }
    let blank: &[char] = &[' ', '\t'];
    let lines: Vec<&str> = s.split('\n').collect();
    let last = lines.len() - 1;
    let mut out = String::with_capacity(s.len());
    out.push_str(lines[0].trim_end_matches(blank));
    let mut space = true;
    for (i, l) in lines.iter().enumerate().skip(1) {
        let l = if i == last {
            l.trim_start_matches(blank)
        } else {
            l.trim_matches(blank)
        };
        if l.is_empty() && i != last {
            out.push('\n');
            space = false;
        } else {
            if space {
                out.push(' ');
            }
            out.push_str(l);
            space = true;
        }
    }
    out
}

/// [`fold`] for a double-quoted scalar, where a backslash that ends a line
/// escapes the break: the lines join with no space, and the spaces and tabs
/// that open the next line go.
fn fold_double(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut start = 0;
    for (i, b) in bytes.iter().enumerate() {
        let escaped =
            *b == b'\n' && bytes[..i].iter().rev().take_while(|c| **c == b'\\').count() % 2 == 1;
        if escaped {
            out.push_str(&fold_part(&s[start..i - 1], start == 0));
            start = i + 1;
        }
    }
    out.push_str(&fold_part(&s[start..], start == 0));
    out
}

/// One stretch of a double-quoted scalar between escaped breaks, folded. A
/// stretch after an escaped break loses the spaces that open it, and each
/// empty line that follows the escaped break is a line feed.
fn fold_part(part: &str, first: bool) -> String {
    if first {
        return fold(part);
    }
    let mut out = String::new();
    let mut rest = part;
    loop {
        let line = rest.trim_start_matches([' ', '\t']);
        match line.strip_prefix('\n') {
            Some(after) => {
                out.push('\n');
                rest = after;
            }
            None => {
                out.push_str(&fold(line));
                return out;
            }
        }
    }
}

/// The escapes of a double-quoted scalar.
fn unescape(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let escape = chars.next().ok_or("a lone backslash at the end")?;
        match escape {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '0' => out.push('\0'),
            '"' | '\\' | '/' | ' ' => out.push(escape),
            'x' | 'u' | 'U' => {
                let len = match escape {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let hex: String = chars.by_ref().take(len).collect();
                let point = u32::from_str_radix(&hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| format!("a bad escape \\{escape}{hex}"))?;
                out.push(point);
            }
            other => return Err(format!("an escape \\{other} this reader does not read")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const FORMAT: &str = "test.yaml";

    fn text(s: &str) -> Yaml {
        Yaml::Text(s.to_owned())
    }

    fn entry(key: &str, line: usize, value: Yaml) -> Entry {
        Entry {
            key: key.to_owned(),
            line,
            value,
        }
    }

    #[test]
    fn reads_mappings_sequences_scalars_and_comments() {
        let src = "# head\na: plain # tail\n'b c': 'it''s'\n\"d\": \"x\\ty\\u00e9\"\ne: [1, 'two', {f: g}]\nh:\n  - i\n  - j: k\nl: {}\nm:\nn: long\n  folded\n";
        let docs = documents(src, FORMAT).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(
            docs[0].body,
            Yaml::Map(vec![
                entry("a", 2, text("plain")),
                entry("b c", 3, text("it's")),
                entry("d", 4, text("x\ty\u{e9}")),
                entry(
                    "e",
                    5,
                    Yaml::List(vec![
                        text("1"),
                        text("two"),
                        Yaml::Map(vec![entry("f", 5, text("g"))]),
                    ])
                ),
                entry(
                    "h",
                    6,
                    Yaml::List(vec![text("i"), Yaml::Map(vec![entry("j", 8, text("k"))])])
                ),
                entry("l", 9, Yaml::Map(Vec::new())),
                entry("m", 10, Yaml::Null),
                entry("n", 11, text("long folded")),
            ])
        );
    }

    #[test]
    fn reads_every_document_with_its_line() {
        let docs = documents("---\na: 1\n---\nb: 2\n", FORMAT).unwrap();
        let lines: Vec<usize> = docs.iter().map(|d| d.line).collect();
        assert_eq!(lines, [1, 3]);
        assert_eq!(docs[1].body, Yaml::Map(vec![entry("b", 4, text("2"))]));
    }

    #[test]
    fn refuses_each_construct_it_does_not_read_naming_its_line() {
        let cases = [
            ("a: 1\nb: &x 2\n", 2, "anchor"),
            ("a: &x 1\nb: *x\n", 1, "anchor"),
            ("a: 1\nb: !!str 2\n", 2, "tag"),
            ("a: 1\nb: |\n  text\n", 2, "block scalar"),
            ("a: 1\n? b\n: 2\n", 2, "explicit key"),
            ("%YAML 1.2\n---\na: 1\n", 1, "directive"),
        ];
        for (src, want_line, want_construct) in cases {
            match documents(src, FORMAT) {
                Err(ManifestError::UnsupportedYaml {
                    line, construct, ..
                }) => {
                    assert_eq!((line, construct), (want_line, want_construct), "{src:?}");
                }
                other => panic!("{src:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn refuses_an_alias_naming_its_line() {
        match documents("a: 1\nb: *x\n", FORMAT) {
            Err(ManifestError::UnsupportedYaml {
                line: 2,
                construct: "alias",
                ..
            }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_syntax_error_names_its_real_line() {
        let cases = [
            ("a: 1\nb: 2\nc: [unclosed\nd: 4\n", 3),
            ("a: 1\nb: [x\n  c: 2\nd: 3\n", 2),
            ("a: 1\nb: 2\nc: 3\nd: 'open\ne: 5\n", 4),
            // The ERROR node here starts on line 1 and spans the whole file.
            ("lockfileVersion: '9.0'\npackages:\n  a@1.0.0: [x\n", 3),
        ];
        for (src, want) in cases {
            match documents(src, FORMAT) {
                Err(ManifestError::InvalidYaml { line, .. }) => {
                    assert_eq!(line, want, "{src:?}");
                }
                other => panic!("{src:?}: {other:?}"),
            }
        }
    }

    /// The limit counts mappings and sequences: 63 levels inside the top
    /// mapping are read, 64 are refused.
    #[test]
    fn refuses_nesting_past_the_limit() {
        let nested = |levels: usize| format!("a: {}1{}\n", "[".repeat(levels), "]".repeat(levels));
        assert!(documents(&nested(MAX_DEPTH - 1), FORMAT).is_ok());
        for levels in [MAX_DEPTH, 80] {
            match documents(&nested(levels), FORMAT) {
                Err(ManifestError::UnsupportedYaml { line: 1, .. }) => {}
                other => panic!("{levels}: {other:?}"),
            }
        }
    }

    /// A quoted scalar over several lines keeps the spaces that open its
    /// first line and close its last; the breaks between fold.
    #[test]
    fn a_quoted_scalar_keeps_its_outer_spaces_and_folds_its_breaks() {
        let src = "a: '  one\n   two  \n\n  three  '\nb: \"x\n  \"\n";
        let docs = documents(src, FORMAT).unwrap();
        assert_eq!(
            docs[0].body,
            Yaml::Map(vec![
                entry("a", 1, text("  one two\nthree  ")),
                entry("b", 5, text("x ")),
            ])
        );
    }

    /// A file with CRLF line ends reads as with LF: the carriage return is
    /// part of the break, in every scalar style and after an escape.
    #[test]
    fn crlf_breaks_fold_as_line_feeds() {
        let src = "a: \"one\\\r\n   two\"\r\nb: 'x\r\n  y'\r\nc: long\r\n  folded\r\n";
        let docs = documents(src, FORMAT).unwrap();
        assert_eq!(
            docs[0].body,
            Yaml::Map(vec![
                entry("a", 1, text("onetwo")),
                entry("b", 3, text("x y")),
                entry("c", 5, text("long folded")),
            ])
        );
    }

    /// Empty lines after an escaped break are line feeds, as in any fold.
    #[test]
    fn empty_lines_after_an_escaped_break_are_line_feeds() {
        let src = "a: \"one\\\n\n  \n   two\"\n";
        let docs = documents(src, FORMAT).unwrap();
        assert_eq!(
            docs[0].body,
            Yaml::Map(vec![entry("a", 1, text("one\n\ntwo"))])
        );
    }

    /// In a double-quoted scalar a backslash that ends a line joins the lines
    /// with no space; an escaped backslash before a break leaves the break to
    /// fold.
    #[test]
    fn an_escaped_break_in_a_double_quoted_scalar_joins_with_no_space() {
        let src = "a: \"one\\\n   two\"\nb: \"x\\\\\n  y\"\n";
        let docs = documents(src, FORMAT).unwrap();
        assert_eq!(
            docs[0].body,
            Yaml::Map(vec![
                entry("a", 1, text("onetwo")),
                entry("b", 3, text("x\\ y")),
            ])
        );
    }
}
