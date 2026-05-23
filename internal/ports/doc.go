// Package ports declares the rebuild's language-agnostic port interfaces and
// their corresponding DTO types. See types.go for the package-level doc comment.
//
// This file declares the shared doc-adapter result contract used by every
// doc-format adapter (Markdown, HTML, CSS, etc.) that parses document files and
// emits graph nodes plus unresolved reference candidates.
//
// Authoritative source: DROP_12 droplet_12_1 AC spec.
// Supporting refs: SPEC §2.10 (NodeCore.Validate, DocNodeExt), §4.2.1 doc.*
// node family, §1.1.16 scope-gate invariant.
package ports

import (
	"fmt"
)

// DocReferenceKind is the discriminant for an unresolved doc-reference
// candidate. Each value corresponds to one evidence axis that a doc-format
// adapter can report when it encounters a reference it cannot resolve to a
// final ports.Edge at parse time.
//
// The six axis values below span the reference vocabulary of Markdown, HTML,
// and CSS. Adapters that encounter an unresolvable reference produce a
// DocReferenceCandidate carrying one of these kinds alongside enough evidence
// for a downstream resolver to attempt resolution.
//
// The kind is an open-string type so consumers may extend it with domain-
// specific kinds without forking this package. The six constants below are the
// canonical rebuild defaults.
type DocReferenceKind string

const (
	// DocRefRelativePath is set when the candidate target is a relative
	// filesystem path within the same corpus (e.g. "../contributing.md",
	// "./images/logo.png"). The adapter cannot confirm the target exists at
	// parse time.
	DocRefRelativePath DocReferenceKind = "relative-path"

	// DocRefFragmentAnchor is set when the candidate target is a same-page
	// or cross-page fragment anchor (e.g. "#installation",
	// "guide.md#installation"). The adapter cannot confirm the anchor exists
	// at parse time.
	DocRefFragmentAnchor DocReferenceKind = "fragment-anchor"

	// DocRefSymbolMention is set when the candidate target is a symbol name
	// appearing in prose — e.g. a type or function name referenced in a
	// description — that may or may not correspond to a graph node. Adapters
	// emit this when heuristic matching identifies a plausible symbol mention
	// but cannot confirm it.
	DocRefSymbolMention DocReferenceKind = "symbol-mention"

	// DocRefFencedCode is set when the candidate target is a code block whose
	// language tag implies a cross-format reference (e.g. a Go snippet inside
	// a Markdown document that imports a package path). The adapter reports
	// the import path in TargetHint for downstream resolution.
	DocRefFencedCode DocReferenceKind = "fenced-code"

	// DocRefSelector is set when the candidate target is a CSS selector
	// (e.g. a class name, ID selector, or pseudo-class) that references an
	// HTML structure. Used by CSS adapters to report selectors that could not
	// be matched against any known HTML node at parse time.
	DocRefSelector DocReferenceKind = "selector"

	// DocRefImportURL is set when the candidate target is an import or url()
	// reference (e.g. a CSS @import path, an HTML <link href>, or an ESM
	// import in a doc-embedded script) that the adapter cannot resolve to an
	// existing artifact node at parse time.
	DocRefImportURL DocReferenceKind = "import-url"
)

// DocReferenceCandidate carries a single unresolved doc-reference that a
// doc-format adapter encountered during parsing. Candidates model UNRESOLVED
// references only — they are not final ports.Edge values and must never be
// treated as such. A downstream resolver (outside this package) may
// subsequently examine the evidence fields and attempt to construct a real
// edge.
//
// Required fields: Kind, SourceNodeID, and at least one target/evidence axis
// (TargetHint, AnchorText, SelectorText, or ImportPath). Missing required
// fields fail DocReferenceCandidate.Validate per the [[fail-loud-always]]
// discipline.
//
// Authoritative source: DROP_12 droplet_12_1 AC. Supporting refs: SPEC §1.1.5
// hexagonal boundary, §4.1 edge contract (edges are NOT produced here).
type DocReferenceCandidate struct {
	// Kind is the evidence-axis discriminant for this candidate. One of the
	// six DocRefXxx constants. Required — Validate returns an error when empty.
	Kind DocReferenceKind

	// SourceNodeID is the ID of the doc node (e.g. a doc.Section or
	// doc.Document) that contains this reference. Required — Validate returns
	// an error when empty.
	SourceNodeID string

	// TargetHint is the raw target string extracted from the source (e.g. the
	// href attribute value, the @import path, the relative file path). May be
	// empty only when AnchorText, SelectorText, or ImportPath carries the
	// evidence instead. At least one evidence axis must be non-empty.
	TargetHint string

	// AnchorText is the fragment anchor text for DocRefFragmentAnchor
	// candidates (e.g. "installation" from "#installation"). Empty for other
	// kinds.
	AnchorText string

	// SelectorText is the CSS selector string for DocRefSelector candidates.
	// Empty for other kinds.
	SelectorText string

	// ImportPath is the import or URL path string for DocRefImportURL and
	// DocRefFencedCode candidates. Empty for other kinds.
	ImportPath string
}

// Validate checks the DocReferenceCandidate invariants per the
// [[fail-loud-always]] discipline. It returns an error if:
//   - Kind is empty.
//   - SourceNodeID is empty.
//   - All target/evidence axis fields are empty (TargetHint, AnchorText,
//     SelectorText, ImportPath) — at least one must carry evidence.
//
// Callers: DocParseResult.Validate calls this for every candidate before any
// downstream resolver acts on the result.
func (c *DocReferenceCandidate) Validate() error {
	if c.Kind == "" {
		return fmt.Errorf("ports: DocReferenceCandidate.Validate: Kind must be non-empty")
	}
	if c.SourceNodeID == "" {
		return fmt.Errorf("ports: DocReferenceCandidate.Validate: SourceNodeID must be non-empty")
	}
	if c.TargetHint == "" && c.AnchorText == "" && c.SelectorText == "" && c.ImportPath == "" {
		return fmt.Errorf(
			"ports: DocReferenceCandidate.Validate: at least one evidence axis (TargetHint, AnchorText, SelectorText, ImportPath) must be non-empty",
		)
	}
	return nil
}

// DocParseResult is the output type for doc-format adapters. It carries the
// graph nodes the adapter extracted from the document (every node having
// Core.Kind starting with "doc.") plus zero or more unresolved reference
// candidates the adapter encountered but cannot resolve to a final ports.Edge
// at parse time.
//
// Adapters return DocParseResult from their parse methods. Callers invoke
// Validate before passing the result to the service layer so all composition
// invariants are checked at the port boundary per SPEC §2.10.
//
// Authoritative source: DROP_12 droplet_12_1 AC. Supporting refs: SPEC §2.10
// (NodeCore.Validate, DocNodeExt wiring), §4.2.1 doc.* node family.
type DocParseResult struct {
	// Nodes holds the doc.* graph nodes emitted by the adapter — typically
	// one doc.Document root and zero or more doc.Section children. Every node
	// must have Core.Kind starting with "doc." and a non-nil DocExt pointer
	// per NodeCore.Validate invariants.
	Nodes []Node

	// Candidates holds the unresolved doc-reference candidates emitted by the
	// adapter. May be empty when the adapter resolves all references or when
	// the document contains no outbound references.
	Candidates []DocReferenceCandidate
}

// Validate checks the DocParseResult invariants by calling
// node.Core.Validate(&node) for each emitted Node and
// DocReferenceCandidate.Validate() for each Candidate.
//
// Validation fails on the first error encountered. Per the
// [[fail-loud-always]] discipline, the caller receives an explicit error
// rather than a silently coerced or partially valid result.
//
// Callers MUST invoke Validate before passing a DocParseResult to the service
// layer. The method is separated from construction to keep adapter code simple
// while ensuring every result is validated at the port boundary.
func (r *DocParseResult) Validate() error {
	for i := range r.Nodes {
		n := &r.Nodes[i]
		if err := n.Core.Validate(n); err != nil {
			return fmt.Errorf("ports: DocParseResult.Validate: node[%d]: %w", i, err)
		}
	}
	for i := range r.Candidates {
		if err := r.Candidates[i].Validate(); err != nil {
			return fmt.Errorf("ports: DocParseResult.Validate: candidate[%d]: %w", i, err)
		}
	}
	return nil
}
