// Package lang defines the per-language Analyzer contract and the registry
// that maps a bage.Lang key to a registered Analyzer implementation.
//
// This contract is the drop_046 foundation for SPEC §6.12's heuristic check
// pipeline. CFG construction, RTA-style dead-code reachability, and concrete
// per-language adapters are separate drops — this package contains ONLY the
// contract types and the registry wiring.
//
// Architecture note: the Analyzer interface lives here in internal/lang rather
// than internal/ports to keep the lang-domain contract co-located with its
// registry and future per-language adapter packages. internal/ports owns
// cross-cutting I/O ports (storage, logger, parser, LSP); the per-language
// analysis domain is a separate concern.
package lang

import (
	"context"
	"fmt"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/hylla-io/bage/pkg/bage"
)

// AnalysisInput is the corpus passed to each Analyzer check method. It carries
// the parsed material that a check operates over — the set of ParsedFile values
// representing the files in scope for this analysis session.
//
// Rationale: the original interface passed only context.Context to each check,
// giving checkers no material to analyse (a latent design flaw). AnalysisInput
// closes that gap without adding per-method parameters — callers construct one
// input value and pass it consistently to every check, keeping the call site
// uniform even as the corpus shape evolves.
//
// Files may be empty (zero files in scope) — callers must handle the empty case
// gracefully (return zero findings, not an error).
type AnalysisInput struct {
	// Files is the set of parsed source files that constitute the analysis corpus
	// for this call. Order is not significant for correctness; implementations
	// MUST NOT mutate the slice or its elements.
	Files []ports.ParsedFile
}

// SourceLocation pinpoints a finding within a source file. FilePath carries
// the absolute or repo-root-relative file path; Position carries the
// byte-addressed region consistent with the SPEC §6.7.5 locator contract.
//
// SARIF 2.1.0 mapping: FilePath → artifactLocation.uri; Position byte offsets
// → region.byteOffset / region.byteLength; line/col fields → region.startLine /
// region.startColumn for editor navigation.
type SourceLocation struct {
	// FilePath is the absolute or repo-root-relative path to the source file.
	FilePath string
	// Position is the byte-addressed region of the finding within the file.
	core.Position
}

// Finding is one diagnostic result from an Analyzer check. Every finding MUST
// carry non-empty Rule, Message, and Reasons — a finding without reasons is
// rejected by the §6.12 falsifiable contract. Location is optional (some
// checks flag file-level or package-level issues with no precise byte range).
//
// SARIF 2.1.0 mapping: Rule → ruleId; Message → message.text; Location → the
// physicalLocation element; Reasons → the related-location rationale array.
//
// Findings serialize to SARIF 2.1.0 at the MCP skill layer (§6.12 / §6.13);
// this type is the in-process canonical form.
type Finding struct {
	// Rule names the check that produced this finding (e.g. "dead-code",
	// "acquire-without-release", "source-sink-path"). Must be non-empty.
	Rule string

	// Message is the human-readable explanation of this specific finding
	// instance. Must be non-empty.
	Message string

	// Reasons is the ordered set of evidence items that justify this finding.
	// SPEC §6.12 falsifiable: a finding without reasons is invalid — every
	// finding must be explainable by construction. Must contain ≥1 element.
	Reasons []string

	// Location is the source site of the finding. May be zero-value when the
	// finding applies at file or package granularity (e.g. a missing package
	// doc, an import-cycle flag).
	Location SourceLocation
}

// Validate checks that the Finding satisfies the §6.12 falsifiable contract:
// Rule, Message, and Reasons must all be non-empty. Location is intentionally
// NOT validated here — the Godoc permits a zero-value Location for findings
// that apply at file or package granularity with no precise byte range.
//
// Validate is the enforcement gate: callers that produce Findings MUST call
// Validate before surfacing them (e.g. in an Analyzer method or a registry
// that collects check output).
func (f Finding) Validate() error {
	if f.Rule == "" {
		return fmt.Errorf("lang: Finding.Validate: Rule must be non-empty")
	}
	if f.Message == "" {
		return fmt.Errorf("lang: Finding.Validate: Message must be non-empty")
	}
	if len(f.Reasons) == 0 {
		return fmt.Errorf("lang: Finding.Validate: Reasons must contain at least one element (§6.12 falsifiable contract)")
	}
	return nil
}

// Analyzer is the per-language analysis adapter contract, modelled on the
// go/analysis Analyzer shape (SPEC §6.12). A concrete adapter for each
// supported language implements this interface and is registered in the
// package-level Registry.
//
// The structural extract entry point (Extract) plus the per-category check
// hooks are the two sides of the contract: Extract drives the graph-building
// pipeline; the check hooks run over the already-built graph to produce
// §6.12 Findings.
//
// Concurrency: each method may be called concurrently from the §7.1
// ready-queue scheduler. Implementations MUST be safe for concurrent use.
type Analyzer interface {
	// Lang returns the bage.Lang this adapter handles. The registry uses this
	// to verify registration consistency.
	Lang() bage.Lang

	// Name returns the stable, lowercase kebab-case identifier for this
	// adapter (e.g. "go", "typescript"). Used in log messages and SARIF output.
	Name() string

	// Lint runs style/formatting checks over input.Files and returns any
	// findings. Returning a nil or empty slice signals no findings. ctx carries
	// cancellation; implementations must honour ctx.Done().
	Lint(ctx context.Context, input AnalysisInput) ([]Finding, error)

	// Vet runs correctness/suspicious-code checks over input.Files and returns
	// any findings.
	Vet(ctx context.Context, input AnalysisInput) ([]Finding, error)

	// DeadCode runs dead-code reachability analysis (§6.12 native graph-query)
	// over input.Files and returns any findings.
	DeadCode(ctx context.Context, input AnalysisInput) ([]Finding, error)

	// Leak runs acquire-without-release / lost-cancel / Close-pairing analysis
	// (§6.12 native tier-2 CFG analysis) over input.Files and returns any findings.
	Leak(ctx context.Context, input AnalysisInput) ([]Finding, error)

	// Security runs source→sink taint-path triage (§6.12 BFS path-exists) over
	// input.Files and returns any findings.
	Security(ctx context.Context, input AnalysisInput) ([]Finding, error)
}
