// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"fmt"
	"strings"
	"sync"

	tiktoken "github.com/pkoukk/tiktoken-go"
)

// tokenCounter reports token counts for prompt budget enforcement.
type tokenCounter interface {
	// CountTokens returns the token count for the prompt text using the model encoding.
	CountTokens(model string, text string) (int, error)
}

// tokenEncoding wraps a tokenizer encoding with an Encode method.
type tokenEncoding interface {
	Encode(text string, allowedSpecial, disallowedSpecial []string) []int
}

// tiktokenCounter counts tokens with tiktoken-go encodings.
type tiktokenCounter struct {
	mu        sync.Mutex
	encodings map[string]tokenEncoding
	fallback  tokenEncoding
}

// newTiktokenCounter constructs a cached tiktoken-based counter.
func newTiktokenCounter() *tiktokenCounter {
	return &tiktokenCounter{encodings: make(map[string]tokenEncoding)}
}

// CountTokens returns the token count for the model-specific encoding.
func (c *tiktokenCounter) CountTokens(model string, text string) (int, error) {
	if c == nil {
		return 0, fmt.Errorf("token counter is nil")
	}
	model = strings.TrimSpace(model)
	if model == "" {
		return 0, fmt.Errorf("token counter model is empty")
	}
	encoding, err := c.encodingForModel(model)
	if err != nil {
		return 0, err
	}
	if strings.TrimSpace(text) == "" {
		return 0, nil
	}
	tokens := encoding.Encode(text, nil, nil)
	return len(tokens), nil
}

// encodingForModel returns a cached encoding for the model, with fallbacks.
func (c *tiktokenCounter) encodingForModel(model string) (tokenEncoding, error) {
	c.mu.Lock()
	if encoding, ok := c.encodings[model]; ok {
		c.mu.Unlock()
		return encoding, nil
	}
	c.mu.Unlock()

	encoding, err := tiktoken.EncodingForModel(model)
	if err != nil {
		fallback, fallbackErr := c.fallbackEncoding()
		if fallbackErr != nil {
			return nil, fmt.Errorf("encoding for model %q: %v (fallback failed: %w)", model, err, fallbackErr)
		}
		c.mu.Lock()
		c.encodings[model] = fallback
		c.mu.Unlock()
		return fallback, nil
	}

	c.mu.Lock()
	c.encodings[model] = encoding
	c.mu.Unlock()
	return encoding, nil
}

// fallbackEncoding returns a base encoding when model lookup fails.
func (c *tiktokenCounter) fallbackEncoding() (tokenEncoding, error) {
	c.mu.Lock()
	if c.fallback != nil {
		fallback := c.fallback
		c.mu.Unlock()
		return fallback, nil
	}
	c.mu.Unlock()

	fallbackNames := []string{"o200k_base", "cl100k_base"}
	for _, name := range fallbackNames {
		encoding, err := tiktoken.GetEncoding(name)
		if err != nil {
			continue
		}
		c.mu.Lock()
		c.fallback = encoding
		c.mu.Unlock()
		return encoding, nil
	}
	return nil, fmt.Errorf("no fallback encoding available")
}
