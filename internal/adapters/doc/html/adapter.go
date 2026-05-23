// Package htmladapter implements a tolerant HTML doc-format adapter. The
// package name is htmladapter rather than html to avoid shadowing the
// "golang.org/x/net/html" parser import within the same file — the same
// convention used by internal/adapters/log/slog (package slogadapter).
//
// The adapter uses the golang.org/x/net/html tree parser, which always
// produces a parse tree even for malformed HTML. Callers supply an
// ArtifactRef via New so the adapter can populate NodeCore.ArtifactRef on
// every emitted node, satisfying the ports.DocParseResult.Validate invariant.
//
// Authoritative source: DROP_12 droplet_12_3 AC spec. Supporting refs:
// SPEC §4.2.1 doc.* node family, §2.10 NodeCore.Validate, §1.1.5 hexagonal
// boundary.
package htmladapter

import (
	"bytes"
	"fmt"
	"strings"

	xhtml "golang.org/x/net/html"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Adapter parses HTML byte slices into ports.DocParseResult values. It is
// safe for concurrent use once constructed — Parse has no mutable state.
//
// Each Parse call emits one doc.document root node plus doc.section nodes
// for heading elements (h1–h6) and structural elements bearing a stable id
// attribute. Reference candidates are emitted for repo-relative <a href>
// links, same-document fragment anchors, and <pre><code> evidence blocks.
type Adapter struct {
	artifactRef core.ArtifactRef
}

// New constructs an Adapter bound to artifactRef. The ArtifactRef is embedded
// in every NodeCore emitted by Parse so that ports.DocParseResult.Validate
// passes the ArtifactRef.ArtifactID non-empty invariant per SPEC §2.10.
func New(artifactRef core.ArtifactRef) *Adapter {
	return &Adapter{artifactRef: artifactRef}
}

// Parse parses src as HTML and returns a DocParseResult carrying the extracted
// graph nodes and unresolved reference candidates.
//
// The parser is tolerant: malformed-but-parseable HTML is handled by
// golang.org/x/net/html's recovery algorithm, which always produces a well-
// formed tree. Parse never returns an error for malformed HTML — only for
// inputs where the adapter cannot produce a valid result (empty path or an
// otherwise invalid parse state). The result is validated via
// DocParseResult.Validate before return, so callers receive either a
// verified result or an explicit error.
//
// path is used as the file URI in DocNodeExt.URI for every emitted node. It
// is also embedded as the doc.document node's ID.
func (a *Adapter) Parse(path string, src []byte) (ports.DocParseResult, error) {
	if path == "" {
		return ports.DocParseResult{}, fmt.Errorf("htmladapter: Parse: path must be non-empty")
	}

	root, err := xhtml.Parse(bytes.NewReader(src))
	if err != nil {
		// x/net/html tolerant parser only errors on impossible input (e.g. nil
		// reader). Wrap and surface per the [[fail-loud-always]] discipline.
		return ports.DocParseResult{}, fmt.Errorf("htmladapter: Parse: %w", err)
	}

	b := &builder{
		artifactRef: a.artifactRef,
		path:        path,
		uri:         "file://" + path,
	}
	b.walk(root)

	result := ports.DocParseResult{
		Nodes:      b.nodes,
		Candidates: b.candidates,
	}
	if err := result.Validate(); err != nil {
		return ports.DocParseResult{}, fmt.Errorf("htmladapter: Parse: result validation failed: %w", err)
	}
	return result, nil
}

// builder accumulates nodes and candidates during an HTML tree walk. It is
// not exported and has no concurrency guarantees — one builder per Parse call.
type builder struct {
	artifactRef core.ArtifactRef
	path        string
	uri         string
	nodes       []ports.Node
	candidates  []ports.DocReferenceCandidate

	// docNodeID is the ID of the root doc.document node, set once during walk.
	docNodeID string
	// nodeCounter assigns stable sequential IDs to emitted nodes.
	nodeCounter int
}

// walk recursively visits every node in the HTML parse tree. It skips
// <script> and <style> element subtrees entirely so their text content does
// not pollute section content.
func (b *builder) walk(n *xhtml.Node) {
	if n == nil {
		return
	}

	if n.Type == xhtml.ElementNode {
		tag := strings.ToLower(n.Data)

		// Skip script and style subtrees entirely.
		if tag == "script" || tag == "style" {
			return
		}

		// Emit a doc.document root node for the <html> element on first visit.
		if tag == "html" && b.docNodeID == "" {
			b.emitDocumentNode()
		}

		// Heading elements become doc.section nodes.
		if level := headingLevel(tag); level > 0 {
			text := extractText(n)
			id := b.nextID("section")
			b.nodes = append(b.nodes, b.makeNode(id, "doc.section", text, level))
			// Collect reference candidates from within the heading subtree.
			b.collectCandidates(n, id)
			// Do NOT recurse further into the heading — text already collected.
			return
		}

		// Structural elements with a stable id attribute become doc.section nodes.
		if stableID := attrVal(n, "id"); stableID != "" && isStructuralElement(tag) {
			text := extractText(n)
			id := b.nextID("section-id-" + stableID)
			b.nodes = append(b.nodes, b.makeNode(id, "doc.section", text, 0))
			// Collect reference candidates from within the structural subtree.
			b.collectCandidates(n, id)
			// Do NOT recurse further — structural element is self-contained.
			return
		}

		// <a href> reference candidates at the body level.
		if tag == "a" {
			if href := attrVal(n, "href"); href != "" {
				b.collectAnchorCandidate(n, href)
			}
		}

		// <pre><code> evidence blocks.
		if tag == "pre" {
			b.collectPreCodeCandidate(n)
		}
	}

	// Recurse into children.
	for c := n.FirstChild; c != nil; c = c.NextSibling {
		b.walk(c)
	}
}

// emitDocumentNode adds the top-level doc.document node to b.nodes. The
// document node uses the file path as its stable ID, so it is deterministic
// across re-parses of the same file.
func (b *builder) emitDocumentNode() {
	b.docNodeID = "doc:document:" + b.path
	b.nodes = append(b.nodes, b.makeNode(b.docNodeID, "doc.document", "", 0))
}

// makeNode constructs a ports.Node for a doc.* kind. HeadingLevel is only
// meaningful for doc.section nodes — pass 0 for doc.document.
func (b *builder) makeNode(id, kind, content string, headingLevel int) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          id,
			ArtifactRef: b.artifactRef,
			Kind:        kind,
			Content:     content,
		},
		DocExt: &ports.DocNodeExt{
			URI:          b.uri,
			HeadingLevel: headingLevel,
		},
	}
}

// nextID returns the next sequentially-unique node ID with a given prefix.
func (b *builder) nextID(prefix string) string {
	b.nodeCounter++
	return fmt.Sprintf("doc:%s:%s:%d", prefix, b.path, b.nodeCounter)
}

// collectCandidates scans a subtree for <a href> and <pre><code> reference
// candidates, attributing them to the given sourceNodeID.
func (b *builder) collectCandidates(n *xhtml.Node, sourceNodeID string) {
	walkCollect(n, func(child *xhtml.Node) {
		if child.Type != xhtml.ElementNode {
			return
		}
		tag := strings.ToLower(child.Data)
		if tag == "a" {
			if href := attrVal(child, "href"); href != "" {
				b.emitAnchorCandidate(sourceNodeID, href)
			}
		}
		if tag == "pre" {
			b.emitPreCodeCandidate(sourceNodeID, child)
		}
	})
}

// collectAnchorCandidate emits a reference candidate for a top-level <a href>
// using the doc.document node as the source (falls back to path-based ID if
// docNodeID is not yet set).
func (b *builder) collectAnchorCandidate(n *xhtml.Node, href string) {
	sourceID := b.docNodeID
	if sourceID == "" {
		sourceID = "doc:document:" + b.path
	}
	b.emitAnchorCandidate(sourceID, href)
}

// emitAnchorCandidate classifies href and adds the appropriate
// DocReferenceCandidate. Empty hrefs are skipped.
func (b *builder) emitAnchorCandidate(sourceNodeID, href string) {
	if href == "" {
		return
	}

	// Same-document fragment anchor: starts with "#".
	if strings.HasPrefix(href, "#") {
		anchor := strings.TrimPrefix(href, "#")
		if anchor == "" {
			return
		}
		b.candidates = append(b.candidates, ports.DocReferenceCandidate{
			Kind:         ports.DocRefFragmentAnchor,
			SourceNodeID: sourceNodeID,
			TargetHint:   href,
			AnchorText:   anchor,
		})
		return
	}

	// Repo-relative path: starts with "/" or is a relative path (no scheme, not
	// an external URL). Cross-page fragment (e.g. "guide.md#section") is also
	// relative.
	if isRepoRelativeHref(href) {
		b.candidates = append(b.candidates, ports.DocReferenceCandidate{
			Kind:         ports.DocRefRelativePath,
			SourceNodeID: sourceNodeID,
			TargetHint:   href,
		})
	}
}

// collectPreCodeCandidate emits a DocRefFencedCode candidate for a <pre>
// element using the document node as source. Delegates to emitPreCodeCandidate.
func (b *builder) collectPreCodeCandidate(n *xhtml.Node) {
	sourceID := b.docNodeID
	if sourceID == "" {
		sourceID = "doc:document:" + b.path
	}
	b.emitPreCodeCandidate(sourceID, n)
}

// emitPreCodeCandidate emits a DocRefFencedCode candidate if n is a <pre>
// containing a <code> child. The code content is stored in TargetHint.
func (b *builder) emitPreCodeCandidate(sourceNodeID string, n *xhtml.Node) {
	// Find a direct <code> child of <pre>.
	for c := n.FirstChild; c != nil; c = c.NextSibling {
		if c.Type == xhtml.ElementNode && strings.ToLower(c.Data) == "code" {
			codeText := extractText(c)
			if codeText == "" {
				continue
			}
			b.candidates = append(b.candidates, ports.DocReferenceCandidate{
				Kind:         ports.DocRefFencedCode,
				SourceNodeID: sourceNodeID,
				TargetHint:   codeText,
			})
		}
	}
}

// headingLevel returns 1-6 for h1-h6 tag names, 0 otherwise.
func headingLevel(tag string) int {
	if len(tag) == 2 && tag[0] == 'h' {
		d := int(tag[1] - '0')
		if d >= 1 && d <= 6 {
			return d
		}
	}
	return 0
}

// isStructuralElement reports whether tag is a block-level structural element
// that may carry a stable id attribute worth promoting to a doc.section node.
// This list covers the common semantic HTML5 sectioning elements.
func isStructuralElement(tag string) bool {
	switch tag {
	case "section", "article", "aside", "nav", "header", "footer",
		"main", "div", "p", "blockquote", "details", "summary",
		"figure", "figcaption", "table":
		return true
	}
	return false
}

// isRepoRelativeHref reports whether href looks like a repo-relative path
// (rooted with "/" or a relative path without a URL scheme, and not a bare
// fragment). External URLs (containing "://") are excluded.
func isRepoRelativeHref(href string) bool {
	if strings.HasPrefix(href, "#") {
		return false // fragment-only, handled separately
	}
	if strings.Contains(href, "://") {
		return false // absolute external URL
	}
	if strings.HasPrefix(href, "mailto:") || strings.HasPrefix(href, "tel:") {
		return false
	}
	// "/" prefix (absolute repo path) or relative path (no scheme).
	return strings.HasPrefix(href, "/") || (!strings.HasPrefix(href, "//") && href != "")
}

// attrVal returns the value of the first attribute with the given key on n,
// or "" if the attribute is absent.
func attrVal(n *xhtml.Node, key string) string {
	for _, a := range n.Attr {
		if a.Key == key {
			return a.Val
		}
	}
	return ""
}

// extractText recursively collects all text-node content from a subtree,
// skipping <script> and <style> children so their inline content never
// contaminates section text. Returns a single space-collapsed string.
func extractText(n *xhtml.Node) string {
	var sb strings.Builder
	extractTextInto(n, &sb)
	return strings.TrimSpace(sb.String())
}

func extractTextInto(n *xhtml.Node, sb *strings.Builder) {
	if n == nil {
		return
	}
	if n.Type == xhtml.ElementNode {
		tag := strings.ToLower(n.Data)
		if tag == "script" || tag == "style" {
			return // skip entirely
		}
	}
	if n.Type == xhtml.TextNode {
		sb.WriteString(n.Data)
		return
	}
	for c := n.FirstChild; c != nil; c = c.NextSibling {
		extractTextInto(c, sb)
	}
}

// walkCollect visits every node in the subtree rooted at n (excluding n
// itself) and calls fn on each. Used to collect reference candidates from
// within an already-matched structural element.
func walkCollect(n *xhtml.Node, fn func(*xhtml.Node)) {
	if n == nil {
		return
	}
	for c := n.FirstChild; c != nil; c = c.NextSibling {
		walkCollectAll(c, fn)
	}
}

func walkCollectAll(n *xhtml.Node, fn func(*xhtml.Node)) {
	if n == nil {
		return
	}
	fn(n)
	for c := n.FirstChild; c != nil; c = c.NextSibling {
		walkCollectAll(c, fn)
	}
}
