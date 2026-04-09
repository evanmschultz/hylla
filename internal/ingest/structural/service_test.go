package structural

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"github.com/evanmschultz/hylla/internal/testutil"
)

const dgraphImage = "dgraph/standalone:v25.1.0"

// blockDepsTestLSP returns deterministic definition and package metadata for block dependency regressions.
type blockDepsTestLSP struct {
	repoDir string
}

// Definition resolves the imported package for the regression test external uses.
func (l blockDepsTestLSP) Definition(_ context.Context, fileURI string, _ golang.Position) (golang.Definition, error) {
	switch {
	case strings.HasSuffix(fileURI, "main_test.go"):
		return golang.Definition{
			URI:               l.fileURI("testing", "testing.go"),
			PackageImportPath: "testing",
			Name:              "T",
			Position:          golang.Position{Line: 1, Column: 5},
		}, nil
	default:
		return golang.Definition{
			URI:               l.fileURI("spinner", "spinner.go"),
			PackageImportPath: "github.com/charmbracelet/bubbles/spinner",
			Name:              "Model",
			Position:          golang.Position{Line: 1, Column: 5},
		}, nil
	}
}

// PackageInfo returns package metadata for the regression test modules.
func (l blockDepsTestLSP) PackageInfo(_ context.Context, fileURI string) (golang.PackageInfo, error) {
	switch {
	case strings.Contains(fileURI, "/spinner/"):
		return golang.PackageInfo{
			ImportPath: "github.com/charmbracelet/bubbles/spinner",
			Name:       "spinner",
			ModulePath: "github.com/charmbracelet/bubbles/spinner",
		}, nil
	case strings.Contains(fileURI, "/term/"):
		return golang.PackageInfo{
			ImportPath: "github.com/charmbracelet/x/term",
			Name:       "term",
			ModulePath: "github.com/charmbracelet/x/term",
		}, nil
	case strings.Contains(fileURI, "/testing/"):
		return golang.PackageInfo{
			ImportPath: "testing",
			Name:       "testing",
		}, nil
	default:
		return golang.PackageInfo{
			ImportPath: "example.com/test",
			Name:       "main",
			ModulePath: "example.com/test",
		}, nil
	}
}

// References are unused in the regression test.
func (blockDepsTestLSP) References(context.Context, string, golang.Position) ([]golang.Reference, error) {
	return nil, nil
}

// Doc is unused in the regression test.
func (blockDepsTestLSP) Doc(context.Context, string, golang.Position) (string, error) {
	return "", nil
}

// fileURI renders a file:// URI rooted at the test workspace.
func (l blockDepsTestLSP) fileURI(parts ...string) string {
	return "file://" + filepath.Join(append([]string{l.repoDir}, parts...)...)
}

// TestService_Ingest_Smoke verifies a minimal structural ingest flow.
func TestService_Ingest_Smoke(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

type Thing struct{}

func (t *Thing) Do() {}

func Run() {}
`
	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "deadbeef",
		FilePaths:       []string{sourcePath},
		DefinitionPaths: []string{sourcePath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	assertBlock(t, client, "example.com/test/Run")
	assertBlock(t, client, "example.com/test/Thing.Do")
}

// TestService_Ingest_RootMainPackageCanonicalizesPersistedIdentity verifies a repo-root package main
// file persists under the canonical module import path instead of the synthetic command-line-arguments identity.
func TestService_Ingest_RootMainPackageCanonicalizesPersistedIdentity(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `//go:build mage

package main

func Build() {}
`
	sourcePath := filepath.Join(repoDir, "magefile.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write magefile.go: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-root-main",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "cafebabe",
		FilePaths:       []string{sourcePath},
		DefinitionPaths: []string{sourcePath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	query := `{
		packages(func: type(code.Package)) {
			id
			parent_id
		}
		projects(func: eq(id, "project:example.com/test")) @filter(type(code.Project)) {
			id
			summary_child_context_ids
			code.contains { id }
		}
	}`
	raw, err := client.Query(ctx, query)
	if err != nil {
		t.Fatalf("query canonical root package: %v", err)
	}
	var result struct {
		Packages []struct {
			ID       string `json:"id"`
			ParentID string `json:"parent_id"`
		} `json:"packages"`
		Projects []struct {
			ID                     string   `json:"id"`
			SummaryChildContextIDs []string `json:"summary_child_context_ids"`
			Contains               []struct {
				ID string `json:"id"`
			} `json:"code.contains"`
		} `json:"projects"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal canonical root package query: %v", err)
	}

	foundCanonical := false
	for _, pkg := range result.Packages {
		switch pkg.ID {
		case "example.com/test":
			foundCanonical = true
			if pkg.ParentID != "project:example.com/test" {
				t.Fatalf("canonical package parent_id = %q, want project:example.com/test", pkg.ParentID)
			}
		case "command-line-arguments":
			t.Fatalf("unexpected synthetic package identity persisted: %+v", pkg)
		}
	}
	if !foundCanonical {
		t.Fatalf("expected canonical root package example.com/test, got %+v", result.Packages)
	}
	if len(result.Projects) != 1 {
		t.Fatalf("expected one project row, got %+v", result.Projects)
	}
	project := result.Projects[0]
	assertStringSet(t, project.SummaryChildContextIDs, "example.com/test")
	contained := make([]string, 0, len(project.Contains))
	for _, child := range project.Contains {
		contained = append(contained, child.ID)
	}
	assertStringSet(t, contained, "example.com/test")
}

// TestService_Ingest_PackageDocstringPrefersNonTest verifies package docstrings prefer non-test files.
func TestService_Ingest_PackageDocstringPrefersNonTest(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	pkgDir := filepath.Join(repoDir, "pkg")
	if err := os.MkdirAll(pkgDir, 0o700); err != nil {
		t.Fatalf("mkdir pkg: %v", err)
	}

	mainSource := `// Package pkg provides core functionality.
package pkg

type Thing struct{}
`
	mainPath := filepath.Join(pkgDir, "pkg.go")
	if err := os.WriteFile(mainPath, []byte(mainSource), 0o600); err != nil {
		t.Fatalf("write pkg.go: %v", err)
	}

	testSource := `// Package pkg provides tests for pkg.
package pkg

import "testing"

func TestThing(t *testing.T) {}
`
	testPath := filepath.Join(pkgDir, "pkg_test.go")
	if err := os.WriteFile(testPath, []byte(testSource), 0o600); err != nil {
		t.Fatalf("write pkg_test.go: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "deadbeef",
		FilePaths:       []string{mainPath, testPath},
		DefinitionPaths: []string{mainPath, testPath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	pkg := fetchPackage(t, client, "example.com/test/pkg")
	if pkg.Docstring != "Package pkg provides core functionality." {
		t.Fatalf("expected non-test docstring, got %q", pkg.Docstring)
	}
	if pkg.IsTest {
		t.Fatalf("expected package is_test to be false")
	}
}

// TestProjectDocstring_UsesMatchingRootIdentity verifies matching root package comments still seed supporting project docstrings.
func TestProjectDocstring_UsesMatchingRootIdentity(t *testing.T) {
	t.Parallel()

	info := golang.PackageInfo{
		Name:       "tillsyn",
		ImportPath: "github.com/evanmschultz/tillsyn",
		ModulePath: "github.com/evanmschultz/tillsyn",
	}
	got := projectDocstring(info, "github.com/evanmschultz/tillsyn", "Package tillsyn describes the product.")
	if got != "Package tillsyn describes the product." {
		t.Fatalf("projectDocstring() = %q", got)
	}
}

// TestProjectDocstring_SkipsHelperRootPackages verifies helper packages at the repo root do not define project identity.
func TestProjectDocstring_SkipsHelperRootPackages(t *testing.T) {
	t.Parallel()

	info := golang.PackageInfo{
		Name:       "tillsyndocs",
		ImportPath: "github.com/evanmschultz/tillsyn",
		ModulePath: "github.com/evanmschultz/tillsyn",
	}
	got := projectDocstring(info, "github.com/evanmschultz/tillsyn", "Package tillsyndocs embeds repo docs.")
	if got != "" {
		t.Fatalf("expected helper package docstring to be skipped, got %q", got)
	}
}

// TestProjectDocstring_UsesParentSegmentForSemanticImportVersion verifies /vN module suffixes do not break root identity matching.
func TestProjectDocstring_UsesParentSegmentForSemanticImportVersion(t *testing.T) {
	t.Parallel()

	info := golang.PackageInfo{
		Name:       "widget",
		ImportPath: "github.com/acme/widget/v2",
		ModulePath: "github.com/acme/widget/v2",
	}
	got := projectDocstring(info, "github.com/acme/widget/v2", "Package widget describes v2.")
	if got != "Package widget describes v2." {
		t.Fatalf("projectDocstring() with semantic import version = %q", got)
	}
}

// TestService_BuildBatch_MethodContainedByReceiverOnly verifies methods are no longer direct package children.
func TestService_BuildBatch_MethodContainedByReceiverOnly(t *testing.T) {
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx := context.Background()
	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

type Thing struct{}

func (t *Thing) Do() {}
`
	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service := &Service{parser: parser, lsp: lspClient}
	batch, err := service.BuildBatch(ctx, Request{
		ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RootDir:     repoDir,
		FilePaths:   []string{sourcePath},
	})
	if err != nil {
		t.Fatalf("build batch: %v", err)
	}

	const (
		pkgID    = "example.com/test"
		typeID   = "example.com/test/Thing"
		methodID = "example.com/test/Thing.Do"
	)
	if containsEdge(batch.ContainsEdges, pkgID, methodID) {
		t.Fatalf("package should not directly contain method %q", methodID)
	}
	if !containsEdge(batch.ContainsEdges, typeID, methodID) {
		t.Fatalf("receiver %q should contain method %q", typeID, methodID)
	}
	for _, project := range batch.Projects {
		if project.ID == "project:example.com/test" && project.TailSymbol != "test" {
			t.Fatalf("project tail symbol = %q, want test", project.TailSymbol)
		}
	}
	for _, pkg := range batch.Packages {
		if pkg.ID == pkgID && pkg.TailSymbol != "test" {
			t.Fatalf("package tail symbol = %q, want test", pkg.TailSymbol)
		}
	}
	for _, block := range batch.Blocks {
		switch block.ID {
		case typeID:
			if block.TailSymbol != "Thing" {
				t.Fatalf("type tail symbol = %q, want Thing", block.TailSymbol)
			}
		case methodID:
			if block.TailSymbol != "Thing.Do" {
				t.Fatalf("method tail symbol = %q, want Thing.Do", block.TailSymbol)
			}
		}
	}
}

// TestService_Ingest_DefinesValueEdges verifies explicit type annotations create edges.
func TestService_Ingest_DefinesValueEdges(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

type Config struct{}

var DefaultConfig Config
var PointerConfig *Config
var InlineConfig = Config{}
`
	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "deadbeef",
		FilePaths:       []string{sourcePath},
		DefinitionPaths: []string{sourcePath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	configID := "example.com/test/Config"
	defaultTargets := fetchDefinesValueTargets(t, client, "example.com/test/DefaultConfig")
	if len(defaultTargets) != 1 || defaultTargets[0] != configID {
		t.Fatalf("expected DefaultConfig defines_value_of %q, got %v", configID, defaultTargets)
	}
	pointerTargets := fetchDefinesValueTargets(t, client, "example.com/test/PointerConfig")
	if len(pointerTargets) != 1 || pointerTargets[0] != configID {
		t.Fatalf("expected PointerConfig defines_value_of %q, got %v", configID, pointerTargets)
	}
	inlineTargets := fetchDefinesValueTargets(t, client, "example.com/test/InlineConfig")
	if len(inlineTargets) != 0 {
		t.Fatalf("expected InlineConfig to omit defines_value_of, got %v", inlineTargets)
	}
}

// TestService_Ingest_ExternalDocstrings verifies docstring-only external docs.
func TestService_Ingest_ExternalDocstrings(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

import "fmt"

func Say() {
	fmt.Println("hi")
}
`
	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "deadbeef",
		FilePaths:       []string{sourcePath},
		DefinitionPaths: []string{sourcePath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	docs := fetchExternalDocs(t, client, "example.com/test/Say")
	doc, ok := docs["fmt/Println"]
	if !ok || strings.TrimSpace(doc) == "" {
		t.Fatalf("expected external docs for fmt/Println, got %v", docs)
	}
}

// TestService_Ingest_BuildTagsAndDeps verifies build labels and dependency edges.
func TestService_Ingest_BuildTagsAndDeps(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `//go:build linux && amd64
// +build linux,amd64

package main

type Thing struct{}

func (t *Thing) Do() {}

func Run() {
	var t Thing
	t.Do()
}
`

	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}
	testSource := `package main

import "testing"

func TestRun(t *testing.T) { Run() }
`
	testPath := filepath.Join(repoDir, "main_test.go")
	if err := os.WriteFile(testPath, []byte(testSource), 0o600); err != nil {
		t.Fatalf("write test source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-2",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "deadbeef",
		FilePaths:       []string{sourcePath, testPath},
		DefinitionPaths: []string{sourcePath, testPath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	runBlock := fetchBlock(t, client, "example.com/test/Run")
	assertStringContains(t, runBlock.BuildGoos, "linux")
	assertStringContains(t, runBlock.BuildGoarch, "amd64")
	assertDependency(t, runBlock, "example.com/test/Thing", core.RelationUsesType)
	assertDependency(t, runBlock, "example.com/test/Thing.Do", core.RelationCalls)

	testBlock := fetchBlock(t, client, "example.com/test/TestRun")
	if !testBlock.IsTest {
		t.Fatalf("expected TestRun to be marked as test")
	}
}

// TestService_BuildBatch_RecordsExternalPackageDependencies verifies batch construction preserves non-stdlib package imports outside the current artifact.
func TestService_BuildBatch_RecordsExternalPackageDependencies(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping gopls integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	workspace := t.TempDir()
	providerDir := filepath.Join(workspace, "provider")
	if err := os.MkdirAll(filepath.Join(providerDir, "pkg", "dep"), 0o700); err != nil {
		t.Fatalf("mkdir provider: %v", err)
	}
	if err := os.WriteFile(filepath.Join(providerDir, "go.mod"), []byte("module example.com/provider\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write provider go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(providerDir, "pkg", "dep", "dep.go"), []byte(`package dep

// Ping returns a stable provider response.
func Ping() string {
	return "pong"
}
`), 0o600); err != nil {
		t.Fatalf("write provider source: %v", err)
	}

	consumerDir := filepath.Join(workspace, "consumer")
	if err := os.MkdirAll(consumerDir, 0o700); err != nil {
		t.Fatalf("mkdir consumer: %v", err)
	}
	consumerGoMod := `module example.com/consumer

go 1.24.0

require example.com/provider v0.1.0

replace example.com/provider => ../provider
`
	if err := os.WriteFile(filepath.Join(consumerDir, "go.mod"), []byte(consumerGoMod), 0o600); err != nil {
		t.Fatalf("write consumer go.mod: %v", err)
	}
	consumerPath := filepath.Join(consumerDir, "main.go")
	if err := os.WriteFile(consumerPath, []byte(`package consumer

import dep "example.com/provider/pkg/dep"

// Run delegates to the external provider package.
func Run() string {
	return dep.Ping()
}
`), 0o600); err != nil {
		t.Fatalf("write consumer source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, consumerDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service := &Service{parser: parser, lsp: lspClient}
	batch, err := service.BuildBatch(ctx, Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/consumer", Branch: "main"},
		SourceID:        "example.com/consumer",
		SourceKind:      core.SourceKindGitRepo,
		ArtifactKind:    core.ArtifactKindGoModule,
		Language:        core.LanguageGo,
		RunID:           "run-external-deps",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "deadbeef",
		FilePaths:       []string{consumerPath},
		DefinitionPaths: []string{consumerPath},
	})
	if err != nil {
		t.Fatalf("build batch: %v", err)
	}

	found := false
	for _, edge := range batch.PackageDependencies {
		if edge.FromID != "example.com/consumer" || edge.ToID != "example.com/provider/pkg/dep" {
			continue
		}
		found = true
		if edge.ModuleVersion != localModuleVersion {
			t.Fatalf("external package module version = %q, want %q", edge.ModuleVersion, localModuleVersion)
		}
	}
	if !found {
		t.Fatalf("expected external package dependency edge, got %+v", batch.PackageDependencies)
	}
}

// TestService_BuildBatch_BlockDependenciesStayDeclarationLocal verifies dot-imported and test-only deps stay declaration-local.
func TestService_BuildBatch_BlockDependenciesStayDeclarationLocal(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping structural regression in short mode")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	workspaceDir := t.TempDir()
	repoDir := filepath.Join(workspaceDir, "repo")
	if err := os.MkdirAll(repoDir, 0o700); err != nil {
		t.Fatalf("mkdir repo root: %v", err)
	}
	spinnerDir := filepath.Join(workspaceDir, "spinner")
	if err := os.MkdirAll(spinnerDir, 0o700); err != nil {
		t.Fatalf("mkdir spinner stub: %v", err)
	}
	if err := os.WriteFile(filepath.Join(spinnerDir, "go.mod"), []byte("module github.com/charmbracelet/bubbles/spinner\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write spinner go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(spinnerDir, "spinner.go"), []byte(`package spinner

type Model struct{}

func New() Model {
	return Model{}
}
`), 0o600); err != nil {
		t.Fatalf("write spinner source: %v", err)
	}

	termDir := filepath.Join(workspaceDir, "term")
	if err := os.MkdirAll(termDir, 0o700); err != nil {
		t.Fatalf("mkdir term stub: %v", err)
	}
	if err := os.WriteFile(filepath.Join(termDir, "go.mod"), []byte("module github.com/charmbracelet/x/term\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write term go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(termDir, "term.go"), []byte("package term\n"), 0o600); err != nil {
		t.Fatalf("write term source: %v", err)
	}

	goMod := `module example.com/test

go 1.24.0

require (
	github.com/charmbracelet/bubbles/spinner v0.0.0
	github.com/charmbracelet/x/term v0.0.0
)

replace github.com/charmbracelet/bubbles/spinner => ./spinner
replace github.com/charmbracelet/x/term => ./term
`
	goMod = strings.ReplaceAll(goMod, "=> ./spinner", "=> ../spinner")
	goMod = strings.ReplaceAll(goMod, "=> ./term", "=> ../term")
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte(goMod), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}

	mainPath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(mainPath, []byte(`package main

import (
	. "github.com/charmbracelet/bubbles/spinner"
	_ "github.com/charmbracelet/x/term"
)

func activityFrames() Model {
	return New()
}

func neighbor() {}
`), 0o600); err != nil {
		t.Fatalf("write main source: %v", err)
	}

	testPath := filepath.Join(repoDir, "main_test.go")
	if err := os.WriteFile(testPath, []byte(`package main

import "testing"

func TestActivityFrames(t *testing.T) {}
`), 0o600); err != nil {
		t.Fatalf("write test source: %v", err)
	}

	parser := treesitter.New()
	service := &Service{parser: parser, lsp: blockDepsTestLSP{repoDir: repoDir}}
	batch, err := service.BuildBatch(ctx, Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RootDir:         repoDir,
		FilePaths:       []string{mainPath, testPath},
		DefinitionPaths: []string{mainPath, testPath},
	})
	if err != nil {
		t.Fatalf("build batch: %v", err)
	}

	findBlock := func(id string) (core.Block, bool) {
		for _, block := range batch.Blocks {
			if block.ID == id {
				return block, true
			}
		}
		return core.Block{}, false
	}
	hasDependency := func(values []string, want string) bool {
		for _, value := range values {
			if value == want {
				return true
			}
		}
		return false
	}
	hasPackageDependency := func(to string) bool {
		for _, edge := range batch.PackageDependencies {
			if edge.ToID == to {
				return true
			}
		}
		return false
	}

	activityFrames, ok := findBlock("example.com/test/activityFrames")
	if !ok {
		t.Fatalf("missing activityFrames block in %+v", batch.Blocks)
	}
	if !hasDependency(activityFrames.DepsThirdParty, "github.com/charmbracelet/bubbles/spinner") {
		t.Fatalf("expected activityFrames to keep dot-imported spinner dependency, got %+v", activityFrames.DepsThirdParty)
	}
	if hasDependency(activityFrames.DepsThirdParty, "github.com/charmbracelet/x/term") {
		t.Fatalf("did not expect blank import to bleed into activityFrames deps, got %+v", activityFrames.DepsThirdParty)
	}
	if hasDependency(activityFrames.DepsStdlib, "testing") {
		t.Fatalf("did not expect test-only stdlib import to bleed into activityFrames deps, got %+v", activityFrames.DepsStdlib)
	}

	neighbor, ok := findBlock("example.com/test/neighbor")
	if !ok {
		t.Fatalf("missing neighbor block in %+v", batch.Blocks)
	}
	if hasDependency(neighbor.DepsThirdParty, "github.com/charmbracelet/bubbles/spinner") ||
		hasDependency(neighbor.DepsThirdParty, "github.com/charmbracelet/x/term") ||
		hasDependency(neighbor.DepsStdlib, "testing") {
		t.Fatalf("did not expect neighbor to inherit sibling imports, got third-party=%+v stdlib=%+v", neighbor.DepsThirdParty, neighbor.DepsStdlib)
	}

	testBlock, ok := findBlock("example.com/test/TestActivityFrames")
	if !ok {
		t.Fatalf("missing TestActivityFrames block in %+v", batch.Blocks)
	}
	if !hasDependency(testBlock.DepsStdlib, "testing") {
		t.Fatalf("expected TestActivityFrames to depend on testing, got %+v", testBlock.DepsStdlib)
	}
	if hasDependency(testBlock.DepsThirdParty, "github.com/charmbracelet/x/term") {
		t.Fatalf("did not expect blank import to bleed into test block deps, got %+v", testBlock.DepsThirdParty)
	}

	if !hasPackageDependency("github.com/charmbracelet/x/term") {
		t.Fatalf("expected blank import to remain in package dependency truth, got %+v", batch.PackageDependencies)
	}
}

// TestService_BuildBatch_ProjectDependenciesStayDeclarationLocal verifies direct same-project deps do not fan out to impls or test doubles.
func TestService_BuildBatch_ProjectDependenciesStayDeclarationLocal(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping gopls integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	appDir := filepath.Join(repoDir, "app")
	sqliteDir := filepath.Join(repoDir, "sqlite")
	inmemDir := filepath.Join(repoDir, "inmem")
	for _, dir := range []string{appDir, sqliteDir, inmemDir} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			t.Fatalf("mkdir %s: %v", dir, err)
		}
	}

	appPath := filepath.Join(appDir, "service.go")
	if err := os.WriteFile(appPath, []byte(`package app

type Repository interface {
	GetClient() string
	WithinTx(func() error) error
}

type Service struct {
	repo Repository
}

func (s *Service) IssueSession() (string, error) {
	if err := s.repo.WithinTx(func() error { return nil }); err != nil {
		return "", err
	}
	return copyMap(s.repo.GetClient()), nil
}

func copyMap(value string) string {
	return value
}
`), 0o600); err != nil {
		t.Fatalf("write app source: %v", err)
	}

	appTestPath := filepath.Join(appDir, "service_test.go")
	if err := os.WriteFile(appTestPath, []byte(`package app

import "testing"

type disabledPrincipalRepository struct{}

func (disabledPrincipalRepository) GetClient() string {
	return "disabled"
}

func (disabledPrincipalRepository) WithinTx(fn func() error) error {
	return fn()
}

func TestIssueSession(t *testing.T) {
	service := Service{repo: disabledPrincipalRepository{}}
	if _, err := service.IssueSession(); err != nil {
		t.Fatalf("issue session: %v", err)
	}
}
`), 0o600); err != nil {
		t.Fatalf("write app test source: %v", err)
	}

	sqlitePath := filepath.Join(sqliteDir, "store.go")
	if err := os.WriteFile(sqlitePath, []byte(`package sqlite

type Store struct{}

func (Store) GetClient() string {
	return "sqlite"
}

func (Store) WithinTx(fn func() error) error {
	return fn()
}
`), 0o600); err != nil {
		t.Fatalf("write sqlite source: %v", err)
	}

	inmemPath := filepath.Join(inmemDir, "store.go")
	if err := os.WriteFile(inmemPath, []byte(`package inmem

type Store struct{}

func (Store) GetClient() string {
	return "inmem"
}

func (Store) WithinTx(fn func() error) error {
	return fn()
}
`), 0o600); err != nil {
		t.Fatalf("write inmem source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service := &Service{parser: parser, lsp: lspClient}
	batch, err := service.BuildBatch(ctx, Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RootDir:         repoDir,
		FilePaths:       []string{appPath, appTestPath, sqlitePath, inmemPath},
		DefinitionPaths: []string{appPath, appTestPath, sqlitePath, inmemPath},
	})
	if err != nil {
		t.Fatalf("build batch: %v", err)
	}

	blocksByID := make(map[string]core.Block, len(batch.Blocks))
	for _, block := range batch.Blocks {
		blocksByID[block.ID] = block
	}
	issueSession, ok := blocksByID["example.com/test/app/Service.IssueSession"]
	if !ok {
		t.Fatalf("missing Service.IssueSession block in %+v", batch.Blocks)
	}
	if _, ok := blocksByID["example.com/test/sqlite/Store.GetClient"]; !ok {
		t.Fatalf("missing sqlite concrete method block in %+v", batch.Blocks)
	}
	assertBlockDependencyRelation(t, issueSession, "example.com/test/app/Repository", core.RelationCalls)
	assertBlockDependencyRelation(t, issueSession, "example.com/test/app/copyMap", core.RelationCalls)
	assertBlockHasNoDependency(t, issueSession, "example.com/test/sqlite/Store.GetClient")
	assertBlockHasNoDependency(t, issueSession, "example.com/test/sqlite/Store.WithinTx")
	assertBlockHasNoDependency(t, issueSession, "example.com/test/inmem/Store.GetClient")
	assertBlockHasNoDependency(t, issueSession, "example.com/test/inmem/Store.WithinTx")
	assertBlockHasNoDependency(t, issueSession, "example.com/test/app/disabledPrincipalRepository.GetClient")
	assertBlockHasNoDependency(t, issueSession, "example.com/test/app/disabledPrincipalRepository.WithinTx")
}

// TestService_Ingest_CloseAndCreate verifies close-and-create versioning for changed dependencies.
func TestService_Ingest_CloseAndCreate(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}

	fileA := filepath.Join(repoDir, "a.go")
	fileB := filepath.Join(repoDir, "b.go")
	if err := os.WriteFile(fileB, []byte(`package main

type Thing struct{}

func (t *Thing) Do() {}
`), 0o600); err != nil {
		t.Fatalf("write b.go: %v", err)
	}
	if err := os.WriteFile(fileA, []byte(`package main

func Run() {
	var t Thing
	t.Do()
}
`), 0o600); err != nil {
		t.Fatalf("write a.go: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req1 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "c1",
		FilePaths:       []string{fileA, fileB},
		DefinitionPaths: []string{fileA, fileB},
	}
	if err := service.Ingest(ctx, req1); err != nil {
		t.Fatalf("ingest v1: %v", err)
	}
	setRepoMetadata(t, client, req1.ArtifactRef, 1, []snapshotEntry{
		{VersionInt: 1, Commit: req1.Commit, Timestamp: time.Now().Unix()},
	})

	if err := os.WriteFile(fileB, []byte(`package main

type Thing struct{
	Name string
}

func (t *Thing) Do() {}
`), 0o600); err != nil {
		t.Fatalf("write b.go v2: %v", err)
	}

	req2 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-2",
		Version:         core.VersionInterval{Start: 2, End: maxInt64()},
		Commit:          "c2",
		FilePaths:       []string{fileB},
		DefinitionPaths: []string{fileB},
	}
	if err := service.Ingest(ctx, req2); err != nil {
		t.Fatalf("ingest v2: %v", err)
	}
	setRepoMetadata(t, client, req2.ArtifactRef, 2, []snapshotEntry{
		{VersionInt: 1, Commit: req1.Commit, Timestamp: time.Now().Unix()},
		{VersionInt: 2, Commit: req2.Commit, Timestamp: time.Now().Unix()},
	})

	runNodes := fetchBlocksByID(t, client, "example.com/test/Run")
	assertVersionedNodes(t, runNodes, versionExpectation{
		CurrentStart:      2,
		PreviousStart:     1,
		PreviousEnd:       1,
		DefinitionStart:   1,
		IntroducedVersion: 1,
	})

	thingNodes := fetchBlocksByID(t, client, "example.com/test/Thing")
	assertVersionedNodes(t, thingNodes, versionExpectation{
		CurrentStart:      2,
		PreviousStart:     1,
		PreviousEnd:       1,
		DefinitionStart:   2,
		IntroducedVersion: 1,
	})
	assertDefinitionEnd(t, thingNodes, 1, 1)

	if err := service.DeleteFiles(ctx, req2.ArtifactRef, repoDir, []string{fileB}, []string{fileB}, 3, req2.Version.Start, "c3", req2.VersionTimestamp); err != nil {
		t.Fatalf("delete b.go: %v", err)
	}

	if err := os.WriteFile(fileB, []byte(`package main

type Thing struct{}

func (t *Thing) Do() {}
`), 0o600); err != nil {
		t.Fatalf("write b.go v3: %v", err)
	}

	req3 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-3",
		Version:         core.VersionInterval{Start: 3, End: maxInt64()},
		Commit:          "c3",
		FilePaths:       []string{fileB},
		DefinitionPaths: []string{fileB},
	}
	if err := service.Ingest(ctx, req3); err != nil {
		t.Fatalf("ingest v3: %v", err)
	}

	runNodes = fetchBlocksByID(t, client, "example.com/test/Run")
	assertVersionedNodes(t, runNodes, versionExpectation{
		CurrentStart:      3,
		PreviousStart:     2,
		PreviousEnd:       2,
		DefinitionStart:   1,
		IntroducedVersion: 1,
	})

	thingNodes = fetchBlocksByID(t, client, "example.com/test/Thing")
	assertVersionedNodes(t, thingNodes, versionExpectation{
		CurrentStart:      3,
		PreviousStart:     2,
		PreviousEnd:       2,
		DefinitionStart:   3,
		IntroducedVersion: 1,
	})
	assertDefinitionEnd(t, thingNodes, 2, 2)
}

// TestService_Ingest_TouchesUnchangedRowsOutsideObservedBatch verifies diff ingests update commit metadata for live rows outside the observed structural batch.
func TestService_Ingest_TouchesUnchangedRowsOutsideObservedBatch(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}

	mainPath := filepath.Join(repoDir, "main.go")
	thingPath := filepath.Join(repoDir, "thing.go")
	otherDir := filepath.Join(repoDir, "other")
	if err := os.MkdirAll(otherDir, 0o700); err != nil {
		t.Fatalf("mkdir other: %v", err)
	}
	helperPath := filepath.Join(otherDir, "helper.go")

	if err := os.WriteFile(mainPath, []byte(`package main

func Run() {
	var t Thing
	t.Do()
}
`), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if err := os.WriteFile(thingPath, []byte(`package main

type Thing struct{}

func (t *Thing) Do() {}
`), 0o600); err != nil {
		t.Fatalf("write thing.go: %v", err)
	}
	if err := os.WriteFile(helperPath, []byte(`package other

func Helper() {}
`), 0o600); err != nil {
		t.Fatalf("write helper.go: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	ref := core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"}
	req1 := Request{
		ArtifactRef:     ref,
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "c1",
		FilePaths:       []string{mainPath, thingPath, helperPath},
		DefinitionPaths: []string{mainPath, thingPath, helperPath},
	}
	if err := service.Ingest(ctx, req1); err != nil {
		t.Fatalf("ingest v1: %v", err)
	}

	if err := os.WriteFile(thingPath, []byte(`package main

type Thing struct {
	Name string
}

func (t *Thing) Do() {}
`), 0o600); err != nil {
		t.Fatalf("write thing.go v2: %v", err)
	}

	req2 := Request{
		ArtifactRef:     ref,
		RunID:           "run-2",
		Version:         core.VersionInterval{Start: 2, End: maxInt64()},
		Commit:          "c2",
		FilePaths:       []string{thingPath},
		DefinitionPaths: []string{thingPath},
	}
	if err := service.Ingest(ctx, req2); err != nil {
		t.Fatalf("ingest v2: %v", err)
	}

	helperMeta, err := storage.LookupBlocks(ctx, ref, []string{"example.com/test/other/Helper"})
	if err != nil {
		t.Fatalf("LookupBlocks(helper): %v", err)
	}
	helper := helperMeta["example.com/test/other/Helper"]
	if helper.LatestCommit != "c2" {
		t.Fatalf("helper latest commit = %q, want c2", helper.LatestCommit)
	}
	assertStringSet(t, helper.CommitMembership, "c1", "c2")

	helperVersions := fetchBlocksByID(t, client, "example.com/test/other/Helper")
	if len(helperVersions) != 1 {
		t.Fatalf("expected helper to keep one versioned row, got %+v", helperVersions)
	}
	if helperVersions[0].VersionStart != 1 {
		t.Fatalf("helper version_start = %d, want 1", helperVersions[0].VersionStart)
	}
	if helperVersions[0].SnapshotEnd != maxInt64() {
		t.Fatalf("helper snapshot_end = %d, want %d", helperVersions[0].SnapshotEnd, maxInt64())
	}
}

// TestService_Ingest_RenameOnly_DefinitionStaysOpen verifies rename-only changes keep definition bounds open.
func TestService_Ingest_RenameOnly_DefinitionStaysOpen(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	fileA := filepath.Join(repoDir, "a.go")
	if err := os.WriteFile(fileA, []byte(`package main

func Run() {}
`), 0o600); err != nil {
		t.Fatalf("write a.go: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req1 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "c1",
		FilePaths:       []string{fileA},
		DefinitionPaths: []string{fileA},
	}
	if err := service.Ingest(ctx, req1); err != nil {
		t.Fatalf("ingest v1: %v", err)
	}

	fileB := filepath.Join(repoDir, "b.go")
	if err := os.Rename(fileA, fileB); err != nil {
		t.Fatalf("rename file: %v", err)
	}
	if err := service.DeleteFiles(ctx, req1.ArtifactRef, repoDir, []string{fileA}, nil, 2, req1.Version.Start, "c2", req1.VersionTimestamp); err != nil {
		t.Fatalf("delete a.go: %v", err)
	}

	req2 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-2",
		Version:         core.VersionInterval{Start: 2, End: maxInt64()},
		Commit:          "c2",
		FilePaths:       []string{fileB},
		DefinitionPaths: nil,
	}
	if err := service.Ingest(ctx, req2); err != nil {
		t.Fatalf("ingest v2: %v", err)
	}

	nodes := fetchBlocksByID(t, client, "example.com/test/Run")
	assertDefinitionEnd(t, nodes, 1, maxInt64())
	assertDefinitionEnd(t, nodes, 2, maxInt64())
}

// TestService_DeleteFiles_ClosesEmptyPackages verifies empty packages and projects are closed on delete.
func TestService_DeleteFiles_ClosesEmptyPackages(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	pkgDir := filepath.Join(repoDir, "pkg")
	if err := os.MkdirAll(pkgDir, 0o700); err != nil {
		t.Fatalf("mkdir pkg: %v", err)
	}
	filePath := filepath.Join(pkgDir, "foo.go")
	if err := os.WriteFile(filePath, []byte(`package pkg

func Foo() {}
`), 0o600); err != nil {
		t.Fatalf("write foo.go: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "c1",
		FilePaths:       []string{filePath},
		DefinitionPaths: []string{filePath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}
	setRepoMetadata(t, client, req.ArtifactRef, 1, []snapshotEntry{
		{VersionInt: 1, Commit: req.Commit, Timestamp: time.Now().Unix()},
	})

	if err := service.DeleteFiles(ctx, req.ArtifactRef, repoDir, []string{filePath}, []string{filePath}, 2, req.Version.Start, "c2", req.VersionTimestamp); err != nil {
		t.Fatalf("delete foo.go: %v", err)
	}

	assertClosedNode(t, client, "code.Package", "example.com/test/pkg", 1)
	assertClosedNode(t, client, "code.Project", "project:example.com/test", 1)
	assertDefinitionClosedNode(t, client, "code.Package", "example.com/test/pkg", 1)
	assertDefinitionClosedNode(t, client, "code.Project", "project:example.com/test", 1)
}

// TestService_Ingest_ClosesBlocksRemovedFromChangedFiles verifies diff ingests close declarations removed from still-existing files.
func TestService_Ingest_ClosesBlocksRemovedFromChangedFiles(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	filePath := filepath.Join(repoDir, "ping.go")
	newerSource := `package test

type Sentinel struct{}
type SentinelToken struct{}

func Ping() {}
`
	if err := os.WriteFile(filePath, []byte(newerSource), 0o600); err != nil {
		t.Fatalf("write newer source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req1 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "c1",
		FullSnapshot:    true,
		FilePaths:       []string{filePath},
		DefinitionPaths: []string{filePath},
	}
	if err := service.Ingest(ctx, req1); err != nil {
		t.Fatalf("ingest v1: %v", err)
	}
	setRepoMetadata(t, client, req1.ArtifactRef, 1, []snapshotEntry{
		{VersionInt: 1, Commit: req1.Commit, Timestamp: time.Now().Unix()},
	})

	olderSource := `package test

func Ping() {}
`
	if err := os.WriteFile(filePath, []byte(olderSource), 0o600); err != nil {
		t.Fatalf("write older source: %v", err)
	}

	req2 := Request{
		ArtifactRef:     req1.ArtifactRef,
		RunID:           "run-2",
		Version:         core.VersionInterval{Start: 2, End: maxInt64()},
		Commit:          "c2",
		FullSnapshot:    false,
		FilePaths:       []string{filePath},
		DefinitionPaths: []string{filePath},
	}
	if err := service.Ingest(ctx, req2); err != nil {
		t.Fatalf("ingest v2: %v", err)
	}

	assertClosedNode(t, client, "code.Block", "example.com/test/Sentinel", 1)
	assertClosedNode(t, client, "code.Block", "example.com/test/SentinelToken", 1)
	assertDefinitionClosedNode(t, client, "code.Block", "example.com/test/Sentinel", 1)
	assertDefinitionClosedNode(t, client, "code.Block", "example.com/test/SentinelToken", 1)
}

// TestService_Ingest_ClosesHistoricalRowsAcrossCloneRoots verifies historical closures use stable file identities instead of absolute checkout paths.
func TestService_Ingest_ClosesHistoricalRowsAcrossCloneRoots(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoV1 := t.TempDir()
	repoV2 := t.TempDir()
	writeHistoricalPingFixture(t, repoV1, `package ping

func Ping() string {
	return "ping"
}

func DecoratedPing() string {
	return Ping() + SentinelToken
}

func ModuleChain() string {
	return SentinelToken
}
`, `package ping

type Sentinel struct{}

const SentinelToken = "sentinel"
`)
	writeHistoricalPingFixture(t, repoV2, `package ping

func Ping() string {
	return "ping"
}
`, "")

	parser := treesitter.New()
	lspV1, err := gopls.New(ctx, repoV1)
	if err != nil {
		t.Fatalf("start gopls v1: %v", err)
	}
	t.Cleanup(func() {
		_ = lspV1.Close()
	})

	serviceV1, err := NewService(parser, lspV1, storage)
	if err != nil {
		t.Fatalf("new service v1: %v", err)
	}

	pingV1 := filepath.Join(repoV1, "pkg", "ping", "ping.go")
	sentinelV1 := filepath.Join(repoV1, "pkg", "ping", "sentinel.go")
	req1 := Request{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RootDir:         repoV1,
		RunID:           "run-1",
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          "c1",
		FilePaths:       []string{pingV1, sentinelV1},
		DefinitionPaths: []string{pingV1, sentinelV1},
	}
	if err := serviceV1.Ingest(ctx, req1); err != nil {
		t.Fatalf("ingest v1: %v", err)
	}
	setRepoMetadata(t, client, req1.ArtifactRef, 1, []snapshotEntry{
		{VersionInt: 1, Commit: req1.Commit, Timestamp: time.Now().Unix()},
	})

	lspV2, err := gopls.New(ctx, repoV2)
	if err != nil {
		t.Fatalf("start gopls v2: %v", err)
	}
	t.Cleanup(func() {
		_ = lspV2.Close()
	})

	serviceV2, err := NewService(parser, lspV2, storage)
	if err != nil {
		t.Fatalf("new service v2: %v", err)
	}

	pingV2 := filepath.Join(repoV2, "pkg", "ping", "ping.go")
	sentinelV2 := filepath.Join(repoV2, "pkg", "ping", "sentinel.go")
	if err := serviceV2.DeleteFiles(ctx, req1.ArtifactRef, repoV2, []string{sentinelV2}, []string{sentinelV2}, 2, req1.Version.Start, "c2", req1.VersionTimestamp); err != nil {
		t.Fatalf("delete sentinel.go: %v", err)
	}
	req2 := Request{
		ArtifactRef:     req1.ArtifactRef,
		RootDir:         repoV2,
		RunID:           "run-2",
		Version:         core.VersionInterval{Start: 2, End: maxInt64()},
		Commit:          "c2",
		FilePaths:       []string{pingV2},
		DefinitionPaths: []string{pingV2},
	}
	if err := serviceV2.Ingest(ctx, req2); err != nil {
		t.Fatalf("ingest v2: %v", err)
	}

	assertClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/Sentinel", 1)
	assertClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/SentinelToken", 1)
	assertClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/DecoratedPing", 1)
	assertClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/ModuleChain", 1)
	assertDefinitionClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/Sentinel", 1)
	assertDefinitionClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/SentinelToken", 1)
	assertDefinitionClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/DecoratedPing", 1)
	assertDefinitionClosedNode(t, client, "code.Block", "example.com/test/pkg/ping/ModuleChain", 1)
}

// writeHistoricalPingFixture writes one root-module fixture state used for cross-checkout closure tests.
func writeHistoricalPingFixture(t *testing.T, repoDir string, pingSource string, sentinelSource string) {
	t.Helper()

	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	pkgDir := filepath.Join(repoDir, "pkg", "ping")
	if err := os.MkdirAll(pkgDir, 0o700); err != nil {
		t.Fatalf("mkdir pkg/ping: %v", err)
	}
	if err := os.WriteFile(filepath.Join(pkgDir, "ping.go"), []byte(pingSource), 0o600); err != nil {
		t.Fatalf("write ping.go: %v", err)
	}
	if strings.TrimSpace(sentinelSource) == "" {
		return
	}
	if err := os.WriteFile(filepath.Join(pkgDir, "sentinel.go"), []byte(sentinelSource), 0o600); err != nil {
		t.Fatalf("write sentinel.go: %v", err)
	}
}

// startDgraph provisions a Dgraph container for integration tests, reusing when configured.
func startDgraph(t *testing.T) (context.Context, string, *dgraph.Client) {
	t.Helper()

	ctx, addr := testutil.StartDgraphContainer(t, dgraphImage)
	client, err := openWithRetry(ctx, addr, 30*time.Second)
	if err != nil {
		t.Fatalf("open dgraph client: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	return ctx, addr, client
}

// openWithRetry waits for Dgraph to accept requests before proceeding.
func openWithRetry(ctx context.Context, addr string, timeout time.Duration) (*dgraph.Client, error) {
	deadline := time.Now().Add(timeout)
	var lastErr error
	for time.Now().Before(deadline) {
		client, err := dgraph.Open(addr)
		if err == nil {
			return client, nil
		}
		lastErr = err
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(500 * time.Millisecond):
		}
	}
	if lastErr == nil {
		lastErr = fmt.Errorf("unknown error")
	}
	return nil, lastErr
}

// loadSchema reads the canonical schema used in integration tests.
func loadSchema(t *testing.T) string {
	t.Helper()

	schemaPath := filepath.Join("..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraph.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	return schema
}

// assertBlock verifies a block exists by ID.
func assertBlock(t *testing.T, client *dgraph.Client, id string) {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []struct {
			ID string `json:"id"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 || result.Q[0].ID != id {
		t.Fatalf("expected block %q, got %+v", id, result.Q)
	}
}

// containsEdge reports whether one structural batch contains the requested parent->child edge.
func containsEdge(edges []core.ContainsEdge, parentID, childID string) bool {
	for _, edge := range edges {
		if edge.ParentID == parentID && edge.ChildID == childID {
			return true
		}
	}
	return false
}

// maxInt64 returns the max int64 sentinel used for open version ranges.
func maxInt64() int64 {
	return int64(^uint64(0) >> 1)
}

// blockResult captures a subset of block fields from Dgraph.
type blockResult struct {
	ID                         string           `json:"id"`
	BuildGoos                  []string         `json:"build_goos"`
	BuildGoarch                []string         `json:"build_goarch"`
	IsTest                     bool             `json:"is_test"`
	ReceiverTypeID             string           `json:"receiver_type_id"`
	DependsOn                  []dependencyEdge `json:"code.depends_on"`
	DependencyRelationsProject string           `json:"dependency_relations_project"`
}

// packageResult captures a subset of package fields from Dgraph.
type packageResult struct {
	ID        string `json:"id"`
	Docstring string `json:"docstring"`
	IsTest    bool   `json:"is_test"`
}

// definesValueResult captures defines_value_of edges for a block.
type definesValueResult struct {
	ID             string           `json:"id"`
	DefinesValueOf []dependencyEdge `json:"code.defines_value_of"`
}

// externalDocsResult captures serialized external docs for a block.
type externalDocsResult struct {
	ID           string `json:"id"`
	ExternalDocs string `json:"external_docs"`
}

// versionedBlock captures version metadata for a block ID.
type versionedBlock struct {
	ID                     string `json:"id"`
	VersionStart           int64  `json:"version_start"`
	SnapshotEnd            int64  `json:"snapshot_end"`
	DefinitionVersionStart int64  `json:"definition_version_start"`
	DefinitionSnapshotEnd  int64  `json:"definition_snapshot_end"`
	IntroducedVersion      int64  `json:"introduced_version"`
	IntroducedCommit       string `json:"introduced_commit"`
}

// snapshotEntry captures a snapshot ledger entry for tests.
type snapshotEntry struct {
	VersionInt int64  `json:"version_int"`
	Commit     string `json:"commit"`
	Timestamp  int64  `json:"timestamp"`
}

// dependencyEdge captures a dependency edge reference.
type dependencyEdge struct {
	ID string `json:"id"`
}

// versionedNode captures version metadata for a non-block node.
type versionedNode struct {
	ID                    string `json:"id"`
	VersionStart          int64  `json:"version_start"`
	SnapshotEnd           int64  `json:"snapshot_end"`
	DefinitionSnapshotEnd int64  `json:"definition_snapshot_end"` // DefinitionSnapshotEnd captures definition snapshot closure for the node.
}

// assertStringSet verifies two string slices match regardless of order.
func assertStringSet(t *testing.T, got []string, want ...string) {
	t.Helper()

	gotSet := make(map[string]struct{}, len(got))
	for _, value := range got {
		gotSet[value] = struct{}{}
	}
	if len(gotSet) != len(want) {
		t.Fatalf("string set size = %d, want %d (%v)", len(gotSet), len(want), got)
	}
	for _, value := range want {
		if _, ok := gotSet[value]; !ok {
			t.Fatalf("missing %q in string set %v", value, got)
		}
	}
}

// fetchPackage loads package metadata from Dgraph.
func fetchPackage(t *testing.T, client *dgraph.Client, id string) packageResult {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Package)) {
			id
			docstring
			is_test
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []packageResult `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 {
		t.Fatalf("expected package %q, got %+v", id, result.Q)
	}
	return result.Q[0]
}

// fetchDefinesValueTargets loads define-value targets from Dgraph.
func fetchDefinesValueTargets(t *testing.T, client *dgraph.Client, id string) []string {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
			code.defines_value_of { id }
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []definesValueResult `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 {
		t.Fatalf("expected block %q, got %+v", id, result.Q)
	}
	targets := make([]string, 0, len(result.Q[0].DefinesValueOf))
	for _, edge := range result.Q[0].DefinesValueOf {
		targets = append(targets, edge.ID)
	}
	return targets
}

// fetchExternalDocs loads external docs payloads from Dgraph.
func fetchExternalDocs(t *testing.T, client *dgraph.Client, id string) map[string]string {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
			external_docs
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []externalDocsResult `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 {
		t.Fatalf("expected block %q, got %+v", id, result.Q)
	}
	if strings.TrimSpace(result.Q[0].ExternalDocs) == "" {
		return map[string]string{}
	}
	var docs map[string]string
	if err := json.Unmarshal([]byte(result.Q[0].ExternalDocs), &docs); err != nil {
		t.Fatalf("unmarshal external docs: %v", err)
	}
	return docs
}

// fetchBlock loads block metadata and edges from Dgraph.
func fetchBlock(t *testing.T, client *dgraph.Client, id string) blockResult {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
			build_goos
			build_goarch
			is_test
			receiver_type_id
			dependency_relations_project
			code.depends_on {
				id
			}
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []blockResult `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 {
		t.Fatalf("expected block %q, got %+v", id, result.Q)
	}
	return result.Q[0]
}

// fetchBlocksByID loads all block versions for a given ID.
func fetchBlocksByID(t *testing.T, client *dgraph.Client, id string) []versionedBlock {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
			version_start
			snapshot_end
			definition_version_start
			definition_snapshot_end
			introduced_version
			introduced_commit
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query versions: %v", err)
	}
	var result struct {
		Q []versionedBlock `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal versions: %v", err)
	}
	if len(result.Q) == 0 {
		t.Fatalf("expected versions for %q", id)
	}
	return result.Q
}

// fetchNodesByID loads all node versions for a given ID and type.
func fetchNodesByID(t *testing.T, client *dgraph.Client, typeName, id string) []versionedNode {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(%s)) {
			id
			version_start
			snapshot_end
			definition_snapshot_end
		}
	}`, id, typeName)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query nodes: %v", err)
	}
	var result struct {
		Q []versionedNode `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal nodes: %v", err)
	}
	if len(result.Q) == 0 {
		t.Fatalf("expected versions for %q", id)
	}
	return result.Q
}

// assertClosedNode verifies a node is closed at the expected snapshot end.
func assertClosedNode(t *testing.T, client *dgraph.Client, typeName, id string, expectedEnd int64) {
	t.Helper()

	nodes := fetchNodesByID(t, client, typeName, id)
	if len(nodes) != 1 {
		t.Fatalf("expected 1 version for %q, got %d", id, len(nodes))
	}
	node := nodes[0]
	if node.SnapshotEnd != expectedEnd {
		t.Fatalf("expected %q snapshot_end %d, got %d", id, expectedEnd, node.SnapshotEnd)
	}
}

// assertDefinitionClosedNode verifies a node definition is closed at the expected definition snapshot end.
func assertDefinitionClosedNode(t *testing.T, client *dgraph.Client, typeName, id string, expectedEnd int64) {
	t.Helper()

	nodes := fetchNodesByID(t, client, typeName, id)
	if len(nodes) != 1 {
		t.Fatalf("expected 1 version for %q, got %d", id, len(nodes))
	}
	node := nodes[0]
	if node.DefinitionSnapshotEnd != expectedEnd {
		t.Fatalf("expected %q definition_snapshot_end %d, got %d", id, expectedEnd, node.DefinitionSnapshotEnd)
	}
}

// setRepoMetadata upserts repo.Metadata with the snapshot ledger for a artifact_ref.
func setRepoMetadata(t *testing.T, client *dgraph.Client, ref core.ArtifactRef, currentSnapshot int64, ledger []snapshotEntry) {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(type(repo.Metadata)) { uid }
	}`, ref.String())
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query repo metadata: %v", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("decode repo metadata: %v", err)
	}

	subject := "_:meta"
	if len(result.Q) > 0 && result.Q[0].UID != "" {
		subject = "<" + result.Q[0].UID + ">"
	}
	payload, err := json.Marshal(ledger)
	if err != nil {
		t.Fatalf("marshal snapshot ledger: %v", err)
	}
	builder := &strings.Builder{}
	fmt.Fprintf(builder, "%s <dgraph.type> %s .\n", subject, strconv.Quote("repo.Metadata"))
	fmt.Fprintf(builder, "%s <artifact_id> %s .\n", subject, strconv.Quote(ref.ArtifactID))
	fmt.Fprintf(builder, "%s <branch> %s .\n", subject, strconv.Quote(ref.Branch))
	fmt.Fprintf(builder, "%s <artifact_ref> %s .\n", subject, strconv.Quote(ref.String()))
	fmt.Fprintf(builder, "%s <current_snapshot> %s .\n", subject, strconv.Quote(strconv.FormatInt(currentSnapshot, 10)))
	fmt.Fprintf(builder, "%s <snapshot_ledger> %s .\n", subject, strconv.Quote(string(payload)))
	if err := client.MutateNQuads(context.Background(), builder.String()); err != nil {
		t.Fatalf("mutate repo metadata: %v", err)
	}
}

// versionExpectation captures expected versioning outcomes for a block ID.
type versionExpectation struct {
	CurrentStart      int64
	PreviousStart     int64
	PreviousEnd       int64
	DefinitionStart   int64
	IntroducedVersion int64
}

// assertVersionedNodes verifies close-and-create metadata semantics.
func assertVersionedNodes(t *testing.T, nodes []versionedBlock, expect versionExpectation) {
	t.Helper()

	var (
		current  *versionedBlock
		previous *versionedBlock
	)
	for i := range nodes {
		node := nodes[i]
		switch node.VersionStart {
		case expect.CurrentStart:
			current = &node
		case expect.PreviousStart:
			previous = &node
		}
	}
	if current == nil {
		t.Fatalf("missing current node with version_start %d", expect.CurrentStart)
	}
	if previous == nil {
		t.Fatalf("missing previous node with version_start %d", expect.PreviousStart)
	}
	if previous.SnapshotEnd != expect.PreviousEnd {
		t.Fatalf("expected previous snapshot_end %d, got %d", expect.PreviousEnd, previous.SnapshotEnd)
	}
	if current.SnapshotEnd != maxInt64() {
		t.Fatalf("expected current snapshot_end %d, got %d", maxInt64(), current.SnapshotEnd)
	}
	if current.DefinitionVersionStart != expect.DefinitionStart {
		t.Fatalf("expected definition_start %d, got %d", expect.DefinitionStart, current.DefinitionVersionStart)
	}
	if expect.IntroducedVersion != 0 && current.IntroducedVersion != expect.IntroducedVersion {
		t.Fatalf("expected introduced_version %d, got %d", expect.IntroducedVersion, current.IntroducedVersion)
	}
	if current.IntroducedCommit == "" {
		t.Fatalf("expected introduced_commit to be set")
	}
}

// assertDefinitionEnd verifies definition_snapshot_end for a specific version_start.
func assertDefinitionEnd(t *testing.T, nodes []versionedBlock, start, expectedEnd int64) {
	t.Helper()

	for _, node := range nodes {
		if node.VersionStart != start {
			continue
		}
		if node.DefinitionSnapshotEnd != expectedEnd {
			t.Fatalf("expected definition_snapshot_end %d for version_start %d, got %d", expectedEnd, start, node.DefinitionSnapshotEnd)
		}
		return
	}
	t.Fatalf("missing node with version_start %d", start)
}

// assertDependency verifies a dependency edge is present with the relation.
func assertDependency(t *testing.T, block blockResult, id string, relation core.DependencyRelation) {
	t.Helper()

	relations := parseRelationMap(t, block.DependencyRelationsProject)
	values := relations[id]
	for _, value := range values {
		if value == string(relation) {
			return
		}
	}
	t.Fatalf("expected dependency %q with relation %q, got %+v", id, relation, relations)
}

// assertBlockDependencyRelation verifies a structural batch block carries one direct dependency relation.
func assertBlockDependencyRelation(t *testing.T, block core.Block, id string, relation core.DependencyRelation) {
	t.Helper()

	values := block.DependencyRelationsProject[id]
	for _, value := range values {
		if value == relation {
			return
		}
	}
	t.Fatalf("expected block dependency %q with relation %q, got %+v", id, relation, block.DependencyRelationsProject)
}

// assertBlockHasNoDependency verifies a structural batch block omits one direct dependency.
func assertBlockHasNoDependency(t *testing.T, block core.Block, id string) {
	t.Helper()

	for _, depID := range block.DependsOnIDs {
		if depID == id {
			t.Fatalf("did not expect dependency %q in %+v", id, block.DependsOnIDs)
		}
	}
}

// assertStringContains ensures a slice contains the target string.
func assertStringContains(t *testing.T, values []string, want string) {
	t.Helper()

	for _, value := range values {
		if value == want {
			return
		}
	}
	t.Fatalf("expected %q in %+v", want, values)
}

// parseRelationMap decodes a JSON relation map string into a map.
func parseRelationMap(t *testing.T, raw string) map[string][]string {
	t.Helper()

	if strings.TrimSpace(raw) == "" {
		return map[string][]string{}
	}
	var decoded map[string][]string
	if err := json.Unmarshal([]byte(raw), &decoded); err != nil {
		t.Fatalf("unmarshal relation map: %v", err)
	}
	return decoded
}
