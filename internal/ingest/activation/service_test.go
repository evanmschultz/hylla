// Package activation provides integration tests for activation behavior.
package activation

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	ledgerdgraph "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	applogger "github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

const (
	// dgraphImageActivation pins the integration test container to a known release.
	dgraphImageActivation = "dgraph/standalone:v25.1.0"
)

// TestService_Activate_BlocksPending confirms activation halts while tasks remain pending.
func TestService_Activate_BlocksPending(t *testing.T) {
	ctx, addr, client := startDgraphActivation(t)
	schema := loadSchemaActivation(t)

	storage, err := dgraphstore.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	ledger, err := ledgerdgraph.NewLedger(client)
	if err != nil {
		t.Fatalf("new ledger: %v", err)
	}

	service, err := NewService(storage, ledger, applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	ref := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "main"}
	now := time.Now().UTC()
	task := core.IngestTask{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "example.com/activation/pkg/Hello",
		VersionStart: 1,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}
	if err := ledger.CreateTasks(ctx, []core.IngestTask{task}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	err = service.Activate(ctx, ActivateRequest{
		ArtifactRef:  ref,
		RunID:        "run-1",
		VersionStart: 1,
		TargetCommit: "abc123",
		Now:          now,
	})
	if err == nil {
		t.Fatalf("expected activation to be blocked by pending tasks")
	}

	if _, ok, err := storage.LoadArtifactMetadata(ctx, ref); err != nil {
		t.Fatalf("load metadata: %v", err)
	} else if ok {
		t.Fatalf("expected no metadata to be written on blocked activation")
	}
}

// TestService_Activate_UpdatesMetadataAndClearsRunID validates activation writes metadata and clears run_id.
func TestService_Activate_UpdatesMetadataAndClearsRunID(t *testing.T) {
	ctx, addr, client := startDgraphActivation(t)
	schema := loadSchemaActivation(t)

	storage, err := dgraphstore.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	ledger, err := ledgerdgraph.NewLedger(client)
	if err != nil {
		t.Fatalf("new ledger: %v", err)
	}

	service, err := NewService(storage, ledger, applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	ref := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "main"}
	versionStart := int64(2)
	runID := "run-1"
	_, _, blockID := seedStructuralActivation(t, ctx, storage, ref, runID, versionStart)

	now := time.Now().UTC()
	tasks := []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     blockID,
			VersionStart: versionStart,
			RunID:        runID,
			Status:       core.IngestTaskEnriched,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}
	if err := ledger.CreateTasks(ctx, tasks); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	if err := service.Activate(ctx, ActivateRequest{
		ArtifactRef:  ref,
		RunID:        runID,
		VersionStart: versionStart,
		TargetCommit: "abc123",
		Now:          now,
	}); err != nil {
		t.Fatalf("activate: %v", err)
	}

	metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		t.Fatalf("load metadata: %v", err)
	}
	if !ok {
		t.Fatalf("expected metadata to be written")
	}
	if metadata.CurrentSnapshot != versionStart {
		t.Fatalf("expected snapshot %d, got %d", versionStart, metadata.CurrentSnapshot)
	}
	if metadata.LastProcessedCommit != "abc123" || metadata.TargetCommit != "abc123" {
		t.Fatalf("expected target commit to be recorded")
	}
	if len(metadata.SnapshotLedger) != 1 {
		t.Fatalf("expected snapshot ledger to contain entry")
	}
	if metadata.SnapshotLedger[0].SnapshotValue() != versionStart {
		t.Fatalf("expected ledger snapshot %d, got %d", versionStart, metadata.SnapshotLedger[0].SnapshotValue())
	}

	index, ok, err := storage.LoadArtifactIndex(ctx, ref.ArtifactID)
	if err != nil {
		t.Fatalf("load repo index: %v", err)
	}
	if !ok {
		t.Fatalf("expected repo index to be written")
	}
	if index.DefaultBranch != ref.Branch {
		t.Fatalf("expected default branch %q, got %q", ref.Branch, index.DefaultBranch)
	}
	branch, ok := findBranch(index, ref)
	if !ok {
		t.Fatalf("expected branch entry in index")
	}
	if branch.CurrentSnapshot != versionStart {
		t.Fatalf("expected branch snapshot %d, got %d", versionStart, branch.CurrentSnapshot)
	}

	if count := countRunIDNodes(t, client, ref, runID); count != 0 {
		t.Fatalf("expected run_id to be cleared, found %d nodes", count)
	}
}

// TestService_CopyBranch_ClonesNodesAndMetadata ensures branch copy duplicates nodes, preserves copied ingest lineage, and clears target activation state for non-exact copies.
func TestService_CopyBranch_ClonesNodesAndMetadata(t *testing.T) {
	ctx, addr, client := startDgraphActivation(t)
	schema := loadSchemaActivation(t)

	storage, err := dgraphstore.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	ledger, err := ledgerdgraph.NewLedger(client)
	if err != nil {
		t.Fatalf("new ledger: %v", err)
	}

	service, err := NewService(storage, ledger, applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	source := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "main"}
	target := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "dev"}
	versionStart := int64(3)
	projectID, packageID, blockID := seedStructuralActivation(t, ctx, storage, source, "", versionStart)

	now := time.Now().UTC()
	if err := storage.UpsertArtifactMetadata(ctx, core.ArtifactMetadata{
		ArtifactRef:          source,
		CurrentSnapshot:      versionStart,
		TargetCommit:         "abc123",
		LastProcessedCommit:  "abc123",
		IngestSnapshot:       versionStart,
		LastStructuralCommit: "abc123",
		LastEnrichmentCommit: "abc123",
		SnapshotLedger: []core.SnapshotEntry{{
			SnapshotInt: versionStart,
			Commit:      "abc123",
			Timestamp:   now.Unix(),
		}},
		IngestSnapshotLedger: []core.SnapshotEntry{{
			SnapshotInt: versionStart,
			Commit:      "abc123",
			Timestamp:   now.Unix(),
		}},
		ProcessedAt: now,
	}); err != nil {
		t.Fatalf("upsert metadata: %v", err)
	}
	if err := storage.UpsertArtifactIndex(ctx, core.ArtifactIndex{
		ArtifactID:    source.ArtifactID,
		DefaultBranch: source.Branch,
		UpdatedAt:     now,
		Branches: []core.ArtifactIndexBranch{{
			ArtifactRef:         source,
			CurrentSnapshot:     versionStart,
			LastProcessedCommit: "abc123",
			TargetCommit:        "abc123",
			UpdatedAt:           now,
		}},
	}); err != nil {
		t.Fatalf("upsert index: %v", err)
	}

	if err := service.CopyBranch(ctx, CopyBranchRequest{SourceRef: source, TargetRef: target}); err != nil {
		t.Fatalf("copy branch: %v", err)
	}

	sourceUID := fetchUID(t, client, source, blockID)
	targetUID := fetchUID(t, client, target, blockID)
	if sourceUID == "" || targetUID == "" {
		t.Fatalf("expected block UIDs to exist")
	}
	if sourceUID == targetUID {
		t.Fatalf("expected copied block to have new uid")
	}

	contains := fetchContainsIDs(t, client, target, projectID)
	if !contains[packageID] {
		t.Fatalf("expected target project to contain package")
	}
	contains = fetchContainsIDs(t, client, target, packageID)
	if !contains[blockID] {
		t.Fatalf("expected target package to contain block")
	}

	metadata, ok, err := storage.LoadArtifactMetadata(ctx, target)
	if err != nil {
		t.Fatalf("load target metadata: %v", err)
	}
	if !ok || metadata.ArtifactRef.String() != target.String() {
		t.Fatalf("expected target metadata to exist")
	}
	if metadata.CurrentSnapshot != 0 || metadata.LastProcessedCommit != "" || metadata.TargetCommit != "" {
		t.Fatalf("expected non-exact branch copy to clear activation metadata, got %+v", metadata)
	}
	if metadata.IngestSnapshot != versionStart || metadata.LastStructuralCommit != "abc123" {
		t.Fatalf("expected non-exact branch copy to preserve ingest lineage, got %+v", metadata)
	}
	if len(metadata.IngestSnapshotLedger) != 1 || metadata.IngestSnapshotLedger[0].Commit != "abc123" {
		t.Fatalf("expected non-exact branch copy to preserve ingest ledger, got %+v", metadata.IngestSnapshotLedger)
	}

	index, ok, err := storage.LoadArtifactIndex(ctx, source.ArtifactID)
	if err != nil {
		t.Fatalf("load index: %v", err)
	}
	if !ok {
		t.Fatalf("expected repo index to exist")
	}
	if _, ok := findBranch(index, target); !ok {
		t.Fatalf("expected target branch in index")
	}
}

// TestService_DeleteBranch_RemovesNodesAndIndex ensures delete removes branch nodes and updates index.
func TestService_DeleteBranch_RemovesNodesAndIndex(t *testing.T) {
	ctx, addr, client := startDgraphActivation(t)
	schema := loadSchemaActivation(t)

	storage, err := dgraphstore.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	ledger, err := ledgerdgraph.NewLedger(client)
	if err != nil {
		t.Fatalf("new ledger: %v", err)
	}

	service, err := NewService(storage, ledger, applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	mainRef := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "main"}
	devRef := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "dev"}
	versionStart := int64(4)
	seedStructuralActivation(t, ctx, storage, mainRef, "", versionStart)
	seedStructuralActivation(t, ctx, storage, devRef, "", versionStart)

	now := time.Now().UTC()
	if err := storage.UpsertArtifactIndex(ctx, core.ArtifactIndex{
		ArtifactID:    mainRef.ArtifactID,
		DefaultBranch: devRef.Branch,
		UpdatedAt:     now,
		Branches: []core.ArtifactIndexBranch{
			{
				ArtifactRef:         mainRef,
				CurrentSnapshot:     versionStart,
				LastProcessedCommit: "c1",
				TargetCommit:        "c1",
				UpdatedAt:           now,
			},
			{
				ArtifactRef:         devRef,
				CurrentSnapshot:     versionStart,
				LastProcessedCommit: "c1",
				TargetCommit:        "c1",
				UpdatedAt:           now,
			},
		},
	}); err != nil {
		t.Fatalf("upsert index: %v", err)
	}

	if err := service.DeleteBranch(ctx, devRef); err != nil {
		t.Fatalf("delete branch: %v", err)
	}

	if count := countNodesByRef(t, client, devRef); count != 0 {
		t.Fatalf("expected dev branch nodes deleted, found %d", count)
	}
	if _, ok, err := storage.LoadArtifactMetadata(ctx, devRef); err != nil {
		t.Fatalf("load dev metadata: %v", err)
	} else if ok {
		t.Fatalf("expected dev metadata to be removed")
	}

	index, ok, err := storage.LoadArtifactIndex(ctx, mainRef.ArtifactID)
	if err != nil {
		t.Fatalf("load index: %v", err)
	}
	if !ok {
		t.Fatalf("expected repo index to remain")
	}
	if index.DefaultBranch != mainRef.Branch {
		t.Fatalf("expected default branch to fall back to %q", mainRef.Branch)
	}
	if _, ok := findBranch(index, devRef); ok {
		t.Fatalf("expected dev branch to be removed from index")
	}
}

// startDgraphActivation provisions a Dgraph container for activation tests.
func startDgraphActivation(t *testing.T) (context.Context, string, *dgraphstore.Client) {
	t.Helper()

	ctx, addr := testutil.StartDgraphContainer(t, dgraphImageActivation)
	client, err := dgraphstore.Open(addr)
	if err != nil {
		t.Fatalf("open dgraph: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	return ctx, addr, client
}

// loadSchemaActivation reads the canonical Dgraph schema.
func loadSchemaActivation(t *testing.T) string {
	t.Helper()

	path := filepath.Join("..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read schema: %v", err)
	}
	return string(data)
}

// seedStructuralActivation writes a minimal structural batch for activation tests.
func seedStructuralActivation(t *testing.T, ctx context.Context, storage *dgraphstore.Storage, ref core.ArtifactRef, runID string, versionStart int64) (string, string, string) {
	t.Helper()

	projectID := "project:" + ref.ArtifactID
	packageID := fmt.Sprintf("%s/pkg", ref.ArtifactID)
	blockID := fmt.Sprintf("%s/pkg/Hello", ref.ArtifactID)
	versionEnd := maxInt64Activation()
	batch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:                     projectID,
			ArtifactRef:            ref,
			Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
			IntroducedVersion:      versionStart,
			IntroducedCommit:       "c1",
			DefinitionVersionStart: versionStart,
			DefinitionVersionEnd:   versionEnd,
			DefinitionCommitStart:  "c1",
			DefinitionCommitEnd:    "c1",
			LatestCommit:           "c1",
			RunID:                  runID,
			GoVersion:              "1.24.0",
			Docstring:              "Project docs.",
		}},
		Packages: []core.Package{{
			ID:                     packageID,
			ParentID:               projectID,
			ArtifactRef:            ref,
			Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
			IntroducedVersion:      versionStart,
			IntroducedCommit:       "c1",
			DefinitionVersionStart: versionStart,
			DefinitionVersionEnd:   versionEnd,
			DefinitionCommitStart:  "c1",
			DefinitionCommitEnd:    "c1",
			LatestCommit:           "c1",
			RunID:                  runID,
			Docstring:              "Package docs.",
		}},
		Blocks: []core.Block{{
			ID:                     blockID,
			ParentID:               packageID,
			ArtifactRef:            ref,
			Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
			IntroducedVersion:      versionStart,
			IntroducedCommit:       "c1",
			DefinitionVersionStart: versionStart,
			DefinitionVersionEnd:   versionEnd,
			DefinitionCommitStart:  "c1",
			DefinitionCommitEnd:    "c1",
			LatestCommit:           "c1",
			RunID:                  runID,
			Kind:                   core.BlockKindFunc,
			Visibility:             core.VisibilityPublic,
			FilePath:               "/tmp/hello.go",
			Content:                "func Hello() {}",
			Docstring:              "Hello docs.",
		}},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: projectID, ChildID: packageID},
			{ParentID: packageID, ChildID: blockID},
		},
	}

	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("write structural: %v", err)
	}
	return projectID, packageID, blockID
}

// fetchUID looks up a node uid by artifact_ref and id.
func fetchUID(t *testing.T, client *dgraphstore.Client, ref core.ArtifactRef, id string) string {
	t.Helper()

	scopeFilter := activationScopeFilter(ref)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s AND eq(id, %q)) { uid }
	}`, ref.String(), scopeFilter, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query uid: %v", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("decode uid: %v", err)
	}
	if len(result.Q) == 0 {
		return ""
	}
	return result.Q[0].UID
}

// fetchContainsIDs returns a set of child IDs for code.contains edges.
func fetchContainsIDs(t *testing.T, client *dgraphstore.Client, ref core.ArtifactRef, id string) map[string]bool {
	t.Helper()

	scopeFilter := activationScopeFilter(ref)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s AND eq(id, %q)) {
			code.contains { id }
		}
	}`, ref.String(), scopeFilter, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query contains: %v", err)
	}
	var result struct {
		Q []struct {
			Contains []struct {
				ID string `json:"id"`
			} `json:"code.contains"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("decode contains: %v", err)
	}
	found := make(map[string]bool)
	if len(result.Q) == 0 {
		return found
	}
	for _, node := range result.Q[0].Contains {
		if node.ID != "" {
			found[node.ID] = true
		}
	}
	return found
}

// findBranch returns the branch entry matching the artifact_ref.
func findBranch(index core.ArtifactIndex, ref core.ArtifactRef) (core.ArtifactIndexBranch, bool) {
	for _, branch := range index.Branches {
		if branch.ArtifactRef.String() == ref.String() {
			return branch, true
		}
	}
	return core.ArtifactIndexBranch{}, false
}

// countRunIDNodes counts code nodes still tagged with run_id.
func countRunIDNodes(t *testing.T, client *dgraphstore.Client, ref core.ArtifactRef, runID string) int {
	t.Helper()

	scopeFilter := activationScopeFilter(ref)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s AND eq(run_id, %q) AND (type(code.Project) OR type(code.Package) OR type(code.Block))) {
			count(uid)
		}
	}`, ref.String(), scopeFilter, runID)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query run_id: %v", err)
	}
	var result struct {
		Q []struct {
			Count int `json:"count"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("decode run_id count: %v", err)
	}
	if len(result.Q) == 0 {
		return 0
	}
	return result.Q[0].Count
}

// countNodesByRef counts code nodes for a artifact_ref.
func countNodesByRef(t *testing.T, client *dgraphstore.Client, ref core.ArtifactRef) int {
	t.Helper()

	scopeFilter := activationScopeFilter(ref)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s AND (type(code.Project) OR type(code.Package) OR type(code.Block))) {
			count(uid)
		}
	}`, ref.String(), scopeFilter)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query nodes: %v", err)
	}
	var result struct {
		Q []struct {
			Count int `json:"count"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("decode nodes: %v", err)
	}
	if len(result.Q) == 0 {
		return 0
	}
	return result.Q[0].Count
}

// activationScopeFilter returns the repo/branch filter for activation test queries.
func activationScopeFilter(ref core.ArtifactRef) string {
	if branch := strings.TrimSpace(ref.Branch); branch != "" {
		return fmt.Sprintf("eq(branch, %q)", branch)
	}
	return "has(id)"
}

// maxInt64Activation returns the max int64 sentinel for open intervals.
func maxInt64Activation() int64 {
	return int64(^uint64(0) >> 1)
}
