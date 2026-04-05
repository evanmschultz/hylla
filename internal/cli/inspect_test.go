// Package cli provides tests for inspect helpers.
package cli

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/enrichment"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestParseInspectArgs_Defaults verifies default inspect options.
func TestParseInspectArgs_Defaults(t *testing.T) {
	opts, err := parseInspectArgs([]string{})
	if err != nil {
		t.Fatalf("parse args: %v", err)
	}
	if opts.SourceDir != "" {
		t.Fatalf("expected empty repo dir, got %q", opts.SourceDir)
	}
	if opts.SourceURL != "" {
		t.Fatalf("expected empty repo url, got %q", opts.SourceURL)
	}
	if opts.EnrichmentMode != "" {
		t.Fatalf("expected empty enrichment mode, got %q", opts.EnrichmentMode)
	}
	if !opts.Interactive {
		t.Fatalf("expected interactive default true")
	}
	if opts.GraphRef != "" {
		t.Fatalf("expected empty graph ref, got %q", opts.GraphRef)
	}
	if opts.DgraphAddr != "" {
		t.Fatalf("expected empty dgraph addr, got %q", opts.DgraphAddr)
	}
}

// TestResolveInspectEnrichmentMode_Default verifies inspect defaults to embeddings-only.
func TestResolveInspectEnrichmentMode_Default(t *testing.T) {
	t.Parallel()

	mode, err := resolveInspectEnrichmentMode("", core.DefaultConfig())
	if err != nil {
		t.Fatalf("resolveInspectEnrichmentMode: %v", err)
	}
	if mode != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("expected inspect default mode %q, got %q", core.EnrichmentModeEmbeddingsOnly, mode)
	}
}

// TestParseInspectArgs_Custom verifies custom inspect options.
func TestParseInspectArgs_Custom(t *testing.T) {
	opts, err := parseInspectArgs([]string{
		"--source-dir", "/tmp/repo",
		"--graph", "graph-a",
		"--dgraph-addr", "localhost:9191",
		"--dgraph-start",
		"--dgraph-name", "hylla-dgraph-a",
		"--dgraph-grpc-port", "9191",
		"--dgraph-http-port", "8191",
		"--dgraph-image", "dgraph/standalone:v25.1.0",
		"--dgraph-volume", "hylla-dgraph-data-a",
	})
	if err != nil {
		t.Fatalf("parse args: %v", err)
	}
	if opts.GraphRef != "graph-a" {
		t.Fatalf("graph ref = %q", opts.GraphRef)
	}
	if opts.DgraphAddr != "localhost:9191" {
		t.Fatalf("dgraph addr = %q", opts.DgraphAddr)
	}
	if !opts.DgraphStart.Enabled || opts.DgraphStart.GRPCPort != 9191 || opts.DgraphStart.HTTPPort != 8191 {
		t.Fatalf("unexpected dgraph start options: %#v", opts.DgraphStart)
	}
}

// TestEnableDeepGoplsDebugLogging_ExplicitFlagOnly verifies deep gopls tracing requires the explicit LSP debug flag.
func TestEnableDeepGoplsDebugLogging_ExplicitFlagOnly(t *testing.T) {
	t.Parallel()

	config := core.DefaultConfig()
	config.CLI.LogLevel = "debug"
	config.LSP.DebugLogging = false
	if enableDeepGoplsDebugLogging(config) {
		t.Fatalf("expected CLI debug mode alone not to enable deep gopls tracing")
	}

	config.LSP.DebugLogging = true
	if !enableDeepGoplsDebugLogging(config) {
		t.Fatalf("expected explicit LSP debug flag to enable deep gopls tracing")
	}
}

// TestResolveRepoRoot_GoMod verifies repo root detection with go.mod.
func TestResolveRepoRoot_GoMod(t *testing.T) {
	root := t.TempDir()
	goMod := filepath.Join(root, "go.mod")
	if err := os.WriteFile(goMod, []byte("module example.com/test\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	nested := filepath.Join(root, "nested", "dir")
	if err := os.MkdirAll(nested, 0o700); err != nil {
		t.Fatalf("mkdir: %v", err)
	}
	resolved, err := resolveRepoRoot(nested)
	if err != nil {
		t.Fatalf("resolve repo root: %v", err)
	}
	if resolved != root {
		t.Fatalf("expected root %q, got %q", root, resolved)
	}
}

// TestFindRepoRoot_NotFound verifies error when repo root is missing.
func TestFindRepoRoot_NotFound(t *testing.T) {
	root := t.TempDir()
	_, err := findRepoRoot(root)
	if err == nil {
		t.Fatalf("expected error when repo root missing")
	}
}

// TestModulePathFromGoMod verifies module path parsing.
func TestModulePathFromGoMod(t *testing.T) {
	root := t.TempDir()
	goMod := filepath.Join(root, "go.mod")
	if err := os.WriteFile(goMod, []byte("module example.com/test\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	path, err := modulePathFromGoMod(root)
	if err != nil {
		t.Fatalf("module path: %v", err)
	}
	if path != "example.com/test" {
		t.Fatalf("expected module path, got %q", path)
	}
}

// TestResolveModuleRootForTagPrefix_DirectMatch verifies module-tag prefixes resolve to nested module directories.
func TestResolveModuleRootForTagPrefix_DirectMatch(t *testing.T) {
	root := t.TempDir()
	moduleRoot := filepath.Join(root, "exp", "open")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir module root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(moduleRoot, "go.mod"), []byte("module github.com/charmbracelet/x/exp/open\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	resolved, modulePath, found, err := resolveModuleRootForTagPrefix(root, "exp/open")
	if err != nil {
		t.Fatalf("resolveModuleRootForTagPrefix: %v", err)
	}
	if !found {
		t.Fatalf("expected module root match")
	}
	if resolved != moduleRoot {
		t.Fatalf("resolved root = %q, want %q", resolved, moduleRoot)
	}
	if modulePath != "github.com/charmbracelet/x/exp/open" {
		t.Fatalf("module path = %q", modulePath)
	}
}

// TestResolveModuleRootForTagPrefix_ModulePathSuffix verifies tag prefixes can resolve nested modules via module-path suffix matching.
func TestResolveModuleRootForTagPrefix_ModulePathSuffix(t *testing.T) {
	root := t.TempDir()
	moduleRoot := filepath.Join(root, "ansi")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir module root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(moduleRoot, "go.mod"), []byte("module github.com/charmbracelet/x/ansi\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	resolved, modulePath, found, err := resolveModuleRootForTagPrefix(root, "x/ansi")
	if err != nil {
		t.Fatalf("resolveModuleRootForTagPrefix: %v", err)
	}
	if !found {
		t.Fatalf("expected module root match")
	}
	if resolved != moduleRoot {
		t.Fatalf("resolved root = %q, want %q", resolved, moduleRoot)
	}
	if modulePath != "github.com/charmbracelet/x/ansi" {
		t.Fatalf("module path = %q", modulePath)
	}
}

// TestShouldDisableWorkspaceForModuleRoot_ExcludedModule verifies nested module ingests disable an excluding ancestor workspace.
func TestShouldDisableWorkspaceForModuleRoot_ExcludedModule(t *testing.T) {
	root := t.TempDir()
	moduleRoot := filepath.Join(root, "ansi")
	otherRoot := filepath.Join(root, "editor")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir module root: %v", err)
	}
	if err := os.MkdirAll(otherRoot, 0o700); err != nil {
		t.Fatalf("mkdir other root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(root, "go.work"), []byte("go 1.24.0\n\nuse ./editor\n"), 0o600); err != nil {
		t.Fatalf("write go.work: %v", err)
	}
	disableWorkspace, err := shouldDisableWorkspaceForModuleRoot(root, moduleRoot, nil)
	if err != nil {
		t.Fatalf("shouldDisableWorkspaceForModuleRoot: %v", err)
	}
	if !disableWorkspace {
		t.Fatalf("expected workspace mode to be disabled")
	}
}

// TestShouldDisableWorkspaceForModuleRoot_ListedModule verifies listed modules keep workspace mode enabled.
func TestShouldDisableWorkspaceForModuleRoot_ListedModule(t *testing.T) {
	root := t.TempDir()
	moduleRoot := filepath.Join(root, "ansi")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir module root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(root, "go.work"), []byte("go 1.24.0\n\nuse ./ansi\n"), 0o600); err != nil {
		t.Fatalf("write go.work: %v", err)
	}
	disableWorkspace, err := shouldDisableWorkspaceForModuleRoot(root, moduleRoot, nil)
	if err != nil {
		t.Fatalf("shouldDisableWorkspaceForModuleRoot: %v", err)
	}
	if disableWorkspace {
		t.Fatalf("expected workspace mode to remain enabled")
	}
}

// TestShouldDisableWorkspaceForModuleRoot_AncestorOutsideRepo verifies parent workspaces above the repo root are still detected.
func TestShouldDisableWorkspaceForModuleRoot_AncestorOutsideRepo(t *testing.T) {
	parent := t.TempDir()
	repoRoot := filepath.Join(parent, "repo")
	moduleRoot := filepath.Join(repoRoot, "ansi")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir module root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(parent, "go.work"), []byte("go 1.24.0\n\nuse ./other\n"), 0o600); err != nil {
		t.Fatalf("write parent go.work: %v", err)
	}
	disableWorkspace, err := shouldDisableWorkspaceForModuleRoot(repoRoot, moduleRoot, nil)
	if err != nil {
		t.Fatalf("shouldDisableWorkspaceForModuleRoot: %v", err)
	}
	if !disableWorkspace {
		t.Fatalf("expected ancestor workspace above repo root to disable workspace mode")
	}
}

// TestGoToolEnvOverrides_DisableWorkspace verifies GOWORK is disabled for nested-module overrides.
func TestGoToolEnvOverrides_DisableWorkspace(t *testing.T) {
	overrides := goToolEnvOverrides(true)
	if overrides["GOWORK"] != "off" {
		t.Fatalf("GOWORK = %q, want off", overrides["GOWORK"])
	}
	if got := goToolEnvOverrides(false); got != nil {
		t.Fatalf("expected nil overrides when workspace mode stays enabled")
	}
}

// TestShouldPrefetchModuleDependencies_SingleLineLocalReplace verifies local filesystem replaces skip prefetch.
func TestShouldPrefetchModuleDependencies_SingleLineLocalReplace(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	goMod := "module example.com/test\n\ngo 1.26.0\n\nreplace example.com/dep => ../dep\n"
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte(goMod), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	shouldPrefetch, err := shouldPrefetchModuleDependencies(repoRoot, nil)
	if err != nil {
		t.Fatalf("shouldPrefetchModuleDependencies: %v", err)
	}
	if shouldPrefetch {
		t.Fatalf("expected local single-line replace to skip prefetch")
	}
}

// TestShouldPrefetchModuleDependencies_BlockLocalReplace verifies replace blocks with local targets skip prefetch.
func TestShouldPrefetchModuleDependencies_BlockLocalReplace(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	goMod := "module example.com/test\n\ngo 1.26.0\n\nreplace (\n\texample.com/dep => ../dep\n)\n"
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte(goMod), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	shouldPrefetch, err := shouldPrefetchModuleDependencies(repoRoot, nil)
	if err != nil {
		t.Fatalf("shouldPrefetchModuleDependencies: %v", err)
	}
	if shouldPrefetch {
		t.Fatalf("expected block local replace to skip prefetch")
	}
}

// TestShouldPrefetchModuleDependencies_RemoteReplace verifies module-version replaces still allow prefetch.
func TestShouldPrefetchModuleDependencies_RemoteReplace(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	goMod := "module example.com/test\n\ngo 1.26.0\n\nreplace example.com/dep => example.com/dep v1.2.3\n"
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte(goMod), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	shouldPrefetch, err := shouldPrefetchModuleDependencies(repoRoot, nil)
	if err != nil {
		t.Fatalf("shouldPrefetchModuleDependencies: %v", err)
	}
	if !shouldPrefetch {
		t.Fatalf("expected remote replace target to allow prefetch")
	}
}

// TestCollectGoFiles_SkipsDirectories verifies file discovery skips ignored dirs.
func TestCollectGoFiles_SkipsDirectories(t *testing.T) {
	root := t.TempDir()
	files := []string{
		filepath.Join(root, "main.go"),
		filepath.Join(root, "pkg", "pkg.go"),
		filepath.Join(root, "vendor", "vend.go"),
		filepath.Join(root, "testdata", "fixture.go"),
		filepath.Join(root, "nested", "nested.go"),
	}
	for _, file := range files {
		if err := os.MkdirAll(filepath.Dir(file), 0o700); err != nil {
			t.Fatalf("mkdir: %v", err)
		}
		if err := os.WriteFile(file, []byte("package main\n"), 0o600); err != nil {
			t.Fatalf("write file: %v", err)
		}
	}
	if err := os.WriteFile(filepath.Join(root, "nested", "go.mod"), []byte("module example.com/nested\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	found, err := collectGoFiles(root)
	if err != nil {
		t.Fatalf("collect go files: %v", err)
	}
	joined := strings.Join(found, ",")
	if !strings.Contains(joined, "main.go") || !strings.Contains(joined, "pkg.go") {
		t.Fatalf("expected main.go and pkg.go, got %v", found)
	}
	if strings.Contains(joined, "vendor") || strings.Contains(joined, "testdata") || strings.Contains(joined, "nested.go") {
		t.Fatalf("expected vendor/testdata/nested modules to be skipped, got %v", found)
	}
}

// TestUniqueIDs verifies ID de-duplication helpers.
func TestUniqueIDs(t *testing.T) {
	blocks := []core.Block{{ID: "a"}, {ID: "a"}, {ID: "b"}}
	packages := []core.Package{{ID: "p"}, {ID: ""}, {ID: "p2"}}
	projects := []core.Project{{ID: "x"}, {ID: "x"}, {ID: "y"}}

	if got := uniqueBlockIDs(blocks); len(got) != 2 {
		t.Fatalf("expected 2 block ids, got %d", len(got))
	}
	if got := uniquePackageIDs(packages); len(got) != 2 {
		t.Fatalf("expected 2 package ids, got %d", len(got))
	}
	if got := uniqueProjectIDs(projects); len(got) != 2 {
		t.Fatalf("expected 2 project ids, got %d", len(got))
	}
}

// TestResolveModels verifies model selection behavior.
func TestResolveModels(t *testing.T) {
	options := inspectOptions{}
	config := core.DefaultConfig()

	model := resolveSummaryModel(options, config)
	if model == "" {
		t.Fatalf("expected summary model to be resolved")
	}

	embedding := resolveEmbeddingModel(options, config)
	if embedding == "" {
		t.Fatalf("expected embedding model to be resolved")
	}
}

// TestResolveInspectDgraphTarget_Default verifies default addr resolution.
func TestResolveInspectDgraphTarget_Default(t *testing.T) {
	config := core.DefaultConfig()
	target, err := resolveInspectDgraphTarget(config, inspectOptions{})
	if err != nil {
		t.Fatalf("resolveInspectDgraphTarget: %v", err)
	}
	if target.Addr != config.Dgraph.Addr {
		t.Fatalf("addr = %q, want %q", target.Addr, config.Dgraph.Addr)
	}
}

// TestResolveInspectDgraphTarget_GraphRef verifies graph selection.
func TestResolveInspectDgraphTarget_GraphRef(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
	}
	target, err := resolveInspectDgraphTarget(config, inspectOptions{GraphRef: "graph-a"})
	if err != nil {
		t.Fatalf("resolveInspectDgraphTarget: %v", err)
	}
	if target.Addr != "localhost:9191" {
		t.Fatalf("addr = %q, want %q", target.Addr, "localhost:9191")
	}
}

// TestResolveInspectDgraphTarget_GraphMissing verifies missing graph errors.
func TestResolveInspectDgraphTarget_GraphMissing(t *testing.T) {
	config := core.DefaultConfig()
	_, err := resolveInspectDgraphTarget(config, inspectOptions{GraphRef: "missing"})
	if err == nil {
		t.Fatalf("expected missing graph error")
	}
}

// TestResolveInspectDgraphTarget_Conflict verifies conflicting overrides.
func TestResolveInspectDgraphTarget_Conflict(t *testing.T) {
	config := core.DefaultConfig()
	_, err := resolveInspectDgraphTarget(config, inspectOptions{
		GraphRef:   "local",
		DgraphAddr: "localhost:9191",
	})
	if err == nil {
		t.Fatalf("expected conflict error")
	}
}

// TestResolveGraphDgraphAddr_LocalMissing verifies local graph errors.
func TestResolveGraphDgraphAddr_LocalMissing(t *testing.T) {
	config := core.DefaultConfig()
	config.Dgraph.Addr = ""
	if _, err := resolveGraphDgraphAddr(config, "local"); err == nil {
		t.Fatalf("expected error for missing dgraph addr")
	}
}

// TestResolveGraphDgraphAddr_Hylla verifies backend mismatch errors.
func TestResolveGraphDgraphAddr_Hylla(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"remote": {Backend: "hylla", BaseURL: "https://example.com"},
	}
	if _, err := resolveGraphDgraphAddr(config, "remote"); err == nil {
		t.Fatalf("expected error for hylla backend")
	}
}

// TestResolveGraphDgraphAddr_MissingAddr verifies missing addr errors.
func TestResolveGraphDgraphAddr_MissingAddr(t *testing.T) {
	config := core.DefaultConfig()
	config.Dgraph.Addr = ""
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph"},
	}
	if _, err := resolveGraphDgraphAddr(config, "graph-a"); err == nil {
		t.Fatalf("expected error for missing dgraph addr")
	}
}

// TestResolveGraphDgraphAddr_EmptyRef verifies empty ref errors.
func TestResolveGraphDgraphAddr_EmptyRef(t *testing.T) {
	config := core.DefaultConfig()
	if _, err := resolveGraphDgraphAddr(config, " "); err == nil {
		t.Fatalf("expected error for empty graph ref")
	}
}

// TestResolveGraphDgraphAddr_NotFound verifies missing graph errors.
func TestResolveGraphDgraphAddr_NotFound(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
	}
	if _, err := resolveGraphDgraphAddr(config, "graph-b"); err == nil {
		t.Fatalf("expected error for missing graph")
	}
}

// TestDockerNameFromGraph verifies docker container naming.
func TestDockerNameFromGraph(t *testing.T) {
	if got := dockerNameFromGraph(""); got != defaultDgraphName {
		t.Fatalf("name = %q, want %q", got, defaultDgraphName)
	}
	if got := dockerNameFromGraph("graph-a"); got != "hylla-dgraph-graph-a" {
		t.Fatalf("name = %q, want %q", got, "hylla-dgraph-graph-a")
	}
	if got := dockerNameFromGraph("Graph A"); got != "hylla-dgraph-graph-a" {
		t.Fatalf("name = %q, want %q", got, "hylla-dgraph-graph-a")
	}
}

// TestResolveTimeout verifies timeout selection.
func TestResolveTimeout(t *testing.T) {
	config := core.DefaultConfig()
	config.Enrichment.Timeout = 10 * time.Second
	config.Embedding.Timeout = 20 * time.Second
	if resolveTimeout(config) != 20*time.Second {
		t.Fatalf("expected embedding timeout to win")
	}
}

// TestMaxInt64 verifies the max int64 sentinel.
func TestMaxInt64(t *testing.T) {
	if maxInt64() <= 0 {
		t.Fatalf("expected positive max int64")
	}
}

// TestBatchIDs verifies batch ID extraction.
func TestBatchIDs(t *testing.T) {
	batch := core.StructuralBatch{
		Blocks: []core.Block{{ID: "a"}, {ID: "b"}, {ID: "a"}},
		Packages: []core.Package{
			{ID: "p"},
		},
		Projects: []core.Project{
			{ID: "x"},
		},
	}
	blocks, packages, projects := batchIDs(batch)
	if len(blocks) != 2 || len(packages) != 1 || len(projects) != 1 {
		t.Fatalf("unexpected batch ids: %v %v %v", blocks, packages, projects)
	}
}

// TestRunInspect_NoGoFiles verifies early error when repo has no Go files.
func TestRunInspect_NoGoFiles(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "go.mod"), []byte("module example.com/test\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if _, err := runGit(contextBackground(), root, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(contextBackground(), root, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(contextBackground(), root, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(contextBackground(), root, "add", "go.mod"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(contextBackground(), root, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	storage := &stubStorage{
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	err := runner.runInspect(contextBackground(), []string{"--source-dir", root})
	if err == nil || !strings.Contains(err.Error(), "no Go files") {
		t.Fatalf("expected no Go files error, got %v", err)
	}
}

// TestRunInspect_InvalidRepo verifies invalid repo paths surface errors.
func TestRunInspect_InvalidRepo(t *testing.T) {
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))
	runner := &Runner{logger: &stubLogger{}, storage: &stubStorage{}, config: core.DefaultConfig()}
	err := runner.runInspect(contextBackground(), []string{"--source-dir", filepath.Join(t.TempDir(), "missing")})
	if err == nil || !strings.Contains(err.Error(), "stat repo dir") {
		t.Fatalf("expected stat error, got %v", err)
	}
}

// TestRunInspect_RemoteVersionSelection_RootMajorVersionUsesRootTags verifies root v2 modules accept root release tags during remote version selection.
func TestRunInspect_RemoteVersionSelection_RootMajorVersionUsesRootTags(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	restore := stubHTTPTransport(t, http.StatusNotFound, "")
	defer restore()

	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	runID := "inspect-root-v2-version"
	tempBase := t.TempDir()
	repoRoot := filepath.Join(tempBase, "ingest", runID, "repo")
	if err := os.MkdirAll(repoRoot, 0o755); err != nil {
		t.Fatalf("mkdir repo root: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init", "-b", "main"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module charm.land/project/v2\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add initial: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "v2.0.0"); err != nil {
		t.Fatalf("git tag v2.0.0: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("dev"), 0o600); err != nil {
		t.Fatalf("write readme: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add readme: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "dev"); err != nil {
		t.Fatalf("git commit dev: %v", err)
	}
	state := tempRepoState{
		SourceURL:  "https://github.com/acme/project.git",
		SourceID:   "github.com/acme/project",
		ArtifactID: "github.com/acme/project",
		UpdatedAt:  time.Now().UTC(),
	}
	if err := writeTempRepoState(filepath.Join(tempBase, "ingest", runID, "state.json"), state); err != nil {
		t.Fatalf("write temp repo state: %v", err)
	}

	config := core.DefaultConfig()
	config.Ingest.TempDir = tempBase
	runner := &Runner{logger: &stubLogger{}, storage: &stubStorage{}, config: config}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceURL:      "https://github.com/acme/project.git",
		Version:        "v2.0.0",
		RunID:          runID,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
}

// TestRunInspect_BranchBootstrapInheritedCommit_NoOp verifies inherited historical commits still run through the target branch ingest path.
func TestRunInspect_BranchBootstrapInheritedCommit_NoOp(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add initial: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "first"); err != nil {
		t.Fatalf("git commit first: %v", err)
	}
	firstCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse first: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("second"), 0o644); err != nil {
		t.Fatalf("write readme second: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add readme second: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("third"), 0o644); err != nil {
		t.Fatalf("write readme third: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add readme third: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "third"); err != nil {
		t.Fatalf("git commit third: %v", err)
	}
	thirdCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse third: %v", err)
	}
	firstCommit = strings.TrimSpace(firstCommit)
	secondCommit = strings.TrimSpace(secondCommit)
	thirdCommit = strings.TrimSpace(thirdCommit)

	const (
		repoID       = "example.com/repo"
		sourceBranch = "main"
		targetBranch = "feature/bootstrap"
	)
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			repoID: {
				index: core.ArtifactIndex{
					ArtifactID:    repoID,
					DefaultBranch: sourceBranch,
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: repoID, Branch: sourceBranch}, CurrentSnapshot: 3, LastProcessedCommit: thirdCommit, TargetCommit: thirdCommit},
					},
				},
				ok: true,
			},
		},
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoID + "@" + sourceBranch: {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: repoID, Branch: sourceBranch},
					CurrentSnapshot:      3,
					IngestSnapshot:       3,
					LastStructuralCommit: thirdCommit,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: firstCommit}, {VersionInt: 2, Commit: secondCommit}, {VersionInt: 3, Commit: thirdCommit}},
				},
				ok: true,
			},
		},
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     repoID,
		Branch:         targetBranch,
		Commit:         secondCommit,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if len(storage.copyBranchCalls) != 1 {
		t.Fatalf("expected one copy branch call, got %d", len(storage.copyBranchCalls))
	}
	if storage.copyBranchCalls[0].sourceRef.String() != repoID+"@"+sourceBranch {
		t.Fatalf("unexpected source ref: %s", storage.copyBranchCalls[0].sourceRef.String())
	}
	if storage.copyBranchCalls[0].targetRef.String() != repoID+"@"+targetBranch {
		t.Fatalf("unexpected target ref: %s", storage.copyBranchCalls[0].targetRef.String())
	}
	if storage.clearRunIDCalls != 1 {
		t.Fatalf("expected inherited historical commit to clear one staged run, got %d", storage.clearRunIDCalls)
	}
}

// TestRunInspect_ExplicitBranchWithoutCommit_UsesBranchHead verifies explicit branch inspect runs target the branch head even when the checkout remains on main.
func TestRunInspect_ExplicitBranchWithoutCommit_UsesBranchHead(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	ctx := context.Background()
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "init", "-b", "main"); err != nil {
		if _, fallbackErr := runGit(ctx, repoRoot, "init"); fallbackErr != nil {
			t.Fatalf("git init: %v", err)
		}
		if _, fallbackErr := runGit(ctx, repoRoot, "branch", "-m", "main"); fallbackErr != nil {
			t.Fatalf("git branch -m main fallback: %v", fallbackErr)
		}
	}
	if _, err := runGit(ctx, repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	mainCommit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse main: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "checkout", "-b", "feature/bootstrap"); err != nil {
		t.Fatalf("git checkout feature/bootstrap: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "branch.go"), []byte("package main\n\nconst branchOnly = true\n"), 0o644); err != nil {
		t.Fatalf("write branch.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "branch.go"); err != nil {
		t.Fatalf("git add branch.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "commit", "-m", "branch"); err != nil {
		t.Fatalf("git commit branch: %v", err)
	}
	branchCommit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse branch: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}

	const repoID = "example.com/repo"
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			repoID: {
				index: core.ArtifactIndex{
					ArtifactID:    repoID,
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: repoID, Branch: "main"}, CurrentSnapshot: 1, LastProcessedCommit: strings.TrimSpace(mainCommit), TargetCommit: strings.TrimSpace(mainCommit)},
					},
				},
				ok: true,
			},
		},
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoID + "@main": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: repoID, Branch: "main"},
					CurrentSnapshot:      1,
					IngestSnapshot:       1,
					LastStructuralCommit: strings.TrimSpace(mainCommit),
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: strings.TrimSpace(mainCommit)}},
				},
				ok: true,
			},
		},
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(ctx, inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     repoID,
		Branch:         "feature/bootstrap",
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if storage.upsertRepoMetadata.LastStructuralCommit != strings.TrimSpace(branchCommit) {
		t.Fatalf("last structural commit = %q, want %q", storage.upsertRepoMetadata.LastStructuralCommit, strings.TrimSpace(branchCommit))
	}
	if storage.upsertRepoMetadata.IngestSnapshot != 2 {
		t.Fatalf("ingest snapshot = %d, want 2", storage.upsertRepoMetadata.IngestSnapshot)
	}
	foundBranchFile := false
	for _, block := range storage.writeStructuralBatch.Blocks {
		if block.FilePath == "branch.go" {
			foundBranchFile = true
			break
		}
	}
	if !foundBranchFile {
		t.Fatalf("expected structural batch to include branch.go, got %+v", storage.writeStructuralBatch.Blocks)
	}
}

// TestRunInspect_BranchBootstrapFailure_RollsBackTargetBranch verifies failed inspect runs do not leave copied branch baselines behind.
func TestRunInspect_BranchBootstrapFailure_RollsBackTargetBranch(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	ctx := context.Background()
	repoRoot := initGitRepo(t)
	mainCommit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse main: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "checkout", "-b", "feature/bootstrap"); err != nil {
		t.Fatalf("git checkout feature/bootstrap: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "branch.go"), []byte("package main\n\nconst branchOnly = true\n"), 0o644); err != nil {
		t.Fatalf("write branch.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "branch.go"); err != nil {
		t.Fatalf("git add branch.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "commit", "-m", "branch"); err != nil {
		t.Fatalf("git commit branch: %v", err)
	}
	branchCommit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse branch: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}
	const (
		repoID       = "example.com/repo"
		sourceBranch = "main"
		targetBranch = "feature/bootstrap"
	)
	storage := &stubStorage{
		installErr: fmt.Errorf("install schema: boom"),
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			repoID: {
				index: core.ArtifactIndex{
					ArtifactID:    repoID,
					DefaultBranch: sourceBranch,
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: repoID, Branch: sourceBranch}, CurrentSnapshot: 1, LastProcessedCommit: strings.TrimSpace(mainCommit), TargetCommit: strings.TrimSpace(mainCommit)},
					},
				},
				ok: true,
			},
		},
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoID + "@main": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: repoID, Branch: sourceBranch},
					CurrentSnapshot:      1,
					IngestSnapshot:       1,
					LastStructuralCommit: strings.TrimSpace(mainCommit),
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: strings.TrimSpace(mainCommit)}},
				},
				ok: true,
			},
		},
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	err = runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     repoID,
		Branch:         targetBranch,
		Commit:         strings.TrimSpace(branchCommit),
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	})
	if err == nil || !strings.Contains(err.Error(), "install schema: boom") {
		t.Fatalf("expected install schema failure, got %v", err)
	}
	if len(storage.copyBranchCalls) != 1 {
		t.Fatalf("expected one copy branch call, got %d", len(storage.copyBranchCalls))
	}
	if len(storage.deleteBranchCalls) != 1 {
		t.Fatalf("expected one rollback delete branch call, got %d", len(storage.deleteBranchCalls))
	}
	if storage.deleteBranchCalls[0].String() != repoID+"@"+targetBranch {
		t.Fatalf("delete branch call = %s, want %s", storage.deleteBranchCalls[0].String(), repoID+"@"+targetBranch)
	}
}

// TestShouldNoOpAfterBranchBootstrap_ResumeEnrichmentSkipsNoOp verifies incomplete full enrichment does not get dropped as a bootstrap no-op.
func TestShouldNoOpAfterBranchBootstrap_ResumeEnrichmentSkipsNoOp(t *testing.T) {
	const commit = "abc1234"
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: commit,
		LastEnrichmentCommit: "older5678",
		EnrichmentStatus:     core.EnrichmentStatusRunning,
		IngestSnapshot:       3,
		IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 3, Commit: commit}},
	}
	if shouldNoOpAfterBranchBootstrap(metadata, core.EnrichmentModeFull, commit) {
		t.Fatalf("expected incomplete full enrichment to skip bootstrap no-op")
	}
}

// TestShouldNoOpAfterBranchBootstrap_StructuralOnlyNoOps verifies copied structural commits no-op when no enrichment resume is needed.
func TestShouldNoOpAfterBranchBootstrap_StructuralOnlyNoOps(t *testing.T) {
	const commit = "abc1234"
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: commit,
		IngestSnapshot:       2,
		IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 2, Commit: commit}},
	}
	if !shouldNoOpAfterBranchBootstrap(metadata, core.EnrichmentModeStructuralOnly, commit) {
		t.Fatalf("expected structural-only bootstrap copy to no-op")
	}
}

// TestShouldNoOpAfterBranchBootstrap_InheritedHistoricalCommitNoOps verifies copied historical commits remain reusable on the target branch.
func TestShouldNoOpAfterBranchBootstrap_InheritedHistoricalCommitNoOps(t *testing.T) {
	const currentCommit = "c3"
	const inheritedCommit = "c2"
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: currentCommit,
		IngestSnapshot:       3,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "c1"},
			{VersionInt: 2, Commit: inheritedCommit},
			{VersionInt: 3, Commit: currentCommit},
		},
	}
	if !shouldNoOpAfterBranchBootstrap(metadata, core.EnrichmentModeStructuralOnly, inheritedCommit) {
		t.Fatalf("expected inherited historical structural commit to no-op")
	}
}

// TestRunInspect_BackfillStructuralOnly_SkipsActivation verifies backfill inspect runs preserve active metadata when activation is skipped.
func TestRunInspect_BackfillStructuralOnly_SkipsActivation(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add initial: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "first"); err != nil {
		t.Fatalf("git commit first: %v", err)
	}
	firstCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse first: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("second"), 0o644); err != nil {
		t.Fatalf("write readme second: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add readme second: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("third"), 0o644); err != nil {
		t.Fatalf("write readme third: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add readme third: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "third"); err != nil {
		t.Fatalf("git commit third: %v", err)
	}
	thirdCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse third: %v", err)
	}
	firstCommit = strings.TrimSpace(firstCommit)
	secondCommit = strings.TrimSpace(secondCommit)
	thirdCommit = strings.TrimSpace(thirdCommit)

	repoRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoRef.String(): {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          repoRef,
					CurrentSnapshot:      2,
					SnapshotLedger:       []core.SnapshotEntry{{VersionInt: 1, Commit: firstCommit}, {VersionInt: 2, Commit: thirdCommit}},
					IngestSnapshot:       2,
					LastStructuralCommit: thirdCommit,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: firstCommit}, {VersionInt: 2, Commit: thirdCommit}},
					SummaryAvailable:     true,
					EmbeddingMode:        core.EmbeddingModeSummaryContentDocstring,
				},
				ok: true,
			},
		},
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		Commit:         secondCommit,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if storage.upsertRepoMetadata.CurrentSnapshot != 2 {
		t.Fatalf("expected current snapshot to remain 2 for backfill inspect, got %d", storage.upsertRepoMetadata.CurrentSnapshot)
	}
	if !storage.upsertRepoMetadata.SummaryAvailable {
		t.Fatalf("expected summary availability to be preserved for non-activated inspect backfill")
	}
	if storage.upsertRepoMetadata.EmbeddingMode != core.EmbeddingModeSummaryContentDocstring {
		t.Fatalf("expected embedding mode to be preserved for non-activated inspect backfill")
	}
	if storage.clearRunIDCalls != 1 {
		t.Fatalf("expected one ClearRunID call, got %d", storage.clearRunIDCalls)
	}
}

// TestRunInspect_DuplicateCommitRefreshesMetadata verifies duplicate same-commit full ingests refresh version metadata instead of failing.
func TestRunInspect_DuplicateCommitRefreshesMetadata(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.26.0\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add initial: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit initial: %v", err)
	}
	commit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	commit = strings.TrimSpace(commit)
	if _, err := runGit(context.Background(), repoRoot, "tag", "v0.1.0", commit); err != nil {
		t.Fatalf("git tag: %v", err)
	}

	repoRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoRef.String(): {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          repoRef,
					CurrentSnapshot:      2,
					IngestSnapshot:       2,
					LastStructuralCommit: commit,
					LastEnrichmentCommit: commit,
					EnrichmentStatus:     core.EnrichmentStatusComplete,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 2, Commit: commit}},
				},
				ok: true,
			},
		},
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		Commit:         commit,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeFull,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if storage.upsertRepoMetadata.ModuleVersion != "v0.1.0" {
		t.Fatalf("module version = %q, want v0.1.0", storage.upsertRepoMetadata.ModuleVersion)
	}
	if storage.upsertRepoMetadata.LatestTag != "v0.1.0" {
		t.Fatalf("latest tag = %q, want v0.1.0", storage.upsertRepoMetadata.LatestTag)
	}
	if storage.upsertRepoMetadata.GitDescribe != "v0.1.0" {
		t.Fatalf("git describe = %q, want v0.1.0", storage.upsertRepoMetadata.GitDescribe)
	}
}

// TestRunInspect_LocalRepoWithGitHubOrigin_KeepsLocalFlow verifies local source-dir ingests do not enter remote version-selection logic when a GitHub origin is present.
func TestRunInspect_LocalRepoWithGitHubOrigin_KeepsLocalFlow(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.26.0\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "remote", "add", "origin", "https://github.com/charmbracelet/fang.git"); err != nil {
		t.Fatalf("git remote add origin: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	commit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	commit = strings.TrimSpace(commit)

	storage := &stubStorage{}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     "example.com/repo",
		Branch:         "main",
		Commit:         commit,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if storage.upsertRepoMetadata.ArtifactRef.String() != "example.com/repo@main" {
		t.Fatalf("artifact ref = %q", storage.upsertRepoMetadata.ArtifactRef.String())
	}
}

// TestRunInspect_PersistsRepoSummaryDocs verifies inspect stores README and other top-level markdown docs in artifact metadata.
func TestRunInspect_PersistsRepoSummaryDocs(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.26.0\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("# Example\n\nReadme body."), 0o644); err != nil {
		t.Fatalf("write README.md: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "ARCHITECTURE.md"), []byte("Architecture body."), 0o644); err != nil {
		t.Fatalf("write ARCHITECTURE.md: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go", "README.md", "ARCHITECTURE.md"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	commit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	commit = strings.TrimSpace(commit)

	storage := &stubStorage{}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     "example.com/repo",
		Branch:         "main",
		Commit:         commit,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if storage.upsertRepoMetadata.ReadmeMarkdown != "# Example\n\nReadme body." {
		t.Fatalf("ReadmeMarkdown = %q", storage.upsertRepoMetadata.ReadmeMarkdown)
	}
	if !strings.Contains(storage.upsertRepoMetadata.TopLevelMarkdownDocs, "ARCHITECTURE.md") {
		t.Fatalf("TopLevelMarkdownDocs = %q", storage.upsertRepoMetadata.TopLevelMarkdownDocs)
	}
}

// TestRunInspect_DuplicateCommitRefreshesMetadata_NestedModule verifies duplicate same-commit refresh keeps nested module version metadata scoped to the nested artifact.
func TestRunInspect_DuplicateCommitRefreshesMetadata_NestedModule(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := initNestedModuleGitRepo(t)
	commit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	commit = strings.TrimSpace(commit)
	if _, err := runGit(context.Background(), repoRoot, "tag", "v0.1.0", commit); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "codec/v0.2.0", commit); err != nil {
		t.Fatalf("git tag codec/v0.2.0: %v", err)
	}

	const artifactID = "github.com/acme/project/codec"
	repoRef := core.ArtifactRef{ArtifactID: artifactID, Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoRef.String(): {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          repoRef,
					CurrentSnapshot:      3,
					IngestSnapshot:       3,
					LastStructuralCommit: commit,
					LastEnrichmentCommit: commit,
					EnrichmentStatus:     core.EnrichmentStatusComplete,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 3, Commit: commit}},
				},
				ok: true,
			},
		},
	}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      filepath.Join(repoRoot, "codec"),
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		Commit:         commit,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeFull,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}
	if storage.upsertRepoMetadata.ModuleVersion != "v0.2.0" {
		t.Fatalf("module version = %q, want v0.2.0", storage.upsertRepoMetadata.ModuleVersion)
	}
	if storage.upsertRepoMetadata.LatestTag != "codec/v0.2.0" {
		t.Fatalf("latest tag = %q, want codec/v0.2.0", storage.upsertRepoMetadata.LatestTag)
	}
	if storage.upsertRepoMetadata.LatestRelease != "" {
		t.Fatalf("latest release = %q, want empty", storage.upsertRepoMetadata.LatestRelease)
	}
	if storage.upsertRepoMetadata.GitDescribe != "codec/v0.2.0" {
		t.Fatalf("git describe = %q, want codec/v0.2.0", storage.upsertRepoMetadata.GitDescribe)
	}
}

// TestRunInspectEnrichment_MissingDgraph verifies early Dgraph error.
func TestRunInspectEnrichment_MissingDgraph(t *testing.T) {
	runner := &Runner{logger: &stubLogger{}, storage: nil, config: core.Config{}}
	_, _, err := runner.runInspectEnrichment(contextBackground(), structuralRequest(), core.StructuralBatch{}, inspectOptions{}, inspectDgraphTarget{}, nil, true, false, runner.logger, core.EnrichmentModeFull)
	if err == nil || !strings.Contains(err.Error(), "dgraph address") {
		t.Fatalf("expected dgraph address error, got %v", err)
	}
}

// TestRunInspectEnrichment_NilRunner verifies nil runner handling.
func TestRunInspectEnrichment_NilRunner(t *testing.T) {
	var runner *Runner
	_, _, err := runner.runInspectEnrichment(contextBackground(), structuralRequest(), core.StructuralBatch{}, inspectOptions{}, inspectDgraphTarget{}, nil, true, false, &stubLogger{}, core.EnrichmentModeFull)
	if err == nil || !strings.Contains(err.Error(), "runner is nil") {
		t.Fatalf("expected runner nil error, got %v", err)
	}
}

// TestEmbeddingsOnlySummaryDegradePort_CopyForwardSkipsEmbedder verifies the shared scheduler can reuse unchanged embeddings without new embedding calls when embeddings-only mode supplies the degrade adapter.
func TestEmbeddingsOnlySummaryDegradePort_CopyForwardSkipsEmbedder(t *testing.T) {
	t.Parallel()

	const blockID = "example.com/repo/Run"
	repoRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}
	input := core.EnrichmentInput{
		ID:        blockID,
		NodeType:  core.EnrichmentNodeBlock,
		BlockKind: core.BlockKindFunc,
		SCCID:     "scc-1",
		Content:   "func Run() {}",
		Docstring: "Run executes the repo.",
	}
	digest, err := enrichment.InputDigest(core.EnrichmentNodeBlock, input.BlockKind, string(input.BlockKind), input.Content, input.Docstring, nil, nil, nil)
	if err != nil {
		t.Fatalf("InputDigest: %v", err)
	}
	storage := &stubStorage{
		previousSnapshot: 1,
		loadBlockEnrichmentInputs: map[string]core.EnrichmentInput{
			blockID: input,
		},
		lookupEnrichmentSnapshots: map[string]core.EnrichmentSnapshot{
			blockID: {
				ID:                    blockID,
				Summary:               "existing summary",
				SummaryEmbedding:      []float32{1},
				ContentEmbedding:      []float32{2},
				DocstringEmbedding:    []float32{3},
				DocstringAccuracy:     core.DocstringAccuracyAccurate,
				DocstringCompleteness: core.DocstringCompletenessComplete,
				Enriched:              true,
			},
		},
		ledgerLatestTask: core.IngestTask{
			ArtifactRef:  repoRef,
			TargetID:     blockID,
			VersionStart: 1,
			InputDigest:  digest,
		},
		ledgerLatestTaskOK: true,
	}
	embedder := &recordingEnrichmentPort{
		embedResult: core.EmbeddingResult{Vectors: [][]float32{{9}, {8}}},
	}
	service, err := enrichment.NewService(storage, storage, nil, embedder, nil, testStructuredModelAllowlist(), &stubLogger{})
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}
	req := enrichment.Request{
		ArtifactRef:             repoRef,
		RunID:                   "run-1",
		VersionStart:            2,
		SummaryProvider:         "openai",
		SummaryInterface:        "fantasy",
		SummaryVersion:          "test",
		SummaryModel:            "gpt-4o-mini-2024-07-18",
		EmbeddingModel:          "text-embedding-3-small",
		EmbeddingDimensions:     3,
		EmbeddingRetryMax:       0,
		EmbeddingBudgetCalls:    10,
		EmbeddingBudgetInputs:   10,
		EmbeddingMaxInputTokens: 8192,
		EmbeddingChunkTokens:    2048,
		EmbeddingOversizePolicy: core.EmbeddingOversizePolicyChunkAverage,
	}
	if err := service.CreateTasks(context.Background(), enrichment.CreateTasksRequest{
		ArtifactRef:  repoRef,
		RunID:        req.RunID,
		VersionStart: req.VersionStart,
		BlockIDs:     []string{blockID},
	}); err != nil {
		t.Fatalf("CreateTasks: %v", err)
	}
	if _, err := service.RunEmbeddingsOnly(context.Background(), req); err != nil {
		t.Fatalf("RunEmbeddingsOnly: %v", err)
	}
	if embedder.embedCalls != 0 {
		t.Fatalf("expected unchanged embeddings-only run to avoid fresh embedding calls, got %d", embedder.embedCalls)
	}
	if len(storage.writeEnrichmentUpdates) != 1 {
		t.Fatalf("expected one copy-forward update, got %d", len(storage.writeEnrichmentUpdates))
	}
	update := storage.writeEnrichmentUpdates[0]
	if update.Summary != "existing summary" {
		t.Fatalf("summary = %q, want existing summary", update.Summary)
	}
	if len(update.ContentEmbedding) != 1 || update.ContentEmbedding[0] != 2 {
		t.Fatalf("content embedding = %#v, want prior snapshot embedding", update.ContentEmbedding)
	}
	if len(update.DocstringEmbedding) != 1 || update.DocstringEmbedding[0] != 3 {
		t.Fatalf("docstring embedding = %#v, want prior snapshot embedding", update.DocstringEmbedding)
	}
}

// TestRunInspectEnrichment_EmbeddingsOnlyUsesSharedPostStructural verifies inspect embeddings-only mode routes through the shared post-structural helper.
func TestRunInspectEnrichment_EmbeddingsOnlyUsesSharedPostStructural(t *testing.T) {
	original := runEmbeddingsOnlyWithSharedPostStructuralForCLI
	defer func() {
		runEmbeddingsOnlyWithSharedPostStructuralForCLI = original
	}()
	called := false
	runEmbeddingsOnlyWithSharedPostStructuralForCLI = func(_ context.Context, _ ports.StoragePort, dgraphAddr string, _ ports.Logger, _ core.Config, req structural.Request, embeddingModel string, blockIDs, packageIDs, projectIDs []string, _ core.ProgressReporter) (core.LLMRunReport, error) {
		called = true
		if dgraphAddr != "localhost:9080" {
			t.Fatalf("dgraphAddr = %q, want localhost:9080", dgraphAddr)
		}
		if embeddingModel == "" {
			t.Fatalf("expected embedding model to be resolved")
		}
		if req.ArtifactRef.ArtifactID == "" {
			t.Fatalf("expected artifact ref to be preserved")
		}
		if len(blockIDs) != 0 || len(packageIDs) != 0 || len(projectIDs) != 0 {
			t.Fatalf("expected empty IDs for empty batch, got %v %v %v", blockIDs, packageIDs, projectIDs)
		}
		return core.LLMRunReport{}, nil
	}

	config := core.DefaultConfig()
	config.Dgraph.Addr = "localhost:9080"
	storage := &stubStorage{}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: config}
	_, _, err := runner.runInspectEnrichment(contextBackground(), structuralRequest(), core.StructuralBatch{}, inspectOptions{}, inspectDgraphTarget{Addr: "localhost:9080"}, storage, false, false, runner.logger, core.EnrichmentModeEmbeddingsOnly)
	if err != nil {
		t.Fatalf("runInspectEnrichment: %v", err)
	}
	if !called {
		t.Fatalf("expected embeddings-only inspect path to use shared post-structural helper")
	}
}

// TestRunInspectEnrichment_InvalidSummaryProvider verifies summary provider errors surface.
func TestRunInspectEnrichment_InvalidSummaryProvider(t *testing.T) {
	config := core.DefaultConfig()
	config.Dgraph.Addr = "localhost:9080"
	config.Providers = core.ProviderRegistry{
		"embedding": {
			Driver:  providerDriverFantasy,
			Type:    providerTypeOpenAICompat,
			BaseURL: "https://example.com/v1",
		},
	}
	config.Enrichment.ProviderRef = "missing"
	config.Embedding.ProviderRef = "embedding"
	storage := &stubStorage{}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: config}
	_, _, err := runner.runInspectEnrichment(contextBackground(), structuralRequest(), core.StructuralBatch{}, inspectOptions{}, inspectDgraphTarget{Addr: "localhost:9080"}, storage, true, false, runner.logger, core.EnrichmentModeFull)
	if err == nil || !strings.Contains(err.Error(), "summary provider_ref") {
		t.Fatalf("expected summary provider_ref error, got %v", err)
	}
}

// TestRunInspectEnrichment_MissingEmbeddingProvider verifies embedding provider errors surface.
func TestRunInspectEnrichment_MissingEmbeddingProvider(t *testing.T) {
	config := core.DefaultConfig()
	config.Dgraph.Addr = "localhost:9080"
	config.Providers = core.ProviderRegistry{
		"summary": {
			Driver:  providerDriverFantasy,
			Type:    providerTypeOpenAICompat,
			BaseURL: "https://example.com/v1",
		},
	}
	config.Enrichment.ProviderRef = "summary"
	config.Embedding.ProviderRef = "missing"
	storage := &stubStorage{}
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: config}
	_, _, err := runner.runInspectEnrichment(contextBackground(), structuralRequest(), core.StructuralBatch{}, inspectOptions{}, inspectDgraphTarget{Addr: "localhost:9080"}, storage, true, false, runner.logger, core.EnrichmentModeFull)
	if err == nil || !strings.Contains(err.Error(), "provider_ref") {
		t.Fatalf("expected provider_ref error, got %v", err)
	}
}

// TestResolveSummaryModel_Overrides verifies summary model resolution precedence.
func TestResolveSummaryModel_Overrides(t *testing.T) {
	config := core.DefaultConfig()
	config.Enrichment.Model = "custom-model"
	if model := resolveSummaryModel(inspectOptions{SummaryModel: "override"}, config); model != "override" {
		t.Fatalf("expected override model, got %q", model)
	}
	if model := resolveSummaryModel(inspectOptions{}, config); model != "custom-model" {
		t.Fatalf("expected config model, got %q", model)
	}
}

// recordingEnrichmentPort captures embed invocations for post-structural tests.
type recordingEnrichmentPort struct {
	embedCalls  int
	embedResult core.EmbeddingResult
}

// Summarize rejects unexpected summary calls for the recording port.
func (p *recordingEnrichmentPort) Summarize(_ context.Context, _ core.SummaryRequest) (core.SummaryResult, error) {
	return core.SummaryResult{}, fmt.Errorf("recording enrichment port does not summarize")
}

// Embed records one embedding call and returns the configured result.
func (p *recordingEnrichmentPort) Embed(_ context.Context, _ core.EmbeddingRequest) (core.EmbeddingResult, error) {
	p.embedCalls++
	return p.embedResult, nil
}

// TestResolveEmbeddingModel_Overrides verifies embedding model resolution precedence.
func TestResolveEmbeddingModel_Overrides(t *testing.T) {
	config := core.DefaultConfig()
	config.Embedding.Model = "embed-default"
	if model := resolveEmbeddingModel(inspectOptions{EmbeddingModel: "embed-override"}, config); model != "embed-override" {
		t.Fatalf("expected embedding override, got %q", model)
	}
	if model := resolveEmbeddingModel(inspectOptions{}, config); model != "embed-default" {
		t.Fatalf("expected embedding config model, got %q", model)
	}
}
