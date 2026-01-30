// Package openai provides an OpenAI-backed enrichment adapter.
package openai

import (
	"context"
	"fmt"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	openai "github.com/openai/openai-go/v3"
	"github.com/openai/openai-go/v3/option"
)

// Client implements the enrichment port using the OpenAI API.
type Client struct {
	// client executes OpenAI API requests for the adapter.
	client openai.Client
}

// NewClient constructs an OpenAI adapter with the provided API key.
func NewClient(apiKey string, opts ...option.RequestOption) (*Client, error) {
	if apiKey != "" {
		opts = append(opts, option.WithAPIKey(apiKey))
	}
	client := openai.NewClient(opts...)
	return &Client{client: client}, nil
}

// Summarize generates a summary using the Chat Completions API.
func (c *Client) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if c == nil {
		return core.SummaryResult{}, fmt.Errorf("openai client is nil")
	}
	ctx, cancel := withTimeout(ctx, req.Timeout)
	defer cancel()
	params := openai.ChatCompletionNewParams{
		Model: openai.ChatModel(req.Model),
		Messages: []openai.ChatCompletionMessageParamUnion{
			openai.UserMessage(req.Prompt),
		},
	}
	if req.Schema != nil {
		schema := req.Schema.JSONSchemaObject()
		schemaParam := openai.ResponseFormatJSONSchemaJSONSchemaParam{
			Name:        req.Schema.Name,
			Description: openai.String(req.Schema.Description),
			Schema:      schema,
			Strict:      openai.Bool(req.Schema.Strict),
		}
		params.ResponseFormat = openai.ChatCompletionNewParamsResponseFormatUnion{
			OfJSONSchema: &openai.ResponseFormatJSONSchemaParam{JSONSchema: schemaParam},
		}
	}
	if req.MaxTokens > 0 {
		params.MaxTokens = openai.Int(int64(req.MaxTokens))
	}
	if req.Temperature > 0 {
		params.Temperature = openai.Float(req.Temperature)
	}
	opts := requestOptions(req.Timeout, req.RetryMax)
	resp, err := c.client.Chat.Completions.New(ctx, params, opts...)
	if err != nil {
		return core.SummaryResult{}, err
	}
	if len(resp.Choices) == 0 {
		return core.SummaryResult{}, fmt.Errorf("openai response missing choices")
	}
	text := resp.Choices[0].Message.Content
	return core.SummaryResult{Text: text, Model: resp.Model}, nil
}

// Embed generates embeddings for the provided inputs.
func (c *Client) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if c == nil {
		return core.EmbeddingResult{}, fmt.Errorf("openai client is nil")
	}
	ctx, cancel := withTimeout(ctx, req.Timeout)
	defer cancel()
	params := openai.EmbeddingNewParams{
		Model: openai.EmbeddingModel(req.Model),
	}
	if len(req.Inputs) == 1 {
		params.Input = openai.EmbeddingNewParamsInputUnion{
			OfString: openai.String(req.Inputs[0]),
		}
	} else {
		params.Input = openai.EmbeddingNewParamsInputUnion{
			OfArrayOfStrings: req.Inputs,
		}
	}
	if req.Dimensions > 0 {
		params.Dimensions = openai.Int(int64(req.Dimensions))
	}
	opts := requestOptions(req.Timeout, req.RetryMax)
	resp, err := c.client.Embeddings.New(ctx, params, opts...)
	if err != nil {
		return core.EmbeddingResult{}, err
	}
	vectors := make([][]float32, 0, len(resp.Data))
	for _, data := range resp.Data {
		vector := make([]float32, 0, len(data.Embedding))
		for _, val := range data.Embedding {
			vector = append(vector, float32(val))
		}
		vectors = append(vectors, vector)
	}
	return core.EmbeddingResult{Vectors: vectors, Model: resp.Model}, nil
}

// withTimeout applies a timeout when requested.
func withTimeout(ctx context.Context, timeout time.Duration) (context.Context, func()) {
	if timeout <= 0 {
		return ctx, func() {}
	}
	return context.WithTimeout(ctx, timeout)
}

// requestOptions builds per-request OpenAI options for retries and timeouts.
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
