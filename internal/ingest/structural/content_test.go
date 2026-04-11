// Package structural provides tests for content slicing.
package structural

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/lang/go"
)

// TestContentForDecl verifies stored declaration content preserves the full Go declaration form.
func TestContentForDecl(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name   string
		source string
		decl   golang.Decl
		want   string
	}{
		{
			name:   "func span stays unchanged",
			source: "package main\n\nfunc Hello() {\n\tprintln(\"hi\")\n}\n",
			decl: golang.Decl{
				Kind: core.BlockKindFunc,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 2, Column: 0},
					End:   golang.Position{Line: 4, Column: 1},
				},
			},
			want: "func Hello() {\n\tprintln(\"hi\")\n}",
		},
		{
			name:   "struct prepends type keyword",
			source: "package main\n\ntype Thing struct{}\n",
			decl: golang.Decl{
				Kind: core.BlockKindStruct,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 2, Column: 5},
					End:   golang.Position{Line: 2, Column: 19},
				},
			},
			want: "type Thing struct{}",
		},
		{
			name:   "interface prepends type keyword",
			source: "package main\n\ntype Doer interface{ Do() }\n",
			decl: golang.Decl{
				Kind: core.BlockKindInterface,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 2, Column: 5},
					End:   golang.Position{Line: 2, Column: 27},
				},
			},
			want: "type Doer interface{ Do() }",
		},
		{
			name:   "type alias prepends type keyword",
			source: "package main\n\ntype Alias = string\n",
			decl: golang.Decl{
				Kind: core.BlockKindTypeAlias,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 2, Column: 5},
					End:   golang.Position{Line: 2, Column: 19},
				},
			},
			want: "type Alias = string",
		},
		{
			name:   "const prepends const keyword",
			source: "package main\n\nconst answer = 42\n",
			decl: golang.Decl{
				Kind: core.BlockKindConst,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 2, Column: 6},
					End:   golang.Position{Line: 2, Column: 17},
				},
			},
			want: "const answer = 42",
		},
		{
			name:   "grouped const trims indentation before prefixing",
			source: "package main\n\nconst (\n\tanswer = 42\n)\n",
			decl: golang.Decl{
				Kind: core.BlockKindConst,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 3, Column: 1},
					End:   golang.Position{Line: 3, Column: 12},
				},
			},
			want: "const answer = 42",
		},
		{
			name:   "var prepends var keyword",
			source: "package main\n\nvar client Client\n",
			decl: golang.Decl{
				Kind: core.BlockKindVar,
				SpanRange: golang.Range{
					Start: golang.Position{Line: 2, Column: 4},
					End:   golang.Position{Line: 2, Column: 17},
				},
			},
			want: "var client Client",
		},
	}

	for _, testCase := range tests {
		testCase := testCase
		t.Run(testCase.name, func(t *testing.T) {
			t.Parallel()

			file := golang.File{Source: []byte(testCase.source)}
			got := contentForDecl(file, testCase.decl)
			if got != testCase.want {
				t.Fatalf("contentForDecl() = %q, want %q", got, testCase.want)
			}
		})
	}
}
