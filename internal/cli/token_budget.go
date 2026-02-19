// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"
	"sync"

	tiktoken "github.com/pkoukk/tiktoken-go"
)

const (
	// mcpToolTokenCounterModel is the default model used for MCP tool token estimation.
	mcpToolTokenCounterModel = "gpt-4o-mini"
	// mcpToolTokenFallbackCharsPerToken approximates token length when tokenization is unavailable.
	mcpToolTokenFallbackCharsPerToken = 4
)

// mcpToolTokenCounter caches token encodings for MCP tool payload truncation.
var mcpToolTokenCounter = newMCPToolTokenCounter()

// mcpToolTokenEncoding wraps the tiktoken encoder API used for token counting.
type mcpToolTokenEncoding interface {
	Encode(text string, allowedSpecial, disallowedSpecial []string) []int
}

// mcpToolTokenCounterState stores cached encoding state for MCP tool output budgeting.
type mcpToolTokenCounterState struct {
	mu       sync.Mutex
	encoding mcpToolTokenEncoding
}

// newMCPToolTokenCounter constructs one token counter with lazy encoding lookup.
func newMCPToolTokenCounter() *mcpToolTokenCounterState {
	return &mcpToolTokenCounterState{}
}

// countTokens returns token length for one string.
func (c *mcpToolTokenCounterState) countTokens(text string) (int, error) {
	if c == nil {
		return 0, fmt.Errorf("mcp tool token counter is nil")
	}
	text = strings.TrimSpace(text)
	if text == "" {
		return 0, nil
	}
	encoding, err := c.resolveEncoding()
	if err != nil {
		return 0, err
	}
	return len(encoding.Encode(text, nil, nil)), nil
}

// resolveEncoding returns a cached encoding, falling back to baseline encodings when needed.
func (c *mcpToolTokenCounterState) resolveEncoding() (mcpToolTokenEncoding, error) {
	c.mu.Lock()
	if c.encoding != nil {
		encoding := c.encoding
		c.mu.Unlock()
		return encoding, nil
	}
	c.mu.Unlock()

	encoding, err := tiktoken.EncodingForModel(mcpToolTokenCounterModel)
	if err != nil {
		for _, fallback := range []string{"o200k_base", "cl100k_base"} {
			encoding, err = tiktoken.GetEncoding(fallback)
			if err == nil {
				break
			}
		}
	}
	if err != nil {
		return nil, fmt.Errorf("resolve token encoding: %w", err)
	}
	c.mu.Lock()
	c.encoding = encoding
	c.mu.Unlock()
	return encoding, nil
}

// truncateTextToTokenBudget truncates text to the provided token budget.
func truncateTextToTokenBudget(text string, maxTokens int) string {
	text = strings.TrimSpace(text)
	if maxTokens <= 0 || text == "" {
		return text
	}
	tokenCount, err := mcpToolTokenCounter.countTokens(text)
	if err != nil {
		return truncateTextByRuneBudget(text, maxTokens*mcpToolTokenFallbackCharsPerToken)
	}
	if tokenCount <= maxTokens {
		return text
	}
	suffix := "…"
	suffixTokens, err := mcpToolTokenCounter.countTokens(suffix)
	if err != nil {
		return truncateTextByRuneBudget(text, maxTokens*mcpToolTokenFallbackCharsPerToken)
	}
	if maxTokens <= suffixTokens {
		return suffix
	}
	runes := []rune(text)
	low := 0
	high := len(runes)
	best := ""
	for low <= high {
		mid := (low + high) / 2
		candidate := strings.TrimSpace(string(runes[:mid]))
		if candidate == "" {
			low = mid + 1
			continue
		}
		candidateWithSuffix := candidate + suffix
		candidateTokens, err := mcpToolTokenCounter.countTokens(candidateWithSuffix)
		if err != nil {
			return truncateTextByRuneBudget(text, maxTokens*mcpToolTokenFallbackCharsPerToken)
		}
		if candidateTokens <= maxTokens {
			best = candidate
			low = mid + 1
			continue
		}
		high = mid - 1
	}
	if best == "" {
		return suffix
	}
	return best + suffix
}

// truncateTextByRuneBudget provides deterministic fallback truncation when tokenization is unavailable.
func truncateTextByRuneBudget(text string, maxRunes int) string {
	text = strings.TrimSpace(text)
	if maxRunes <= 0 || text == "" {
		return text
	}
	runes := []rune(text)
	if len(runes) <= maxRunes {
		return text
	}
	if maxRunes <= 1 {
		return string(runes[:maxRunes])
	}
	return strings.TrimSpace(string(runes[:maxRunes-1])) + "…"
}
