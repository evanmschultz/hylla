package bage

import (
	"context"
	"os"
	"path/filepath"
	"testing"
)

// TestParseFiles_Attack_PointerReceiverContainerType verifies that ContainerType
// is correctly set for a pointer-receiver method (*T). This is distinct from the
// value-receiver case tested in TestParseFiles_PopulatesContainerTypeForMethod
// because tree-sitter-go wraps the receiver type_identifier under a pointer_type
// node — firstTypeIdentifier must unwrap it.
func TestParseFiles_Attack_PointerReceiverContainerType(t *testing.T) {
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "ptr.go")
	content := `package main

type Widget struct{}

func (w *Widget) Render() string { return "rendered" }

func NotAMethod() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("write file: %v", err)
	}
	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles returned error: %v", err)
	}
	var foundRender bool
	for _, d := range result[0].Decls {
		if d.Name == "Render" {
			foundRender = true
			if d.ContainerType != "Widget" {
				t.Errorf("Render (pointer receiver).ContainerType = %q, want %q", d.ContainerType, "Widget")
			}
		}
	}
	if !foundRender {
		t.Errorf("did not find Render decl in %+v", result[0].Decls)
	}
}

// TestParseFiles_Attack_EmptyFileNoPanic verifies ParseFiles handles a truly empty
// file (zero bytes) without panicking and returns a well-formed ParsedFile with
// empty PackageName, no decls, and no imports.
func TestParseFiles_Attack_EmptyFileNoPanic(t *testing.T) {
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "empty.go")
	if err := os.WriteFile(goFile, []byte(""), 0o644); err != nil {
		t.Fatalf("write file: %v", err)
	}
	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles on empty file returned error: %v", err)
	}
	if len(result) != 1 {
		t.Fatalf("ParseFiles returned %d results, want 1", len(result))
	}
	if result[0].PackageName != "" {
		t.Errorf("PackageName = %q, want empty for empty file", result[0].PackageName)
	}
	if len(result[0].Decls) != 0 {
		t.Errorf("Decls = %+v, want empty for empty file", result[0].Decls)
	}
	if len(result[0].Imports) != 0 {
		t.Errorf("Imports = %+v, want empty for empty file", result[0].Imports)
	}
}
