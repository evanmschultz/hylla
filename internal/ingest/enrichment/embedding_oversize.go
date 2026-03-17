// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"fmt"
	"math"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// defaultEmbeddingMaxInputTokens leaves headroom under the documented 8192-token embedding limit.
const defaultEmbeddingMaxInputTokens = 8000

// defaultEmbeddingChunkTokens keeps chunked requests well inside the model context window.
const defaultEmbeddingChunkTokens = 2000

// embeddingInputPlan captures the request-side inputs for a single logical embedding field.
type embeddingInputPlan struct {
	Resolved []string // Resolved holds the provider-sized inputs.
	Weights  []int    // Weights stores per-input token counts for weighted recombination.
}

// prepareEmbeddingInput resolves one logical input into provider-sized inputs.
func prepareEmbeddingInput(counter tokenCounter, model string, input string, maxInputTokens int, chunkTokens int, policy core.EmbeddingOversizePolicy) (embeddingInputPlan, int, error) {
	text := strings.TrimSpace(input)
	if text == "" {
		return embeddingInputPlan{}, 0, nil
	}
	maxInputTokens = normalizeMaxInputTokens(maxInputTokens)
	chunkTokens = normalizeChunkTokens(chunkTokens, maxInputTokens)
	policy = normalizeOversizePolicy(policy)
	count, err := counter.CountTokens(model, text)
	if err != nil {
		return embeddingInputPlan{}, 0, err
	}
	if count <= maxInputTokens {
		return embeddingInputPlan{Resolved: []string{text}, Weights: []int{maxInt(count, 1)}}, count, nil
	}
	if policy == core.EmbeddingOversizePolicySkip {
		return embeddingInputPlan{}, count, nil
	}
	if policy == core.EmbeddingOversizePolicyTruncate {
		chunk, err := truncateTextByTokens(counter, model, text, maxInputTokens)
		if err != nil {
			return embeddingInputPlan{}, count, err
		}
		return embeddingInputPlan{Resolved: []string{chunk.Text}, Weights: []int{maxInt(chunk.Tokens, 1)}}, count, nil
	}
	chunks, err := chunkTextByTokens(counter, model, text, chunkTokens)
	if err != nil {
		return embeddingInputPlan{}, count, err
	}
	plan := embeddingInputPlan{Resolved: make([]string, 0, len(chunks)), Weights: make([]int, 0, len(chunks))}
	for _, chunk := range chunks {
		plan.Resolved = append(plan.Resolved, chunk.Text)
		plan.Weights = append(plan.Weights, maxInt(chunk.Tokens, 1))
	}
	return plan, count, nil
}

// combineEmbeddingVectors merges chunk embeddings into one weighted-average vector.
func combineEmbeddingVectors(vectors [][]float32, weights []int) ([]float32, error) {
	if len(vectors) == 0 {
		return nil, nil
	}
	if len(vectors) == 1 {
		return cloneVector(vectors[0]), nil
	}
	width := len(vectors[0])
	if width == 0 {
		return nil, nil
	}
	combined := make([]float32, width)
	totalWeight := 0.0
	for i, vector := range vectors {
		if len(vector) != width {
			return nil, fmt.Errorf("embedding provider returned mismatched vector dimensions")
		}
		weight := 1.0
		if i < len(weights) && weights[i] > 0 {
			weight = float64(weights[i])
		}
		totalWeight += weight
		for idx, value := range vector {
			combined[idx] += float32(weight) * value
		}
	}
	if totalWeight == 0 {
		return nil, nil
	}
	for idx := range combined {
		combined[idx] /= float32(totalWeight)
	}
	normalizeVector(combined)
	return combined, nil
}

// sizedText captures a token-counted input fragment.
type sizedText struct {
	Text   string // Text is the provider-sized fragment.
	Tokens int    // Tokens is the token count for the fragment.
}

// truncateTextByTokens trims text to the largest prefix that fits within the token limit.
func truncateTextByTokens(counter tokenCounter, model string, text string, tokenLimit int) (sizedText, error) {
	chunks, err := chunkTextByTokens(counter, model, text, tokenLimit)
	if err != nil {
		return sizedText{}, err
	}
	if len(chunks) == 0 {
		return sizedText{}, nil
	}
	return chunks[0], nil
}

// chunkTextByTokens splits text into the smallest number of rune-preserving chunks under the token limit.
func chunkTextByTokens(counter tokenCounter, model string, text string, tokenLimit int) ([]sizedText, error) {
	text = strings.TrimSpace(text)
	if text == "" {
		return nil, nil
	}
	if tokenLimit <= 0 {
		return nil, fmt.Errorf("token limit must be positive")
	}
	runes := []rune(text)
	chunks := make([]sizedText, 0, 1)
	for start := 0; start < len(runes); {
		bestEnd, tokens, err := largestTokenBoundedPrefix(counter, model, runes, start, tokenLimit)
		if err != nil {
			return nil, err
		}
		if bestEnd <= start {
			return nil, fmt.Errorf("unable to split oversized embedding input")
		}
		chunkText := strings.TrimSpace(string(runes[start:bestEnd]))
		if chunkText != "" {
			if tokens == 0 {
				tokens, err = counter.CountTokens(model, chunkText)
				if err != nil {
					return nil, err
				}
			}
			chunks = append(chunks, sizedText{Text: chunkText, Tokens: tokens})
		}
		start = bestEnd
	}
	return chunks, nil
}

// largestTokenBoundedPrefix finds the largest rune slice starting at start that fits within the token limit.
func largestTokenBoundedPrefix(counter tokenCounter, model string, runes []rune, start int, tokenLimit int) (int, int, error) {
	low := start + 1
	high := len(runes)
	bestEnd := start
	bestTokens := 0
	for low <= high {
		mid := low + (high-low)/2
		candidate := strings.TrimSpace(string(runes[start:mid]))
		if candidate == "" {
			bestEnd = mid
			low = mid + 1
			continue
		}
		tokens, err := counter.CountTokens(model, candidate)
		if err != nil {
			return 0, 0, err
		}
		if tokens <= tokenLimit {
			bestEnd = mid
			bestTokens = tokens
			low = mid + 1
			continue
		}
		high = mid - 1
	}
	return bestEnd, bestTokens, nil
}

// normalizeMaxInputTokens resolves the effective maximum token budget for a single input.
func normalizeMaxInputTokens(value int) int {
	if value > 0 {
		return value
	}
	return defaultEmbeddingMaxInputTokens
}

// normalizeChunkTokens resolves the effective token budget for chunked embedding inputs.
func normalizeChunkTokens(value int, maxInputTokens int) int {
	if value > 0 {
		return minInt(value, maxInputTokens)
	}
	return minInt(defaultEmbeddingChunkTokens, maxInputTokens)
}

// normalizeOversizePolicy resolves the configured oversize behavior.
func normalizeOversizePolicy(policy core.EmbeddingOversizePolicy) core.EmbeddingOversizePolicy {
	if policy == "" {
		return core.EmbeddingOversizePolicyChunkAverage
	}
	return policy
}

// cloneVector copies a vector so callers can safely mutate results.
func cloneVector(vector []float32) []float32 {
	if len(vector) == 0 {
		return nil
	}
	cloned := make([]float32, len(vector))
	copy(cloned, vector)
	return cloned
}

// normalizeVector scales a vector to unit length when possible.
func normalizeVector(vector []float32) {
	if len(vector) == 0 {
		return
	}
	var sumSquares float64
	for _, value := range vector {
		sumSquares += float64(value * value)
	}
	if sumSquares == 0 {
		return
	}
	scale := float32(1 / math.Sqrt(sumSquares))
	for idx := range vector {
		vector[idx] *= scale
	}
}

// minInt returns the smaller integer value.
func minInt(a int, b int) int {
	if a < b {
		return a
	}
	return b
}

// maxInt returns the larger integer value.
func maxInt(a int, b int) int {
	if a > b {
		return a
	}
	return b
}
