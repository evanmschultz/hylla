// Package structural provides tests for content slicing.
package structural

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/lang/go"
)

// TestContentForDecl_SlicesSpan verifies span slicing returns the expected content.
func TestContentForDecl_SlicesSpan(t *testing.T) {
	source := "package main\n\nfunc Hello() {\n\tprintln(\"hi\")\n}\n"
	file := golang.File{Source: []byte(source)}
	decl := golang.Decl{
		SpanRange: golang.Range{
			Start: golang.Position{Line: 2, Column: 0},
			End:   golang.Position{Line: 4, Column: 1},
		},
	}
	got := contentForDecl(file, decl)
	want := "func Hello() {\n\tprintln(\"hi\")\n}"
	if got != want {
		t.Fatalf("expected content %q, got %q", want, got)
	}
}
