// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"strings"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"github.com/evanmschultz/hylla/internal/lang/go/resolve"
)

// definitionResolver resolves symbol definitions for a file position.
type definitionResolver interface {
	ResolveDefinition(ctx context.Context, fileURI string, pos golang.Position) (golang.Definition, golang.PackageInfo, error)
}

// compositeResolver resolves definitions using a type index first, then falls back to LSP.
type compositeResolver struct {
	// types holds the type-based resolver.
	types *typeIndex
	// fallback resolves definitions via LSP when type info is missing.
	fallback *resolve.Resolver
}

// newCompositeResolver builds a resolver that prefers type-index results with LSP fallback.
func newCompositeResolver(types *typeIndex, fallback *resolve.Resolver) *compositeResolver {
	return &compositeResolver{
		types:    types,
		fallback: fallback,
	}
}

// ResolveDefinition resolves a definition using the type index or LSP fallback.
func (r *compositeResolver) ResolveDefinition(ctx context.Context, fileURI string, pos golang.Position) (golang.Definition, golang.PackageInfo, error) {
	if r == nil {
		return golang.Definition{}, golang.PackageInfo{}, fmt.Errorf("resolver is nil")
	}
	if r.types != nil {
		def, pkg, ok, err := r.types.ResolveDefinition(ctx, fileURI, pos)
		if err != nil {
			return golang.Definition{}, golang.PackageInfo{}, err
		}
		if ok && definitionHasLocation(def) {
			return def, pkg, nil
		}
	}
	if r.fallback != nil {
		return r.fallback.ResolveDefinition(ctx, fileURI, pos)
	}
	return golang.Definition{}, golang.PackageInfo{}, fmt.Errorf("definition not resolved")
}

// definitionHasLocation reports whether a definition includes a source location.
func definitionHasLocation(def golang.Definition) bool {
	return strings.TrimSpace(def.URI) != ""
}
