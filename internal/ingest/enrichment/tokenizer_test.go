// Package enrichment provides test helpers for prompt token counting.
package enrichment

import "strings"

// stubTokenCounter supplies deterministic token counts for tests.
type stubTokenCounter struct {
	countFn func(model string, text string) (int, error)
}

// CountTokens returns a stubbed token count.
func (s stubTokenCounter) CountTokens(model string, text string) (int, error) {
	if s.countFn != nil {
		return s.countFn(model, text)
	}
	return len(strings.Fields(text)), nil
}
