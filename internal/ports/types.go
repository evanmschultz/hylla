// Package ports declares the rebuild's language-agnostic port interfaces and
// their corresponding DTO types. Every external dependency (parser, LSP,
// storage, logger) that the service layer needs goes through a port interface
// declared here; concrete adapters in internal/adapters/* implement those
// interfaces. This enforces the hexagonal architecture invariant from SPEC
// §1.1.5 and §3.2.2: no service-layer file imports an adapter package directly.
//
// DTO types in this file are language-neutral — they carry no Go-specific field
// names (build_tags, go_version, receiver_type_id, build_goos, build_goarch)
// and no imports from language-specific subpackages. They represent the
// information contract between the service layer and the parser/LSP adapters
// for any supported language.
package ports

// Position represents a zero-based line and character-column offset within a
// source file, following the LSP TextDocumentPositionParams convention (line
// 0-based, character 0-based byte column). All parser and LSP port methods that
// deal with source locations use Position as their coordinate type.
type Position struct {
	// Line is the 0-based line number within the source file.
	Line int `json:"line"`

	// Column is the 0-based byte-column offset on the line. This matches the
	// LSP "character" field; field is named Column here to be explicit about
	// its coordinate role rather than its wire-format name.
	Column int `json:"column"`
}

// Range represents a contiguous span of source text as a [Start, End) interval
// of Position values. Both endpoints are 0-based (line, column). Callers that
// need to extract the spanned bytes from a source buffer use Start and End as
// exclusive-End byte coordinates per LSP Range semantics.
type Range struct {
	// Start is the inclusive start of the range.
	Start Position `json:"start"`

	// End is the exclusive end of the range.
	End Position `json:"end"`
}

// Import describes a single import statement within a parsed source file. The
// fields are language-neutral: every import in every supported language has a
// canonical path (the target module / package / namespace) and an optional
// local alias (the name the importing file uses to reference the imported
// symbol space).
type Import struct {
	// Path is the canonical import path for the imported module, package, or
	// namespace (e.g. "fmt", "os", "encoding/json" in Go; "express" in Node.js;
	// "collections" in Python).
	Path string `json:"path"`

	// Alias is the local name used in the importing file to reference the
	// imported symbol space. Empty string means no alias (use the default
	// name derived from the import path). A blank-import alias ("_" in Go)
	// is represented as the literal string "_".
	Alias string `json:"alias"`
}

// Decl describes a top-level declaration discovered by the parser within a
// source file. The fields are language-neutral: every supported language has
// named declarations of various kinds (functions, types, classes, constants,
// variables, etc.) at the top level of a file.
type Decl struct {
	// Name is the declared symbol's name as it appears in source.
	Name string `json:"name"`

	// Kind is a language-neutral string discriminant for the declaration's
	// syntactic category (e.g. "function", "type", "class", "constant",
	// "variable", "interface"). The canonical kind vocabulary is defined by
	// the graph layer (SPEC §6.2); the parser adapter maps language-specific
	// AST node types to these canonical strings.
	Kind string `json:"kind"`

	// ContainerType is the name of the enclosing type or class that owns this
	// declaration, if any. For a Go method, this is the receiver type name;
	// for a TypeScript class method, this is the class name; for a Rust impl
	// block method, this is the implementing type name. Empty string means the
	// declaration is free-standing (not owned by any enclosing type).
	ContainerType string `json:"container_type,omitempty"`

	// NameRange is the source span covering the declaration's name token only.
	// Clients that need to annotate or jump to the name (not the full body)
	// use this range.
	NameRange Range `json:"name_range"`

	// BodyRange is the source span covering the declaration's entire body,
	// from the declaration keyword through the closing delimiter. Clients that
	// need to extract the full text of the declaration use this range.
	BodyRange Range `json:"body_range"`

	// Doc is the documentation comment attached to this declaration as
	// extracted by the parser. Empty string if no documentation is present.
	Doc string `json:"doc,omitempty"`
}

// ParsedFile captures the parser output for a single source file. It provides
// the service layer with all the structural information it needs to build graph
// nodes and edges for one file without retaining the raw source bytes or
// language-specific AST types.
//
// URI is in LSP-style file URI form (e.g. "file:///absolute/path/to/file.go"),
// not a bare filesystem path. Callers constructing a URI from a filesystem path
// must apply percent-encoding per RFC 3986 and prepend the "file://" scheme.
// Callers consuming URI to access the filesystem must strip the "file://"
// scheme prefix before passing to filesystem APIs.
type ParsedFile struct {
	// URI is the LSP-style file URI (e.g. "file:///path/to/file.go") that
	// uniquely identifies this file within the ingest session. See the type
	// Godoc for URI encoding requirements.
	URI string `json:"uri"`

	// Path is the filesystem path of this file as the parser resolved it.
	// Unlike URI, Path is the raw OS path without URI encoding or the
	// "file://" scheme. Service-layer consumers should prefer URI for
	// graph-node identity and Path only for filesystem operations.
	Path string `json:"path"`

	// PackageName is the package or module name declared at the top of this
	// file (e.g. the "package foo" identifier in Go; the module name in
	// TypeScript/ESM; the module declaration in Python). Language adapters
	// that do not have a per-file package/module name leave this empty.
	PackageName string `json:"package_name,omitempty"`

	// PackageImportPath is the canonical import path for the package that
	// contains this file (e.g. "github.com/example/repo/internal/foo" in Go;
	// the package.json "name" field in Node.js). Language adapters that do
	// not have a canonical import path leave this empty.
	PackageImportPath string `json:"package_import_path,omitempty"`

	// Decls is the ordered list of top-level declarations found in this file
	// by the parser. Order matches declaration order in the source.
	Decls []Decl `json:"decls,omitempty"`

	// Imports is the ordered list of import statements found in this file.
	// Order matches import order in the source.
	Imports []Import `json:"imports,omitempty"`

	// Doc is the file-level documentation comment, if any (e.g. a Go package
	// doc comment, a JSDoc module comment, a Python module docstring). Empty
	// string if no file-level documentation is present.
	Doc string `json:"doc,omitempty"`
}

// Definition captures the canonical symbol resolved by an LSP definition lookup.
// It describes where a symbol is declared (its authoritative location) together
// with enough metadata for the service layer to build a definition edge in the
// graph.
//
// URI is in LSP-style file URI form (e.g. "file:///absolute/path/to/file.go").
// See ParsedFile for URI encoding requirements.
type Definition struct {
	// PackageImportPath is the canonical import path of the package or module
	// that declares this symbol (e.g. "github.com/example/repo/internal/foo"
	// in Go; the npm package name in Node.js). Empty string if the language
	// adapter cannot determine the import path.
	PackageImportPath string `json:"package_import_path,omitempty"`

	// Name is the symbol's declared name.
	Name string `json:"name"`

	// ContainerType is the enclosing type or class that owns this symbol, if
	// any. See Decl.ContainerType for the language-neutral semantics.
	ContainerType string `json:"container_type,omitempty"`

	// Kind is the symbol's syntactic kind, using the same canonical vocabulary
	// as Decl.Kind.
	Kind string `json:"kind,omitempty"`

	// Doc is the documentation comment attached to this symbol's declaration.
	// Empty string if no documentation is present.
	Doc string `json:"doc,omitempty"`

	// URI is the LSP-style file URI of the file that declares this symbol.
	// See the type Godoc for URI encoding requirements.
	URI string `json:"uri"`

	// Position is the source location of the symbol's name token within the
	// file at URI.
	Position Position `json:"position"`
}

// PackageInfo exposes package or module metadata resolved by the language
// server. It provides the service layer with the information it needs to build
// package-level graph nodes without retaining language-specific resolver types.
type PackageInfo struct {
	// ImportPath is the canonical import path for this package or module
	// (e.g. "github.com/example/repo/internal/foo" in Go; the npm package
	// name in Node.js; the Python module dotted path).
	ImportPath string `json:"import_path"`

	// Name is the short package or module name as declared in source (e.g.
	// the "foo" in "package foo"; the "name" in package.json).
	Name string `json:"name"`

	// ModulePath is the root module or project path that contains this
	// package (e.g. the Go module path from go.mod; the package.json
	// workspace root; the Python project name from pyproject.toml). Empty
	// string if the language adapter cannot determine the module path.
	ModulePath string `json:"module_path,omitempty"`

	// Version is the version of the module that contains this package, as
	// resolved by the language server (e.g. a semver string, a VCS commit
	// hash, or a distribution version). Empty string if unknown or not
	// applicable.
	Version string `json:"version,omitempty"`

	// LanguageVersion is the minimum or declared language version required
	// by this package or module (e.g. the "go 1.22" directive from go.mod;
	// the "engines.node" field from package.json; the "python_requires"
	// from setup.cfg). Empty string if the language adapter does not surface
	// a language version.
	LanguageVersion string `json:"language_version,omitempty"`
}

// Reference captures a single resolved reference location for use in building
// dependency edges in the graph. Each Reference identifies one usage site of a
// symbol within the codebase.
//
// URI is in LSP-style file URI form (e.g. "file:///absolute/path/to/file.go").
// See ParsedFile for URI encoding requirements.
type Reference struct {
	// URI is the LSP-style file URI of the file that contains this reference.
	// See the type Godoc for URI encoding requirements.
	URI string `json:"uri"`

	// Range is the source span within the file at URI that covers the
	// reference token.
	Range Range `json:"range"`

	// PackageImportPath is the canonical import path of the package or module
	// that contains this reference site. Empty string if the language adapter
	// cannot determine the import path.
	PackageImportPath string `json:"package_import_path,omitempty"`

	// Name is the name of the referenced symbol.
	Name string `json:"name"`

	// ContainerType is the enclosing type or class that owns the declaration
	// site of the referenced symbol, if any. See Decl.ContainerType for the
	// language-neutral semantics.
	ContainerType string `json:"container_type,omitempty"`

	// Kind is the syntactic kind of the referenced symbol, using the same
	// canonical vocabulary as Decl.Kind.
	Kind string `json:"kind,omitempty"`
}
