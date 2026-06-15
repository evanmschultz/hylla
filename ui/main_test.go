package main

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
)

// ─── dtoFromMeta tests ────────────────────────────────────────────────────────

func TestDtoFromMeta_NonZeroIngestTimestamp_FormatsRFC3339(t *testing.T) {
	timestamp := time.Date(2026, 5, 26, 15, 30, 45, 0, time.UTC)
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/evanmschultz/hylla",
		IngestTimestamp: timestamp,
		ContentHash:     "abc123def456",
		Description:     "Test artifact",
	}

	dto := dtoFromMeta(meta)

	if dto.SourceURL != "https://github.com/evanmschultz/hylla" {
		t.Errorf("expected SourceURL %q, got %q", "https://github.com/evanmschultz/hylla", dto.SourceURL)
	}
	if dto.ContentHash != "abc123def456" {
		t.Errorf("expected ContentHash %q, got %q", "abc123def456", dto.ContentHash)
	}
	if dto.Description != "Test artifact" {
		t.Errorf("expected Description %q, got %q", "Test artifact", dto.Description)
	}

	expectedTime := "2026-05-26T15:30:45Z"
	if dto.IngestTimestamp != expectedTime {
		t.Errorf("expected IngestTimestamp %q, got %q", expectedTime, dto.IngestTimestamp)
	}
}

func TestDtoFromMeta_ZeroIngestTimestamp_ReturnsEmptyString(t *testing.T) {
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/evanmschultz/hylla",
		IngestTimestamp: time.Time{}, // zero value
		ContentHash:     "xyz789",
		Description:     "Another test",
	}

	dto := dtoFromMeta(meta)

	if dto.SourceURL != "https://github.com/evanmschultz/hylla" {
		t.Errorf("expected SourceURL %q, got %q", "https://github.com/evanmschultz/hylla", dto.SourceURL)
	}
	if dto.ContentHash != "xyz789" {
		t.Errorf("expected ContentHash %q, got %q", "xyz789", dto.ContentHash)
	}
	if dto.Description != "Another test" {
		t.Errorf("expected Description %q, got %q", "Another test", dto.Description)
	}

	if dto.IngestTimestamp != "" {
		t.Errorf("expected IngestTimestamp to be empty string, got %q", dto.IngestTimestamp)
	}
}

func TestDtoFromMeta_AllFieldsCopyVerbatim(t *testing.T) {
	timestamp := time.Date(2025, 12, 25, 10, 20, 30, 0, time.UTC)
	meta := ports.ArtifactMeta{
		SourceURL:       "https://example.com/repo",
		IngestTimestamp: timestamp,
		ContentHash:     "sha256:fedcba9876543210",
		Description:     "Holiday release artifact",
	}

	dto := dtoFromMeta(meta)

	if dto.SourceURL != meta.SourceURL {
		t.Errorf("SourceURL not copied: expected %q, got %q", meta.SourceURL, dto.SourceURL)
	}
	if dto.ContentHash != meta.ContentHash {
		t.Errorf("ContentHash not copied: expected %q, got %q", meta.ContentHash, dto.ContentHash)
	}
	if dto.Description != meta.Description {
		t.Errorf("Description not copied: expected %q, got %q", meta.Description, dto.Description)
	}

	expectedTime := "2025-12-25T10:20:30Z"
	if dto.IngestTimestamp != expectedTime {
		t.Errorf("IngestTimestamp not formatted correctly: expected %q, got %q", expectedTime, dto.IngestTimestamp)
	}
}

// ─── SearchNodes tests ───────────────────────────────────────────────────────

// seededNodesForSearch returns a small slice of ports.Node fixtures covering
// multiple kinds and Summary fields for SearchNodes filter tests.
func seededNodesForSearch(ref core.ArtifactRef) []ports.Node {
	return []ports.Node{
		{
			Core: ports.NodeCore{
				ID:          "internal/core.ArtifactRef",
				ArtifactRef: ref,
				Kind:        "code.Type",
				Summary:     "ArtifactRef identifies an artifact and branch.",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
		{
			Core: ports.NodeCore{
				ID:          "internal/ports.StoragePort",
				ArtifactRef: ref,
				Kind:        "code.Interface",
				Summary:     "StoragePort is the hexagonal boundary for storage.",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
		{
			Core: ports.NodeCore{
				ID:          "README.md",
				ArtifactRef: ref,
				Kind:        "doc.File",
				Summary:     "Top-level documentation for Hylla.",
			},
			DocExt: &ports.DocNodeExt{},
		},
	}
}

func TestSearchNodes_MatchesByID_CaseInsensitive(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	results, err := app.SearchNodes(context.Background(), "artifact", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	// "artifact" matches Core.ID "internal/core.ArtifactRef" and Core.Summary of
	// the second node ("StoragePort is the hexagonal boundary for storage." does not
	// contain "artifact"). Also matches the first node's Summary.
	// We expect at least 1 result; test that "internal/core.ArtifactRef" is present.
	found := false
	for _, r := range results {
		if r.Id == "internal/core.ArtifactRef" {
			found = true
		}
	}
	if !found {
		t.Errorf("expected result with id %q, got %v", "internal/core.ArtifactRef", results)
	}
}

func TestSearchNodes_MatchesBySummary(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	// "hexagonal" only appears in the Summary of the StoragePort node.
	results, err := app.SearchNodes(context.Background(), "hexagonal", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(results) != 1 {
		t.Fatalf("expected 1 result, got %d: %v", len(results), results)
	}
	if results[0].Id != "internal/ports.StoragePort" {
		t.Errorf("expected result id %q, got %q", "internal/ports.StoragePort", results[0].Id)
	}
}

func TestSearchNodes_NoMatch_ReturnsEmptySlice(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	results, err := app.SearchNodes(context.Background(), "xyznotfound", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(results) != 0 {
		t.Errorf("expected empty results, got %v", results)
	}
}

func TestSearchNodes_StorageError_PropagatesUnchanged(t *testing.T) {
	fake := &ports.FakeStorage{
		QueryNodesErr: ports.ErrArtifactNotFound,
	}
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "anything", "github.com/example/repo", "main")
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	// errors.Is must find the sentinel.
	if !isArtifactNotFound(err) {
		t.Errorf("expected ErrArtifactNotFound in chain, got %v", err)
	}
}

func TestSearchNodes_ValidationRejectsEmptyQuery(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "", "github.com/example/repo", "main")
	if err == nil {
		t.Fatal("expected error for empty query, got nil")
	}
}

func TestSearchNodes_ValidationRejectsWhitespaceQuery(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), " trimme ", "github.com/example/repo", "main")
	if err == nil {
		t.Fatal("expected error for query with surrounding whitespace, got nil")
	}
}

func TestSearchNodes_ValidationRejectsEmptyArtifactID(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", "", "main")
	if err == nil {
		t.Fatal("expected error for empty artifactID, got nil")
	}
}

func TestSearchNodes_ValidationRejectsWhitespaceArtifactID(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", " github.com/example/repo ", "main")
	if err == nil {
		t.Fatal("expected error for artifactID with surrounding whitespace, got nil")
	}
}

func TestSearchNodes_ValidationRejectsEmptyBranch(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", "github.com/example/repo", "")
	if err == nil {
		t.Fatal("expected error for empty branch, got nil")
	}
}

func TestSearchNodes_ValidationRejectsWhitespaceBranch(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", "github.com/example/repo", " main ")
	if err == nil {
		t.Fatal("expected error for branch with surrounding whitespace, got nil")
	}
}

func TestSearchNodes_ResultDTOShape(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	results, err := app.SearchNodes(context.Background(), "StoragePort", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(results) != 1 {
		t.Fatalf("expected 1 result, got %d", len(results))
	}
	r := results[0]
	if r.Id != "internal/ports.StoragePort" {
		t.Errorf("Id: expected %q, got %q", "internal/ports.StoragePort", r.Id)
	}
	if r.Title != "internal/ports.StoragePort" {
		t.Errorf("Title: expected %q, got %q", "internal/ports.StoragePort", r.Title)
	}
	if r.Source != "github.com/evanmschultz/hylla@main" {
		t.Errorf("Source: expected %q, got %q", "github.com/evanmschultz/hylla@main", r.Source)
	}
	if r.Kind != "code.Interface" {
		t.Errorf("Kind: expected %q, got %q", "code.Interface", r.Kind)
	}
	if r.Score != 1.0 {
		t.Errorf("Score: expected 1.0, got %f", r.Score)
	}
	if r.Summary == "" {
		t.Error("Summary: expected non-empty for node with Summary set")
	}
}

// isArtifactNotFound is a thin helper so the test package can import errors
// without a direct import cycle; it uses the standard errors package available
// to the ui package.
func isArtifactNotFound(err error) bool {
	return errors.Is(err, ports.ErrArtifactNotFound)
}

// ─── Multi-kind fixture ───────────────────────────────────────────────────────

// fixtureRef is the ArtifactRef used across the multi-kind fixture tests.
var fixtureRef = core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "polyglot-foundation"}

// fixtureNodes returns a slice covering three node families: a code node,
// a doc node, and a concept node. The concept node carries a non-nil ConceptExt
// to satisfy the Kind-prefix → extension invariant enforced by FakeStorage.
func fixtureNodes() []ports.Node {
	return []ports.Node{
		{
			Core: ports.NodeCore{
				ID:                       "internal/ports.StoragePort",
				ArtifactRef:              fixtureRef,
				Kind:                     "code.Interface",
				Summary:                  "StoragePort is the hexagonal boundary.",
				Content:                  "type StoragePort interface { … }",
				Docstring:                "StoragePort declares the storage operations.",
				EnrichmentAlgoProvenance: "llm-summarize@gpt-4@v1",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
		{
			Core: ports.NodeCore{
				ID:          "README.md",
				ArtifactRef: fixtureRef,
				Kind:        "doc.File",
				Summary:     "Top-level documentation for Hylla.",
				Content:     "# Hylla\n\nPolyglot foundation.",
			},
			DocExt: &ports.DocNodeExt{},
		},
		{
			Core: ports.NodeCore{
				ID:          "concept/hexagonal-architecture",
				ArtifactRef: fixtureRef,
				Kind:        "concept.Concept",
				Summary:     "Hexagonal architecture separates domain from adapters.",
			},
			ConceptExt: &ports.ConceptNodeExt{
				Slug:   "hexagonal-architecture",
				Domain: "software-design/architecture",
			},
		},
	}
}

// fixtureEdges returns a slice covering two relation kinds used by the tests:
// a containment edge (doc → code) and an analogous-to edge (concept → concept).
// All fields satisfy Edge.Validate so FakeStorage will record them.
func fixtureEdges() []ports.Edge {
	return []ports.Edge{
		{
			ArtifactRef:    fixtureRef,
			SourceNodeID:   "internal/ports.StoragePort",
			TargetNodeID:   "concept/hexagonal-architecture",
			RelationKind:   "expresses",
			AlgoProvenance: "human-curated",
			AlgoConfidence: 1.0,
			ConfidenceTier: ports.EXTRACTED,
		},
		{
			ArtifactRef:    fixtureRef,
			SourceNodeID:   "concept/hexagonal-architecture",
			TargetNodeID:   "concept/hexagonal-architecture",
			RelationKind:   "analogous-to",
			AlgoProvenance: "human-curated",
			AlgoConfidence: 0.9,
			ConfidenceTier: ports.INFERRED,
		},
	}
}

// ─── NodeDetail tests ────────────────────────────────────────────────────────

func TestNodeDetail_Success_CodeNode(t *testing.T) {
	codeNode := fixtureNodes()[0]
	fake := ports.NewFakeStorage()
	fake.ReadNodeResult = codeNode
	app := NewApp(artifact.New(fake), fake)

	dto, err := app.NodeDetail(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, codeNode.Core.ID)
	if err != nil {
		t.Fatalf("NodeDetail: unexpected error: %v", err)
	}
	if dto.Id != codeNode.Core.ID {
		t.Errorf("Id: got %q, want %q", dto.Id, codeNode.Core.ID)
	}
	if dto.Kind != "code.Interface" {
		t.Errorf("Kind: got %q, want %q", dto.Kind, "code.Interface")
	}
	if dto.Summary != codeNode.Core.Summary {
		t.Errorf("Summary: got %q, want %q", dto.Summary, codeNode.Core.Summary)
	}
	if dto.Content != codeNode.Core.Content {
		t.Errorf("Content: got %q, want %q", dto.Content, codeNode.Core.Content)
	}
	if dto.Docstring != codeNode.Core.Docstring {
		t.Errorf("Docstring: got %q, want %q", dto.Docstring, codeNode.Core.Docstring)
	}
	if dto.Provenance != codeNode.Core.EnrichmentAlgoProvenance {
		t.Errorf("Provenance: got %q, want %q", dto.Provenance, codeNode.Core.EnrichmentAlgoProvenance)
	}
	// Code node: concept fields must be empty.
	if dto.ConceptSlug != "" {
		t.Errorf("ConceptSlug: got %q, want empty for code node", dto.ConceptSlug)
	}
	if dto.ConceptDomain != "" {
		t.Errorf("ConceptDomain: got %q, want empty for code node", dto.ConceptDomain)
	}
}

func TestNodeDetail_Success_ConceptNode_PopulatesConceptFields(t *testing.T) {
	conceptNode := fixtureNodes()[2]
	fake := ports.NewFakeStorage()
	fake.ReadNodeResult = conceptNode
	app := NewApp(artifact.New(fake), fake)

	dto, err := app.NodeDetail(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, conceptNode.Core.ID)
	if err != nil {
		t.Fatalf("NodeDetail: unexpected error: %v", err)
	}
	if dto.ConceptSlug != "hexagonal-architecture" {
		t.Errorf("ConceptSlug: got %q, want %q", dto.ConceptSlug, "hexagonal-architecture")
	}
	if dto.ConceptDomain != "software-design/architecture" {
		t.Errorf("ConceptDomain: got %q, want %q", dto.ConceptDomain, "software-design/architecture")
	}
}

func TestNodeDetail_ValidationRejectsEmptyArtifactID(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.NodeDetail(context.Background(), "", "main", "someNode")
	if err == nil {
		t.Fatal("expected error for empty artifactID, got nil")
	}
	if !errors.Is(err, ErrInvalidNodeRef) {
		t.Errorf("expected ErrInvalidNodeRef, got %v", err)
	}
}

func TestNodeDetail_ValidationRejectsEmptyBranch(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.NodeDetail(context.Background(), "github.com/example/repo", "", "someNode")
	if err == nil {
		t.Fatal("expected error for empty branch, got nil")
	}
	if !errors.Is(err, ErrInvalidNodeRef) {
		t.Errorf("expected ErrInvalidNodeRef, got %v", err)
	}
}

func TestNodeDetail_ValidationRejectsEmptyNodeID(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.NodeDetail(context.Background(), "github.com/example/repo", "main", "")
	if err == nil {
		t.Fatal("expected error for empty nodeID, got nil")
	}
	if !errors.Is(err, ErrInvalidNodeRef) {
		t.Errorf("expected ErrInvalidNodeRef, got %v", err)
	}
}

func TestNodeDetail_StorageError_ErrArtifactNotFound(t *testing.T) {
	fake := ports.NewFakeStorage()
	fake.ReadNodeErr = ports.ErrArtifactNotFound
	app := NewApp(artifact.New(fake), fake)

	_, err := app.NodeDetail(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "missing-node")
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("expected ErrArtifactNotFound in chain, got %v", err)
	}
}

// ─── Neighbors tests ─────────────────────────────────────────────────────────

// fakeStorageWithFixture returns a FakeStorage ready for Neighbors tests.
// Callers must set QueryEdgesSeq to the per-call edge slices expected for
// their specific direction ("out", "in", or "both") before constructing the
// App. ReadNodeResult (or a per-ID stub) must also be set separately.
func fakeStorageWithFixture() *ports.FakeStorage {
	return ports.NewFakeStorage()
}

func TestNeighbors_OutDirection_ReturnsSubgraph(t *testing.T) {
	fake := fakeStorageWithFixture()
	// QueryEdgesSeq: one call for "out" from StoragePort — returns the single
	// "expresses" edge (StoragePort → concept/hexagonal-architecture).
	fake.QueryEdgesSeq = [][]ports.Edge{
		{fixtureEdges()[0]}, // out: StoragePort→concept
	}
	// ReadNode returns the code node for every call (focal + neighbour).
	fake.ReadNodeResult = fixtureNodes()[0]
	app := NewApp(artifact.New(fake), fake)

	dto, err := app.Neighbors(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "internal/ports.StoragePort", "out")
	if err != nil {
		t.Fatalf("Neighbors: unexpected error: %v", err)
	}
	// "out" from StoragePort: the fixture has one "expresses" edge (StoragePort →
	// concept/hexagonal-architecture). Expect 2 nodes and 1 edge.
	if len(dto.Edges) != 1 {
		t.Errorf("Edges: got %d, want 1", len(dto.Edges))
	}
	if len(dto.Edges) > 0 && dto.Edges[0].Source != "internal/ports.StoragePort" {
		t.Errorf("Edges[0].Source: got %q, want %q", dto.Edges[0].Source, "internal/ports.StoragePort")
	}
	// Nodes must include both focal and the concept neighbour.
	if len(dto.Nodes) != 2 {
		t.Errorf("Nodes: got %d, want 2", len(dto.Nodes))
	}
	// Assert that ReadNode was called for both the focal node and its neighbour.
	// FakeStorage records every ReadNode call in ReadNodeCalls; verifying these
	// IDs appear confirms Neighbors fetches every endpoint in the subgraph.
	readIDs := make(map[string]struct{}, len(fake.ReadNodeCalls))
	for _, c := range fake.ReadNodeCalls {
		readIDs[c.ID] = struct{}{}
	}
	if _, ok := readIDs["internal/ports.StoragePort"]; !ok {
		t.Errorf("ReadNode: focal node %q not looked up; ReadNodeCalls=%v", "internal/ports.StoragePort", fake.ReadNodeCalls)
	}
	if _, ok := readIDs["concept/hexagonal-architecture"]; !ok {
		t.Errorf("ReadNode: neighbour node %q not looked up; ReadNodeCalls=%v", "concept/hexagonal-architecture", fake.ReadNodeCalls)
	}
}

// TestNeighbors_InDirection verifies that "in" returns only edges where the
// focal node is the target, plus all endpoints as nodes.
func TestNeighbors_InDirection(t *testing.T) {
	fake := fakeStorageWithFixture()
	// QueryEdgesSeq: one call for "in" to concept/hexagonal-architecture —
	// returns both edges that have concept as TargetNodeID: the "expresses"
	// (StoragePort→concept) and the "analogous-to" (concept→concept).
	fake.QueryEdgesSeq = [][]ports.Edge{
		fixtureEdges(), // in: both edges target concept/hexagonal-architecture
	}
	// ReadNode must return a valid node for any ID queried; use the code node for
	// all calls (the concept node is also returned by the same stub).
	fake.ReadNodeResult = fixtureNodes()[0]
	app := NewApp(artifact.New(fake), fake)

	// Focal node = concept/hexagonal-architecture.
	// "in" edges: expresses (StoragePort→concept) and analogous-to (concept→concept).
	// Both have concept/hexagonal-architecture as TargetNodeID.
	dto, err := app.Neighbors(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "concept/hexagonal-architecture", "in")
	if err != nil {
		t.Fatalf("Neighbors in: unexpected error: %v", err)
	}
	// Two edges both point at concept/hexagonal-architecture; unique node set =
	// {concept/hexagonal-architecture, internal/ports.StoragePort} = 2.
	if len(dto.Edges) != 2 {
		t.Errorf("Edges: got %d, want 2", len(dto.Edges))
	}
	if len(dto.Nodes) != 2 {
		t.Errorf("Nodes: got %d, want 2", len(dto.Nodes))
	}
	// Assert ReadNode was called for both the focal and the code neighbour.
	readIDs := make(map[string]struct{}, len(fake.ReadNodeCalls))
	for _, c := range fake.ReadNodeCalls {
		readIDs[c.ID] = struct{}{}
	}
	if _, ok := readIDs["concept/hexagonal-architecture"]; !ok {
		t.Errorf("ReadNode: focal node %q not looked up; ReadNodeCalls=%v", "concept/hexagonal-architecture", fake.ReadNodeCalls)
	}
	if _, ok := readIDs["internal/ports.StoragePort"]; !ok {
		t.Errorf("ReadNode: neighbour node %q not looked up; ReadNodeCalls=%v", "internal/ports.StoragePort", fake.ReadNodeCalls)
	}
}

// TestNeighbors_BothDirection verifies that "both" is the union of "out" and
// "in" edges, with all unique endpoint nodes included.
func TestNeighbors_BothDirection(t *testing.T) {
	fake := fakeStorageWithFixture()
	// QueryEdgesSeq: two calls for "both" from concept/hexagonal-architecture.
	//   Call 0 (out): SourceNodeID=concept → only the "analogous-to" self-edge.
	//   Call 1 (in):  TargetNodeID=concept → both edges (expresses + analogous-to).
	// Union = 3 edges total (duplicates are not de-duplicated by Neighbors).
	// Unique node IDs: {concept/hexagonal-architecture, internal/ports.StoragePort} = 2.
	fake.QueryEdgesSeq = [][]ports.Edge{
		{fixtureEdges()[1]}, // out: analogous-to (concept→concept)
		fixtureEdges(),      // in: both edges targeting concept
	}
	fake.ReadNodeResult = fixtureNodes()[0]
	app := NewApp(artifact.New(fake), fake)

	// Focal node = concept/hexagonal-architecture.
	// "out" edges: analogous-to (concept→concept) — 1 edge.
	// "in" edges:  expresses (StoragePort→concept) + analogous-to (concept→concept) — 2 edges.
	// Union (both queries returned): 3 edges total (duplicates are NOT removed by Neighbors).
	// Unique node IDs: {concept/hexagonal-architecture, internal/ports.StoragePort} = 2.
	dto, err := app.Neighbors(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "concept/hexagonal-architecture", "both")
	if err != nil {
		t.Fatalf("Neighbors both: unexpected error: %v", err)
	}
	// "both" fires out + in queries; duplicates are not de-duplicated (per docstring).
	if len(dto.Edges) != 3 {
		t.Errorf("Edges: got %d, want 3", len(dto.Edges))
	}
	if len(dto.Nodes) != 2 {
		t.Errorf("Nodes: got %d, want 2", len(dto.Nodes))
	}
	// Assert ReadNode was called for both unique endpoint IDs in the subgraph.
	readIDs := make(map[string]struct{}, len(fake.ReadNodeCalls))
	for _, c := range fake.ReadNodeCalls {
		readIDs[c.ID] = struct{}{}
	}
	if _, ok := readIDs["concept/hexagonal-architecture"]; !ok {
		t.Errorf("ReadNode: focal node %q not looked up; ReadNodeCalls=%v", "concept/hexagonal-architecture", fake.ReadNodeCalls)
	}
	if _, ok := readIDs["internal/ports.StoragePort"]; !ok {
		t.Errorf("ReadNode: neighbour node %q not looked up; ReadNodeCalls=%v", "internal/ports.StoragePort", fake.ReadNodeCalls)
	}
}

func TestNeighbors_InvalidDirection_ReturnsError(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.Neighbors(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "someNode", "sideways")
	if err == nil {
		t.Fatal("expected error for invalid direction, got nil")
	}
	if !errors.Is(err, ErrInvalidDirection) {
		t.Errorf("expected ErrInvalidDirection, got %v", err)
	}
}

func TestNeighbors_ValidationRejectsEmptyNodeID(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.Neighbors(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "", "out")
	if err == nil {
		t.Fatal("expected error for empty nodeID, got nil")
	}
	if !errors.Is(err, ErrInvalidNodeRef) {
		t.Errorf("expected ErrInvalidNodeRef, got %v", err)
	}
}

func TestNeighbors_StorageEdgeError_Propagated(t *testing.T) {
	fake := ports.NewFakeStorage()
	fake.QueryEdgesErr = ports.ErrArtifactNotFound
	app := NewApp(artifact.New(fake), fake)

	_, err := app.Neighbors(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "someNode", "out")
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("expected ErrArtifactNotFound in chain, got %v", err)
	}
}

// ─── ListArtifacts tests ─────────────────────────────────────────────────────

func TestListArtifacts_ReturnsExpectedDTOs(t *testing.T) {
	fake := ports.NewFakeStorage()
	// Preset two distinct artifact refs so ListArtifacts returns both. The
	// distinct-ref-derivation semantic is a storage concern covered by the real
	// DGraph integration tests; here we drive the App's projection with canned data.
	refA := core.ArtifactRef{ArtifactID: "github.com/example/repo-a", Branch: "main"}
	refB := core.ArtifactRef{ArtifactID: "github.com/example/repo-b", Branch: "main"}
	fake.Artifacts = []core.ArtifactRef{refA, refB}
	// Configure ReadArtifact to return a meta for all refs.
	fake.ReadArtifactResult = ports.ArtifactMeta{
		SourceURL:   "https://github.com/example/repo",
		Description: "example",
	}

	app := NewApp(artifact.New(fake), fake)
	dtos, err := app.ListArtifacts(context.Background())
	if err != nil {
		t.Fatalf("ListArtifacts: unexpected error: %v", err)
	}
	if len(dtos) != 2 {
		t.Fatalf("ListArtifacts: got %d entries, want 2", len(dtos))
	}
	for _, dto := range dtos {
		if dto.ArtifactID == "" {
			t.Error("ArtifactID: empty string in result")
		}
		if dto.Branch == "" {
			t.Error("Branch: empty string in result")
		}
		if dto.SourceURL != "https://github.com/example/repo" {
			t.Errorf("SourceURL: got %q, want %q", dto.SourceURL, "https://github.com/example/repo")
		}
	}
}

func TestListArtifacts_EmptyStore_ReturnsEmptySlice(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	dtos, err := app.ListArtifacts(context.Background())
	if err != nil {
		t.Fatalf("ListArtifacts: unexpected error: %v", err)
	}
	if len(dtos) != 0 {
		t.Errorf("ListArtifacts: got %d entries on empty store, want 0", len(dtos))
	}
}

func TestListArtifacts_MissingMetadata_IncludesEntryWithEmptyFields(t *testing.T) {
	fake := ports.NewFakeStorage()
	fake.Artifacts = []core.ArtifactRef{fixtureRef}
	// Force ReadArtifact to return ErrArtifactNotFound for every call.
	fake.ReadArtifactErr = ports.ErrArtifactNotFound

	app := NewApp(artifact.New(fake), fake)
	dtos, err := app.ListArtifacts(context.Background())
	if err != nil {
		t.Fatalf("ListArtifacts: unexpected error: %v", err)
	}
	if len(dtos) != 1 {
		t.Fatalf("ListArtifacts: got %d entries, want 1", len(dtos))
	}
	if dtos[0].ArtifactID != fixtureRef.ArtifactID {
		t.Errorf("ArtifactID: got %q, want %q", dtos[0].ArtifactID, fixtureRef.ArtifactID)
	}
	if dtos[0].SourceURL != "" {
		t.Errorf("SourceURL: expected empty for missing metadata, got %q", dtos[0].SourceURL)
	}
}

func TestListArtifacts_StorageListError_Propagated(t *testing.T) {
	fake := ports.NewFakeStorage()
	fake.ListArtifactsErr = errors.New("list failed")
	app := NewApp(artifact.New(fake), fake)

	_, err := app.ListArtifacts(context.Background())
	if err == nil {
		t.Fatal("expected error, got nil")
	}
}

// ─── ConceptsForArtifact tests ───────────────────────────────────────────────

func TestConceptsForArtifact_ReturnsConceptNodesAndEdges(t *testing.T) {
	fake := ports.NewFakeStorage()
	// QueryNodes returns only the concept node.
	fake.QueryNodesResult = []ports.Node{fixtureNodes()[2]}
	// QueryEdges returns all fixture edges; ConceptsForArtifact filters them.
	fake.QueryEdgesResult = fixtureEdges()
	app := NewApp(artifact.New(fake), fake)

	dto, err := app.ConceptsForArtifact(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch)
	if err != nil {
		t.Fatalf("ConceptsForArtifact: unexpected error: %v", err)
	}
	// One concept node in the fixture.
	if len(dto.Nodes) != 1 {
		t.Errorf("Nodes: got %d, want 1", len(dto.Nodes))
	}
	if len(dto.Nodes) > 0 && dto.Nodes[0].Kind != "concept.Concept" {
		t.Errorf("Nodes[0].Kind: got %q, want %q", dto.Nodes[0].Kind, "concept.Concept")
	}
	// The fixture has two edges: an "expresses" edge (code→concept) and an
	// "analogous-to" edge (concept→concept). ConceptsForArtifact now requires
	// BOTH endpoints to be in the concept node set to avoid dangling edges.
	// Only the "analogous-to" self-edge qualifies; "expresses" is excluded.
	if len(dto.Edges) != 1 {
		t.Errorf("Edges: got %d, want 1", len(dto.Edges))
	}
	if len(dto.Edges) > 0 && dto.Edges[0].Label != "analogous-to" {
		t.Errorf("Edges[0].Label (RelationKind): got %q, want %q", dto.Edges[0].Label, "analogous-to")
	}
	// Assert no dangling edges: every returned edge's Source AND Target must
	// exist in the returned nodes slice.
	conceptNodeIDs := make(map[string]struct{}, len(dto.Nodes))
	for _, n := range dto.Nodes {
		conceptNodeIDs[n.ID] = struct{}{}
	}
	for _, e := range dto.Edges {
		if _, ok := conceptNodeIDs[e.Source]; !ok {
			t.Errorf("dangling edge: Source %q not in Nodes", e.Source)
		}
		if _, ok := conceptNodeIDs[e.Target]; !ok {
			t.Errorf("dangling edge: Target %q not in Nodes", e.Target)
		}
	}
}

func TestConceptsForArtifact_ValidationRejectsEmptyArtifactID(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.ConceptsForArtifact(context.Background(), "", "main")
	if err == nil {
		t.Fatal("expected error for empty artifactID, got nil")
	}
	if !errors.Is(err, ErrInvalidGraphRef) {
		t.Errorf("expected ErrInvalidGraphRef, got %v", err)
	}
}

func TestConceptsForArtifact_ValidationRejectsEmptyBranch(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.ConceptsForArtifact(context.Background(), "github.com/example/repo", "")
	if err == nil {
		t.Fatal("expected error for empty branch, got nil")
	}
	if !errors.Is(err, ErrInvalidGraphRef) {
		t.Errorf("expected ErrInvalidGraphRef, got %v", err)
	}
}

func TestConceptsForArtifact_NoConceptNodes_ReturnsEmptyGraph(t *testing.T) {
	fake := ports.NewFakeStorage()
	// QueryNodes returns empty (no concept nodes for this artifact).
	fake.QueryNodesResult = []ports.Node{}
	fake.QueryEdgesResult = []ports.Edge{}
	app := NewApp(artifact.New(fake), fake)

	dto, err := app.ConceptsForArtifact(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch)
	if err != nil {
		t.Fatalf("ConceptsForArtifact: unexpected error: %v", err)
	}
	if len(dto.Nodes) != 0 {
		t.Errorf("Nodes: got %d, want 0", len(dto.Nodes))
	}
	if len(dto.Edges) != 0 {
		t.Errorf("Edges: got %d, want 0", len(dto.Edges))
	}
}

func TestConceptsForArtifact_StorageError_Propagated(t *testing.T) {
	fake := ports.NewFakeStorage()
	fake.QueryNodesErr = ports.ErrArtifactNotFound
	app := NewApp(artifact.New(fake), fake)

	_, err := app.ConceptsForArtifact(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch)
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("expected ErrArtifactNotFound, got %v", err)
	}
}

// ─── GraphNodeDTO Kind+Summary population test ───────────────────────────────

func TestGraphForArtifact_NodeDTOPopulatesKindAndSummary(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	nodes := []ports.Node{
		{
			Core: ports.NodeCore{
				ID:          "internal/ports.StoragePort",
				ArtifactRef: ref,
				Kind:        "code.Interface",
				Summary:     "hexagonal boundary",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
	}
	fake := &ports.FakeStorage{
		QueryNodesResult: nodes,
		QueryEdgesResult: []ports.Edge{},
	}
	app := NewApp(artifact.New(fake), fake)

	dto, err := app.GraphForArtifact(context.Background(), ref.ArtifactID, ref.Branch)
	if err != nil {
		t.Fatalf("GraphForArtifact: unexpected error: %v", err)
	}
	if len(dto.Nodes) != 1 {
		t.Fatalf("Nodes: got %d, want 1", len(dto.Nodes))
	}
	n := dto.Nodes[0]
	if n.Kind != "code.Interface" {
		t.Errorf("Kind: got %q, want %q", n.Kind, "code.Interface")
	}
	if n.Summary != "hexagonal boundary" {
		t.Errorf("Summary: got %q, want %q", n.Summary, "hexagonal boundary")
	}
}

// ─── EnrichmentStatus tests ──────────────────────────────────────────────────

// TestNodeDetail_IncludesEnrichmentStatus verifies that NodeDetailDTO.EnrichmentStatus
// is populated from NodeCore.EnrichmentStatus so the FE can surface enrichment
// lifecycle state without a second request.
func TestNodeDetail_IncludesEnrichmentStatus(t *testing.T) {
	tests := []struct {
		name   string
		status string
	}{
		{"enriched", "enriched"},
		{"enrichment_ineligible", "enrichment_ineligible"},
		{"empty", ""},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			node := ports.Node{
				Core: ports.NodeCore{
					ID:                       "internal/ports.StoragePort",
					ArtifactRef:              fixtureRef,
					Kind:                     "code.Interface",
					Summary:                  "StoragePort is the hexagonal boundary.",
					EnrichmentAlgoProvenance: "llm@v1",
					EnrichmentStatus:         tc.status,
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			}
			fake := ports.NewFakeStorage()
			fake.ReadNodeResult = node
			app := NewApp(artifact.New(fake), fake)

			dto, err := app.NodeDetail(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, node.Core.ID)
			if err != nil {
				t.Fatalf("NodeDetail: unexpected error: %v", err)
			}
			if dto.EnrichmentStatus != tc.status {
				t.Errorf("EnrichmentStatus: got %q, want %q", dto.EnrichmentStatus, tc.status)
			}
		})
	}
}

// ─── DriftForArtifact tests ──────────────────────────────────────────────────

// driftCapableStorage is a canned-data StoragePort+DriftChecker wrapper that
// returns preset DriftFinding data (no logic), mirroring the driftCapableStorage
// pattern in cmd/hylla/serve_test.go.
type driftCapableStorage struct {
	*ports.FakeStorage
	findings []ports.DriftFinding
}

// DepDrift implements ports.DriftChecker. It returns the preset findings slice
// verbatim — pure canned data, no logic.
func (d *driftCapableStorage) DepDrift(_ context.Context, _ core.ArtifactRef) ([]ports.DriftFinding, error) {
	return d.findings, nil
}

var _ ports.DriftChecker = (*driftCapableStorage)(nil)

// TestDriftForArtifact_ReturnsMappedFindings verifies that when the storage
// backend implements DriftChecker, DriftForArtifact returns findings mapped to
// DriftFindingDTOs with correct field values.
func TestDriftForArtifact_ReturnsMappedFindings(t *testing.T) {
	preset := []ports.DriftFinding{
		{
			Module:          "github.com/foo/bar",
			Ecosystem:       "go",
			ManifestVersion: "v1.2.0",
			LockVersion:     "v1.3.1",
			Kind:            ports.DriftVersionMismatch,
		},
		{
			Module:          "github.com/baz/qux",
			Ecosystem:       "go",
			ManifestVersion: "v0.5.0",
			LockVersion:     "",
			Kind:            ports.DriftMissingLock,
		},
	}
	dc := &driftCapableStorage{FakeStorage: ports.NewFakeStorage(), findings: preset}
	app := NewApp(artifact.New(dc), dc)

	dtos, err := app.DriftForArtifact(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch)
	if err != nil {
		t.Fatalf("DriftForArtifact: unexpected error: %v", err)
	}
	if len(dtos) != 2 {
		t.Fatalf("DriftForArtifact: got %d findings, want 2", len(dtos))
	}

	// First finding: version-mismatch.
	f0 := dtos[0]
	if f0.Module != "github.com/foo/bar" {
		t.Errorf("[0].Module: got %q, want %q", f0.Module, "github.com/foo/bar")
	}
	if f0.Ecosystem != "go" {
		t.Errorf("[0].Ecosystem: got %q, want %q", f0.Ecosystem, "go")
	}
	if f0.ManifestVersion != "v1.2.0" {
		t.Errorf("[0].ManifestVersion: got %q, want %q", f0.ManifestVersion, "v1.2.0")
	}
	if f0.LockVersion != "v1.3.1" {
		t.Errorf("[0].LockVersion: got %q, want %q", f0.LockVersion, "v1.3.1")
	}
	if f0.Kind != "version-mismatch" {
		t.Errorf("[0].Kind: got %q, want %q", f0.Kind, "version-mismatch")
	}

	// Second finding: missing-lock.
	f1 := dtos[1]
	if f1.Kind != "missing-lock" {
		t.Errorf("[1].Kind: got %q, want %q", f1.Kind, "missing-lock")
	}
	if f1.LockVersion != "" {
		t.Errorf("[1].LockVersion: got %q, want empty for missing-lock", f1.LockVersion)
	}
}

// TestDriftForArtifact_NoDriftChecker_ReturnsEmptySlice verifies that when the
// storage backend does NOT implement DriftChecker (e.g. the fake dev path),
// DriftForArtifact returns a non-nil empty slice and nil error — drift is
// gracefully unavailable, not an error.
func TestDriftForArtifact_NoDriftChecker_ReturnsEmptySlice(t *testing.T) {
	// ports.FakeStorage does NOT implement DriftChecker — only StoragePort.
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	dtos, err := app.DriftForArtifact(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch)
	if err != nil {
		t.Fatalf("DriftForArtifact without DriftChecker: unexpected error: %v", err)
	}
	if dtos == nil {
		t.Fatal("DriftForArtifact without DriftChecker: got nil slice, want non-nil empty slice")
	}
	if len(dtos) != 0 {
		t.Errorf("DriftForArtifact without DriftChecker: got %d findings, want 0", len(dtos))
	}
}

// TestDriftForArtifact_ValidationRejectsEmptyArtifactID checks that an empty
// artifactID returns ErrInvalidDriftRef.
func TestDriftForArtifact_ValidationRejectsEmptyArtifactID(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.DriftForArtifact(context.Background(), "", "main")
	if err == nil {
		t.Fatal("expected error for empty artifactID, got nil")
	}
	if !errors.Is(err, ErrInvalidDriftRef) {
		t.Errorf("expected ErrInvalidDriftRef, got %v", err)
	}
}

// TestDriftForArtifact_ValidationRejectsEmptyBranch checks that an empty branch
// returns ErrInvalidDriftRef.
func TestDriftForArtifact_ValidationRejectsEmptyBranch(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.DriftForArtifact(context.Background(), "github.com/example/repo", "")
	if err == nil {
		t.Fatal("expected error for empty branch, got nil")
	}
	if !errors.Is(err, ErrInvalidDriftRef) {
		t.Errorf("expected ErrInvalidDriftRef, got %v", err)
	}
}

// ─── NodePageImage tests ──────────────────────────────────────────────────────

// TestNodePageImage_ReturnsDataURI verifies that when a doc.Page node carries a
// non-nil PageImage BlobRef AND the App was constructed with a FakeBlobStore
// containing the referenced bytes, NodePageImage returns a valid base64 data-URI.
func TestNodePageImage_ReturnsDataURI(t *testing.T) {
	imageBytes := []byte("fake-png-data")
	bs := ports.NewFakeBlobStore()
	blobRef, err := bs.PutTyped(context.Background(), imageBytes, "image/png")
	if err != nil {
		t.Fatalf("FakeBlobStore.PutTyped: %v", err)
	}

	pageNode := ports.Node{
		Core: ports.NodeCore{
			ID:          "doc/page/1",
			ArtifactRef: fixtureRef,
			Kind:        "doc.Page",
		},
		DocExt: &ports.DocNodeExt{
			PageIndex: 1,
			PageImage: &blobRef,
		},
	}
	fake := ports.NewFakeStorage()
	fake.ReadNodeResult = pageNode
	app := NewApp(artifact.New(fake), fake, WithBlobStore(bs))

	result, err := app.NodePageImage(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, pageNode.Core.ID)
	if err != nil {
		t.Fatalf("NodePageImage: unexpected error: %v", err)
	}
	if result == "" {
		t.Fatal("NodePageImage: got empty string, want data-URI")
	}
	const wantPrefix = "data:image/png;base64,"
	if len(result) <= len(wantPrefix) || result[:len(wantPrefix)] != wantPrefix {
		t.Errorf("NodePageImage: result %q does not start with %q", result, wantPrefix)
	}
}

// TestNodePageImage_NoPageImage_ReturnsEmpty verifies that when the node has no
// DocExt.PageImage (e.g. a plain doc.File node), NodePageImage returns "" without
// an error so the FE can show a placeholder.
func TestNodePageImage_NoPageImage_ReturnsEmpty(t *testing.T) {
	docNode := ports.Node{
		Core: ports.NodeCore{
			ID:          "README.md",
			ArtifactRef: fixtureRef,
			Kind:        "doc.File",
		},
		DocExt: &ports.DocNodeExt{}, // PageImage is nil
	}
	fake := ports.NewFakeStorage()
	fake.ReadNodeResult = docNode
	bs := ports.NewFakeBlobStore()
	app := NewApp(artifact.New(fake), fake, WithBlobStore(bs))

	result, err := app.NodePageImage(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, docNode.Core.ID)
	if err != nil {
		t.Fatalf("NodePageImage (no PageImage): unexpected error: %v", err)
	}
	if result != "" {
		t.Errorf("NodePageImage (no PageImage): got %q, want empty string", result)
	}
}

// TestNodePageImage_NoBlobStore_ReturnsEmpty verifies that when the App was
// constructed without a BlobStore (no WithBlobStore), NodePageImage returns ""
// even for a node with a PageImage, since there is nowhere to fetch the bytes.
func TestNodePageImage_NoBlobStore_ReturnsEmpty(t *testing.T) {
	bs := ports.NewFakeBlobStore()
	blobRef, err := bs.PutTyped(context.Background(), []byte("bytes"), "image/png")
	if err != nil {
		t.Fatalf("FakeBlobStore.PutTyped: %v", err)
	}

	pageNode := ports.Node{
		Core: ports.NodeCore{
			ID:          "doc/page/2",
			ArtifactRef: fixtureRef,
			Kind:        "doc.Page",
		},
		DocExt: &ports.DocNodeExt{
			PageImage: &blobRef,
		},
	}
	fake := ports.NewFakeStorage()
	fake.ReadNodeResult = pageNode
	// App constructed WITHOUT WithBlobStore — blobs field is nil.
	app := NewApp(artifact.New(fake), fake)

	result, err := app.NodePageImage(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, pageNode.Core.ID)
	if err != nil {
		t.Fatalf("NodePageImage (no BlobStore): unexpected error: %v", err)
	}
	if result != "" {
		t.Errorf("NodePageImage (no BlobStore): got %q, want empty string", result)
	}
}

// TestNodePageImage_ValidationRejectsEmptyNodeID verifies that an empty nodeID
// returns ErrInvalidNodeRef.
func TestNodePageImage_ValidationRejectsEmptyNodeID(t *testing.T) {
	app := NewApp(artifact.New(ports.NewFakeStorage()), ports.NewFakeStorage())
	_, err := app.NodePageImage(context.Background(), fixtureRef.ArtifactID, fixtureRef.Branch, "")
	if err == nil {
		t.Fatal("expected error for empty nodeID, got nil")
	}
	if !errors.Is(err, ErrInvalidNodeRef) {
		t.Errorf("expected ErrInvalidNodeRef, got %v", err)
	}
}
