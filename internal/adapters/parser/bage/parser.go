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
// and populates a ParsedFile with path and file:// URI. Preserves input order.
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
		result = append(result, ports.ParsedFile{
			Path: path,
			URI:  uri,
		})
	}

	return result, nil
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
