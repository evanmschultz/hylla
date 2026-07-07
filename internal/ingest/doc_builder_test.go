package ingest

import (
	"context"
	"path/filepath"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// docNow is a fixed timestamp so doc node CreatedAt/UpdatedAt are deterministic.
var docNow = time.Unix(0, 0).UTC()

// mdSrc is a small markdown document with a nested heading structure:
//
//	# Title          (level 1)
//	## Install       (level 2, under Title)
//	### Quick Start  (level 3, under Install)
//	## Usage         (level 2, under Title — pops Install + Quick Start)
const mdSrc = "# Title\n\nintro\n\n## Install\n\ndeps\n\n### Quick Start\n\nsteps\n\n## Usage\n\nrun it\n"

// mdSections mirrors what a doc adapter would project from mdSrc: four headings
// in document order with plausible byte regions.
func mdSections() []DocSection {
	return []DocSection{
		{Level: 1, Title: "Title", StartByte: 0, EndByte: 9},
		{Level: 2, Title: "Install", StartByte: 16, EndByte: 27},
		{Level: 3, Title: "Quick Start", StartByte: 35, EndByte: 53},
		{Level: 2, Title: "Usage", StartByte: 61, EndByte: 75},
	}
}

func TestBuildDoc_NodeCount_FilePlusOnePerSection(t *testing.T) {
	res := BuildDoc("README.md", "/abs/README.md", mdSections(), []byte(mdSrc), testRef, testVersion, docNow)

	wantNodes := 1 + 4 // doc.File + 4 sections
	if len(res.nodes) != wantNodes {
		t.Fatalf("node count: got %d, want %d", len(res.nodes), wantNodes)
	}
	wantEdges := 4 // one containment edge per section
	if len(res.edges) != wantEdges {
		t.Fatalf("edge count: got %d, want %d", len(res.edges), wantEdges)
	}
}

func TestBuildDoc_FileNode_KindAndExt(t *testing.T) {
	res := BuildDoc("README.md", "/abs/README.md", mdSections(), []byte(mdSrc), testRef, testVersion, docNow)

	f := res.nodes[0]
	if f.Core.Kind != "doc.File" {
		t.Fatalf("file kind: got %q, want doc.File", f.Core.Kind)
	}
	if f.Core.ID != "README.md#doc" {
		t.Fatalf("file ID: got %q, want README.md#doc", f.Core.ID)
	}
	if f.DocExt == nil || f.DocExt.HeadingLevel != 0 {
		t.Fatalf("file DocExt: got %+v, want HeadingLevel 0 non-nil", f.DocExt)
	}
	if f.CodeExt != nil {
		t.Fatalf("file node must not carry CodeExt")
	}
	// Must satisfy the storage validation contract.
	if err := f.Core.Validate(&res.nodes[0]); err != nil {
		t.Fatalf("file node failed Validate: %v", err)
	}
}

func TestBuildDoc_SlugChainIDs_NestByHeadingDepth(t *testing.T) {
	res := BuildDoc("README.md", "/abs/README.md", mdSections(), []byte(mdSrc), testRef, testVersion, docNow)

	// nodes[0] is the file; sections follow in document order.
	wantIDs := []string{
		"README.md#doc/title",
		"README.md#doc/title/install",
		"README.md#doc/title/install/quick-start",
		"README.md#doc/title/usage",
	}
	wantLevels := []int{1, 2, 3, 2}
	for i, want := range wantIDs {
		n := res.nodes[i+1]
		if n.Core.ID != want {
			t.Errorf("section[%d] ID: got %q, want %q", i, n.Core.ID, want)
		}
		if n.Core.Kind != "doc.Section" {
			t.Errorf("section[%d] kind: got %q, want doc.Section", i, n.Core.Kind)
		}
		if n.DocExt == nil || n.DocExt.HeadingLevel != wantLevels[i] {
			t.Errorf("section[%d] HeadingLevel: got %+v, want %d", i, n.DocExt, wantLevels[i])
		}
	}
}

func TestBuildDoc_ContainmentEdges_FollowNesting(t *testing.T) {
	res := BuildDoc("README.md", "/abs/README.md", mdSections(), []byte(mdSrc), testRef, testVersion, docNow)

	// Expected parent→child by heading nesting.
	want := map[string]string{
		"README.md#doc/title":                     "README.md#doc",               // Title under File
		"README.md#doc/title/install":             "README.md#doc/title",         // Install under Title
		"README.md#doc/title/install/quick-start": "README.md#doc/title/install", // Quick Start under Install
		"README.md#doc/title/usage":               "README.md#doc/title",         // Usage under Title (Install popped)
	}
	got := make(map[string]string, len(res.edges))
	for _, e := range res.edges {
		if e.RelationKind != "doc.contains" {
			t.Errorf("edge relation: got %q, want doc.contains", e.RelationKind)
		}
		if e.ConfidenceTier != ports.EXTRACTED {
			t.Errorf("edge tier: got %q, want EXTRACTED", e.ConfidenceTier)
		}
		if e.AlgoProvenance != algoProvenance {
			t.Errorf("edge provenance: got %q, want %q", e.AlgoProvenance, algoProvenance)
		}
		got[e.TargetNodeID] = e.SourceNodeID
		ec := e
		if err := ec.Validate(); err != nil {
			t.Errorf("edge failed Validate: %v", err)
		}
	}
	for child, parent := range want {
		if got[child] != parent {
			t.Errorf("containment for %q: got parent %q, want %q", child, got[child], parent)
		}
	}
}

func TestBuildDoc_EmptyDoc_FileNodeOnly(t *testing.T) {
	src := []byte("just prose, no headings\n")
	res := BuildDoc("notes.md", "/abs/notes.md", nil, src, testRef, testVersion, docNow)

	if len(res.nodes) != 1 {
		t.Fatalf("empty doc node count: got %d, want 1 (file only)", len(res.nodes))
	}
	if len(res.edges) != 0 {
		t.Fatalf("empty doc edge count: got %d, want 0", len(res.edges))
	}
	if res.nodes[0].Core.Kind != "doc.File" {
		t.Fatalf("empty doc node kind: got %q, want doc.File", res.nodes[0].Core.Kind)
	}
}

func TestBuildDoc_SameTitleSiblings_Disambiguated(t *testing.T) {
	src := []byte("## Overview\n\na\n\n## Overview\n\nb\n")
	sections := []DocSection{
		{Level: 2, Title: "Overview", StartByte: 0, EndByte: 14},
		{Level: 2, Title: "Overview", StartByte: 16, EndByte: 30},
	}
	res := BuildDoc("dup.md", "/abs/dup.md", sections, src, testRef, testVersion, docNow)

	if res.nodes[1].Core.ID != "dup.md#doc/overview" {
		t.Errorf("first overview ID: got %q, want dup.md#doc/overview", res.nodes[1].Core.ID)
	}
	if res.nodes[2].Core.ID != "dup.md#doc/overview-2" {
		t.Errorf("second overview ID: got %q, want dup.md#doc/overview-2", res.nodes[2].Core.ID)
	}
}

// TestBuildDoc_SlugCollision_OverviewOverview2Overview is a regression test for
// the slug ID collision bug: when a file contains [Overview, Overview 2, Overview]
// the second "Overview" would auto-disambiguate to "overview-2" — the same slug
// that "Overview 2" naturally produces — creating a silent duplicate Core.ID.
// The fix tracks all FINAL emitted slugs and increments the suffix counter until
// the candidate is not already occupied.
func TestBuildDoc_SlugCollision_OverviewOverview2Overview(t *testing.T) {
	src := []byte("## Overview\n\na\n\n## Overview 2\n\nb\n\n## Overview\n\nc\n")
	sections := []DocSection{
		{Level: 2, Title: "Overview", StartByte: 0, EndByte: 13},
		{Level: 2, Title: "Overview 2", StartByte: 14, EndByte: 31},
		{Level: 2, Title: "Overview", StartByte: 32, EndByte: 44},
	}
	res := BuildDoc("collision.md", "/abs/collision.md", sections, src, testRef, testVersion, docNow)

	// Must have 1 file node + 3 section nodes.
	if got := len(res.nodes); got != 4 {
		t.Fatalf("node count: got %d, want 4 (1 file + 3 sections)", got)
	}

	// Collect section IDs (skip the file node at index 0).
	ids := make([]string, 3)
	for i := range 3 {
		ids[i] = res.nodes[i+1].Core.ID
	}

	// All three must be distinct — the original bug produced a duplicate "collision.md#doc/overview-2".
	seen := make(map[string]struct{}, 3)
	for _, id := range ids {
		if _, dup := seen[id]; dup {
			t.Fatalf("duplicate Core.ID %q — slug collision bug reproduced; ids=%v", id, ids)
		}
		seen[id] = struct{}{}
	}

	// Exact expected IDs: first "Overview" → overview, "Overview 2" → overview-2,
	// second "Overview" auto-disambiguates to overview-3 (overview-2 is taken).
	wantIDs := []string{
		"collision.md#doc/overview",
		"collision.md#doc/overview-2",
		"collision.md#doc/overview-3",
	}
	for i, want := range wantIDs {
		if ids[i] != want {
			t.Errorf("section[%d] ID: got %q, want %q (full ids=%v)", i, ids[i], want, ids)
		}
	}
}

func TestIsDocPath_RoutesByExtension(t *testing.T) {
	cases := []struct {
		path string
		want bool
	}{
		{"README.md", true},
		{"/a/b/Guide.MD", true},
		{"notes.markdown", true},
		{"main.go", false},
		{"styles.css", false},
		{"data.json", false},
	}
	for _, c := range cases {
		if got := isDocPath(c.path); got != c.want {
			t.Errorf("isDocPath(%q): got %v, want %v", c.path, got, c.want)
		}
	}
}

// fakeDocParser is a thin in-memory DocParserPort returning pre-seeded sections
// per path. A fake is appropriate here per the project test rules (thin seam).
type fakeDocParser struct {
	byPath map[string][]DocSection
	calls  []string
}

func (f *fakeDocParser) ParseDoc(_ context.Context, path string, _ []byte) ([]DocSection, error) {
	f.calls = append(f.calls, path)
	return f.byPath[path], nil
}

func TestRunner_Ingest_RoutesDocFilesThroughDocParser(t *testing.T) {
	root := t.TempDir()
	mdFile := filepath.Join(root, "docs", "README.md")
	goFile := filepath.Join(root, "foo", "foo.go")
	mustWrite(t, mdFile, mdSrc)
	mustWrite(t, goFile, goSrc)

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}
	dp := &fakeDocParser{byPath: map[string][]DocSection{mdFile: mdSections()}}
	storage := newFakeStorage()
	r := NewRunner(parser, storage, WithDocParser(dp))

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	// Doc parser must have seen exactly the markdown file.
	if len(dp.calls) != 1 || dp.calls[0] != mdFile {
		t.Fatalf("doc parser calls: got %v, want [%s]", dp.calls, mdFile)
	}
	// Code parser must NOT have been handed the markdown file.
	if len(parser.calls) != 1 {
		t.Fatalf("code parser call batches: got %d, want 1", len(parser.calls))
	}
	for _, p := range parser.calls[0] {
		if isDocPath(p) {
			t.Fatalf("markdown file %q leaked into the code path", p)
		}
	}

	var docFile, docSection, codeNodes int
	for _, n := range storage.nodes {
		switch {
		case n.Core.Kind == "doc.File":
			docFile++
		case n.Core.Kind == "doc.Section":
			docSection++
		case len(n.Core.Kind) >= 5 && n.Core.Kind[:5] == "code.":
			codeNodes++
		}
	}
	if docFile != 1 {
		t.Errorf("doc.File nodes: got %d, want 1", docFile)
	}
	if docSection != 4 {
		t.Errorf("doc.Section nodes: got %d, want 4", docSection)
	}
	if codeNodes == 0 {
		t.Errorf("expected code nodes from the .go file, got 0")
	}
}

// TestRunner_Ingest_DotMarkdownFile_CollectedAndRouted is a regression test for
// the bug where .markdown files were silently dropped by the walker (langIDForPath
// returned "" for ".markdown") and therefore never handed to the doc parser.
// After the fix both .md and .markdown files must be collected, routed through the
// doc parser, and produce doc.File / doc.Section nodes.
func TestRunner_Ingest_DotMarkdownFile_CollectedAndRouted(t *testing.T) {
	root := t.TempDir()
	markdownFile := filepath.Join(root, "guide.markdown")
	mustWrite(t, markdownFile, mdSrc)

	dp := &fakeDocParser{byPath: map[string][]DocSection{markdownFile: mdSections()}}
	storage := newFakeStorage()
	// No code parser calls expected (only the .markdown file exists).
	r := NewRunner(&fakeParser{byPath: map[string]ports.ParsedFile{}}, storage, WithDocParser(dp))

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	// Doc parser must have been called with the .markdown file.
	if len(dp.calls) != 1 || dp.calls[0] != markdownFile {
		t.Fatalf(".markdown file not routed to doc parser; dp.calls=%v", dp.calls)
	}

	var docFile, docSection int
	for _, n := range storage.nodes {
		switch n.Core.Kind {
		case "doc.File":
			docFile++
		case "doc.Section":
			docSection++
		}
	}
	if docFile != 1 {
		t.Errorf("doc.File nodes: got %d, want 1", docFile)
	}
	if docSection != 4 {
		t.Errorf("doc.Section nodes from .markdown: got %d, want 4", docSection)
	}
}
