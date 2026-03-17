package structural

import (
	"os/exec"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/git/gogit"
	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

// TestRunner_IngestRange_FixtureRepo verifies ingest ranges against fixture history.
func TestRunner_IngestRange_FixtureRepo(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping fixture ingest test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	repoDir := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	base := testutil.FixtureRevParse(t, repoDir, "fixture-v0.2.0")
	head := testutil.FixtureRevParse(t, repoDir, "fixture-v0.4.0")

	ctx, addr, client := startDgraphRunner(t)
	schema := loadSchemaRunner(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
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
	diffClient := gogit.New()
	runner, err := NewRunner(diffClient, service)
	if err != nil {
		t.Fatalf("new runner: %v", err)
	}

	req := Request{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-fixture-go", Branch: "main"},
		RunID:       "run-fixture",
		Version:     core.VersionInterval{Start: 1, End: maxInt64Runner()},
		Commit:      head,
	}
	if err := runner.IngestRange(ctx, repoDir, base, head, req); err != nil {
		t.Fatalf("ingest range: %v", err)
	}

	assertBlockRunner(t, client, "github.com/evanmschultz/hylla-fixture-go/pkg/Greet")
	assertBlockRunner(t, client, "github.com/evanmschultz/hylla-fixture-go/pkg/Greeter.Say")
	assertBlockRunner(t, client, "github.com/evanmschultz/hylla-fixture-go/pkg/beta/FormatGreetingWithPrefix")
}
