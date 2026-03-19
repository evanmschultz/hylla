// Package cli provides MCP integration tests for multi-graph behavior.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
	"github.com/mark3labs/mcp-go/mcp"
)

const dgraphImageMulti = "dgraph/standalone:v25.1.0"

// blockDepsResponse captures the DQL response for block dependency queries.
type blockDepsResponse struct {
	Blocks []blockDepsEntry `json:"blocks"`
}

// blockDepsEntry captures a block with third-party dependency metadata.
type blockDepsEntry struct {
	ID             string   `json:"id"`
	ArtifactRef    string   `json:"artifact_ref"`
	DepsThirdParty []string `json:"deps_third_party"`
}

// dqlToolResponse wraps the MCP DQL tool payload.
type dqlToolResponse struct {
	GraphRef string          `json:"graph_ref"`
	Response json.RawMessage `json:"response"`
}

// TestMCP_BranchScopedIngest_PreservesArtifactIdentity verifies ingesting two branches keeps artifact identity stable and branch-scoped data isolated.
func TestMCP_BranchScopedIngest_PreservesRepoRef(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping branch-scope integration test in short mode")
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

	config := core.DefaultConfig()
	config.Ingest.EnrichmentMode = core.EnrichmentModeStructuralOnly
	config.MCP.DefaultGraph = "local"
	strict := true
	config.MCP.StrictGraphRef = &strict
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	config.Graphs = core.GraphRegistry{
		"local": {Backend: "dgraph", Addr: addr},
	}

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
	dependencyRepo := testutil.FixtureRepoPath(t, "hylla-fixture-go-2")
	const fixtureBranch = "fixture/branch-scope"
	if err := ensureLocalBranch(ctx, sourceRepo, fixtureBranch); err != nil {
		t.Fatalf("ensure local fixture branch %s: %v", fixtureBranch, err)
	}
	workspace := t.TempDir()
	repoDir := cloneFixtureRepoInto(t, ctx, sourceRepo, filepath.Join(workspace, "hylla-fixture-go"))
	dependencyRoot := cloneFixtureRepoInto(t, ctx, dependencyRepo, filepath.Join(workspace, "hylla-fixture-go-2"))
	if err := rewriteFixtureReplacePaths(ctx, repoDir, dependencyRoot); err != nil {
		t.Fatalf("rewrite fixture replace paths: %v", err)
	}

	if err := gitCheckout(ctx, repoDir, "main"); err != nil {
		t.Fatalf("checkout main: %v", err)
	}
	mainRef, err := repoRefForFixture(ctx, repoDir)
	if err != nil {
		t.Fatalf("main repo ref: %v", err)
	}
	mainRef.Branch = "main"
	if err := ingestFixtureRepo(ctx, server, "local", repoDir, mainRef); err != nil {
		t.Fatalf("ingest main branch: %v", err)
	}

	if err := gitCheckout(ctx, repoDir, fixtureBranch); err != nil {
		t.Fatalf("checkout %s: %v", fixtureBranch, err)
	}
	branchRef, err := repoRefForFixture(ctx, repoDir)
	if err != nil {
		t.Fatalf("branch repo ref: %v", err)
	}
	branchRef.Branch = fixtureBranch
	branchRef.ArtifactID = mainRef.ArtifactID
	if err := ingestFixtureRepo(ctx, server, "local", repoDir, branchRef); err != nil {
		t.Fatalf("ingest branch: %v", err)
	}

	metadataQuery := fmt.Sprintf(`{
  repos(func: eq(artifact_id, %q), first: 20) @filter(type(artifact.Metadata)) {
    artifact_id
    branch
  }
}`, mainRef.ArtifactID)
	var metadata struct {
		Repos []struct {
			ArtifactID string `json:"artifact_id"`
			Branch     string `json:"branch"`
		} `json:"repos"`
	}
	if err := runDQLQuery(ctx, server, "local", metadataQuery, &metadata); err != nil {
		t.Fatalf("query artifact metadata: %v", err)
	}
	if len(metadata.Repos) < 2 {
		t.Fatalf("expected metadata rows for two branches, got %+v", metadata.Repos)
	}
	branches := map[string]bool{}
	for _, row := range metadata.Repos {
		if row.ArtifactID != mainRef.ArtifactID {
			t.Fatalf("expected artifact_id %q, got %q", mainRef.ArtifactID, row.ArtifactID)
		}
		branches[row.Branch] = true
	}
	if !branches["main"] || !branches[fixtureBranch] {
		t.Fatalf("expected metadata branches [main %s], got %+v", fixtureBranch, branches)
	}

	branchOnlyBlockID := fmt.Sprintf("%s/pkg/beta/BranchScopeGreeting", mainRef.ArtifactID)
	mainBranchQuery := fmt.Sprintf(`{
  blocks(func: eq(id, %q), first: 1) @filter(eq(artifact_id, %q) AND eq(branch, "main")) {
    id
  }
}`, branchOnlyBlockID, mainRef.ArtifactID)
	featureBranchQuery := fmt.Sprintf(`{
  blocks(func: eq(id, %q), first: 1) @filter(eq(artifact_id, %q) AND eq(branch, %q)) {
    id
  }
}`, branchOnlyBlockID, mainRef.ArtifactID, fixtureBranch)
	var mainBlocks struct {
		Blocks []struct {
			ID string `json:"id"`
		} `json:"blocks"`
	}
	if err := runDQLQuery(ctx, server, "local", mainBranchQuery, &mainBlocks); err != nil {
		t.Fatalf("query main branch block: %v", err)
	}
	if len(mainBlocks.Blocks) != 0 {
		t.Fatalf("expected branch-only block to be absent on main, got %+v", mainBlocks.Blocks)
	}
	var featureBlocks struct {
		Blocks []struct {
			ID string `json:"id"`
		} `json:"blocks"`
	}
	if err := runDQLQuery(ctx, server, "local", featureBranchQuery, &featureBlocks); err != nil {
		t.Fatalf("query feature branch block: %v", err)
	}
	if len(featureBlocks.Blocks) != 1 || featureBlocks.Blocks[0].ID != branchOnlyBlockID {
		t.Fatalf("expected branch-only block on %s, got %+v", fixtureBranch, featureBlocks.Blocks)
	}

	listPayload, err := callToolPayload(ctx, server.handleRepoList, map[string]any{
		"graph_ref": "local",
		"limit":     50,
	})
	if err != nil {
		t.Fatalf("artifact.list call: %v", err)
	}
	var listResponse struct {
		Artifacts []struct {
			ArtifactRef string `json:"artifact_ref"`
			Branch      string `json:"branch"`
		} `json:"artifacts"`
	}
	if err := json.Unmarshal(listPayload, &listResponse); err != nil {
		t.Fatalf("decode artifact.list payload: %v", err)
	}
	foundMain := false
	foundBranch := false
	for _, row := range listResponse.Artifacts {
		if row.Branch == "main" && row.ArtifactRef == mainRef.String() {
			foundMain = true
		}
		if row.Branch == fixtureBranch && row.ArtifactRef == branchRef.String() {
			foundBranch = true
		}
	}
	if !foundMain || !foundBranch {
		t.Fatalf("expected artifact.list to include %q and %q, got %+v", mainRef.String(), branchRef.String(), listResponse.Artifacts)
	}
}

// TestMCP_MultiGraphCrossRepoLookup verifies cross-graph package IDs resolve between graphs.
func TestMCP_MultiGraphCrossRepoLookup(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping multi-graph integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}
	t.Setenv(testutil.DgraphReuseEnv, "false")

	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Minute)
	defer cancel()
	_, addrA := testutil.StartDgraphContainer(t, dgraphImageMulti)
	_, addrB := testutil.StartDgraphContainer(t, dgraphImageMulti)
	if addrA == addrB {
		t.Fatalf("expected distinct dgraph instances, got %q", addrA)
	}

	schemaPath := filepath.Join("..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraphstore.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}

	config := core.DefaultConfig()
	config.Ingest.EnrichmentMode = core.EnrichmentModeStructuralOnly
	config.MCP.DefaultGraph = "graph-a"
	strict := true
	config.MCP.StrictGraphRef = &strict
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: addrA},
		"graph-b": {Backend: "dgraph", Addr: addrB},
	}

	server, err := newMCPServer(&stubLogger{}, nil, config, schema, GlobalOptions{})
	if err != nil {
		t.Fatalf("new MCP server: %v", err)
	}
	t.Cleanup(func() {
		if err := server.close(); err != nil {
			t.Logf("close mcp server resources: %v", err)
		}
	})

	workspace := t.TempDir()
	repoA := cloneFixtureRepoInto(t, ctx, testutil.FixtureRepoPath(t, "hylla-fixture-go"), filepath.Join(workspace, "hylla-fixture-go"))
	repoBRoot := cloneFixtureRepoInto(t, ctx, testutil.FixtureRepoPath(t, "hylla-fixture-go-2"), filepath.Join(workspace, "hylla-fixture-go-2"))
	if err := rewriteFixtureReplacePaths(ctx, repoA, repoBRoot); err != nil {
		t.Fatalf("rewrite fixture replace paths: %v", err)
	}

	repoARef, err := repoRefForFixture(ctx, repoA)
	if err != nil {
		t.Fatalf("repoA ref: %v", err)
	}
	repoBCodec := filepath.Join(repoBRoot, "codec")
	repoBClock := filepath.Join(repoBRoot, "x", "clock")
	for _, moduleDir := range []string{repoBRoot, repoBCodec, repoBClock} {
		if _, statErr := os.Stat(filepath.Join(moduleDir, "go.mod")); statErr != nil {
			t.Fatalf("fixture module missing go.mod at %s: %v", moduleDir, statErr)
		}
	}
	repoBModules := []struct {
		Name        string
		Dir         string
		PackageID   string
		BlockID     string
		ArtifactRef core.ArtifactRef
	}{
		{Name: "root", Dir: repoBRoot, PackageID: "github.com/evanmschultz/hylla-fixture-go-2/pkg/ping", BlockID: "github.com/evanmschultz/hylla-fixture-go-2/pkg/ping/Sentinel"},
		{Name: "codec", Dir: repoBCodec, PackageID: "github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label", BlockID: "github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label/Sentinel"},
		{Name: "x/clock", Dir: repoBClock, PackageID: "github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen", BlockID: "github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen/Sentinel"},
	}
	for index := range repoBModules {
		repoRef, refErr := repoRefForFixture(ctx, repoBModules[index].Dir)
		if refErr != nil {
			t.Fatalf("repoB %s ref: %v", repoBModules[index].Name, refErr)
		}
		repoBModules[index].ArtifactRef = repoRef
	}

	if err := ingestFixtureRepo(ctx, server, "graph-a", repoA, repoARef); err != nil {
		t.Fatalf("ingest graph-a: %v", err)
	}
	for _, module := range repoBModules {
		if err := ingestFixtureRepo(ctx, server, "graph-b", module.Dir, module.ArtifactRef); err != nil {
			t.Fatalf("ingest graph-b module %s: %v", module.Name, err)
		}
	}

	queryA := `{
  blocks(func: has(block_kind), first: 50) {
    id
    artifact_ref
    deps_third_party
  }
}`
	payloadA, err := runDQLQueryPayload(ctx, server, "graph-a", queryA)
	if err != nil {
		t.Fatalf("graph-a query: %v", err)
	}
	responseA := blockDepsResponse{}
	if err := json.Unmarshal(payloadA.Response, &responseA); err != nil {
		t.Fatalf("decode graph-a response: %v", err)
	}
	if len(responseA.Blocks) == 0 {
		t.Fatalf("expected blocks with third-party deps in graph-a results; raw=%s", string(payloadA.Response))
	}
	for _, module := range repoBModules {
		block, ok := findBlockWithThirdPartyDep(responseA.Blocks, module.PackageID)
		if !ok {
			t.Fatalf("expected dependency %q in graph-a results", module.PackageID)
		}
		if block.ArtifactRef == "" {
			t.Fatalf("expected artifact_ref on block %q", block.ID)
		}
	}

	for _, module := range repoBModules {
		queryB := fmt.Sprintf(`{
  pkg(func: eq(id, %q), first: 1) @filter(eq(artifact_id, %q) AND eq(branch, %q)) {
    id
    artifact_ref
    branch
  }
  block(func: eq(id, %q), first: 1) @filter(eq(artifact_id, %q) AND eq(branch, %q)) {
    id
    artifact_ref
    branch
  }
}`, module.PackageID, module.ArtifactRef.ArtifactID, module.ArtifactRef.Branch, module.BlockID, module.ArtifactRef.ArtifactID, module.ArtifactRef.Branch)
		responseB := struct {
			Pkg []struct {
				ID          string `json:"id"`
				ArtifactRef string `json:"artifact_ref"`
				Branch      string `json:"branch"`
			} `json:"pkg"`
			Block []struct {
				ID          string `json:"id"`
				ArtifactRef string `json:"artifact_ref"`
				Branch      string `json:"branch"`
			} `json:"block"`
		}{}
		if err := runDQLQuery(ctx, server, "graph-b", queryB, &responseB); err != nil {
			t.Fatalf("graph-b query for %s: %v", module.Name, err)
		}
		if len(responseB.Pkg) != 1 || responseB.Pkg[0].ID != module.PackageID {
			t.Fatalf("expected graph-b to return %q, got %+v", module.PackageID, responseB.Pkg)
		}
		if responseB.Pkg[0].ArtifactRef != module.ArtifactRef.String() || responseB.Pkg[0].Branch != module.ArtifactRef.Branch {
			t.Fatalf("expected package %q to use artifact_ref %q/%q, got %+v", module.PackageID, module.ArtifactRef.String(), module.ArtifactRef.Branch, responseB.Pkg[0])
		}
		if len(responseB.Block) != 1 || responseB.Block[0].ID != module.BlockID {
			t.Fatalf("expected graph-b to return block %q, got %+v", module.BlockID, responseB.Block)
		}
		if responseB.Block[0].ArtifactRef != module.ArtifactRef.String() || responseB.Block[0].Branch != module.ArtifactRef.Branch {
			t.Fatalf("expected block %q to use artifact_ref %q/%q, got %+v", module.BlockID, module.ArtifactRef.String(), module.ArtifactRef.Branch, responseB.Block[0])
		}
	}
}

// TestRewriteFixtureReplacePaths_UsesAbsoluteSiblingPaths verifies temp-clone replace rewriting uses explicit absolute targets for the canonical fixture modules.
func TestRewriteFixtureReplacePaths_UsesAbsoluteSiblingPaths(t *testing.T) {
	ctx := context.Background()
	workspace := t.TempDir()
	repoDir := filepath.Join(workspace, "hylla-fixture-go")
	repoBRoot := filepath.Join(workspace, "hylla-fixture-go-2")
	for _, dir := range []string{repoDir, repoBRoot, filepath.Join(repoBRoot, "codec"), filepath.Join(repoBRoot, "x", "clock")} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatalf("mkdir %s: %v", dir, err)
		}
	}
	goMod := `module github.com/evanmschultz/hylla-fixture-go

go 1.24.0

require (
	github.com/evanmschultz/hylla-fixture-go-2 v0.0.0
	github.com/evanmschultz/hylla-fixture-go-2/codec v0.0.0
	github.com/evanmschultz/hylla-fixture-go-2/x/clock v0.0.0
)

replace github.com/evanmschultz/hylla-fixture-go-2 => ../hylla-fixture-go-2
replace github.com/evanmschultz/hylla-fixture-go-2/codec => ../hylla-fixture-go-2/codec
replace github.com/evanmschultz/hylla-fixture-go-2/x/clock => ../hylla-fixture-go-2/x/clock
`
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte(goMod), 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "init").CombinedOutput(); err != nil {
		t.Fatalf("git init: %v (%s)", err, string(output))
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "config", "user.email", "test@example.com").CombinedOutput(); err != nil {
		t.Fatalf("git config user.email: %v (%s)", err, string(output))
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "config", "user.name", "Hylla Test").CombinedOutput(); err != nil {
		t.Fatalf("git config user.name: %v (%s)", err, string(output))
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "add", "go.mod").CombinedOutput(); err != nil {
		t.Fatalf("git add: %v (%s)", err, string(output))
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "commit", "-m", "test: initial fixture go.mod").CombinedOutput(); err != nil {
		t.Fatalf("git commit: %v (%s)", err, string(output))
	}

	if err := rewriteFixtureReplacePaths(ctx, repoDir, repoBRoot); err != nil {
		t.Fatalf("rewriteFixtureReplacePaths: %v", err)
	}

	content, err := os.ReadFile(filepath.Join(repoDir, "go.mod"))
	if err != nil {
		t.Fatalf("read go.mod: %v", err)
	}
	for _, want := range []string{
		"replace github.com/evanmschultz/hylla-fixture-go-2 => " + filepath.ToSlash(repoBRoot),
		"replace github.com/evanmschultz/hylla-fixture-go-2/codec => " + filepath.ToSlash(filepath.Join(repoBRoot, "codec")),
		"replace github.com/evanmschultz/hylla-fixture-go-2/x/clock => " + filepath.ToSlash(filepath.Join(repoBRoot, "x", "clock")),
	} {
		if !strings.Contains(string(content), want) {
			t.Fatalf("rewritten go.mod missing %q\n%s", want, string(content))
		}
	}
}

// cloneFixtureRepoInto clones one local fixture repo into the requested destination.
func cloneFixtureRepoInto(t *testing.T, ctx context.Context, sourceRepo string, destination string) string {
	t.Helper()

	output, err := exec.CommandContext(ctx, "git", "clone", sourceRepo, destination).CombinedOutput()
	if err != nil {
		t.Fatalf("clone fixture repo %s: %v\n%s", sourceRepo, err, string(output))
	}
	return destination
}

// commitFixtureSnapshot records one deterministic synthetic commit in the temp clone after test-only rewrites.
func commitFixtureSnapshot(ctx context.Context, repoDir string) error {
	output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "status", "--porcelain").CombinedOutput()
	if err != nil {
		return fmt.Errorf("git status --porcelain: %w (%s)", err, string(output))
	}
	if strings.TrimSpace(string(output)) == "" {
		return nil
	}
	if configOutput, configErr := exec.CommandContext(ctx, "git", "-C", repoDir, "config", "user.email", "test@example.com").CombinedOutput(); configErr != nil {
		return fmt.Errorf("git config user.email: %w (%s)", configErr, string(configOutput))
	}
	if configOutput, configErr := exec.CommandContext(ctx, "git", "-C", repoDir, "config", "user.name", "Hylla Test").CombinedOutput(); configErr != nil {
		return fmt.Errorf("git config user.name: %w (%s)", configErr, string(configOutput))
	}
	if addOutput, addErr := exec.CommandContext(ctx, "git", "-C", repoDir, "add", "-A").CombinedOutput(); addErr != nil {
		return fmt.Errorf("git add -A: %w (%s)", addErr, string(addOutput))
	}
	if commitOutput, commitErr := exec.CommandContext(ctx, "git", "-C", repoDir, "commit", "-m", "test: rewrite fixture replace paths").CombinedOutput(); commitErr != nil {
		return fmt.Errorf("git commit fixture snapshot: %w (%s)", commitErr, string(commitOutput))
	}
	return nil
}

// rewriteFixtureReplacePaths points the temp fixture clone at absolute sibling module paths so Hylla's copied ingest workspace can still resolve local replaces.
func rewriteFixtureReplacePaths(ctx context.Context, repoDir string, repoBRoot string) error {
	replacements := []struct {
		ModulePath string
		TargetPath string
	}{
		{ModulePath: "github.com/evanmschultz/hylla-fixture-go-2", TargetPath: repoBRoot},
		{ModulePath: "github.com/evanmschultz/hylla-fixture-go-2/codec", TargetPath: filepath.Join(repoBRoot, "codec")},
		{ModulePath: "github.com/evanmschultz/hylla-fixture-go-2/x/clock", TargetPath: filepath.Join(repoBRoot, "x", "clock")},
	}
	for _, replacement := range replacements {
		command := exec.CommandContext(ctx, "go", "mod", "edit", fmt.Sprintf("-replace=%s=%s", replacement.ModulePath, filepath.ToSlash(replacement.TargetPath)))
		command.Dir = repoDir
		output, err := command.CombinedOutput()
		if err != nil {
			return fmt.Errorf("go mod edit replace %s: %w (%s)", replacement.ModulePath, err, string(output))
		}
	}
	if err := commitFixtureSnapshot(ctx, repoDir); err != nil {
		return fmt.Errorf("commit rewritten go.mod: %w", err)
	}
	return nil
}

// gitCheckout checks out one branch or ref in a local fixture clone.
func gitCheckout(ctx context.Context, repoDir string, ref string) error {
	output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "checkout", ref).CombinedOutput()
	if err != nil {
		return fmt.Errorf("git checkout %q: %w (%s)", ref, err, string(output))
	}
	return nil
}

// ensureLocalBranch ensures the fixture clone exposes branch as a local head.
func ensureLocalBranch(ctx context.Context, repoDir string, branch string) error {
	repoDir = strings.TrimSpace(repoDir)
	branch = strings.TrimSpace(branch)
	if repoDir == "" || branch == "" {
		return fmt.Errorf("repo dir and branch are required")
	}
	if err := verifyGitRef(ctx, repoDir, "refs/heads/"+branch); err == nil {
		return nil
	}
	remoteRef := "refs/remotes/origin/" + branch
	if err := verifyGitRef(ctx, repoDir, remoteRef); err == nil {
		output, branchErr := exec.CommandContext(ctx, "git", "-C", repoDir, "branch", branch, remoteRef).CombinedOutput()
		if branchErr != nil {
			return fmt.Errorf("git branch %s %s: %w (%s)", branch, remoteRef, branchErr, string(output))
		}
		return nil
	}
	return createSyntheticBranchScope(ctx, repoDir, branch)
}

// verifyGitRef validates that ref exists in repoDir.
func verifyGitRef(ctx context.Context, repoDir string, ref string) error {
	output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "show-ref", "--verify", "--quiet", ref).CombinedOutput()
	if err != nil {
		return fmt.Errorf("verify ref %s: %w (%s)", ref, err, string(output))
	}
	return nil
}

// createSyntheticBranchScope creates a deterministic branch-scope fixture when the expected fixture branch is unavailable.
func createSyntheticBranchScope(ctx context.Context, repoDir string, branch string) error {
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "checkout", "-b", branch, "main").CombinedOutput(); err != nil {
		if fallbackOutput, fallbackErr := exec.CommandContext(ctx, "git", "-C", repoDir, "checkout", "-b", branch).CombinedOutput(); fallbackErr != nil {
			return fmt.Errorf("git checkout -b %s: %w (%s) (%s)", branch, err, string(output), string(fallbackOutput))
		}
	}
	_, _ = exec.CommandContext(ctx, "git", "-C", repoDir, "config", "user.email", "test@example.com").CombinedOutput()
	_, _ = exec.CommandContext(ctx, "git", "-C", repoDir, "config", "user.name", "Test").CombinedOutput()

	path := filepath.Join(repoDir, "pkg", "beta", "branch_scope.go")
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return fmt.Errorf("mkdir branch scope dir: %w", err)
	}
	content := []byte("package beta\n\n// BranchScopeGreeting returns a branch-only greeting.\nfunc BranchScopeGreeting(name string) string {\n\treturn \"branch \" + name\n}\n")
	if err := os.WriteFile(path, content, 0o644); err != nil {
		return fmt.Errorf("write branch scope fixture: %w", err)
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "add", "pkg/beta/branch_scope.go").CombinedOutput(); err != nil {
		return fmt.Errorf("git add branch scope fixture: %w (%s)", err, string(output))
	}
	if output, err := exec.CommandContext(ctx, "git", "-C", repoDir, "commit", "-m", "test: add branch scope fixture").CombinedOutput(); err != nil {
		return fmt.Errorf("git commit branch scope fixture: %w (%s)", err, string(output))
	}
	return nil
}

// ingestFixtureRepo runs a structural-only ingest for the named graph using the repo ref.
func ingestFixtureRepo(ctx context.Context, server *mcpServer, graphRef string, repoDir string, repoRef core.ArtifactRef) error {
	if server == nil {
		return fmt.Errorf("mcp server is nil")
	}
	graph, err := server.registry.selectGraph(graphRef)
	if err != nil {
		return err
	}
	state := &taskState{manager: newTaskManager(server.logger), id: graphRef}
	return server.runIngest(ctx, state, graph, ingestArgs{
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
		GraphRef:       graphRef,
	})
}

// repoRefForFixture builds a repo ref from module path + git branch, falling back to the repo dir name.
func repoRefForFixture(ctx context.Context, repoDir string) (core.ArtifactRef, error) {
	repoID, err := modulePathFromGoMod(repoDir)
	if err != nil || repoID == "" {
		repoID = filepath.Base(repoDir)
	}
	branch, _, err := gitMetadata(ctx, repoDir)
	if err != nil || branch == "" {
		branch = "main"
	}
	return core.ArtifactRef{ArtifactID: repoID, Branch: branch}, nil
}

// runDQLQuery executes an MCP DQL query against the selected graph.
func runDQLQuery(ctx context.Context, server *mcpServer, graphRef string, query string, target any) error {
	payload, err := runDQLQueryPayload(ctx, server, graphRef, query)
	if err != nil {
		return err
	}
	if len(payload.Response) == 0 {
		return fmt.Errorf("empty dql response")
	}
	if err := json.Unmarshal(payload.Response, target); err != nil {
		return fmt.Errorf("decode dql response: %w", err)
	}
	return nil
}

// runDQLQueryPayload runs the DQL tool and returns the decoded tool payload.
func runDQLQueryPayload(ctx context.Context, server *mcpServer, graphRef string, query string) (dqlToolResponse, error) {
	rawPayload, err := callToolPayload(ctx, server.handleDQLQuery, map[string]any{
		"query":     query,
		"graph_ref": graphRef,
	})
	if err != nil {
		return dqlToolResponse{}, err
	}
	var payload dqlToolResponse
	if err := json.Unmarshal(rawPayload, &payload); err != nil {
		return dqlToolResponse{}, fmt.Errorf("decode tool payload: %w", err)
	}
	return payload, nil
}

// callToolPayload executes one MCP handler and returns raw JSON text payload.
func callToolPayload(ctx context.Context, handler func(context.Context, mcp.CallToolRequest) (*mcp.CallToolResult, error), args map[string]any) ([]byte, error) {
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{Arguments: args},
	}
	result, err := handler(ctx, req)
	if err != nil {
		return nil, err
	}
	if result == nil || len(result.Content) == 0 {
		return nil, fmt.Errorf("empty tool result")
	}
	var raw string
	switch content := result.Content[0].(type) {
	case mcp.TextContent:
		raw = content.Text
	case *mcp.TextContent:
		raw = content.Text
	default:
		return nil, fmt.Errorf("unexpected content type %T", result.Content[0])
	}
	if result.IsError {
		return nil, fmt.Errorf("tool error: %s", raw)
	}
	return []byte(raw), nil
}

// findBlockWithThirdPartyDep locates a block that includes the target dep.
func findBlockWithThirdPartyDep(blocks []blockDepsEntry, target string) (blockDepsEntry, bool) {
	for _, block := range blocks {
		for _, dep := range block.DepsThirdParty {
			if dep == target {
				return block, true
			}
		}
	}
	return blockDepsEntry{}, false
}
