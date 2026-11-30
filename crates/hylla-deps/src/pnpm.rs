//! [`PnpmManifestParser`]: `package.json` / `pnpm-lock.yaml`.
//!
//! pnpm writes its lock as YAML. Hylla reads it with the YAML grammar bage
//! already ships, so no YAML crate is needed: [`yaml`] turns bage's syntax
//! tree into a small value, and the rest of this module reads pnpm's shape
//! from that value. The value reader covers what pnpm writes (block and flow
//! mappings and sequences, plain and quoted scalars, comments, several
//! documents). It refuses the rest of YAML (anchors, aliases, tags, block
//! scalars, explicit keys, directives) with a typed error that names the line,
//! so a construct it cannot read never passes as an empty value.
//!
//! Two lock formats are read:
//! - `lockfileVersion: '9.0'`: the `packages` keys (`name@version`) are the
//!   pins; the `snapshots` keys add a peer suffix (`name@1.0.0(peer@2.0.0)`)
//!   and hold each pin's dependencies.
//! - `lockfileVersion: '6.0'`: the `packages` keys (`/name@version`, with the
//!   peer suffix) are the pins and hold the dependencies themselves; there is
//!   no `snapshots` section. A single-project lock keeps its declared
//!   dependencies at the top level instead of under `importers`.
//!
//! Every other version is refused with
//! [`ManifestError::UnsupportedLockVersion`]. In both formats the `importers`
//! hold each workspace project's declared dependencies.

use std::collections::BTreeSet;

use crate::manifest::{
    DeclaredDep, LockEdge, LockGraph, LockedDep, ManifestError, ManifestParser, NpmManifestParser,
};

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "pnpm-lock.yaml";

/// Dependency blocks a pin installs itself. Peer dependencies are installed by
/// the dependant, so they give no edge from this pin.
const EDGE_BLOCKS: [&str; 2] = ["dependencies", "optionalDependencies"];

/// Importer blocks and whether each one is a dev dependency.
const IMPORTER_BLOCKS: [(&str, bool); 3] = [
    ("dependencies", false),
    ("optionalDependencies", false),
    ("devDependencies", true),
];

/// [`ManifestParser`] for `package.json` / `pnpm-lock.yaml`.
///
/// pnpm installs from the npm registry, so its packages share the `npm`
/// ecosystem: one package-version is one node whichever lockfile pinned it.
pub struct PnpmManifestParser;

/// One dependency a workspace project declares, as the lock's `importers`
/// record it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PnpmImporterDep {
    /// The project's folder relative to the lock's folder (`.` for the root).
    pub importer: String,
    /// The name the project's `package.json` uses, with its `specifier`.
    pub declared: DeclaredDep,
    /// True for `devDependencies`; `dependencies` and
    /// `optionalDependencies` are prod.
    pub dev: bool,
    /// What pnpm installed for it, without the peer suffix. An alias gives its
    /// real package; a local target keeps pnpm's own text (`link:../lib`) as
    /// its version.
    pub resolved: LockedDep,
}

impl ManifestParser for PnpmManifestParser {
    fn ecosystem(&self) -> &'static str {
        "npm"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        NpmManifestParser.parse_manifest(content)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        Ok(read_lock(content)?.packages)
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(read_lock(content)?.edges)
    }

    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        let lock = read_lock(content)?;
        Ok(LockGraph {
            packages: lock.packages,
            edges: lock.edges,
            unresolved: Vec::new(),
        })
    }
}

impl PnpmManifestParser {
    /// Reads the lock's declared dependencies of every workspace project.
    ///
    /// # Errors
    ///
    /// The same as [`ManifestParser::parse_lock`]: invalid or unsupported YAML,
    /// an unread lock version, or a lock that breaks pnpm's shape.
    pub fn parse_importers(&self, content: &str) -> Result<Vec<PnpmImporterDep>, ManifestError> {
        Ok(read_lock(content)?.importers)
    }
}

/// The lock formats this reader reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    V6,
    V9,
}

/// Everything one lock yields, each list free of repeats.
struct PnpmLock {
    packages: Vec<LockedDep>,
    edges: Vec<LockEdge>,
    importers: Vec<PnpmImporterDep>,
}

fn malformed(line: usize, detail: impl Into<String>) -> ManifestError {
    ManifestError::MalformedLock {
        format: FORMAT,
        line,
        detail: detail.into(),
    }
}

fn read_lock(content: &str) -> Result<PnpmLock, ManifestError> {
    let documents = yaml::documents(content)?;
    let doc = project_document(&documents)?;
    let format = lock_format(doc)?;

    let mut packages = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for entry in section(&doc.body, "packages")? {
        let (name, version) = package_key(entry, format)?;
        if format == Format::V6 {
            read_edges(entry, &name, &version, format, &mut edges)?;
        }
        packages.insert((name, version));
    }
    if format == Format::V9 {
        for entry in section(&doc.body, "snapshots")? {
            let (name, version) = package_key(entry, format)?;
            read_edges(entry, &name, &version, format, &mut edges)?;
        }
    }

    Ok(PnpmLock {
        packages: packages
            .into_iter()
            .map(|(package, version)| LockedDep { package, version })
            .collect(),
        edges: edges
            .into_iter()
            .map(
                |(from_package, from_version, to_package, to_version)| LockEdge {
                    from_package,
                    from_version,
                    to_package,
                    to_version: Some(to_version),
                },
            )
            .collect(),
        importers: read_importers(&doc.body, format)?,
    })
}

/// The document that describes the project.
///
/// Recent pnpm versions write two YAML documents: the first locks the pnpm
/// tool itself (its importer holds `packageManagerDependencies`), the second
/// locks the project. The tool's own pins are not the project's dependencies,
/// so the first document is skipped. A lock with one document is the project's.
fn project_document(documents: &[yaml::Document]) -> Result<&yaml::Document, ManifestError> {
    match documents {
        [] => Err(malformed(1, "no YAML document")),
        [only] => Ok(only),
        [tool, project] => {
            let is_tool_lock = section(&tool.body, "importers")?
                .iter()
                .any(|importer| importer.value.get("packageManagerDependencies").is_some());
            if is_tool_lock {
                Ok(project)
            } else {
                Err(malformed(
                    tool.line,
                    "the first of two documents is not pnpm's own lock (no `packageManagerDependencies`)",
                ))
            }
        }
        [_, _, third, ..] => Err(malformed(third.line, "more than two YAML documents")),
    }
}

fn lock_format(doc: &yaml::Document) -> Result<Format, ManifestError> {
    let entry = doc
        .body
        .get("lockfileVersion")
        .ok_or_else(|| malformed(doc.line, "no `lockfileVersion`"))?;
    match entry.value.as_text() {
        Some("9.0") => Ok(Format::V9),
        Some("6.0") => Ok(Format::V6),
        Some(other) => Err(ManifestError::UnsupportedLockVersion {
            format: FORMAT,
            version: other.to_owned(),
        }),
        None => Err(malformed(entry.line, "`lockfileVersion` is not text")),
    }
}

/// The entries of the mapping under `key`; none when the key is absent or empty.
fn section<'a>(map: &'a yaml::Yaml, key: &str) -> Result<&'a [yaml::Entry], ManifestError> {
    let Some(entry) = map.get(key) else {
        return Ok(&[]);
    };
    match &entry.value {
        yaml::Yaml::Map(entries) => Ok(entries),
        yaml::Yaml::Null => Ok(&[]),
        _ => Err(malformed(entry.line, format!("`{key}` is not a mapping"))),
    }
}

/// The `(package, version)` a `packages` or `snapshots` key names.
fn package_key(entry: &yaml::Entry, format: Format) -> Result<(String, String), ManifestError> {
    let key = match format {
        Format::V9 => Some(entry.key.as_str()),
        Format::V6 => entry.key.strip_prefix('/'),
    };
    if let Some((name, version)) = key.and_then(split_key) {
        return Ok((name.to_owned(), version.to_owned()));
    }
    // A v6 package from outside the registry (a tarball, a git commit) is keyed
    // by its source and names itself in its fields.
    if format == Format::V6 {
        let field = |name: &str| entry.value.get(name).and_then(|e| e.value.as_text());
        if let (Some(name), Some(version)) = (field("name"), field("version")) {
            return Ok((name.to_owned(), version.to_owned()));
        }
    }
    Err(malformed(
        entry.line,
        format!("package key {:?} is not `name@version`", entry.key),
    ))
}

/// Splits `name@version(peers)` into the name and the version without its peer
/// suffix. A scoped name's own leading `@` is not the separator.
fn split_key(key: &str) -> Option<(&str, &str)> {
    let at = key.get(1..)?.find('@')? + 1;
    let name = &key[..at];
    let version = key[at + 1..].split('(').next().unwrap_or_default();
    (!version.is_empty()).then_some((name, version))
}

/// The package and version a dependency value installs. The value is a
/// version (`1.0.0`), maybe with a peer suffix, an alias of another package
/// (`real@1.0.0`, or `/real@1.0.0` in v6), or a local or remote source
/// (`link:../lib`), kept as pnpm wrote it.
fn resolve_dep(name: &str, value: &str, format: Format) -> (String, String) {
    let base = value.split('(').next().unwrap_or_default();
    let alias = match format {
        Format::V6 => base.strip_prefix('/').and_then(split_key),
        Format::V9 => split_key(base).filter(|(real, _)| !real.contains(':')),
    };
    match alias {
        Some((real, version)) => (real.to_owned(), version.to_owned()),
        None => (name.to_owned(), base.to_owned()),
    }
}

type EdgeKey = (String, String, String, String);

fn read_edges(
    entry: &yaml::Entry,
    from_package: &str,
    from_version: &str,
    format: Format,
    edges: &mut BTreeSet<EdgeKey>,
) -> Result<(), ManifestError> {
    for block in EDGE_BLOCKS {
        for dep in section(&entry.value, block)? {
            let value = dep
                .value
                .as_text()
                .ok_or_else(|| malformed(dep.line, "dependency has no version"))?;
            let (to_package, to_version) = resolve_dep(&dep.key, value, format);
            edges.insert((
                from_package.to_owned(),
                from_version.to_owned(),
                to_package,
                to_version,
            ));
        }
    }
    Ok(())
}

fn read_importers(doc: &yaml::Yaml, format: Format) -> Result<Vec<PnpmImporterDep>, ManifestError> {
    let mut out = Vec::new();
    if doc.get("importers").is_some() {
        for importer in section(doc, "importers")? {
            read_importer(&importer.key, &importer.value, format, &mut out)?;
        }
    } else if format == Format::V6 {
        read_importer(".", doc, format, &mut out)?;
    }
    Ok(out)
}

fn read_importer(
    importer: &str,
    body: &yaml::Yaml,
    format: Format,
    out: &mut Vec<PnpmImporterDep>,
) -> Result<(), ManifestError> {
    for (block, dev) in IMPORTER_BLOCKS {
        for dep in section(body, block)? {
            let field = |name: &str| dep.value.get(name).and_then(|e| e.value.as_text());
            let (Some(specifier), Some(version)) = (field("specifier"), field("version")) else {
                return Err(malformed(
                    dep.line,
                    "importer dependency lacks `specifier` or `version`",
                ));
            };
            let (package, version) = resolve_dep(&dep.key, version, format);
            out.push(PnpmImporterDep {
                importer: importer.to_owned(),
                declared: DeclaredDep {
                    package: dep.key.clone(),
                    requirement: specifier.to_owned(),
                },
                dev,
                resolved: LockedDep { package, version },
            });
        }
    }
    Ok(())
}

/// YAML text to a small value, read from bage's syntax tree.
///
/// bage's tree carries no field names, so a mapping pair's key and value are
/// told apart by their place around its `:` token.
mod yaml {
    use bage::parser::{Adapter, Lang, Node, ParserPort};

    use super::FORMAT;
    use crate::manifest::ManifestError;

    /// Deeper nesting than this is refused: pnpm nests five levels, and a
    /// limit keeps a hostile file from exhausting the stack.
    const MAX_DEPTH: usize = 64;

    /// One YAML value.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) enum Yaml {
        Null,
        Text(String),
        List(Vec<Yaml>),
        Map(Vec<Entry>),
    }

    /// One mapping pair, with the 1-based line of its key.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Entry {
        pub(super) key: String,
        pub(super) line: usize,
        pub(super) value: Yaml,
    }

    /// One YAML document, with the 1-based line it starts on.
    #[derive(Debug)]
    pub(super) struct Document {
        pub(super) line: usize,
        pub(super) body: Yaml,
    }

    impl Yaml {
        /// The pair under `key` when this is a mapping.
        pub(super) fn get(&self, key: &str) -> Option<&Entry> {
            match self {
                Yaml::Map(entries) => entries.iter().find(|e| e.key == key),
                _ => None,
            }
        }

        pub(super) fn as_text(&self) -> Option<&str> {
            match self {
                Yaml::Text(text) => Some(text),
                _ => None,
            }
        }
    }

    /// Every document of `src`, in order.
    pub(super) fn documents(src: &str) -> Result<Vec<Document>, ManifestError> {
        let tree = Adapter::new().parse(Lang::Yaml, src.as_bytes())?;
        if let Some(bad) = first_error(&tree.root) {
            return Err(if bad.missing {
                invalid(bad, format!("missing {}", bad.kind))
            } else if let Some(open) = unclosed(bad) {
                invalid(open, format!("`{}` is never closed", open.kind))
            } else {
                invalid(bad, "text the YAML grammar cannot read")
            });
        }
        let reader = Reader { src };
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

    fn invalid(n: &Node, detail: impl Into<String>) -> ManifestError {
        ManifestError::InvalidYaml {
            format: FORMAT,
            line: line(n),
            detail: detail.into(),
        }
    }

    fn unsupported(n: &Node, construct: &'static str) -> ManifestError {
        ManifestError::UnsupportedYaml {
            format: FORMAT,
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
    }

    impl Reader<'_> {
        fn document(&self, doc: &Node) -> Result<Document, ManifestError> {
            let mut body = None;
            for n in content(doc) {
                match n.kind.as_str() {
                    "block_node" | "flow_node" => {
                        if body.replace(n).is_some() {
                            return Err(invalid(n, "a second value in one document"));
                        }
                    }
                    "yaml_directive" | "tag_directive" | "reserved_directive" => {
                        return Err(unsupported(n, "directive"));
                    }
                    other => return Err(invalid(n, format!("unexpected {other}"))),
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
                return Err(unsupported(n, "nesting deeper than 64 levels"));
            }
            match n.kind.as_str() {
                "block_node" | "flow_node" => {
                    let mut inner = None;
                    for child in content(n) {
                        match child.kind.as_str() {
                            "anchor" => return Err(unsupported(child, "anchor")),
                            "alias" => return Err(unsupported(child, "alias")),
                            "tag" => return Err(unsupported(child, "tag")),
                            _ => {
                                if inner.replace(child).is_some() {
                                    return Err(invalid(child, "a second value in one node"));
                                }
                            }
                        }
                    }
                    match inner {
                        Some(child) => self.value(child, depth + 1),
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
                            other => return Err(invalid(pair, format!("unexpected {other}"))),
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
                            other => return Err(invalid(item, format!("unexpected {other}"))),
                        });
                    }
                    Ok(Yaml::List(items))
                }
                "block_scalar" => Err(unsupported(n, "block scalar")),
                "plain_scalar" | "single_quote_scalar" | "double_quote_scalar" => {
                    Ok(Yaml::Text(self.scalar(n)?))
                }
                "alias" => Err(unsupported(n, "alias")),
                other => Err(invalid(n, format!("unexpected {other}"))),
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
                    (false, "?") => return Err(unsupported(child, "explicit key")),
                    (false, ":") => after_colon = true,
                    (false, _) | (true, "comment") => {}
                    (true, _) => {
                        let slot = if after_colon { &mut value } else { &mut key };
                        if slot.replace(child).is_some() {
                            return Err(invalid(child, "a second key or value in one pair"));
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
                _ => Err(unsupported(n, "key that is not text")),
            }
        }

        /// The text of a scalar, unquoted and line-folded.
        fn scalar(&self, n: &Node) -> Result<String, ManifestError> {
            let raw = self
                .src
                .get(n.start_byte..n.end_byte)
                .ok_or_else(|| invalid(n, "a scalar outside the text"))?;
            let quoted = |quote: char| {
                raw.strip_prefix(quote)
                    .and_then(|r| r.strip_suffix(quote))
                    .ok_or_else(|| invalid(n, "an unclosed quoted scalar"))
            };
            match n.kind.as_str() {
                "single_quote_scalar" => Ok(fold(quoted('\'')?).replace("''", "'")),
                "double_quote_scalar" => unescape(&fold(quoted('"')?)).map_err(|e| invalid(n, e)),
                _ => Ok(fold(raw)),
            }
        }
    }

    /// YAML line folding of a flow scalar: a line break with its indent becomes
    /// one space, and an empty line becomes a line break.
    fn fold(s: &str) -> String {
        if !s.contains('\n') {
            return s.to_owned();
        }
        let mut out = String::with_capacity(s.len());
        let mut lines = s.split('\n').map(str::trim);
        if let Some(first) = lines.next() {
            out.push_str(first);
        }
        let mut space = true;
        for l in lines {
            if l.is_empty() {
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
            let docs = documents(src).unwrap();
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
            let docs = documents("---\na: 1\n---\nb: 2\n").unwrap();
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
                match documents(src) {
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
            match documents("a: 1\nb: *x\n") {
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
                match documents(src) {
                    Err(ManifestError::InvalidYaml { line, .. }) => {
                        assert_eq!(line, want, "{src:?}");
                    }
                    other => panic!("{src:?}: {other:?}"),
                }
            }
        }

        #[test]
        fn refuses_nesting_past_the_limit() {
            let src = format!("a: {}1{}\n", "[".repeat(80), "]".repeat(80));
            match documents(&src) {
                Err(ManifestError::UnsupportedYaml { line: 1, .. }) => {}
                other => panic!("{other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pretty_assertions::assert_eq;

    use super::*;

    fn pins(lock: &str) -> Vec<(String, String)> {
        PnpmManifestParser
            .parse_lock(lock)
            .unwrap()
            .into_iter()
            .map(|p| (p.package, p.version))
            .collect()
    }

    fn edges(lock: &str) -> Vec<(String, String, String, String)> {
        PnpmManifestParser
            .parse_lock_edges(lock)
            .unwrap()
            .into_iter()
            .map(|e| {
                (
                    e.from_package,
                    e.from_version,
                    e.to_package,
                    e.to_version.expect("pnpm states every child version"),
                )
            })
            .collect()
    }

    type ImporterRow = (String, String, String, bool, String, String);

    fn importers(lock: &str) -> Vec<ImporterRow> {
        PnpmManifestParser
            .parse_importers(lock)
            .unwrap()
            .into_iter()
            .map(|d| {
                (
                    d.importer,
                    d.declared.package,
                    d.declared.requirement,
                    d.dev,
                    d.resolved.package,
                    d.resolved.version,
                )
            })
            .collect()
    }

    fn s(v: &str) -> String {
        v.to_owned()
    }

    fn row(importer: &str, name: &str, spec: &str, dev: bool, pkg: &str, ver: &str) -> ImporterRow {
        (s(importer), s(name), s(spec), dev, s(pkg), s(ver))
    }

    const V9: &str = "lockfileVersion: '9.0'

settings:
  autoInstallPeers: true

importers:

  .:
    dependencies:
      '@scope/app':
        specifier: ^1.0.0
        version: 1.2.0(react@19.0.0)
      str:
        specifier: npm:string-width@^4
        version: string-width@4.2.3
    optionalDependencies:
      fsevents:
        specifier: 2.3.3
        version: 2.3.3
    devDependencies:
      lib:
        specifier: workspace:*
        version: link:../lib

  packages/lib:
    devDependencies:
      react:
        specifier: 19.0.0
        version: 19.0.0

packages:

  '@scope/app@1.2.0':
    resolution: {integrity: sha512-a}
    peerDependencies:
      react: '*'

  fsevents@2.3.3:
    resolution: {integrity: sha512-b}
    os: [darwin]

  react@19.0.0:
    resolution: {integrity: sha512-c}

  string-width@4.2.3:
    resolution: {integrity: sha512-d}

snapshots:

  '@scope/app@1.2.0(react@19.0.0)':
    dependencies:
      react: 19.0.0
      sw: string-width@4.2.3
    optionalDependencies:
      fsevents: 2.3.3

  '@scope/app@1.2.0(react@18.0.0)':
    dependencies:
      react: 19.0.0
    transitivePeerDependencies:
      - supports-color

  fsevents@2.3.3: {}

  react@19.0.0: {}

  string-width@4.2.3: {}
";

    #[test]
    fn v9_pins_come_from_package_keys() {
        assert_eq!(
            pins(V9),
            [
                (s("@scope/app"), s("1.2.0")),
                (s("fsevents"), s("2.3.3")),
                (s("react"), s("19.0.0")),
                (s("string-width"), s("4.2.3")),
            ]
        );
    }

    #[test]
    fn v9_edges_come_from_snapshots_cut_peers_resolve_aliases_and_fold_variants() {
        // Two peer variants of @scope/app both depend on react 19.0.0: one edge.
        assert_eq!(
            edges(V9),
            [
                (s("@scope/app"), s("1.2.0"), s("fsevents"), s("2.3.3")),
                (s("@scope/app"), s("1.2.0"), s("react"), s("19.0.0")),
                (s("@scope/app"), s("1.2.0"), s("string-width"), s("4.2.3")),
            ]
        );
    }

    #[test]
    fn v9_importers_give_declared_dependencies_with_prod_or_dev() {
        assert_eq!(
            importers(V9),
            [
                row(".", "@scope/app", "^1.0.0", false, "@scope/app", "1.2.0"),
                row(
                    ".",
                    "str",
                    "npm:string-width@^4",
                    false,
                    "string-width",
                    "4.2.3"
                ),
                row(".", "fsevents", "2.3.3", false, "fsevents", "2.3.3"),
                row(".", "lib", "workspace:*", true, "lib", "link:../lib"),
                row("packages/lib", "react", "19.0.0", true, "react", "19.0.0"),
            ]
        );
    }

    #[test]
    fn v9_skips_the_first_document_that_locks_pnpm_itself() {
        let tool = "---
lockfileVersion: '9.0'

importers:

  .:
    configDependencies: {}
    packageManagerDependencies:
      pnpm:
        specifier: 12.4.1
        version: 12.4.1

packages:

  pnpm@12.4.1:
    resolution: {integrity: sha512-e}

snapshots:

  pnpm@12.4.1: {}

---
";
        let lock = format!("{tool}{V9}");
        assert_eq!(pins(&lock), pins(V9));
        assert_eq!(edges(&lock), edges(V9));
        assert_eq!(importers(&lock), importers(V9));
    }

    #[test]
    fn two_documents_whose_first_is_not_pnpms_own_lock_fail_loud() {
        let lock = format!("---\nlockfileVersion: '9.0'\n---\n{V9}");
        match PnpmManifestParser.parse_lock(&lock) {
            Err(ManifestError::MalformedLock { line: 1, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn three_documents_fail_loud_naming_the_third() {
        let lock = "---\na: 1\n---\nb: 2\n---\nlockfileVersion: '9.0'\n";
        match PnpmManifestParser.parse_lock(lock) {
            Err(ManifestError::MalformedLock { line: 5, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    /// Written by pnpm's documented v6 format (slash-prefixed keys, peer
    /// suffixes in parentheses, dependencies inside `packages`); no real v6
    /// lock is in this repository to check it against.
    const V6: &str = "lockfileVersion: '6.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

importers:

  .:
    dependencies:
      '@scope/app':
        specifier: ^1.0.0
        version: 1.2.0(react@19.0.0)
      str:
        specifier: npm:string-width@^4
        version: /string-width@4.2.3
    devDependencies:
      react:
        specifier: 19.0.0
        version: 19.0.0

packages:

  /@scope/app@1.2.0(react@19.0.0):
    resolution: {integrity: sha512-a}
    peerDependencies:
      react: '*'
    dependencies:
      react: 19.0.0
      sw: /string-width@4.2.3
    dev: false

  /@scope/app@1.2.0(react@18.0.0):
    resolution: {integrity: sha512-a}
    dependencies:
      react: 19.0.0
    dev: false

  /react@19.0.0:
    resolution: {integrity: sha512-c}

  /string-width@4.2.3:
    resolution: {integrity: sha512-d}
    optionalDependencies:
      fsevents: 2.3.3

  github.com/me/tool/abc123:
    resolution: {tarball: https://codeload.github.com/me/tool/tar.gz/abc123}
    name: tool
    version: 0.1.0
";

    #[test]
    fn v6_pins_and_edges_come_from_slash_keys() {
        assert_eq!(
            pins(V6),
            [
                (s("@scope/app"), s("1.2.0")),
                (s("react"), s("19.0.0")),
                (s("string-width"), s("4.2.3")),
                (s("tool"), s("0.1.0")),
            ]
        );
        assert_eq!(
            edges(V6),
            [
                (s("@scope/app"), s("1.2.0"), s("react"), s("19.0.0")),
                (s("@scope/app"), s("1.2.0"), s("string-width"), s("4.2.3")),
                (s("string-width"), s("4.2.3"), s("fsevents"), s("2.3.3")),
            ]
        );
        assert_eq!(
            importers(V6),
            [
                row(".", "@scope/app", "^1.0.0", false, "@scope/app", "1.2.0"),
                row(
                    ".",
                    "str",
                    "npm:string-width@^4",
                    false,
                    "string-width",
                    "4.2.3"
                ),
                row(".", "react", "19.0.0", true, "react", "19.0.0"),
            ]
        );
    }

    #[test]
    fn v6_single_project_keeps_declared_dependencies_at_the_top() {
        let lock = "lockfileVersion: '6.0'

dependencies:
  react:
    specifier: ^19.0.0
    version: 19.0.0

devDependencies:
  vite:
    specifier: 8.0.0
    version: 8.0.0

packages:

  /react@19.0.0:
    resolution: {integrity: sha512-c}
    dev: false

  /vite@8.0.0:
    resolution: {integrity: sha512-v}
    dev: true
";
        assert_eq!(
            importers(lock),
            [
                row(".", "react", "^19.0.0", false, "react", "19.0.0"),
                row(".", "vite", "8.0.0", true, "vite", "8.0.0"),
            ]
        );
    }

    #[test]
    fn any_other_lock_version_is_refused_naming_it() {
        for version in ["5.4", "7.0", "9.1"] {
            let lock = format!("lockfileVersion: '{version}'\npackages: {{}}\n");
            match PnpmManifestParser.parse_lock(&lock) {
                Err(ManifestError::UnsupportedLockVersion { version: got, .. }) => {
                    assert_eq!(got, version);
                }
                other => panic!("{version}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_lock_without_a_version_fails_loud() {
        match PnpmManifestParser.parse_lock("packages: {}\n") {
            Err(ManifestError::MalformedLock { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_bad_package_key_names_its_line() {
        let lock = "lockfileVersion: '9.0'\n\npackages:\n\n  no-version:\n    resolution: {integrity: x}\n";
        match PnpmManifestParser.parse_lock(lock) {
            Err(ManifestError::MalformedLock { line: 5, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn yaml_errors_and_unread_constructs_reach_the_caller_with_their_line() {
        let broken = "lockfileVersion: '9.0'\npackages:\n  a@1.0.0: [x\n";
        match PnpmManifestParser.parse_lock(broken) {
            Err(ManifestError::InvalidYaml { line: 3, .. }) => {}
            other => panic!("{other:?}"),
        }
        let anchored = "lockfileVersion: '9.0'\npackages:\n  a@1.0.0: &p {}\n";
        assert!(matches!(
            PnpmManifestParser.parse_lock(anchored),
            Err(ManifestError::UnsupportedYaml {
                line: 3,
                construct: "anchor",
                ..
            })
        ));
    }

    #[test]
    fn the_manifest_side_reads_package_json() {
        let deps = PnpmManifestParser
            .parse_manifest(r#"{"dependencies": {"a": "^1"}, "devDependencies": {"b": "2"}}"#)
            .unwrap();
        assert_eq!(
            deps,
            [
                DeclaredDep {
                    package: s("a"),
                    requirement: s("^1"),
                },
                DeclaredDep {
                    package: s("b"),
                    requirement: s("2"),
                },
            ]
        );
    }

    /// What a plain line scan finds in a real pnpm v9 lock: the last
    /// document's package keys, snapshot dependency lines and importer
    /// dependency names. It shares no code with the reader.
    #[derive(Default)]
    struct LineScan {
        pins: BTreeSet<(String, String)>,
        edges: BTreeSet<(String, String, String, String)>,
        importer_deps: usize,
        dev_deps: usize,
    }

    fn unquote(t: &str) -> &str {
        t.trim_matches('\'')
    }

    /// `name@version` with any peer suffix: the name ends at the last `@` before
    /// the first `(`.
    fn scan_pin(key: &str) -> (String, String) {
        let bare = &key[..key.find('(').unwrap_or(key.len())];
        let at = bare.rfind('@').expect("pin key has an @");
        (s(&bare[..at]), s(&bare[at + 1..]))
    }

    fn line_scan(content: &str) -> LineScan {
        let last_doc = content.rsplit("\n---\n").next().unwrap();
        let mut scan = LineScan::default();
        let mut top = "";
        let mut owner = String::new();
        let mut block = "";
        for line in last_doc.lines() {
            let indent = line.len() - line.trim_start().len();
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            match indent {
                0 => top = text.trim_end_matches(':'),
                2 => owner = s(unquote(text.trim_end_matches(" {}").trim_end_matches(':'))),
                4 => block = text.trim_end_matches(':'),
                6 => {
                    let (name, value) = match text.strip_prefix('\'') {
                        Some(rest) => {
                            let (n, v) = rest.split_once("':").unwrap();
                            (n, v.trim())
                        }
                        None => match text.split_once(':') {
                            Some((n, v)) => (n, v.trim()),
                            None => (text, ""),
                        },
                    };
                    match (top, block) {
                        ("snapshots", "dependencies" | "optionalDependencies") => {
                            let (from, from_version) = scan_pin(&owner);
                            let value = value.split('(').next().unwrap();
                            let (to, to_version) = if value.contains('@')
                                && !value.starts_with(|c: char| c.is_ascii_digit())
                            {
                                scan_pin(value)
                            } else {
                                (s(name), s(value))
                            };
                            scan.edges.insert((from, from_version, to, to_version));
                        }
                        ("importers", "dependencies" | "optionalDependencies") => {
                            scan.importer_deps += 1;
                        }
                        ("importers", "devDependencies") => {
                            scan.importer_deps += 1;
                            scan.dev_deps += 1;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            if indent == 2 && top == "packages" {
                scan.pins.insert(scan_pin(&owner));
            }
        }
        scan
    }

    #[test]
    fn the_repositorys_real_locks_match_an_independent_line_scan() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut sizes = BTreeMap::new();
        for rel in ["app/pnpm-lock.yaml", "mobile/pnpm-lock.yaml"] {
            let content = std::fs::read_to_string(root.join(rel)).unwrap();
            let scan = line_scan(&content);
            let got_pins: BTreeSet<(String, String)> = pins(&content).into_iter().collect();
            let got_edges: BTreeSet<_> = edges(&content).into_iter().collect();
            let got_importers = PnpmManifestParser.parse_importers(&content).unwrap();
            assert!(!scan.pins.is_empty() && !scan.edges.is_empty(), "{rel}");
            assert_eq!(got_pins, scan.pins, "{rel} pins");
            assert_eq!(got_edges, scan.edges, "{rel} edges");
            assert_eq!(got_importers.len(), scan.importer_deps, "{rel} importers");
            assert_eq!(
                got_importers.iter().filter(|d| d.dev).count(),
                scan.dev_deps,
                "{rel} dev"
            );
            sizes.insert(rel, (got_pins.len(), got_edges.len(), got_importers.len()));
        }
        eprintln!("pins, edges, importer dependencies: {sizes:?}");
    }
}
