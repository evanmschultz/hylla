//! Hierarchical `NodeId` construction (SPEC §6.9).
//!
//! Node IDs are built as
//! `<artifact_id>@<branch>/<file-path>/<section-slug-chain>/<paragraph-index>`
//! — e.g. `github.com/me/foo@main/README.md/installation/quick-start/0`. This
//! module supplies the newtype + an order-preserving builder so every
//! producer (code builder, doc builder, GDD re-ingest) composes IDs the same
//! way instead of hand-formatting strings.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::artifact::ArtifactRef;

/// One column's manual-order key, with separators escaped before ID construction.
#[must_use]
pub fn work_order_key(column: &str) -> String {
    format!("column-{}", column.replace('%', "%25").replace('/', "%2F"))
}

/// A stable, hierarchical identifier for a node in the graph.
///
/// Newtype over `SmolStr` (most node IDs are short and this is the hot type
/// for map keys / comparisons across the whole graph) rather than a bare
/// `String`, matching the workspace's identity-key conventions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(SmolStr);

impl NodeId {
    /// Borrows the underlying string form of the ID.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The `_N` piece of a unit too large to embed whole (DL-320).
    ///
    /// Suffixes the LAST segment rather than adding one: a piece is the same
    /// logical unit, not a child of it, so a consumer splitting on `/` still
    /// reads the same containment chain. Deterministic in `ordinal` alone, so
    /// re-ingesting unchanged bytes re-derives the identical id.
    #[must_use]
    pub fn piece(&self, ordinal: u32) -> Self {
        Self(SmolStr::from(format!("{}_{ordinal}", self.0)))
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Builds a hierarchical [`NodeId`] one path segment at a time.
///
/// The builder only concatenates segments in call order with `/`; it does
/// not itself derive slugs (see [`crate::slug::derive_slug`]) or decide what
/// the segments should be — that policy belongs to the code/doc builders in
/// `hylla-ingest`, which is why this type stays in the pure-data crate.
pub struct NodeIdBuilder {
    prefix: String,
    segments: Vec<String>,
}

impl NodeIdBuilder {
    /// Starts a builder rooted at `<artifact_id>@<branch>`.
    pub fn new(artifact: &ArtifactRef) -> Self {
        Self {
            prefix: artifact.to_string(),
            segments: Vec::new(),
        }
    }

    /// Appends a raw path segment (e.g. a file path or a pre-derived slug).
    ///
    /// Takes `impl Into<String>` rather than requiring callers to derive a
    /// slug first: file-path segments are used verbatim (they are already
    /// the canonical disambiguator for cross-file collisions per §6.9).
    pub fn segment(mut self, segment: impl Into<String>) -> Self {
        self.segments.push(segment.into());
        self
    }

    /// Consumes the builder, producing the final [`NodeId`].
    pub fn build(self) -> NodeId {
        let mut out = self.prefix;
        for segment in &self.segments {
            out.push('/');
            out.push_str(segment);
        }
        NodeId(SmolStr::from(out))
    }
}

/// The escape character of a name segment, and the two sequences it starts.
const ESCAPE: char = '%';
const ESCAPED_ESCAPE: &str = "%25";
const ESCAPED_SLASH: &str = "%2F";

/// A declared NAME as one id segment: `/` becomes `%2F` and `%` becomes `%25`.
///
/// `/` is the segment separator, so a name holding one (`operator/`,
/// `['a/b']`, `"pkg/sub"`) would otherwise split into segments that are not
/// names, and a reader splitting on `/` would see a parent that does not
/// exist. Percent-encoding is used because it is reversible
/// ([`unescape_name_segment`]) and leaves every other character as written;
/// the escape character is escaped too, or `a%2Fb` and `a/b` would collide.
///
/// Only a name goes through this. A file path is a chain of segments by
/// design and enters an id verbatim.
pub fn escape_name_segment(name: &str) -> Cow<'_, str> {
    if !name.contains(['/', ESCAPE]) {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        match c {
            '/' => out.push_str(ESCAPED_SLASH),
            ESCAPE => out.push_str(ESCAPED_ESCAPE),
            other => out.push(other),
        }
    }
    Cow::Owned(out)
}

/// The name [`escape_name_segment`] wrote as `segment`, or `None` when
/// `segment` is not something it can write: a raw `/`, or a `%` that does not
/// start `%2F` or `%25`.
pub fn unescape_name_segment(segment: &str) -> Option<String> {
    let mut out = String::with_capacity(segment.len());
    let mut rest = segment;
    while let Some(at) = rest.find(['/', ESCAPE]) {
        let (head, tail) = rest.split_at(at);
        out.push_str(head);
        if let Some(after) = tail.strip_prefix(ESCAPED_SLASH) {
            out.push('/');
            rest = after;
        } else {
            rest = tail.strip_prefix(ESCAPED_ESCAPE)?;
            out.push(ESCAPE);
        }
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Names that hold the separator, the escape or neither, as code names
    /// can, plus the escape's own edge cases.
    const NAMES: &[&str] = &[
        "foo",
        "operator/",
        "operator/=",
        "Frac::operator/",
        "operator%",
        "Box<4 / 2>",
        "'/'",
        "'//'",
        "['a/b']",
        "\"pkg/sub\"",
        "BlobRef",
        "<BlobRef as Validate>",
        "Wrapper<T>",
        "<Wrapper<T> as fmt::Display>",
        "a%2Fb",
        "%",
        "%%2F/",
        "/",
        "",
    ];

    #[test]
    fn an_escaped_name_holds_no_separator_and_round_trips() {
        for name in NAMES {
            let segment = escape_name_segment(name);
            assert!(!segment.contains('/'), "{name:?} -> {segment:?}");
            assert_eq!(
                unescape_name_segment(&segment).as_deref(),
                Some(*name),
                "{name:?} -> {segment:?}"
            );
        }
    }

    #[test]
    fn distinct_names_never_share_a_segment() {
        let segments: std::collections::HashSet<_> =
            NAMES.iter().map(|n| escape_name_segment(n)).collect();
        assert_eq!(segments.len(), NAMES.len());
    }

    #[test]
    fn a_plain_name_is_its_own_segment() {
        assert!(matches!(
            escape_name_segment("parse_file"),
            Cow::Borrowed(_)
        ));
        assert_eq!(escape_name_segment("operator/"), "operator%2F");
        assert_eq!(escape_name_segment("a%2Fb"), "a%252Fb");
    }

    #[test]
    fn a_name_segment_under_a_file_path_is_one_segment_of_the_id() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact)
            .segment("src/shapes.ts")
            .segment(escape_name_segment("Box"))
            .segment(escape_name_segment("['a/b']"))
            .build();
        assert_eq!(
            id.as_str(),
            "github.com/me/foo@main/src/shapes.ts/Box/['a%2Fb']"
        );
        let last = id.as_str().rsplit('/').next().unwrap();
        assert_eq!(unescape_name_segment(last).as_deref(), Some("['a/b']"));
    }

    /// A trait impl's name (`<Type as Trait>`) holds `<`, `>` and spaces but no
    /// separator, so it is one segment written as-is, distinct from the
    /// inherent impl of the same type.
    #[test]
    fn a_trait_impl_name_is_one_verbatim_segment_distinct_from_its_inherent_impl() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let under_file = |name: &str| {
            NodeIdBuilder::new(&artifact)
                .segment("src/blob.rs")
                .segment(escape_name_segment(name))
                .build()
        };
        let inherent = under_file("BlobRef");
        let trait_impl = under_file("<BlobRef as Validate>");
        assert_eq!(
            trait_impl.as_str(),
            "github.com/me/foo@main/src/blob.rs/<BlobRef as Validate>"
        );
        assert_ne!(inherent, trait_impl);
        let last = trait_impl.as_str().rsplit('/').next().unwrap();
        assert_eq!(
            unescape_name_segment(last).as_deref(),
            Some("<BlobRef as Validate>")
        );
    }

    #[test]
    fn a_segment_the_escape_cannot_write_is_refused() {
        for segment in ["a/b", "%", "%2f", "%2", "a%41"] {
            assert_eq!(unescape_name_segment(segment), None, "{segment:?}");
        }
    }

    #[test]
    fn builds_the_spec_example_id() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact)
            .segment("README.md")
            .segment("installation")
            .segment("quick-start")
            .segment("0")
            .build();
        assert_eq!(
            id.as_str(),
            "github.com/me/foo@main/README.md/installation/quick-start/0"
        );
    }

    #[test]
    fn builder_with_no_segments_is_just_the_artifact_prefix() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).build();
        assert_eq!(id.as_str(), "github.com/me/foo@main");
    }

    #[test]
    fn display_matches_as_str() {
        let artifact = ArtifactRef::new("a", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("x").build();
        assert_eq!(id.to_string(), id.as_str());
    }

    #[test]
    fn piece_suffixes_the_last_segment_and_is_deterministic() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact)
            .segment("lib.rs")
            .segment("big_fn")
            .build();
        assert_eq!(
            id.piece(0).as_str(),
            "github.com/me/foo@main/lib.rs/big_fn_0"
        );
        assert_eq!(
            id.piece(1).as_str(),
            "github.com/me/foo@main/lib.rs/big_fn_1"
        );
        assert_eq!(id.piece(1), id.piece(1), "same ordinal, same id");
        assert_ne!(id.piece(0), id.piece(1));
        assert_ne!(id.piece(0), id, "a piece is never the original");
    }

    #[test]
    fn distinct_segment_chains_produce_distinct_ids() {
        let artifact = ArtifactRef::new("a", "main").unwrap();
        let id1 = NodeIdBuilder::new(&artifact).segment("overview").build();
        let id2 = NodeIdBuilder::new(&artifact).segment("overview-2").build();
        assert_ne!(id1, id2);
    }
}
