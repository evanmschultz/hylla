// Package cli provides tests for MCP ingest helpers.
package cli

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/mark3labs/mcp-go/mcp"
	mcpserver "github.com/mark3labs/mcp-go/server"
)

// TestResolveEnrichmentMode_Default verifies defaulting behavior.
func TestResolveEnrichmentMode_Default(t *testing.T) {
	t.Parallel()
	config := defaultTestConfig()
	mode, err := resolveEnrichmentMode("", config)
	if err != nil {
		t.Fatalf("resolveEnrichmentMode: %v", err)
	}
	if mode != core.EnrichmentModeFull {
		t.Fatalf("expected default mode %q, got %q", core.EnrichmentModeFull, mode)
	}
}

// TestResolveEnrichmentMode_Invalid verifies invalid mode handling.
func TestResolveEnrichmentMode_Invalid(t *testing.T) {
	t.Parallel()
	if _, err := resolveEnrichmentMode("invalid", defaultTestConfig()); err == nil {
		t.Fatalf("expected invalid mode error")
	}
}

// TestEnableDeepGoplsDebugLogging_MCPPathUsesExplicitFlag verifies MCP ingest wiring honors the explicit deep-debug gate.
func TestEnableDeepGoplsDebugLogging_MCPPathUsesExplicitFlag(t *testing.T) {
	t.Parallel()

	config := defaultTestConfig()
	config.CLI.LogLevel = "debug"
	config.LSP.DebugLogging = false
	if enableDeepGoplsDebugLogging(config) {
		t.Fatalf("expected MCP ingest not to enable deep gopls tracing from CLI debug alone")
	}

	config.LSP.DebugLogging = true
	if !enableDeepGoplsDebugLogging(config) {
		t.Fatalf("expected MCP ingest to honor the explicit LSP deep-debug flag")
	}
}

// TestShouldAllowSnapshotFallback verifies bootstrap runs do not trigger snapshot-wide enrichment fallback.
func TestShouldAllowSnapshotFallback(t *testing.T) {
	t.Parallel()
	plan := structuralPlan{RunStructural: true, FromRev: ""}
	if !shouldAllowSnapshotFallback(plan, false) {
		t.Fatalf("expected snapshot fallback for full structural run without bootstrap")
	}
	if shouldAllowSnapshotFallback(plan, true) {
		t.Fatalf("expected snapshot fallback to be disabled when bootstrap was applied")
	}
	if shouldAllowSnapshotFallback(structuralPlan{RunStructural: true, FromRev: "abc1234"}, false) {
		t.Fatalf("expected snapshot fallback disabled when diff base is present")
	}
	if shouldAllowSnapshotFallback(structuralPlan{RunStructural: false, FromRev: ""}, false) {
		t.Fatalf("expected snapshot fallback disabled when structural run is skipped")
	}
}

// TestUpdateRepoMetadata_EmbeddingsOnly verifies metadata updates for embeddings-only mode.
func TestUpdateRepoMetadata_EmbeddingsOnly(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, EnrichmentModels: `{"provider":"openai"}`},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(1),
	}
	server := newTestMCPServer(storage)
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	if err := server.updateRepoMetadata(context.Background(), graph, repoRef, repoEnrichmentUpdate{
		Mode:           core.EnrichmentModeEmbeddingsOnly,
		EmbeddingModel: "embed-model",
		Status:         core.EnrichmentStatusComplete,
	}); err != nil {
		t.Fatalf("updateRepoMetadata: %v", err)
	}
	if storage.upsertRepoMetadata.EmbeddingMode != core.EmbeddingModeContentDocstring {
		t.Fatalf("expected content/docstring embedding mode")
	}
	if storage.upsertRepoMetadata.SummaryAvailable {
		t.Fatalf("expected summary_available false")
	}
	if storage.upsertRepoMetadata.EmbeddingModel != "embed-model" {
		t.Fatalf("expected embedding model set")
	}
	if storage.upsertRepoMetadata.EnrichmentModels != "" {
		t.Fatalf("expected stale summary provenance to be cleared, got %q", storage.upsertRepoMetadata.EnrichmentModels)
	}
}

// TestEmbedQueryText_MissingProvider verifies missing provider refs error.
func TestEmbedQueryText_MissingProvider(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	server.config.Providers = core.ProviderRegistry{}
	server.config.Embedding.ProviderRef = ""
	if _, err := server.embedQueryText(context.Background(), "text", ""); err == nil {
		t.Fatalf("expected missing provider error")
	}
}

// TestEmbedQueryText_EmptyModel verifies empty model errors after provider resolution.
func TestEmbedQueryText_EmptyModel(t *testing.T) {
	server := newTestMCPServer(&stubStorage{})
	server.config.Providers = core.ProviderRegistry{
		"embed": {
			Type:      "openai",
			APIKeyEnv: "TEST_API_KEY",
		},
	}
	server.config.Embedding.ProviderRef = "embed"
	server.config.Embedding.Model = ""
	t.Setenv("TEST_API_KEY", "dummy-key")
	if _, err := server.embedQueryText(context.Background(), "text", ""); err == nil {
		t.Fatalf("expected empty model error")
	}
}

// TestHandleIngest_NilServer verifies nil server handling.
func TestHandleIngest_NilServer(t *testing.T) {
	t.Parallel()
	var server *mcpServer
	result, err := server.handleIngest(context.Background(), mcp.CallToolRequest{})
	if err != nil {
		t.Fatalf("handleIngest error: %v", err)
	}
	if result == nil || !result.IsError {
		t.Fatalf("expected error result for nil server")
	}
}

// TestHandleIngest_InvalidRepoURL verifies invalid repo URLs return errors.
func TestHandleIngest_InvalidRepoURL(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"source_url": "not-a-url",
			},
		},
	}
	result, err := server.handleIngest(context.Background(), req)
	if err != nil {
		t.Fatalf("handleIngest: %v", err)
	}
	if result == nil || !result.IsError {
		t.Fatalf("expected error result")
	}
}

// TestTaskNotifierFromContext_NoServer verifies notifier is nil without MCP server context.
func TestTaskNotifierFromContext_NoServer(t *testing.T) {
	t.Parallel()
	if notifier := taskNotifierFromContext(&stubLogger{}, context.Background()); notifier != nil {
		t.Fatalf("expected nil notifier without MCP server context")
	}
}

// TestSendTaskProgressNotification_ContextClient verifies direct context-client notifications.
func TestSendTaskProgressNotification_ContextClient(t *testing.T) {
	t.Parallel()
	server := mcpserver.NewMCPServer("test", "dev")
	session := &testMCPClientSession{
		id:          "session-a",
		initialized: true,
		ch:          make(chan mcp.JSONRPCNotification, 2),
	}
	if err := server.RegisterSession(context.Background(), session); err != nil {
		t.Fatalf("RegisterSession: %v", err)
	}
	sessionCtx := server.WithContext(context.Background(), session)
	payload := map[string]any{"task_id": "task-1"}
	if err := sendTaskProgressNotification(server, sessionCtx, payload); err != nil {
		t.Fatalf("sendTaskProgressNotification: %v", err)
	}
	select {
	case notification := <-session.ch:
		if notification.Method != "hylla.task.progress" {
			t.Fatalf("method = %q, want hylla.task.progress", notification.Method)
		}
	default:
		t.Fatalf("expected notification for specific session")
	}
}

// TestSendTaskProgressNotification_FallbackBroadcast verifies missing-session fallback broadcasts to active clients.
func TestSendTaskProgressNotification_FallbackBroadcast(t *testing.T) {
	t.Parallel()
	server := mcpserver.NewMCPServer("test", "dev")
	sessionA := &testMCPClientSession{
		id:          "session-a",
		initialized: true,
		ch:          make(chan mcp.JSONRPCNotification, 2),
	}
	sessionB := &testMCPClientSession{
		id:          "session-b",
		initialized: true,
		ch:          make(chan mcp.JSONRPCNotification, 2),
	}
	if err := server.RegisterSession(context.Background(), sessionA); err != nil {
		t.Fatalf("RegisterSession(sessionA): %v", err)
	}
	if err := server.RegisterSession(context.Background(), sessionB); err != nil {
		t.Fatalf("RegisterSession(sessionB): %v", err)
	}
	payload := map[string]any{"task_id": "task-2"}
	if err := sendTaskProgressNotification(server, context.Background(), payload); err != nil {
		t.Fatalf("sendTaskProgressNotification: %v", err)
	}
	for _, session := range []*testMCPClientSession{sessionA, sessionB} {
		select {
		case notification := <-session.ch:
			if notification.Method != "hylla.task.progress" {
				t.Fatalf("method = %q, want hylla.task.progress", notification.Method)
			}
		default:
			t.Fatalf("expected broadcast notification for session %q", session.id)
		}
	}
}

// testMCPClientSession is a minimal in-memory MCP session for notification tests.
type testMCPClientSession struct {
	id          string
	initialized bool
	ch          chan mcp.JSONRPCNotification
}

// SessionID returns the stable session identifier.
func (s *testMCPClientSession) SessionID() string { return s.id }

// NotificationChannel returns the channel used for server notifications.
func (s *testMCPClientSession) NotificationChannel() chan<- mcp.JSONRPCNotification { return s.ch }

// Initialize marks the session initialized.
func (s *testMCPClientSession) Initialize() { s.initialized = true }

// Initialized reports whether the session completed initialization.
func (s *testMCPClientSession) Initialized() bool { return s.initialized }

// TestRunFullEnrichment_EmptyAddr verifies missing graph addresses fail fast.
func TestRunFullEnrichment_EmptyAddr(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	_, _, err := server.runFullEnrichment(context.Background(), &graphTarget{}, structuralRequest(), nil, nil, nil, nil)
	if err == nil {
		t.Fatalf("expected empty addr error")
	}
}

// TestRunEmbeddingsOnly_MissingProvider verifies embedding-only runs fail without a provider.
func TestRunEmbeddingsOnly_MissingProvider(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	server.config.Providers = core.ProviderRegistry{}
	server.config.Embedding.ProviderRef = ""
	_, err := server.runEmbeddingsOnly(context.Background(), &graphTarget{storage: &stubStorage{}}, structuralRequest(), nil, nil, nil, nil)
	if err == nil {
		t.Fatalf("expected missing provider error")
	}
}

// TestRunEmbeddingsOnly_UsesSharedPostStructural verifies MCP embeddings-only mode routes through the shared post-structural helper.
func TestRunEmbeddingsOnly_UsesSharedPostStructural(t *testing.T) {
	original := runEmbeddingsOnlyWithSharedPostStructuralForCLI
	defer func() {
		runEmbeddingsOnlyWithSharedPostStructuralForCLI = original
	}()
	called := false
	runEmbeddingsOnlyWithSharedPostStructuralForCLI = func(_ context.Context, _ ports.StoragePort, dgraphAddr string, _ ports.Logger, _ core.Config, req structural.Request, embeddingModel string, blockIDs, packageIDs, projectIDs []string, progress core.ProgressReporter) (core.LLMRunReport, error) {
		called = true
		if dgraphAddr != "localhost:9080" {
			t.Fatalf("dgraphAddr = %q, want localhost:9080", dgraphAddr)
		}
		if req.ArtifactRef.ArtifactID == "" {
			t.Fatalf("expected artifact ref to be preserved")
		}
		if embeddingModel == "" {
			t.Fatalf("expected embedding model to be resolved")
		}
		if progress == nil {
			t.Fatalf("expected embeddings progress reporter to be preserved")
		}
		if len(blockIDs) != 1 || blockIDs[0] != "block-1" {
			t.Fatalf("blockIDs = %v, want [block-1]", blockIDs)
		}
		return core.LLMRunReport{}, nil
	}

	server := newTestMCPServer(&stubStorage{})
	graph := &graphTarget{name: "local", backend: "dgraph", addr: "localhost:9080", storage: &stubStorage{}}
	_, err := server.runEmbeddingsOnly(context.Background(), graph, structuralRequest(), []string{"block-1"}, nil, nil, func(_ core.ProgressUpdate) {})
	if err != nil {
		t.Fatalf("runEmbeddingsOnly: %v", err)
	}
	if !called {
		t.Fatalf("expected MCP embeddings-only path to use shared post-structural helper")
	}
}

// TestRunIngest_MissingRepoSource verifies missing repo inputs fail fast.
func TestRunIngest_MissingRepoSource(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	graph := &graphTarget{name: "local", backend: "dgraph", storage: &stubStorage{}}
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{}); err == nil {
		t.Fatalf("expected missing repo source error")
	}
}

// TestRunIngest_NilGraph verifies nil graph errors.
func TestRunIngest_NilGraph(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	if err := server.runIngest(context.Background(), &taskState{}, nil, ingestArgs{}); err == nil {
		t.Fatalf("expected nil graph error")
	}
}

// TestRunIngest_GoplsMissing verifies ingest fails when gopls is unavailable.
func TestRunIngest_GoplsMissing(t *testing.T) {
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := []byte("package main\n\nfunc main() {}\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), source, 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	storage := &stubStorage{}
	graph := &graphTarget{
		name:    "local",
		backend: "dgraph",
		storage: storage,
	}
	server := newTestMCPServer(storage)
	t.Setenv("PATH", "")
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{SourceDir: repoRoot}); err == nil {
		t.Fatalf("expected gopls failure")
	}
}

// TestRunIngest_SkipStructural verifies ingest skips structural when no Go diff exists.
func TestRunIngest_SkipStructural(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := []byte("package main\n\nfunc main() {}\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), source, 0o644); err != nil {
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
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	firstCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("note"), 0o644); err != nil {
		t.Fatalf("write README: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add README: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "docs"); err != nil {
		t.Fatalf("git commit README: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
			IngestSnapshot:       1,
			LastStructuralCommit: strings.TrimSpace(firstCommit),
		},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		Commit:         strings.TrimSpace(secondCommit),
		Branch:         "main",
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
	}
	if storage.upsertRepoMetadata.IngestSnapshot != 1 {
		t.Fatalf("expected snapshot to remain 1, got %d", storage.upsertRepoMetadata.IngestSnapshot)
	}
}

// TestRunIngest_FullSkipStructural_NoSnapshotFallback verifies full-mode no-op updates avoid snapshot-wide fallback queries.
func TestRunIngest_FullSkipStructural_NoSnapshotFallback(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := []byte("package main\n\nfunc main() {}\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), source, 0o644); err != nil {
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
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	firstCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("note"), 0o644); err != nil {
		t.Fatalf("write README: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add README: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "docs"); err != nil {
		t.Fatalf("git commit README: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
			IngestSnapshot:       1,
			LastStructuralCommit: strings.TrimSpace(firstCommit),
		},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	err = server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		Commit:         strings.TrimSpace(secondCommit),
		Branch:         "main",
		EnrichmentMode: core.EnrichmentModeFull,
	})
	if err == nil {
		t.Fatalf("expected full enrichment error with empty graph address")
	}
	if !strings.Contains(err.Error(), "graph dgraph addr is empty") {
		t.Fatalf("unexpected error: %v", err)
	}
	if storage.lastQuery != "" {
		t.Fatalf("expected no snapshot fallback query for no-op full ingest, got query %q", storage.lastQuery)
	}
}

// TestRunIngest_RejectsPreviouslyIngestedCommit verifies historical duplicate commits are blocked.
func TestRunIngest_RejectsPreviouslyIngestedCommit(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := []byte("package main\n\nfunc main() {}\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), source, 0o644); err != nil {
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
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	firstCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("note"), 0o644); err != nil {
		t.Fatalf("write README: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "README.md"); err != nil {
		t.Fatalf("git add README: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "docs"); err != nil {
		t.Fatalf("git commit README: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
			IngestSnapshot:       2,
			LastStructuralCommit: strings.TrimSpace(secondCommit),
			IngestSnapshotLedger: []core.SnapshotEntry{
				{VersionInt: 1, Commit: strings.TrimSpace(firstCommit)},
				{VersionInt: 2, Commit: strings.TrimSpace(secondCommit)},
			},
		},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	err = server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		Commit:         strings.TrimSpace(firstCommit),
		Branch:         "main",
		EnrichmentMode: core.EnrichmentModeFull,
	})
	if err == nil {
		t.Fatalf("expected duplicate commit ingest to fail")
	}
	if !strings.Contains(err.Error(), "already ingested") {
		t.Fatalf("unexpected error: %v", err)
	}
}

// TestRunIngest_DuplicateCommitRefreshesMetadata verifies duplicate same-commit full ingests refresh metadata instead of failing.
func TestRunIngest_DuplicateCommitRefreshesMetadata(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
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
	if _, err := runGit(context.Background(), repoRoot, "tag", "v0.1.0", commit); err != nil {
		t.Fatalf("git tag: %v", err)
	}

	repoRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          repoRef,
			CurrentSnapshot:      2,
			IngestSnapshot:       2,
			LastStructuralCommit: commit,
			LastEnrichmentCommit: commit,
			EnrichmentStatus:     core.EnrichmentStatusComplete,
			IngestSnapshotLedger: []core.SnapshotEntry{
				{VersionInt: 2, Commit: commit},
			},
		},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		Commit:         commit,
		Branch:         "main",
		EnrichmentMode: core.EnrichmentModeFull,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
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

// TestRunIngest_DuplicateCommitRefreshesMetadata_NestedModule verifies duplicate same-commit refresh keeps nested module version metadata scoped to the nested artifact.
func TestRunIngest_DuplicateCommitRefreshesMetadata_NestedModule(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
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
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          repoRef,
			CurrentSnapshot:      3,
			IngestSnapshot:       3,
			LastStructuralCommit: commit,
			LastEnrichmentCommit: commit,
			EnrichmentStatus:     core.EnrichmentStatusComplete,
			IngestSnapshotLedger: []core.SnapshotEntry{
				{VersionInt: 3, Commit: commit},
			},
		},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      filepath.Join(repoRoot, "codec"),
		ArtifactID:     repoRef.ArtifactID,
		Commit:         commit,
		Branch:         "main",
		EnrichmentMode: core.EnrichmentModeFull,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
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

// TestRunIngest_PersistsRepoSummaryDocs verifies MCP ingest stores README and other top-level markdown docs in artifact metadata.
func TestRunIngest_PersistsRepoSummaryDocs(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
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
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		ArtifactID:     "example.com/repo",
		Commit:         commit,
		Branch:         "main",
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
	}
	if storage.upsertRepoMetadata.ReadmeMarkdown != "# Example\n\nReadme body." {
		t.Fatalf("ReadmeMarkdown = %q", storage.upsertRepoMetadata.ReadmeMarkdown)
	}
	if !strings.Contains(storage.upsertRepoMetadata.TopLevelMarkdownDocs, "ARCHITECTURE.md") {
		t.Fatalf("TopLevelMarkdownDocs = %q", storage.upsertRepoMetadata.TopLevelMarkdownDocs)
	}
}

// TestRunIngest_BranchBootstrapExactCommit_NoOp verifies first ingest on a new branch reuses baseline lineage and exits as a no-op when the target commit already exists.
func TestRunIngest_BranchBootstrapExactCommit_NoOp(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := []byte("package main\n\nfunc main() {}\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), source, 0o644); err != nil {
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
						{ArtifactRef: core.ArtifactRef{ArtifactID: repoID, Branch: sourceBranch}, CurrentSnapshot: 1, LastProcessedCommit: commit, TargetCommit: commit},
					},
				},
				ok: true,
			},
		},
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			repoID + "@" + sourceBranch: {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: repoID, Branch: sourceBranch},
					CurrentSnapshot:      1,
					IngestSnapshot:       1,
					LastStructuralCommit: commit,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: commit}},
				},
				ok: true,
			},
		},
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		ArtifactID:     repoID,
		Branch:         targetBranch,
		Commit:         commit,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
	}
	if len(storage.copyBranchCalls) != 1 {
		t.Fatalf("expected one copy branch call, got %d", len(storage.copyBranchCalls))
	}
	call := storage.copyBranchCalls[0]
	if call.sourceRef.String() != repoID+"@"+sourceBranch {
		t.Fatalf("unexpected source ref: %s", call.sourceRef.String())
	}
	if call.targetRef.String() != repoID+"@"+targetBranch {
		t.Fatalf("unexpected target ref: %s", call.targetRef.String())
	}
	if storage.upsertRepoMetadata.ArtifactRef.String() != repoID+"@"+targetBranch {
		t.Fatalf("expected target branch metadata upsert, got %s", storage.upsertRepoMetadata.ArtifactRef.String())
	}
}

// TestRunIngest_ExplicitBranchWithoutCommit_UsesBranchHead verifies explicit branch ingests target the branch head even when the checkout remains on main.
func TestRunIngest_ExplicitBranchWithoutCommit_UsesBranchHead(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init", "-b", "main"); err != nil {
		if _, fallbackErr := runGit(context.Background(), repoRoot, "init"); fallbackErr != nil {
			t.Fatalf("git init: %v", err)
		}
		if _, fallbackErr := runGit(context.Background(), repoRoot, "branch", "-m", "main"); fallbackErr != nil {
			t.Fatalf("git branch -m main fallback: %v", fallbackErr)
		}
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	mainCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse main: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "checkout", "-b", "feature/bootstrap"); err != nil {
		t.Fatalf("git checkout feature/bootstrap: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "branch.go"), []byte("package main\n\nconst branchOnly = true\n"), 0o644); err != nil {
		t.Fatalf("write branch.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "branch.go"); err != nil {
		t.Fatalf("git add branch.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "branch"); err != nil {
		t.Fatalf("git commit branch: %v", err)
	}
	branchCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse branch: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "checkout", "main"); err != nil {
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
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		ArtifactID:     repoID,
		Branch:         "feature/bootstrap",
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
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

// TestRunIngest_BranchBootstrapFailure_RollsBackTargetBranch verifies failed ingest runs do not leave copied branch baselines behind.
func TestRunIngest_BranchBootstrapFailure_RollsBackTargetBranch(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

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

	const repoID = "example.com/repo"
	storage := &stubStorage{
		installErr: fmt.Errorf("install schema: boom"),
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
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	err = server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		ArtifactID:     repoID,
		Branch:         "feature/bootstrap",
		Commit:         strings.TrimSpace(branchCommit),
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
	if storage.deleteBranchCalls[0].String() != repoID+"@feature/bootstrap" {
		t.Fatalf("delete branch call = %s, want %s", storage.deleteBranchCalls[0].String(), repoID+"@feature/bootstrap")
	}
}

// TestRunIngest_BackfillStructuralOnly_SkipsActivation verifies backfill ingests do not move current_snapshot to an older commit by default.
func TestRunIngest_BackfillStructuralOnly_SkipsActivation(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	goMod := []byte("module example.com/repo\n\ngo 1.25\n")
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), goMod, 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init", "-b", "main"); err != nil {
		if _, fallbackErr := runGit(context.Background(), repoRoot, "init"); fallbackErr != nil {
			t.Fatalf("git init: %v", err)
		}
		if _, fallbackErr := runGit(context.Background(), repoRoot, "branch", "-m", "main"); fallbackErr != nil {
			t.Fatalf("git branch -m main fallback: %v", fallbackErr)
		}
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
	if err := os.WriteFile(filepath.Join(repoRoot, "second.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatalf("write second.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "second.go"); err != nil {
		t.Fatalf("git add second.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "third.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatalf("write third.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "third.go"); err != nil {
		t.Fatalf("git add third.go: %v", err)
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
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(0),
	}
	server := newTestMCPServer(storage)
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{
		SourceDir:      repoRoot,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		Commit:         secondCommit,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runIngest: %v", err)
	}
	if storage.upsertRepoMetadata.CurrentSnapshot != 2 {
		t.Fatalf("expected current snapshot to remain 2 for backfill ingest, got %d", storage.upsertRepoMetadata.CurrentSnapshot)
	}
	if len(storage.upsertRepoMetadata.SnapshotLedger) != 3 {
		t.Fatalf("expected backfill snapshot to be recorded in snapshot ledger, got %+v", storage.upsertRepoMetadata.SnapshotLedger)
	}
	foundBackfill := false
	for _, entry := range storage.upsertRepoMetadata.SnapshotLedger {
		if entry.Commit == secondCommit {
			foundBackfill = true
			break
		}
	}
	if !foundBackfill {
		t.Fatalf("expected snapshot ledger to include backfill commit %q, got %+v", secondCommit, storage.upsertRepoMetadata.SnapshotLedger)
	}
	if !storage.upsertRepoMetadata.SummaryAvailable {
		t.Fatalf("expected summary availability to be preserved for non-activated backfill")
	}
	if storage.upsertRepoMetadata.EmbeddingMode != core.EmbeddingModeSummaryContentDocstring {
		t.Fatalf("expected embedding mode to be preserved for non-activated backfill")
	}
	if storage.clearRunIDCalls != 1 {
		t.Fatalf("expected one ClearRunID call, got %d", storage.clearRunIDCalls)
	}
}
