package bage

import (
	"context"
	"fmt"
	"net/url"

	"github.com/hylla-io/bage/pkg/bage"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Parser adapts bage's parser to Hylla's ParserPort interface.
type Parser struct{}

// NewParser creates a new bage-backed ParserPort adapter.
func NewParser() ports.ParserPort {
	return &Parser{}
}

// ParseFiles implements ports.ParserPort.
// For each path, opens the file via bage.OpenFile, closes it in defer,
// and populates a ParsedFile with path and file:// URI. Populates Decls from
// bage.Outline in source order. Preserves input order.
// If any file fails to open, returns an error for the entire call.
func (p *Parser) ParseFiles(ctx context.Context, paths []string) ([]ports.ParsedFile, error) {
	result := make([]ports.ParsedFile, 0, len(paths))

	for _, path := range paths {
		of, err := bage.OpenFile(ctx, path)
		if err != nil {
			return nil, fmt.Errorf("open %s: %w", path, err)
		}
		defer of.Close()

		uri := pathToFileURI(path)

		// Populate declarations from bage.Outline.
		symbols := bage.Outline(of.Tree)
		decls := make([]ports.Decl, 0, len(symbols))
		for _, sym := range symbols {
			decl := symbolToDecl(sym)
			decls = append(decls, decl)
		}

		result = append(result, ports.ParsedFile{
			Path:  path,
			URI:   uri,
			Decls: decls,
		})
	}

	return result, nil
}

// symbolToDecl converts a bage.Symbol to a ports.Decl.
// bage.Symbol carries only flat spans (StartByte, EndByte, StartLine, EndLine)
// with no per-endpoint columns. StartLine and EndLine are 1-based;
// ports.Position.Line is 0-based, so we subtract 1 and clamp to avoid negatives
// from malformed input. Column is set to 0 for both endpoints because bage.Outline
// does not expose per-endpoint column information. NameRange and BodyRange both
// use the full symbol span; no name-only sub-span is available from bage.Outline.
// Name handles empty strings from bage deterministically (preserves empty string).
func symbolToDecl(sym bage.Symbol) ports.Decl {
	// Convert 1-based lines to 0-based, clamping to avoid negatives.
	startLine := sym.StartLine - 1
	if startLine < 0 {
		startLine = 0
	}
	endLine := sym.EndLine - 1
	if endLine < 0 {
		endLine = 0
	}

	// bage.Outline does not expose per-endpoint columns.
	// Set Column to 0 for both Start and End.
	symbolRange := ports.Range{
		Start: ports.Position{Line: startLine, Column: 0},
		End:   ports.Position{Line: endLine, Column: 0},
	}

	return ports.Decl{
		Name:      sym.Name,
		Kind:      sym.Kind,
		NameRange: symbolRange,
		BodyRange: symbolRange,
	}
}

// pathToFileURI converts a filesystem path to an RFC 3986 file:// URI.
// It uses a URL struct to properly construct the file:// scheme and encodes
// only path-unsafe characters while preserving the directory slashes.
func pathToFileURI(path string) string {
	u := &url.URL{
		Scheme: "file",
		Path:   path,
	}
	return u.String()
}

// Compile-time assertion that Parser implements ports.ParserPort.
var _ ports.ParserPort = (*Parser)(nil)
