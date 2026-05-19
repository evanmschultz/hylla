// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the DTO types used by these interfaces.
package ports

import "context"

// LSPPort is the boundary between the service layer and any language server
// adapter. The service layer uses LSPPort to resolve symbol definitions,
// package metadata, cross-file references, and documentation without knowing
// which language server or which language is in use. Concrete adapters (e.g.,
// a gopls adapter for Go, a tsserver adapter for TypeScript) implement this
// interface; each adapter translates between the language server's wire protocol
// and the language-neutral DTOs declared in types.go.
//
// All implementations must be safe to call concurrently. fileURI parameters
// use LSP-style file URI form — see individual method Godoc for details.
type LSPPort interface {
	// Definition resolves the canonical declaration site for the symbol at pos
	// within fileURI and returns a language-neutral Definition descriptor.
	// fileURI is an LSP-style file URI (e.g. "file:///path/to/file.go"), not a
	// bare filesystem path. Callers constructing fileURI from a path must apply
	// percent-encoding per RFC 3986 and prepend the "file://" scheme.
	Definition(ctx context.Context, fileURI string, pos Position) (Definition, error)

	// PackageInfo returns language-neutral metadata for the package or module
	// that contains the file identified by fileURI.
	// fileURI is an LSP-style file URI (e.g. "file:///path/to/file.go"), not a
	// bare filesystem path. Callers constructing fileURI from a path must apply
	// percent-encoding per RFC 3986 and prepend the "file://" scheme.
	PackageInfo(ctx context.Context, fileURI string) (PackageInfo, error)

	// References resolves all reference locations for the symbol at pos within
	// fileURI and returns one Reference per usage site found across the codebase.
	// fileURI is an LSP-style file URI (e.g. "file:///path/to/file.go"), not a
	// bare filesystem path. Callers constructing fileURI from a path must apply
	// percent-encoding per RFC 3986 and prepend the "file://" scheme.
	References(ctx context.Context, fileURI string, pos Position) ([]Reference, error)

	// Doc returns the documentation string for the symbol at pos within
	// fileURI. The returned string is plain text (no markup) suitable for
	// embedding in graph-node metadata. Empty string means no documentation
	// is available for the symbol.
	// fileURI is an LSP-style file URI (e.g. "file:///path/to/file.go"), not a
	// bare filesystem path. Callers constructing fileURI from a path must apply
	// percent-encoding per RFC 3986 and prepend the "file://" scheme.
	Doc(ctx context.Context, fileURI string, pos Position) (string, error)
}
