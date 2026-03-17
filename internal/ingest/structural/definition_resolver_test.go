// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"testing"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// stubDefinitionResolver implements definitionResolver for unit tests.
type stubDefinitionResolver struct {
	def golang.Definition
	pkg golang.PackageInfo
	err error
}

// ResolveDefinition returns the configured definition result.
func (s stubDefinitionResolver) ResolveDefinition(context.Context, string, golang.Position) (golang.Definition, golang.PackageInfo, error) {
	return s.def, s.pkg, s.err
}

// TestCompositeResolver_ResolveDefinition_IgnoresInactiveFileError verifies inactive historical files do not fail structural ingest.
func TestCompositeResolver_ResolveDefinition_IgnoresInactiveFileError(t *testing.T) {
	t.Parallel()

	resolver := newCompositeResolver(nil, stubDefinitionResolver{
		err: fmt.Errorf("gopls textDocument/definition: no package metadata for file file:///tmp/repo/termios/syscalls_bsd.go"),
	})

	def, pkg, err := resolver.ResolveDefinition(context.Background(), "file:///tmp/repo/termios/syscalls_bsd.go", golang.Position{Line: 1, Column: 1})
	if err != nil {
		t.Fatalf("ResolveDefinition: %v", err)
	}
	if def != (golang.Definition{}) {
		t.Fatalf("expected empty definition, got %#v", def)
	}
	if pkg != (golang.PackageInfo{}) {
		t.Fatalf("expected empty package info, got %#v", pkg)
	}
}

// TestCompositeResolver_ResolveDefinition_ReportsWorkspaceFailures verifies broad resolver failures still surface.
func TestCompositeResolver_ResolveDefinition_ReportsWorkspaceFailures(t *testing.T) {
	t.Parallel()

	resolver := newCompositeResolver(nil, stubDefinitionResolver{
		err: fmt.Errorf("gopls textDocument/definition: no packages found for open workspace"),
	})

	if _, _, err := resolver.ResolveDefinition(context.Background(), "file:///tmp/repo/file.go", golang.Position{Line: 1, Column: 1}); err == nil {
		t.Fatalf("expected workspace failure to surface")
	}
}
