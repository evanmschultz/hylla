// Package cli provides inspect integration tests that exercise real Dgraph state.
package cli

import (
	"context"
	"encoding/json"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

// TestRunInspectWithOptions_ExplicitBranchFromMainCheckout verifies inspect materializes explicit branch content even when the working checkout stays on main.
func TestRunInspectWithOptions_ExplicitBranchFromMainCheckout(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping inspect branch integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}
	t.Setenv(testutil.DgraphReuseEnv, "false")

	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Minute)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	schemaPath := filepath.Join("..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraphstore.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	storage, err := dgraphstore.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}

	config := core.DefaultConfig()
	config.Dgraph.Addr = addr
	config.Ingest.EnrichmentMode = core.EnrichmentModeStructuralOnly
	runner := &Runner{logger: &stubLogger{}, storage: storage, config: config, schema: schema}

	server, err := newMCPServer(&stubLogger{}, nil, config, schema, GlobalOptions{})
	if err != nil {
		t.Fatalf("new MCP server: %v", err)
	}
	t.Cleanup(func() {
		if err := server.close(); err != nil {
			t.Logf("close mcp server resources: %v", err)
		}
	})

	sourceRepo := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	const fixtureBranch = "fixture/branch-scope"
	if err := ensureLocalBranch(ctx, sourceRepo, fixtureBranch); err != nil {
		t.Fatalf("ensure local fixture branch %s: %v", fixtureBranch, err)
	}
	workspace := t.TempDir()
	repoDir := cloneFixtureRepoInto(t, ctx, sourceRepo, filepath.Join(workspace, "hylla-fixture-go"))
	if err := ensureLocalBranch(ctx, repoDir, fixtureBranch); err != nil {
		t.Fatalf("ensure cloned fixture branch %s: %v", fixtureBranch, err)
	}

	if err := gitCheckout(ctx, repoDir, "main"); err != nil {
		t.Fatalf("checkout main: %v", err)
	}
	mainRef, err := repoRefForFixture(ctx, repoDir)
	if err != nil {
		t.Fatalf("main repo ref: %v", err)
	}
	mainRef.Branch = "main"
	if err := runner.runInspectWithOptions(ctx, inspectOptions{
		SourceDir:      repoDir,
		ArtifactID:     mainRef.ArtifactID,
		Branch:         "main",
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("inspect main branch: %v", err)
	}

	branchHead, err := gitRevParse(ctx, repoDir, "origin/"+fixtureBranch)
	if err != nil {
		t.Fatalf("rev-parse origin/%s: %v", fixtureBranch, err)
	}
	branchHead = strings.TrimSpace(branchHead)
	if branchHead == "" {
		t.Fatalf("expected branch head for %s", fixtureBranch)
	}

	if err := runner.runInspectWithOptions(ctx, inspectOptions{
		SourceDir:      repoDir,
		ArtifactID:     mainRef.ArtifactID,
		Branch:         fixtureBranch,
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("inspect explicit branch from main checkout: %v", err)
	}

	branchRef := core.ArtifactRef{ArtifactID: mainRef.ArtifactID, Branch: fixtureBranch}
	branchOnlyBlockID := branchRef.ArtifactID + "/pkg/beta/BranchScopeGreeting"
	featureBranchQuery := `{
  blocks(func: eq(id, "` + branchOnlyBlockID + `"), first: 1) @filter(eq(artifact_id, "` + mainRef.ArtifactID + `") AND eq(branch, "` + fixtureBranch + `")) {
    id
    branch
    artifact_ref
  }
}`
	var featureBlocks struct {
		Blocks []struct {
			ID          string `json:"id"`
			Branch      string `json:"branch"`
			ArtifactRef string `json:"artifact_ref"`
		} `json:"blocks"`
	}
	if err := runDQLQuery(ctx, server, "local", featureBranchQuery, &featureBlocks); err != nil {
		t.Fatalf("query explicit inspect branch block: %v", err)
	}
	if len(featureBlocks.Blocks) != 1 || featureBlocks.Blocks[0].ID != branchOnlyBlockID {
		t.Fatalf("expected branch-only block on %s from inspect ingest, got %+v", fixtureBranch, featureBlocks.Blocks)
	}

	metadataQuery := `{
  repos(func: eq(artifact_ref, "` + branchRef.String() + `"), first: 1) @filter(type(artifact.Metadata)) {
    artifact_ref
    branch
    current_snapshot
    ingest_snapshot
    last_structural_commit
  }
}`
	var metadata struct {
		Repos []struct {
			ArtifactRef          string `json:"artifact_ref"`
			Branch               string `json:"branch"`
			CurrentSnapshot      int64  `json:"current_snapshot"`
			IngestSnapshot       int64  `json:"ingest_snapshot"`
			LastStructuralCommit string `json:"last_structural_commit"`
		} `json:"repos"`
	}
	if err := runDQLQuery(ctx, server, "local", metadataQuery, &metadata); err != nil {
		t.Fatalf("query explicit inspect branch metadata: %v", err)
	}
	if len(metadata.Repos) != 1 {
		t.Fatalf("expected one explicit branch metadata row, got %+v", metadata.Repos)
	}
	if strings.TrimSpace(metadata.Repos[0].LastStructuralCommit) != branchHead {
		t.Fatalf("last_structural_commit = %q, want %q", metadata.Repos[0].LastStructuralCommit, branchHead)
	}
	if metadata.Repos[0].IngestSnapshot <= 0 {
		t.Fatalf("expected positive ingest snapshot for explicit inspect branch ingest, got %+v", metadata.Repos[0])
	}
}

// TestInspectBranchMetadataResponse is a compile-time guard for the inspect branch metadata response payload shape.
func TestInspectBranchMetadataResponse(t *testing.T) {
	t.Parallel()

	payload := []byte(`{"repos":[{"artifact_ref":"example.com/repo@feature/bootstrap","branch":"feature/bootstrap","current_snapshot":1,"ingest_snapshot":2,"last_structural_commit":"abc123"}]}`)
	var metadata struct {
		Repos []struct {
			ArtifactRef          string `json:"artifact_ref"`
			Branch               string `json:"branch"`
			CurrentSnapshot      int64  `json:"current_snapshot"`
			IngestSnapshot       int64  `json:"ingest_snapshot"`
			LastStructuralCommit string `json:"last_structural_commit"`
		} `json:"repos"`
	}
	if err := json.Unmarshal(payload, &metadata); err != nil {
		t.Fatalf("unmarshal metadata payload: %v", err)
	}
	if len(metadata.Repos) != 1 || metadata.Repos[0].LastStructuralCommit != "abc123" {
		t.Fatalf("unexpected decoded metadata payload: %+v", metadata.Repos)
	}
}
