// Package enrichment provides integration tests for the enrichment service.
package enrichment

import (
	"context"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	ledgerdgraph "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	applogger "github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
	"github.com/evanmschultz/hylla/resources/llm"
	"github.com/evanmschultz/hylla/resources/prompts"
)

const (
	// dgraphImageEnrichment pins the integration test container to a known release.
	dgraphImageEnrichment = "dgraph/standalone:v25.1.0"
)

// testStructuredModelAllowlist returns a compact structured-model fixture for tests.
func testStructuredModelAllowlist() llm.StructuredModelAllowlist {
	return llm.StructuredModelAllowlist{
		Models: []llm.StructuredModel{
			{ProviderType: "openai", ModelID: "gpt-4o-mini-2024-07-18", ContextWindow: 128000},
		},
	}
}

// progressRecorder captures enrichment progress updates.
type progressRecorder struct {
	updates []core.ProgressUpdate
}

// Report records the progress update for assertions.
func (p *progressRecorder) Report(update core.ProgressUpdate) {
	p.updates = append(p.updates, update)
}

// TestService_Run_DegradesStructuredSummaryFailures verifies one bad structured summary does not abort the artifact run.
func TestService_Run_DegradesStructuredSummaryFailures(t *testing.T) {
	ctx, addr, client := startDgraphEnrichment(t)
	schema := loadSchemaEnrichment(t)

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

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	enricher := &flakyEnricher{failCount: 1}
	service, err := NewService(storage, ledger, enricher, enricher, templates, testStructuredModelAllowlist(), applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	blockID := "example.com/mod/Hello"

	block := core.Block{
		ID:                     blockID,
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindFunc,
		Visibility:             core.VisibilityPublic,
		Content:                "func Hello() {}",
		Docstring:              "Hello doc.",
	}

	if err := storage.WriteStructural(ctx, core.StructuralBatch{Blocks: []core.Block{block}}); err != nil {
		t.Fatalf("write structural: %v", err)
	}

	now := time.Now().UTC()
	task := core.IngestTask{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     blockID,
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}
	if err := ledger.CreateTasks(ctx, []core.IngestTask{task}); err != nil {
		t.Fatalf("create task: %v", err)
	}

	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.2,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(ctx, req); err != nil {
		t.Fatalf("expected degraded run to complete, got %v", err)
	}

	failed, ok, err := ledger.GetTask(ctx, ref, blockID, versionStart)
	if err != nil {
		t.Fatalf("get task: %v", err)
	}
	if !ok {
		t.Fatalf("expected task")
	}
	if failed.Attempts != 1 {
		t.Fatalf("expected 1 attempt, got %d", failed.Attempts)
	}
	if failed.Error == "" {
		t.Fatalf("expected degraded task error to be recorded")
	}
	if failed.Status != core.IngestTaskDegraded {
		t.Fatalf("expected degraded task to remain retryable, got %s", failed.Status)
	}
	if failed.InputDigest != "" {
		t.Fatalf("expected degraded task to avoid reused digest, got %q", failed.InputDigest)
	}

	snapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{blockID}, versionStart, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("lookup snapshot: %v", err)
	}
	snapshot, ok := snapshots[blockID]
	if !ok {
		t.Fatalf("expected snapshot")
	}
	if snapshot.Summary != "" {
		t.Fatalf("expected degraded summary to stay empty, got %q", snapshot.Summary)
	}
	if snapshot.Enriched {
		t.Fatalf("expected degraded snapshot to remain unenriched")
	}
}

// TestService_Run_ContainerSummaries verifies package/project summaries and progress updates.
func TestService_Run_ContainerSummaries(t *testing.T) {
	ctx, addr, client := startDgraphEnrichment(t)
	schema := loadSchemaEnrichment(t)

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

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	enricher := &flakyEnricher{failCount: 0}
	service, err := NewService(storage, ledger, enricher, enricher, templates, testStructuredModelAllowlist(), applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	projectID := "project:example.com/mod"
	packageID := "example.com/mod/pkg"

	project := core.Project{
		ID:                     projectID,
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Docstring:              "Project doc.",
	}
	pkg := core.Package{
		ID:                     packageID,
		ParentID:               projectID,
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Docstring:              "Package doc.",
	}

	batch := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkg},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: projectID, ChildID: packageID},
		},
	}
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("write structural: %v", err)
	}

	now := time.Now().UTC()
	tasks := []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     projectID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     packageID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}
	if err := ledger.CreateTasks(ctx, tasks); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	recorder := &progressRecorder{}
	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.2,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
		Progress:            recorder.Report,
	}

	if _, err := service.Run(ctx, req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	for _, id := range []string{projectID, packageID} {
		task, ok, err := ledger.GetTask(ctx, ref, id, versionStart)
		if err != nil {
			t.Fatalf("get task: %v", err)
		}
		if !ok {
			t.Fatalf("expected task for %s", id)
		}
		if task.Status != core.IngestTaskEnriched {
			t.Fatalf("expected enriched status for %s, got %s", id, task.Status)
		}
	}

	packageSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{packageID}, versionStart, core.EnrichmentNodePackage)
	if err != nil {
		t.Fatalf("lookup package snapshots: %v", err)
	}
	if snapshot, ok := packageSnapshots[packageID]; !ok || snapshot.Summary == "" {
		t.Fatalf("expected package summary")
	}
	projectSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{projectID}, versionStart, core.EnrichmentNodeProject)
	if err != nil {
		t.Fatalf("lookup project snapshots: %v", err)
	}
	if snapshot, ok := projectSnapshots[projectID]; !ok || snapshot.Summary == "" {
		t.Fatalf("expected project summary")
	}

	if len(recorder.updates) == 0 {
		t.Fatalf("expected progress updates")
	}
	last := recorder.updates[len(recorder.updates)-1]
	if last.Total != 2 {
		t.Fatalf("expected total 2, got %d", last.Total)
	}
	if last.Completed != 2 {
		t.Fatalf("expected completed 2, got %d", last.Completed)
	}
	if last.Phase != core.ProgressPhaseEnrichment {
		t.Fatalf("expected enrichment phase, got %q", last.Phase)
	}
}

// TestService_Run_BlockContainmentCycle verifies cycles between parent/child blocks still enrich.
func TestService_Run_BlockContainmentCycle(t *testing.T) {
	ctx, addr, client := startDgraphEnrichment(t)
	schema := loadSchemaEnrichment(t)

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

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	enricher := &flakyEnricher{failCount: 0}
	service, err := NewService(storage, ledger, enricher, enricher, templates, testStructuredModelAllowlist(), applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	structID := "example.com/mod/Greeter"
	methodID := "example.com/mod/Greeter.Say"

	structBlock := core.Block{
		ID:                     structID,
		ParentID:               "example.com/mod/pkg",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindStruct,
		Visibility:             core.VisibilityPublic,
		Content:                "Greeter struct { Name string }",
		Docstring:              "Greeter doc.",
	}

	methodBlock := core.Block{
		ID:                     methodID,
		ParentID:               structID,
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindMethod,
		ReceiverTypeID:         structID,
		Visibility:             core.VisibilityPublic,
		DepsProject:            []string{structID},
		Content:                "func (g Greeter) Say() string { return \"hello\" }",
		Docstring:              "Say doc.",
	}

	batch := core.StructuralBatch{
		Blocks: []core.Block{structBlock, methodBlock},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: structID, ChildID: methodID},
		},
	}
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("write structural: %v", err)
	}

	now := time.Now().UTC()
	tasks := []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     structID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     methodID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}
	if err := ledger.CreateTasks(ctx, tasks); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.2,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(ctx, req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	for _, id := range []string{structID, methodID} {
		task, ok, err := ledger.GetTask(ctx, ref, id, versionStart)
		if err != nil {
			t.Fatalf("get task: %v", err)
		}
		if !ok {
			t.Fatalf("expected task for %s", id)
		}
		if task.Status != core.IngestTaskEnriched {
			t.Fatalf("expected enriched status for %s, got %s", id, task.Status)
		}
	}

	snapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{structID, methodID}, versionStart, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("lookup snapshots: %v", err)
	}
	for _, id := range []string{structID, methodID} {
		snapshot, ok := snapshots[id]
		if !ok {
			t.Fatalf("expected snapshot for %s", id)
		}
		if snapshot.Summary == "" {
			t.Fatalf("expected summary for %s", id)
		}
		if len(snapshot.SummaryEmbedding) == 0 {
			t.Fatalf("expected summary embedding for %s", id)
		}
		if len(snapshot.ContentEmbedding) == 0 {
			t.Fatalf("expected content embedding for %s", id)
		}
		if len(snapshot.DocstringEmbedding) == 0 {
			t.Fatalf("expected docstring embedding for %s", id)
		}
	}
}

// TestService_Run_BlockContainmentTransitiveAncestorCycle verifies transitive child-to-ancestor cycles do not stall enrichment.
func TestService_Run_BlockContainmentTransitiveAncestorCycle(t *testing.T) {
	ctx, addr, client := startDgraphEnrichment(t)
	schema := loadSchemaEnrichment(t)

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

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	enricher := &flakyEnricher{failCount: 0}
	service, err := NewService(storage, ledger, enricher, enricher, templates, testStructuredModelAllowlist(), applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	typeID := "example.com/mod/AggregateStatus"
	methodID := "example.com/mod/AggregateStatus.Validate"
	constID := "example.com/mod/AggregateStatusFailure"

	typeBlock := core.Block{
		ID:                     typeID,
		ParentID:               "example.com/mod/pkg",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindTypeAlias,
		Visibility:             core.VisibilityPublic,
		Content:                "type AggregateStatus string",
		Docstring:              "AggregateStatus doc.",
	}
	methodBlock := core.Block{
		ID:                     methodID,
		ParentID:               typeID,
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindMethod,
		ReceiverTypeID:         typeID,
		Visibility:             core.VisibilityPublic,
		DepsProject:            []string{constID},
		Content:                "func (s AggregateStatus) Validate() error { return nil }",
		Docstring:              "Validate doc.",
	}
	constBlock := core.Block{
		ID:                     constID,
		ParentID:               "example.com/mod/pkg",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindConst,
		Visibility:             core.VisibilityPublic,
		DepsProject:            []string{typeID},
		Content:                "const AggregateStatusFailure AggregateStatus = \"failure\"",
		Docstring:              "AggregateStatusFailure doc.",
	}

	batch := core.StructuralBatch{
		Blocks: []core.Block{typeBlock, methodBlock, constBlock},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: typeID, ChildID: methodID},
		},
	}
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("write structural: %v", err)
	}

	now := time.Now().UTC()
	tasks := []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     typeID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     methodID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     constID,
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}
	if err := ledger.CreateTasks(ctx, tasks); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.2,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(ctx, req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	for _, id := range []string{typeID, methodID, constID} {
		task, ok, err := ledger.GetTask(ctx, ref, id, versionStart)
		if err != nil {
			t.Fatalf("get task: %v", err)
		}
		if !ok {
			t.Fatalf("expected task for %s", id)
		}
		if task.Status != core.IngestTaskEnriched {
			t.Fatalf("expected enriched status for %s, got %s", id, task.Status)
		}
	}
}

// TestService_Run_IndependentBranchesAdvanceOnRealStorage verifies one fast branch can finish while an unrelated branch is still blocked.
func TestService_Run_IndependentBranchesAdvanceOnRealStorage(t *testing.T) {
	ctx, addr, client := startDgraphEnrichment(t)
	schema := loadSchemaEnrichment(t)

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

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	probe := &schedulerProbeEnricher{
		started: make(chan string, 8),
		release: map[string]chan struct{}{
			"SlowLeaf": make(chan struct{}),
		},
	}
	service, err := NewService(storage, ledger, probe, probe, templates, testStructuredModelAllowlist(), applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	blockSlow := core.Block{
		ID:                     "slow",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindFunc,
		Visibility:             core.VisibilityPublic,
		Content:                "func SlowLeaf() {}",
		Docstring:              "Slow leaf.",
	}
	blockFast := core.Block{
		ID:                     "fast",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindFunc,
		Visibility:             core.VisibilityPublic,
		Content:                "func FastLeaf() {}",
		Docstring:              "Fast leaf.",
	}
	blockParentFast := core.Block{
		ID:                     "parentFast",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindFunc,
		Visibility:             core.VisibilityPublic,
		Content:                "func ParentFast() {}",
		Docstring:              "Parent fast.",
		SummaryContextIDs:      []string{"fast"},
		SummaryDepProjectIDs:   []string{"fast"},
		DepsProject:            []string{"fast"},
	}
	blockParentSlow := core.Block{
		ID:                     "parentSlow",
		ArtifactRef:            ref,
		Version:                core.VersionInterval{Start: versionStart, End: maxInt64Enrichment()},
		IntroducedVersion:      versionStart,
		DefinitionVersionStart: versionStart,
		DefinitionVersionEnd:   maxInt64Enrichment(),
		Kind:                   core.BlockKindFunc,
		Visibility:             core.VisibilityPublic,
		Content:                "func ParentSlow() {}",
		Docstring:              "Parent slow.",
		SummaryContextIDs:      []string{"slow"},
		SummaryDepProjectIDs:   []string{"slow"},
		DepsProject:            []string{"slow"},
	}
	if err := storage.WriteStructural(ctx, core.StructuralBatch{
		Blocks: []core.Block{blockSlow, blockFast, blockParentFast, blockParentSlow},
	}); err != nil {
		t.Fatalf("write structural: %v", err)
	}

	now := time.Now().UTC()
	if err := ledger.CreateTasks(ctx, []core.IngestTask{
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "slow", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "fast", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "parentFast", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "parentSlow", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
	}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.2,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	done := make(chan error, 1)
	go func() {
		_, runErr := service.Run(ctx, req)
		done <- runErr
	}()

	waitForProbeStarts(t, probe.started, "SlowLeaf", "FastLeaf")
	waitForProbeStarts(t, probe.started, "ParentFast")
	assertProbeNotStarted(t, probe.started, "ParentSlow")
	close(probe.release["SlowLeaf"])
	waitForProbeStarts(t, probe.started, "ParentSlow")

	select {
	case runErr := <-done:
		if runErr != nil {
			t.Fatalf("run enrichment: %v", runErr)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("run enrichment did not complete")
	}
}

// flakyEnricher simulates transient enrichment failures.
type flakyEnricher struct {
	mu        sync.Mutex
	failCount int
}

// Summarize fails once, then returns a stable summary.
func (f *flakyEnricher) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	_ = ctx
	f.mu.Lock()
	if f.failCount > 0 {
		f.failCount--
		f.mu.Unlock()
		return core.SummaryResult{}, fmt.Errorf("synthetic failure")
	}
	f.mu.Unlock()
	telemetry := core.LLMResponseTelemetry{
		ProviderType:   "openai",
		ProviderRef:    "openai/default",
		ModelRequested: req.Model,
		ModelReported:  req.Model,
		Operation:      "completion",
		Usage: core.UsageTotals{
			InputTokens:  64,
			OutputTokens: 16,
			TotalTokens:  80,
		},
	}
	if req.Schema != nil {
		return core.SummaryResult{
			Text:      `{"summary":"summary","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`,
			Model:     req.Model,
			Telemetry: telemetry,
		}, nil
	}
	return core.SummaryResult{Text: "summary", Model: req.Model, Telemetry: telemetry}, nil
}

// Embed returns deterministic embeddings for each input.
func (f *flakyEnricher) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	_ = ctx
	vectors := make([][]float32, 0, len(req.Inputs))
	for range req.Inputs {
		vectors = append(vectors, []float32{0.1, 0.2, 0.3})
	}
	return core.EmbeddingResult{
		Vectors: vectors,
		Model:   req.Model,
		Telemetry: core.LLMResponseTelemetry{
			ProviderType:   "openai",
			ProviderRef:    "openai/default",
			ModelRequested: req.Model,
			ModelReported:  req.Model,
			Operation:      "embedding",
			Usage: core.UsageTotals{
				InputTokens:         int64(len(req.Inputs) * 32),
				TotalTokens:         int64(len(req.Inputs) * 32),
				EstimatedInputCount: int64(len(req.Inputs)),
			},
		},
	}, nil
}

// startDgraphEnrichment provisions a Dgraph container for integration tests, reusing when configured.
func startDgraphEnrichment(t *testing.T) (context.Context, string, *dgraphstore.Client) {
	t.Helper()

	ctx, addr := testutil.StartDgraphContainer(t, dgraphImageEnrichment)
	client, err := dgraphstore.Open(addr)
	if err != nil {
		t.Fatalf("open dgraph: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	return ctx, addr, client
}

// loadSchemaEnrichment reads the canonical schema for integration tests.
func loadSchemaEnrichment(t *testing.T) string {
	t.Helper()

	path := filepath.Join("..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read schema: %v", err)
	}
	return string(data)
}

// maxInt64Enrichment returns the max int64 sentinel for open intervals.
func maxInt64Enrichment() int64 {
	return int64(^uint64(0) >> 1)
}
