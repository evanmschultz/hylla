// Package markdown provides a pure Goldmark-backed adapter that parses
// Markdown source files and emits [ports.DocParseResult] values for the
// Hylla graph-ingest pipeline.
//
// The adapter is stateless beyond the Goldmark parser instance it holds.
// It has no network I/O, no filesystem reads (raw bytes are caller-supplied),
// and no external dependencies beyond github.com/yuin/goldmark.
//
// Authoritative source: DROP_12 droplet_12_2 AC A1-A6.
// Supporting refs: SPEC §4.2.1 doc.* node family, §2.10 DocParseResult,
// [[fail-loud-always]] discipline.
package markdown

import (
	"bytes"
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/yuin/goldmark"
	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/extension"
	"github.com/yuin/goldmark/parser"
	"github.com/yuin/goldmark/text"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Adapter is a pure Markdown doc-adapter backed by Goldmark. It parses
// Markdown source bytes and emits [ports.DocParseResult] values carrying
// doc.* graph nodes and unresolved [ports.DocReferenceCandidate] entries.
//
// Construct via [New]. The zero value is not valid.
type Adapter struct {
	md goldmark.Markdown
}

// New constructs a ready-to-use [Adapter] with Goldmark configured to use:
//   - extension.GFM (GitHub Flavored Markdown — tables, strikethrough, task
//     lists, auto-link)
//   - parser.WithAutoHeadingID() — automatically generate IDs for headings
//   - parser.WithAttribute() — support explicit {#id .class} heading attrs
//
// The Goldmark instance is shared across all [Adapter.Parse] calls; it is
// safe for concurrent use because Goldmark parsers hold no per-call mutable
// state at the top level.
func New() *Adapter {
	md := goldmark.New(
		goldmark.WithExtensions(extension.GFM),
		goldmark.WithParserOptions(
			parser.WithAutoHeadingID(),
			parser.WithAttribute(),
		),
	)
	return &Adapter{md: md}
}

// Parse parses the Markdown source bytes src, which must represent the
// contents of the file at path. It returns a [ports.DocParseResult] carrying:
//   - A "doc.document" root [ports.Node] for the file itself.
//   - One "doc.section" [ports.Node] for each ATX or Setext heading in the
//     document, with [ports.DocNodeExt.HeadingLevel] set to the heading depth
//     (1–6).
//   - Zero or more [ports.DocReferenceCandidate] entries for repo-relative
//     Markdown links (kind [ports.DocRefRelativePath]) and fenced code blocks
//     whose language tag names a programming language (kind
//     [ports.DocRefFencedCode]).
//
// Fail-loud rules per [[fail-loud-always]]:
//   - If src is empty, Parse returns a non-nil error immediately.
//   - If path is not an absolute filesystem path, Parse returns a non-nil
//     error immediately.
//
// Parse does NOT call [ports.DocParseResult.Validate]; the caller is
// responsible for validation at the port boundary before passing the result
// to the service layer.
func (a *Adapter) Parse(path string, src []byte) (ports.DocParseResult, error) {
	if len(src) == 0 {
		return ports.DocParseResult{}, fmt.Errorf(
			"markdown: Parse: empty source for path %q: source must be non-empty", path,
		)
	}
	if !filepath.IsAbs(path) {
		return ports.DocParseResult{}, fmt.Errorf(
			"markdown: Parse: path %q is not absolute: an absolute filesystem path is required", path,
		)
	}

	// Build a file URI from path for use in DocNodeExt.URI fields.
	fileURI := "file://" + path

	// Parse the document into a Goldmark AST. We supply a reader over src;
	// the resulting root node is a *ast.Document.
	reader := text.NewReader(src)
	pctx := a.md.Parser().Parse(reader)

	// Use path as the ArtifactID so every emitted node carries a non-empty
	// ArtifactRef — required by NodeCore.Validate per SPEC §2.10.
	artifactRef := core.ArtifactRef{ArtifactID: path}
	now := time.Now().UTC()

	// docID is the stable node ID for the doc.document root node. Using the
	// path directly gives a corpus-unique, human-readable identifier.
	docID := "doc:document:" + path

	docNode := ports.Node{
		Core: ports.NodeCore{
			ID:          docID,
			ArtifactRef: artifactRef,
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "doc.document",
			Content:     string(src),
			Language:    "en",
			CreatedAt:   now,
			UpdatedAt:   now,
		},
		DocExt: &ports.DocNodeExt{
			URI:          fileURI,
			HeadingLevel: 0, // not a heading node
		},
	}

	result := ports.DocParseResult{
		Nodes: []ports.Node{docNode},
	}

	// sectionIndex counts headings so each section node gets a unique ID.
	sectionIndex := 0

	// Walk the Goldmark AST and collect headings, links, and fenced code
	// blocks. All Goldmark-specific AST types are confined to this closure.
	err := ast.Walk(pctx, func(n ast.Node, entering bool) (ast.WalkStatus, error) {
		if !entering {
			return ast.WalkContinue, nil
		}

		switch node := n.(type) {
		case *ast.Heading:
			sectionIndex++
			level := node.Level
			// Derive heading text from its literal child segments.
			headingText := extractText(node, src)
			// Prefer an explicit {#id} attribute over the auto-generated one.
			headingID := extractID(node)
			if headingID == "" {
				headingID = fmt.Sprintf("heading-%d", sectionIndex)
			}

			sectionNodeID := fmt.Sprintf("doc:section:%s:%s", path, headingID)
			sectionNode := ports.Node{
				Core: ports.NodeCore{
					ID:          sectionNodeID,
					ArtifactRef: artifactRef,
					Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
					Kind:        "doc.section",
					Content:     headingText,
					Language:    "en",
					CreatedAt:   now,
					UpdatedAt:   now,
				},
				DocExt: &ports.DocNodeExt{
					URI:          fileURI,
					HeadingLevel: level,
				},
			}
			result.Nodes = append(result.Nodes, sectionNode)

		case *ast.Link:
			dest := string(node.Destination)
			if isRepoRelativeLink(dest) {
				cand := ports.DocReferenceCandidate{
					Kind:         ports.DocRefRelativePath,
					SourceNodeID: docID,
					TargetHint:   dest,
				}
				result.Candidates = append(result.Candidates, cand)
			}

		case *ast.FencedCodeBlock:
			lang := extractCodeBlockLang(node, src)
			if lang != "" {
				cand := ports.DocReferenceCandidate{
					Kind:         ports.DocRefFencedCode,
					SourceNodeID: docID,
					TargetHint:   lang,
					ImportPath:   lang,
				}
				result.Candidates = append(result.Candidates, cand)
			}
		}

		return ast.WalkContinue, nil
	})
	if err != nil {
		return ports.DocParseResult{}, fmt.Errorf("markdown: Parse: AST walk: %w", err)
	}

	return result, nil
}

// extractText returns the concatenated literal text content of an AST node's
// children by reading their text segments from the source bytes.
func extractText(n ast.Node, src []byte) string {
	var buf bytes.Buffer
	for child := n.FirstChild(); child != nil; child = child.NextSibling() {
		if t, ok := child.(*ast.Text); ok {
			seg := t.Segment
			buf.Write(seg.Value(src))
		}
	}
	return buf.String()
}

// extractID returns the value of the "id" attribute on n, if present. Used to
// retrieve explicit {#my-id} attrs set via parser.WithAttribute().
func extractID(n ast.Node) string {
	for _, attr := range n.Attributes() {
		if string(attr.Name) == "id" {
			switch v := attr.Value.(type) {
			case []byte:
				return string(v)
			case string:
				return v
			}
		}
	}
	return ""
}

// extractCodeBlockLang returns the language info string of a fenced code block
// node, or an empty string when no language tag is present.
func extractCodeBlockLang(n *ast.FencedCodeBlock, src []byte) string {
	info := n.Info
	if info == nil {
		return ""
	}
	seg := info.Segment
	lang := strings.TrimSpace(string(seg.Value(src)))
	return lang
}

// isRepoRelativeLink reports whether dest is a repo-relative Markdown link —
// i.e. a relative path that does not start with a URL scheme or a fragment.
// Absolute URLs (http://, https://, mailto:, etc.) and same-page fragment
// anchors (#...) are excluded.
func isRepoRelativeLink(dest string) bool {
	if dest == "" {
		return false
	}
	if dest[0] == '#' {
		return false
	}
	for _, scheme := range []string{"http://", "https://", "mailto:", "ftp://", "ftps://"} {
		if strings.HasPrefix(dest, scheme) {
			return false
		}
	}
	return true
}
