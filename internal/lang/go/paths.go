// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"fmt"
	"net/url"
	"path/filepath"
)

// PathFromURI converts a file:// URI to a filesystem path.
func PathFromURI(uri string) (string, error) {
	if uri == "" {
		return "", fmt.Errorf("uri is empty")
	}
	parsed, err := url.Parse(uri)
	if err != nil {
		return "", fmt.Errorf("parse uri: %w", err)
	}
	if parsed.Scheme != "file" {
		return "", fmt.Errorf("unsupported uri scheme: %s", parsed.Scheme)
	}
	return filepath.FromSlash(parsed.Path), nil
}
