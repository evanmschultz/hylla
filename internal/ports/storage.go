// Package ports declares the rebuild's language-agnostic port interfaces and
// their corresponding DTO types. See types.go for the package-level doc comment.
//
// This file declares the StoragePort interface and all storage-specific DTO
// types per SPEC §2.10 "Rebuild StoragePort specification". The interface is
// the hexagonal boundary between Hylla's service layer and any storage backend
// (e.g. the DGraph adapter landing in DROP_11). No concrete adapter code is
// declared here.
package ports

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// ErrArtifactNotFound is returned by StoragePort methods when a referenced
// artifact or node is absent from the store. Per SPEC §2.10 fail-loud
// invariants, callers receive this sentinel rather than a nil error with a
// zero-value result — nil-without-error on a lookup miss is explicitly
// forbidden.
//
// Use errors.Is to check for this sentinel.
var ErrArtifactNotFound = errors.New("artifact not found")

// NodeCore holds the universal predicates common to every graph node, regardless
// of kind. Per SPEC §2.10, every Node carries a NodeCore value; kind-specific
// fields live in the corresponding *Ext pointer on the enclosing Node struct.
//
// Version is caller-supplied: the caller commits to a specific version_start
// when writing. The storage adapter validates against the §3.1.13 forward-only
// invariant and rejects writes that rewind the (ArtifactID, Branch, ID) triple
// to an earlier version. Storage-assigning the version would conflict with
// §3.1.2 immutability — versions are part of node identity, not storage
// metadata.
//
// Authoritative shape source: SPEC §2.10. Supporting refs: §4.1 node-level
// predicates, §3.1.2 version_start/version_end, §3.1.13 forward-only ingest.
type NodeCore struct {
	// ID is the node's stable identifier within the artifact. Used as the
	// third component of the (ArtifactID, Branch, ID) triple for
	// forward-only ingest validation per §3.1.13.
	ID string

	// ArtifactRef identifies the artifact (codebase, paper, or mixed-content
	// corpus) and branch that owns this node. Grounded in §3.1.1.
	ArtifactRef core.ArtifactRef

	// Version is the caller-supplied version window for this node. Start is
	// the version_start committed by the caller; End is typically
	// core.OpenVersionEnd for a current row. The adapter enforces
	// forward-only ingest (§3.1.13) and rejects any write that sets
	// Start below the node's current version.
	Version core.Version

	// Kind is the language-neutral node-kind discriminant (e.g. "code.Block",
	// "doc.Section", "concept.Concept", "paper.Paper"). The Kind prefix
	// MUST match the populated *Ext pointer on the enclosing Node; mismatch
	// is a validation error per the fail-loud invariant in §2.10.
	Kind string

	// Summary is the LLM-generated or structurally-derived summary for this
	// node. Per §4.1.1 enrichment predicates. May be empty for structural-
	// only ingest mode (§3.1.5).
	Summary string

	// Content is the raw or extracted text content for this node. Per §4.1
	// universal predicates. May be empty for concept / paper nodes that carry
	// only metadata.
	Content string

	// Docstring is the documentation comment (Godoc, JSDoc, Python docstring,
	// etc.) extracted for code nodes. Per §4.1 universal predicates. Empty
	// for non-code node families.
	Docstring string

	// Language is the node_language tag per §4.2.1 — programming language for
	// code nodes (e.g. "go", "python", "typescript"), human language for
	// doc/paper nodes (e.g. "en", "es"). Empty string is permitted when the
	// language is unknown or not applicable.
	Language string

	// EnrichmentAlgoProvenance identifies the algorithm that produced this
	// node's enrichment data. Format: "<algo-name>@<model-id>@<prompt-version>"
	// for LLM-driven algorithms; "human-curated" for human overrides.
	// Per §4.1.1 enrichment metadata predicates.
	EnrichmentAlgoProvenance string

	// EnrichmentAlgoVersion is the algorithm version dimension used for
	// re-review candidacy queries. Per §4.1.1.
	EnrichmentAlgoVersion string

	// EnrichmentStatus is the lifecycle status of enrichment for this node.
	// Values: "enriched", "enrichment_ineligible". Per §4.1.1.
	EnrichmentStatus string

	// EnrichmentReviewDue flags whether this node requires re-enrichment.
	// Per §4.1.1. Primary hot-path query field.
	EnrichmentReviewDue bool

	// CreatedAt is the wall-clock time at which this node row was first
	// written. Set by the caller at write time.
	CreatedAt time.Time

	// UpdatedAt is the wall-clock time at which this node row was most
	// recently written or updated. Set by the caller at write time.
	UpdatedAt time.Time

	// Position carries the byte-addressed region of this node's source text,
	// if any. Nil for nodes without a byte-addressable region (e.g. concept,
	// paper, OOXML nodes). Per SPEC §6.7.5 locator contract. When non-nil,
	// FilePath must also be non-empty (validated by Validate()).
	Position *core.Position

	// FilePath is the file path that contains this node's source region.
	// Empty string is permitted when Position is nil. When Position is
	// non-nil, FilePath must be non-empty. Migrated from DocNodeExt.URI
	// to universal scope per SPEC §6.7.5.
	FilePath string

	// RegionHash is the normalized-bytes xxHash64 fingerprint of this node's
	// source region. Used for drift detection (whitespace-only vs real content
	// changes) alongside FileNormHash. Per SPEC §6.7.5. Empty string is
	// permitted when Position is nil.
	RegionHash string

	// FileRawHash is the RAW-bytes xxHash64 of the entire file containing this
	// node. Authoritative byte-offset-validity gate: if file changes such that
	// FileRawHash differs, byte offsets in Position are no longer valid.
	// Per SPEC §6.7.5 two-hash contract. Empty when Position is nil.
	FileRawHash string

	// FileNormHash is the normalized-bytes xxHash64 of the entire file
	// containing this node. Used to classify drift: if FileRawHash differs but
	// FileNormHash is identical, the change is whitespace-only. Per SPEC
	// §6.7.5 two-hash contract. Empty when Position is nil.
	FileNormHash string

	// RawBlob is the UNIVERSAL content-addressed reference to this node's
	// original binary artifact, if any (an original PDF, an OOXML container,
	// an image). It lives on NodeCore because any node kind may carry a binary
	// artifact — not just doc nodes. Nil for ordinary text-only nodes (most
	// code nodes). When non-nil, RawBlob.Validate() must pass (validated by
	// NodeCore.Validate). The bytes live in a BlobStore; the node carries only
	// this ref, never the bytes. Per SPEC §6.6.6 lossless storage foundation.
	RawBlob *BlobRef
}

// Validate checks the NodeCore invariants that port implementations MUST enforce
// before any write operation. It requires access to the enclosing Node in order
// to verify the Kind-prefix ↔ extension-pointer match invariant.
//
// Rules per SPEC §2.10 fail-loud invariants and §6.7.5 locator contract:
//   - Kind must be non-empty.
//   - ArtifactRef.ArtifactID must be non-empty.
//   - If Position is non-nil, FilePath must be non-empty (fail-loud: no empty
//     byte-region anchors without file context).
//   - If RawBlob is non-nil, RawBlob.Validate() must pass (a malformed
//     content-addressed ref is never silently persisted) per SPEC §6.6.6.
//   - The Kind prefix must match exactly one populated *Ext pointer on node:
//     "code.*" → CodeExt != nil, all others nil.
//     "doc.*"  → DocExt != nil, all others nil.
//     "concept.*" → ConceptExt != nil, all others nil.
//     "paper.*" → PaperExt != nil, all others nil.
//     "dep.*"  → DepExt != nil, all others nil.
//     (All other prefixes have no extension requirement.)
//
// Callers: both FakeStorage (DROP_7) and the DGraph adapter (DROP_11) MUST
// call node.Core.Validate(&node) before any WriteNode / WriteNodes operation.
// Validation failure is an explicit error — never silently coerce. The DepExt
// family is validated by the same switch; future node families extend this
// switch rather than adding separate validation paths.
//
// Authoritative source: SPEC §2.10 "Fail-loud invariants" section and §6.7.5
// locator contract.
func (c *NodeCore) Validate(node *Node) error {
	if c.Kind == "" {
		return fmt.Errorf("storage: NodeCore.Validate: Kind must be non-empty")
	}
	if c.ArtifactRef.ArtifactID == "" {
		return fmt.Errorf("storage: NodeCore.Validate: ArtifactRef.ArtifactID must be non-empty")
	}
	if c.Position != nil && c.FilePath == "" {
		return fmt.Errorf("storage: NodeCore.Validate: Position != nil requires FilePath non-empty")
	}
	// A non-nil RawBlob must be a valid content-addressed ref per SPEC §6.6.6;
	// a malformed binary ref is a fail-loud error, never silently persisted.
	if c.RawBlob != nil {
		if err := c.RawBlob.Validate(); err != nil {
			return fmt.Errorf("storage: NodeCore.Validate: RawBlob: %w", err)
		}
	}

	// Determine which prefix family applies and assert the matching *Ext is
	// set while all other Ext pointers are nil. Each case checks DepExt so that
	// stray dep-surface nodes are rejected for all pre-existing prefix families.
	switch {
	case len(c.Kind) >= 5 && c.Kind[:5] == "code.":
		if node.CodeExt == nil {
			return fmt.Errorf("storage: NodeCore.Validate: Kind %q requires CodeExt != nil", c.Kind)
		}
		if node.DocExt != nil || node.ConceptExt != nil || node.PaperExt != nil || node.DepExt != nil {
			return fmt.Errorf(
				"storage: NodeCore.Validate: Kind %q requires only CodeExt set (DocExt, ConceptExt, PaperExt, DepExt must be nil)",
				c.Kind,
			)
		}
	case len(c.Kind) >= 4 && c.Kind[:4] == "doc.":
		if node.DocExt == nil {
			return fmt.Errorf("storage: NodeCore.Validate: Kind %q requires DocExt != nil", c.Kind)
		}
		if node.CodeExt != nil || node.ConceptExt != nil || node.PaperExt != nil || node.DepExt != nil {
			return fmt.Errorf(
				"storage: NodeCore.Validate: Kind %q requires only DocExt set (CodeExt, ConceptExt, PaperExt, DepExt must be nil)",
				c.Kind,
			)
		}
		// doc.Doc is the LOSSLESS anchor node (SPEC §6.6.6): it MUST carry a
		// non-nil RawBlob pointing at the original binary artifact in the BlobStore.
		// A doc.Doc without a RawBlob would silently lose the original document —
		// exactly the lossless invariant the blob substrate is designed to prevent.
		if c.Kind == "doc.Doc" && c.RawBlob == nil {
			return fmt.Errorf(
				"storage: NodeCore.Validate: doc.Doc requires non-nil RawBlob (lossless anchor, SPEC §6.6.6)",
			)
		}
	case len(c.Kind) >= 8 && c.Kind[:8] == "concept.":
		if node.ConceptExt == nil {
			return fmt.Errorf("storage: NodeCore.Validate: Kind %q requires ConceptExt != nil", c.Kind)
		}
		if node.CodeExt != nil || node.DocExt != nil || node.PaperExt != nil || node.DepExt != nil {
			return fmt.Errorf(
				"storage: NodeCore.Validate: Kind %q requires only ConceptExt set (CodeExt, DocExt, PaperExt, DepExt must be nil)",
				c.Kind,
			)
		}
	case len(c.Kind) >= 6 && c.Kind[:6] == "paper.":
		if node.PaperExt == nil {
			return fmt.Errorf("storage: NodeCore.Validate: Kind %q requires PaperExt != nil", c.Kind)
		}
		if node.CodeExt != nil || node.DocExt != nil || node.ConceptExt != nil || node.DepExt != nil {
			return fmt.Errorf(
				"storage: NodeCore.Validate: Kind %q requires only PaperExt set (CodeExt, DocExt, ConceptExt, DepExt must be nil)",
				c.Kind,
			)
		}
	case len(c.Kind) >= 4 && c.Kind[:4] == "dep.":
		if node.DepExt == nil {
			return fmt.Errorf("storage: NodeCore.Validate: Kind %q requires DepExt != nil", c.Kind)
		}
		if node.CodeExt != nil || node.DocExt != nil || node.ConceptExt != nil || node.PaperExt != nil {
			return fmt.Errorf(
				"storage: NodeCore.Validate: Kind %q requires only DepExt set (CodeExt, DocExt, ConceptExt, PaperExt must be nil)",
				c.Kind,
			)
		}
	}

	return nil
}

// CodeNodeExt carries per-language extension fields for code.* nodes per SPEC
// §4.2.2. It is populated only when NodeCore.Kind starts with "code."; the
// pointer on the enclosing Node is nil otherwise.
//
// The field set here is a minimum coherent stub. Concrete per-language
// predicates (Go receiver type, Python decorator list, TypeScript generic
// parameters, etc.) are deferred to per-format adapter drops (DROP_16+) per
// §4.2.1.
//
// Authoritative source: SPEC §2.10, §4.2.1, §4.2.2.
//
// Field set will be expanded in future drops per §4.2.1.
type CodeNodeExt struct {
	// PackageImportPath is the canonical import path of the package that
	// contains this code node (e.g. "github.com/example/repo/internal/foo"
	// in Go; the npm package name in Node.js).
	PackageImportPath string

	// LanguageID is the programming language identifier for this code node
	// (e.g. "go", "python", "typescript"). Mirrors NodeCore.Language for
	// quick filtering at the extension layer.
	LanguageID string

	// Signature is the source-extracted signature (declaration) of this code
	// node, if available. Empty string is permitted — per-language adapters
	// via Båge's ParserPort will populate this field during round-trip ingest
	// per SPEC §4.2.2. Format is language-specific; callers must not assume
	// a normalized shape prior to adapter enrichment. Example: a Go function
	// might be "func Foo(x int, y string) (int, error)", a Python method
	// "def bar(self, x: int) -> str:".
	Signature string

	// Visibility is the access-level visibility of this code node expressed
	// as a universal-code enum: "public", "private", "protected", "internal",
	// "package", or "unknown". Empty string is permitted — per-language
	// adapters will populate during round-trip ingest. The universal enum
	// abstracts language-specific keywords (Go "exported", Python name-mangling,
	// TypeScript access modifiers) into a common classification per SPEC
	// §4.2.2. "unknown" is the default for nodes where visibility cannot be
	// determined; adapters must not leave empty when they can resolve the
	// language-native access level.
	Visibility string
}

// DocNodeExt carries per-kind extension fields for doc.* nodes per SPEC §4.2.1.
// It is populated only when NodeCore.Kind starts with "doc."; the pointer on
// the enclosing Node is nil otherwise.
//
// The field set here is a minimum coherent stub. Concrete predicates per doc
// sub-kind are deferred to per-format adapter drops (DROP_16+) per §4.2.1.
//
// Authoritative source: SPEC §2.10, §4.2.1.
//
// Field set will be expanded in future drops per §4.2.1.
type DocNodeExt struct {
	// HeadingLevel is the heading depth for doc.Section nodes (1-6 per
	// Markdown ATX heading levels). Zero for non-heading node kinds.
	HeadingLevel int

	// PageImage is the content-addressed reference to the rendered image of
	// the document page this node represents (e.g. a PDF page render). Nil for
	// doc nodes with no associated page image. When non-nil it points at bytes
	// held in a BlobStore — the node carries only the ref. Per SPEC §6.6.6.
	PageImage *BlobRef

	// PageIndex is the zero-based page number within the source document for
	// page-scoped doc nodes. Zero (and meaningless) for non-page doc nodes.
	// Per SPEC §6.6.6.
	PageIndex int
}

// ConceptNodeExt carries per-kind extension fields for concept.* nodes per SPEC
// §4.2.1. It is populated only when NodeCore.Kind starts with "concept."; the
// pointer on the enclosing Node is nil otherwise.
//
// The field set here is a minimum coherent stub. Concrete predicates per
// concept sub-kind are deferred to per-format adapter drops (DROP_16+) per
// §4.2.1.
//
// Authoritative source: SPEC §2.10, §4.2.1.
//
// Field set will be expanded in future drops per §4.2.1.
type ConceptNodeExt struct {
	// Slug is the URL-safe canonical identifier for this concept, per §4.2
	// and §1.1.18 slug-stability invariant. Immutable after first creation.
	Slug string

	// Domain is the domain hierarchy path for this concept, e.g.
	// "biology/molecular-biology/protein-folding". Per §4.2.
	Domain string
}

// PaperNodeExt carries per-kind extension fields for paper.* nodes per SPEC
// §4.2.1. It is populated only when NodeCore.Kind starts with "paper."; the
// pointer on the enclosing Node is nil otherwise.
//
// The field set here is a minimum coherent stub. Concrete predicates per paper
// sub-kind are deferred to per-format adapter drops (DROP_16+) per §4.2.1.
//
// Authoritative source: SPEC §2.10, §4.2.1.
//
// Field set will be expanded in future drops per §4.2.1.
type PaperNodeExt struct {
	// DOI is the Digital Object Identifier for the paper, if available
	// (e.g. "10.1145/3563213"). Empty string if not applicable.
	DOI string

	// PublicationYear is the year the paper was published. Zero if unknown.
	PublicationYear int
}

// DepNodeExt carries per-kind extension fields for dep.* nodes. It is populated
// only when NodeCore.Kind starts with "dep."; the pointer on the enclosing Node
// is nil otherwise.
//
// A dep node represents a single dependency declaration in a package manager
// manifest (go.mod, package.json) or a lockfile (go.sum, package-lock.json,
// pnpm-lock.yaml). The four fields below are the minimum coherent set needed to
// JOIN manifest vs lockfile entries and detect version-drift. Hylla's "vuln JOIN"
// differentiator — finding vulnerabilities that only appear when you compare
// dependency surfaces — is built on top of this node family.
//
// Field set is intentionally minimal: only what go.mod / go.sum require. No
// speculative fields are added here; future surfaces (npm, cargo) extend in a
// later drop.
//
// Authoritative source: Hylla SPEC §4.2, vuln-JOIN differentiator (MEMORY:
// Hylla vuln = the JOIN not the scan).
type DepNodeExt struct {
	// Name is the canonical module path or package name for this dependency
	// (e.g. "github.com/foo/bar" for Go, "@scope/pkg" for npm). Must be
	// non-empty for any dep.* node.
	Name string

	// Version is the declared version string for this dependency
	// (e.g. "v1.2.3" for Go semver, "1.2.3" for npm). May be empty for
	// indirect or pseudo-versioned entries while the node is first created;
	// the ingest adapter populates it from the parsed manifest or lockfile.
	Version string

	// Surface identifies which dependency surface declared this node. One of
	// "manifest" (the human-authored declaration, e.g. go.mod or package.json)
	// or "lock" (the machine-generated lockfile, e.g. go.sum or package-lock.json).
	// The DriftChecker JOIN predicate (drift.go) correlates nodes across these
	// two surfaces to surface version mismatches.
	Surface string

	// Ecosystem is the package ecosystem this dependency belongs to
	// (e.g. "go", "npm", "cargo"). Allows the DriftChecker to scope queries
	// to a single ecosystem when an artifact carries multiple package managers.
	Ecosystem string
}

// Node is the composition struct for a graph node. It carries a NodeCore (the
// universal predicates shared across all node kinds) plus five optional
// extension-pointer fields for kind-specific predicates.
//
// Exactly one of the five *Ext pointers should be non-nil when Core.Kind
// carries a recognized prefix ("code.", "doc.", "concept.", "paper.", "dep.").
// The extension-pointer set MUST match Core.Kind prefix — mismatch is an
// explicit validation error at the port boundary per SPEC §2.10 fail-loud
// invariants. Validation is enforced via Core.Validate(&node) before any write
// operation.
//
// Authoritative source: SPEC §2.10. Supporting refs: §4.2.2 core + per-
// language extension pattern, §1.1.5 hexagonal architecture.
type Node struct {
	// Core holds the universal predicates common to all node kinds.
	Core NodeCore

	// CodeExt is populated for "code.*" nodes per §4.2.2.
	// Must be nil when Core.Kind does not start with "code.".
	CodeExt *CodeNodeExt

	// DocExt is populated for "doc.*" nodes per §4.2.1.
	// Must be nil when Core.Kind does not start with "doc.".
	DocExt *DocNodeExt

	// ConceptExt is populated for "concept.*" nodes per §4.2.1.
	// Must be nil when Core.Kind does not start with "concept.".
	ConceptExt *ConceptNodeExt

	// PaperExt is populated for "paper.*" nodes per §4.2.1.
	// Must be nil when Core.Kind does not start with "paper.".
	PaperExt *PaperNodeExt

	// DepExt is populated for "dep.*" nodes (dependency manifest/lockfile
	// entries). Must be nil when Core.Kind does not start with "dep.".
	DepExt *DepNodeExt
}

// Edge is the language-neutral graph edge DTO carrying all §4.1 edge-level
// fields. It represents a typed relationship between two graph nodes, optionally
// spanning artifact boundaries (cross-artifact edges are the rebuild's most
// novel design axis per §4).
//
// Version is caller-supplied per the same semantics as NodeCore.Version — the
// caller commits the version_start; the storage adapter enforces §3.1.13
// forward-only and rejects rewinding writes with a structured error.
//
// Authoritative source: SPEC §2.10. Supporting refs: §4.1 edge contract,
// §3.1.1 ArtifactRef as foundation key, §3.1.2 version_start/version_end,
// §3.1.13 forward-only ingest.
type Edge struct {
	// SourceNodeID is the ID of the source node in this directed edge.
	// Must be non-empty; validated by Edge.Validate().
	SourceNodeID string

	// TargetNodeID is the ID of the target node in this directed edge.
	// May equal SourceNodeID for intra-artifact self-edges. Must be
	// non-empty; validated by Edge.Validate().
	TargetNodeID string

	// RelationKind is the semantic class of this edge (e.g. "implements",
	// "cites", "analogous-to", "concept-shared", "algorithm-instance-of").
	// Open enumeration; rebuild ships defaults but consumers can register
	// new relation kinds. Must be non-empty; validated by Edge.Validate().
	RelationKind string

	// AlgoProvenance identifies the algorithm that computed this edge (e.g.
	// "embedding-cosine@v0.3.1", "human-curated"). Required field; lets
	// queries filter by trust level and reproduce the computation per §4.1.
	// Must be non-empty; validated by Edge.Validate().
	AlgoProvenance string

	// AlgoConfidence is the algorithm's confidence score for this edge in
	// the range [0.0, 1.0]. Human-curated edges default to 1.0. Validated
	// by Edge.Validate().
	AlgoConfidence float64

	// AlgoMetadata carries algorithm-specific structured parameters for this
	// edge. Algorithm-specific params go here, NOT in Metadata. Per §4.1.
	AlgoMetadata map[string]any

	// Metadata is an open key-value bag for human-curated annotation or
	// ad-hoc edge metadata. Per §4.1.
	Metadata map[string]any

	// ArtifactRef identifies the artifact (codebase, paper, or mixed-content
	// corpus) and branch that scopes this edge. Symmetric with
	// NodeCore.ArtifactRef per the §3.1.1 foundation-key invariant: every
	// edge row in DGraph carries an explicit (artifact_id, branch) scope so
	// queries can filter rows across artifact boundaries without ambiguity
	// (node_ids may be globally unique by path-construction, but DGraph
	// rows for the same node_id in different (artifact_id, branch) tuples
	// require explicit scope filters in queries).
	//
	// Validation: both ArtifactRef.ArtifactID and ArtifactRef.Branch MUST
	// be non-empty per the [[fail-loud-always]] discipline. Edge.Validate()
	// rejects edges missing either field — silent persistence of unscoped
	// edges would violate SPEC §3.1.1 + §1.1.16 scope-gate invariants.
	ArtifactRef core.ArtifactRef

	// Version is the caller-supplied version window for this edge. Same
	// caller-supplied semantics as NodeCore.Version. Adapter enforces
	// §3.1.13 forward-only and rejects rewinding writes.
	Version core.Version

	// ConfidenceTier is the categorical edge-derivation tier per SPEC §4.1 +
	// §6.7.8. Classifies how the edge was derived (EXTRACTED for structural/LSP,
	// INFERRED for heuristic/cross-file, AMBIGUOUS for unresolvable).
	// Must be non-empty and one of the three defined constants; validated by
	// Edge.Validate() per fail-loud discipline.
	ConfidenceTier ConfidenceTier

	// Provenance carries evidence-site metadata for INFERRED edges per SPEC §4.1.
	// SourceFile is the file path where the inferred edge reference lives;
	// SourceRegion describes the byte region within that file. Non-empty for
	// INFERRED edges; may be empty for EXTRACTED / AMBIGUOUS edges.
	Provenance EdgeProvenance
}

// Validate checks the Edge invariants that port implementations MUST enforce
// before any write operation.
//
// Rules per SPEC §2.10 fail-loud invariants (§4.1 edge contract, §3.1.1
// ArtifactRef foundation key, §6.7.8 confidence tier):
//   - ArtifactRef.ArtifactID must be non-empty.
//   - ArtifactRef.Branch must be non-empty.
//   - SourceNodeID must be non-empty.
//   - TargetNodeID must be non-empty.
//   - RelationKind must be non-empty.
//   - AlgoProvenance must be non-empty.
//   - AlgoConfidence must be in [0.0, 1.0].
//   - ConfidenceTier must be one of the three defined constants (EXTRACTED,
//     INFERRED, AMBIGUOUS) — empty or unrecognized values are rejected.
//
// The ArtifactRef checks fire FIRST because an unscoped edge is meaningless —
// every downstream invariant (forward-only ordering, scope-gate filtering) is
// defined relative to an (artifact_id, branch) tuple. Rejecting empty scope at
// the head of validation closes the prior R2 gap where empty Branch silently
// persisted into DGraph rows.
//
// Callers: both FakeStorage (DROP_7) and the DGraph adapter (DROP_11) MUST
// call edge.Validate() before any WriteEdge / WriteEdges operation. Validation
// failure is an explicit error — never silently coerce.
//
// Authoritative source: SPEC §2.10 "Fail-loud invariants" section; §3.1.1
// ArtifactRef as foundation key; §6.7.8 three-tier edge sourcing.
func (e *Edge) Validate() error {
	if e.ArtifactRef.ArtifactID == "" {
		return fmt.Errorf("storage: Edge.Validate: ArtifactRef.ArtifactID must be non-empty")
	}
	if e.ArtifactRef.Branch == "" {
		return fmt.Errorf("storage: Edge.Validate: ArtifactRef.Branch must be non-empty")
	}
	if e.SourceNodeID == "" {
		return fmt.Errorf("storage: Edge.Validate: SourceNodeID must be non-empty")
	}
	if e.TargetNodeID == "" {
		return fmt.Errorf("storage: Edge.Validate: TargetNodeID must be non-empty")
	}
	if e.RelationKind == "" {
		return fmt.Errorf("storage: Edge.Validate: RelationKind must be non-empty")
	}
	if e.AlgoProvenance == "" {
		return fmt.Errorf("storage: Edge.Validate: AlgoProvenance must be non-empty")
	}
	if e.AlgoConfidence < 0.0 || e.AlgoConfidence > 1.0 {
		return fmt.Errorf(
			"storage: Edge.Validate: AlgoConfidence %v is outside [0.0, 1.0]",
			e.AlgoConfidence,
		)
	}
	if !e.ConfidenceTier.IsValid() {
		return fmt.Errorf(
			"storage: Edge.Validate: ConfidenceTier %q is not a valid tier (expected EXTRACTED, INFERRED, or AMBIGUOUS)",
			e.ConfidenceTier,
		)
	}
	return nil
}

// ConfidenceTier is a string type representing the categorical edge-derivation
// tier per SPEC §4.1 + §6.7.8. It classifies how an edge was derived:
// confidence_tier records *how* the edge was derived so consumers trust-filter
// by derivation method, complementing the numeric confidence and algo_provenance.
//
// Valid values are the three tier constants below: EXTRACTED, INFERRED, AMBIGUOUS.
//
// Authoritative source: SPEC §4.1 (edge contract) + §6.7.8 (three-tier edge sourcing).
type ConfidenceTier string

// Confidence tier constants per SPEC §4.1 + §6.7.8.
const (
	// EXTRACTED is the tree-sitter structural OR LSP-semantic tier (exact, high trust).
	// Covers same-file syntactic references the grammar exposes directly (tree-sitter)
	// and cross-file semantic references resolved by a language server (LSP).
	// Tier 1: tree-sitter structural containment, sibling/order, same-file syntactic refs.
	// Tier 2: LSP semantic cross-file refs, call graph, definitions — when LSP exists.
	// Always available, cheapest, exact. Per SPEC §6.7.8 three-tier edge sourcing.
	EXTRACTED ConfidenceTier = "EXTRACTED"

	// INFERRED is the LLM/heuristic tier used when no LSP is available or across
	// the code↔non-code boundary (e.g., Dockerfile CMD invoking a binary, YAML config
	// naming a handler, Markdown doc referencing a function). Carries lower numeric
	// confidence than EXTRACTED. Per SPEC §6.7.8 tier 3: inferred edges when no LSP,
	// or spanning code↔non-code boundaries.
	INFERRED ConfidenceTier = "INFERRED"

	// AMBIGUOUS is the tier for edges with multiple candidate resolutions or
	// unresolvable references. Indicates uncertainty in which target the edge points to.
	// Per SPEC §6.7.8: "Unresolvable / multiple-candidate cases are AMBIGUOUS".
	AMBIGUOUS ConfidenceTier = "AMBIGUOUS"
)

// IsValid returns true if the tier is one of the three defined constants.
// Empty string or unrecognized values return false.
func (t ConfidenceTier) IsValid() bool {
	switch t {
	case EXTRACTED, INFERRED, AMBIGUOUS:
		return true
	default:
		return false
	}
}

// EdgeProvenance carries provenance metadata for INFERRED edges,
// tracking the evidence site (source file and region) where an inferred
// reference was found. Per SPEC §4.1: "provenance.source_file / source_region —
// for INFERRED/tier-3 edges (a non-code file naming a code symbol — §6.7.8),
// the file path + byte region locating *where the inferred reference lives*,
// so a later rename can find and flag the now-stale reference".
//
// Distinct from the §6.7.5 node-locator bundle: those locate a node's *own*
// source region; these locate the *evidence site* of an inferred edge in a
// different (often non-code) file.
//
// Authoritative source: SPEC §4.1 edge contract, §6.7.8 stale-tier-3-flagging.
type EdgeProvenance struct {
	// SourceFile is the file path where the inferred edge reference lives.
	// Non-empty for INFERRED edges; empty for EXTRACTED / AMBIGUOUS edges.
	SourceFile string

	// SourceRegion describes the byte region within SourceFile where the
	// evidence of the inferred reference is located. Used for drift detection
	// and stale-reference flagging on rename (SPEC §6.7.8).
	// Non-empty for INFERRED edges; empty for EXTRACTED / AMBIGUOUS edges.
	SourceRegion string
}

// ArtifactMeta carries the metadata attached to an artifact at storage time.
// It is passed to UpsertArtifact to create or update the artifact's metadata
// record in the store.
//
// Fields are derived from SPEC §3.1.1 (ArtifactRef as foundation key) and the
// current-tree core.ArtifactMetadata reference shape per §2.10 guidance.
//
// Authoritative source: SPEC §2.10. Supporting ref: §3.1.1 ArtifactRef.
type ArtifactMeta struct {
	// SourceURL is the canonical URL for the artifact's source (e.g. the
	// GitHub repository URL for a codebase, a DOI URL for a paper). Per
	// §3.1.1 ArtifactRef as foundation key.
	SourceURL string

	// IngestTimestamp is the wall-clock time at which this artifact was
	// ingested. Set by the caller at UpsertArtifact time.
	IngestTimestamp time.Time

	// ContentHash is a content-addressed hash of the artifact's source at
	// ingest time (e.g. a Git commit SHA or a file-content SHA-256). Used
	// for deduplication and forward-only ingest validation per §3.1.13.
	ContentHash string

	// Description is a human-readable description of the artifact. Optional.
	Description string
}

// NodeQuery is the input for the QueryNodes port method. It carries the minimum
// committed field set for scoped node queries per SPEC §2.10, grounded in
// §1.1.16 (scope-gate invariant) and §4.7 (storage shape).
//
// Future extension AsOfVersion *core.Version (historical-snapshot queries per
// §3.1.2 as_of_version) is forward-compatible via non-breaking sub-field
// addition — NOT committed in DROP_7 minimum field set. nil default equals
// current state (version_end IS NULL). The gap is intentional and explicit.
//
// Authoritative source: SPEC §2.10. Supporting refs: §1.1.16, §4.7.
type NodeQuery struct {
	// ArtifactRef scopes the query to a specific artifact and branch.
	// Grounded in §3.1.1 ArtifactRef as foundation key.
	ArtifactRef core.ArtifactRef

	// Kind filters results to nodes of this kind. Empty string means no
	// kind filter (all kinds within scope are returned). Scope filtering
	// per §1.1.16 applies server-side regardless of this field.
	Kind string

	// Limit is the maximum number of nodes to return. Zero means no limit
	// (adapter-defined default applies). Negative values are treated as
	// no limit.
	Limit int

	// Cursor is an opaque pagination cursor returned by a prior QueryNodes
	// call. Empty string means start from the beginning of the result set.
	Cursor string
}

// EdgeQuery is the input for the QueryEdges port method. It carries the minimum
// committed field set for scoped edge queries, the edge-read symmetric twin of
// NodeQuery per SPEC §2.10, grounded in §1.1.16 (scope-gate invariant), §4.1
// (edge contract), and §4.7 (storage shape).
//
// ArtifactRef.ArtifactID is REQUIRED per §1.1.16 — an unscoped edge query is a
// fail-loud error, never a silent project-wide scan (mirrors NodeQuery and the
// QueryNodes scope-gate). SourceNodeID, TargetNodeID, and RelationKind are
// OPTIONAL refinement filters: an empty string on any of them means "no filter
// on that field" within the scoped artifact/branch.
//
// QueryEdges returns only current-version edges (edge_version_end ==
// core.OpenVersionEnd); historical rows never bleed into a default-scoped
// query. As with NodeQuery, a historical-snapshot AsOfVersion extension is
// intentionally deferred — nil default equals current state. The gap is
// explicit and forward-compatible via non-breaking sub-field addition.
//
// Authoritative source: SPEC §2.10. Supporting refs: §1.1.16, §4.1, §4.7.
type EdgeQuery struct {
	// ArtifactRef scopes the query to a specific artifact and branch.
	// Grounded in §3.1.1 ArtifactRef as foundation key. ArtifactID must be
	// non-empty; QueryEdges rejects an empty ArtifactID with a fail-loud
	// validation error.
	ArtifactRef core.ArtifactRef

	// SourceNodeID filters results to edges originating at this node. Empty
	// string means no source filter (edges from any source within scope are
	// returned). Scope filtering per §1.1.16 applies server-side regardless.
	SourceNodeID string

	// TargetNodeID filters results to edges terminating at this node. Empty
	// string means no target filter (edges to any target within scope are
	// returned).
	TargetNodeID string

	// RelationKind filters results to edges of this semantic class (e.g.
	// "implements", "cites"). Empty string means no relation-kind filter
	// (all relation kinds within scope are returned).
	RelationKind string

	// Limit is the maximum number of edges to return. Zero means no limit
	// (adapter-defined default applies). Negative values are treated as
	// no limit. Mirrors NodeQuery.Limit semantics.
	Limit int

	// Cursor is an opaque pagination cursor returned by a prior QueryEdges
	// call. Empty string means start from the beginning of the result set.
	// Mirrors NodeQuery.Cursor semantics.
	Cursor string
}

// StoragePort is the hexagonal boundary between Hylla's service layer and any
// storage backend. It declares the artifact lifecycle, node writes (single +
// batch), edge writes (single + batch), node / edge / artifact reads, and
// adapter lifecycle cleanup.
//
// The first concrete implementation, the DGraph adapter, lands in
// internal/adapters/storage/dgraph/ at DROP_11. DROP_7 ships this interface
// and its DTO types only; no adapter code is authored here.
//
// All methods accept ctx context.Context as the first parameter per §1.1.17
// (concurrent-by-construction). All write methods return error so the adapter
// can surface forward-only violations (§3.1.13), validation failures (§2.10
// fail-loud invariants), and out-of-scope-write errors (§1.1.16).
//
// Authoritative source: SPEC §2.10 "Rebuild StoragePort specification".
// Supporting refs: §1.1.5 hexagonal, §1.1.16 scope-gate, §1.1.17 concurrent,
// §3.1.1 ArtifactRef, §3.1.2 version_start/version_end, §3.1.13 forward-only,
// §4.1 edge contract, §4.7 storage shape.
type StoragePort interface {
	// UpsertArtifact creates or updates the metadata record for the artifact
	// identified by ref. An artifact must exist in the store before any
	// WriteNode or WriteEdge call that references it. Grounded in §3.1.1
	// (ArtifactRef as foundation key) per SPEC §2.10.
	UpsertArtifact(ctx context.Context, ref core.ArtifactRef, meta ArtifactMeta) error

	// DeleteArtifact removes the artifact and all associated nodes and edges.
	// Per SPEC §2.10 and §3.1.13, forward-only ingest does not prevent
	// delete; delete tombstones the artifact rather than reverting to an
	// earlier state. Returns ErrArtifactNotFound when the artifact is
	// absent — never nil, nil.
	DeleteArtifact(ctx context.Context, ref core.ArtifactRef) error

	// WriteNode writes a single node to the graph. Concurrent-by-construction
	// per §1.1.17. Validates node.Core via NodeCore.Validate(&node) before
	// any write; returns an explicit error on validation failure. Returns a
	// structured error on forward-only violation (§3.1.13). Writes against
	// out-of-scope kinds return a structured out-of-scope-write error per
	// §1.1.16. Per SPEC §2.10.
	WriteNode(ctx context.Context, node Node) error

	// WriteNodes writes a batch of nodes to the graph. Concurrent-batchable
	// per §1.1.17 (d); adapters MUST fan-out writes concurrently after
	// validation passes — serializing when batching is safe is a violation.
	//
	// Atomic on validation failure: all nodes are validated via
	// NodeCore.Validate first; if ANY fails, zero writes are committed.
	// After validation passes, concurrent fan-out is allowed. Mid-batch
	// write failures after validation return a *batch.Result[Node] carrying
	// the nodes that committed and per-item Failure records for those that
	// did not. Callers use errors.As(err, &target) to extract the structured
	// payload; partial-success is NEVER silently swallowed per §1.1.16
	// fail-loud invariant. Per SPEC §2.10.
	WriteNodes(ctx context.Context, nodes []Node) error

	// WriteEdge writes a single graph edge. Concurrent-by-construction per
	// §1.1.17. Validates edge via Edge.Validate before any write. Grounded
	// in §4.1 edge contract. Returns a structured error on forward-only
	// violation (§3.1.13) or out-of-scope-write (§1.1.16). Per SPEC §2.10.
	WriteEdge(ctx context.Context, edge Edge) error

	// WriteEdges writes a batch of edges. Concurrent-batchable per §1.1.17
	// (d); same serialization constraint as WriteNodes. Atomic on validation
	// failure: all edges are validated via Edge.Validate first; if ANY
	// fails, zero writes are committed. Mid-batch write failures after
	// validation return a *batch.Result[Edge] carrying the edges that
	// committed and per-item Failure records for those that did not.
	// Callers use errors.As(err, &target) to extract the structured payload;
	// partial-success is NEVER silently swallowed per §1.1.16 fail-loud
	// invariant. Per SPEC §2.10.
	WriteEdges(ctx context.Context, edges []Edge) error

	// ReadNode reads a single node by artifact ref and node ID. Defaults to
	// the current version (version_end IS NULL) per §3.1.2 version-pinned
	// read. Returns ErrArtifactNotFound when the node is absent — never
	// (Node{}, nil). Grounded in §3.1.2 + §4.7 per SPEC §2.10.
	ReadNode(ctx context.Context, ref core.ArtifactRef, id string) (Node, error)

	// ReadArtifact reads the metadata record for the artifact identified by
	// ref. Returns (ArtifactMeta, nil) when the artifact exists and
	// (ArtifactMeta{}, ErrArtifactNotFound) when it is absent — never
	// (ArtifactMeta{}, nil) on a miss per the §2.10 fail-loud invariant.
	// Grounded in §3.1.1 (ArtifactRef as foundation key) per SPEC §2.10.
	ReadArtifact(ctx context.Context, ref core.ArtifactRef) (ArtifactMeta, error)

	// QueryNodes returns nodes matching the given query criteria scoped to
	// the artifact ref. Adapters apply scope_binding.kinds_allow /
	// kinds_deny server-side per §1.1.16; out-of-scope nodes never reach
	// the caller. Grounded in §1.1.16 (scope gate invariant) + §4.7 per
	// SPEC §2.10.
	QueryNodes(ctx context.Context, q NodeQuery) ([]Node, error)

	// QueryEdges returns the current-version edges (edge_version_end ==
	// core.OpenVersionEnd) matching the given query criteria, scoped to the
	// artifact ref. The (artifact_id, branch) scope filter is applied
	// server-side per §1.1.16 — out-of-scope edges never reach the caller.
	// Optional SourceNodeID / TargetNodeID / RelationKind refine the result
	// set; an empty filter field imposes no constraint on that dimension.
	//
	// Empty q.ArtifactRef.ArtifactID is a fail-loud validation error per
	// [[fail-loud-always]] — there is no silent coercion to a project-wide
	// scan. Grounded in §1.1.16 (scope gate invariant) + §4.1 (edge contract)
	// + §4.7 per SPEC §2.10. Symmetric with QueryNodes.
	QueryEdges(ctx context.Context, q EdgeQuery) ([]Edge, error)

	// ListArtifacts returns the distinct (artifact_id, branch) refs that have
	// at least one ingested node in the store. It is the discovery primitive
	// behind the FE artifact picker (SPEC §6.6.6): the UI lists every ingested
	// artifact without the caller knowing the refs in advance. Refs are derived
	// from stored Node rows, so an artifact whose metadata was upserted but that
	// carries no nodes does not appear. Order is unspecified; callers must not
	// rely on it. An empty store returns an empty (non-nil) slice and a nil
	// error — absence of artifacts is not an error condition.
	ListArtifacts(ctx context.Context) ([]core.ArtifactRef, error)

	// DeleteNodesByFilePath deletes all CURRENT nodes whose file_path is in
	// the supplied set, scoped to ref (artifact_id + branch). It is the
	// incremental-re-ingest eviction primitive: before re-writing the nodes
	// for a file whose content changed (or removing the nodes for a file that
	// was deleted from the repo), the caller evicts the stale rows so the
	// re-write does not leave orphaned old nodes behind.
	//
	// The delete is scoped to Node rows only — file_path is a schema-global
	// predicate in DGraph and other row types (e.g. Edge provenance) may carry
	// it, so the adapter MUST filter on type(Node) to avoid collateral edge
	// deletion. An empty filePaths slice is a no-op (returns nil) — there is
	// nothing to evict and an unscoped wipe is never implied.
	//
	// Per SPEC §2.10 fail-loud invariants: an empty ref.ArtifactID is a
	// validation error, never a silent project-wide delete. Grounded in
	// §3.1.1 (ArtifactRef foundation key) + §6.7.5 (file_path locator) +
	// §3.1.13 (incremental re-ingest).
	DeleteNodesByFilePath(ctx context.Context, ref core.ArtifactRef, filePaths []string) error

	// Close performs adapter lifecycle cleanup: closes connections and
	// releases resources. Called once at adapter teardown. Calling any
	// method (including Close itself) after Close returns an error. Per
	// SPEC §2.10.
	Close() error
}
