// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"
	"sync"

	tiktoken "github.com/pkoukk/tiktoken-go"
)

const (
	// chatPromptConversationMarker separates instructions from conversation turns.
	chatPromptConversationMarker = "Conversation:\n"
	// chatPromptAssistantSuffix marks the assistant completion slot.
	chatPromptAssistantSuffix = "\nAssistant:"
)

var promptTokenCounter = newPromptTokenCounter()

// promptTokenCounterState caches tiktoken model encodings for prompt budgeting.
type promptTokenCounterState struct {
	mu        sync.Mutex
	encodings map[string]tokenEncoding
	fallback  tokenEncoding
}

// tokenEncoding wraps tiktoken encodings used for token counting.
type tokenEncoding interface {
	Encode(text string, allowedSpecial, disallowedSpecial []string) []int
}

// newPromptTokenCounter creates a model-encoding cache for chat prompt budgets.
func newPromptTokenCounter() *promptTokenCounterState {
	return &promptTokenCounterState{encodings: map[string]tokenEncoding{}}
}

// countTokens returns token counts for one prompt and model.
func (c *promptTokenCounterState) countTokens(model string, text string) (int, error) {
	if c == nil {
		return 0, fmt.Errorf("prompt token counter is nil")
	}
	model = strings.TrimSpace(model)
	if model == "" {
		model = "gpt-4o-mini"
	}
	encoding, err := c.encodingForModel(model)
	if err != nil {
		return 0, err
	}
	if strings.TrimSpace(text) == "" {
		return 0, nil
	}
	return len(encoding.Encode(text, nil, nil)), nil
}

// encodingForModel returns the cached tiktoken encoding for one model.
func (c *promptTokenCounterState) encodingForModel(model string) (tokenEncoding, error) {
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

// fallbackEncoding resolves a baseline encoding when model lookup fails.
func (c *promptTokenCounterState) fallbackEncoding() (tokenEncoding, error) {
	c.mu.Lock()
	if c.fallback != nil {
		fallback := c.fallback
		c.mu.Unlock()
		return fallback, nil
	}
	c.mu.Unlock()

	for _, name := range []string{"o200k_base", "cl100k_base"} {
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

// trimChatPromptToTokenBudget trims oldest conversation turns to satisfy prompt token budgets.
func trimChatPromptToTokenBudget(prompt string, model string, budget int) string {
	prompt = strings.TrimSpace(prompt)
	if prompt == "" || budget <= 0 {
		return prompt
	}
	count, err := promptTokenCounter.countTokens(model, prompt)
	if err != nil || count <= budget {
		return prompt
	}
	conversationStart := strings.Index(prompt, chatPromptConversationMarker)
	assistantStart := strings.LastIndex(prompt, chatPromptAssistantSuffix)
	if conversationStart < 0 || assistantStart <= conversationStart {
		return prompt
	}

	prefix := prompt[:conversationStart+len(chatPromptConversationMarker)]
	conversation := strings.TrimSpace(prompt[conversationStart+len(chatPromptConversationMarker) : assistantStart])
	suffix := prompt[assistantStart:]
	turns := splitConversationTurns(conversation)
	if len(turns) == 0 {
		return prompt
	}
	trimmed := false
	for len(turns) > 1 {
		candidate := prefix + strings.Join(turns, "\n") + suffix
		candidateCount, candidateErr := promptTokenCounter.countTokens(model, candidate)
		if candidateErr != nil {
			return prompt
		}
		if candidateCount <= budget {
			if trimmed {
				turns = append([]string{"System: Older conversation turns were trimmed to fit the prompt token budget."}, turns...)
			}
			return prefix + strings.Join(turns, "\n") + suffix
		}
		trimmed = true
		turns = turns[1:]
	}

	candidate := prefix + strings.Join(turns, "\n") + suffix
	candidateCount, candidateErr := promptTokenCounter.countTokens(model, candidate)
	if candidateErr == nil && candidateCount <= budget {
		return candidate
	}
	if len(turns) == 0 {
		return prompt
	}
	current := turns[0]
	for len(current) > 0 {
		candidate = prefix + current + suffix
		candidateCount, candidateErr = promptTokenCounter.countTokens(model, candidate)
		if candidateErr != nil {
			return prompt
		}
		if candidateCount <= budget {
			return candidate
		}
		runes := []rune(current)
		drop := len(runes) / 8
		if drop < 1 {
			drop = 1
		}
		if drop >= len(runes) {
			break
		}
		current = string(runes[drop:])
	}
	return prompt
}

// splitConversationTurns splits a prompt conversation block into non-empty turn lines.
func splitConversationTurns(conversation string) []string {
	lines := strings.Split(strings.TrimSpace(conversation), "\n")
	turns := make([]string, 0, len(lines))
	for _, line := range lines {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		turns = append(turns, line)
	}
	return turns
}
