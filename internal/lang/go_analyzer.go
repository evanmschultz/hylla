package lang

import (
	"context"
	"fmt"
	"strings"
	"unicode"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/hylla-io/bage/pkg/bage"
)

// GoAnalyzer is the concrete Analyzer adapter for Go source files (bage.LangGo).
// It implements the Analyzer contract and is the first concrete adapter landing
// as part of drop_046.
//
// Active checks (§6.12):
//   - Lint: missing-package-doc, missing-decl-doc
//   - Vet: blank-import
//
// CFG/RTA-based checks (DeadCode, Leak, Security) are no-ops pending later drops.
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

// Lint runs Go-specific style checks over input.Files. Two deterministic checks
// are active: missing-package-doc and missing-decl-doc.
//
// missing-package-doc: a ParsedFile that (a) has an empty Doc field AND
// (b) declares at least one exported symbol is flagged. The condition (b) is a
// practical guard — unexported-only files (e.g. internal helpers, test fixtures)
// commonly omit a package doc without a style violation; flagging them would
// produce noise on legitimate code. The check is file-scoped (no cross-file
// analysis) and requires no live toolchain.
//
// missing-decl-doc: an exported declaration (name begins with an upper-case
// letter) whose Doc field is empty is flagged when its kind is documentable:
// function_declaration, method_declaration, or type_declaration (which covers
// both struct and interface types in the tree-sitter-go grammar). const and var
// declarations are excluded — Go style does not require every constant or
// variable to carry a doc comment.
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

		// ---- missing-package-doc ----
		if pf.Doc == "" && fileHasExportedDecl(pf.Decls) {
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

		// ---- missing-decl-doc ----
		for _, d := range pf.Decls {
			if !isExportedIdent(d.Name) {
				continue // unexported — not required to be documented
			}
			if d.Doc != "" {
				continue // already documented
			}
			if !isDocumentableKind(d.Kind) {
				continue // const/var and other non-documentable kinds are excluded
			}
			finding := Finding{
				Rule: "missing-decl-doc",
				Message: fmt.Sprintf(
					"exported %s %q in file %q lacks a documentation comment",
					d.Kind, d.Name, pf.Path,
				),
				Reasons: []string{
					"Effective Go §Commentary: every exported symbol should carry a doc comment naming the symbol",
					fmt.Sprintf("declaration %q: Doc field is empty (kind=%s)", d.Name, d.Kind),
				},
				Location: SourceLocation{
					FilePath: pf.Path,
					Position: core.Position{
						// NameRange.Start.Line is 0-indexed; core.Position.StartLine is 1-indexed.
						StartLine: d.NameRange.Start.Line + 1,
					},
				},
			}
			if err := finding.Validate(); err != nil {
				panic(fmt.Sprintf("lang: GoAnalyzer.Lint: internal: invalid missing-decl-doc Finding: %v", err))
			}
			findings = append(findings, finding)
		}
	}
	return findings, nil
}

// Vet runs Go-specific correctness checks over input.Files. One check is active:
// blank-import.
//
// blank-import: any import with alias "_" in a non-test file (.go path that does
// NOT end with _test.go) is flagged. Blank imports are Go's driver-registration
// pattern (e.g. _ "database/sql/driver" for side-effect init), but they obscure
// dependency intent and make dead-import detection harder. Callers that
// legitimately need the side-effect should suppress this finding and document why.
//
// Known false positive: driver-registration imports (e.g. _ "net/http/pprof",
// _ "github.com/lib/pq") are idiomatically correct in Go. This check fires on
// them and the suppresssion list is the caller's responsibility — this package
// intentionally stays policy-free.
//
// ctx.Done() is honoured: if the context is cancelled, Vet returns any findings
// accumulated so far along with a wrapped context error.
func (g *GoAnalyzer) Vet(ctx context.Context, input AnalysisInput) ([]Finding, error) {
	var findings []Finding
	for i := range input.Files {
		select {
		case <-ctx.Done():
			return findings, fmt.Errorf("lang: GoAnalyzer.Vet: %w", ctx.Err())
		default:
		}
		pf := &input.Files[i]

		// Test files use blank imports legitimately (e.g. _ "testing/iotest");
		// skip them entirely so the check does not fire on test-only side-effects.
		if strings.HasSuffix(pf.Path, "_test.go") {
			continue
		}

		for _, imp := range pf.Imports {
			if imp.Alias != "_" {
				continue
			}
			finding := Finding{
				Rule: "blank-import",
				Message: fmt.Sprintf(
					"file %q has a blank import %q (alias _): prefer an explicit import or a documented side-effect justification",
					pf.Path, imp.Path,
				),
				Reasons: []string{
					"blank imports obscure dependency intent and bypass unused-import detection by the Go compiler",
					fmt.Sprintf("import %q has alias \"_\": the package is imported only for its init() side-effects", imp.Path),
				},
				Location: SourceLocation{FilePath: pf.Path},
			}
			if err := finding.Validate(); err != nil {
				panic(fmt.Sprintf("lang: GoAnalyzer.Vet: internal: invalid blank-import Finding: %v", err))
			}
			findings = append(findings, finding)
		}
	}
	return findings, nil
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

// isDocumentableKind reports whether a raw tree-sitter grammar kind (as emitted
// by the bage adapter) denotes a declaration that Go convention requires to carry
// a documentation comment. The set covers functions, methods, and type declarations
// (which encompass both struct and interface types in the tree-sitter-go grammar).
//
// const_declaration and var_declaration are explicitly excluded: Go style does not
// mandate a doc comment on every constant or variable; grouped decls often share
// a single block comment and the tool cannot reliably attribute it to individual
// members without full AST analysis.
func isDocumentableKind(kind string) bool {
	switch kind {
	case "function_declaration", "method_declaration", "type_declaration":
		return true
	}
	return false
}
