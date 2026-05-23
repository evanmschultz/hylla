// Package markdown_test exercises the Goldmark-backed Markdown adapter using
// real parser behavior and inline fixtures. No mocks, no testcontainers — the
// boundary is a pure parser adapter with no external system dependency.
//
// Test naming convention: TestFuncName_State_Expected.
// Coverage target: ≥ 90% (70% hard floor per CLAUDE.md).
//
// Authoritative source: DROP_12 droplet_12_2 AC A4-A6.
package markdown_test

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/doc/markdown"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestNew_ReturnsNonNilAdapter verifies the constructor returns a usable
// *Adapter.
func TestNew_ReturnsNonNilAdapter(t *testing.T) {
	a := markdown.New()
	if a == nil {
		t.Fatal("New() returned nil")
	}
}

// TestParse_EmptySource_FailsLoud verifies that an empty src triggers the
// fail-loud error path rather than emitting a result.
func TestParse_EmptySource_FailsLoud(t *testing.T) {
	a := markdown.New()
	_, err := a.Parse("/abs/path/to/doc.md", []byte{})
	if err == nil {
		t.Fatal("expected non-nil error for empty source, got nil")
	}
}

// TestParse_RelativePath_FailsLoud verifies that a non-absolute path triggers
// the fail-loud error path.
func TestParse_RelativePath_FailsLoud(t *testing.T) {
	a := markdown.New()
	_, err := a.Parse("relative/path/doc.md", []byte("# Hello"))
	if err == nil {
		t.Fatal("expected non-nil error for relative path, got nil")
	}
}

// TestParse_ResultPassesValidate verifies that every result emitted by the
// adapter passes ports.DocParseResult.Validate — the port-boundary gate.
func TestParse_ResultPassesValidate(t *testing.T) {
	cases := []struct {
		name string
		src  string
	}{
		{"single_heading", "# Hello"},
		{"nested_headings", "# Top\n\n## Sub\n\n### Deep"},
		{"relative_link", "[Guide](./guide.md)"},
		{"fenced_code", "```go\nfmt.Println()\n```"},
		{"mixed", "# Title\n\n[link](../other.md)\n\n```python\nprint()\n```"},
	}
	a := markdown.New()
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			result, err := a.Parse("/project/docs/page.md", []byte(tc.src))
			if err != nil {
				t.Fatalf("unexpected parse error: %v", err)
			}
			if err := result.Validate(); err != nil {
				t.Fatalf("DocParseResult.Validate() failed: %v", err)
			}
		})
	}
}

// TestParse_SingleHeading verifies that a single ATX heading produces a
// doc.document root node and one doc.section node with HeadingLevel == 1.
func TestParse_SingleHeading_ProducesDocumentAndSection(t *testing.T) {
	a := markdown.New()
	src := []byte("# Introduction\n\nSome text.")
	result, err := a.Parse("/abs/docs/readme.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}

	if len(result.Nodes) < 2 {
		t.Fatalf("expected at least 2 nodes (document + section), got %d", len(result.Nodes))
	}

	// First node must be doc.document.
	docNode := result.Nodes[0]
	if docNode.Core.Kind != "doc.document" {
		t.Errorf("nodes[0].Kind = %q, want %q", docNode.Core.Kind, "doc.document")
	}
	if docNode.DocExt == nil {
		t.Fatal("nodes[0].DocExt is nil")
	}
	if docNode.DocExt.HeadingLevel != 0 {
		t.Errorf("doc.document HeadingLevel = %d, want 0", docNode.DocExt.HeadingLevel)
	}

	// Second node must be doc.section at level 1.
	sec := result.Nodes[1]
	if sec.Core.Kind != "doc.section" {
		t.Errorf("nodes[1].Kind = %q, want %q", sec.Core.Kind, "doc.section")
	}
	if sec.DocExt == nil {
		t.Fatal("nodes[1].DocExt is nil")
	}
	if sec.DocExt.HeadingLevel != 1 {
		t.Errorf("doc.section HeadingLevel = %d, want 1", sec.DocExt.HeadingLevel)
	}
}

// TestParse_HeadingWithExplicitID verifies that a heading with an explicit
// {#my-id} attribute still yields a doc.section node and passes Validate.
func TestParse_HeadingWithExplicitID_ProducesSection(t *testing.T) {
	a := markdown.New()
	// Goldmark supports explicit heading IDs via parser.WithAttribute().
	src := []byte("## Installation {#install}\n\nText here.")
	result, err := a.Parse("/abs/docs/guide.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("Validate() failed: %v", err)
	}

	// We should have at least document + one section.
	if len(result.Nodes) < 2 {
		t.Fatalf("expected ≥ 2 nodes, got %d", len(result.Nodes))
	}
	sec := result.Nodes[1]
	if sec.Core.Kind != "doc.section" {
		t.Errorf("nodes[1].Kind = %q, want doc.section", sec.Core.Kind)
	}
	if sec.DocExt.HeadingLevel != 2 {
		t.Errorf("HeadingLevel = %d, want 2", sec.DocExt.HeadingLevel)
	}
}

// TestParse_NestedHeadings_PreservesDepth verifies that H1, H2, and H3
// headings each produce a doc.section with the correct HeadingLevel (1, 2, 3).
func TestParse_NestedHeadings_PreservesDepth(t *testing.T) {
	a := markdown.New()
	src := []byte("# Top\n\n## Middle\n\n### Deep\n")
	result, err := a.Parse("/abs/docs/nested.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("Validate() failed: %v", err)
	}

	// Expect nodes: [doc.document, doc.section(1), doc.section(2), doc.section(3)]
	if len(result.Nodes) != 4 {
		t.Fatalf("expected 4 nodes, got %d: %v", len(result.Nodes), nodeKinds(result.Nodes))
	}
	wantLevels := []int{0, 1, 2, 3}
	for i, want := range wantLevels {
		got := result.Nodes[i].DocExt.HeadingLevel
		if got != want {
			t.Errorf("nodes[%d].HeadingLevel = %d, want %d", i, got, want)
		}
	}
}

// TestParse_RepoRelativeLink_EmitsCandidate verifies that a repo-relative
// Markdown link produces a DocRefRelativePath candidate with the correct
// TargetHint and passes Validate.
func TestParse_RepoRelativeLink_EmitsCandidate(t *testing.T) {
	a := markdown.New()
	src := []byte("See [the guide](./guide.md) for details.")
	result, err := a.Parse("/abs/docs/readme.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("Validate() failed: %v", err)
	}

	if len(result.Candidates) == 0 {
		t.Fatal("expected at least one candidate for relative link, got none")
	}
	found := false
	for _, c := range result.Candidates {
		if c.Kind == ports.DocRefRelativePath && c.TargetHint == "./guide.md" {
			found = true
			break
		}
	}
	if !found {
		t.Errorf("no DocRefRelativePath candidate with TargetHint=./guide.md found; candidates: %v", result.Candidates)
	}
}

// TestParse_AbsoluteURL_NoCandidate verifies that an absolute HTTP URL does
// NOT produce a DocRefRelativePath candidate (only repo-relative links are
// surfaced).
func TestParse_AbsoluteURL_NoCandidate(t *testing.T) {
	a := markdown.New()
	src := []byte("Visit [example](https://example.com) for more.")
	result, err := a.Parse("/abs/docs/readme.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	for _, c := range result.Candidates {
		if c.Kind == ports.DocRefRelativePath {
			t.Errorf("unexpected DocRefRelativePath candidate for absolute URL: %v", c)
		}
	}
}

// TestParse_FencedCodeBlock_EmitsCandidate verifies that a fenced code block
// with a language tag produces a DocRefFencedCode candidate carrying the lang
// tag in TargetHint and ImportPath, and passes Validate.
func TestParse_FencedCodeBlock_EmitsCandidate(t *testing.T) {
	a := markdown.New()
	src := []byte("```go\nfmt.Println(\"hello\")\n```\n")
	result, err := a.Parse("/abs/docs/example.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("Validate() failed: %v", err)
	}

	if len(result.Candidates) == 0 {
		t.Fatal("expected at least one candidate for fenced code block, got none")
	}
	found := false
	for _, c := range result.Candidates {
		if c.Kind == ports.DocRefFencedCode && c.TargetHint == "go" {
			found = true
			if c.ImportPath != "go" {
				t.Errorf("ImportPath = %q, want %q", c.ImportPath, "go")
			}
			break
		}
	}
	if !found {
		t.Errorf("no DocRefFencedCode candidate with TargetHint=go; candidates: %v", result.Candidates)
	}
}

// TestParse_FencedCodeBlock_NoLang_NoCandidate verifies that a fenced code
// block without a language tag does NOT produce a candidate.
func TestParse_FencedCodeBlock_NoLang_NoCandidate(t *testing.T) {
	a := markdown.New()
	src := []byte("```\nsome plain text\n```\n")
	result, err := a.Parse("/abs/docs/example.md", src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	for _, c := range result.Candidates {
		if c.Kind == ports.DocRefFencedCode {
			t.Errorf("unexpected DocRefFencedCode candidate for code block without lang: %v", c)
		}
	}
}

// TestParse_DocDocumentNodeFields verifies the mandatory port-boundary fields
// on the doc.document root node: ID non-empty, ArtifactRef.ArtifactID == path,
// Kind == "doc.document", DocExt non-nil, URI set.
func TestParse_DocDocumentNodeFields(t *testing.T) {
	a := markdown.New()
	const path = "/abs/project/readme.md"
	src := []byte("# Hello")
	result, err := a.Parse(path, src)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}

	doc := result.Nodes[0]
	if doc.Core.ID == "" {
		t.Error("doc.document Core.ID is empty")
	}
	if doc.Core.ArtifactRef.ArtifactID != path {
		t.Errorf("ArtifactRef.ArtifactID = %q, want %q", doc.Core.ArtifactRef.ArtifactID, path)
	}
	if doc.Core.Kind != "doc.document" {
		t.Errorf("Kind = %q, want doc.document", doc.Core.Kind)
	}
	if doc.DocExt == nil {
		t.Fatal("DocExt is nil")
	}
	if !strings.HasPrefix(doc.DocExt.URI, "file://") {
		t.Errorf("URI = %q, want file:// prefix", doc.DocExt.URI)
	}
	if doc.Core.CreatedAt.IsZero() {
		t.Error("CreatedAt is zero")
	}
}

// nodeKinds is a test helper that returns a slice of Kind strings for
// diagnostic messages.
func nodeKinds(nodes []ports.Node) []string {
	kinds := make([]string, len(nodes))
	for i, n := range nodes {
		kinds[i] = n.Core.Kind
	}
	return kinds
}
