// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the DTO types used by these interfaces.
package ports

import "context"

// ParserPort is the boundary between the service layer and any language-specific
// parser adapter. The service layer calls ParseFiles to obtain structural
// information about a set of source files; concrete adapters (e.g., the
// bage ParserPort implementation at internal/adapters/parser/bage) implement
// this interface. Decoupling through this port means the structural service
// never imports a language-specific package — it only ever sees the
// language-neutral ParsedFile DTO.
//
// All implementations must be safe to call concurrently. Callers are responsible
// for providing absolute filesystem paths; implementations must not perform path
// resolution relative to a working directory.
type ParserPort interface {
	// ParseFiles parses the source files at the given filesystem paths and
	// returns one ParsedFile per path, in the same order as the input slice.
	// paths must be absolute filesystem paths (not LSP-style file URIs).
	// If a file cannot be parsed, the implementation returns an error for
	// the entire call; partial results are not guaranteed.
	ParseFiles(ctx context.Context, paths []string) ([]ParsedFile, error)
}
