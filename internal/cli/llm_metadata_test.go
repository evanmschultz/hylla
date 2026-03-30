// Package cli provides tests for runtime LLM metadata configuration.
package cli

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

// TestConfigureLLMMetadataStore_RefreshesOneShotCommands verifies non-background command paths still refresh runtime metadata once.
func TestConfigureLLMMetadataStore_RefreshesOneShotCommands(t *testing.T) {
	metadataServer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/structured_models.json":
			_, _ = w.Write([]byte(`{"models":[{"provider_type":"openai","model_id":"gpt-one-shot-runtime","mode":"json_schema","context_window":64000},{"provider_type":"openai","model_id":"gpt-4o-mini-2024-07-18","mode":"json_schema","context_window":128000}]}`))
		case "/model_pricing.json":
			_, _ = w.Write([]byte(`{"schema_version":1,"currency":"USD","entries":[{"provider_type":"openai","operation":"completion","model_id":"gpt-one-shot-runtime","pricing_mode":"static","rates_per_million":{"input":1,"output":2},"source_keys":["qa"]}]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer metadataServer.Close()

	originalStore := llm.DefaultMetadataStore()
	testStore := llm.NewMetadataStore(llm.MetadataStoreOptions{})
	llm.SetDefaultMetadataStore(testStore)
	t.Cleanup(func() {
		testStore.Close()
		llm.SetDefaultMetadataStore(originalStore)
	})

	config := core.DefaultConfig()
	config.Metadata.Enabled = boolPtr(true)
	config.Metadata.SourceBaseURL = metadataServer.URL
	config.Metadata.CacheDir = t.TempDir()
	config.Metadata.BackgroundRefresh = boolPtr(true)

	store, err := configureLLMMetadataStore(context.Background(), config, false)
	if err != nil {
		t.Fatalf("configureLLMMetadataStore: %v", err)
	}
	if err := store.Refresh(context.Background()); err != nil {
		t.Fatalf("refresh metadata store: %v", err)
	}

	snapshot := testStore.Snapshot()
	if snapshot.SourceKind != "remote" {
		t.Fatalf("expected one-shot metadata refresh to load remote snapshot, got %q", snapshot.SourceKind)
	}
	if _, ok := llm.MatchStructuredModel("openai", "gpt-one-shot-runtime", snapshot.Structured); !ok {
		t.Fatalf("expected one-shot metadata refresh to load runtime structured metadata")
	}
}
