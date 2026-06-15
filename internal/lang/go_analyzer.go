package lang

import (
	"context"
	"fmt"
	"strings"
	"unicode"

	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/hylla-io/bage/pkg/bage"
)

// GoAnalyzer is the concrete Analyzer adapter for Go source files (bage.LangGo).
// It implements the Analyzer contract and is the first concrete adapter landing
// as part of drop_046.
//
// The Lint check is the only active check in this drop; all other check methods
// are no-ops pending CFG/RTA work in later drops.
//
// Concurrency: all methods are safe for concurrent use — GoAnalyzer carries no
// mutable state.
type GoAnalyzer struct{}

// NewGoAnalyzer returns a ready-to-use GoAnalyzer. The constructor follows the
// same pattern as NewNoopAnalyzer — enables isolated construction in tests and
// avoids package-level singleton mutation.
func NewGoAnalyzer() *GoAnalyzer { return &GoAnalyzer{} }

// Ensure GoAnalyzer satisfies the Analyzer interface at compile time.
var _ Analyzer = (*GoAnalyzer)(nil)

// Lang implements Analyzer.
func (g *GoAnalyzer) Lang() bage.Lang { return bage.LangGo }

// Name implements Analyzer.
func (g *GoAnalyzer) Name() string { return "go" }

// Lint runs Go-specific style checks over input.Files. One deterministic check
// is active: missing-package-doc.
//
// missing-package-doc: a ParsedFile that (a) has an empty Doc field AND
// (b) declares at least one exported symbol is flagged. The condition (b) is a
// practical guard — unexported-only files (e.g. internal helpers, test fixtures)
// commonly omit a package doc without a style violation; flagging them would
// produce noise on legitimate code. The check is file-scoped (no cross-file
// analysis) and requires no live toolchain.
//
// ctx.Done() is honoured: if the context is cancelled, Lint returns any findings
// accumulated so far along with a wrapped context error.
func (g *GoAnalyzer) Lint(ctx context.Context, input AnalysisInput) ([]Finding, error) {
	var findings []Finding
	for i := range input.Files {
		select {
		case <-ctx.Done():
			return findings, fmt.Errorf("lang: GoAnalyzer.Lint: %w", ctx.Err())
		default:
		}
		pf := &input.Files[i]
		if pf.Doc != "" {
			// File already has package documentation — no finding.
			continue
		}
		if !fileHasExportedDecl(pf.Decls) {
			// No exported symbols — omitting package doc is acceptable.
			continue
		}
		finding := Finding{
			Rule: "missing-package-doc",
			Message: fmt.Sprintf(
				"file %q declares exported symbols but has no package-level documentation comment",
				pf.Path,
			),
			Reasons: []string{
				"Effective Go §Commentary: every package should have a package comment",
				fmt.Sprintf("file %q: Doc field is empty, no package comment extracted by parser", pf.Path),
			},
			Location: SourceLocation{FilePath: pf.Path},
		}
		// Validate at construction time — a failure here is a programming error.
		if err := finding.Validate(); err != nil {
			panic(fmt.Sprintf("lang: GoAnalyzer.Lint: internal: invalid Finding constructed: %v", err))
		}
		findings = append(findings, finding)
	}
	return findings, nil
}

// Vet implements Analyzer (noop — CFG-based correctness checks land in a later drop).
func (g *GoAnalyzer) Vet(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// DeadCode implements Analyzer (noop — RTA dead-code reachability lands in a later drop).
func (g *GoAnalyzer) DeadCode(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// Leak implements Analyzer (noop — acquire/release CFG analysis lands in a later drop).
func (g *GoAnalyzer) Leak(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// Security implements Analyzer (noop — taint-path BFS analysis lands in a later drop).
func (g *GoAnalyzer) Security(_ context.Context, _ AnalysisInput) ([]Finding, error) {
	return nil, nil
}

// fileHasExportedDecl reports whether decls contains at least one declaration
// whose name begins with an upper-case Unicode letter (i.e. exported in Go).
func fileHasExportedDecl(decls []ports.Decl) bool {
	for _, d := range decls {
		if isExportedIdent(d.Name) {
			return true
		}
	}
	return false
}

// isExportedIdent reports whether name is an exported Go identifier. An empty
// name or a name beginning with a non-letter rune is not exported.
func isExportedIdent(name string) bool {
	trimmed := strings.TrimSpace(name)
	if trimmed == "" {
		return false
	}
	r := []rune(trimmed)[0]
	return unicode.IsUpper(r)
}
