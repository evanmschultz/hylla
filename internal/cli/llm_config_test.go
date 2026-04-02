// Package cli provides tests for LLM config reporting.
package cli

import (
	"bytes"
	"io"
	"os"
	"strings"
	"sync"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

var captureStdoutMu sync.Mutex

// TestBuildLLMConfigReport_OK verifies the report includes summary and embedding details.
func TestBuildLLMConfigReport_OK(t *testing.T) {
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"summary": {
			Type:       providerTypeOpenAI,
			APIKeyEnv:  "OPENAI_API_KEY",
			ObjectMode: "tool",
		},
		"embed": {
			Type:      providerTypeOpenAICompat,
			APIKeyEnv: "TOGETHERAI_API_KEY",
			BaseURL:   "https://api.together.xyz/v1",
		},
	}
	config.Enrichment.ProviderRef = "summary"
	config.Enrichment.Model = "gpt-4o-mini-2024-07-18"
	config.Embedding.ProviderRef = "embed"
	config.Embedding.Model = "togethercomputer/m2-bert-80M-32k-retrieval"

	report, err := buildLLMConfigReport(config)
	if err != nil {
		t.Fatalf("build report: %v", err)
	}
	if !strings.Contains(report, "Summary") || !strings.Contains(report, "Embedding") {
		t.Fatalf("expected report sections, got %q", report)
	}
	if !strings.Contains(report, "gpt-4o-mini-2024-07-18") {
		t.Fatalf("expected summary model in report")
	}
	if !strings.Contains(report, "togethercomputer/m2-bert-80M-32k-retrieval") {
		t.Fatalf("expected embedding model in report")
	}
}

// TestBuildLLMConfigReport_MissingProvider verifies missing provider refs are rejected.
func TestBuildLLMConfigReport_MissingProvider(t *testing.T) {
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{}
	config.Enrichment.ProviderRef = "summary"
	config.Enrichment.Model = "gpt-4o-mini-2024-07-18"
	config.Embedding.ProviderRef = "embed"
	config.Embedding.Model = "embed-model"

	if _, err := buildLLMConfigReport(config); err == nil {
		t.Fatalf("expected provider registry error")
	}
}

// TestRunLLMConfig_Command verifies the llm-config command runs successfully.
func TestRunLLMConfig_Command(t *testing.T) {
	config := newRunnerTestConfig()
	config.Providers = core.ProviderRegistry{
		"summary": {Type: providerTypeOpenAI, APIKeyEnv: "OPENAI_API_KEY"},
		"embed":   {Type: providerTypeOpenAICompat, APIKeyEnv: "TOGETHERAI_API_KEY"},
	}
	config.Enrichment.ProviderRef = "summary"
	config.Enrichment.Model = "gpt-4o-mini-2024-07-18"
	config.Embedding.ProviderRef = "embed"
	config.Embedding.Model = "togethercomputer/m2-bert-80M-32k-retrieval"

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: config}
	_, err := captureStdout(func() error {
		return runner.Run(contextBackground(), []string{"llm-config"})
	})
	if err != nil {
		t.Fatalf("run llm-config: %v", err)
	}
}

// captureStdout captures stdout for the duration of fn.
func captureStdout(fn func() error) (string, error) {
	captureStdoutMu.Lock()
	defer captureStdoutMu.Unlock()

	original := os.Stdout
	r, w, err := os.Pipe()
	if err != nil {
		return "", err
	}
	os.Stdout = w
	defer func() {
		os.Stdout = original
	}()

	errCh := make(chan error, 1)
	go func() {
		errCh <- fn()
		_ = w.Close()
	}()

	var buf bytes.Buffer
	if _, err := io.Copy(&buf, r); err != nil {
		return "", err
	}
	if err := <-errCh; err != nil {
		return "", err
	}
	return buf.String(), nil
}
