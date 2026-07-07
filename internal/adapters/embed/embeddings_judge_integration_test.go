//go:build integration

package embed

import (
	"context"
	"os"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/llm/openaicompat"
	"github.com/evanmschultz/hylla/internal/concept"
)

// TestEmbeddingsAnalogyJudge_Integration_RelativeScores verifies against a real
// embeddings endpoint that a semantically analogous cross-domain pair scores
// HIGHER cosine similarity than a semantically unrelated pair. This is a
// relative assertion so it is model-agnostic: any decent sentence embeddings
// model should rank (quantum entanglement, topological linking) above
// (quantum entanglement, photosynthesis), though the absolute scores vary.
//
// Environment variables (at least one pair must be set):
//
//	HYLLA_EMBED_BASE_URL  + HYLLA_EMBED_MODEL   (primary)
//	OLLAMA_BASE_URL       + OLLAMA_EMBED_MODEL  (fallback)
//	HYLLA_EMBED_API_KEY   (optional; defaults to "ollama" when absent)
func TestEmbeddingsAnalogyJudge_Integration_RelativeScores(t *testing.T) {
	baseURL, model, apiKey := resolveEmbedEnv(t)

	client, err := openaicompat.NewClient(baseURL, apiKey, model)
	if err != nil {
		t.Fatalf("NewClient(%q, ..., %q): %v", baseURL, model, err)
	}

	// Use a low threshold so both pairs can succeed if the model scores them
	// similarly — we only care about the relative ordering, not the absolute
	// verdict.
	const threshold = 0.01
	judge, err := NewEmbeddingsAnalogyJudge(client, threshold)
	if err != nil {
		t.Fatalf("NewEmbeddingsAnalogyJudge: %v", err)
	}

	ctx := context.Background()

	// Analogous pair: quantum entanglement (physics) ~ topological linking
	// (knot theory). Both describe a non-local pairing / linking relation.
	qe := concept.ConceptInfo{
		Slug:    "entanglement",
		Label:   "Quantum Entanglement",
		Domain:  "physics/quantum",
		Summary: "Non-local correlation between quantum particles that cannot be explained classically.",
	}
	ln := concept.ConceptInfo{
		Slug:    "linking-number",
		Label:   "Linking Number",
		Domain:  "math/knot-theory",
		Summary: "A topological invariant counting how many times one closed curve winds around another.",
	}
	_, analogousConf, err := judge.Judge(ctx, qe, ln)
	if err != nil {
		t.Fatalf("Judge(analogous pair): %v", err)
	}

	// Unrelated pair: quantum entanglement (physics) vs photosynthesis (biology).
	ps := concept.ConceptInfo{
		Slug:    "photosynthesis",
		Label:   "Photosynthesis",
		Domain:  "biology/botany",
		Summary: "The process by which plants convert light energy into chemical energy (glucose).",
	}
	_, unrelatedConf, err := judge.Judge(ctx, qe, ps)
	if err != nil {
		t.Fatalf("Judge(unrelated pair): %v", err)
	}

	t.Logf("analogous pair cosine=%.4f  unrelated pair cosine=%.4f", analogousConf, unrelatedConf)

	if analogousConf <= unrelatedConf {
		t.Errorf(
			"expected analogous pair score (%.4f) > unrelated pair score (%.4f): "+
				"embedding model did not rank the analogy higher — check the model or concept texts",
			analogousConf, unrelatedConf,
		)
	}
}

// resolveEmbedEnv reads HYLLA_EMBED_BASE_URL + HYLLA_EMBED_MODEL first, then
// falls back to OLLAMA_BASE_URL + OLLAMA_EMBED_MODEL. It skips the test when
// neither pair is fully configured.
func resolveEmbedEnv(t *testing.T) (baseURL, model, apiKey string) {
	t.Helper()
	baseURL = os.Getenv("HYLLA_EMBED_BASE_URL")
	model = os.Getenv("HYLLA_EMBED_MODEL")
	apiKey = os.Getenv("HYLLA_EMBED_API_KEY")

	if baseURL == "" || model == "" {
		baseURL = os.Getenv("OLLAMA_BASE_URL")
		model = os.Getenv("OLLAMA_EMBED_MODEL")
	}

	if baseURL == "" {
		t.Skip("HYLLA_EMBED_BASE_URL (or OLLAMA_BASE_URL) not set — skipping integration test")
	}
	if model == "" {
		t.Skip("HYLLA_EMBED_MODEL (or OLLAMA_EMBED_MODEL) not set — skipping integration test")
	}
	return baseURL, model, apiKey
}
