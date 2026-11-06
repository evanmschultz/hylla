//! `SearchQuery` / `SearchHit` — the shapes behind the storage-level `search`
//! capability (SPEC §5.9 "beating Grep on library-name lookups").
//!
//! Two SPEC-driven corrections vs the Go MVP's search surface
//! (`SPEC.md` §3.2.7): the Go MVP had a schema asymmetry where the hybrid `hylla.search`
//! took a singular `field` while `hylla.search.keyword` took plural
//! `fields` — this type unifies on plural `fields` everywhere. Second, SPEC
//! §5.9 calls out an **imports facet**: "find imports of `glamour`" must hit
//! a dedicated import-site filter, not fall back to arbitrary content
//! matching, so `imports` is a first-class field rather than folded into
//! free-text `query`.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::cursor::Cursor;
use crate::ids::NodeId;
use crate::query::SnapshotPredicate;
use crate::scope::Scope;
use crate::veracity::Veracity;

/// A search request against the storage `search` capability.
///
/// `fields` names which indexed fields to match `query` against (e.g.
/// `name`, `body`) — plural per the SPEC §3.2.7 schema-unification ruling.
/// `imports` is the dedicated import-site facet (SPEC §5.9); `language`
/// narrows to one ingested language's hits (SPEC §6.4: hits carry a
/// `language` field, and per-language filtering is a documented consumer
/// option); `kind` is a **strict filter** (WHERE-clause exact-match, never a
/// ranking boost) on the matched node's structural kind — a verified bake-off
/// run showed `kind:"code.struct_item"` returning mixed kinds at identical
/// keyword scores, because the prior kind-as-boost behavior only ever
/// reordered results, never excluded a mismatched kind. All three are
/// `Option` rather than folded into `query` text so a caller can express
/// "imports of glamour, Go only, kind X" without depending on tokenizer
/// heuristics to infer facets from free text.
///
/// `after` resumes a previously-truncated [`crate::Page`] (SPEC §1.1.22 NO
/// SILENT CAPS: a page reported truncated must actually be walkable) — it
/// carries whatever opaque [`Cursor`] the adapter's own `search` previously
/// returned as `next_cursor`, and only that adapter's `search` may interpret
/// it, mirroring every other `*_page` continuation in this crate.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Free-text query string.
    pub query: String,
    /// Which indexed fields to match `query` against; empty means the
    /// storage adapter's default field set.
    pub fields: Vec<SmolStr>,
    /// Import-site facet filter (e.g. an imported package/module name).
    pub imports: Option<SmolStr>,
    /// Restrict to one ingested language.
    pub language: Option<SmolStr>,
    /// Strict structural-kind filter (exact match, e.g. `code.struct_item`);
    /// `None` means every kind is a candidate.
    pub kind: Option<SmolStr>,
    /// Strict filter to any of these structural kinds, applied as `kind` is;
    /// empty means every kind is a candidate. A caller whose text lives in a
    /// few kinds sets it, so rows of other kinds that share a stored word
    /// never reach it or its counts. With `kind` also set, a hit must pass
    /// both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<SmolStr>,
    /// Restrict to one scope, or `None` for no scope filter.
    pub scope: Option<Scope>,
    /// Temporal comparator over the SNAPSHOT axis (time-travel), or `None` for
    /// HEAD — mirrors [`crate::NodeQuery::snapshot`].
    ///
    /// `None` = HEAD (the open window) **FOR NOW**: every existing caller keeps
    /// compiling with default-`None` HEAD semantics. This is deliberately NOT
    /// the final contract — unit B3 makes the snapshot MANDATORY at the MCP
    /// layer, where a `version`/git-hash range RESOLVES to a
    /// [`SnapshotPredicate`] (SPEC §3.1.2, F12: storage stays snapshot-domain)
    /// and an absent/unresolvable pin is a fail-loud error, never a silent HEAD
    /// default. Storage honors `Some(pred)` with the SAME comparator + working-
    /// band exclusion the node/edge reads use; `None` selects the open window.
    pub snapshot: Option<SnapshotPredicate>,
    /// Resume a previously-truncated page from this cursor, or `None` for
    /// the first page.
    pub after: Option<Cursor>,
    /// Rows per page, or `None` for the adapter's own default. A caller that
    /// drains every page sets it high: each page re-runs the whole match, so
    /// small pages make a full drain quadratic in the number of matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_rows: Option<std::num::NonZeroU32>,
}

/// One search result.
///
/// Carries `language` on every hit (SPEC §6.4: cross-language searches
/// return matches from every ingested language adapter, and callers narrow
/// by language at their option) and a `score` so a caller can rank/cut a
/// hybrid (keyword + vector) result set without re-deriving relevance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    /// The matched node.
    pub id: NodeId,
    /// Structural kind of the matched node (e.g. `code.Function`).
    pub kind: SmolStr,
    /// Human-readable display name.
    pub name: SmolStr,
    /// Ingested language of the matched node, if applicable (e.g. doc/PDF
    /// content has no language).
    pub language: Option<SmolStr>,
    /// Relevance score; adapter-defined scale, higher is more relevant.
    pub score: f32,
    /// Durable external-fact weight of the matched node, `None` = no fact
    /// asserted. Keyword and vector paths project it straight from the node
    /// row so the rank blend never per-hit-fetches the node to read it; the
    /// imports facet does not read it and leaves `None`.
    /// `#[serde(default)]` keeps pre-veracity hit JSON deserializing to `None`.
    ///
    /// A [`Veracity`] and not an `f32`, because the rank blend's range
    /// guarantee is a statement about THIS number and a projection reaches the
    /// ranker without passing the node write boundary that checks the other
    /// one. Decoding is a constructor too, and it checks.
    #[serde(default)]
    pub veracity: Option<Veracity>,
    /// Which stored vector produced this hit, `None` on a non-vector path. A
    /// node holding several facets is reported once, at its nearest one, so a
    /// caller can tell a content match from a summary match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_facet: Option<EmbeddingFacet>,
    /// Vector hits state how they were found: `Some(true)` = the declared
    /// approximate index, whose result set may omit true nearest neighbours and
    /// is never complete; `Some(false)` = exact scan. `None` on a non-vector
    /// path. Per hit, so a merged or re-ranked list cannot lose the statement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approximate: Option<bool>,
    /// Which rank TIER this hit sits in. Keyword ranking sets it; every other
    /// path leaves [`MatchTier::Blended`]. Per hit, for the same reason
    /// `approximate` is: a merged or re-ranked list must not lose it.
    #[serde(default, skip_serializing_if = "MatchTier::is_blended")]
    pub match_tier: MatchTier,
    /// `Some(true)` = the exploration stage placed this hit here; it is served
    /// because the ranker is exploring, not because it scored. A caller that
    /// cannot tell the two apart is being silently capped in the other
    /// direction — a result present for a reason it cannot detect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explored: Option<bool>,
}

/// Whether a hit's `name` IS what the caller named, as a rank TIER sitting
/// ABOVE the blended score rather than inside it.
///
/// A name the caller literally wrote is a different KIND of answer from a
/// relevance number, and the adapter's relevance has no ceiling — it rises with
/// the term's rarity and the corpus can always hold a rarer one. So no additive
/// bonus can mean "ranks above" without a constant that some legitimate score
/// eventually beats.
///
/// Ordered least-to-most specific, so `Ord` IS the tier order.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum MatchTier {
    /// Ranked by the weighted blend alone.
    #[default]
    Blended,
    /// `name` is the identifier a qualified query named (`Foo` in `pkg.Foo`).
    QualifiedSegment,
    /// `name` is the whole query text.
    ExactQuery,
}

impl MatchTier {
    /// Rank of this tier, `0` for [`MatchTier::Blended`] — the multiplicand the
    /// veracity gate scales so a retracted hit cannot ride a tier past a clean
    /// one (the same reason the gate covers the exploration bonus).
    #[must_use]
    pub fn rank(self) -> u8 {
        self as u8
    }

    /// `true` for the default tier — the `skip_serializing_if` predicate, so a
    /// hit that matched no name serializes exactly as it did before this field.
    #[must_use]
    pub fn is_blended(&self) -> bool {
        matches!(self, MatchTier::Blended)
    }
}

/// How a vector search chooses its neighbours.
///
/// Absent declaration = [`VectorSearchMode::Exact`] (DL-345 item 6): exact is
/// never silently traded for speed. Approximate is reachable only by
/// declaration and carries its own parameter, never a compiled one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode")]
pub enum VectorSearchMode {
    /// Every open row in scope is scored; the true top `k`.
    #[default]
    Exact,
    /// ANN index lookup; recall below 1, results say so.
    Approximate {
        /// Index rows requested before HEAD/scope filtering. Rows filtered
        /// out still spend this budget, so the answer may hold fewer than `k`.
        candidates: std::num::NonZeroU32,
    },
}

impl VectorSearchMode {
    /// Whether hits from this mode must be reported approximate.
    #[must_use]
    pub const fn is_approximate(self) -> bool {
        matches!(self, Self::Approximate { .. })
    }
}

/// Parameters the approximate (DiskANN) index is BUILT with.
///
/// Each one moves recall, size or both, and the index fixes them at creation:
/// a query cannot widen `search_l` later. So every one is declared, none has a
/// value here, and a store built under other values is rebuilt rather than
/// served. The index engine parses its integer parameters as a signed 32-bit
/// `int`, hence the `i32::MAX` ceiling; an `alpha` of `0` is the engine's own
/// "unset" sentinel and would silently select its compiled default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnnIndexParams {
    search_l: std::num::NonZeroU32,
    insert_l: std::num::NonZeroU32,
    max_neighbors: std::num::NonZeroU32,
    alpha: f64,
    compress_neighbors: NeighborCompression,
}

/// Which [`AnnIndexParams`] field a declaration broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AnnIndexParamError {
    /// An integer parameter above the index engine's signed 32-bit ceiling.
    #[error("vector index parameter {param} exceeds {max}")]
    AboveEngineCeiling {
        /// Parameter name as the index DDL spells it.
        param: &'static str,
        /// The largest value the engine accepts.
        max: u32,
    },
    /// `alpha` not finite, or not strictly positive.
    #[error("vector index parameter alpha must be finite and > 0")]
    AlphaNotPositive,
}

impl AnnIndexParams {
    /// Largest integer parameter the index engine parses.
    pub const ENGINE_INT_MAX: u32 = i32::MAX as u32;

    /// Validates a declaration.
    ///
    /// # Errors
    /// [`AnnIndexParamError::AboveEngineCeiling`] naming the first integer
    /// above [`Self::ENGINE_INT_MAX`]; [`AnnIndexParamError::AlphaNotPositive`].
    pub fn new(
        search_l: std::num::NonZeroU32,
        insert_l: std::num::NonZeroU32,
        max_neighbors: std::num::NonZeroU32,
        alpha: f64,
        compress_neighbors: NeighborCompression,
    ) -> Result<Self, AnnIndexParamError> {
        for (param, value) in [
            ("search_l", search_l),
            ("insert_l", insert_l),
            ("max_neighbors", max_neighbors),
        ] {
            if value.get() > Self::ENGINE_INT_MAX {
                return Err(AnnIndexParamError::AboveEngineCeiling {
                    param,
                    max: Self::ENGINE_INT_MAX,
                });
            }
        }
        if !(alpha.is_finite() && alpha > 0.0) {
            return Err(AnnIndexParamError::AlphaNotPositive);
        }
        Ok(Self {
            search_l,
            insert_l,
            max_neighbors,
            alpha,
            compress_neighbors,
        })
    }

    /// Candidate list size a search visits.
    #[must_use]
    pub const fn search_l(&self) -> std::num::NonZeroU32 {
        self.search_l
    }

    /// Candidate list size an insert visits while linking a new vector.
    #[must_use]
    pub const fn insert_l(&self) -> std::num::NonZeroU32 {
        self.insert_l
    }

    /// Out-degree cap of every graph node.
    #[must_use]
    pub const fn max_neighbors(&self) -> std::num::NonZeroU32 {
        self.max_neighbors
    }

    /// Pruning factor applied when a node's neighbour list overflows.
    #[must_use]
    pub const fn alpha(&self) -> f64 {
        self.alpha
    }

    /// Storage type of the neighbour vectors each node carries.
    #[must_use]
    pub const fn compress_neighbors(&self) -> NeighborCompression {
        self.compress_neighbors
    }
}

/// Storage type of the neighbour copies inside the ANN index. Smaller types
/// shrink the index and coarsen the distances the graph walk compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NeighborCompression {
    /// Full 32-bit floats.
    Float32,
    /// IEEE half precision.
    Float16,
    /// bfloat16.
    Floatb16,
    /// 8-bit quantized.
    Float8,
    /// One bit per dimension; cosine metric only.
    Float1bit,
}

impl NeighborCompression {
    /// Every variant, in declaration order.
    pub const ALL: [Self; 5] = [
        Self::Float32,
        Self::Float16,
        Self::Floatb16,
        Self::Float8,
        Self::Float1bit,
    ];

    /// The index engine's spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Float32 => "float32",
            Self::Float16 => "float16",
            Self::Floatb16 => "floatb16",
            Self::Float8 => "float8",
            Self::Float1bit => "float1bit",
        }
    }

    /// Exact inverse of [`Self::as_str`]; anything else is `None`.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value)
    }
}

/// What a stored node vector was embedded from.
///
/// A function-level unit holds both, a container only a summary, so one node
/// carries up to one open vector PER facet and each facet keeps its own window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingFacet {
    /// The node's own content bytes.
    Content,
    /// The node's accepted enrichment summary.
    Summary,
}

impl EmbeddingFacet {
    /// Every facet, in storage order.
    pub const ALL: [Self; 2] = [Self::Content, Self::Summary];

    /// The persisted spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Summary => "summary",
        }
    }

    /// Parses the persisted spelling; `None` for anything else, so a corrupt
    /// row is surfaced by the caller rather than coerced.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|facet| facet.as_str() == raw)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;

    #[test]
    fn default_search_query_has_no_facets() {
        let q = SearchQuery::default();
        assert!(q.fields.is_empty());
        assert_eq!(q.imports, None);
        assert_eq!(q.language, None);
        assert_eq!(q.kind, None);
        assert!(q.kinds.is_empty());
        assert_eq!(q.snapshot, None);
        assert_eq!(q.after, None);
    }

    #[test]
    fn search_query_carries_plural_fields_and_facets() {
        let q = SearchQuery {
            query: "glamour".to_string(),
            fields: vec![SmolStr::from("name"), SmolStr::from("body")],
            imports: Some(SmolStr::from("github.com/charmbracelet/glamour")),
            language: Some(SmolStr::from("go")),
            kind: Some(SmolStr::from("code.struct_item")),
            kinds: Vec::new(),
            scope: None,
            snapshot: None,
            after: None,
            page_rows: None,
        };
        assert_eq!(q.fields.len(), 2);
        assert_eq!(
            q.imports.as_deref(),
            Some("github.com/charmbracelet/glamour")
        );
        assert_eq!(q.language.as_deref(), Some("go"));
        assert_eq!(q.kind.as_deref(), Some("code.struct_item"));
    }

    #[test]
    fn search_query_serde_round_trips() {
        let q = SearchQuery {
            query: "HandleRequest".to_string(),
            fields: vec![SmolStr::from("name")],
            imports: None,
            language: Some(SmolStr::from("rust")),
            kind: Some(SmolStr::from("code.struct_item")),
            kinds: vec![SmolStr::from("work.card"), SmolStr::from("work.comment")],
            scope: None,
            snapshot: None,
            after: None,
            page_rows: std::num::NonZeroU32::new(4096),
        };
        let json = serde_json::to_string(&q).unwrap();
        let back: SearchQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q);
    }

    #[test]
    fn search_query_after_cursor_round_trips_through_serde() {
        let q = SearchQuery {
            query: "distinctivesearchtarget".to_string(),
            fields: Vec::new(),
            imports: None,
            language: None,
            kind: None,
            kinds: Vec::new(),
            scope: None,
            snapshot: None,
            after: Some(crate::Cursor::new("search-offset:20")),
            page_rows: None,
        };
        let json = serde_json::to_string(&q).unwrap();
        let back: SearchQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q);
        assert_eq!(back.after.unwrap().as_str(), "search-offset:20");
    }

    #[test]
    fn search_query_carries_and_round_trips_a_snapshot_predicate() {
        // The snapshot dimension is a first-class facet (unit G14-B1): a pin
        // must survive serde intact so the MCP layer (B3) can resolve a
        // version/git range to it and pass it through unchanged.
        use crate::Snapshot;
        let q = SearchQuery {
            query: "pinnedtarget".to_string(),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(7))),
            ..Default::default()
        };
        assert_eq!(q.snapshot, Some(SnapshotPredicate::At(Snapshot::new(7))));
        let json = serde_json::to_string(&q).unwrap();
        let back: SearchQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q);
    }

    #[test]
    fn search_hit_carries_language_and_score() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("f").build();
        let hit = SearchHit {
            id: id.clone(),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from("HandleRequest"),
            language: Some(SmolStr::from("go")),
            score: 0.87,
            veracity: Some(Veracity::new(0.5).unwrap()),
            matched_facet: None,
            approximate: None,
            match_tier: MatchTier::Blended,
            explored: None,
        };
        assert_eq!(hit.id, id);
        assert_eq!(hit.language.as_deref(), Some("go"));
        assert!(hit.score > 0.0);
        assert_eq!(hit.veracity.map(Veracity::get), Some(0.5));
    }

    /// A non-vector hit keeps its wire shape; a vector hit names its facet,
    /// and the persisted spelling round-trips.
    #[test]
    fn matched_facet_is_omitted_when_absent_and_named_when_present() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let mut hit = SearchHit {
            id: NodeIdBuilder::new(&artifact).segment("f").build(),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from("f"),
            language: None,
            score: 1.0,
            veracity: None,
            matched_facet: None,
            approximate: None,
            match_tier: MatchTier::Blended,
            explored: None,
        };
        let plain = serde_json::to_value(&hit).unwrap();
        assert!(plain.get("matched_facet").is_none());
        assert!(
            plain.get("match_tier").is_none() && plain.get("explored").is_none(),
            "an ordinary hit keeps the wire shape it had before the pipeline"
        );
        let mut explored = hit.clone();
        explored.explored = Some(true);
        explored.match_tier = MatchTier::ExactQuery;
        let wire = serde_json::to_value(&explored).unwrap();
        assert_eq!(wire["explored"], true);
        assert_eq!(wire["match_tier"], "exact_query");
        assert_eq!(serde_json::from_value::<SearchHit>(wire).unwrap(), explored);
        hit.matched_facet = Some(EmbeddingFacet::Summary);
        let faceted = serde_json::to_value(&hit).unwrap();
        assert_eq!(faceted["matched_facet"], "summary");
        assert_eq!(serde_json::from_value::<SearchHit>(faceted).unwrap(), hit);
        for facet in EmbeddingFacet::ALL {
            assert_eq!(EmbeddingFacet::parse(facet.as_str()), Some(facet));
            assert_eq!(
                serde_json::to_value(facet).unwrap(),
                serde_json::Value::from(facet.as_str())
            );
        }
        assert_eq!(EmbeddingFacet::parse("Content"), None);
    }

    #[test]
    fn vector_search_mode_is_exact_unless_declared_approximate() {
        assert_eq!(VectorSearchMode::default(), VectorSearchMode::Exact);
        assert!(!VectorSearchMode::default().is_approximate());
        let declared = VectorSearchMode::Approximate {
            candidates: std::num::NonZeroU32::new(64).unwrap(),
        };
        assert!(declared.is_approximate());
        let json = serde_json::to_value(declared).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"mode": "approximate", "candidates": 64})
        );
        assert_eq!(
            serde_json::from_value::<VectorSearchMode>(json).unwrap(),
            declared
        );
    }

    #[test]
    fn ann_index_params_refuse_what_the_engine_would_misread() {
        let n = |v: u32| std::num::NonZeroU32::new(v).unwrap();
        let ok = AnnIndexParams::new(n(200), n(70), n(64), 1.2, NeighborCompression::Float8)
            .expect("valid");
        assert_eq!(ok.search_l(), n(200));
        assert_eq!(ok.compress_neighbors(), NeighborCompression::Float8);
        let ceiling = AnnIndexParams::ENGINE_INT_MAX;
        assert_eq!(
            AnnIndexParams::new(
                n(200),
                n(ceiling + 1),
                n(64),
                1.2,
                NeighborCompression::Float8
            ),
            Err(AnnIndexParamError::AboveEngineCeiling {
                param: "insert_l",
                max: ceiling
            })
        );
        assert!(
            AnnIndexParams::new(
                n(ceiling),
                n(ceiling),
                n(ceiling),
                1.2,
                NeighborCompression::Float8
            )
            .is_ok()
        );
        for alpha in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                AnnIndexParams::new(n(1), n(1), n(1), alpha, NeighborCompression::Float8),
                Err(AnnIndexParamError::AlphaNotPositive),
                "{alpha}"
            );
        }
        for c in NeighborCompression::ALL {
            assert_eq!(NeighborCompression::parse(c.as_str()), Some(c));
        }
        assert_eq!(NeighborCompression::parse("Float8"), None);
    }
}
