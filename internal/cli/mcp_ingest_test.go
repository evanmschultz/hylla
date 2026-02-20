// Package cli provides tests for MCP ingest helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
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
	if mode != config.Ingest.EnrichmentMode {
		t.Fatalf("expected default mode %q, got %q", config.Ingest.EnrichmentMode, mode)
	}
}

// TestResolveEnrichmentMode_Invalid verifies invalid mode handling.
func TestResolveEnrichmentMode_Invalid(t *testing.T) {
	t.Parallel()
	if _, err := resolveEnrichmentMode("invalid", defaultTestConfig()); err == nil {
		t.Fatalf("expected invalid mode error")
	}
}

// TestUpdateRepoMetadata_EmbeddingsOnly verifies metadata updates for embeddings-only mode.
func TestUpdateRepoMetadata_EmbeddingsOnly(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadata:   core.RepoMetadata{RepoRef: core.RepoRef{RepoID: "repo", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(1),
	}
	server := newTestMCPServer(storage)
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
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
				"repo_url": "not-a-url",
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
	_, err := server.runFullEnrichment(context.Background(), &graphTarget{}, structuralRequest(), nil, nil, nil, nil)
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
	err := server.runEmbeddingsOnly(context.Background(), &graphTarget{storage: &stubStorage{}}, structuralRequest(), nil, nil, nil, nil)
	if err == nil {
		t.Fatalf("expected missing provider error")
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
	if err := server.runIngest(context.Background(), &taskState{}, graph, ingestArgs{RepoDir: repoRoot}); err == nil {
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
		loadRepoMetadata: core.RepoMetadata{
			RepoRef:              core.RepoRef{RepoID: "example.com/repo", Branch: "main"},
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
		RepoDir:        repoRoot,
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
