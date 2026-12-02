//! Markdown links as graph edges.
//!
//! Every link of a Markdown or MDX file that names a file of the same artifact
//! becomes one `links-to` edge, from the doc block that holds the link (its
//! heading section, or the file node before the first heading) to the file it
//! names, or to the heading of that file its fragment names. The links come
//! from bage's reading of the file's bytes and the paths are resolved here by
//! plain path rules, so each edge is an extracted fact: no model guesses one.
//!
//! A link writes no edge when it names no file of the artifact, has a scheme,
//! or names the block that holds it; each such link is counted in
//! [`DocLinkReport`], and so is a fragment that names no heading.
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
use crate::report::DocLinkReport;

/// What wrote a `links-to` edge.
pub const DOC_LINKS_PROVENANCE: &str = "hylla-ingest.doc_links@0.1.0";

/// One Markdown file's links, read off its bytes and placed in its blocks, and
/// its headings by the anchor a link names them with.
#[derive(Debug, Clone, Default)]
pub struct DocLinks {
    /// The file, root-relative.
    path: Utf8PathBuf,
    /// Each heading's GitHub anchor, to its section node.
    anchors: HashMap<String, NodeId>,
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
    /// byte, or in the file node `file_id` before the first heading.
    pub(crate) fn read(
        path: &Utf8Path,
        file_id: &NodeId,
        sections: &[MarkdownSection],
        section_ids: &[NodeId],
        links: &[Link],
    ) -> Self {
        debug_assert_eq!(sections.len(), section_ids.len(), "one id per section");
        let anchors = github_slugs(sections.iter().map(|s| s.title.as_str()))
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
            links,
        }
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
    let anchors: HashMap<&Utf8Path, &HashMap<String, NodeId>> = files
        .iter()
        .map(|f| (f.path.as_path(), &f.anchors))
        .collect();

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
                let heading = anchors
                    .get(path.as_path())
                    .and_then(|a| a.get(&anchor_key(fragment)));
                match heading {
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

/// GitHub's anchor for a heading titled `title`: lower case, each space a
/// hyphen, and every character dropped that is not a letter, a digit, a
/// hyphen or an underscore.
pub fn github_slug(title: &str) -> String {
    title
        .trim()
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
    use bage::parser::Adapter;
    use pretty_assertions::assert_eq;

    use super::*;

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
