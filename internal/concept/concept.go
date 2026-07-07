// Package concept implements the cross-file CONCEPT-GROUP extraction engine per
// SPEC §4.2 (concept/category nodes), §6.9 (canonical concept slug), and §4.10
// (slug as cross-artifact join key).
//
// The engine consumes the already-enriched nodes of an artifact (each carrying
// an LLM-generated summary) plus a small LLM seam, identifies recurring concepts
// expressed across multiple nodes' summaries, assigns each a deterministic,
// stable-on-first-encounter canonical slug (§6.9, §1.1.18 immutability), and
// emits concept.* nodes plus edges linking each concept to the source nodes that
// express it. Because concept assignment is LLM-derived rather than structurally
// extracted, every emitted edge carries ConfidenceTier INFERRED (§6.7.8).
//
// The engine depends only on the language-agnostic port DTOs (ports.Node,
// ports.Edge, ports.ConceptNodeExt) and a pair of small consumer-side seams
// declared in this package — never on a concrete LLM provider. The token-free
// MCP-sampling backing is injected by the caller via the ConceptExtractor seam.
//
// Authoritative source: SPEC §4.2, §6.9, §4.10, §1.1.18.
package concept

import (
	"context"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// AlgoProvenance is the algorithm-provenance tag stamped on every concept node
// and concept→source edge this engine emits. It follows the §4.1.1
// "<algo-name>@<model-id>@<prompt-version>" convention; the model-id segment is
// "mcp-sampling" because the concrete backing is the token-free MCP-sampling
// extractor injected by the caller (§ drop_051 decision).
const AlgoProvenance = "concept-group-extract@mcp-sampling@v1"

// RelationKindExpresses is the RelationKind stamped on every edge linking a
// source code/doc node to the concept it expresses. The edge points
// concept → source: the concept node is the SourceNodeID and the expressing
// code/doc node is the TargetNodeID, so a graph walk from a concept fans out to
// every node that expresses it (the cross-file CONCEPT-GROUP per SPEC §4.2).
const RelationKindExpresses = "expresses"

// ExtractedConcept is one concept the LLM seam identified across an artifact's
// enriched summaries. It is the seam's per-concept output, BEFORE the engine
// assigns a canonical slug and materializes ports.Node / ports.Edge values.
//
// SourceNodeIDs lists the IDs of the enriched nodes whose summaries express this
// concept; the engine links a concept→source edge to each. Label is the
// human-readable concept name the engine slugifies per §6.9; Domain is the
// optional domain-hierarchy path (§4.2) copied onto the concept node's
// ConceptNodeExt.
type ExtractedConcept struct {
	// Label is the human-readable concept name (e.g. "Forward-Only Ingest").
	// The engine derives the canonical slug from this via §6.9 slugification.
	// Must be non-empty and must slugify to a non-empty string — the engine
	// fails loud otherwise.
	Label string

	// Domain is the optional domain-hierarchy path for this concept
	// (e.g. "storage/ingest"), copied onto ConceptNodeExt.Domain. May be empty.
	Domain string

	// SourceNodeIDs are the IDs of the enriched nodes whose summaries express
	// this concept. Each yields one concept→source edge. An empty list means
	// the concept links to no source node (still a valid concept node).
	SourceNodeIDs []string
}

// ConceptExtractor is the small, consumer-side LLM seam the engine calls to
// identify recurring concepts across an artifact's enriched node summaries. It
// is deliberately NARROWER than ports.EnrichmentPort: enrichment summarizes one
// node bottom-up, whereas concept extraction reasons across MANY summaries at
// once to surface cross-file groups. Declaring it here (consumer-side, §1.1.5)
// keeps the engine testable with a fake and lets the caller inject the
// token-free MCP-sampling backing without this package importing any provider.
type ConceptExtractor interface {
	// ExtractConcepts identifies the recurring cross-file concepts expressed by
	// the given enriched nodes. Implementations own the LLM/sampling call and
	// honor ctx for cancellation (§1.1.17). A non-nil error fails the whole
	// extraction — the engine never proceeds with a partial concept set.
	ExtractConcepts(ctx context.Context, nodes []ports.Node) ([]ExtractedConcept, error)
}

// SlugRegistry is the stable-on-first-encounter slug cache seam (§6.9, §1.1.18).
// Given a candidate canonical slug for a concept label, it returns the slug to
// USE — reusing the slug minted on first encounter so re-runs over the same
// artifact yield identical slugs even if the LLM relabels a concept. Declaring
// it as a seam lets the caller back it with a persistent store (DGraph) while
// tests inject an in-memory fake.
type SlugRegistry interface {
	// Resolve returns the canonical slug to use for the concept identified by
	// key (the §6.9-slugified label). On first encounter it records and returns
	// candidate; on a repeat it returns the previously-recorded slug, ignoring
	// candidate. The returned slug MUST be non-empty — the engine fails loud
	// otherwise per the §1.1.18 immutability + fail-loud invariant.
	Resolve(key, candidate string) string
}

// Engine extracts cross-file concept groups from an artifact's enriched nodes.
// It composes a ConceptExtractor (the LLM seam) and a SlugRegistry (the
// stable-slug cache); both are required and injected by the caller. The engine
// itself holds no provider dependency — it is a pure library, gate-tested with
// fakes.
type Engine struct {
	extractor ConceptExtractor
	registry  SlugRegistry
}

// NewEngine constructs an Engine from the required ConceptExtractor and
// SlugRegistry seams. It fails loud (returns an error, never a half-built
// engine) when either seam is nil: extraction with no LLM backing or no slug
// cache would silently produce empty or unstable output, which the §1.1.20 +
// §1.1.18 fail-loud invariants forbid.
func NewEngine(extractor ConceptExtractor, registry SlugRegistry) (*Engine, error) {
	if extractor == nil {
		return nil, fmt.Errorf("concept: NewEngine: ConceptExtractor seam must be non-nil")
	}
	if registry == nil {
		return nil, fmt.Errorf("concept: NewEngine: SlugRegistry seam must be non-nil")
	}
	return &Engine{extractor: extractor, registry: registry}, nil
}

// Result is the output of Engine.Extract: the concept.* nodes the engine
// minted plus the concept→source edges linking each concept to the code/doc
// nodes that express it. The two slices live in DIFFERENT scopes (Q2, §4.10):
// Nodes are scoped to the reserved CorpusRef so the same slug collapses across
// artifacts, while Edges stay in the per-artifact scope passed to Extract.
type Result struct {
	// Nodes are the freshly-minted concept.Concept nodes, one per distinct
	// concept the extractor returned. Each carries a populated ConceptExt with
	// the canonical slug and domain, and is scoped to CorpusRef / CorpusVersion
	// (NOT the per-artifact ref) so cross-artifact slug identity collapses to one
	// physical row via the storage adapter's idempotent upsert.
	Nodes []ports.Node

	// Edges link each concept node (SourceNodeID = the corpus concept slug) to
	// every source code/doc node it expresses (TargetNodeID), with RelationKind
	// "expresses" and ConfidenceTier INFERRED. Edges are scoped to the
	// per-artifact ref so "what concepts does this artifact express?" is a normal
	// scoped QueryEdges.
	Edges []ports.Edge
}

// Extract runs the cross-file concept-group extraction for one artifact. It
// calls the injected ConceptExtractor over enriched, builds a concept.Concept
// node per returned concept with a deterministic, registry-stabilized canonical
// slug (§6.9), and emits one "expresses" edge per source node. Concept nodes and
// edges are stamped INFERRED (§6.7.8) because the grouping is LLM-derived.
//
// Fail-loud invariants (§1.1.18 / §1.1.20 / §2.10): a concept whose Label
// slugifies to the empty string, or a SlugRegistry that returns an empty slug,
// aborts the whole extraction with an error — the engine never emits a concept
// node with an empty slug. A nil extractor/registry is impossible here because
// NewEngine rejects them at construction. The extractor's own error is wrapped
// with %w and bubbled.
func (e *Engine) Extract(ctx context.Context, ref core.ArtifactRef, enriched []ports.Node) (Result, error) {
	concepts, err := e.extractor.ExtractConcepts(ctx, enriched)
	if err != nil {
		return Result{}, fmt.Errorf("concept: Extract: extractor failed: %w", err)
	}

	var res Result
	// seenIdx maps a resolved slug to the index of its already-emitted node in
	// res.Nodes. Two ExtractedConcepts whose distinct Labels slugify (after
	// registry stabilization) to the SAME slug must NOT yield two ports.Node with
	// the same Core.ID — a downstream WriteNodes would treat that as one node and
	// silently drop one set of edges, or a strict adapter would reject the dup.
	// Instead we MERGE: the second concept's SourceNodeIDs fold into the first
	// node's edge set (deduped), keeping exactly one concept node per slug.
	seenIdx := make(map[string]int, len(concepts))
	// emittedEdge tracks (slug,srcID) pairs already materialized so a merge does
	// not append a duplicate concept→source edge when both concepts name the
	// same source node.
	emittedEdge := make(map[[2]string]struct{}, len(concepts))
	for i, c := range concepts {
		candidate := slugify(c.Label)
		if candidate == "" {
			return Result{}, fmt.Errorf(
				"concept: Extract: concept %d label %q slugified to empty string", i, c.Label,
			)
		}

		// Stable-on-first-encounter: the registry returns the slug minted on the
		// label's first encounter, so re-runs reuse it (§6.9, §1.1.18).
		slug := e.registry.Resolve(candidate, candidate)
		if slug == "" {
			return Result{}, fmt.Errorf(
				"concept: Extract: SlugRegistry returned empty slug for concept %d label %q",
				i, c.Label,
			)
		}

		// First time this slug is seen → mint the concept node. On a repeat slug
		// (distinct labels collapsing to one slug, or the registry collapsing
		// near-duplicate labels) we skip the node and only fold in the new edges.
		if _, dup := seenIdx[slug]; !dup {
			seenIdx[slug] = len(res.Nodes)
			res.Nodes = append(res.Nodes, ports.Node{
				Core: ports.NodeCore{
					ID: slug,
					// Concept NODES live in the reserved CORPUS scope, NOT the
					// per-artifact ref (Q2, §4.10): node_id = the deterministic
					// slug, so two artifacts expressing the same slug write the
					// SAME corpus row and the storage adapter's idempotent upsert
					// collapses them into ONE global concept node. CorpusVersion is
					// fixed so the repeat write is an equal-version upsert, never a
					// forward-only rewind. The "expresses" EDGES below keep ref.
					ArtifactRef: CorpusRef,
					Version:     CorpusVersion,
					Kind:        "concept.Concept",
					Summary:     c.Label,
					// Concept nodes are metadata-only: no byte-addressable region,
					// so Position/FilePath stay zero per §6.7.5.
					EnrichmentAlgoProvenance: AlgoProvenance,
				},
				ConceptExt: &ports.ConceptNodeExt{
					Slug:   slug,
					Domain: c.Domain,
				},
			})
		}

		for _, srcID := range c.SourceNodeIDs {
			key := [2]string{slug, srcID}
			if _, seen := emittedEdge[key]; seen {
				continue
			}
			emittedEdge[key] = struct{}{}
			res.Edges = append(res.Edges, ports.Edge{
				SourceNodeID:   slug,
				TargetNodeID:   srcID,
				RelationKind:   RelationKindExpresses,
				AlgoProvenance: AlgoProvenance,
				AlgoConfidence: 0.0,
				ArtifactRef:    ref,
				Version:        core.Version{Start: 0, End: core.OpenVersionEnd},
				ConfidenceTier: ports.INFERRED,
				Provenance: ports.EdgeProvenance{
					// The evidence site is the concept-grouping computation over
					// the source node's summary rather than a byte region in a
					// file; record the source node ID as the provenance anchor so
					// a later stale-flagging pass can locate the inferred link.
					SourceFile: srcID,
				},
			})
		}
	}

	return res, nil
}

// slugify produces the SPEC §6.9 canonical slug: lowercase, every run of
// non-alphanumeric bytes collapsed to a single hyphen, with leading/trailing
// hyphens trimmed. It mirrors internal/ingest.slugify (kept package-local to
// avoid importing that pipeline package). An empty or all-punctuation input
// yields "" — the engine treats that as a fail-loud condition.
func slugify(s string) string {
	var b strings.Builder
	prevHyphen := false
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case c >= 'A' && c <= 'Z':
			b.WriteByte(c + ('a' - 'A'))
			prevHyphen = false
		case (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9'):
			b.WriteByte(c)
			prevHyphen = false
		default:
			if !prevHyphen && b.Len() > 0 {
				b.WriteByte('-')
				prevHyphen = true
			}
		}
	}
	return strings.TrimRight(b.String(), "-")
}
