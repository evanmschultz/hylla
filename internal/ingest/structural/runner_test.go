package structural

import (
	"context"
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing"
	"github.com/go-git/go-git/v5/plumbing/object"

	"github.com/evanmschultz/hylla/internal/adapters/git/gogit"
	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"github.com/evanmschultz/hylla/internal/testutil"
)

// TestDefinitionChangedGoFiles verifies rename-only diffs do not mark definitions as changed.
func TestDefinitionChangedGoFiles(t *testing.T) {
	repoRoot := filepath.Join(string(os.PathSeparator), "repo")
	tests := []struct {
		name string
		diff core.Diff
		want map[string]struct{}
	}{
		{
			name: "rename without content change",
			diff: core.Diff{
				Changes: []core.DiffChange{
					{
						Path:           "renamed.go",
						OldPath:        "original.go",
						Kind:           core.DiffChangeRename,
						ContentChanged: false,
					},
				},
			},
			want: map[string]struct{}{},
		},
		{
			name: "rename with content change",
			diff: core.Diff{
				Changes: []core.DiffChange{
					{
						Path:           "renamed.go",
						OldPath:        "original.go",
						Kind:           core.DiffChangeRename,
						ContentChanged: true,
					},
				},
			},
			want: map[string]struct{}{
				filepath.Join(repoRoot, "renamed.go"): {},
			},
		},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			got := definitionChangedGoFiles(repoRoot, test.diff)
			if len(got) != len(test.want) {
				t.Fatalf("expected %d paths, got %d", len(test.want), len(got))
			}
			for _, path := range got {
				if _, ok := test.want[path]; !ok {
					t.Fatalf("unexpected path %q", path)
				}
			}
		})
	}
}

// TestDiffGoFiles_SkipsNestedModulePaths verifies parent-artifact diff planning excludes files under nested module roots.
func TestDiffGoFiles_SkipsNestedModulePaths(t *testing.T) {
	repoRoot := t.TempDir()
	nestedRoot := filepath.Join(repoRoot, "nested")
	if err := os.MkdirAll(nestedRoot, 0o700); err != nil {
		t.Fatalf("mkdir nested root: %v", err)
	}
	if err := os.WriteFile(filepath.Join(nestedRoot, "go.mod"), []byte("module example.com/nested\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	diff := core.Diff{
		Changes: []core.DiffChange{
			{Path: "main.go", Kind: core.DiffChangeModify, ContentChanged: true},
			{Path: "nested/nested.go", Kind: core.DiffChangeModify, ContentChanged: true},
			{Path: "nested/deleted.go", Kind: core.DiffChangeDelete},
		},
	}
	wantRoot := filepath.Join(repoRoot, "main.go")

	changed := changedGoFiles(repoRoot, diff)
	if len(changed) != 1 || changed[0] != wantRoot {
		t.Fatalf("changedGoFiles() = %v, want [%s]", changed, wantRoot)
	}

	definitionChanged := definitionChangedGoFiles(repoRoot, diff)
	if len(definitionChanged) != 1 || definitionChanged[0] != wantRoot {
		t.Fatalf("definitionChangedGoFiles() = %v, want [%s]", definitionChanged, wantRoot)
	}

	deleted := deletedGoFiles(repoRoot, diff)
	if len(deleted) != 0 {
		t.Fatalf("deletedGoFiles() = %v, want []", deleted)
	}
}

// TestDeletedGoFiles_SkipsRemovedNestedModule verifies old nested-module files stay excluded even after the nested go.mod was deleted.
func TestDeletedGoFiles_SkipsRemovedNestedModule(t *testing.T) {
	repoRoot := t.TempDir()
	diff := core.Diff{
		Changes: []core.DiffChange{
			{Path: "main.go", Kind: core.DiffChangeDelete},
			{Path: "nested/go.mod", Kind: core.DiffChangeDelete},
			{Path: "nested/obsolete.go", Kind: core.DiffChangeDelete},
		},
	}
	wantRoot := filepath.Join(repoRoot, "main.go")

	deleted := deletedGoFiles(repoRoot, diff)
	if len(deleted) != 1 || deleted[0] != wantRoot {
		t.Fatalf("deletedGoFiles() = %v, want [%s]", deleted, wantRoot)
	}

	definitionClosed := definitionClosedGoFiles(repoRoot, diff)
	if len(definitionClosed) != 1 || definitionClosed[0] != wantRoot {
		t.Fatalf("definitionClosedGoFiles() = %v, want [%s]", definitionClosed, wantRoot)
	}
}

// TestDeletedGoFiles_SkipsRenamedNestedModule verifies old nested-module files stay excluded when the nested module root is renamed away.
func TestDeletedGoFiles_SkipsRenamedNestedModule(t *testing.T) {
	repoRoot := t.TempDir()
	diff := core.Diff{
		Changes: []core.DiffChange{
			{Path: "main.go", Kind: core.DiffChangeDelete},
			{Path: "archived/go.mod", OldPath: "nested/go.mod", Kind: core.DiffChangeRename, ContentChanged: true},
			{Path: "archived/obsolete.go", OldPath: "nested/obsolete.go", Kind: core.DiffChangeRename, ContentChanged: true},
		},
	}
	wantRoot := filepath.Join(repoRoot, "main.go")

	deleted := deletedGoFiles(repoRoot, diff)
	if len(deleted) != 1 || deleted[0] != wantRoot {
		t.Fatalf("deletedGoFiles() = %v, want [%s]", deleted, wantRoot)
	}

	definitionClosed := definitionClosedGoFiles(repoRoot, diff)
	if len(definitionClosed) != 1 || definitionClosed[0] != wantRoot {
		t.Fatalf("definitionClosedGoFiles() = %v, want [%s]", definitionClosed, wantRoot)
	}
}

// TestRunner_IngestRange_RenameAcrossPackage_ClosesDefinition verifies cross-package renames close definitions.
func TestRunner_IngestRange_RenameAcrossPackage_ClosesDefinition(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraphRunner(t)
	schema := loadSchemaRunner(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	repo := initRepoRunner(t, repoDir)

	pkg1Dir := filepath.Join(repoDir, "pkg1")
	if err := os.MkdirAll(pkg1Dir, 0o700); err != nil {
		t.Fatalf("mkdir pkg1: %v", err)
	}
	fileA := filepath.Join(pkg1Dir, "run.go")
	writeFileRunner(t, repoDir, filepath.Join("pkg1", "run.go"), "package pkg1\n\nfunc Run() {}\n")
	hash1 := commitAllRunner(t, repo, "first commit")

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
		Version:         core.VersionInterval{Start: 1, End: maxInt64Runner()},
		Commit:          hash1.String(),
		FilePaths:       []string{fileA},
		DefinitionPaths: []string{fileA},
	}
	if err := service.Ingest(ctx, req1); err != nil {
		t.Fatalf("ingest v1: %v", err)
	}

	pkg2Dir := filepath.Join(repoDir, "pkg2")
	if err := os.MkdirAll(pkg2Dir, 0o700); err != nil {
		t.Fatalf("mkdir pkg2: %v", err)
	}
	fileB := filepath.Join(pkg2Dir, "run.go")
	if err := os.Rename(fileA, fileB); err != nil {
		t.Fatalf("rename file: %v", err)
	}
	hash2 := commitAllRunner(t, repo, "second commit")

	diffClient := gogit.New()
	runner, err := NewRunner(diffClient, service)
	if err != nil {
		t.Fatalf("new runner: %v", err)
	}
	req2 := Request{
		ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:       "run-2",
		Version:     core.VersionInterval{Start: 2, End: maxInt64Runner()},
		Commit:      hash2.String(),
	}
	if err := runner.IngestRange(ctx, repoDir, hash1.String(), hash2.String(), req2); err != nil {
		t.Fatalf("ingest range: %v", err)
	}

	oldPkg, err := lspClient.PackageInfo(ctx, fileURIForRunner(fileA))
	if err != nil {
		t.Fatalf("package info old: %v", err)
	}
	oldID := golang.BuildID(oldPkg.ImportPath, golang.Definition{Name: "Run"})
	oldNodes := fetchBlocksByIDRunner(t, client, oldID)
	assertDefinitionEndRunner(t, oldNodes, 1, 1)

	newPkg, err := lspClient.PackageInfo(ctx, fileURIForRunner(fileB))
	if err != nil {
		t.Fatalf("package info new: %v", err)
	}
	newID := golang.BuildID(newPkg.ImportPath, golang.Definition{Name: "Run"})
	newNodes := fetchBlocksByIDRunner(t, client, newID)
	assertDefinitionEndRunner(t, newNodes, 2, maxInt64Runner())
}

// TestRunner_IngestRange_Smoke verifies diff planning with real git history.
func TestRunner_IngestRange_Smoke(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraphRunner(t)
	schema := loadSchemaRunner(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	repo := initRepoRunner(t, repoDir)

	writeFileRunner(t, repoDir, "main.go", "package main\n\nfunc Run() {}\n")
	hash1 := commitAllRunner(t, repo, "first commit")

	if err := os.Rename(filepath.Join(repoDir, "main.go"), filepath.Join(repoDir, "renamed.go")); err != nil {
		t.Fatalf("rename file: %v", err)
	}
	hash2 := commitAllRunner(t, repo, "second commit")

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
	diffClient := gogit.New()
	runner, err := NewRunner(diffClient, service)
	if err != nil {
		t.Fatalf("new runner: %v", err)
	}

	req := Request{
		ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"},
		RunID:       "run-2",
		Version:     core.VersionInterval{Start: 1, End: maxInt64Runner()},
		Commit:      hash2.String(),
	}
	if err := runner.IngestRange(ctx, repoDir, hash1.String(), hash2.String(), req); err != nil {
		t.Fatalf("ingest range: %v", err)
	}

	assertBlockRunner(t, client, "example.com/test/Run")
}

// dgraphImageRunner pins the integration test container to a known release.
const dgraphImageRunner = "dgraph/standalone:v25.1.0"

// startDgraphRunner provisions a Dgraph container for integration tests, reusing when configured.
func startDgraphRunner(t *testing.T) (context.Context, string, *dgraph.Client) {
	t.Helper()

	ctx, addr := testutil.StartDgraphContainer(t, dgraphImageRunner)
	client, err := openWithRetryRunner(ctx, addr, 30*time.Second)
	if err != nil {
		t.Fatalf("open dgraph client: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	return ctx, addr, client
}

// openWithRetryRunner waits for Dgraph to accept requests before proceeding.
func openWithRetryRunner(ctx context.Context, addr string, timeout time.Duration) (*dgraph.Client, error) {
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

// loadSchemaRunner reads the canonical schema used in integration tests.
func loadSchemaRunner(t *testing.T) string {
	t.Helper()

	schemaPath := filepath.Join("..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraph.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	return schema
}

// assertBlockRunner verifies a block exists by ID.
func assertBlockRunner(t *testing.T, client *dgraph.Client, id string) {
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

// versionedBlockRunner captures version metadata for a block ID.
type versionedBlockRunner struct {
	ID                    string `json:"id"`
	VersionStart          int64  `json:"version_start"`
	DefinitionSnapshotEnd int64  `json:"definition_snapshot_end"`
}

// fetchBlocksByIDRunner loads all block versions for a given ID.
func fetchBlocksByIDRunner(t *testing.T, client *dgraph.Client, id string) []versionedBlockRunner {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
			version_start
			definition_snapshot_end
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query versions: %v", err)
	}
	var result struct {
		Q []versionedBlockRunner `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal versions: %v", err)
	}
	if len(result.Q) == 0 {
		t.Fatalf("expected versions for %q", id)
	}
	return result.Q
}

// assertDefinitionEndRunner verifies definition_snapshot_end for a specific version_start.
func assertDefinitionEndRunner(t *testing.T, nodes []versionedBlockRunner, start, expectedEnd int64) {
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

// fileURIForRunner converts a filesystem path into a file:// URI.
func fileURIForRunner(path string) string {
	uri := url.URL{Scheme: "file", Path: filepath.ToSlash(path)}
	return uri.String()
}

// maxInt64Runner returns the max int64 sentinel used for open version ranges.
func maxInt64Runner() int64 {
	return int64(^uint64(0) >> 1)
}

// initRepoRunner initializes a git repository for testing.
func initRepoRunner(t *testing.T, dir string) *git.Repository {
	t.Helper()

	repo, err := git.PlainInit(dir, false)
	if err != nil {
		t.Fatalf("init repo: %v", err)
	}
	writeFileRunner(t, dir, "go.mod", "module example.com/test\n\ngo 1.24.0\n")
	return repo
}

// writeFileRunner writes a file with the given content.
func writeFileRunner(t *testing.T, dir, name, content string) {
	t.Helper()

	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
}

// commitAllRunner stages all files and commits them.
func commitAllRunner(t *testing.T, repo *git.Repository, message string) plumbing.Hash {
	t.Helper()

	worktree, err := repo.Worktree()
	if err != nil {
		t.Fatalf("worktree: %v", err)
	}
	if err := worktree.AddWithOptions(&git.AddOptions{All: true}); err != nil {
		t.Fatalf("add: %v", err)
	}
	hash, err := worktree.Commit(message, &git.CommitOptions{
		Author: &object.Signature{
			Name:  "Hylla Test",
			Email: "hylla@example.com",
			When:  time.Now(),
		},
	})
	if err != nil {
		t.Fatalf("commit: %v", err)
	}
	return hash
}
