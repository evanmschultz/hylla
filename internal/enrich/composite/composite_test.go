// Package composite tests verify backend selection and the §7.7 fail-loud
// contract when no backend is available.
package composite

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

// stubPort is a labeled EnrichmentPort double used to assert which backend the
// selector returned.
type stubPort struct {
	label string
}

func (p stubPort) Available(context.Context) error { return nil }

func (p stubPort) Enrich(context.Context, ports.NodeContext) (ports.EnrichResult, error) {
	return ports.EnrichResult{Summary: p.label}, nil
}

// TestSelect_SamplingConfig verifies a "sampling:<name>" config returns the
// sampling-backed port when a samplable session is present.
func TestSelect_SamplingConfig(t *testing.T) {
	t.Parallel()
	sampling := stubPort{label: "sampling"}
	direct := stubPort{label: "direct"}
	got, err := Select("sampling:host", Sources{SamplingPort: sampling, DirectPort: direct})
	if err != nil {
		t.Fatalf("select: %v", err)
	}
	result, _ := got.Enrich(context.Background(), ports.NodeContext{})
	if result.Summary != "sampling" {
		t.Fatalf("expected sampling port, got %q", result.Summary)
	}
}

// TestSelect_DirectConfig verifies a concrete provider-model config returns the
// API-key-direct port.
func TestSelect_DirectConfig(t *testing.T) {
	t.Parallel()
	direct := stubPort{label: "direct"}
	got, err := Select("openai-gpt-4o", Sources{DirectPort: direct})
	if err != nil {
		t.Fatalf("select: %v", err)
	}
	result, _ := got.Enrich(context.Background(), ports.NodeContext{})
	if result.Summary != "direct" {
		t.Fatalf("expected direct port, got %q", result.Summary)
	}
}

// TestSelect_SamplingUnavailableFailsLoud verifies a sampling config with no
// samplable session fails loud rather than silently falling through.
func TestSelect_SamplingUnavailableFailsLoud(t *testing.T) {
	t.Parallel()
	if _, err := Select("sampling:host", Sources{DirectPort: stubPort{label: "direct"}}); err == nil {
		t.Fatalf("expected fail-loud when sampling session unavailable")
	}
}

// TestSelect_DirectUnavailableFailsLoud verifies a direct config with no
// resolved model fails loud.
func TestSelect_DirectUnavailableFailsLoud(t *testing.T) {
	t.Parallel()
	if _, err := Select("openai-gpt-4o", Sources{SamplingPort: stubPort{label: "sampling"}}); err == nil {
		t.Fatalf("expected fail-loud when direct model unavailable")
	}
}

// TestSelect_NeitherAvailableFailsLoud verifies an empty Sources always errors.
func TestSelect_NeitherAvailableFailsLoud(t *testing.T) {
	t.Parallel()
	if _, err := Select("sampling:host", Sources{}); err == nil {
		t.Fatalf("expected fail-loud for sampling with empty sources")
	}
	if _, err := Select("openai-gpt-4o", Sources{}); err == nil {
		t.Fatalf("expected fail-loud for direct with empty sources")
	}
}

// TestSelect_EmptyConfigFailsLoud verifies an empty/whitespace config errors.
func TestSelect_EmptyConfigFailsLoud(t *testing.T) {
	t.Parallel()
	if _, err := Select("   ", Sources{SamplingPort: stubPort{}, DirectPort: stubPort{}}); err == nil {
		t.Fatalf("expected fail-loud for empty config")
	}
}

// TestSelect_SamplingConfigMissingName verifies "sampling:" with no name errors.
func TestSelect_SamplingConfigMissingName(t *testing.T) {
	t.Parallel()
	if _, err := Select("sampling:", Sources{SamplingPort: stubPort{}}); err == nil {
		t.Fatalf("expected fail-loud for nameless sampling config")
	}
}
