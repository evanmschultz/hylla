//! Markdown links as graph edges.
//!
//! Every link of a Markdown or MDX file that names a file of the same artifact
//! becomes one `links-to` edge, from the doc block that holds the link (its
//! heading section, or the file node before the first heading) to the file it
//! names, or to the heading of that file its fragment names. The links come
//! from bage's reading of the file's bytes and the paths are resolved here by
//! plain path rules, so each edge is an extracted fact: no model guesses one.
//!
//! A fragment names a heading by its GitHub anchor, or else an HTML anchor
//! (`<a id>`, `<a name>`) written in the target file; see
//! `DocLinks::anchor` for the order and the block an HTML anchor names.
//!
//! A link writes no edge when it names no file of the artifact, has a scheme,
//! or names the block that holds it; each such link is counted in
//! [`DocLinkReport`], and so is a fragment that names no anchor.
//!
//! Each file's links are read while the file is built, on the ingest's
//! workers; [`resolve`] then joins them once per ingest against an index of
//! the walked files' nodes, built from the candidate graph in memory. No link
//! reads the store.

use std::collections::{HashMap, HashSet};

use bage::markdown::{Link, LinkKind};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::edge::LINKS_TO_VERB;
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};

use crate::builder::MarkdownSection;
use crate::builder::doc::{AnchorAttribute, HtmlAnchor, decode_char_refs, heading_text};
use crate::report::DocLinkReport;

/// The prefix GitHub puts before each heading's anchor and each HTML `id` and
/// `name` it renders, so a link may name a block with or without it.
const GITHUB_ID_PREFIX: &str = "user-content-";

/// What wrote a `links-to` edge.
pub const DOC_LINKS_PROVENANCE: &str = "hylla-ingest.doc_links@0.1.0";

/// One Markdown file's links, read off its bytes and placed in its blocks, and
/// its blocks by the anchors a link names them with.
#[derive(Debug, Clone, Default)]
pub struct DocLinks {
    /// The file, root-relative.
    path: Utf8PathBuf,
    /// Each heading's GitHub anchor, to its section node.
    anchors: HashMap<String, NodeId>,
    /// Each HTML anchor's value, to the block it marks.
    html_anchors: HashMap<String, NodeId>,
    /// Every link, in document order.
    links: Vec<PendingLink>,
}

/// One link: the block that holds it and what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingLink {
    from: NodeId,
    target: Target,
}

/// What a link names, read from its destination alone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// A scheme (`https:`, `mailto:`), an autolink, or a `//host` link.
    Scheme,
    /// No file under the root: a path that climbs out of it, the root
    /// itself, or a reference no definition names.
    Outside,
    /// A root-relative file path, and the fragment after its `#`.
    File {
        path: Utf8PathBuf,
        fragment: Option<String>,
    },
}

impl DocLinks {
    /// The links of the Markdown file at root-relative `path`, each placed in
    /// the deepest of `sections` (built as `section_ids`) that holds its first
    /// byte, or in the file node `file_id` before the first heading; and its
    /// `html_anchors`, each placed in the block that holds the byte it marks.
    pub(crate) fn read(
        path: &Utf8Path,
        file_id: &NodeId,
        sections: &[MarkdownSection],
        section_ids: &[NodeId],
        links: &[Link],
        html_anchors: &[HtmlAnchor],
    ) -> Self {
        debug_assert_eq!(sections.len(), section_ids.len(), "one id per section");
        let anchors = github_slugs(sections.iter().map(|s| s.anchor_text.as_str()))
            .into_iter()
            .zip(section_ids.iter().cloned())
            .collect();
        let holder = |at: usize| -> NodeId {
            // Sections are listed in document order, a parent before its
            // children, so the last one holding `at` is the deepest.
            sections
                .iter()
                .zip(section_ids)
                .rev()
                .find(|(s, _)| s.start_byte <= at && at < s.end_byte)
                .map_or_else(|| file_id.clone(), |(_, id)| id.clone())
        };
        // The HTML standard finds a fragment's element by `id` first and by
        // an `<a name>` only after, and the first element of a repeated value
        // wins.
        let mut html = HashMap::new();
        for attribute in [AnchorAttribute::Id, AnchorAttribute::Name] {
            for anchor in html_anchors.iter().filter(|a| a.attribute == attribute) {
                html.entry(decode_char_refs(&anchor.value))
                    .or_insert_with(|| holder(anchor.marks));
            }
        }
        let links = links
            .iter()
            .map(|link| PendingLink {
                from: holder(link.start_byte),
                target: target_of(path, link),
            })
            .collect();
        Self {
            path: path.to_owned(),
            anchors,
            html_anchors: html,
            links,
        }
    }

    /// The block `fragment` names in this file, or `None` when it names no
    /// anchor.
    ///
    /// A heading's GitHub anchor is looked up first, in any case. Then an
    /// HTML anchor (`<a id>`, `<a name>`,
    /// which GitHub keeps), matched exactly after percent decoding: the HTML
    /// standard compares a fragment with an `id` case-sensitively. An HTML
    /// anchor names the heading section that holds it, the section of the
    /// heading it stands directly above, or the file node before the first
    /// heading: the same kind of node a heading's anchor names, so a link to
    /// it writes no new kind of edge. When neither names it, the fragment is
    /// read again without [`GITHUB_ID_PREFIX`], which GitHub puts before
    /// every id it renders.
    fn anchor(&self, fragment: &str) -> Option<&NodeId> {
        let named = |fragment: &str| {
            self.anchors
                .get(&anchor_key(fragment))
                .or_else(|| self.html_anchors.get(&percent_decode(fragment)))
        };
        named(fragment).or_else(|| named(fragment.strip_prefix(GITHUB_ID_PREFIX)?))
    }
}

/// Joins every file's links to the walked files they name, and returns one
/// `links-to` edge per distinct (block, target) pair with the links that
/// wrote none counted.
///
/// `walked` is every file of the artifact this ingest walked and `nodes` the
/// candidate graph built from them: a file is a link target when its file node
/// is among `nodes`.
pub(crate) fn resolve(
    artifact: &ArtifactRef,
    version: Snapshot,
    walked: &[Utf8PathBuf],
    nodes: &[Node],
    files: &[DocLinks],
) -> (Vec<Edge>, DocLinkReport) {
    let built: HashSet<&NodeId> = nodes.iter().map(|n| &n.core.id).collect();
    let file_ids: HashMap<&Utf8Path, NodeId> = walked
        .iter()
        .filter_map(|path| {
            let id = crate::builder::code::file_node_id(artifact, path.as_str());
            built.contains(&id).then_some((path.as_path(), id))
        })
        .collect();
    let docs: HashMap<&Utf8Path, &DocLinks> = files.iter().map(|f| (f.path.as_path(), f)).collect();

    let scope = Scope::Artifact(artifact.clone());
    let mut report = DocLinkReport::default();
    let mut seen: HashSet<(&NodeId, NodeId)> = HashSet::new();
    let mut edges = Vec::new();
    for link in files.iter().flat_map(|f| &f.links) {
        let (path, fragment) = match &link.target {
            Target::Scheme => {
                report.with_scheme += 1;
                continue;
            }
            Target::Outside => {
                report.outside_artifact += 1;
                continue;
            }
            Target::File { path, fragment } => (path, fragment),
        };
        let Some(file_id) = file_ids.get(path.as_path()) else {
            report.outside_artifact += 1;
            continue;
        };
        let to = match fragment {
            None => file_id.clone(),
            Some(fragment) => {
                let block = docs.get(path.as_path()).and_then(|d| d.anchor(fragment));
                match block {
                    Some(id) => id.clone(),
                    None => {
                        report.anchor_misses += 1;
                        file_id.clone()
                    }
                }
            }
        };
        if to == link.from {
            report.self_links += 1;
            continue;
        }
        if seen.insert((&link.from, to.clone())) {
            edges.push(links_to_edge(&link.from, to, &scope, version));
        }
    }
    (edges, report)
}

fn links_to_edge(from: &NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(LINKS_TO_VERB.into()),
        scope: scope.clone(),
        algo_provenance: DOC_LINKS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

/// What `link`, read in the file at root-relative `from`, names.
fn target_of(from: &Utf8Path, link: &Link) -> Target {
    let Some(destination) = link.destination.as_deref() else {
        return Target::Outside;
    };
    if link.kind == LinkKind::Autolink || has_scheme(destination) {
        return Target::Scheme;
    }
    let fragment = link.fragment.clone().filter(|f| !f.is_empty());
    let path = if link.path.is_empty() {
        Some(from.to_owned())
    } else {
        resolve_link_path(from, &link.path)
    };
    match path {
        Some(path) => Target::File { path, fragment },
        None => Target::Outside,
    }
}

/// Whether `destination` names something outside the file tree: a URI scheme
/// (`https:`, `mailto:`) or a protocol-relative `//host`.
fn has_scheme(destination: &str) -> bool {
    if destination.starts_with("//") {
        return true;
    }
    let Some((scheme, _)) = destination.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The root-relative file `link_path` names, read in the file at
/// root-relative `from`: against `from`'s folder, or against the root when it
/// starts with `/`. Percent escapes are decoded, a query (`?…`) is dropped,
/// and `.` and `..` are walked. `None` when the path climbs out of the root
/// or names the root itself.
pub fn resolve_link_path(from: &Utf8Path, link_path: &str) -> Option<Utf8PathBuf> {
    let link_path = link_path.split('?').next().unwrap_or_default();
    let decoded = percent_decode(link_path);
    let (mut parts, rest): (Vec<&str>, &str) = match decoded.strip_prefix('/') {
        Some(rest) => (Vec::new(), rest),
        None => (
            from.parent()
                .map(|dir| dir.as_str().split('/').filter(|s| !s.is_empty()).collect())
                .unwrap_or_default(),
            decoded.as_str(),
        ),
    };
    for segment in rest.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(Utf8PathBuf::from(parts.join("/")))
}

/// `s` with each `%XX` escape decoded, or `s` as written when the decoded
/// bytes are not UTF-8.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| char::from(*b).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(u8::try_from(high * 16 + low).expect("two hex digits fit a byte"));
                at += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

/// The anchor a fragment names, as [`github_slugs`] keys it.
fn anchor_key(fragment: &str) -> String {
    percent_decode(fragment).to_lowercase()
}

/// GitHub's anchor for a heading titled `title`: its text with inline HTML
/// dropped and its character references decoded (`heading_text`), lower case, each space a hyphen, and
/// every character dropped that is not a letter, a digit, a hyphen or an
/// underscore. GitHub reads the rendered heading's text, so a tag adds
/// nothing and the space beside it stays (`node.text` in html-pipeline's
/// `TableOfContentsFilter`).
pub fn github_slug(title: &str) -> String {
    heading_text(title.trim())
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// The anchors of a file's headings, `titles` in document order: each
/// [`github_slug`], and a repeat of a name already taken with `-1`, `-2`, …
/// added, counted per original slug and skipping every name taken so far,
/// generated ones too (github-slugger's rule).
pub fn github_slugs<'t>(titles: impl IntoIterator<Item = &'t str>) -> Vec<String> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    titles
        .into_iter()
        .map(|title| {
            let base = github_slug(title);
            let mut slug = base.clone();
            while seen.contains_key(&slug) {
                let repeats = seen.entry(base.clone()).or_insert(0);
                *repeats += 1;
                slug = format!("{base}-{repeats}");
            }
            seen.insert(slug.clone(), 0);
            slug
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use bage::inspect::open_bytes;
    use bage::markdown::extract_markdown_spans;
    use bage::parser::{Adapter, Lang, ParserPort};
    use hylla_model::NodeIdBuilder;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::builder::doc::{html_anchors_of_tree, sections_of_tree};

    /// The block `fragment` names in the Markdown file `src`: a section by
    /// its title, `file` for the file node, `None` for a miss.
    fn named_by(src: &str, fragment: &str) -> Option<String> {
        let artifact = ArtifactRef::new("github.com/me/anchors", "main").unwrap();
        let tree = Adapter::new()
            .parse(Lang::Markdown, src.as_bytes())
            .unwrap();
        let sections = sections_of_tree(&tree, src.as_bytes());
        let html = html_anchors_of_tree(&tree, src.as_bytes(), &sections);
        let file_id = NodeIdBuilder::new(&artifact).segment("a.md").build();
        let ids: Vec<NodeId> = (0..sections.len())
            .map(|i| {
                NodeIdBuilder::new(&artifact)
                    .segment("a.md")
                    .segment(format!("s{i}"))
                    .build()
            })
            .collect();
        let doc = DocLinks::read(Utf8Path::new("a.md"), &file_id, &sections, &ids, &[], &html);
        let id = doc.anchor(fragment)?;
        Some(match ids.iter().position(|s| s == id) {
            Some(i) => sections[i].title.clone(),
            None => {
                assert_eq!(id, &file_id, "an anchor names a block of its file");
                "file".to_owned()
            }
        })
    }

    #[test]
    fn a_fragment_names_a_heading_then_an_html_anchor_s_block() {
        let cases: &[(&str, &str, &str, Option<&str>)] = &[
            (
                "a heading's slug wins over an equal HTML id",
                "<a id=\"beta\"></a>\n# Alpha\n\nText.\n\n# Beta\n",
                "beta",
                Some("Beta"),
            ),
            (
                "a heading's slug matches in any case",
                "# Alpha\n",
                "ALPHA",
                Some("Alpha"),
            ),
            (
                "directly above a heading",
                "# Top\n\nText.\n\n<a id=\"s9\"></a>\n## S9 title\n\nBody.\n",
                "s9",
                Some("S9 title"),
            ),
            (
                "a blank line between it and the heading",
                "# Top\n\nText.\n\n<a id=\"s9\"></a>\n\n## S9 title\n",
                "s9",
                Some("S9 title"),
            ),
            (
                "stacked anchors above a heading",
                "# Top\n\n<a id=\"a\"></a>\n<a id=\"b\"></a>\n\n## Next\n",
                "a",
                Some("Next"),
            ),
            (
                "the second of two on one line above a heading",
                "<a id=\"a\"></a><a name=\"b\"></a>\n# H\n",
                "b",
                Some("H"),
            ),
            (
                "directly above the first heading",
                "<a id=\"s0\"></a>\n# First\n",
                "s0",
                Some("First"),
            ),
            (
                "in the middle of a section",
                "# A\n\nText <a id=\"m\"></a> more.\n\n# B\n",
                "m",
                Some("A"),
            ),
            (
                "ending a paragraph's line above a heading stays in its section",
                "# A\n\nText <a id=\"m\"></a>\n# B\n",
                "m",
                Some("A"),
            ),
            (
                "in a heading's own line",
                "# A\n\n## <a id=\"h\"></a>Sub\n",
                "h",
                // A section's title is its heading's text with its inline HTML dropped.
                Some("Sub"),
            ),
            (
                "a heading's slug is made without its inline HTML",
                "# A\n\n## <a id=\"h\"></a>Sub\n",
                "sub",
                Some("Sub"),
            ),
            (
                "the space after a dropped tag stays in the slug, not in the title",
                "# A\n\n## <a id=\"h\"></a> Sub\n",
                "-sub",
                Some("Sub"),
            ),
            (
                "the space before a dropped tag stays in the slug, not in the title",
                "# A\n\n## Sub <a name=\"h\"></a>\n",
                "sub-",
                Some("Sub"),
            ),
            (
                "the deepest section that holds it",
                "# A\n\n## Sub\n\nx <a id=\"d\"></a>\n",
                "d",
                Some("Sub"),
            ),
            (
                "before the first heading, in text",
                "Intro <a id=\"i\"></a> text.\n\n# A\n",
                "i",
                Some("file"),
            ),
            (
                "before the first heading, above text",
                "<a id=\"i\"></a>\nIntro.\n\n# A\n",
                "i",
                Some("file"),
            ),
            (
                "a repeated id names its first element",
                "# A\n\nx <a id=\"d\"></a>\n\n# B\n\nx <a id=\"d\"></a>\n",
                "d",
                Some("A"),
            ),
            (
                "an id outranks an earlier name",
                "# A\n\nx <a name=\"k\"></a>\n\n# B\n\nx <a id=\"k\"></a>\n",
                "k",
                Some("B"),
            ),
            (
                "a name alone",
                "# A\n\nx <a name=\"k\"></a>\n",
                "k",
                Some("A"),
            ),
            (
                "an id matches in its own case",
                "# A\n\nx <a id=\"Mixed\"></a>\n",
                "Mixed",
                Some("A"),
            ),
            (
                "an id in another case misses",
                "# A\n\nx <a id=\"Mixed\"></a>\n",
                "mixed",
                None,
            ),
            (
                "a percent-escaped fragment is decoded",
                "# A\n\nx <a id=\"café\"></a>\n",
                "caf%C3%A9",
                Some("A"),
            ),
            (
                "an id's character reference is decoded",
                "# A\n\nx <a id=\"a&amp;b\"></a>\n",
                "a%26b",
                Some("A"),
            ),
            (
                "GitHub's user-content- prefix names a heading",
                "# A\n\n## Sub\n",
                "user-content-sub",
                Some("Sub"),
            ),
            (
                "GitHub's user-content- prefix names an HTML anchor",
                "# A\n\nx <a id=\"m\"></a>\n",
                "user-content-m",
                Some("A"),
            ),
            (
                "a heading whose own slug holds the prefix wins",
                "# A\n\n# User content a\n",
                "user-content-a",
                Some("User content a"),
            ),
            (
                // CommonMark's HTML block kind 7: a line of one open tag
                // starts a block that runs to a blank line, on GitHub too.
                "a lone open tag above a heading makes the heading HTML",
                "# Top\n\n<a id=\"x\">\n## H\n",
                "x",
                Some("Top"),
            ),
            (
                "a heading swallowed by an HTML block has no slug",
                "# Top\n\n<a id=\"x\">\n## H\n",
                "h",
                None,
            ),
            ("an unknown id misses", "# A\n", "nowhere", None),
            (
                "an id in a code block misses",
                "# A\n\n```\n<a id=\"c\"></a>\n```\n",
                "c",
                None,
            ),
        ];
        for (name, src, fragment, want) in cases {
            assert_eq!(named_by(src, fragment).as_deref(), *want, "{name}");
        }
    }

    /// A heading that holds an `<a id>` is named by its id and by its slug,
    /// and both name the one section. The two headings' titles differ only in
    /// a character reference, which a title keeps as written.
    #[test]
    fn a_heading_s_id_and_its_slug_name_the_same_section() {
        let src = "# A\n\n## <a id=\"h\"></a>Sub &amp; Co\n\n## Sub & Co\n";
        let by_id = named_by(src, "h");
        assert_eq!(by_id.as_deref(), Some("Sub &amp; Co"));
        assert_eq!(named_by(src, "sub--co"), by_id, "the slug");
        assert_eq!(
            named_by(src, "sub--co-1").as_deref(),
            Some("Sub & Co"),
            "the repeat"
        );
    }

    #[test]
    fn a_heading_s_anchor_follows_github_s_slug_rule() {
        let cases: &[(&str, &[&str], &[&str])] = &[
            ("plain", &["Intro"], &["intro"]),
            (
                "spaces to hyphens, punctuation dropped",
                &["Hello, World!"],
                &["hello-world"],
            ),
            (
                "inline code and emphasis marks dropped",
                &["`code` and *em*"],
                &["code-and-em"],
            ),
            (
                "letters of any script kept",
                &["Ünïcode Title"],
                &["ünïcode-title"],
            ),
            (
                "hyphen and underscore kept",
                &["snake_case-ok"],
                &["snake_case-ok"],
            ),
            (
                "a repeated heading counts up",
                &["Step", "Other", "Step", "step"],
                &["step", "other", "step-1", "step-2"],
            ),
            (
                "a generated name is taken: a later heading skips it",
                &["Step", "Step", "Step 1"],
                &["step", "step-1", "step-1-1"],
            ),
            (
                "a repeat steps past a name an earlier heading already holds",
                &["Step 1", "Step", "Step"],
                &["step-1", "step", "step-2"],
            ),
            (
                "a repeat of a generated name is counted on its own base",
                &["a", "a", "a-1", "a"],
                &["a", "a-1", "a-1-1", "a-2"],
            ),
            (
                "an inline tag is dropped and its text kept",
                &["<a id=\"h\"></a>Sub"],
                &["sub"],
            ),
            ("nested tags", &["<b><i>Deep</i> text</b>"], &["deep-text"]),
            (
                "a quoted attribute may hold a >",
                &["<span title=\"a > b\" data-x='>'>Q</span>"],
                &["q"],
            ),
            ("a self-closing tag", &["Line<br/>break"], &["linebreak"]),
            (
                "an HTML comment",
                &["Before<!-- a <b> note -->After"],
                &["beforeafter"],
            ),
            ("an unclosed comment is text", &["a <!-- b"], &["a----b"]),
            ("a < that opens no tag", &["a < b"], &["a--b"]),
            ("a bare generic reads as a tag", &["Vec<T>"], &["vec"]),
            (
                "inline code keeps its tags as text",
                &["`Vec<T>` and `<b>`"],
                &["vect-and-b"],
            ),
            ("a backslash-escaped < opens no tag", &["\\<b>x"], &["bx"]),
            ("an autolink is no tag", &["<https://x.io>"], &["httpsxio"]),
            (
                "the space beside a dropped tag stays",
                &["<a id=\"h\"></a> Sub"],
                &["-sub"],
            ),
            (
                "emphasis is unchanged",
                &["*em* and **strong** and <em>tag</em>"],
                &["em-and-strong-and-tag"],
            ),
            ("a named reference is decoded", &["A &amp; B"], &["a--b"]),
            ("a decoded &lt; opens no tag", &["&lt;b&gt;x"], &["bx"]),
            ("a decimal reference", &["&#65;BC"], &["abc"]),
            ("a hex reference", &["&#x42;&#X43;"], &["bc"]),
            ("a no-break space is dropped", &["a&nbsp;b"], &["ab"]),
            ("a null reference is dropped", &["a&#0;b"], &["ab"]),
            (
                "an unknown name stays as written",
                &["&nosuch;"],
                &["nosuch"],
            ),
            ("a reference needs its semicolon", &["&amp b"], &["amp-b"]),
            (
                "inline code keeps a reference as written",
                &["`&amp;`"],
                &["amp"],
            ),
            (
                "a backslash-escaped & opens no reference",
                &["\\&amp;"],
                &["amp"],
            ),
            (
                "a repeat is counted after the tags are dropped",
                &["<a id=\"x\"></a>Sub", "Sub", "<b>Sub</b>"],
                &["sub", "sub-1", "sub-2"],
            ),
        ];
        for (name, titles, want) in cases {
            assert_eq!(github_slugs(titles.iter().copied()), *want, "{name}");
        }
    }

    #[test]
    fn a_link_path_resolves_against_its_file_s_folder_or_the_root() {
        let cases: &[(&str, &str, &str, Option<&str>)] = &[
            (
                "beside",
                "README.md",
                "docs/guide.md",
                Some("docs/guide.md"),
            ),
            ("up one", "docs/guide.md", "../README.md", Some("README.md")),
            (
                "root-relative",
                "docs/a/b.md",
                "/src/main.py",
                Some("src/main.py"),
            ),
            ("dot segment", "docs/a.md", "./b.md", Some("docs/b.md")),
            (
                "down and back",
                "docs/a.md",
                "../docs/../c.md",
                Some("c.md"),
            ),
            ("double slash", "docs/a.md", "x//y.md", Some("docs/x/y.md")),
            (
                "percent-decoded",
                "docs/a.md",
                "my%20notes.md",
                Some("docs/my notes.md"),
            ),
            ("multi-byte escape", "a.md", "%E2%9C%93.md", Some("✓.md")),
            ("bad escape kept", "a.md", "%ZZ.md", Some("%ZZ.md")),
            ("non-UTF-8 escape kept", "a.md", "%FF.md", Some("%FF.md")),
            (
                "query dropped",
                "docs/a.md",
                "b.md?plain=1",
                Some("docs/b.md"),
            ),
            ("climbs out", "a.md", "../x.md", None),
            ("climbs out deeper", "docs/n/a.md", "../../../x.md", None),
            ("the root itself", "a.md", "/", None),
        ];
        for (name, from, path, want) in cases {
            assert_eq!(
                resolve_link_path(Utf8Path::new(from), path).as_deref(),
                want.map(Utf8Path::new),
                "{name}"
            );
        }
    }

    /// Each link of one document, read by bage, and what it names.
    #[test]
    fn a_link_names_a_file_a_scheme_or_nothing_in_the_artifact() {
        let src = "\
[web](https://example.com/a#b) [mail](mailto:me@example.com) <https://auto.example>
[host](//cdn.example/x.js) [undefined][nowhere] [here](#top) [up](../x.md)
[root](/src/main.py#L2)
![logo](img/logo.png) [empty]()
";
        let file = Utf8Path::new("docs/a.md");
        let opened = open_bytes(&Adapter::new(), file.as_str(), src.as_bytes()).unwrap();
        let links = extract_markdown_spans(&opened).unwrap().links;
        let got: Vec<(String, Target)> = links
            .iter()
            .map(|l| (l.text.clone(), target_of(file, l)))
            .collect();
        let file_target = |path: &str, fragment: Option<&str>| Target::File {
            path: path.into(),
            fragment: fragment.map(Into::into),
        };
        let want = vec![
            ("web".to_owned(), Target::Scheme),
            ("mail".to_owned(), Target::Scheme),
            ("https://auto.example".to_owned(), Target::Scheme),
            ("host".to_owned(), Target::Scheme),
            ("undefined".to_owned(), Target::Outside),
            ("here".to_owned(), file_target("docs/a.md", Some("top"))),
            ("up".to_owned(), file_target("x.md", None)),
            ("root".to_owned(), file_target("src/main.py", Some("L2"))),
            ("logo".to_owned(), file_target("docs/img/logo.png", None)),
            ("empty".to_owned(), file_target("docs/a.md", None)),
        ];
        assert_eq!(got, want);
    }
}
