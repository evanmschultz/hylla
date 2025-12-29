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
	source := []byte(`package main

import "fmt"
import alias "strings"

const (
	A = 1
	B = 2
)

var X, Y int

type Thing struct{}
type Alias = string
type MyInt int

func init() {}

func Run() {}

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

	decls := declIndex(files[0].Decls)
	assertDecl(t, decls, "A", core.BlockKindConst, "")
	assertDecl(t, decls, "B", core.BlockKindConst, "")
	assertDecl(t, decls, "X", core.BlockKindVar, "")
	assertDecl(t, decls, "Y", core.BlockKindVar, "")
	assertDecl(t, decls, "Thing", core.BlockKindStruct, "")
	assertDecl(t, decls, "Alias", core.BlockKindTypeAlias, "")
	assertDecl(t, decls, "MyInt", core.BlockKindTypeAlias, "")
	assertDecl(t, decls, "init", core.BlockKindInit, "")
	assertDecl(t, decls, "Run", core.BlockKindFunc, "")
	assertDecl(t, decls, "Do", core.BlockKindMethod, "Thing")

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

// assertDecl checks a declaration's kind and receiver.
func assertDecl(t *testing.T, decls map[string]golang.Decl, name string, kind core.BlockKind, receiver string) {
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
}

// importIndex builds a lookup by import path to alias.
func importIndex(imports []golang.Import) map[string]string {
	index := make(map[string]string, len(imports))
	for _, imp := range imports {
		index[imp.Path] = imp.Alias
	}
	return index
}
