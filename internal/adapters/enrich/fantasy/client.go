// Package fantasy provides a Fantasy-backed enrichment adapter.
package fantasy

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"time"

	fantasyai "charm.land/fantasy"
	fantasyopenrouter "charm.land/fantasy/providers/openrouter"
	fantasyschema "charm.land/fantasy/schema"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/prompts"
)

const (
	// summaryStreamMetaPrefix marks stream metadata deltas routed through onDelta.
	summaryStreamMetaPrefix = "[hylla-stream:"
	// summaryStreamMetaSuffix terminates stream metadata markers.
	summaryStreamMetaSuffix = "]"
)

// Client implements the enrichment port using the Fantasy SDK.
type Client struct {
	provider        fantasyai.Provider
	embedder        fantasyai.EmbeddingProvider
	providerOptions fantasyai.ProviderOptions
	providerType    string
}

// NewClient constructs a Fantasy adapter with the provided provider.
func NewClient(provider fantasyai.Provider, providerOptions fantasyai.ProviderOptions, providerType string) (*Client, error) {
	if provider == nil {
		return nil, fmt.Errorf("fantasy provider is nil")
	}
	embedder, _ := provider.(fantasyai.EmbeddingProvider)
	return &Client{
		provider:        provider,
		embedder:        embedder,
		providerOptions: providerOptions,
		providerType:    strings.ToLower(strings.TrimSpace(providerType)),
	}, nil
}

// Summarize generates a summary using Fantasy structured output APIs.
func (c *Client) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if c == nil {
		return core.SummaryResult{}, fmt.Errorf("fantasy client is nil")
	}
	if c.provider == nil {
		return core.SummaryResult{}, fmt.Errorf("fantasy provider is nil")
	}
	ctx, cancel := withTimeout(ctx, req.Timeout)
	defer cancel()

	model, err := c.provider.LanguageModel(ctx, req.Model)
	if err != nil {
		return core.SummaryResult{}, fmt.Errorf("fantasy language model: %w", err)
	}
	prompt := fantasyai.Prompt{fantasyai.NewUserMessage(req.Prompt)}

	if req.Schema == nil {
		response, err := model.Generate(ctx, fantasyai.Call{
			Prompt:          prompt,
			MaxOutputTokens: int64Ptr(req.MaxTokens),
			Temperature:     float64Ptr(req.Temperature),
			ProviderOptions: c.providerOptions,
		})
		if err != nil {
			return core.SummaryResult{}, err
		}
		text := summarizedText(response.Content)
		if strings.TrimSpace(text) == "" {
			return core.SummaryResult{}, fmt.Errorf("provider returned no response text")
		}
		return core.SummaryResult{
			Text:      text,
			Model:     model.Model(),
			Telemetry: c.telemetryFromResponse(model.Provider(), req.Model, model.Model(), string(core.CostSourceUnknown), response.Usage, response.ProviderMetadata),
		}, nil
	}

	call := fantasyai.ObjectCall{
		Prompt:            prompt,
		Schema:            schemaFromStructuredOutput(*req.Schema),
		SchemaName:        req.Schema.Name,
		SchemaDescription: req.Schema.Description,
		MaxOutputTokens:   int64Ptr(req.MaxTokens),
		Temperature:       float64Ptr(req.Temperature),
		ProviderOptions:   c.providerOptions,
	}
	response, err := model.GenerateObject(ctx, call)
	if err != nil {
		return c.fallbackStructuredSummary(ctx, model, prompt, req, err)
	}
	payload, err := objectPayload(response)
	if err != nil {
		return core.SummaryResult{}, err
	}
	return core.SummaryResult{
		Text:      payload,
		Model:     model.Model(),
		Telemetry: c.telemetryFromObjectResponse(model.Provider(), req.Model, model.Model(), response),
	}, nil
}

// SummarizeStream generates a summary while forwarding text deltas to the caller.
func (c *Client) SummarizeStream(ctx context.Context, req core.SummaryRequest, onDelta func(string) error) (core.SummaryResult, error) {
	if c == nil {
		return core.SummaryResult{}, fmt.Errorf("fantasy client is nil")
	}
	if c.provider == nil {
		return core.SummaryResult{}, fmt.Errorf("fantasy provider is nil")
	}
	if onDelta == nil || req.Schema != nil {
		return c.Summarize(ctx, req)
	}

	ctx, cancel := withTimeout(ctx, req.Timeout)
	defer cancel()

	model, err := c.provider.LanguageModel(ctx, req.Model)
	if err != nil {
		return core.SummaryResult{}, fmt.Errorf("fantasy language model: %w", err)
	}
	prompt := fantasyai.Prompt{fantasyai.NewUserMessage(req.Prompt)}
	stream, err := model.Stream(ctx, fantasyai.Call{
		Prompt:          prompt,
		MaxOutputTokens: int64Ptr(req.MaxTokens),
		Temperature:     float64Ptr(req.Temperature),
		ProviderOptions: c.providerOptions,
	})
	if err != nil {
		return core.SummaryResult{}, err
	}

	var textBuilder strings.Builder
	var telemetry core.LLMResponseTelemetry
	telemetry.ProviderType = strings.TrimSpace(c.providerType)
	telemetry.ProviderRef = strings.TrimSpace(model.Provider())
	telemetry.ModelRequested = strings.TrimSpace(req.Model)
	telemetry.ModelReported = strings.TrimSpace(model.Model())
	telemetry.Operation = "completion"
	telemetry.CostSource = core.CostSourceUnknown
	for part := range stream {
		switch part.Type {
		case fantasyai.StreamPartTypeTextDelta:
			if part.Delta == "" {
				continue
			}
			textBuilder.WriteString(part.Delta)
			if err := onDelta(part.Delta); err != nil {
				return core.SummaryResult{}, err
			}
		case fantasyai.StreamPartTypeReasoningDelta:
			if part.Delta == "" {
				continue
			}
			if err := onDelta(formatSummaryStreamMeta("reasoning", part.Delta)); err != nil {
				return core.SummaryResult{}, err
			}
		case fantasyai.StreamPartTypeToolInputDelta:
			if part.Delta == "" {
				continue
			}
			if err := onDelta(formatSummaryStreamMeta("tool_input", part.Delta)); err != nil {
				return core.SummaryResult{}, err
			}
		case fantasyai.StreamPartTypeToolCall:
			detail := strings.TrimSpace(part.ToolCallName)
			if detail == "" {
				detail = strings.TrimSpace(part.ToolCallInput)
			}
			if err := onDelta(formatSummaryStreamMeta("tool_call", detail)); err != nil {
				return core.SummaryResult{}, err
			}
		case fantasyai.StreamPartTypeToolResult:
			detail := strings.TrimSpace(part.ToolCallName)
			if detail == "" {
				detail = fmt.Sprintf("provider_executed=%t", part.ProviderExecuted)
			}
			if err := onDelta(formatSummaryStreamMeta("tool_result", detail)); err != nil {
				return core.SummaryResult{}, err
			}
		case fantasyai.StreamPartTypeFinish:
			telemetry.Usage = usageTotalsFromFantasy(part.Usage, 1)
			applyOpenRouterProviderCost(&telemetry, part.ProviderMetadata)
		case fantasyai.StreamPartTypeError:
			if part.Error != nil {
				return core.SummaryResult{}, part.Error
			}
			return core.SummaryResult{}, fmt.Errorf("provider stream failed")
		}
	}

	text := strings.TrimSpace(textBuilder.String())
	if text == "" {
		return core.SummaryResult{}, fmt.Errorf("provider returned no response text")
	}
	return core.SummaryResult{
		Text:      text,
		Model:     model.Model(),
		Telemetry: telemetry,
	}, nil
}

// formatSummaryStreamMeta encodes non-text stream events in a parseable prefix format.
func formatSummaryStreamMeta(kind string, detail string) string {
	kind = strings.TrimSpace(kind)
	detail = strings.TrimSpace(detail)
	return summaryStreamMetaPrefix + kind + summaryStreamMetaSuffix + detail
}

// fallbackStructuredSummary attempts to recover a structured summary when object generation fails.
func (c *Client) fallbackStructuredSummary(ctx context.Context, model fantasyai.LanguageModel, prompt fantasyai.Prompt, req core.SummaryRequest, cause error) (core.SummaryResult, error) {
	if result, ok := c.repairStructuredSummary(ctx, model, prompt, req, cause); ok {
		return result, nil
	}
	if result, ok := salvageObjectFailure(model, req.Schema, cause); ok {
		return result, nil
	}
	var noObjectErr *fantasyai.NoObjectGeneratedError
	if errors.As(cause, &noObjectErr) {
		result, err := c.generateJSONFallback(ctx, model, prompt, req)
		if err != nil {
			return core.SummaryResult{}, fmt.Errorf("structured summary failed: %w; fallback failed: %v", cause, err)
		}
		return result, nil
	}
	var providerErr *fantasyai.ProviderError
	if !errors.As(cause, &providerErr) || !shouldFallbackStructuredProviderError(providerErr) {
		return core.SummaryResult{}, cause
	}
	result, err := c.generateJSONFallback(ctx, model, prompt, req)
	if err != nil {
		return core.SummaryResult{}, fmt.Errorf("structured summary failed: %w; fallback failed: %v", cause, err)
	}
	return result, nil
}

// repairStructuredSummary retries with a repair prompt when validation fails.
func (c *Client) repairStructuredSummary(ctx context.Context, model fantasyai.LanguageModel, prompt fantasyai.Prompt, req core.SummaryRequest, cause error) (core.SummaryResult, bool) {
	if req.Schema == nil {
		return core.SummaryResult{}, false
	}
	rawText, detail, ok := extractRepairText(cause)
	if !ok {
		return core.SummaryResult{}, false
	}
	if detail == nil {
		detail = cause
	}
	schemaText, err := summarySchemaText(req.Schema)
	if err != nil {
		return core.SummaryResult{}, false
	}
	repairPrompt, err := prompts.RenderSummaryRepairPrompt(prompts.RepairPromptData{
		Error:         detail.Error(),
		RawText:       rawText,
		SummarySchema: schemaText,
	})
	if err == nil {
		result, err := c.generateJSONFallback(ctx, model, fantasyai.Prompt{fantasyai.NewUserMessage(repairPrompt)}, req)
		if err == nil {
			return result, true
		}
	}
	result, err := c.generateJSONFallback(ctx, model, prompt, req)
	if err != nil {
		return core.SummaryResult{}, false
	}
	return result, true
}

// salvageObjectFailure attempts to parse JSON from raw object generation failures.
func salvageObjectFailure(model fantasyai.LanguageModel, schema *core.StructuredOutputSchema, cause error) (core.SummaryResult, bool) {
	var noObject *fantasyai.NoObjectGeneratedError
	if !errors.As(cause, &noObject) {
		return core.SummaryResult{}, false
	}
	if strings.TrimSpace(noObject.RawText) == "" {
		return core.SummaryResult{}, false
	}
	normalized, err := normalizeJSONPayload(noObject.RawText, schema)
	if err != nil {
		return core.SummaryResult{}, false
	}
	return core.SummaryResult{Text: normalized, Model: model.Model()}, true
}

// extractRepairText returns the raw JSON output from a failed structured response.
func extractRepairText(cause error) (string, error, bool) {
	var parseErr *fantasyschema.ParseError
	if errors.As(cause, &parseErr) {
		if strings.TrimSpace(parseErr.RawText) == "" {
			return "", nil, false
		}
		if parseErr.ValidationError != nil {
			return parseErr.RawText, parseErr.ValidationError, true
		}
		if parseErr.ParseError != nil {
			return parseErr.RawText, parseErr.ParseError, true
		}
		return parseErr.RawText, parseErr, true
	}
	var noObject *fantasyai.NoObjectGeneratedError
	if errors.As(cause, &noObject) {
		if strings.TrimSpace(noObject.RawText) == "" {
			return "", nil, false
		}
		if noObject.ValidationError != nil {
			return noObject.RawText, noObject.ValidationError, true
		}
		if noObject.ParseError != nil {
			return noObject.RawText, noObject.ParseError, true
		}
		return noObject.RawText, noObject, true
	}
	return "", nil, false
}

// generateJSONFallback retries summary generation without structured output enforcement.
func (c *Client) generateJSONFallback(ctx context.Context, model fantasyai.LanguageModel, prompt fantasyai.Prompt, req core.SummaryRequest) (core.SummaryResult, error) {
	response, err := model.Generate(ctx, fantasyai.Call{
		Prompt:          prompt,
		MaxOutputTokens: int64Ptr(req.MaxTokens),
		Temperature:     float64Ptr(req.Temperature),
		ProviderOptions: c.providerOptions,
	})
	if err != nil {
		return core.SummaryResult{}, err
	}
	if response == nil {
		return core.SummaryResult{}, fmt.Errorf("fallback summary response is nil")
	}
	normalized, err := normalizeJSONPayload(response.Content.Text(), req.Schema)
	if err != nil {
		return core.SummaryResult{}, err
	}
	return core.SummaryResult{
		Text:      normalized,
		Model:     model.Model(),
		Telemetry: c.telemetryFromResponse(model.Provider(), req.Model, model.Model(), string(core.CostSourceUnknown), response.Usage, response.ProviderMetadata),
	}, nil
}

// shouldFallbackStructuredProviderError reports whether object-generation provider failures should fall back to plain JSON generation.
func shouldFallbackStructuredProviderError(err *fantasyai.ProviderError) bool {
	if err == nil {
		return false
	}
	if err.StatusCode == http.StatusBadRequest {
		return true
	}
	return err.StatusCode >= http.StatusInternalServerError
}

// normalizeJSONPayload ensures a summary response is valid JSON and meets schema requirements.
func normalizeJSONPayload(raw string, schema *core.StructuredOutputSchema) (string, error) {
	text := strings.TrimSpace(raw)
	if text == "" {
		return "", fmt.Errorf("summary payload is empty")
	}
	if !json.Valid([]byte(text)) {
		extracted := extractJSONObject(text)
		if extracted == "" || !json.Valid([]byte(extracted)) {
			return "", fmt.Errorf("summary payload is not valid JSON")
		}
		text = extracted
	}
	if schema != nil && len(schema.Required) > 0 {
		var payload map[string]any
		if err := json.Unmarshal([]byte(text), &payload); err != nil {
			return "", fmt.Errorf("summary payload invalid JSON: %w", err)
		}
		for _, key := range schema.Required {
			if _, ok := payload[key]; !ok {
				return "", fmt.Errorf("summary payload missing required field %q", key)
			}
		}
	}
	return text, nil
}

// summarySchemaText renders a JSON schema for inclusion in repair prompts.
func summarySchemaText(schema *core.StructuredOutputSchema) (string, error) {
	if schema == nil {
		return "", fmt.Errorf("schema is nil")
	}
	raw, err := json.MarshalIndent(schema.JSONSchemaObject(), "", "  ")
	if err != nil {
		return "", fmt.Errorf("marshal schema: %w", err)
	}
	return string(raw), nil
}

// extractJSONObject returns the first JSON object found in a text response.
func extractJSONObject(text string) string {
	start := strings.Index(text, "{")
	end := strings.LastIndex(text, "}")
	if start == -1 || end == -1 || end <= start {
		return ""
	}
	return text[start : end+1]
}

// Embed generates embeddings using Fantasy embedding providers.
func (c *Client) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if c == nil {
		return core.EmbeddingResult{}, fmt.Errorf("fantasy client is nil")
	}
	if c.embedder == nil {
		return core.EmbeddingResult{}, fmt.Errorf("fantasy provider does not support embeddings")
	}
	if len(req.Inputs) == 0 {
		return core.EmbeddingResult{}, fmt.Errorf("embedding inputs are empty")
	}
	ctx, cancel := withTimeout(ctx, req.Timeout)
	defer cancel()

	model, err := c.embedder.EmbeddingModel(ctx, req.Model)
	if err != nil {
		return core.EmbeddingResult{}, fmt.Errorf("fantasy embedding model: %w", err)
	}
	call := fantasyai.EmbeddingCall{
		ProviderOptions: c.providerOptions,
		Dimensions:      int64Ptr(req.Dimensions),
		Inputs:          append([]string{}, req.Inputs...),
	}
	response, err := model.Embed(ctx, call)
	if err != nil {
		return core.EmbeddingResult{}, err
	}
	if response == nil {
		return core.EmbeddingResult{}, fmt.Errorf("fantasy embedding response is nil")
	}
	vectors := make([][]float32, 0, len(response.Embeddings))
	for _, embedding := range response.Embeddings {
		vector := make([]float32, len(embedding.Vector))
		copy(vector, embedding.Vector)
		vectors = append(vectors, vector)
	}
	return core.EmbeddingResult{
		Vectors: vectors,
		Model:   response.Model,
		Telemetry: c.telemetryFromEmbeddingResponse(
			model.Provider(),
			req.Model,
			response,
			len(req.Inputs),
		),
	}, nil
}

// telemetryFromResponse builds normalized telemetry from one standard model response.
func (c *Client) telemetryFromResponse(providerRef string, modelRequested string, modelReported string, fallbackCostSource string, usage fantasyai.Usage, metadata fantasyai.ProviderMetadata) core.LLMResponseTelemetry {
	telemetry := core.LLMResponseTelemetry{
		ProviderType:   strings.TrimSpace(c.providerType),
		ProviderRef:    strings.TrimSpace(providerRef),
		ModelRequested: strings.TrimSpace(modelRequested),
		ModelReported:  strings.TrimSpace(modelReported),
		Operation:      "completion",
		CostSource:     core.CostSource(fallbackCostSource),
		Usage:          usageTotalsFromFantasy(usage, 1),
	}
	applyOpenRouterProviderCost(&telemetry, metadata)
	return telemetry
}

// telemetryFromObjectResponse builds normalized telemetry from one structured object response.
func (c *Client) telemetryFromObjectResponse(providerRef string, modelRequested string, modelReported string, response *fantasyai.ObjectResponse) core.LLMResponseTelemetry {
	if response == nil {
		return core.LLMResponseTelemetry{}
	}
	telemetry := core.LLMResponseTelemetry{
		ProviderType:   strings.TrimSpace(c.providerType),
		ProviderRef:    strings.TrimSpace(providerRef),
		ModelRequested: strings.TrimSpace(modelRequested),
		ModelReported:  strings.TrimSpace(modelReported),
		Operation:      "completion",
		CostSource:     core.CostSourceUnknown,
		Usage:          usageTotalsFromFantasy(response.Usage, 1),
	}
	applyOpenRouterProviderCost(&telemetry, response.ProviderMetadata)
	return telemetry
}

// telemetryFromEmbeddingResponse builds normalized telemetry from one embedding response.
func (c *Client) telemetryFromEmbeddingResponse(providerRef string, modelRequested string, response *fantasyai.EmbeddingResponse, inputCount int) core.LLMResponseTelemetry {
	if response == nil {
		return core.LLMResponseTelemetry{}
	}
	telemetry := core.LLMResponseTelemetry{
		ProviderType:   strings.TrimSpace(c.providerType),
		ProviderRef:    strings.TrimSpace(providerRef),
		ModelRequested: strings.TrimSpace(modelRequested),
		ModelReported:  strings.TrimSpace(response.Model),
		Operation:      "embedding",
		CostSource:     core.CostSourceUnknown,
		Usage:          usageTotalsFromFantasy(response.Usage, inputCount),
	}
	return telemetry
}

// usageTotalsFromFantasy normalizes Fantasy usage into Hylla usage totals.
func usageTotalsFromFantasy(usage fantasyai.Usage, inputCount int) core.UsageTotals {
	totals := core.UsageTotals{
		InputTokens:      usage.InputTokens,
		OutputTokens:     usage.OutputTokens,
		TotalTokens:      usage.TotalTokens,
		ReasoningTokens:  usage.ReasoningTokens,
		CacheReadTokens:  usage.CacheReadTokens,
		CacheWriteTokens: usage.CacheCreationTokens,
	}
	if inputCount > 0 {
		totals.EstimatedInputCount = int64(inputCount)
	}
	return totals
}

// applyOpenRouterProviderCost records direct OpenRouter response cost when available.
func applyOpenRouterProviderCost(telemetry *core.LLMResponseTelemetry, metadata fantasyai.ProviderMetadata) {
	if telemetry == nil || metadata == nil {
		return
	}
	raw, ok := metadata[fantasyopenrouter.Name]
	if !ok || raw == nil {
		return
	}
	openRouterMetadata, ok := raw.(*fantasyopenrouter.ProviderMetadata)
	if !ok || openRouterMetadata == nil {
		return
	}
	if openRouterMetadata.Usage.Cost <= 0 {
		return
	}
	telemetry.Costs.ProviderReportedUSD = openRouterMetadata.Usage.Cost
	telemetry.CostSource = core.CostSourceProviderResponse
}

// objectPayload returns the JSON payload for a structured response.
func objectPayload(response *fantasyai.ObjectResponse) (string, error) {
	if response == nil {
		return "", fmt.Errorf("fantasy object response is nil")
	}
	if response.RawText != "" {
		return response.RawText, nil
	}
	jsonBytes, err := json.Marshal(response.Object)
	if err != nil {
		return "", fmt.Errorf("marshal object response: %w", err)
	}
	return string(jsonBytes), nil
}

// summarizedText returns all non-empty text content segments from a model response.
func summarizedText(content fantasyai.ResponseContent) string {
	if len(content) == 0 {
		return ""
	}
	parts := make([]string, 0, len(content))
	for _, part := range content {
		if part.GetType() != fantasyai.ContentTypeText {
			continue
		}
		textPart, ok := fantasyai.AsContentType[fantasyai.TextContent](part)
		if !ok {
			continue
		}
		text := strings.TrimSpace(textPart.Text)
		if text == "" {
			continue
		}
		parts = append(parts, text)
	}
	return strings.Join(parts, "\n")
}

// schemaFromStructuredOutput converts a core schema into a Fantasy schema.
func schemaFromStructuredOutput(schema core.StructuredOutputSchema) fantasyschema.Schema {
	result := fantasyschema.Schema{
		Type:        "object",
		Description: schema.Description,
		Required:    append([]string(nil), schema.Required...),
		Properties:  map[string]*fantasyschema.Schema{},
	}
	for name, raw := range schema.Properties {
		prop, ok := schemaFromAny(raw)
		if !ok {
			continue
		}
		result.Properties[name] = &prop
	}
	return result
}

// schemaFromAny converts a generic schema fragment into a Fantasy schema.
func schemaFromAny(raw any) (fantasyschema.Schema, bool) {
	switch value := raw.(type) {
	case map[string]any:
		return schemaFromMap(value), true
	default:
		return fantasyschema.Schema{}, false
	}
}

// schemaFromMap converts a JSON schema map into a Fantasy schema.
func schemaFromMap(raw map[string]any) fantasyschema.Schema {
	var schema fantasyschema.Schema
	if value, ok := raw["type"].(string); ok {
		schema.Type = value
	}
	if value, ok := raw["description"].(string); ok {
		schema.Description = value
	}
	if value, ok := raw["format"].(string); ok {
		schema.Format = value
	}
	if value, ok := raw["enum"].([]any); ok {
		schema.Enum = value
	}
	if value, ok := raw["properties"]; ok {
		if props, ok := value.(map[string]any); ok {
			schema.Properties = make(map[string]*fantasyschema.Schema, len(props))
			for key, prop := range props {
				converted, ok := schemaFromAny(prop)
				if !ok {
					continue
				}
				schema.Properties[key] = &converted
			}
		}
	}
	if value, ok := raw["required"]; ok {
		schema.Required = stringSlice(value)
	}
	if value, ok := raw["items"]; ok {
		if items, ok := value.(map[string]any); ok {
			itemSchema := schemaFromMap(items)
			schema.Items = &itemSchema
		}
	}
	if value, ok := raw["minimum"]; ok {
		schema.Minimum = float64PtrFromAny(value)
	}
	if value, ok := raw["maximum"]; ok {
		schema.Maximum = float64PtrFromAny(value)
	}
	if value, ok := raw["minLength"]; ok {
		schema.MinLength = intPtrFromAny(value)
	}
	if value, ok := raw["maxLength"]; ok {
		schema.MaxLength = intPtrFromAny(value)
	}
	return schema
}

// stringSlice converts mixed slices to a string slice.
func stringSlice(value any) []string {
	switch typed := value.(type) {
	case []string:
		return append([]string(nil), typed...)
	case []any:
		out := make([]string, 0, len(typed))
		for _, item := range typed {
			if str, ok := item.(string); ok {
				out = append(out, str)
			}
		}
		return out
	default:
		return nil
	}
}

// int64Ptr converts an int value into an int64 pointer when valid.
func int64Ptr(value int) *int64 {
	if value <= 0 {
		return nil
	}
	val := int64(value)
	return &val
}

// float64Ptr converts a float value into a float64 pointer when valid.
func float64Ptr(value float64) *float64 {
	if value <= 0 {
		return nil
	}
	val := value
	return &val
}

// intPtrFromAny converts numeric values into an int pointer when possible.
func intPtrFromAny(value any) *int {
	switch typed := value.(type) {
	case int:
		if typed <= 0 {
			return nil
		}
		val := typed
		return &val
	case int64:
		if typed <= 0 {
			return nil
		}
		val := int(typed)
		return &val
	case float64:
		if typed <= 0 {
			return nil
		}
		val := int(typed)
		return &val
	default:
		return nil
	}
}

// float64PtrFromAny converts numeric values into a float64 pointer when possible.
func float64PtrFromAny(value any) *float64 {
	switch typed := value.(type) {
	case float64:
		if typed == 0 {
			return nil
		}
		val := typed
		return &val
	case float32:
		if typed == 0 {
			return nil
		}
		val := float64(typed)
		return &val
	case int:
		if typed == 0 {
			return nil
		}
		val := float64(typed)
		return &val
	case int64:
		if typed == 0 {
			return nil
		}
		val := float64(typed)
		return &val
	default:
		return nil
	}
}

// withTimeout applies a timeout when requested.
func withTimeout(ctx context.Context, timeout time.Duration) (context.Context, func()) {
	if timeout <= 0 {
		return ctx, func() {}
	}
	return context.WithTimeout(ctx, timeout)
}
