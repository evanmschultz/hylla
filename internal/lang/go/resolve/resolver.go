// Package resolve coordinates Go language resolution using ports.
package resolve

import (
	"context"
	"fmt"
	"strings"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Resolver coordinates parser and LSP data to resolve definitions.
type Resolver struct {
	lsp    ports.LSPPort
	parser ports.ParserPort
}

// NewResolver builds a resolver with the required ports.
func NewResolver(lsp ports.LSPPort, parser ports.ParserPort) (*Resolver, error) {
	if lsp == nil {
		return nil, fmt.Errorf("lsp port is nil")
	}
	if parser == nil {
		return nil, fmt.Errorf("parser port is nil")
	}
	return &Resolver{lsp: lsp, parser: parser}, nil
}

// ResolveDefinition resolves a definition location and enriches it with names.
func (r *Resolver) ResolveDefinition(ctx context.Context, fileURI string, pos golang.Position) (golang.Definition, golang.PackageInfo, error) {
	if r == nil {
		return golang.Definition{}, golang.PackageInfo{}, fmt.Errorf("resolver is nil")
	}
	def, err := r.lsp.Definition(ctx, fileURI, pos)
	if err != nil {
		if isInactiveFileDefinitionError(err) {
			return golang.Definition{}, golang.PackageInfo{}, nil
		}
		return golang.Definition{}, golang.PackageInfo{}, fmt.Errorf("lsp definition: %w", err)
	}
	defURI := def.URI
	if defURI == "" {
		defURI = fileURI
	}

	pkg, err := r.lsp.PackageInfo(ctx, defURI)
	if err != nil {
		if isInactiveFileDefinitionError(err) {
			return golang.Definition{}, golang.PackageInfo{}, nil
		}
		return golang.Definition{}, golang.PackageInfo{}, fmt.Errorf("lsp package info: %w", err)
	}
	def.PackageImportPath = pkg.ImportPath

	path, err := golang.PathFromURI(defURI)
	if err != nil {
		return def, pkg, err
	}
	files, err := r.parser.ParseFiles(ctx, []string{path})
	if err != nil {
		return def, pkg, fmt.Errorf("parse definition file: %w", err)
	}
	if decl, ok := golang.FindDeclAt(files, defURI, def.Position); ok {
		def.Name = decl.Name
		def.Receiver = decl.Receiver
		def.Kind = decl.Kind
		def.Doc = decl.Doc
	}
	return def, pkg, nil
}

// isInactiveFileDefinitionError reports whether an LSP definition failure came from an inactive or orphaned file.
func isInactiveFileDefinitionError(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	return strings.Contains(msg, "no package metadata for file") ||
		strings.Contains(msg, "build constraints exclude") ||
		strings.Contains(msg, "excluded by build tags")
}
