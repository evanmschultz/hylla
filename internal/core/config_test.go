// Package core provides tests for core configuration helpers.
package core

import (
	"testing"
	"time"
)

// TestDefaultConfig_Values verifies defaults remain stable.
func TestDefaultConfig_Values(t *testing.T) {
	config := DefaultConfig()
	if config.Dgraph.Addr == "" {
		t.Fatalf("expected default Dgraph addr to be set")
	}
	if config.Embedding.Model == "" {
		t.Fatalf("expected default embedding model to be set")
	}
	if config.Providers == nil {
		t.Fatalf("expected providers registry to be initialized")
	}
	if config.MCP.DefaultGraph == "" {
		t.Fatalf("expected default MCP graph to be set")
	}
	if config.MCP.AuthMode != "none" {
		t.Fatalf("expected default MCP auth_mode to be %q, got %q", "none", config.MCP.AuthMode)
	}
	if config.MCP.StrictGraphRef == nil || !*config.MCP.StrictGraphRef {
		t.Fatalf("expected strict graph ref to default true")
	}
	if config.MCP.DiscoverRepoGraph == nil || !*config.MCP.DiscoverRepoGraph {
		t.Fatalf("expected discover_repo_graph to default true")
	}
	if config.MCP.DiscoverLocalGraphs == nil || *config.MCP.DiscoverLocalGraphs {
		t.Fatalf("expected discover_local_graphs to default false")
	}
	if config.Chat.ProviderRef != "" || config.Chat.Model != "" {
		t.Fatalf("expected chat defaults to be empty")
	}
	if config.Chat.MaxTokens != DefaultChatMaxTokens {
		t.Fatalf("expected default chat max_tokens to be %d, got %d", DefaultChatMaxTokens, config.Chat.MaxTokens)
	}
	if config.Chat.PlannerMaxSteps != DefaultChatPlannerMaxSteps {
		t.Fatalf("expected default planner_max_steps to be %d, got %d", DefaultChatPlannerMaxSteps, config.Chat.PlannerMaxSteps)
	}
	if config.Chat.PlannerMaxToolCalls != DefaultChatPlannerMaxToolCalls {
		t.Fatalf("expected default planner_max_tool_calls to be %d, got %d", DefaultChatPlannerMaxToolCalls, config.Chat.PlannerMaxToolCalls)
	}
	if config.Chat.PlannerNoProgressLimit != DefaultChatPlannerNoProgressLimit {
		t.Fatalf("expected default planner_no_progress_limit to be %d, got %d", DefaultChatPlannerNoProgressLimit, config.Chat.PlannerNoProgressLimit)
	}
	if !config.TUI.PlannerProgressVisible() {
		t.Fatalf("expected planner progress visibility default true")
	}
	if config.CLI.LogFile != "" {
		t.Fatalf("expected cli log file default empty")
	}
	if config.Ingest.EnrichmentMode != EnrichmentModeEmbeddingsOnly {
		t.Fatalf("expected default enrichment mode to be %q", EnrichmentModeEmbeddingsOnly)
	}
	if config.Ingest.TempDir != "" {
		t.Fatalf("expected default temp_dir to be empty")
	}
	if config.Enrichment.RetryMax != 4 {
		t.Fatalf("expected enrichment retry_max default 4, got %d", config.Enrichment.RetryMax)
	}
	if config.Embedding.MaxInputTokens != 8000 {
		t.Fatalf("expected embedding max_input_tokens default 8000, got %d", config.Embedding.MaxInputTokens)
	}
	if config.Embedding.ChunkTokens != 2000 {
		t.Fatalf("expected embedding chunk_tokens default 2000, got %d", config.Embedding.ChunkTokens)
	}
	if config.Embedding.OversizePolicy != EmbeddingOversizePolicyChunkAverage {
		t.Fatalf("expected embedding oversize_policy default %q, got %q", EmbeddingOversizePolicyChunkAverage, config.Embedding.OversizePolicy)
	}
	if config.Metadata.Enabled == nil || !*config.Metadata.Enabled {
		t.Fatalf("expected metadata enabled to default true")
	}
	if config.Metadata.RefreshTTL != 12*time.Hour {
		t.Fatalf("expected metadata refresh_ttl default 12h, got %s", config.Metadata.RefreshTTL)
	}
	if config.Metadata.FetchTimeout != 30*time.Second {
		t.Fatalf("expected metadata fetch_timeout default 30s, got %s", config.Metadata.FetchTimeout)
	}
	if config.Metadata.BackgroundRefresh == nil || !*config.Metadata.BackgroundRefresh {
		t.Fatalf("expected metadata background_refresh to default true")
	}
}

// TestStructuredOutputSchema_JSONSchemaObject verifies JSON schema conversion.
func TestStructuredOutputSchema_JSONSchemaObject(t *testing.T) {
	schema := StructuredOutputSchema{
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
		},
		Required: []string{"summary"},
		Strict:   true,
	}
	result := schema.JSONSchemaObject()
	if result["type"] != "object" {
		t.Fatalf("expected object type, got %#v", result["type"])
	}
	if result["additionalProperties"] != false {
		t.Fatalf("expected additionalProperties=false when strict")
	}
}

// TestRepoRef_String verifies ArtifactRef formatting.
func TestRepoRef_String(t *testing.T) {
	ref := ArtifactRef{ArtifactID: "repo", Branch: "main"}
	if ref.String() != "repo@main" {
		t.Fatalf("expected repo@main, got %q", ref.String())
	}
}
