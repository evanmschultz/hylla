package concept

// link.go implements the cross-DOMAIN concept-ANALOGY linker — the §1.1.21
// killer feature: connecting concepts that are the SAME DEEP IDEA across
// DISPARATE papers/domains but carry DIFFERENT names/labels (e.g. a biology
// paper's "entanglement" and a knot-theory paper's "linking number"). The
// exact-slug-match collapse (corpus.go) only joins IDENTICALLY-named concepts;
// this linker adds LLM-JUDGED analogy edges (relation_kind "analogous-to") that
// join differently-named concepts a slug-match never could.
//
// The pure edge-minting logic is split from the LLM call: AnalogyJudge is the
// consumer-side LLM seam (§1.1.5), LinkCorpus drives candidate-pair generation +
// judging, and linkEdges is a PURE function over already-judged pairs so the
// minting/dedup logic is unit-testable over real data with no LLM.
//
// Authoritative source: SPEC §1.1.21 (analogy as killer feature), §4.3.2
// (`analogous-to` / `llm-pairwise-analogy`), §4.9 (concept-of-concept edges),
// §4.10 (cross-graph traversal).

import (
	"context"
	"fmt"

	"github.com/evanmschultz/hylla/internal/ports"
)

// RelationKindAnalogousTo is the RelationKind stamped on every analogy edge this
// linker mints. Per SPEC §4.3.2 / §4.9 it is the open-enumeration relation kind
// for "these two concepts are the SAME DEEP IDEA across disparate domains". The
// edge is SYMMETRIC in meaning; the linker mints exactly ONE directed row per
// unordered analogous pair (dedup below) and never a self-edge.
const RelationKindAnalogousTo = "analogous-to"

// AnalogyAlgoProvenance is the algorithm-provenance tag stamped on every analogy
// edge. It follows the SPEC §4.3.2 default `llm-pairwise-analogy` with an
// explicit `@v0` prompt-version segment: the edge is judged pairwise by an LLM
// (the AnalogyJudge seam), so consumers can trust-filter analogy edges by this
// provenance via §3.1.3 algo_provenance_allowlist/denylist.
const AnalogyAlgoProvenance = "llm-pairwise-analogy@v0"

// fallbackAnalogyConfidence is the AlgoConfidence stamped when a judge returns a
// positive verdict with a non-positive (zero or negative) confidence — e.g. a
// boolean judge that yields no real score. A non-zero value is required because
// ports.Edge.Validate accepts [0,1] but a 0.0 confidence on a POSITIVE analogy
// edge would understate the judge's verdict; 0.5 records "the judge said yes but
// supplied no graded score". A judge that DOES supply a real (positive, ≤1)
// confidence has it preserved verbatim.
const fallbackAnalogyConfidence = 0.5

// ConceptInfo is the minimal per-concept view the analogy linker reasons over.
// It is the corpus concept node projected down to exactly what the judge needs:
// the canonical slug (edge endpoint id), the human label + summary (analogy
// signal), and the domain (cross-domain candidate gate). The caller builds these
// from the concept.* nodes living in CorpusRef.
type ConceptInfo struct {
	// Slug is the canonical §6.9 concept slug — the SourceNodeID / TargetNodeID
	// an analogy edge points at. Must be non-empty; the linker fails loud on an
	// empty slug because an analogy edge needs two addressable endpoints.
	Slug string

	// Label is the human-readable concept name (e.g. "Entanglement"). It is the
	// primary analogy signal the judge reasons over alongside Summary.
	Label string

	// Domain is the concept's domain-hierarchy path (e.g.
	// "biology/molecular-biology" vs "math/knot-theory"). Candidate pairs are
	// generated ONLY across DIFFERENT domains — that cross-domain focus IS the
	// killer use case AND bounds the O(n²) judge cost. May be empty; two
	// empty-domain concepts are treated as the SAME (missing) domain and skipped.
	Domain string

	// Summary is the LLM-generated concept summary, an additional analogy signal
	// passed to the judge. May be empty.
	Summary string
}

// JudgedPair is one candidate concept pair after the AnalogyJudge has ruled on
// it. It is the input to the PURE linkEdges minting function: LinkCorpus produces
// these by calling the judge per cross-domain candidate pair, and linkEdges turns
// the POSITIVE ones into deduped analogous-to edges with no further LLM contact —
// which is exactly what makes the minting/dedup logic table-testable on real
// data.
type JudgedPair struct {
	// A and B are the two concepts of this candidate pair, in the order
	// LinkCorpus generated them (A before B in the slice). They always sit in
	// DIFFERENT domains (the candidate gate) and never share a slug.
	A, B ConceptInfo

	// Analogous is the judge's verdict: true when the two concepts are the same
	// deep idea across their disparate domains. Only positive pairs mint an edge.
	Analogous bool

	// Confidence is the judge's graded confidence in [0,1]. A positive verdict
	// with a non-positive confidence is stamped with fallbackAnalogyConfidence
	// (the judge said yes but supplied no score); a real positive score is kept
	// verbatim. Ignored for negative verdicts (no edge is minted).
	Confidence float64
}

// AnalogyJudge is the consumer-side LLM seam (§1.1.5) the analogy linker calls to
// rule, pairwise, whether two cross-domain concepts are the SAME DEEP IDEA. It is
// deliberately narrow — one pair in, a (verdict, confidence) out — so the pure
// edge-minting logic never touches a provider and the caller injects the
// token-free MCP-sampling backing without this package importing any LLM SDK.
type AnalogyJudge interface {
	// Judge rules on whether concepts a and b — known to be in DIFFERENT
	// domains — are analogous (the same deep idea expressed under different
	// names). It returns the verdict and a [0,1] confidence. Implementations own
	// the LLM/sampling call and honor ctx for cancellation (§1.1.17). A non-nil
	// error fails the WHOLE LinkCorpus run loudly (§1.1.20) — the linker never
	// proceeds past a judge error with a partial edge set.
	Judge(ctx context.Context, a, b ConceptInfo) (analogous bool, confidence float64, err error)
}

// LinkResult is the output of LinkCorpus: the deduped analogous-to edges minted
// from the judge's positive verdicts, plus the count of candidate pairs that were
// judged (cost transparency per the no-silent-cap decision). It is named distinct
// from the concept-extraction Result (concept.go) which carries Nodes + expresses
// edges — the analogy linker only ever mints edges, never new concept nodes.
type LinkResult struct {
	// Edges are the minted analogous-to edges, one per POSITIVE unordered pair,
	// all scoped to CorpusRef / CorpusVersion with ConfidenceTier INFERRED.
	Edges []ports.Edge

	// CandidatePairs is the number of cross-domain candidate pairs the linker
	// handed to the judge. Reported so the O(n²) judge cost is never silent — a
	// caller logs it for transparency rather than the linker imposing a hidden
	// cap.
	CandidatePairs int
}

// LinkCorpus generates the cross-DOMAIN candidate pairs from concepts, calls the
// injected AnalogyJudge on each, and mints a deduped analogous-to edge per
// positive verdict (the §1.1.21 killer feature). It fails loud on a nil judge, an
// empty concept slug, or any judge error — the linker never returns a partial
// edge set masked as success (§1.1.20).
//
// Candidate gate (the killer use case AND the O(n²) bound): a pair is a candidate
// ONLY when the two concepts sit in DIFFERENT domains and carry DIFFERENT slugs.
// Same-domain pairs are skipped (analogy is the CROSS-domain payoff), and
// identical slugs are already merged by the corpus exact-match collapse
// (corpus.go), so re-judging them would be redundant. The candidate count is
// returned (never silently capped) for cost transparency.
func LinkCorpus(ctx context.Context, concepts []ConceptInfo, judge AnalogyJudge) (LinkResult, error) {
	if judge == nil {
		return LinkResult{}, fmt.Errorf("concept: LinkCorpus: AnalogyJudge seam must be non-nil")
	}
	for i, c := range concepts {
		if c.Slug == "" {
			return LinkResult{}, fmt.Errorf("concept: LinkCorpus: concept %d has empty slug", i)
		}
	}

	var judged []JudgedPair
	candidates := 0
	for i := 0; i < len(concepts); i++ {
		for j := i + 1; j < len(concepts); j++ {
			a, b := concepts[i], concepts[j]
			// Skip same-domain pairs (analogy is the cross-domain payoff) and
			// identical slugs (already merged by the corpus exact-match collapse).
			if a.Domain == b.Domain || a.Slug == b.Slug {
				continue
			}
			candidates++
			analogous, confidence, err := judge.Judge(ctx, a, b)
			if err != nil {
				return LinkResult{}, fmt.Errorf(
					"concept: LinkCorpus: judge %q vs %q: %w", a.Slug, b.Slug, err,
				)
			}
			judged = append(judged, JudgedPair{A: a, B: b, Analogous: analogous, Confidence: confidence})
		}
	}

	return LinkResult{Edges: linkEdges(judged), CandidatePairs: candidates}, nil
}

// linkEdges is the PURE edge-minting core: it turns already-judged candidate
// pairs into deduped analogous-to edges with no LLM contact, which is exactly
// what makes the minting/dedup logic table-testable on real data. For each
// POSITIVE pair it mints ONE corpus-scoped edge (slug A → slug B) stamped
// INFERRED with AnalogyAlgoProvenance and the judge's confidence (or the fallback
// when the judge supplied no positive score).
//
// Dedup + self-edge invariants: a pair whose endpoints share a slug never mints
// an edge (no self-analogy); an unordered {A,B} pair is minted at most once even
// if it appears twice (in either order) in the input, so there is no A→B / B→A
// duplicate. Negative verdicts mint nothing.
func linkEdges(pairs []JudgedPair) []ports.Edge {
	var edges []ports.Edge
	// seen keys on the UNORDERED slug pair (sorted) so {A,B} and {B,A} collapse
	// to one edge and a re-presented pair is not minted twice.
	seen := make(map[[2]string]struct{}, len(pairs))
	for _, p := range pairs {
		if !p.Analogous {
			continue
		}
		if p.A.Slug == "" || p.B.Slug == "" || p.A.Slug == p.B.Slug {
			// No self-analogy and no edge to a missing endpoint.
			continue
		}
		key := unorderedKey(p.A.Slug, p.B.Slug)
		if _, dup := seen[key]; dup {
			continue
		}
		seen[key] = struct{}{}

		confidence := p.Confidence
		if confidence <= 0 {
			// A positive verdict with no graded score (e.g. a boolean judge):
			// record a fixed non-zero confidence so the edge is not understated.
			confidence = fallbackAnalogyConfidence
		}

		edges = append(edges, ports.Edge{
			SourceNodeID:   p.A.Slug,
			TargetNodeID:   p.B.Slug,
			RelationKind:   RelationKindAnalogousTo,
			AlgoProvenance: AnalogyAlgoProvenance,
			AlgoConfidence: confidence,
			// Both endpoints are corpus concept nodes, so the analogy edge lives
			// ENTIRELY in the reserved CorpusRef scope (same scope, no
			// cross-artifact edge needed) at the fixed CorpusVersion — matching
			// the concept nodes it links.
			ArtifactRef:    CorpusRef,
			Version:        CorpusVersion,
			ConfidenceTier: ports.INFERRED,
		})
	}
	return edges
}

// unorderedKey returns the two slugs as a sorted 2-array so an analogy pair has a
// single canonical key regardless of which slug was the source — the dedup
// mechanism that prevents an A→B / B→A duplicate.
func unorderedKey(a, b string) [2]string {
	if a <= b {
		return [2]string{a, b}
	}
	return [2]string{b, a}
}
