package cssadapter_test

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/doc/css"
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
	a := cssadapter.New(testRef)
	_, err := a.Parse("", []byte("body { color: red; }"))
	if err == nil {
		t.Fatal("expected error for empty path, got nil")
	}
}

// TestAdapter_Parse_ResultValidates verifies that every successful Parse call
// returns a result that passes ports.DocParseResult.Validate — the core AC.
func TestAdapter_Parse_ResultValidates(t *testing.T) {
	t.Parallel()
	a := cssadapter.New(testRef)
	result, err := a.Parse("/styles.css", []byte("body { color: blue; }"))
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("result.Validate failed: %v", err)
	}
}

// TestAdapter_Parse covers AC-required behavioral cases via table-driven tests
// with inline CSS fixtures.
func TestAdapter_Parse(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name  string
		src   string
		check func(t *testing.T, result ports.DocParseResult)
	}{
		{
			// AC: grouped selector ruleset emits doc.document + doc.section nodes.
			name: "grouped selector ruleset",
			src:  `h1, h2, h3 { font-size: 2em; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				docCount := 0
				sectionCount := 0
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.document" {
						docCount++
					}
					if n.Core.Kind == "doc.section" {
						sectionCount++
					}
				}
				if docCount == 0 {
					t.Error("expected at least one doc.document node")
				}
				if sectionCount == 0 {
					t.Error("expected at least one doc.section node for selector ruleset")
				}
			},
		},
		{
			// AC: nested at-rule (@media) emits a doc.section node.
			name: "nested media query at-rule",
			src: `@media (max-width: 600px) {
				body { margin: 0; }
			}`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.section" && strings.Contains(n.Core.Content, "@media") {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected doc.section node for @media at-rule")
				}
			},
		},
		{
			// AC: @import with url(...) emits DocRefImportURL candidate.
			name: "@import with url() reference",
			src:  `@import url('https://fonts.googleapis.com/css2?family=Roboto');`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefImportURL && c.SourceNodeID != "" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefImportURL candidate for @import")
				}
			},
		},
		{
			// AC: url(...) in rules emits DocRefImportURL candidate.
			name: "url() function reference in rule",
			src: `body {
				background-image: url('images/bg.png');
			}`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefImportURL {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefImportURL candidate for url() function")
				}
			},
		},
		{
			// AC: #id selector emits DocRefSelector candidate.
			name: "id selector reference",
			src:  `#main { width: 100%; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && strings.Contains(c.SelectorText, "#") {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector candidate for #id selector")
				}
			},
		},
		{
			// AC: .class selector emits DocRefSelector candidate.
			name: "class selector reference",
			src:  `.container { max-width: 1200px; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && strings.Contains(c.SelectorText, ".") {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector candidate for .class selector")
				}
			},
		},
		{
			// AC: [data-*] attribute selector emits DocRefSelector candidate.
			name: "attribute selector reference",
			src:  `[data-theme="dark"] { background: #000; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && strings.Contains(c.SelectorText, "[") {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector candidate for [data-*] selector")
				}
			},
		},
		{
			// AC: all doc.* nodes must carry a non-nil DocExt pointer.
			name: "all doc nodes have non-nil DocExt",
			src:  `body { color: red; } h1 { font-size: 2em; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				for i, n := range result.Nodes {
					if strings.HasPrefix(n.Core.Kind, "doc.") && n.DocExt == nil {
						t.Errorf("node[%d] kind=%q has nil DocExt", i, n.Core.Kind)
					}
				}
			},
		},
		{
			// AC: complex selector with combinator and pseudo-class.
			name: "complex selector with combinator",
			src:  `div > p:first-child { margin-top: 0; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				// Should emit a doc.section for the selector.
				found := false
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.section" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected doc.section node for complex selector")
				}
			},
		},
		{
			// AC: multiple at-rules.
			name: "multiple at-rules",
			src: `@import url('base.css');
@media (max-width: 768px) { body { font-size: 14px; } }
@supports (display: grid) { body { display: grid; } }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				// Should have at least one doc.section for each at-rule.
				atRuleCount := 0
				for _, n := range result.Nodes {
					if n.Core.Kind == "doc.section" && strings.HasPrefix(n.Core.Content, "@") {
						atRuleCount++
					}
				}
				if atRuleCount < 2 {
					t.Errorf("expected at least 2 doc.section nodes for at-rules, got %d", atRuleCount)
				}
			},
		},
		{
			// AC: NodeCore.FilePath is set correctly.
			name: "NodeCore FilePath is set",
			src:  `body { color: blue; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				for _, n := range result.Nodes {
					if n.Core.FilePath == "" {
						t.Errorf("node %q FilePath is empty", n.Core.ID)
					}
					if n.Core.FilePath != "/test/styles.css" {
						t.Errorf("node %q FilePath = %q, want /test/styles.css", n.Core.ID, n.Core.FilePath)
					}
				}
			},
		},
		{
			// AC: escaped CSS identifiers are preserved in SelectorText (Tailwind regression).
			name: "escaped selector identifiers",
			src:  `.md\:flex { display: flex; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && c.SelectorText == ".md\\:flex" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector with exact SelectorText == \".md\\\\:flex\", but not found")
				}
			},
		},
		{
			// AC: #id selector is emitted with exact SelectorText.
			name: "exact id selector value",
			src:  `#main { width: 100%; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && c.SelectorText == "#main" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector with exact SelectorText == \"#main\"")
				}
			},
		},
		{
			// AC: .class selector is emitted with exact SelectorText.
			name: "exact class selector value",
			src:  `.container { max-width: 1200px; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && c.SelectorText == ".container" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector with exact SelectorText == \".container\"")
				}
			},
		},
		{
			// AC: [data-*] attribute selector is emitted with exact SelectorText.
			name: "exact attribute selector value",
			src:  `[data-theme="dark"] { background: #000; }`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefSelector && c.SelectorText == "[data-theme=\"dark\"]" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefSelector with exact SelectorText == \"[data-theme=\\\"dark\\\"]\"")
				}
			},
		},
		{
			// AC: @import with exact ImportPath value (cleaned of url() wrapper and quotes).
			name: "exact import path value",
			src:  `@import url('fonts.css');`,
			check: func(t *testing.T, result ports.DocParseResult) {
				t.Helper()
				if err := result.Validate(); err != nil {
					t.Fatalf("result.Validate failed: %v", err)
				}
				found := false
				for _, c := range result.Candidates {
					if c.Kind == ports.DocRefImportURL && c.ImportPath == "fonts.css" {
						found = true
						break
					}
				}
				if !found {
					t.Error("expected DocRefImportURL with exact ImportPath == \"fonts.css\" (url() wrapper and quotes stripped)")
				}
			},
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			a := cssadapter.New(testRef)
			result, err := a.Parse("/test/styles.css", []byte(tc.src))
			if err != nil {
				t.Fatalf("Parse returned unexpected error: %v", err)
			}
			tc.check(t, result)
		})
	}
}

// TestAdapter_Parse_MalformedCSS verifies that the adapter's behavior with malformed CSS.
// AC: malformed CSS (unclosed blocks, syntax errors) is handled gracefully — the tdewolff
// parser is tolerant and parses what it can. The result still passes DocParseResult.Validate
// as long as every emitted node carries a valid ArtifactRef (guaranteed by the adapter).
func TestAdapter_Parse_MalformedCSS(t *testing.T) {
	t.Parallel()
	a := cssadapter.New(testRef)

	// Unclosed block: ".foo { color: " with no closing "}"
	// The parser tolerates this and parses the incomplete selector.
	result, err := a.Parse("/test/malformed.css", []byte(`.foo { color: `))
	if err != nil {
		t.Fatalf("Parse returned unexpected error: %v", err)
	}
	// Result must still validate (ArtifactRef is set on every node).
	if err := result.Validate(); err != nil {
		t.Fatalf("result.Validate failed: %v", err)
	}
	// The parser may emit partial results for the unclosed selector.
	// We document the contract: the adapter tolerates incomplete CSS.
	if len(result.Nodes) == 0 {
		t.Error("expected at least the document node for malformed CSS")
	}
	// Verify that the tolerant parser emitted a real partial artifact: a
	// DocRefSelector candidate for ".foo" from the incomplete ruleset.
	found := false
	for _, c := range result.Candidates {
		if c.Kind == ports.DocRefSelector && c.SelectorText == ".foo" {
			found = true
			break
		}
	}
	if !found {
		t.Error("expected DocRefSelector candidate with SelectorText == \".foo\" for partial ruleset .foo { color: ")
	}
}

// TestNew_ZeroArtifactRef verifies that New with an empty ArtifactRef does not
// panic, but Parse will produce results that fail Validate (ArtifactID empty).
// This test documents the boundary contract: the caller is responsible for
// providing a valid ArtifactRef.
func TestNew_ZeroArtifactRef(t *testing.T) {
	t.Parallel()
	a := cssadapter.New(core.ArtifactRef{}) // zero value
	_, err := a.Parse("/styles.css", []byte(`body { color: red; }`))
	// Must return an error because NodeCore.ArtifactRef.ArtifactID is empty.
	if err == nil {
		t.Fatal("expected error for empty ArtifactRef.ArtifactID, got nil")
	}
}

// TestAdapter_Parse_ReportsCandidates verifies that multiple reference kinds are
// collected correctly in the same CSS file.
func TestAdapter_Parse_ReportsCandidates(t *testing.T) {
	t.Parallel()
	a := cssadapter.New(testRef)
	src := `
@import url('fonts.css');
.header { background: url('header-bg.png'); }
#main { color: blue; }
[data-hidden="true"] { display: none; }
`
	result, err := a.Parse("/test/combined.css", []byte(src))
	if err != nil {
		t.Fatalf("Parse error: %v", err)
	}
	if err := result.Validate(); err != nil {
		t.Fatalf("result.Validate failed: %v", err)
	}

	// Verify we have at least one candidate of each kind.
	hasImportURL := false
	hasSelector := false

	for _, c := range result.Candidates {
		if c.Kind == ports.DocRefImportURL {
			hasImportURL = true
		}
		if c.Kind == ports.DocRefSelector {
			hasSelector = true
		}
	}

	if !hasImportURL {
		t.Error("expected at least one DocRefImportURL candidate")
	}
	if !hasSelector {
		t.Error("expected at least one DocRefSelector candidate")
	}
}
