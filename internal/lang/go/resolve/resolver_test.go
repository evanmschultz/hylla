// Package resolve coordinates Go language resolution using ports.
package resolve

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// stubLSP supplies deterministic LSP responses for resolver tests.
type stubLSP struct {
	definition    golang.Definition
	definitionErr error
	packageInfo   golang.PackageInfo
	packageErr    error
}

// Definition returns the configured definition response.
func (s stubLSP) Definition(_ context.Context, _ string, _ golang.Position) (golang.Definition, error) {
	return s.definition, s.definitionErr
}

// PackageInfo returns the configured package metadata response.
func (s stubLSP) PackageInfo(_ context.Context, _ string) (golang.PackageInfo, error) {
	return s.packageInfo, s.packageErr
}

// References is unused in resolver tests.
func (s stubLSP) References(_ context.Context, _ string, _ golang.Position) ([]golang.Reference, error) {
	return nil, nil
}

// Doc is unused in resolver tests.
func (s stubLSP) Doc(_ context.Context, _ string, _ golang.Position) (string, error) {
	return "", nil
}

// stubParser supplies deterministic parser responses for resolver tests.
type stubParser struct{}

// ParseFiles returns no files for resolver tests.
func (stubParser) ParseFiles(_ context.Context, _ []string) ([]golang.File, error) {
	return nil, nil
}

// parserFunc adapts a function into the parser interface for tests.
type parserFunc func(ctx context.Context, paths []string) ([]golang.File, error)

// ParseFiles delegates to the underlying function.
func (f parserFunc) ParseFiles(ctx context.Context, paths []string) ([]golang.File, error) {
	return f(ctx, paths)
}

// TestNewResolver_RequiresDependencies verifies constructor validation.
func TestNewResolver_RequiresDependencies(t *testing.T) {
	if _, err := NewResolver(nil, stubParser{}); err == nil {
		t.Fatalf("expected nil lsp error")
	}
	if _, err := NewResolver(stubLSP{}, nil); err == nil {
		t.Fatalf("expected nil parser error")
	}
}

// TestResolver_ResolveDefinition_IgnoresInactiveFileErrors verifies inactive-file metadata errors do not abort definition resolution.
func TestResolver_ResolveDefinition_IgnoresInactiveFileErrors(t *testing.T) {
	resolver, err := NewResolver(stubLSP{definitionErr: fmt.Errorf("no package metadata for file file:///tmp/repo/termios/syscalls_bsd.go")}, stubParser{})
	if err != nil {
		t.Fatalf("new resolver: %v", err)
	}
	def, pkg, err := resolver.ResolveDefinition(context.Background(), "file:///tmp/repo/file.go", golang.Position{Line: 1, Column: 1})
	if err != nil {
		t.Fatalf("resolve definition: %v", err)
	}
	if def != (golang.Definition{}) {
		t.Fatalf("expected empty definition, got %#v", def)
	}
	if pkg != (golang.PackageInfo{}) {
		t.Fatalf("expected empty package info, got %#v", pkg)
	}
}

// TestResolver_ResolveDefinition_IgnoresInactivePackageMetadata verifies package metadata failures for inactive files are tolerated.
func TestResolver_ResolveDefinition_IgnoresInactivePackageMetadata(t *testing.T) {
	resolver, err := NewResolver(stubLSP{
		definition: golang.Definition{URI: "file:///tmp/repo/file.go", Position: golang.Position{Line: 1, Column: 1}},
		packageErr: fmt.Errorf("build constraints exclude all Go files"),
	}, stubParser{})
	if err != nil {
		t.Fatalf("new resolver: %v", err)
	}
	def, pkg, err := resolver.ResolveDefinition(context.Background(), "file:///tmp/repo/file.go", golang.Position{Line: 1, Column: 1})
	if err != nil {
		t.Fatalf("resolve definition: %v", err)
	}
	if def != (golang.Definition{}) || pkg != (golang.PackageInfo{}) {
		t.Fatalf("expected inactive-file failure to return empty results, got def=%#v pkg=%#v", def, pkg)
	}
}

// TestResolver_ResolveDefinition_ReportsWorkspaceFailures verifies broad package-loading failures still surface.
func TestResolver_ResolveDefinition_ReportsWorkspaceFailures(t *testing.T) {
	t.Parallel()

	resolver, err := NewResolver(stubLSP{definitionErr: fmt.Errorf("no packages found for open workspace")}, stubParser{})
	if err != nil {
		t.Fatalf("new resolver: %v", err)
	}
	if _, _, err := resolver.ResolveDefinition(context.Background(), "file:///tmp/repo/file.go", golang.Position{Line: 1, Column: 1}); err == nil {
		t.Fatalf("expected workspace failure to surface")
	}
}

// TestResolver_ResolveDefinition_PropagatesUnexpectedErrors verifies real definition failures still bubble up.
func TestResolver_ResolveDefinition_PropagatesUnexpectedErrors(t *testing.T) {
	resolver, err := NewResolver(stubLSP{definitionErr: fmt.Errorf("boom")}, stubParser{})
	if err != nil {
		t.Fatalf("new resolver: %v", err)
	}
	_, _, err = resolver.ResolveDefinition(context.Background(), "file:///tmp/repo/file.go", golang.Position{Line: 1, Column: 1})
	if err == nil {
		t.Fatalf("expected definition error")
	}
}

// TestResolver_ResolveDefinition_Succeeds verifies resolved definitions are annotated with package metadata and parser details.
func TestResolver_ResolveDefinition_Succeeds(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "file.go")
	if err := os.WriteFile(path, []byte("package demo\n"), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
	fileURI := "file://" + path
	resolver, err := NewResolver(stubLSP{
		definition:  golang.Definition{URI: fileURI, Position: golang.Position{Line: 1, Column: 5}},
		packageInfo: golang.PackageInfo{ImportPath: "example.com/demo"},
	}, parserFunc(func(_ context.Context, paths []string) ([]golang.File, error) {
		if len(paths) != 1 || paths[0] != path {
			t.Fatalf("unexpected parse paths: %v", paths)
		}
		return []golang.File{{
			URI: fileURI,
			Decls: []golang.Decl{{
				Name:      "Hello",
				Doc:       "Hello doc.",
				NameRange: golang.Range{Start: golang.Position{Line: 1, Column: 5}},
			}},
		}}, nil
	}))
	if err != nil {
		t.Fatalf("new resolver: %v", err)
	}
	def, pkg, err := resolver.ResolveDefinition(context.Background(), fileURI, golang.Position{Line: 1, Column: 1})
	if err != nil {
		t.Fatalf("resolve definition: %v", err)
	}
	if pkg.ImportPath != "example.com/demo" {
		t.Fatalf("expected import path to be preserved, got %#v", pkg)
	}
	if def.PackageImportPath != "example.com/demo" {
		t.Fatalf("expected definition package path to be set, got %#v", def)
	}
}
