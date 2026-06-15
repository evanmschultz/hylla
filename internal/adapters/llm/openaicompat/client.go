// Package openaicompat provides a minimal HTTP client that speaks the
// OpenAI-compatible /v1 REST API (chat completions + embeddings).  It works
// against any endpoint that follows the OpenAI wire format: OpenAI itself,
// Ollama, vLLM, LM Studio, and similar.  The implementation is pure stdlib
// (net/http, encoding/json, context, fmt) with zero third-party dependencies
// so that it can be vendored or rebuilt without a network reach-out.
package openaicompat

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Compile-time interface assertions — keep these at the package level so that
// any breakage is caught during compilation, not at runtime.
var _ ports.ChatModel = (*Client)(nil)
var _ ports.Embedder = (*Client)(nil)

// defaultTimeout is the maximum time a single round-trip may take.  Callers
// that need a different value should set the timeout on the context they pass
// to Generate / Embed rather than relying on this transport-level knob.
const defaultTimeout = 120 * time.Second

// Client sends requests to an OpenAI-compatible /v1 endpoint.  Construct via
// NewClient; the zero value is not usable.
type Client struct {
	baseURL    string
	apiKey     string
	model      string
	httpClient *http.Client
}

// NewClient constructs a Client that targets baseURL using the given model.
//
// baseURL must be non-empty (e.g. "http://localhost:11434/v1" for Ollama or
// "https://api.openai.com/v1" for OpenAI).  model must be non-empty.
// apiKey may be empty; when it is, "ollama" is substituted so that every
// Authorization header carries a non-empty Bearer token (Ollama ignores the
// value but some proxies require the header to be present).
func NewClient(baseURL, apiKey, model string) (*Client, error) {
	if strings.TrimSpace(baseURL) == "" {
		return nil, fmt.Errorf("openaicompat: baseURL must not be empty")
	}
	if strings.TrimSpace(model) == "" {
		return nil, fmt.Errorf("openaicompat: model must not be empty")
	}
	if apiKey == "" {
		apiKey = "ollama"
	}
	return &Client{
		baseURL: strings.TrimRight(baseURL, "/"),
		apiKey:  apiKey,
		// Trim surrounding whitespace: a padded model id (e.g. from an env var
		// with a stray newline) would otherwise be sent verbatim in the request
		// body, producing a malformed "model" the provider rejects.
		model: strings.TrimSpace(model),
		httpClient: &http.Client{
			Timeout: defaultTimeout,
		},
	}, nil
}

// Generate sends prompt to the chat-completions endpoint and returns the
// model's reply.  It returns a non-empty string on success or a descriptive
// wrapped error — it NEVER returns ("", nil).
//
// The request is single-shot (stream:false) with a single user message
// carrying prompt as the content.
func (c *Client) Generate(ctx context.Context, prompt string) (string, error) {
	reqBody := map[string]any{
		"model": c.model,
		"messages": []map[string]string{
			{"role": "user", "content": prompt},
		},
		"stream": false,
	}

	respBody, err := c.post(ctx, "/chat/completions", reqBody)
	if err != nil {
		return "", fmt.Errorf("openaicompat: chat completion request failed: %w", err)
	}

	// Decode only the fields we need; ignore the rest.
	var parsed struct {
		Choices []struct {
			Message struct {
				Content string `json:"content"`
			} `json:"message"`
		} `json:"choices"`
	}
	if err := json.Unmarshal(respBody, &parsed); err != nil {
		return "", fmt.Errorf("openaicompat: could not decode chat completion response: %w", err)
	}
	if len(parsed.Choices) == 0 {
		return "", fmt.Errorf("openaicompat: chat completion returned empty choices")
	}
	content := parsed.Choices[0].Message.Content
	if content == "" {
		return "", fmt.Errorf("openaicompat: chat completion returned empty content in choices[0].message.content")
	}
	return content, nil
}

// Embed encodes each string in inputs into a dense float vector via the
// embeddings endpoint.  The returned slice has the same length as inputs and
// preserves input order.  Fails loud if the provider returns a different
// number of vectors than requested.
func (c *Client) Embed(ctx context.Context, inputs []string) ([][]float64, error) {
	// A nil slice marshals to JSON null, which some providers reject; normalize
	// to an empty slice so it marshals to [] (an explicit empty input set). The
	// length check below still holds: len(nil) == len([]string{}) == 0.
	if inputs == nil {
		inputs = []string{}
	}
	reqBody := map[string]any{
		"model": c.model,
		"input": inputs,
	}

	respBody, err := c.post(ctx, "/embeddings", reqBody)
	if err != nil {
		return nil, fmt.Errorf("openaicompat: embeddings request failed: %w", err)
	}

	var parsed struct {
		Data []struct {
			Embedding []float64 `json:"embedding"`
		} `json:"data"`
	}
	if err := json.Unmarshal(respBody, &parsed); err != nil {
		return nil, fmt.Errorf("openaicompat: could not decode embeddings response: %w", err)
	}
	if len(parsed.Data) != len(inputs) {
		return nil, fmt.Errorf(
			"openaicompat: embeddings count mismatch: requested %d, got %d",
			len(inputs), len(parsed.Data),
		)
	}

	out := make([][]float64, len(parsed.Data))
	for i, item := range parsed.Data {
		out[i] = item.Embedding
	}
	return out, nil
}

// post marshals body as JSON, POSTs it to {baseURL}{path}, and returns the
// raw response bytes.  It fails loud on marshal failure, transport error, or
// any non-2xx HTTP status (including the first 256 bytes of the response body
// in the error message for diagnosis).
func (c *Client) post(ctx context.Context, path string, body any) ([]byte, error) {
	encoded, err := json.Marshal(body)
	if err != nil {
		return nil, fmt.Errorf("marshal request body: %w", err)
	}

	url := c.baseURL + path
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, url, bytes.NewReader(encoded))
	if err != nil {
		return nil, fmt.Errorf("build request to %s: %w", url, err)
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+c.apiKey)

	resp, err := c.httpClient.Do(req)
	if err != nil {
		return nil, fmt.Errorf("POST %s: %w", url, err)
	}
	defer resp.Body.Close()

	raw, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, fmt.Errorf("read response body from %s: %w", url, err)
	}

	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		snippet := raw
		if len(snippet) > 256 {
			snippet = snippet[:256]
		}
		return nil, fmt.Errorf("POST %s returned HTTP %d: %s", url, resp.StatusCode, snippet)
	}

	return raw, nil
}
