package golang

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestRelationForUsage verifies AST-based dependency relation classification.
func TestRelationForUsage(t *testing.T) {
	tests := []struct {
		name       string
		source     string
		targetKind core.BlockKind
		want       core.DependencyRelation
	}{
		{
			name: "calls function",
			source: `package main
func g() {}
func f() { /*caret*/g() }
`,
			targetKind: core.BlockKindFunc,
			want:       core.RelationCalls,
		},
		{
			name: "converts type",
			source: `package main
type T int
func f() { _ = /*caret*/T(1) }
`,
			targetKind: core.BlockKindTypeAlias,
			want:       core.RelationConverts,
		},
		{
			name: "uses type in field",
			source: `package main
type T struct{}
type S struct { F /*caret*/T }
`,
			targetKind: core.BlockKindStruct,
			want:       core.RelationUsesType,
		},
		{
			name: "embeds type",
			source: `package main
type T struct{}
type S struct { /*caret*/T }
`,
			targetKind: core.BlockKindStruct,
			want:       core.RelationEmbeds,
		},
		{
			name: "asserts type",
			source: `package main
type T interface{}
func f(x any) { _ = x.(/*caret*/T) }
`,
			targetKind: core.BlockKindInterface,
			want:       core.RelationAsserts,
		},
		{
			name: "implements interface assertion",
			source: `package main
type I interface{ M() }
type T struct{}
func (T) M() {}
var _ /*caret*/I = (*T)(nil)
`,
			targetKind: core.BlockKindInterface,
			want:       core.RelationImplements,
		},
		{
			name: "writes variable",
			source: `package main
var x int
func f() { /*caret*/x = 1 }
`,
			targetKind: core.BlockKindVar,
			want:       core.RelationWrites,
		},
		{
			name: "reads variable",
			source: `package main
var x int
func f() { _ = /*caret*/x }
`,
			targetKind: core.BlockKindVar,
			want:       core.RelationReads,
		},
		{
			name: "calls method selector",
			source: `package main
type T struct{}
func (t T) Do() {}
func f() { var t T; t./*caret*/Do() }
`,
			targetKind: core.BlockKindMethod,
			want:       core.RelationCalls,
		},
		{
			name: "calls panic",
			source: `package main
func f() { /*caret*/panic("boom") }
`,
			targetKind: core.BlockKindFunc,
			want:       core.RelationPanics,
		},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			clean, pos := positionFromMarker(t, test.source)
			astFile, err := ParseAST("test.go", clean)
			if err != nil {
				t.Fatalf("parse ast: %v", err)
			}
			got, ok := RelationForUsage(astFile, pos, test.targetKind)
			if !ok {
				t.Fatalf("expected relation for usage")
			}
			if got != test.want {
				t.Fatalf("expected %q, got %q", test.want, got)
			}
		})
	}
}

// TestRelationForUsage_NoIdent verifies missing identifiers return no relation.
func TestRelationForUsage_NoIdent(t *testing.T) {
	source := []byte("package main\nfunc f() {}\n")
	astFile, err := ParseAST("test.go", source)
	if err != nil {
		t.Fatalf("parse ast: %v", err)
	}
	rel, ok := RelationForUsage(astFile, Position{Line: 0, Column: 0}, core.BlockKindFunc)
	if ok || rel != "" {
		t.Fatalf("expected no relation, got %q", rel)
	}
}

// TestSelectorRelations verifies relation extraction for selector expressions.
func TestSelectorRelations(t *testing.T) {
	source := `package main

import (
	"fmt"
	tp "github.com/acme/pkg"
)

func run() {
	fmt.Println("hello")
	_ = tp.Type{}
	_ = tp.Value
}
`
	astFile, err := ParseAST("test.go", []byte(source))
	if err != nil {
		t.Fatalf("parse ast: %v", err)
	}
	relations := SelectorRelations(astFile)
	got := make(map[core.DependencyRelation]int)
	for _, rel := range relations {
		if strings.TrimSpace(rel.Name) == "" {
			t.Fatalf("expected selector name")
		}
		got[rel.Relation]++
	}
	assertRelationCount(t, got, core.RelationCalls)
	assertRelationCount(t, got, core.RelationUsesType)
	assertRelationCount(t, got, core.RelationReads)
}

// assertRelationCount verifies that a relation appears at least once.
func assertRelationCount(t *testing.T, got map[core.DependencyRelation]int, relation core.DependencyRelation) {
	t.Helper()
	if got[relation] == 0 {
		t.Fatalf("expected relation %q", relation)
	}
}

// positionFromMarker locates a marker and returns clean source with its position.
func positionFromMarker(t *testing.T, source string) ([]byte, Position) {
	t.Helper()

	const marker = "/*caret*/"
	idx := strings.Index(source, marker)
	if idx == -1 {
		t.Fatalf("marker %q not found", marker)
	}

	prefix := source[:idx]
	line := strings.Count(prefix, "\n")
	lastNewline := strings.LastIndex(prefix, "\n")
	column := len(prefix)
	if lastNewline >= 0 {
		column = len(prefix) - lastNewline - 1
	}

	clean := strings.Replace(source, marker, "", 1)
	return []byte(clean), Position{Line: line, Column: column}
}
