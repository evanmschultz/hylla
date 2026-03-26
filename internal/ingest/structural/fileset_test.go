// Package structural provides tests for file-set expansion helpers.
package structural

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// TestIsUnderRoots_RejectsNestedModulePaths verifies reference expansion does not cross into sibling nested modules.
func TestIsUnderRoots_RejectsNestedModulePaths(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module example.com/root\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write root go.mod: %v", err)
	}
	rootFile := filepath.Join(repoRoot, "main.go")
	if err := os.WriteFile(rootFile, []byte("package root\n"), 0o600); err != nil {
		t.Fatalf("write root file: %v", err)
	}

	nestedRoot := filepath.Join(repoRoot, "nested")
	if err := os.MkdirAll(nestedRoot, 0o700); err != nil {
		t.Fatalf("mkdir nested root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(nestedRoot, "go.mod"), []byte("module example.com/root/nested\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	nestedFile := filepath.Join(nestedRoot, "nested.go")
	if err := os.WriteFile(nestedFile, []byte("package nested\n"), 0o600); err != nil {
		t.Fatalf("write nested file: %v", err)
	}

	roots := []string{repoRoot}
	if !isUnderRoots(rootFile, roots) {
		t.Fatalf("expected root file to remain under root module")
	}
	if isUnderRoots(nestedFile, roots) {
		t.Fatalf("expected nested module file to be excluded from root module")
	}
}

// TestExpandFileSet_SkipsNestedModuleReference verifies the actual file-set expansion path rejects LSP references into nested modules.
func TestExpandFileSet_SkipsNestedModuleReference(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	rootGoMod := []byte("module example.com/root\n\ngo 1.26.0\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), rootGoMod, 0o600); err != nil {
		t.Fatalf("write root go.mod: %v", err)
	}
	rootFile := filepath.Join(repoRoot, "main.go")
	rootSource := []byte("package root\n\nfunc Root() {}\n")
	if err := os.WriteFile(rootFile, rootSource, 0o600); err != nil {
		t.Fatalf("write root file: %v", err)
	}

	nestedRoot := filepath.Join(repoRoot, "nested")
	if err := os.MkdirAll(nestedRoot, 0o700); err != nil {
		t.Fatalf("mkdir nested root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(nestedRoot, "go.mod"), []byte("module example.com/root/nested\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	nestedFile := filepath.Join(nestedRoot, "nested.go")
	if err := os.WriteFile(nestedFile, []byte("package nested\n\nfunc Nested() {}\n"), 0o600); err != nil {
		t.Fatalf("write nested file: %v", err)
	}

	fileURI := "file://" + filepath.ToSlash(rootFile)
	nestedURI := "file://" + filepath.ToSlash(nestedFile)
	parser := &filesetTestParser{
		files: []golang.File{
			{
				URI:         fileURI,
				Path:        rootFile,
				PackageName: "root",
				Source:      rootSource,
				Decls: []golang.Decl{
					{
						Name: "Root",
						Kind: core.BlockKindFunc,
						NameRange: golang.Range{
							Start: golang.Position{Line: 99, Column: 0},
							End:   golang.Position{Line: 99, Column: 4},
						},
					},
				},
			},
		},
	}
	lsp := &filesetTestLSP{
		references: []golang.Reference{
			{
				URI: nestedURI,
				Range: golang.Range{
					Start: golang.Position{Line: 0, Column: 0},
					End:   golang.Position{Line: 0, Column: 6},
				},
			},
		},
	}
	service := &Service{parser: parser, lsp: lsp}

	files, refs, roots, _, _, err := service.expandFileSet(context.Background(), []string{rootFile}, buildTarget{})
	if err != nil {
		t.Fatalf("expandFileSet() error = %v", err)
	}
	if len(roots) != 1 || roots[0] != repoRoot {
		t.Fatalf("roots = %v, want [%s]", roots, repoRoot)
	}
	if len(files) != 1 || files[0].Path != rootFile {
		t.Fatalf("files = %+v, want only %s", files, rootFile)
	}
	if len(parser.paths) != 1 || len(parser.paths[0]) != 1 || parser.paths[0][0] != rootFile {
		t.Fatalf("parsed paths = %v, want [[%s]]", parser.paths, rootFile)
	}
	if lsp.referencesCalls != 1 {
		t.Fatalf("references calls = %d, want 1", lsp.referencesCalls)
	}
	key := declKeyFor(fileURI, parser.files[0].Decls[0])
	gotRefs, ok := refs[key]
	if !ok {
		t.Fatalf("expected refs for decl key %v", key)
	}
	if len(gotRefs) != 1 || gotRefs[0].URI != nestedURI {
		t.Fatalf("refs[%v] = %+v, want nested ref %s", key, gotRefs, nestedURI)
	}
}

// TestExpandFileSet_TracksInactiveDefaultBuildTagFiles verifies the type index still records inactive custom-tag files without excluding them from ingest parsing.
func TestExpandFileSet_TracksInactiveDefaultBuildTagFiles(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/root\n\ngo 1.26.0\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o600); err != nil {
		t.Fatalf("write root go.mod: %v", err)
	}
	rootFile := filepath.Join(repoRoot, "main.go")
	rootSource := []byte("package root\n\nfunc Root() {}\n")
	if err := os.WriteFile(rootFile, rootSource, 0o600); err != nil {
		t.Fatalf("write root file: %v", err)
	}
	inactiveFile := filepath.Join(repoRoot, "live_only_test.go")
	inactiveSource := []byte("//go:build llm_live\n// +build llm_live\n\npackage root\n\nfunc LiveOnly() {}\n")
	if err := os.WriteFile(inactiveFile, inactiveSource, 0o600); err != nil {
		t.Fatalf("write inactive file: %v", err)
	}

	fileURI := "file://" + filepath.ToSlash(rootFile)
	parser := &filesetTestParser{
		files: []golang.File{
			{
				URI:         fileURI,
				Path:        rootFile,
				PackageName: "root",
				Source:      rootSource,
			},
		},
	}
	service := &Service{parser: parser, lsp: &filesetTestLSP{}}

	files, _, _, _, index, err := service.expandFileSet(context.Background(), []string{rootFile}, buildTarget{})
	if err != nil {
		t.Fatalf("expandFileSet() error = %v", err)
	}
	if len(files) != 1 || files[0].Path != rootFile {
		t.Fatalf("files = %+v, want parser output rooted at %s", files, rootFile)
	}
	if len(parser.paths) != 1 || len(parser.paths[0]) != 2 {
		t.Fatalf("parsed paths = %v, want root and inactive file to remain parse candidates", parser.paths)
	}
	if index == nil {
		t.Fatal("expected type index")
	}
	if index.IsActivePath(inactiveFile) {
		t.Fatalf("expected inactive build-tagged file %q to stay out of the active path set", inactiveFile)
	}
}

// TestShouldSkipInactiveCustomTaggedLookup_DefaultTags verifies fallback lookups short-circuit for files gated by missing custom tags.
func TestShouldSkipInactiveCustomTaggedLookup_DefaultTags(t *testing.T) {
	t.Parallel()

	file := golang.File{
		Path:   "/tmp/repo/internal/cli/mcp_live_enrichment_test.go",
		URI:    "file:///tmp/repo/internal/cli/mcp_live_enrichment_test.go",
		Source: []byte("//go:build llm_live\n\npackage cli\n"),
	}
	index := &typeIndex{
		activePaths: map[string]struct{}{
			normalizeFilePath("/tmp/repo/internal/cli/main.go"): {},
		},
	}

	if !shouldSkipInactiveCustomTaggedLookup(file, index, buildTarget{}) {
		t.Fatal("expected missing llm_live tag to skip dead-end lookup")
	}
}

// TestShouldSkipInactiveCustomTaggedLookup_GoosGoarchOnly verifies platform-only constraints do not short-circuit fallback lookups.
func TestShouldSkipInactiveCustomTaggedLookup_GoosGoarchOnly(t *testing.T) {
	t.Parallel()

	file := golang.File{
		Path:   "/tmp/repo/main_linux_amd64.go",
		URI:    "file:///tmp/repo/main_linux_amd64.go",
		Source: []byte("//go:build linux && amd64\n\npackage main\n"),
	}
	index := &typeIndex{
		activePaths: map[string]struct{}{
			normalizeFilePath("/tmp/repo/main.go"): {},
		},
	}

	if shouldSkipInactiveCustomTaggedLookup(file, index, buildTarget{}) {
		t.Fatal("did not expect GOOS/GOARCH-only file to be skipped")
	}
}

// filesetTestParser captures parse requests for expandFileSet regression coverage.
type filesetTestParser struct {
	files    []golang.File
	paths    [][]string
	parseErr error
}

// ParseFiles returns canned parser results while recording requested paths.
func (p *filesetTestParser) ParseFiles(_ context.Context, paths []string) ([]golang.File, error) {
	p.paths = append(p.paths, append([]string(nil), paths...))
	if p.parseErr != nil {
		return nil, p.parseErr
	}
	return p.files, nil
}

// filesetTestLSP returns canned reference results for expandFileSet fallback tests.
type filesetTestLSP struct {
	references      []golang.Reference
	referencesErr   error
	referencesCalls int
}

// Definition is unused in this regression test.
func (l *filesetTestLSP) Definition(context.Context, string, golang.Position) (golang.Definition, error) {
	return golang.Definition{}, fmt.Errorf("unexpected definition call")
}

// PackageInfo is unused in this regression test.
func (l *filesetTestLSP) PackageInfo(context.Context, string) (golang.PackageInfo, error) {
	return golang.PackageInfo{}, fmt.Errorf("unexpected package info call")
}

// References returns the canned cross-module reference set.
func (l *filesetTestLSP) References(context.Context, string, golang.Position) ([]golang.Reference, error) {
	l.referencesCalls++
	if l.referencesErr != nil {
		return nil, l.referencesErr
	}
	return l.references, nil
}

// Doc is unused in this regression test.
func (l *filesetTestLSP) Doc(context.Context, string, golang.Position) (string, error) {
	return "", fmt.Errorf("unexpected doc call")
}
