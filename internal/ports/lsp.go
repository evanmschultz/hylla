// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

import (
	"context"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// LSPPort resolves definitions and package metadata via a language server.
type LSPPort interface {
	// Definition resolves the canonical definition for a symbol.
	Definition(ctx context.Context, fileURI string, pos golang.Position) (golang.Definition, error)
	// PackageInfo returns metadata for the package containing the file.
	PackageInfo(ctx context.Context, fileURI string) (golang.PackageInfo, error)
	// References resolves reference locations for a symbol.
	References(ctx context.Context, fileURI string, pos golang.Position) ([]golang.Reference, error)
	// Doc returns external documentation for the symbol at the position.
	Doc(ctx context.Context, fileURI string, pos golang.Position) (string, error)
}
