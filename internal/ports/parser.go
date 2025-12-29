// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

import (
	"context"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// ParserPort enumerates declarations and blocks for a language.
type ParserPort interface {
	// ParseFiles parses a set of files and returns per-file DTOs.
	ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)
}
