// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"os"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestInspectBuildPlan_Validation covers basic validation errors.
func TestInspectBuildPlan_Validation(t *testing.T) {
	screen := &inspectScreen{
		service: &stubService{},
		source:  "local",
	}
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected missing repo dir error")
	}
	screen.source = "github"
	screen.repoURL = ""
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected missing repo url error")
	}
	screen.repoURL = "https://github.com/charmbracelet/fang.git"
	screen.graphRef = "custom"
	if _, err := screen.buildPlan(); err == nil {
		t.Fatalf("expected missing custom dgraph addr error")
	}
}

// TestInspectModelOverrides verifies model override resolution.
func TestInspectModelOverrides(t *testing.T) {
	screen := &inspectScreen{}
	screen.summaryModelChoice = "custom"
	screen.summaryModelCustom = "gpt-test"
	screen.embeddingModelChoice = "text-embedding-test"
	screen.applyAdvancedModelOverrides()
	if screen.advancedIn.SummaryModel != "gpt-test" {
		t.Fatalf("expected custom summary model, got %q", screen.advancedIn.SummaryModel)
	}
	if screen.advancedIn.EmbeddingModel != "text-embedding-test" {
		t.Fatalf("expected embedding model override, got %q", screen.advancedIn.EmbeddingModel)
	}
}

// TestValidateEnrichAuth verifies missing API keys are detected.
func TestValidateEnrichAuth(t *testing.T) {
	envName := "HYLLA_TEST_SUMMARY_KEY"
	_ = os.Unsetenv(envName)
	config := core.Config{
		Providers: map[string]core.ProviderConfig{
			"openai": {APIKeyEnv: envName, Type: "openai"},
		},
		Enrichment: core.EnrichmentConfig{ProviderRef: "openai"},
		Embedding:  core.EmbeddingConfig{ProviderRef: "openai"},
	}
	screen := &inspectScreen{service: &stubService{config: config}}
	plan := InspectPlan{Enrich: true, Advanced: InspectAdvanced{}}
	if err := screen.validateEnrichAuth(plan); err == nil {
		t.Fatalf("expected missing key error")
	}
}

// TestMaybeRebuildForProviderChange verifies model options rebuild on provider change.
func TestMaybeRebuildForProviderChange(t *testing.T) {
	config := core.Config{
		Providers: map[string]core.ProviderConfig{
			"openai": {Type: "openai"},
			"other":  {Type: "openai"},
		},
		Enrichment: core.EnrichmentConfig{ProviderRef: "openai"},
	}
	screen := &inspectScreen{
		service:             &stubService{config: config},
		advanced:            true,
		lastSummaryProvider: "openai",
		advancedIn:          InspectAdvanced{SummaryProvider: "other"},
	}
	cmd := screen.maybeRebuildForProviderChange()
	if cmd == nil {
		t.Fatalf("expected rebuild cmd")
	}
	if screen.lastSummaryProvider != "other" {
		t.Fatalf("expected provider update, got %q", screen.lastSummaryProvider)
	}
}

// TestShouldPromptVersion verifies prompt behavior for requested refs.
func TestShouldPromptVersion(t *testing.T) {
	info := RepoVersionOptions{
		Versioned:     true,
		LatestRelease: "v1.0.0",
	}
	if shouldPromptVersion(info, "main", false) {
		t.Fatalf("expected no prompt for non-version ref")
	}
	if !shouldPromptVersion(info, "", false) {
		t.Fatalf("expected prompt when no ref provided")
	}
	if shouldPromptVersion(info, "v1.0.0", true) {
		t.Fatalf("expected no prompt when requested matches latest")
	}
	if !shouldPromptVersion(info, "v0.9.0", true) {
		t.Fatalf("expected prompt for older requested version")
	}

	info = RepoVersionOptions{Versioned: false}
	if !shouldPromptVersion(info, "", false) {
		t.Fatalf("expected prompt when repo is not versioned and ref missing")
	}
	if shouldPromptVersion(info, "3b93b3b1", false) {
		t.Fatalf("expected no prompt when commit hash provided")
	}
}
