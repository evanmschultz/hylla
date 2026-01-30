// Package structural provides tests for external doc handling.
package structural

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/lang/go"
)

// TestExternalDocKey_UsesDefinition verifies definition-based doc keys.
func TestExternalDocKey_UsesDefinition(t *testing.T) {
	selector := golang.SelectorRelation{Name: "Ignored"}
	key := externalDocKey("github.com/acme/pkg", golang.Definition{Name: "New"}, selector)
	if key != "github.com/acme/pkg/New" {
		t.Fatalf("expected doc key to use definition, got %q", key)
	}
}

// TestExternalDocKey_FallsBackToSelector verifies selector fallback keys.
func TestExternalDocKey_FallsBackToSelector(t *testing.T) {
	selector := golang.SelectorRelation{Name: "Println"}
	key := externalDocKey("fmt", golang.Definition{}, selector)
	if key != "fmt/Println" {
		t.Fatalf("expected selector fallback, got %q", key)
	}
}

// TestExternalDocKey_EmptyImport verifies empty import paths return empty keys.
func TestExternalDocKey_EmptyImport(t *testing.T) {
	selector := golang.SelectorRelation{Name: "Println"}
	key := externalDocKey("", golang.Definition{Name: "Println"}, selector)
	if key != "" {
		t.Fatalf("expected empty key, got %q", key)
	}
}
