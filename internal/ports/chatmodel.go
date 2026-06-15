package ports

import "context"

// ChatModel is the text-in / text-out LLM seam for single-shot generation.
//
// Implementations MUST return a non-empty string on success or a wrapped
// error — a silent empty string is a contract violation. The interface is
// intentionally text-only; multimodal (page-image) inputs are a future
// extension via the NodeContext.PageImages seam and will be threaded through
// a separate method or interface rather than added here.
type ChatModel interface {
	// Generate sends prompt to the underlying model and returns the
	// generated text. Returns a non-empty string or a wrapped error;
	// NEVER returns ("", nil).
	Generate(ctx context.Context, prompt string) (string, error)
}

// Embedder is the text-embedding seam for converting strings into dense
// float vectors.
//
// Implementations MUST return exactly one vector per input string, preserving
// input order. A length mismatch between inputs and the returned slice is a
// contract violation that MUST be surfaced as a wrapped error rather than
// silently returning a short slice.
type Embedder interface {
	// Embed encodes each string in inputs into a dense float vector.
	// The returned slice has len equal to len(inputs), in the same order.
	// Fails loud on a count mismatch, network error, or provider error.
	Embed(ctx context.Context, inputs []string) ([][]float64, error)
}
