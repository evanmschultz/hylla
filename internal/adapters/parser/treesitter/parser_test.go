package treesitter

import (
	"context"
	"os"
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// TestParser_ParseFiles_Smoke verifies the parser can extract a package clause.
func TestParser_ParseFiles_Smoke(t *testing.T) {
	parser := New()

	dir := t.TempDir()
	path := filepath.Join(dir, "main.go")
	source := []byte(`// Package main does things.
// It spans multiple lines.
package main

import "fmt"
import alias "strings"

// Const group docs.
const (
	// A doc.
	A = 1
	B = 2
)

// Vars docs.
var X, Y int

// Thing doc.
type Thing struct{}
// Alias doc.
type Alias = string
// MyInt doc.
type MyInt int

// init doc.
func init() {}

// Run doc.
func Run() {}

// Do doc.
func (t *Thing) Do() {}

func main() {
	fmt.Println(alias.ToUpper("hi"))
}
`)
	if err := os.WriteFile(path, source, 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}

	files, err := parser.ParseFiles(context.Background(), []string{path})
	if err != nil {
		t.Fatalf("parse files: %v", err)
	}
	if len(files) != 1 {
		t.Fatalf("expected 1 file, got %d", len(files))
	}
	if files[0].PackageName != "main" {
		t.Fatalf("expected package name main, got %q", files[0].PackageName)
	}
	if files[0].DocComment != "Package main does things.\nIt spans multiple lines." {
		t.Fatalf("expected package doc comment, got %q", files[0].DocComment)
	}

	decls := declIndex(files[0].Decls)
	assertDecl(t, decls, "A", core.BlockKindConst, "", "A doc.")
	assertDecl(t, decls, "B", core.BlockKindConst, "", "Const group docs.")
	assertDecl(t, decls, "X", core.BlockKindVar, "", "Vars docs.")
	assertDecl(t, decls, "Y", core.BlockKindVar, "", "Vars docs.")
	assertDecl(t, decls, "Thing", core.BlockKindStruct, "", "Thing doc.")
	assertDecl(t, decls, "Alias", core.BlockKindTypeAlias, "", "Alias doc.")
	assertDecl(t, decls, "MyInt", core.BlockKindTypeAlias, "", "MyInt doc.")
	assertDecl(t, decls, "init", core.BlockKindInit, "", "init doc.")
	assertDecl(t, decls, "Run", core.BlockKindFunc, "", "Run doc.")
	assertDecl(t, decls, "Do", core.BlockKindMethod, "Thing", "Do doc.")

	imports := importIndex(files[0].Imports)
	if imports["fmt"] != "" {
		t.Fatalf("expected fmt alias to be empty, got %q", imports["fmt"])
	}
	if imports["strings"] != "alias" {
		t.Fatalf("expected strings alias to be alias, got %q", imports["strings"])
	}
}

// declIndex builds a lookup by declaration name.
func declIndex(decls []golang.Decl) map[string]golang.Decl {
	index := make(map[string]golang.Decl, len(decls))
	for _, decl := range decls {
		index[decl.Name] = decl
	}
	return index
}

// assertDecl checks a declaration's kind, receiver, and doc comment.
func assertDecl(t *testing.T, decls map[string]golang.Decl, name string, kind core.BlockKind, receiver string, doc string) {
	t.Helper()
	decl, ok := decls[name]
	if !ok {
		t.Fatalf("expected declaration %q", name)
	}
	if decl.Kind != kind {
		t.Fatalf("expected %s kind %q, got %q", name, kind, decl.Kind)
	}
	if decl.Receiver != receiver {
		t.Fatalf("expected %s receiver %q, got %q", name, receiver, decl.Receiver)
	}
	if decl.Doc != doc {
		t.Fatalf("expected %s doc %q, got %q", name, doc, decl.Doc)
	}
}

// importIndex builds a lookup by import path to alias.
func importIndex(imports []golang.Import) map[string]string {
	index := make(map[string]string, len(imports))
	for _, imp := range imports {
		index[imp.Path] = imp.Alias
	}
	return index
}
