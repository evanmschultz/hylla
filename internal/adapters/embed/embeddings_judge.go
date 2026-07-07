// Package embed provides embedding-backed adapters for concept reasoning.
// The primary export is EmbeddingsAnalogyJudge, which implements
// concept.AnalogyJudge over a ports.Embedder using cosine similarity.
// It is an alternative to the token-consuming MCP-sampling judge: it
// embeds each concept's text and rules "analogous" when the cosine
// similarity of the two vectors meets or exceeds the configured threshold.
package embed

import (
	"context"
	"fmt"
	"math"
	"strings"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Compile-time assertion that EmbeddingsAnalogyJudge satisfies concept.AnalogyJudge.
var _ concept.AnalogyJudge = (*EmbeddingsAnalogyJudge)(nil)

// EmbeddingsAnalogyJudge implements concept.AnalogyJudge by embedding each
// concept's label+summary text and computing cosine similarity. A pair is
// "analogous" when cosine(a, b) >= threshold; confidence equals the raw cosine
// score. This is model-agnostic: it works with any OpenAI-compatible embeddings
// endpoint (Ollama, OpenAI, vLLM) via the ports.Embedder seam.
//
// Why embeddings instead of generation? Embeddings are substantially cheaper
// (no generation tokens consumed) and are deterministic for the same input +
// model, making results reproducible. The tradeoff is that the quality of the
// analogy judgment depends on the embedding model's ability to place semantically
// related concepts near each other in vector space.
type EmbeddingsAnalogyJudge struct {
	embedder  ports.Embedder
	threshold float64
}

// NewEmbeddingsAnalogyJudge constructs an EmbeddingsAnalogyJudge backed by the
// given embedder. threshold is the cosine similarity floor for a positive
// "analogous" verdict; it is clamped into (0, 1] so a zero or negative threshold
// would fire on every pair (vacuous judge) and a value above 1 would never fire
// (useless judge) — both are rejected loudly.
func NewEmbeddingsAnalogyJudge(emb ports.Embedder, threshold float64) (*EmbeddingsAnalogyJudge, error) {
	if emb == nil {
		return nil, fmt.Errorf("embed: NewEmbeddingsAnalogyJudge: embedder must not be nil")
	}
	if threshold <= 0 || threshold > 1 {
		return nil, fmt.Errorf(
			"embed: NewEmbeddingsAnalogyJudge: threshold %v is out of range (0, 1]",
			threshold,
		)
	}
	return &EmbeddingsAnalogyJudge{embedder: emb, threshold: threshold}, nil
}

// Judge embeds the label+summary text of both concepts in a single Embed call
// and returns (cosine >= threshold, cosine, nil). It fails loud on:
//   - empty concept text (label and summary are both blank for either concept)
//   - embed error (provider or network failure)
//   - vector length mismatch (Embedder contract violation)
//   - zero-norm vector (degenerate embedding that cannot produce a valid cosine)
//
// The confidence returned equals the raw cosine score in [0, 1].
func (j *EmbeddingsAnalogyJudge) Judge(ctx context.Context, a, b concept.ConceptInfo) (bool, float64, error) {
	textA := conceptText(a)
	textB := conceptText(b)
	if textA == "" {
		return false, 0, fmt.Errorf("embed: Judge: concept %q has empty label and summary", a.Slug)
	}
	if textB == "" {
		return false, 0, fmt.Errorf("embed: Judge: concept %q has empty label and summary", b.Slug)
	}

	vecs, err := j.embedder.Embed(ctx, []string{textA, textB})
	if err != nil {
		return false, 0, fmt.Errorf("embed: Judge: embed %q vs %q: %w", a.Slug, b.Slug, err)
	}
	if len(vecs) != 2 {
		return false, 0, fmt.Errorf(
			"embed: Judge: expected 2 vectors from embedder, got %d", len(vecs),
		)
	}

	cosine, err := cosineSimilarity(vecs[0], vecs[1])
	if err != nil {
		return false, 0, fmt.Errorf("embed: Judge: cosine %q vs %q: %w", a.Slug, b.Slug, err)
	}

	return cosine >= j.threshold, cosine, nil
}

// conceptText builds the embedding input string for a concept: "Label\nSummary"
// with leading/trailing whitespace trimmed on each part. When Summary is empty
// the result is just the trimmed Label; when both are empty the result is "".
func conceptText(c concept.ConceptInfo) string {
	label := strings.TrimSpace(c.Label)
	summary := strings.TrimSpace(c.Summary)
	if label == "" {
		return summary
	}
	if summary == "" {
		return label
	}
	return label + "\n" + summary
}

// cosineSimilarity returns the cosine similarity of two float64 vectors.
// It fails loud on:
//   - length mismatch (a and b must have the same dimension)
//   - zero-norm vector (the cosine of a zero vector is undefined)
func cosineSimilarity(a, b []float64) (float64, error) {
	if len(a) != len(b) {
		return 0, fmt.Errorf(
			"cosineSimilarity: vector length mismatch: %d vs %d",
			len(a), len(b),
		)
	}
	if len(a) == 0 {
		return 0, fmt.Errorf("cosineSimilarity: zero-length vectors")
	}

	var dot, normA, normB float64
	for i := range a {
		dot += a[i] * b[i]
		normA += a[i] * a[i]
		normB += b[i] * b[i]
	}
	normA = math.Sqrt(normA)
	normB = math.Sqrt(normB)

	if normA == 0 {
		return 0, fmt.Errorf("cosineSimilarity: vector a has zero norm (degenerate embedding)")
	}
	if normB == 0 {
		return 0, fmt.Errorf("cosineSimilarity: vector b has zero norm (degenerate embedding)")
	}

	cosine := dot / (normA * normB)
	// Clamp to [-1, 1] to guard against floating-point rounding exceeding the
	// theoretical range — small epsilons like 1.0000000000000002 are real in
	// practice with normalized embeddings.
	if cosine > 1 {
		cosine = 1
	}
	if cosine < -1 {
		cosine = -1
	}
	return cosine, nil
}
