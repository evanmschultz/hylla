// Package anthropic provides an Anthropic-backed enrichment adapter.
package anthropic

import (
	"context"
	"fmt"
	"time"

	"github.com/anthropics/anthropic-sdk-go"
	"github.com/anthropics/anthropic-sdk-go/option"
	"github.com/evanmschultz/hylla/internal/core"
)

// Client implements the enrichment port using the Anthropic API.
type Client struct {
	// client executes Anthropic API requests for the adapter.
	client anthropic.Client
}

// NewClient constructs an Anthropic adapter with the provided API key.
func NewClient(apiKey string, opts ...option.RequestOption) (*Client, error) {
	if apiKey != "" {
		opts = append(opts, option.WithAPIKey(apiKey))
	}
	client := anthropic.NewClient(opts...)
	return &Client{client: client}, nil
}

// Summarize generates a summary using the Anthropic Messages API.
func (c *Client) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if c == nil {
		return core.SummaryResult{}, fmt.Errorf("anthropic client is nil")
	}
	ctx, cancel := withTimeout(ctx, req.Timeout)
	defer cancel()

	// Anthropic requires MaxTokens; apply a safe default when unset.
	maxTokens := int64(req.MaxTokens)
	if maxTokens <= 0 {
		maxTokens = 1024
	}
	params := anthropic.MessageNewParams{
		Model:     anthropic.Model(req.Model),
		MaxTokens: maxTokens,
		Messages: []anthropic.MessageParam{{
			Role: anthropic.MessageParamRoleUser,
			Content: []anthropic.ContentBlockParamUnion{{
				OfText: &anthropic.TextBlockParam{Text: req.Prompt},
			}},
		}},
	}
	if req.Temperature > 0 {
		params.Temperature = anthropic.Float(req.Temperature)
	}
	opts := requestOptions(req.Timeout, req.RetryMax)
	message, err := c.client.Messages.New(ctx, params, opts...)
	if err != nil {
		return core.SummaryResult{}, err
	}
	if message == nil {
		return core.SummaryResult{}, fmt.Errorf("anthropic response is nil")
	}
	text := extractMessageText(message)
	if text == "" {
		return core.SummaryResult{}, fmt.Errorf("anthropic response missing text")
	}
	return core.SummaryResult{Text: text, Model: string(message.Model)}, nil
}

// Embed reports that embeddings are unsupported for Anthropic.
func (c *Client) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	_ = ctx
	_ = req
	return core.EmbeddingResult{}, fmt.Errorf("anthropic embeddings are not supported")
}

// extractMessageText extracts the first text block from a message.
func extractMessageText(message *anthropic.Message) string {
	if message == nil {
		return ""
	}
	for _, block := range message.Content {
		if block.Type == "text" {
			return block.Text
		}
	}
	return ""
}

// withTimeout applies a timeout when requested.
func withTimeout(ctx context.Context, timeout time.Duration) (context.Context, func()) {
	if timeout <= 0 {
		return ctx, func() {}
	}
	return context.WithTimeout(ctx, timeout)
}

// requestOptions builds per-request Anthropic options for retries and timeouts.
func requestOptions(timeout time.Duration, retryMax int) []option.RequestOption {
	opts := make([]option.RequestOption, 0, 2)
	if timeout > 0 {
		opts = append(opts, option.WithRequestTimeout(timeout))
	}
	if retryMax < 0 {
		opts = append(opts, option.WithMaxRetries(0))
	} else if retryMax > 0 {
		opts = append(opts, option.WithMaxRetries(retryMax))
	}
	return opts
}
