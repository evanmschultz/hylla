//go:build integration

// Package dgraph_test — concept_corpus_integration_test.go is the killer-feature
// FOUNDATION proof for Q2 (SPEC §4.10 slug-as-join-key, §1.1.18): a concept that
// appears across MULTIPLE artifacts resolves to ONE physical "global" concept
// node, so disparate sources can be JOINED on a shared concept.
//
// The mechanism under test is the corpus-scope idempotent write: concept.* NODES
// are written to the single reserved concept.CorpusRef scope with node_id = the
// deterministic §6.9 slug, so the storage adapter's WriteNode upsert — keyed on
// (artifact_id, branch, node_id) — COLLAPSES two artifacts' same-slug writes into
// ONE row. The "expresses" EDGES stay in each artifact's OWN scope, so the
// cross-artifact join is the slug-set intersection of each artifact's expressed
// concepts.
//
// CROSS-ARTIFACT VERSION WRINKLE (the load-bearing case this test catches): the
// two artifacts' SOURCE nodes are written at DIFFERENT versions (A at 5, B at 1).
// If the corpus concept node carried the per-ingest version, the second
// (lower-version) write would be REJECTED by enforceForwardOnly as a rewind and
// the collapse would silently fail. Writing both corpus concept rows at the fixed
// concept.CorpusVersion makes the repeat write an equal-version idempotent upsert,
// not a rewind — this test proves it.
//
// Build tag `integration` keeps this file out of `mage check`; it runs only under
// `mage integration` against the shared DGraph container TestMain starts.
//
// Authoritative source: SPEC §4.10 (slug join), §1.1.18 (immutability), §3.1.13
// (forward-only ingest); Q2 cross-artifact concept identity.
package dgraph_test

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// corpusConceptNode builds the metadata-only concept.Concept node the
// internal/concept Engine mints: scoped to concept.CorpusRef / concept.CorpusVersion
// (NOT the per-artifact ref) with node_id = the slug, so two artifacts expressing
// the same slug write the SAME corpus row. Mirrors the Engine's node shape:
// ConceptExt populated, no Position/FilePath (metadata-only per §6.7.5).
func corpusConceptNode(slug, domain string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:                       slug,
			ArtifactRef:              concept.CorpusRef,
			Version:                  concept.CorpusVersion,
			Kind:                     "concept.Concept",
			Summary:                  slug,
			EnrichmentAlgoProvenance: concept.AlgoProvenance,
		},
		ConceptExt: &ports.ConceptNodeExt{Slug: slug, Domain: domain},
	}
}

// expressesEdge builds the concept→source "expresses" edge in the PER-ARTIFACT
// scope: SourceNodeID = the corpus concept slug, TargetNodeID = the artifact's
// source node. versionStart is the artifact's ingest version so the two artifacts
// can ingest at different versions (the cross-artifact wrinkle).
func expressesEdge(ref core.ArtifactRef, slug, srcID string, versionStart int64) ports.Edge {
	return ports.Edge{
		SourceNodeID:   slug,
		TargetNodeID:   srcID,
		RelationKind:   concept.RelationKindExpresses,
		AlgoProvenance: concept.AlgoProvenance,
		AlgoConfidence: 0.0,
		ArtifactRef:    ref,
		Version:        core.Version{Start: versionStart, End: core.OpenVersionEnd},
		ConfidenceTier: ports.INFERRED,
		Provenance:     ports.EdgeProvenance{SourceFile: srcID},
	}
}

// expressedSlugs reads every "expresses" edge in an artifact's scope and returns
// the set of concept slugs (edge SourceNodeIDs) it expresses. This is the
// per-artifact half of the §4.10 cross-artifact join.
func expressedSlugs(ctx context.Context, t *testing.T, a interface {
	QueryEdges(context.Context, ports.EdgeQuery) ([]ports.Edge, error)
}, ref core.ArtifactRef) map[string]bool {
	t.Helper()
	edges, err := a.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref, RelationKind: concept.RelationKindExpresses})
	if err != nil {
		t.Fatalf("QueryEdges(%s): %v", ref.ArtifactID, err)
	}
	out := make(map[string]bool, len(edges))
	for _, e := range edges {
		out[e.SourceNodeID] = true
	}
	return out
}

// TestIntegration_ConceptCorpus_CrossArtifactGlobalIdentity is the Q2 killer-
// feature foundation proof. Two artifacts (A, B) each express the SAME concept
// slug "topological-entanglement" plus one private concept of their own. The
// concept NODES are written to concept.CorpusRef; the expresses EDGES to each
// artifact's own scope. The test asserts:
//
//	(a) GLOBAL IDENTITY — QueryNodes(CorpusRef, concept.Concept) returns exactly
//	    ONE node for the shared slug: the two writes collapsed into one row even
//	    though A and B ingested at different versions (the forward-only wrinkle).
//	(b) PER-ARTIFACT EDGES — QueryEdges(A) and QueryEdges(B) each return their OWN
//	    expresses edge to the shared slug, so "what concepts does artifact X
//	    express?" is a normal scoped read.
//	(c) THE JOIN — the slug-set intersection of A's and B's expressed concepts is
//	    exactly {topological-entanglement}: the shared concept unites the two
//	    artifacts, the private concepts do not.
func TestIntegration_ConceptCorpus_CrossArtifactGlobalIdentity(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	const sharedSlug = "topological-entanglement"

	refA := core.ArtifactRef{ArtifactID: "github.com/example/corpus-artifact-a", Branch: "main"}
	refB := core.ArtifactRef{ArtifactID: "arxiv.org/abs/corpus-artifact-b", Branch: "main"}

	for _, r := range []core.ArtifactRef{refA, refB} {
		if err := a.UpsertArtifact(ctx, r, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
			t.Fatalf("UpsertArtifact %s: %v", r.ArtifactID, err)
		}
	}

	// Artifact A ingests at version 5; its source node + two expressed concepts
	// (the shared one + a private "forward-only-ingest").
	if err := a.WriteNode(ctx, sampleNode(refA, "a-src", 5)); err != nil {
		t.Fatalf("WriteNode a-src: %v", err)
	}
	// Artifact B ingests at the LOWER version 1 — the cross-artifact wrinkle: if
	// the corpus concept node carried this per-ingest version it would rewind A's
	// corpus row. CorpusVersion is fixed, so it does not.
	if err := a.WriteNode(ctx, sampleNode(refB, "b-src", 1)); err != nil {
		t.Fatalf("WriteNode b-src: %v", err)
	}

	// Concept NODES → corpus scope. Both artifacts write the SAME shared-slug
	// node (the idempotent collapse) plus each writes its own private concept.
	corpusNodes := []ports.Node{
		corpusConceptNode(sharedSlug, "physics/topology"),   // written for A
		corpusConceptNode("forward-only-ingest", "storage"), // A-private
		corpusConceptNode(sharedSlug, "physics/topology"),   // written for B — COLLAPSES into A's row
		corpusConceptNode("scope-gate", "storage"),          // B-private
	}
	for i, n := range corpusNodes {
		if err := a.WriteNode(ctx, n); err != nil {
			t.Fatalf("WriteNode corpus concept[%d] %q: %v", i, n.Core.ID, err)
		}
	}

	// Expresses EDGES → each artifact's own scope.
	artifactEdges := []ports.Edge{
		expressesEdge(refA, sharedSlug, "a-src", 5),
		expressesEdge(refA, "forward-only-ingest", "a-src", 5),
		expressesEdge(refB, sharedSlug, "b-src", 1),
		expressesEdge(refB, "scope-gate", "b-src", 1),
	}
	for _, e := range artifactEdges {
		if err := a.WriteEdge(ctx, e); err != nil {
			t.Fatalf("WriteEdge %s/%s->%s: %v", e.ArtifactRef.ArtifactID, e.SourceNodeID, e.TargetNodeID, err)
		}
	}

	// (a) GLOBAL IDENTITY: the shared slug exists as exactly ONE corpus row even
	// though it was written twice (once per artifact) at different artifact
	// versions. enforceForwardOnly accepted the equal-version repeat as an
	// idempotent upsert, not a rewind.
	corpusConcepts, err := a.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: concept.CorpusRef, Kind: "concept.Concept"})
	if err != nil {
		t.Fatalf("QueryNodes(CorpusRef, concept.Concept): %v", err)
	}
	sharedCount := 0
	for _, n := range corpusConcepts {
		if n.Core.ArtifactRef != concept.CorpusRef {
			t.Fatalf("corpus query cross-scope bleed: node %q ref %v, want CorpusRef", n.Core.ID, n.Core.ArtifactRef)
		}
		if n.Core.ID == sharedSlug {
			sharedCount++
			if n.ConceptExt == nil || n.ConceptExt.Slug != sharedSlug {
				t.Errorf("shared concept node ConceptExt = %+v, want slug %q", n.ConceptExt, sharedSlug)
			}
		}
	}
	if sharedCount != 1 {
		t.Fatalf("GLOBAL IDENTITY violated: shared slug %q has %d corpus rows, want exactly 1 (two writes must collapse)", sharedSlug, sharedCount)
	}

	// (b) PER-ARTIFACT EDGES: each artifact's scope holds its OWN expresses edge
	// to the shared slug. A scoped QueryEdges returns only that artifact's edges.
	slugsA := expressedSlugs(ctx, t, a, refA)
	slugsB := expressedSlugs(ctx, t, a, refB)
	if !slugsA[sharedSlug] {
		t.Errorf("artifact A does not express shared slug %q; got %v", sharedSlug, slugsA)
	}
	if !slugsB[sharedSlug] {
		t.Errorf("artifact B does not express shared slug %q; got %v", sharedSlug, slugsB)
	}
	// B's private concept must NOT leak into A's scope and vice versa.
	if slugsA["scope-gate"] {
		t.Errorf("scope bleed: artifact A's edges include B-private slug scope-gate; got %v", slugsA)
	}
	if slugsB["forward-only-ingest"] {
		t.Errorf("scope bleed: artifact B's edges include A-private slug forward-only-ingest; got %v", slugsB)
	}

	// (c) THE JOIN: the slug-set intersection of A's and B's expressed concepts is
	// exactly {topological-entanglement}. This is the §4.10 cross-artifact join
	// proving the two disparate sources are UNITED by the shared concept — the
	// killer-feature foundation.
	intersection := make([]string, 0, 1)
	for slug := range slugsA {
		if slugsB[slug] {
			intersection = append(intersection, slug)
		}
	}
	if len(intersection) != 1 || intersection[0] != sharedSlug {
		t.Fatalf("CROSS-ARTIFACT JOIN violated: A∩B expressed slugs = %v, want exactly [%q]", intersection, sharedSlug)
	}
}
