// Package golang provides Go-specific DTOs for language adapters.
package golang

import "github.com/evanmschultz/hylla/internal/core"

// Position pins a source location with 0-based line and byte column offsets.
type Position struct {
	Line   int `json:"line"`
	Column int `json:"character"`
}

// Range groups a start/end location for a source span.
type Range struct {
	Start Position `json:"start"`
	End   Position `json:"end"`
}

// File captures parser output for a single Go source file.
type File struct {
	URI               string
	Path              string
	PackageName       string
	PackageImportPath string
	Build             core.BuildLabels
	Decls             []Decl
	Imports           []Import
	DocComment        string
	Source            []byte // Source holds the raw file contents.
}

// Import captures a single import statement for dependency planning.
type Import struct {
	Path  string
	Alias string
}

// Decl describes a top-level declaration discovered by the parser.
type Decl struct {
	Name          string
	Receiver      string
	Kind          core.BlockKind
	NameRange     Range
	SpanRange     Range
	ReceiverRange Range
	Doc           string
}

// Definition captures the canonical symbol resolved by the LSP.
type Definition struct {
	PackageImportPath string
	Name              string
	Receiver          string
	Kind              core.BlockKind
	Doc               string
	URI               string
	Position          Position
}

// PackageInfo exposes metadata resolved by the language server.
type PackageInfo struct {
	ImportPath    string
	Name          string
	ModulePath    string
	ModuleVersion string
	GoVersion     string
}

// Reference captures a resolved reference location for dependency edges.
type Reference struct {
	URI               string
	Range             Range
	PackageImportPath string
	Name              string
	Receiver          string
	Kind              core.BlockKind
}
