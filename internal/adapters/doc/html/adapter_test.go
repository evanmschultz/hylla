package htmladapter_test

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/doc/html"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// testRef is a stable ArtifactRef used across all test cases. The ArtifactID
// must be non-empty per ports.NodeCore.Validate (SPEC §2.10).
var testRef = core.ArtifactRef{
	ArtifactID: "github.com/evanmschultz/hylla",
	Branch:     "polyglot-foundation",
}

// TestAdapter_Parse_EmptyPath verifies that Parse returns an error for an
// empty path rather than silently emitting an invalid result.
func TestAdapter_Parse_EmptyPath(t *testing.T) {
	t.Parallel()
	a := htmladapter.New(testRef)
	_, err := a.Parse("", []byte("<html></html>"))
	if err == nil {
		t.Fatal("expected error for empty path, got nil")
	}
}

// TestAdapter_Parse_ResultValidates verifies that every successful Parse call
// returns a result that passes ports.DocParseResult.Validate — the core A2 AC.
func TestAdapter_Parse_ResultValidates(t *testing.T) {
	t.Parallel()
	a := htmladapter.New(testRef)
	result, err := a.Parse("/docs/index.html", []byte(`<html><body><h1>Title</h1></body></html>`))
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("result.Validate failed: %v", err)
	}
}

// TestAdapter_Parse covers the AC-required behavioral cases via table-driven
// tests with inline HTML fixtures.
func TestAdapter_Parse(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name  string
		src   string
		check func(t *testing.T, result ports.DocParseResult)
	}{
		{
			// AC-A3 + tolerant parser: malformed HTML (unclosed tags, missing
			// doctype) must parse without error and still produce a doc.document
			// root node.
			name: "malformed but parseable HTML",
			src:  `<html><body><h2>Intro<p>Some text</body>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed on malformed HTML: %v", err)
				}
				docCount := 0
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.document" {
						docCount++
					}
				}
				if docCount == 0 {
					t.Error("expected at least one doc.document node for malformed HTML")
				}
			},
		},
		{
			// AC-A2 + heading extraction: h1, h2, h3 elements become doc.section
			// nodes with the correct HeadingLevel in DocExt.
			name: "heading extraction with depth h1 h2 h3",
			src: `<html><body>
				<h1>Chapter One</h1>
				<h2>Section 1.1</h2>
				<h3>Subsection 1.1.1</h3>
			</body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				wantLevels := map[int]bool{1: false, 2: false, 3: false}
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.section" && n.DocExt != nil {
						if _, ok := wantLevels[n.DocExt.HeadingLevel]; ok {
							wantLevels[n.DocExt.HeadingLevel] = true
						}
					}
				}
				for level, found := range wantLevels {
					if !found {
						t.Errorf("expected doc.section with HeadingLevel=%d, not found", level)
					}
				}
			},
		},
		{
			// AC-A2 + stable id: a structural element bearing a stable id
			// attribute becomes a doc.section node.
			name: "element with stable id attribute becomes section",
			src:  `<html><body><section id="installation"><p>How to install.</p></section></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.section" {
						found = true
					}
				}
				if !found {
					t.Error("expected a doc.section node for element with stable id")
				}
			},
		},
		{
			// AC-A2 + heading text: Content field of a doc.section node must
			// carry the heading text.
			name: "heading text captured in node content",
			src:  `<html><body><h2>Getting Started</h2></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.section" && strings.Contains(n.Core.Content, "Getting Started") {
						return
					}
				}
				t.Error("expected doc.section node with Content containing 'Getting Started'")
			},
		},
		{
			// AC-A2 + repo-relative link: an <a href> with a repo-relative path
			// emits a DocReferenceCandidate with Kind=DocRefRelativePath.
			name: "repo-relative link candidate",
			src:  `<html><body><a href="/docs/contributing.md">Contributing</a></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefRelativePath && c.TargetHint == "/docs/contributing.md" {
						return
					}
				}
				t.Error("expected DocRefRelativePath candidate for /docs/contributing.md")
			},
		},
		{
			// AC-A2 + fragment anchor: an <a href="#section"> emits a
			// DocReferenceCandidate with Kind=DocRefFragmentAnchor.
			name: "same-document fragment anchor candidate",
			src:  `<html><body><a href="#installation">Install</a></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefFragmentAnchor && c.AnchorText == "installation" {
						return
					}
				}
				t.Error("expected DocRefFragmentAnchor candidate with AnchorText='installation'")
			},
		},
		{
			// AC-A2 + pre/code evidence: a <pre><code> block emits a
			// DocRefFencedCode candidate.
			name: "pre code block emits fenced-code candidate",
			src:  `<html><body><pre><code>import "fmt"</code></pre></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefFencedCode {
						return
					}
				}
				t.Error("expected DocRefFencedCode candidate for pre/code block")
			},
		},
		{
			// AC-A2 + script/style stripping: text inside <script> and <style>
			// elements must NOT appear in any section node's Content field.
			name: "script and style content does not pollute section text",
			src: `<html><head>
				<style>.foo { color: red; }</style>
				<script>alert('xss')</script>
			</head><body>
				<h1>Real Title</h1>
				<script>var secret = 42;</script>
				<style>h1 { font-size: 2em; }</style>
			</body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				pollutants := []string{
					".foo", "color: red", "alert", "xss", "secret", "font-size",
				}
				for _, n := range result.Nodes {
					for _, p := range pollutants {
						if strings.Contains(n.Core.Content, p) {
							t.Errorf("node %q Content contains script/style pollution %q: content=%q",
								n.Core.ID, p, n.Core.Content)
						}
					}
				}
			},
		},
		{
			// External URLs are NOT emitted as repo-relative candidates.
			name: "external URL is not a repo-relative candidate",
			src:  `<html><body><a href="https://example.com/page">External</a></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefRelativePath && strings.Contains(c.TargetHint, "example.com") {
						t.Errorf("external URL should not emit DocRefRelativePath candidate: %+v", c)
					}
				}
			},
		},
		{
			// All doc.* nodes must carry a non-nil DocExt pointer — the
			// NodeCore.Validate kind-prefix ↔ extension invariant (SPEC §2.10).
			name: "all doc nodes have non-nil DocExt",
			src:  `<html><body><h1>Title</h1><h2>Section</h2></body></html>`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				for i, n := range result.Nodes {
					if strings.HasPrefix(n.Core.Kind, "doc.") && n.DocExt == nil {
						t.Errorf("node[%d] kind=%q has nil DocExt", i, n.Core.Kind)
					}
				}
			},
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			a := htmladapter.New(testRef)
			result, err := a.Parse("/test/doc.html", []byte(tc.src))
			if err != nil {
				t.Fatalf("Parse returned unexpected error: %v", err)
			}
			tc.check(t, result)
		})
	}
}

// TestNew_ZeroArtifactRef verifies that New with an empty ArtifactRef does not
// panic, but Parse will produce results that fail Validate (ArtifactID empty).
// This test documents the boundary contract: the caller is responsible for
// providing a valid ArtifactRef.
func TestNew_ZeroArtifactRef(t *testing.T) {
	t.Parallel()
	a := htmladapter.New(core.ArtifactRef{}) // zero value
	_, err := a.Parse("/doc.html", []byte(`<html><body><h1>Hi</h1></body></html>`))
	// Must return an error because NodeCore.ArtifactRef.ArtifactID is empty.
	if err == nil {
		t.Fatal("expected error for empty ArtifactRef.ArtifactID, got nil")
	}
}

// TestAdapter_Parse_DocURISet verifies that DocExt.URI is set to the expected
// file:// URI for every emitted node.
func TestAdapter_Parse_DocURISet(t *testing.T) {
	t.Parallel()
	a := htmladapter.New(testRef)
	result, err := a.Parse("/docs/guide.html", []byte(`<html><body><h1>Guide</h1></body></html>`))
	if err != nil {
		t.Fatalf("Parse error: %v", err)
	}
	for _, n := range result.Nodes {
		if n.DocExt == nil {
			t.Fatalf("node %q has nil DocExt", n.Core.ID)
		}
		if n.DocExt.URI != "file:///docs/guide.html" {
			t.Errorf("node %q URI = %q, want %q", n.Core.ID, n.DocExt.URI, "file:///docs/guide.html")
		}
	}
}
