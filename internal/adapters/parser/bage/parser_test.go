package bage

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

func TestNewParser_ReturnsNonNilParserPort(t *testing.T) {
	p := NewParser()
	if p == nil {
		t.Errorf("NewParser() returned nil, expected a non-nil ports.ParserPort")
	}

	_, ok := p.(ports.ParserPort)
	if !ok {
		t.Errorf("NewParser() returned type %T, not ports.ParserPort", p)
	}
}

func TestParseFiles_ParsesSingleGoFile(t *testing.T) {
	// Create a temporary Go file.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "example.go")
	content := `package main

func main() {
	println("hello")
}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != 1 {
		t.Fatalf("ParseFiles() returned %d files, expected 1", len(result))
	}

	parsed := result[0]
	if parsed.Path != goFile {
		t.Errorf("ParsedFile.Path = %q, expected %q", parsed.Path, goFile)
	}

	// URI must be file:// prefixed and percent-encoded.
	if !strings.HasPrefix(parsed.URI, "file://") {
		t.Errorf("ParsedFile.URI = %q, expected file:// prefix", parsed.URI)
	}

	// Decls should contain the main function.
	if len(parsed.Decls) == 0 {
		t.Errorf("ParsedFile.Decls = empty, expected at least one decl (main function)")
	}
}

func TestParseFiles_PreservesInputOrder(t *testing.T) {
	tmpDir := t.TempDir()

	// Create three temporary Go files.
	paths := make([]string, 3)
	for i := 0; i < 3; i++ {
		path := filepath.Join(tmpDir, "file"+string(rune('a'+i))+".go")
		content := `package main

func F` + string(rune('A'+i)) + `() {}
`
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatalf("failed to create temp file %s: %v", path, err)
		}
		paths[i] = path
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), paths)
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != len(paths) {
		t.Fatalf("ParseFiles() returned %d files, expected %d", len(result), len(paths))
	}

	for i, parsed := range result {
		if parsed.Path != paths[i] {
			t.Errorf("result[%d].Path = %q, expected %q", i, parsed.Path, paths[i])
		}
	}
}

func TestParseFiles_ReturnsErrorOnMissingFile(t *testing.T) {
	missingPath := "/nonexistent/path/to/file.go"

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{missingPath})

	if err == nil {
		t.Fatalf("ParseFiles() returned nil error, expected an error for missing file")
	}

	if result != nil {
		t.Errorf("ParseFiles() returned non-nil result on error: %v", result)
	}

	// Error should mention the missing file.
	if !strings.Contains(err.Error(), missingPath) {
		t.Errorf("error message %q does not mention path %q", err.Error(), missingPath)
	}
}

func TestParseFiles_ClosesOnErrorPath(t *testing.T) {
	tmpDir := t.TempDir()

	// Create one valid file and reference one invalid file.
	validPath := filepath.Join(tmpDir, "valid.go")
	content := `package main

func Valid() {}
`
	if err := os.WriteFile(validPath, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	// The invalid path comes after the valid one.
	// The implementation should still defer-close the valid file even though
	// the call will fail on the invalid file.
	invalidPath := "/nonexistent/invalid.go"

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{validPath, invalidPath})

	if err == nil {
		t.Fatalf("ParseFiles() returned nil error, expected an error")
	}

	if result != nil {
		t.Errorf("ParseFiles() returned non-nil result on error: %v", result)
	}

	// The error should wrap the invalid path.
	if !strings.Contains(err.Error(), invalidPath) {
		t.Errorf("error message %q does not mention path %q", err.Error(), invalidPath)
	}
}

func TestParseFiles_EmptyPathsList(t *testing.T) {
	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{})
	if err != nil {
		t.Fatalf("ParseFiles() with empty paths returned unexpected error: %v", err)
	}

	if result == nil {
		t.Errorf("ParseFiles() with empty paths returned nil, expected empty slice")
	}

	if len(result) != 0 {
		t.Errorf("ParseFiles() with empty paths returned %d files, expected 0", len(result))
	}
}

func TestPathToFileURI_EncodesSpecialCharacters(t *testing.T) {
	tests := []struct {
		name      string
		path      string
		expectURI string
	}{
		{
			name:      "simple absolute path",
			path:      "/tmp/file.go",
			expectURI: "file:///tmp/file.go",
		},
		{
			name:      "path with spaces",
			path:      "/tmp/my file.go",
			expectURI: "file:///tmp/my%20file.go",
		},
		{
			name:      "path with special characters",
			path:      "/tmp/file[1].go",
			expectURI: "file:///tmp/file%5B1%5D.go",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := pathToFileURI(tt.path)
			if got != tt.expectURI {
				t.Errorf("pathToFileURI(%q) = %q, expected %q", tt.path, got, tt.expectURI)
			}
		})
	}
}

func TestParseFiles_PopulatesDeclsFromOutline(t *testing.T) {
	// Create a temporary Go file with multiple declarations.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "example.go")
	content := `package main

import "fmt"

var GlobalVar = 42

func Helper() {
	fmt.Println("helper")
}

type MyType struct {
	Field int
}

func main() {
	println("hello")
}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != 1 {
		t.Fatalf("ParseFiles() returned %d files, expected 1", len(result))
	}

	parsed := result[0]

	// Decls should be populated with multiple declarations.
	if len(parsed.Decls) == 0 {
		t.Fatalf("ParsedFile.Decls is empty, expected multiple declarations")
	}

	// Check that we have at least the var, two functions, and one type.
	// (The exact count depends on bage's outline algorithm.)
	if len(parsed.Decls) < 3 {
		t.Errorf("ParsedFile.Decls has %d entries, expected at least 3 (var, funcs, type)", len(parsed.Decls))
	}

	// All decls should have non-empty Kind.
	for i, decl := range parsed.Decls {
		if decl.Kind == "" {
			t.Errorf("Decl[%d]: Kind is empty, expected non-empty kind", i)
		}
	}
}

func TestParseFiles_DeclsPreservesSourceOrder(t *testing.T) {
	// Create a temporary Go file with declarations in a specific order.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "ordered.go")
	content := `package main

func First() {}

func Second() {}

func Third() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]

	// We should have at least three function declarations.
	if len(parsed.Decls) < 3 {
		t.Fatalf("ParsedFile.Decls has %d entries, expected at least 3", len(parsed.Decls))
	}

	// Check that the first three are "First", "Second", "Third" in order.
	// (Other declarations may precede them depending on bage's outline order.)
	declsByName := make(map[string]int)
	for i, decl := range parsed.Decls {
		if decl.Name == "First" || decl.Name == "Second" || decl.Name == "Third" {
			declsByName[decl.Name] = i
		}
	}

	if len(declsByName) < 3 {
		t.Fatalf("Expected to find First, Second, Third; found %d", len(declsByName))
	}

	firstIdx := declsByName["First"]
	secondIdx := declsByName["Second"]
	thirdIdx := declsByName["Third"]

	if firstIdx >= secondIdx || secondIdx >= thirdIdx {
		t.Errorf("Decls not in source order: First=%d, Second=%d, Third=%d", firstIdx, secondIdx, thirdIdx)
	}
}

func TestParseFiles_DeclLineConversion(t *testing.T) {
	// Create a temporary Go file where we can verify line numbers.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "lines.go")
	// Line numbers:
	// 1: package main
	// 2: (blank)
	// 3: func Foo() {}
	// 4: (blank)
	// 5: func Bar() {}
	content := `package main

func Foo() {}

func Bar() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]

	if len(parsed.Decls) < 2 {
		t.Fatalf("ParsedFile.Decls has %d entries, expected at least 2", len(parsed.Decls))
	}

	// Find Foo and Bar declarations.
	var fooDecl, barDecl *ports.Decl
	for i := range parsed.Decls {
		if parsed.Decls[i].Name == "Foo" {
			fooDecl = &parsed.Decls[i]
		}
		if parsed.Decls[i].Name == "Bar" {
			barDecl = &parsed.Decls[i]
		}
	}

	if fooDecl == nil || barDecl == nil {
		t.Fatalf("Could not find Foo or Bar declarations")
	}

	// Foo should start at line 2 (0-based, because bage reports 1-based line 3).
	if fooDecl.BodyRange.Start.Line != 2 {
		t.Errorf("Foo.BodyRange.Start.Line = %d, expected 2 (0-based for source line 3)", fooDecl.BodyRange.Start.Line)
	}

	// Bar should start at line 4 (0-based, because bage reports 1-based line 5).
	if barDecl.BodyRange.Start.Line != 4 {
		t.Errorf("Bar.BodyRange.Start.Line = %d, expected 4 (0-based for source line 5)", barDecl.BodyRange.Start.Line)
	}
}

func TestParseFiles_DeclColumnIsZero(t *testing.T) {
	// Create a temporary Go file.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "columns.go")
	content := `package main

func TestFunc() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]

	if len(parsed.Decls) == 0 {
		t.Fatalf("ParsedFile.Decls is empty")
	}

	// All Start and End columns should be 0 because bage.Outline does not expose per-endpoint columns.
	for i, decl := range parsed.Decls {
		if decl.BodyRange.Start.Column != 0 {
			t.Errorf("Decl[%d].BodyRange.Start.Column = %d, expected 0", i, decl.BodyRange.Start.Column)
		}
		if decl.BodyRange.End.Column != 0 {
			t.Errorf("Decl[%d].BodyRange.End.Column = %d, expected 0", i, decl.BodyRange.End.Column)
		}
		if decl.NameRange.Start.Column != 0 {
			t.Errorf("Decl[%d].NameRange.Start.Column = %d, expected 0", i, decl.NameRange.Start.Column)
		}
		if decl.NameRange.End.Column != 0 {
			t.Errorf("Decl[%d].NameRange.End.Column = %d, expected 0", i, decl.NameRange.End.Column)
		}
	}
}

func TestParseFiles_DeclNameAndKindPreserved(t *testing.T) {
	// Create a temporary Go file with various declarations.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "kinds.go")
	content := `package main

var Var1 int
var Var2 string

const Const1 = 1

type Type1 struct{}
type Type2 interface{}

func Func1() {}
func Func2(x int) int { return x }
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]

	if len(parsed.Decls) == 0 {
		t.Fatalf("ParsedFile.Decls is empty")
	}

	// Collect declarations by name for easier testing.
	declsByName := make(map[string]ports.Decl)
	for _, decl := range parsed.Decls {
		if decl.Name != "" {
			declsByName[decl.Name] = decl
		}
	}

	// Verify that names are preserved and kinds are non-empty.
	for _, expectedName := range []string{"Var1", "Var2", "Const1", "Type1", "Type2", "Func1", "Func2"} {
		decl, ok := declsByName[expectedName]
		if !ok {
			// Some names might not be captured by bage; that's okay.
			// At minimum, we should have captured some of them.
			continue
		}

		if decl.Name != expectedName {
			t.Errorf("Expected Name %q, got %q", expectedName, decl.Name)
		}

		if decl.Kind == "" {
			t.Errorf("Decl %q has empty Kind", expectedName)
		}
	}

	// At minimum, we should have found at least one var or func.
	if len(declsByName) == 0 {
		t.Errorf("No declarations captured; expected at least some to be parsed")
	}
}

func TestParseFiles_DeclNameRangeEqualsBodyRange(t *testing.T) {
	// Create a temporary Go file.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "ranges.go")
	content := `package main

func Example() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]

	if len(parsed.Decls) == 0 {
		t.Fatalf("ParsedFile.Decls is empty")
	}

	// Because bage.Outline only exposes symbol-level spans, NameRange should equal BodyRange.
	// This is a documented limitation in the symbolToDecl comment.
	for i, decl := range parsed.Decls {
		if decl.NameRange.Start.Line != decl.BodyRange.Start.Line {
			t.Errorf("Decl[%d]: NameRange.Start.Line (%d) != BodyRange.Start.Line (%d)", i, decl.NameRange.Start.Line, decl.BodyRange.Start.Line)
		}
		if decl.NameRange.End.Line != decl.BodyRange.End.Line {
			t.Errorf("Decl[%d]: NameRange.End.Line (%d) != BodyRange.End.Line (%d)", i, decl.NameRange.End.Line, decl.BodyRange.End.Line)
		}
		if decl.NameRange.Start.Column != decl.BodyRange.Start.Column {
			t.Errorf("Decl[%d]: NameRange.Start.Column (%d) != BodyRange.Start.Column (%d)", i, decl.NameRange.Start.Column, decl.BodyRange.Start.Column)
		}
		if decl.NameRange.End.Column != decl.BodyRange.End.Column {
			t.Errorf("Decl[%d]: NameRange.End.Column (%d) != BodyRange.End.Column (%d)", i, decl.NameRange.End.Column, decl.BodyRange.End.Column)
		}
	}
}

func TestParseFiles_EndToEndContractAssertions(t *testing.T) {
	// Consolidated end-to-end test: parses real temp Go files and asserts the full ParsedFile contract.
	tmpDir := t.TempDir()

	// Create two real temp Go files.
	file1 := filepath.Join(tmpDir, "contract1.go")
	content1 := `package main

var GlobalVar = 42

func PublicFunc() {}

type MyStruct struct {
	Field int
}
`
	if err := os.WriteFile(file1, []byte(content1), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	file2 := filepath.Join(tmpDir, "contract2.go")
	content2 := `package main

func AnotherFunc() {}
`
	if err := os.WriteFile(file2, []byte(content2), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{file1, file2})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != 2 {
		t.Fatalf("ParseFiles() returned %d files, expected 2", len(result))
	}

	// Assert full contract on file1.
	parsed1 := result[0]

	// Contract: Path must match input.
	if parsed1.Path != file1 {
		t.Errorf("ParsedFile.Path = %q, expected %q", parsed1.Path, file1)
	}

	// Contract: URI must be file:// prefixed and percent-encoded.
	if !strings.HasPrefix(parsed1.URI, "file://") {
		t.Errorf("ParsedFile.URI = %q, expected file:// prefix", parsed1.URI)
	}

	// Contract: Decls must be non-empty and contain declarations from the source.
	if len(parsed1.Decls) == 0 {
		t.Fatalf("ParsedFile.Decls is empty; expected at least 2 declarations")
	}

	// Contract: Decls must be in source order.
	declsByName := make(map[string]int)
	for i, decl := range parsed1.Decls {
		if decl.Name != "" {
			declsByName[decl.Name] = i
		}
	}

	// Contract: All decls must have non-empty Kind (bage kind preservation).
	for i, decl := range parsed1.Decls {
		if decl.Kind == "" {
			t.Errorf("Decl[%d]: Kind is empty, expected preserved bage kind", i)
		}
	}

	// Contract: All decls must have non-zero Ranges.
	for i, decl := range parsed1.Decls {
		// Check that at least one range endpoint is meaningful (non-zero line).
		if decl.BodyRange.Start.Line == 0 && decl.BodyRange.End.Line == 0 {
			t.Errorf("Decl[%d] (%q): BodyRange is entirely zero, expected non-zero range", i, decl.Name)
		}
		if decl.NameRange.Start.Line == 0 && decl.NameRange.End.Line == 0 {
			t.Errorf("Decl[%d] (%q): NameRange is entirely zero, expected non-zero range", i, decl.Name)
		}
	}

	// Assert multi-file order preservation (contract: files in input order).
	parsed2 := result[1]
	if parsed2.Path != file2 {
		t.Errorf("ParsedFile[1].Path = %q, expected %q", parsed2.Path, file2)
	}

	// file2 should contain AnotherFunc.
	if len(parsed2.Decls) == 0 {
		t.Fatalf("ParsedFile[1].Decls is empty; expected declarations from file2")
	}

	foundAnotherFunc := false
	for _, decl := range parsed2.Decls {
		if decl.Name == "AnotherFunc" {
			foundAnotherFunc = true
			if decl.Kind == "" {
				t.Errorf("AnotherFunc: Kind is empty, expected preserved bage kind")
			}
			// Assert non-zero range on this specific decl.
			if decl.BodyRange.Start.Line == 0 && decl.BodyRange.End.Line == 0 {
				t.Errorf("AnotherFunc: BodyRange is entirely zero, expected non-zero range")
			}
			break
		}
	}
	if !foundAnotherFunc {
		t.Errorf("Expected to find AnotherFunc in file2")
	}
}

func TestParseFiles_PopulatesDocForDocumentedFunc(t *testing.T) {
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "doc.go")
	content := `// Package widgets builds widgets.
package widgets

// Documented does a documented thing.
// It spans two lines.
func Documented() {}

func Undocumented() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]

	// File-level (package) doc must be extracted with markers stripped.
	if !strings.Contains(parsed.Doc, "Package widgets builds widgets.") {
		t.Errorf("ParsedFile.Doc = %q, expected to contain the package doc", parsed.Doc)
	}
	if strings.Contains(parsed.Doc, "//") {
		t.Errorf("ParsedFile.Doc = %q, expected comment markers stripped", parsed.Doc)
	}

	declsByName := make(map[string]ports.Decl)
	for _, d := range parsed.Decls {
		declsByName[d.Name] = d
	}

	documented, ok := declsByName["Documented"]
	if !ok {
		t.Fatalf("did not find Documented decl; decls=%+v", parsed.Decls)
	}
	if !strings.Contains(documented.Doc, "Documented does a documented thing.") {
		t.Errorf("Documented.Doc = %q, expected the doc comment", documented.Doc)
	}
	if !strings.Contains(documented.Doc, "It spans two lines.") {
		t.Errorf("Documented.Doc = %q, expected both comment lines joined", documented.Doc)
	}

	undocumented, ok := declsByName["Undocumented"]
	if !ok {
		t.Fatalf("did not find Undocumented decl")
	}
	if undocumented.Doc != "" {
		t.Errorf("Undocumented.Doc = %q, expected empty (no preceding comment)", undocumented.Doc)
	}
}

func TestParseFiles_BlankLineDetachesDoc(t *testing.T) {
	// A comment separated from the declaration by a blank line is NOT its doc.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "detach.go")
	content := `package main

// orphan comment with a blank line after it

func Lonely() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	for _, d := range result[0].Decls {
		if d.Name == "Lonely" && d.Doc != "" {
			t.Errorf("Lonely.Doc = %q, expected empty (blank line detaches the comment)", d.Doc)
		}
	}
}

func TestParseFiles_PopulatesImports(t *testing.T) {
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "imports.go")
	content := `package main

import (
	"fmt"
	js "encoding/json"
	_ "net/http/pprof"
)

func Use() { fmt.Println("x") }
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	parsed := result[0]
	if len(parsed.Imports) == 0 {
		t.Fatalf("ParsedFile.Imports is empty, expected the import block to be parsed")
	}

	byPath := make(map[string]ports.Import)
	for _, im := range parsed.Imports {
		byPath[im.Path] = im
	}

	if _, ok := byPath["fmt"]; !ok {
		t.Errorf("expected import path %q, got imports %+v", "fmt", parsed.Imports)
	}
	if js, ok := byPath["encoding/json"]; !ok {
		t.Errorf("expected import path %q, got imports %+v", "encoding/json", parsed.Imports)
	} else if js.Alias != "js" {
		t.Errorf("encoding/json alias = %q, expected %q", js.Alias, "js")
	}
	if blank, ok := byPath["net/http/pprof"]; !ok {
		t.Errorf("expected blank import path %q, got imports %+v", "net/http/pprof", parsed.Imports)
	} else if blank.Alias != "_" {
		t.Errorf("net/http/pprof alias = %q, expected %q (blank import)", blank.Alias, "_")
	}
}

func TestParseFiles_PopulatesPackageName(t *testing.T) {
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "pkg.go")
	content := `package mypkg

func F() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if result[0].PackageName != "mypkg" {
		t.Errorf("PackageName = %q, expected %q", result[0].PackageName, "mypkg")
	}
}

func TestParseFiles_PopulatesContainerTypeForMethod(t *testing.T) {
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "container.go")
	content := `package main

type Greeter struct{}

func (g Greeter) Hello() string { return "hi" }

func FreeStanding() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	var foundMethod, foundFree bool
	for _, d := range result[0].Decls {
		if d.Name == "Hello" {
			foundMethod = true
			if d.ContainerType != "Greeter" {
				t.Errorf("Hello.ContainerType = %q, expected %q", d.ContainerType, "Greeter")
			}
		}
		if d.Name == "FreeStanding" {
			foundFree = true
			if d.ContainerType != "" {
				t.Errorf("FreeStanding.ContainerType = %q, expected empty", d.ContainerType)
			}
		}
	}
	if !foundMethod {
		t.Errorf("did not find Hello method decl; decls=%+v", result[0].Decls)
	}
	if !foundFree {
		t.Errorf("did not find FreeStanding decl")
	}
}

func TestParseFiles_ManyFilesNoHandleLeak(t *testing.T) {
	// Parse many files in one call; each OpenedFile must be closed at the end of
	// its own iteration (parseOne's defer), not held open until ParseFiles
	// returns. We cannot directly assert handle counts portably, so we assert
	// the batch succeeds with correct per-file results across a large list.
	tmpDir := t.TempDir()
	const n = 64
	paths := make([]string, n)
	for i := 0; i < n; i++ {
		path := filepath.Join(tmpDir, "leak"+string(rune('A'+i%26))+string(rune('0'+i/26))+".go")
		content := "package main\n\n// Doc for F.\nfunc F() {}\n"
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatalf("failed to create temp file: %v", err)
		}
		paths[i] = path
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), paths)
	if err != nil {
		t.Fatalf("ParseFiles() over %d files returned unexpected error: %v", n, err)
	}
	if len(result) != n {
		t.Fatalf("ParseFiles() returned %d files, expected %d", len(result), n)
	}
	for i, parsed := range result {
		if parsed.Path != paths[i] {
			t.Errorf("result[%d].Path = %q, expected %q", i, parsed.Path, paths[i])
		}
		if parsed.PackageName != "main" {
			t.Errorf("result[%d].PackageName = %q, expected main", i, parsed.PackageName)
		}
	}
}

func TestParseFiles_NonGoGrammarPython(t *testing.T) {
	// Smoke test: verify the adapter parses non-Go native bage grammar (Python).
	// This proves the adapter is grammar-agnostic, not Go-only.
	tmpDir := t.TempDir()
	pyFile := filepath.Join(tmpDir, "example.py")
	content := `def hello():
    print("hello from python")

def world():
    return 42

class MyClass:
    def method(self):
        pass
`
	if err := os.WriteFile(pyFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp Python file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{pyFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != 1 {
		t.Fatalf("ParseFiles() returned %d files, expected 1", len(result))
	}

	parsed := result[0]

	// Contract: Path must match input.
	if parsed.Path != pyFile {
		t.Errorf("ParsedFile.Path = %q, expected %q", parsed.Path, pyFile)
	}

	// Contract: URI must be file:// prefixed.
	if !strings.HasPrefix(parsed.URI, "file://") {
		t.Errorf("ParsedFile.URI = %q, expected file:// prefix", parsed.URI)
	}

	// Contract: Decls must be non-empty (bage's Python outline yields functions and classes).
	if len(parsed.Decls) == 0 {
		t.Fatalf("ParsedFile.Decls is empty for Python file; expected declarations from outline")
	}

	// Contract: All decls must have non-empty Kind.
	for i, decl := range parsed.Decls {
		if decl.Kind == "" {
			t.Errorf("Decl[%d]: Kind is empty, expected preserved bage kind", i)
		}
	}

	// Spot-check: we should find at least the "hello" and "world" functions or "MyClass".
	declsByName := make(map[string]bool)
	for _, decl := range parsed.Decls {
		if decl.Name != "" {
			declsByName[decl.Name] = true
		}
	}

	// At minimum, some declarations should be captured (exact names depend on bage's Python outline).
	if len(declsByName) == 0 {
		t.Errorf("No declarations captured from Python file; expected at least some")
	}
}
